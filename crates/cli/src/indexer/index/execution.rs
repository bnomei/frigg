//! Ordered index execution across manifest persistence, retrieval projections, and semantic refresh.
//!
//! Runs manifest snapshot writes, projection bundle rebuilds, and semantic refresh in a fixed
//! phase order with rollback hooks so partial failures leave stored snapshots consistent.

use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError, mpsc};
use std::time::Instant;

use crate::domain::{FriggError, FriggResult};
use crate::languages::SymbolLanguage;
use crate::searcher::{
    ChangedPathRows, KnownFiles, PathRows, ReadSources, RelationInputs, Sources,
    build_retrieval_projection_bundle, changed_links, current_scip_key, has_symbol_relations,
    read_files, required_retrieval_projection_versions, stored_links,
};
use crate::settings::{SemanticRuntimeConfig, SemanticRuntimeCredentials};
use crate::storage::{
    PathWitnessProjection, ProjectionBase, RetrievalProjectionBundle, SourceFactsRecord, Storage,
    StorageSession, TestSubjectProjection,
};
use crate::workspace_file;
use tracing::warn;

use super::super::manifest::{
    file_digest_to_manifest_entry, file_digests, manifest_files_unchanged, next_with_path,
    normalize_repository_relative_path,
};
use super::super::{
    FileDigest, ManifestBuildDiagnostic, ManifestDiagnosticKind, RepositoryManifest,
    is_source_facts_key,
};
use super::plan::{
    IndexMode, IndexPlan, IndexProgressEvent, IndexProgressPhase, IndexProgressStatus,
    ManifestSnapshotPlan, SemanticRefreshMode,
};
use super::semantic::{build_semantic_refresh, store_semantic_refresh};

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

/// Locks that index runs and projection rebuilds of one database hold in this process.
///
/// SQLite only serializes single transactions. A run reads the newest snapshot first and writes
/// several transactions later.
#[derive(Default)]
pub(super) struct IndexLocks {
    /// Held by every run, except while it computes embeddings.
    index: Mutex<IndexRuns>,
    /// Held by a run with embeddings until its end, and taken before `index`.
    embeddings: Mutex<()>,
}

/// What runs tell each other about a database.
#[derive(Default)]
pub(super) struct IndexRuns {
    /// How often a run took the index.
    turns: u64,
    /// The snapshot for which another run computes embeddings at the moment.
    snapshot_to_embed: Option<String>,
}

impl IndexLocks {
    pub(super) fn index(&self) -> MutexGuard<'_, IndexRuns> {
        let mut runs = self.index.lock().unwrap_or_else(PoisonError::into_inner);
        runs.turns += 1;
        runs
    }

    pub(super) fn embeddings(&self) -> MutexGuard<'_, ()> {
        self.embeddings
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
}

pub(super) fn index_locks(db_path: &Path) -> Arc<IndexLocks> {
    static LOCKS: LazyLock<Mutex<HashMap<PathBuf, Arc<IndexLocks>>>> =
        LazyLock::new(Mutex::default);
    // The first run takes its lock before the database exists. Its directory exists already.
    let key = match (
        db_path.parent().map(Path::canonicalize),
        db_path.file_name(),
    ) {
        (Some(Ok(directory)), Some(name)) => directory.join(name),
        _ => db_path.to_path_buf(),
    };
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
    previous_manifest: Option<&RepositoryManifest>,
    new_files_checked_at_ns: Option<u64>,
    semantic_runtime: &SemanticRuntimeConfig,
    credentials: &SemanticRuntimeCredentials,
    executor: &dyn crate::indexer::semantic::SemanticRuntimeEmbeddingExecutor,
    locks: &IndexLocks,
    runs: MutexGuard<'_, IndexRuns>,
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
    let manifest_written = execute_manifest_snapshot_phase(
        storage_session,
        workspace_root,
        plan,
        new_files_checked_at_ns,
    )?;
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
    let projections_written = execute_retrieval_projection_phase(
        repository_id,
        workspace_root,
        plan,
        previous_manifest,
        storage_session,
    )?;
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
    let (mut diagnostics, runs) = execute_semantic_refresh_phase(
        storage_session,
        repository_id,
        workspace_root,
        plan,
        semantic_runtime,
        credentials,
        executor,
        locks,
        runs,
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
    let pruned_snapshots = execute_retention_phase(storage_session, repository_id, plan, &runs)?;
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
    new_files_checked_at_ns: Option<u64>,
) -> FriggResult<bool> {
    let is_new = match &plan.snapshot_plan {
        ManifestSnapshotPlan::ReuseExisting { .. } => false,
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
            true
        }
    };
    if let Some(time_ns) = new_files_checked_at_ns {
        storage_session.save_files_checked_at(plan.snapshot_plan.snapshot_id(), time_ns)?;
    }
    Ok(is_new)
}

