//! Ordered index execution across manifest persistence, retrieval projections, and semantic refresh.
//!
//! Runs manifest snapshot writes, projection bundle rebuilds, and semantic refresh in a fixed
//! phase order with rollback hooks so partial failures leave stored snapshots consistent.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, PoisonError, mpsc};
use std::time::Instant;

use crate::domain::{FriggError, FriggResult};
use crate::searcher::{
    build_retrieval_projection_bundle, current_scip_key, required_retrieval_projection_versions,
};
use crate::settings::{SemanticRuntimeConfig, SemanticRuntimeCredentials};
use crate::storage::{RetrievalProjectionBundle, Storage, StorageSession};
use tracing::warn;

use super::super::manifest::{
    file_digest_to_manifest_entry, manifest_entry_to_file_digest, manifest_files_unchanged,
    normalize_repository_relative_path,
};
use super::super::{FileDigest, ManifestBuildDiagnostic, ManifestDiagnosticKind, source_facts_key};
use super::plan::{
    IndexMode, IndexPlan, IndexProgressEvent, IndexProgressPhase, IndexProgressStatus,
    ManifestSnapshotPlan, SemanticRefreshMode,
};
use super::semantic::execute_semantic_refresh_plan;

/// Batches of parsed files that wait for SQLite before parsing waits for it.
const PARSED_BATCHES_IN_QUEUE: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum IndexExecutionPhase {
    PersistManifestSnapshot,
    RefreshRetrievalProjections,
    SemanticRefresh,
    RollbackManifestSnapshot,
    PruneManifestSnapshots,
}

impl IndexExecutionPhase {
    fn as_str(self) -> &'static str {
        match self {
            Self::PersistManifestSnapshot => "persist_manifest_snapshot",
            Self::RefreshRetrievalProjections => "refresh_retrieval_projections",
            Self::SemanticRefresh => "semantic_refresh",
            Self::RollbackManifestSnapshot => "rollback_manifest_snapshot",
            Self::PruneManifestSnapshots => "prune_manifest_snapshots",
        }
    }
}

/// Lock that index runs and projection rebuilds of one database hold in this process.
///
/// SQLite only serializes single transactions. A run reads the newest snapshot first and writes
/// several transactions later.
pub(super) fn index_lock(db_path: &Path) -> Arc<Mutex<()>> {
    static LOCKS: LazyLock<Mutex<HashMap<PathBuf, Arc<Mutex<()>>>>> = LazyLock::new(Mutex::default);
    let key = db_path
        .canonicalize()
        .unwrap_or_else(|_| db_path.to_path_buf());
    let mut locks = LOCKS.lock().unwrap_or_else(PoisonError::into_inner);
    Arc::clone(locks.entry(key).or_default())
}