fn execute_retrieval_projection_phase(
    repository_id: &str,
    workspace_root: &Path,
    plan: &IndexPlan,
    previous_manifest: Option<&RepositoryManifest>,
    storage_session: &mut StorageSession,
) -> FriggResult<bool> {
    let snapshot_id = plan.snapshot_plan.snapshot_id();
    let should_refresh = match &plan.snapshot_plan {
        ManifestSnapshotPlan::PersistNew { .. } => true,
        ManifestSnapshotPlan::ReuseExisting { .. } => storage_session
            .load_projection_base(
                repository_id,
                None,
                &required_retrieval_projection_versions(),
                &current_scip_key(workspace_root),
            )
            .map_err(|err| {
                wrap_index_phase_error(IndexExecutionPhase::RefreshRetrievalProjections, err)
            })?
            .is_none_or(|rows| rows.snapshot_id != snapshot_id || !rows.outdated_paths.is_empty()),
    };
    if !should_refresh {
        return Ok(false);
    }

    let refreshed = refresh_snapshot_projections(
        repository_id,
        workspace_root,
        plan,
        previous_manifest,
        storage_session,
    )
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
    let locks = index_locks(db_path);
    let _index_guard = locks.index();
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
    let manifest = file_digests(manifest);
    if !manifest_files_unchanged(&manifest) {
        return Ok(false);
    }
    let files = ListedFiles::new(workspace_root, &manifest)?;
    let bundle = build_snapshot_projections(
        repository_id,
        workspace_root,
        &files,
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

/// The file list of a snapshot, sorted by path. `paths` are relative to the repository.
struct ListedFiles<'a> {
    paths: Vec<String>,
    files: Cow<'a, [FileDigest]>,
}

impl<'a> ListedFiles<'a> {
    fn new(workspace_root: &Path, files: impl Into<Cow<'a, [FileDigest]>>) -> FriggResult<Self> {
        let files = files.into();
        let paths = files
            .iter()
            .map(|file| normalize_repository_relative_path(workspace_root, &file.path))
            .collect::<FriggResult<_>>()?;
        Ok(Self { paths, files })
    }

    fn hashes(&self) -> impl Iterator<Item = (&str, &str)> {
        let files = self.paths.iter().zip(self.files.iter());
        files.map(|(path, file)| (path.as_str(), file.hash_blake3_hex.as_str()))
    }

    /// Counts the files that are new, removed or have another content than in an earlier `list`.
    fn count_of_others(&self, list: &Self) -> usize {
        let mut earlier = list.hashes().collect::<HashMap<_, _>>();
        let hashes = self.hashes();
        let others = hashes.filter(|(path, hash)| earlier.remove(path) != Some(*hash));
        others.count() + earlier.len()
    }

    /// Hashes of those `paths` that are in the list.
    fn hashes_of<'p>(&self, paths: impl IntoIterator<Item = &'p String>) -> HashMap<&str, &str> {
        let hash_of = |path: &String| {
            let in_order = |listed: &String| Path::new(listed).cmp(Path::new(path));
            let index = self.paths.binary_search_by(in_order).ok()?;
            Some((
                self.paths[index].as_str(),
                self.files[index].hash_blake3_hex.as_str(),
            ))
        };
        paths.into_iter().filter_map(hash_of).collect()
    }
}