/// Returns the files that semantic indexing left out because they are not valid UTF-8, and all
/// indexed files on which the parser gave up.
#[allow(clippy::too_many_arguments)]
pub(super) fn execute_index_plan(
    storage_session: &mut StorageSession,
    repository_id: &str,
    workspace_root: &Path,
    db_path: &Path,
    plan: &IndexPlan,
    semantic_runtime: &SemanticRuntimeConfig,
    credentials: &SemanticRuntimeCredentials,
    executor: &dyn crate::indexer::semantic::SemanticRuntimeEmbeddingExecutor,
    on_before_commit: impl FnOnce() -> FriggResult<()>,
    on_progress: &mut impl FnMut(IndexProgressEvent),
) -> FriggResult<Vec<ManifestBuildDiagnostic>> {
    emit_index_execution_progress(
        on_progress,
        plan,
        IndexProgressPhase::PersistManifestSnapshot,
        IndexProgressStatus::Starting,
    );
    let manifest_snapshot_started_at = Instant::now();
    on_before_commit()?;
    let manifest_written = execute_manifest_snapshot_phase(storage_session, workspace_root, plan)?;
    on_progress(
        index_execution_progress_event(
            plan,
            IndexProgressPhase::PersistManifestSnapshot,
            if manifest_written {
                IndexProgressStatus::Ok
            } else {
                IndexProgressStatus::Skipped
            },
        )
        .with_duration_ms(manifest_snapshot_started_at.elapsed().as_millis()),
    );

    emit_index_execution_progress(
        on_progress,
        plan,
        IndexProgressPhase::RefreshRetrievalProjections,
        IndexProgressStatus::Starting,
    );
    let retrieval_projection_started_at = Instant::now();
    let projections_written =
        execute_retrieval_projection_phase(repository_id, workspace_root, plan, storage_session)?;
    on_progress(
        index_execution_progress_event(
            plan,
            IndexProgressPhase::RefreshRetrievalProjections,
            if projections_written {
                IndexProgressStatus::Ok
            } else {
                IndexProgressStatus::Skipped
            },
        )
        .with_duration_ms(retrieval_projection_started_at.elapsed().as_millis()),
    );

    let semantic_started_at = Instant::now();
    let semantics_written = !matches!(
        plan.semantic_refresh.mode,
        SemanticRefreshMode::Disabled | SemanticRefreshMode::ReuseExisting
    );
    if !semantics_written {
        on_progress(
            index_execution_progress_event(
                plan,
                IndexProgressPhase::SemanticRefresh,
                IndexProgressStatus::Skipped,
            )
            .with_duration_ms(semantic_started_at.elapsed().as_millis()),
        );
    } else {
        emit_index_execution_progress(
            on_progress,
            plan,
            IndexProgressPhase::SemanticRefresh,
            IndexProgressStatus::Starting,
        );
    }
    let mut diagnostics = execute_semantic_refresh_phase(
        storage_session,
        repository_id,
        workspace_root,
        plan,
        semantic_runtime,
        credentials,
        executor,
        &mut |files_completed, files_total| {
            on_progress(
                index_execution_progress_event(
                    plan,
                    IndexProgressPhase::SemanticRefresh,
                    IndexProgressStatus::Starting,
                )
                .with_semantic_file_progress(files_completed, files_total),
            );
        },
    )?;
    if semantics_written {
        on_progress(
            index_execution_progress_event(
                plan,
                IndexProgressPhase::SemanticRefresh,
                IndexProgressStatus::Ok,
            )
            .with_duration_ms(semantic_started_at.elapsed().as_millis()),
        );
    }

    emit_index_execution_progress(
        on_progress,
        plan,
        IndexProgressPhase::PruneManifestSnapshots,
        IndexProgressStatus::Starting,
    );
    let retention_started_at = Instant::now();
    let pruned_snapshots = execute_retention_phase(storage_session, repository_id, plan)?;
    let retention_status = if pruned_snapshots == 0 {
        IndexProgressStatus::Skipped
    } else {
        IndexProgressStatus::Ok
    };
    on_progress(
        index_execution_progress_event(
            plan,
            IndexProgressPhase::PruneManifestSnapshots,
            retention_status,
        )
        .with_pruned_snapshots(pruned_snapshots)
        .with_duration_ms(retention_started_at.elapsed().as_millis()),
    );
    if manifest_written || projections_written || semantics_written || pruned_snapshots > 0 {
        emit_index_execution_progress(
            on_progress,
            plan,
            IndexProgressPhase::CheckpointWal,
            IndexProgressStatus::Starting,
        );
        let checkpoint_started_at = Instant::now();
        match storage_session.checkpoint_wal_truncate() {
            Ok(()) => on_progress(
                index_execution_progress_event(
                    plan,
                    IndexProgressPhase::CheckpointWal,
                    IndexProgressStatus::Ok,
                )
                .with_duration_ms(checkpoint_started_at.elapsed().as_millis()),
            ),
            Err(err) => {
                warn!(
                    db_path = %db_path.display(),
                    error = %err,
                    "sqlite wal checkpoint after index run failed"
                );
                on_progress(
                    index_execution_progress_event(
                        plan,
                        IndexProgressPhase::CheckpointWal,
                        IndexProgressStatus::Warning,
                    )
                    .with_duration_ms(checkpoint_started_at.elapsed().as_millis()),
                );
            }
        }
    }
    let without_tree = storage_session.load_paths_without_tree(repository_id)?;
    diagnostics.extend(without_tree.iter().map(|path| ManifestBuildDiagnostic {
        path: Some(workspace_root.join(path)),
        kind: ManifestDiagnosticKind::Parse,
        message: "the parser gave up, left out of symbol and structural search".to_owned(),
    }));
    Ok(diagnostics)
}