/// Stores the projections of the snapshot of `plan`. A run for changed files takes over those of the
/// newest snapshot that has them, except for the rows that can differ.
fn refresh_snapshot_projections(
    repository_id: &str,
    workspace_root: &Path,
    plan: &IndexPlan,
    previous_manifest: Option<&RepositoryManifest>,
    storage_session: &mut StorageSession,
) -> FriggResult<()> {
    let snapshot_id = plan.snapshot_plan.snapshot_id();
    let files = ListedFiles::new(workspace_root, &plan.current_manifest)?;
    let reuse_facts = plan.mode == IndexMode::ChangedOnly;
    let scip_key = current_scip_key(workspace_root);
    let changes = if reuse_facts {
        changes_since_closest_snapshot(
            repository_id,
            workspace_root,
            &files,
            previous_manifest,
            &scip_key,
            storage_session,
        )?
    } else {
        None
    };
    if let Some((base, changes)) = changes
        && let Some(bundle) = build_changed_projections(
            repository_id,
            workspace_root,
            &files,
            &base,
            &changes,
            storage_session,
        )?
    {
        let changed_files = changes.to_read.iter().chain(&changes.removed);
        // Someone may have written SCIP files in the meantime.
        if bundle.scip_key == scip_key
            && storage_session.change_retrieval_projections_of_snapshot(
                repository_id,
                &base,
                snapshot_id,
                &changed_files.map(String::as_str).collect(),
                bundle,
            )?
        {
            let is_continued = changes.other_files < MANY_CHANGED_FILES;
            let continued = is_continued.then_some(base.snapshot_id.as_str());
            return storage_session.release_kept_snapshots(
                repository_id,
                continued,
                MAX_KEPT_SNAPSHOTS,
            );
        }
    }
    let bundle = build_snapshot_projections(
        repository_id,
        workspace_root,
        &files,
        reuse_facts,
        storage_session,
    )?;
    storage_session.replace_retrieval_projection_bundle_for_repository_snapshot(
        repository_id,
        snapshot_id,
        bundle,
    )?;
    let limit = if reuse_facts { MAX_KEPT_SNAPSHOTS } else { 0 };
    storage_session.release_kept_snapshots(repository_id, None, limit)
}

/// When so many files differ from the newest snapshot, someone probably switched to another branch and
/// will come back. The snapshot is kept then, and the run looks for a kept one that is closer.
const MANY_CHANGED_FILES: usize = 100;
/// Each has the parse results of the files that differ from the others.
const MAX_KEPT_SNAPSHOTS: usize = 3;

/// How the files of a new snapshot differ from those of an earlier one.
struct FileChanges {
    /// New files, and files whose stored rows or facts came from another text.
    to_read: Vec<String>,
    /// The new files among those to read.
    added: Vec<String>,
    removed: Vec<String>,
    /// How many files are not in both snapshots with the same content.
    other_files: usize,
    /// Files whose stored facts are not those of their listed content.
    outdated_facts: HashSet<String>,
    /// Facts of the PHP and Blade files among those to read and the removed ones, as they were in the
    /// earlier snapshot. New files have none. `None` if those of another file are not stored.
    earlier_facts: Option<HashMap<String, SourceFactsRecord>>,
}

/// Compares `files` with those of the newest snapshot whose rows can be taken over, if there is one. If
/// many files differ, it takes the closest of the kept snapshots instead, and its parse results.
fn changes_since_closest_snapshot(
    repository_id: &str,
    workspace_root: &Path,
    files: &ListedFiles<'_>,
    previous_manifest: Option<&RepositoryManifest>,
    scip_key: &str,
    storage_session: &mut StorageSession,
) -> FriggResult<Option<(ProjectionBase, FileChanges)>> {
    let load = |snapshot_id: Option<&str>, session: &StorageSession| {
        let versions = required_retrieval_projection_versions();
        let base = session.load_projection_base(repository_id, snapshot_id, &versions, scip_key)?;
        let Some(base) = base else {
            return Ok::<_, FriggError>(None);
        };
        let files = match previous_manifest {
            Some(previous) if previous.snapshot_id == base.snapshot_id => {
                ListedFiles::new(workspace_root, &previous.entries)
            }
            _ => match session.load_manifest_for_snapshot(&base.snapshot_id)? {
                Some(files) => ListedFiles::new(workspace_root, file_digests(files)),
                None => return Ok(None),
            },
        };
        // A repository that was moved can have a snapshot with paths of its old directory.
        Ok(files.ok().map(|files| (base, files)))
    };
    let changes_since = |(base, base_files): &(ProjectionBase, ListedFiles<'_>), session: &_| {
        let outdated_paths = &base.outdated_paths;
        file_changes(
            repository_id,
            workspace_root,
            files,
            base_files,
            outdated_paths,
            session,
        )
    };

    let Some(mut base) = load(None, storage_session)? else {
        return Ok(None);
    };
    let mut changes = changes_since(&base, storage_session)?;
    if changes.to_read.len() + changes.removed.len() >= MANY_CHANGED_FILES {
        if changes.other_files >= MANY_CHANGED_FILES {
            storage_session.keep_snapshot(repository_id, &base.0.snapshot_id)?;
        }
        let kept_ids = storage_session.load_kept_snapshot_ids(repository_id)?;
        let mut closest = None;
        let mut fewest = changes.other_files;
        for snapshot_id in &kept_ids {
            if *snapshot_id == base.0.snapshot_id {
                continue;
            }
            let Some(kept) = load(Some(snapshot_id), storage_session)? else {
                continue;
            };
            let other_files = files.count_of_others(&kept.1);
            if other_files < fewest {
                fewest = other_files;
                closest = Some(kept);
            }
        }
        // After a run that was stopped, the stored facts can be those of another snapshot.
        let has_other_facts = changes.to_read.len() + changes.removed.len() > changes.other_files;
        if closest.is_some() || (has_other_facts && kept_ids.contains(&base.0.snapshot_id)) {
            base = closest.unwrap_or(base);
            storage_session.take_back_facts(repository_id, &base.0.snapshot_id)?;
            changes = changes_since(&base, storage_session)?;
        }
    }

    let (base, base_files) = base;
    changes.earlier_facts = load_earlier_facts(
        repository_id,
        &changes,
        &base_files.hashes_of(changes.to_read.iter().chain(&changes.removed)),
        &base.outdated_paths,
        storage_session,
    )?;
    Ok(Some((base, changes)))
}