fn emit_index_execution_progress(
    on_progress: &mut impl FnMut(IndexProgressEvent),
    plan: &IndexPlan,
    phase: IndexProgressPhase,
    status: IndexProgressStatus,
) {
    on_progress(index_execution_progress_event(plan, phase, status));
}

fn index_execution_progress_event(
    plan: &IndexPlan,
    phase: IndexProgressPhase,
    status: IndexProgressStatus,
) -> IndexProgressEvent {
    let changed_paths = if phase == IndexProgressPhase::SemanticRefresh {
        plan.semantic_refresh.changed_paths.len()
    } else {
        plan.changed_paths.len()
    };
    let deleted_paths = if phase == IndexProgressPhase::SemanticRefresh {
        plan.semantic_refresh.deleted_paths.len()
    } else {
        plan.deleted_paths.len()
    };
    let event = IndexProgressEvent::new(&plan.repository_id, plan.mode, phase, status)
        .with_snapshot(plan.snapshot_plan.snapshot_id())
        .with_previous_snapshot(plan.previous_snapshot_id.as_deref())
        .with_file_counts(plan.files_scanned, plan.files_changed, plan.files_deleted)
        .with_diagnostics(plan.diagnostics.total_count())
        .with_records(plan.semantic_refresh.records_manifest.len())
        .with_path_counts(changed_paths, deleted_paths);
    if phase == IndexProgressPhase::SemanticRefresh {
        event.with_semantic_refresh_mode(plan.semantic_refresh.mode)
    } else {
        event
    }
}

fn execute_manifest_snapshot_phase(
    storage_session: &mut StorageSession,
    workspace_root: &Path,
    plan: &IndexPlan,
) -> FriggResult<bool> {
    match &plan.snapshot_plan {
        ManifestSnapshotPlan::ReuseExisting { .. } => Ok(false),
        ManifestSnapshotPlan::PersistNew { snapshot_id, .. } => {
            storage_session
                .upsert_repository(&plan.repository_id, workspace_root, &plan.repository_id)
                .map_err(|err| {
                    wrap_index_phase_error(IndexExecutionPhase::PersistManifestSnapshot, err)
                })?;
            let manifest_entries = plan
                .current_manifest
                .iter()
                .map(file_digest_to_manifest_entry)
                .collect::<Vec<_>>();
            storage_session
                .upsert_manifest(&plan.repository_id, snapshot_id, &manifest_entries)
                .map_err(|err| {
                    wrap_index_phase_error(IndexExecutionPhase::PersistManifestSnapshot, err)
                })?;
            Ok(true)
        }
    }
}

fn execute_retrieval_projection_phase(
    repository_id: &str,
    workspace_root: &Path,
    plan: &IndexPlan,
    storage_session: &mut StorageSession,
) -> FriggResult<bool> {
    let snapshot_id = plan.snapshot_plan.snapshot_id();
    let should_refresh = match &plan.snapshot_plan {
        ManifestSnapshotPlan::PersistNew { .. } => true,
        ManifestSnapshotPlan::ReuseExisting { .. } => !storage_session
            .stale_or_missing_retrieval_projection_families_for_repository_snapshot(
                repository_id,
                snapshot_id,
                &required_retrieval_projection_versions(),
                &current_scip_key(workspace_root),
            )
            .map_err(|err| {
                wrap_index_phase_error(IndexExecutionPhase::RefreshRetrievalProjections, err)
            })?
            .is_empty(),
    };
    if !should_refresh {
        return Ok(false);
    }

    let refreshed = build_snapshot_projections(
        repository_id,
        workspace_root,
        &plan.current_manifest,
        plan.mode == IndexMode::ChangedOnly,
        storage_session,
    )
    .and_then(|bundle| {
        storage_session.replace_retrieval_projection_bundle_for_repository_snapshot(
            repository_id,
            snapshot_id,
            bundle,
        )
    })
    .map_err(|err| wrap_index_phase_error(IndexExecutionPhase::RefreshRetrievalProjections, err));

    if let Err(err) = refreshed {
        if matches!(plan.snapshot_plan, ManifestSnapshotPlan::PersistNew { .. })
            && let Err(rollback_err) = execute_snapshot_rollback_phase(storage_session, snapshot_id)
        {
            return Err(FriggError::Internal(format!(
                "{err}; {}",
                wrap_index_phase_error(IndexExecutionPhase::RollbackManifestSnapshot, rollback_err,)
            )));
        }
        return Err(err);
    }

    Ok(true)
}

/// Rebuilds the projections of the newest snapshot if the SCIP files changed since they were built.
///
/// For callers that wrote SCIP files after an index run. The rows describe the files as the
/// snapshot recorded them, so nothing is written once a file was edited or a newer snapshot exists.
/// The index run that picks up the edit builds them instead. Returns whether rows were written.
pub(crate) fn refresh_projections_after_scip_change(
    repository_id: &str,
    workspace_root: &Path,
    db_path: &Path,
) -> FriggResult<bool> {
    if !db_path.exists() {
        return Ok(false);
    }
    let lock = index_lock(db_path);
    let _index_guard = lock.lock().unwrap_or_else(PoisonError::into_inner);
    let mut storage_session = Storage::new(db_path).open_session()?;
    let Some(snapshot_id) = storage_session.load_latest_manifest_snapshot_id(repository_id)? else {
        return Ok(false);
    };
    // Only the SCIP files that count in ranking are part of this key. So a run that wrote another
    // one, such as an index that Frigg makes itself, ends here without loading the file list.
    let outdated_families = storage_session
        .stale_or_missing_retrieval_projection_families_for_repository_snapshot(
            repository_id,
            &snapshot_id,
            &required_retrieval_projection_versions(),
            &current_scip_key(workspace_root),
        )?;
    if outdated_families.is_empty() {
        return Ok(false);
    }

    let Some(manifest) = storage_session.load_manifest_for_snapshot(&snapshot_id)? else {
        return Ok(false);
    };
    let manifest = manifest
        .into_iter()
        .map(manifest_entry_to_file_digest)
        .collect::<Vec<_>>();
    if !manifest_files_unchanged(&manifest) {
        return Ok(false);
    }
    let bundle = build_snapshot_projections(
        repository_id,
        workspace_root,
        &manifest,
        true,
        &mut storage_session,
    )?;
    // An edit during the build may have reached the rows.
    if !manifest_files_unchanged(&manifest) {
        return Ok(false);
    }
    storage_session.replace_retrieval_projection_bundle_if_latest_snapshot(
        repository_id,
        &snapshot_id,
        bundle,
    )
}

/// Builds the projections of a snapshot and stores the facts of the files it parsed.
///
/// With `reuse_facts` only files without current facts are parsed. Without it everything is, which
/// also replaces facts that should not be trusted.
fn build_snapshot_projections(
    repository_id: &str,
    workspace_root: &Path,
    manifest: &[FileDigest],
    reuse_facts: bool,
    storage_session: &mut StorageSession,
) -> FriggResult<RetrievalProjectionBundle> {
    let manifest_paths = manifest
        .iter()
        .map(|entry| normalize_repository_relative_path(workspace_root, &entry.path))
        .collect::<FriggResult<Vec<_>>>()?;
    let content_keys = manifest_paths
        .iter()
        .zip(manifest)
        .map(|(path, file)| (path.as_str(), source_facts_key(&file.hash_blake3_hex)))
        .collect::<HashMap<_, _>>();
    let mut unchanged_facts = HashMap::new();
    let mut outdated_paths = HashSet::new();
    for record in storage_session.load_source_facts(repository_id, |_| true)? {
        if reuse_facts && content_keys.get(record.path.as_str()) == Some(&record.content_key) {
            unchanged_facts.insert(record.path, record.facts);
        } else {
            outdated_paths.insert(record.path);
        }
    }

    // SQLite writes with one thread, so it starts while the other threads still parse.
    let (parsed, to_store) = mpsc::sync_channel(PARSED_BATCHES_IN_QUEUE);
    std::thread::scope(|scope| {
        let writer = scope.spawn(move || {
            storage_session.update_source_facts(repository_id, outdated_paths, to_store)
        });
        let bundle = build_retrieval_projection_bundle(
            repository_id,
            workspace_root,
            &manifest_paths,
            &unchanged_facts,
            // Sending fails once writing has failed, and that error is returned below.
            |facts| _ = parsed.send(facts),
        );
        drop(parsed);
        let stored = writer
            .join()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
        let bundle = bundle?;
        stored?;
        Ok(bundle)
    })
}