fn load_earlier_facts(
    repository_id: &str,
    changes: &FileChanges,
    base_hashes: &HashMap<&str, &str>,
    outdated_paths: &[String],
    storage_session: &StorageSession,
) -> FriggResult<Option<HashMap<String, SourceFactsRecord>>> {
    let mut earlier_facts = HashMap::new();
    for path in changes.to_read.iter().chain(&changes.removed) {
        let Some(hash) = base_hashes.get(path.as_str()) else {
            continue;
        };
        if !has_symbol_relations(path) {
            continue;
        }
        let record = storage_session.load_file_source_facts(repository_id, path)?;
        // A stopped run can have stored newer facts than those that the rows came from.
        let record = record.filter(|record| {
            is_source_facts_key(&record.content_key, hash) && !outdated_paths.contains(path)
        });
        let Some(record) = record else {
            return Ok(None);
        };
        earlier_facts.insert(path.clone(), record);
    }
    Ok(Some(earlier_facts))
}

/// Finds the files whose rows or facts are not those of their listed content.
fn file_changes(
    repository_id: &str,
    workspace_root: &Path,
    files: &ListedFiles<'_>,
    base_files: &ListedFiles<'_>,
    outdated_paths: &[String],
    storage_session: &StorageSession,
) -> FriggResult<FileChanges> {
    let (files_with_facts, outdated_facts) =
        files_with_facts(repository_id, files, storage_session)?;
    let mut base_hashes = base_files.hashes().peekable();
    let outdated_paths = outdated_paths
        .iter()
        .map(String::as_str)
        .collect::<HashSet<_>>();
    let mut to_read = Vec::new();
    let mut added = Vec::new();
    let mut removed = Vec::new();
    let mut files_with_new_text = 0;
    for (path, hash) in files.hashes() {
        let base_file = next_with_path(
            &mut base_hashes,
            Path::new(path),
            |(path, _)| Path::new(*path),
            |(gone, _)| removed.push(gone.to_owned()),
        );
        if base_file.is_none() {
            added.push(path.to_owned());
        }
        // Nothing is known about the content that the rows of outdated paths came from.
        let has_new_text = base_file != Some((path, hash)) || outdated_paths.contains(path);
        files_with_new_text += usize::from(has_new_text);
        let has_outdated_facts = !outdated_facts.is_empty() && outdated_facts.contains(path);
        // A stopped run can have left a file without facts. Text that is not UTF-8 has none.
        let lacks_facts = || {
            !files_with_facts.contains(path)
                && SymbolLanguage::from_path(Path::new(path)).is_some()
                && !workspace_file::read(workspace_root, &workspace_root.join(path))
                    .is_ok_and(|text| std::str::from_utf8(&text).is_err())
        };
        if has_new_text || has_outdated_facts || lacks_facts() {
            to_read.push(path.to_owned());
        }
    }
    removed.extend(base_hashes.map(|(gone, _)| gone.to_owned()));
    Ok(FileChanges {
        other_files: files_with_new_text + removed.len(),
        to_read,
        added,
        removed,
        outdated_facts,
        earlier_facts: None,
    })
}

/// Returns the listed files that have stored facts of any content, and all files whose stored facts
/// are not those of their listed content. These can be files that are gone.
fn files_with_facts<'a>(
    repository_id: &str,
    files: &'a ListedFiles<'_>,
    storage_session: &StorageSession,
) -> FriggResult<(HashSet<&'a str>, HashSet<String>)> {
    let hashes = files.hashes().collect::<HashMap<_, _>>();
    let mut with_facts = HashSet::with_capacity(hashes.len());
    let mut outdated = HashSet::new();
    storage_session.read_source_facts_keys(repository_id, |path, key| {
        let file = hashes.get_key_value(path);
        with_facts.extend(file.map(|(path, _)| *path));
        if !file.is_some_and(|(_, hash)| is_source_facts_key(key, hash)) {
            outdated.insert(path.to_owned());
        }
    })?;
    Ok((with_facts, outdated))
}

/// Builds the projections of a snapshot and stores the facts of the files that it parsed.
///
/// With `reuse_facts` only files without current facts are parsed. Without it everything is, which
/// also replaces facts that should not be trusted.
fn build_snapshot_projections(
    repository_id: &str,
    workspace_root: &Path,
    files: &ListedFiles<'_>,
    reuse_facts: bool,
    storage_session: &mut StorageSession,
) -> FriggResult<RetrievalProjectionBundle> {
    let (_, outdated_facts) = files_with_facts(repository_id, files, storage_session)?;
    let facts = if reuse_facts {
        storage_session.load_source_facts(repository_id, |path| !outdated_facts.contains(path))?
    } else {
        Vec::new()
    };
    let known = KnownFiles {
        hashes: files.hashes().collect(),
        facts: by_path(facts),
    };
    let (read, path_rows) = read_and_store_facts(
        repository_id,
        workspace_root,
        &files.paths,
        &known,
        || PathRows::of_all_files(&files.paths),
        outdated_facts,
        storage_session,
    )?;
    let relations = Some(RelationInputs {
        sources: None,
        path_rows,
        linked: Vec::new(),
    });
    Ok(build_retrieval_projection_bundle(
        repository_id,
        workspace_root,
        None,
        read,
        relations,
    ))
}

/// Builds the rows of a snapshot that can differ from those of `base`, and stores the facts of the
/// files that it parsed. Returns `None` if rows of `base` are damaged.
fn build_changed_projections(
    repository_id: &str,
    workspace_root: &Path,
    files: &ListedFiles<'_>,
    base: &ProjectionBase,
    changes: &FileChanges,
    storage_session: &mut StorageSession,
) -> FriggResult<Option<RetrievalProjectionBundle>> {
    let has_other_paths = !changes.added.is_empty() || !changes.removed.is_empty();
    let mut earlier_rows = None;
    if has_other_paths {
        let path_witness =
            storage_session.load_rows_of_base(base, |_: &PathWitnessProjection| true)?;
        let test_subjects =
            storage_session.load_rows_of_base(base, |_: &TestSubjectProjection| true)?;
        earlier_rows = path_witness.zip(test_subjects);
        if earlier_rows.is_none() {
            return Ok(None);
        }
    }

    let to_read = changes.to_read.iter();
    let current = to_read.filter(|path| !changes.outdated_facts.contains(*path));
    let mut known = KnownFiles {
        hashes: files.hashes_of(&changes.to_read),
        facts: load_facts_of(repository_id, current, storage_session)?,
    };
    let (read, changed_path_rows) = read_and_store_facts(
        repository_id,
        workspace_root,
        &changes.to_read,
        &known,
        || {
            let (path_witness, test_subjects) = earlier_rows?;
            Some(ChangedPathRows::new(
                path_witness,
                &test_subjects,
                &changes.added,
                &changes.removed,
            ))
        },
        changes.outdated_facts.clone(),
        storage_session,
    )?;
    let affected = affected_relations(
        repository_id,
        workspace_root,
        base,
        changes,
        &read,
        changed_path_rows.as_ref(),
        storage_session,
    )?;
    let mut relations = None;
    if has_other_paths
        || !affected
            .as_ref()
            .is_some_and(|affected| affected.sources.is_empty())
    {
        let (sources, mut linked) = match affected {
            Some(affected) => (Some(affected.sources), affected.linked),
            None => {
                let paths = files.paths.iter();
                let linked = paths.filter(|path| has_symbol_relations(path)).cloned();
                (None, linked.collect())
            }
        };
        let has_been_read = changes.to_read.iter().collect::<HashSet<_>>();
        linked.retain(|path| !has_been_read.contains(path));
        known.hashes = files.hashes_of(&linked);
        known.facts = if sources.is_some() {
            load_facts_of(repository_id, linked.iter(), storage_session)?
        } else {
            let wanted = linked.iter().map(String::as_str).collect::<HashSet<_>>();
            by_path(storage_session.load_source_facts(repository_id, |path| wanted.contains(path))?)
        };
        let from = sources.as_ref().map_or(Sources::All, Sources::Only);
        let path_rows = match changed_path_rows {
            Some(rows) => rows.into_path_rows(from),
            None => {
                let path_witness = storage_session.load_rows_of_base(base, |_| true)?;
                let is_source = |row: &TestSubjectProjection| from.contains(&row.test_path);
                let test_subjects = storage_session.load_rows_of_base(base, is_source)?;
                let Some((path_witness, test_subjects)) = path_witness.zip(test_subjects) else {
                    return Ok(None);
                };
                PathRows::of_known_files(path_witness, &test_subjects, from)?
            }
        };
        relations = Some(RelationInputs {
            sources,
            path_rows,
            linked: stored_links(workspace_root, &linked, &known),
        });
    }
    Ok(Some(build_retrieval_projection_bundle(
        repository_id,
        workspace_root,
        Some(&changes.to_read),
        read,
        relations,
    )))
}