#[allow(clippy::too_many_arguments)]
fn execute_semantic_refresh_phase(
    storage_session: &mut StorageSession,
    repository_id: &str,
    workspace_root: &Path,
    plan: &IndexPlan,
    semantic_runtime: &SemanticRuntimeConfig,
    credentials: &SemanticRuntimeCredentials,
    executor: &dyn crate::indexer::semantic::SemanticRuntimeEmbeddingExecutor,
    on_file_progress: &mut impl FnMut(usize, usize),
) -> FriggResult<Vec<ManifestBuildDiagnostic>> {
    if plan.semantic_refresh.mode == SemanticRefreshMode::Disabled {
        return Ok(Vec::new());
    }

    execute_semantic_refresh_plan(
        repository_id,
        workspace_root,
        plan.semantic_refresh.advance_from_snapshot_id.as_deref(),
        plan.snapshot_plan.snapshot_id(),
        &plan.semantic_refresh,
        semantic_runtime,
        credentials,
        executor,
        storage_session,
        on_file_progress,
    )
    .map_err(|err| {
        let semantic_error = wrap_index_phase_error(IndexExecutionPhase::SemanticRefresh, err);
        if plan.snapshot_plan.rollback_on_semantic_failure()
            && let Err(rollback_err) =
                execute_snapshot_rollback_phase(storage_session, plan.snapshot_plan.snapshot_id())
        {
            return FriggError::Internal(format!(
                "{semantic_error}; {}",
                wrap_index_phase_error(IndexExecutionPhase::RollbackManifestSnapshot, rollback_err,)
            ));
        }
        semantic_error
    })
}

fn execute_snapshot_rollback_phase(
    storage_session: &mut StorageSession,
    snapshot_id: &str,
) -> FriggResult<()> {
    storage_session.delete_snapshot(snapshot_id)
}

fn execute_retention_phase(
    storage_session: &mut StorageSession,
    repository_id: &str,
    plan: &IndexPlan,
) -> FriggResult<usize> {
    let deleted = storage_session
        .prune_repository_snapshots(repository_id, plan.retained_manifest_snapshots)
        .map_err(|err| wrap_index_phase_error(IndexExecutionPhase::PruneManifestSnapshots, err))?;
    Ok(deleted)
}

fn wrap_index_phase_error(phase: IndexExecutionPhase, err: FriggError) -> FriggError {
    let prefix =
        |message: String| format!("index execution failed phase={}: {message}", phase.as_str());

    match err {
        FriggError::InvalidInput(message) => FriggError::InvalidInput(prefix(message)),
        FriggError::NotFound(message) => FriggError::NotFound(prefix(message)),
        FriggError::AccessDenied(message) => FriggError::AccessDenied(prefix(message)),
        FriggError::Internal(message) => FriggError::Internal(prefix(message)),
        schema_error @ FriggError::StorageSchemaIncompatible { .. } => schema_error,
        FriggError::StrictSemanticFailure { reason } => FriggError::StrictSemanticFailure {
            reason: prefix(reason),
        },
        FriggError::Io(err) => {
            FriggError::Io(std::io::Error::new(err.kind(), prefix(err.to_string())))
        }
    }
}