/// Relations that can differ from those of an earlier snapshot.
struct AffectedRelations {
    sources: BTreeSet<String>,
    /// PHP and Blade files among the sources, and those that declare a name to which a source refers.
    linked: Vec<String>,
}

/// Finds the files whose relations can differ from those of `base`:
///
/// - PHP and Blade files with other names or references than before,
/// - those that refer to a name that a file declares now and did not before, or the other way around,
/// - files with other relations that follow from paths.
///
/// A file keeps only a few relations, chosen from those of all kinds, so all relations from these files
/// have to be built. Returns `None` if that can be so for all files, because it is not known what
/// changed, or because new files can have relations in SCIP files.
fn affected_relations(
    repository_id: &str,
    workspace_root: &Path,
    base: &ProjectionBase,
    changes: &FileChanges,
    read: &ReadSources,
    changed_path_rows: Option<&ChangedPathRows>,
    storage_session: &StorageSession,
) -> FriggResult<Option<AffectedRelations>> {
    let changed_files = changes.to_read.iter().chain(&changes.removed);
    let linked_files = changed_files.filter(|path| has_symbol_relations(path));
    let linked_files = linked_files.cloned().collect::<Vec<_>>();
    let links = changes
        .earlier_facts
        .as_ref()
        .and_then(|earlier| changed_links(workspace_root, &linked_files, earlier, read));
    let Some(links) = links else {
        return Ok(None);
    };
    let mut affected = AffectedRelations {
        sources: links.files,
        linked: Vec::new(),
    };
    if let Some(path_rows) = changed_path_rows {
        if base.has_scip_files() {
            return Ok(None);
        }
        affected.sources.extend(path_rows.sources.iter().cloned());
    }
    if affected.sources.is_empty() {
        return Ok(Some(affected));
    }

    // The files that were read have their new names here, and the removed ones are gone.
    let names_by_path = storage_session.load_link_names(repository_id)?;
    let contains_any =
        |names: &HashSet<u32>, of_file: &[u32]| of_file.iter().any(|name| names.contains(name));
    let mut used = HashSet::new();
    for (path, names) in &names_by_path {
        if contains_any(&links.declared, &names.used) {
            affected.sources.insert(path.clone());
        }
        if affected.sources.contains(path) {
            used.extend(&names.used);
        }
    }
    let sources = &affected.sources;
    affected.linked = names_by_path
        .into_iter()
        .filter(|(path, names)| sources.contains(path) || contains_any(&used, &names.declared))
        .map(|(path, _)| path)
        .collect();
    Ok(Some(affected))
}

fn by_path(facts: Vec<SourceFactsRecord>) -> HashMap<String, SourceFactsRecord> {
    let facts = facts.into_iter();
    facts.map(|record| (record.path.clone(), record)).collect()
}

fn load_facts_of<'a>(
    repository_id: &str,
    paths: impl Iterator<Item = &'a String>,
    storage_session: &StorageSession,
) -> FriggResult<HashMap<String, SourceFactsRecord>> {
    let facts = paths.filter_map(|path| {
        let facts = storage_session.load_file_source_facts(repository_id, path);
        facts.transpose()
    });
    facts.collect::<FriggResult<_>>().map(by_path)
}

/// Reads files, does something else at the same time, and stores the facts of the files that it parsed.
/// SQLite writes with one thread, so it starts while the other threads still parse.
fn read_and_store_facts<T: Send>(
    repository_id: &str,
    workspace_root: &Path,
    to_read: &[String],
    known: &KnownFiles<'_>,
    meanwhile: impl FnOnce() -> T + Send,
    outdated_facts: HashSet<String>,
    storage_session: &mut StorageSession,
) -> FriggResult<(ReadSources, T)> {
    let (parsed, to_store) = mpsc::sync_channel(PARSED_BATCHES_IN_QUEUE);
    std::thread::scope(|scope| {
        let writer = scope.spawn(move || {
            storage_session.update_source_facts(repository_id, outdated_facts, to_store)
        });
        // Sending fails once writing has failed, and that error is returned below.
        let on_parsed = |facts| _ = parsed.send(facts);
        let read = read_files(workspace_root, to_read, known, on_parsed, meanwhile);
        drop(parsed);
        let stored = writer
            .join()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
        stored?;
        Ok(read)
    })
}

/// Gives the index back while it computes embeddings, which can take hours, so that edits are
/// indexed meanwhile. The snapshot may not be the newest one afterwards.
#[allow(clippy::too_many_arguments)]
fn execute_semantic_refresh_phase<'a>(
    storage_session: &mut StorageSession,
    repository_id: &str,
    workspace_root: &Path,
    plan: &IndexPlan,
    semantic_runtime: &SemanticRuntimeConfig,
    credentials: &SemanticRuntimeCredentials,
    executor: &dyn crate::indexer::semantic::SemanticRuntimeEmbeddingExecutor,
    locks: &'a IndexLocks,
    mut runs: MutexGuard<'a, IndexRuns>,
    on_file_progress: &mut impl FnMut(usize, usize),
) -> FriggResult<(Vec<ManifestBuildDiagnostic>, MutexGuard<'a, IndexRuns>)> {
    if matches!(
        plan.semantic_refresh.mode,
        SemanticRefreshMode::Disabled | SemanticRefreshMode::ReuseExisting
    ) {
        return Ok((Vec::new(), runs));
    }

    let turn = runs.turns;
    runs.snapshot_to_embed = Some(plan.snapshot_plan.snapshot_id().to_owned());
    drop(runs);
    let build = build_semantic_refresh(
        repository_id,
        workspace_root,
        plan.snapshot_plan.snapshot_id(),
        &plan.semantic_refresh,
        semantic_runtime,
        credentials,
        executor,
        storage_session,
        on_file_progress,
    );
    let mut runs = locks.index();
    runs.snapshot_to_embed = None;
    // Another run may have reported this snapshot as the current one.
    let is_ours = runs.turns == turn + 1;
    let stored = build.and_then(|build| {
        store_semantic_refresh(
            repository_id,
            plan.snapshot_plan.snapshot_id(),
            &plan.semantic_refresh,
            &build.records,
            storage_session,
        )?;
        Ok(build.skipped)
    });
    let skipped = stored.map_err(|err| {
        let semantic_error = wrap_index_phase_error(IndexExecutionPhase::SemanticRefresh, err);
        if is_ours
            && plan.snapshot_plan.rollback_on_semantic_failure()
            && let Err(rollback_err) =
                execute_snapshot_rollback_phase(storage_session, plan.snapshot_plan.snapshot_id())
        {
            return FriggError::Internal(format!(
                "{semantic_error}; {}",
                wrap_index_phase_error(IndexExecutionPhase::RollbackManifestSnapshot, rollback_err,)
            ));
        }
        semantic_error
    })?;
    Ok((skipped, runs))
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
    runs: &IndexRuns,
) -> FriggResult<usize> {
    let deleted = storage_session
        .prune_repository_snapshots(
            repository_id,
            plan.retained_manifest_snapshots,
            runs.snapshot_to_embed.as_deref(),
        )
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
