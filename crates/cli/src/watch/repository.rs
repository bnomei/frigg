//! Repository-scoped watch helpers: root identity, path filtering, and startup freshness probes
//! that decide whether the supervisor should queue an initial index after a lease is acquired.

use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::SystemTime;

use crate::domain::{FriggError, FriggResult};
use crate::manifest_validation::ValidatedManifestCandidateCache;
use crate::mcp::workspace_registry::AttachedWorkspace;
use crate::settings::{FriggConfig, SemanticRuntimeConfig, SemanticRuntimeCredentials};
use crate::storage::{
    PROVENANCE_STORAGE_DB_FILE, PROVENANCE_STORAGE_DIR, Storage, resolve_provenance_db_path,
};

use super::scheduler::WatchRefreshClass;
use crate::workspace_ignores::{
    WorkspaceIgnoreMatcher, build_root_ignore_matcher, is_ignore_rule_file,
};

/// Creation time of a directory, where the file system knows it. A directory that was deleted and
/// created again has the old path, but a watcher of the old one does not see it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DirectoryIdentity(Option<SystemTime>);

impl DirectoryIdentity {
    pub(crate) fn of(root: &Path) -> Option<Self> {
        let metadata = std::fs::metadata(root).ok()?;
        metadata.is_dir().then(|| Self(metadata.created().ok()))
    }

    /// The identity to remember for a repository that is opened. In a container, the first change
    /// to a directory of the image gives it a new creation time, and Frigg makes that change when
    /// it creates `.frigg`. Setting the permissions it already has is such a change too. Creating
    /// `.frigg` this early instead would make calls fail that find no database in it.
    pub(crate) fn of_opened(root: &Path) -> Option<Self> {
        let is_indexed = resolve_provenance_db_path(root).is_ok_and(|database| database.is_file());
        if !is_indexed && let Ok(metadata) = std::fs::metadata(root) {
            let _ = std::fs::set_permissions(root, metadata.permissions());
        }
        Self::of(root)
    }
}

#[derive(Debug, Clone)]
pub(super) struct WatchedRepository {
    /// Names the root inside this process. Every lease, queue and task is keyed by it.
    pub repository_id: String,
    /// Names the rows inside `db_path`. Other repositories can have the same one.
    pub storage_repository_id: String,
    pub root: PathBuf,
    pub directory: Option<DirectoryIdentity>,
    pub canonical_root: Option<PathBuf>,
    pub root_ignore_matcher: WorkspaceIgnoreMatcher,
    pub db_path: PathBuf,
}

pub(super) fn watched_repository_for_root(
    repository_id: String,
    storage_repository_id: String,
    root: PathBuf,
    db_path: PathBuf,
) -> FriggResult<WatchedRepository> {
    Ok(WatchedRepository {
        repository_id,
        storage_repository_id,
        directory: DirectoryIdentity::of_opened(&root),
        canonical_root: root.canonicalize().ok(),
        root_ignore_matcher: build_root_ignore_matcher(&root),
        root,
        db_path,
    })
}

pub(super) fn watched_repository_for_workspace(
    workspace: &AttachedWorkspace,
) -> FriggResult<WatchedRepository> {
    watched_repository_for_root(
        workspace.repository_id.clone(),
        workspace.runtime_repository_id.clone(),
        workspace.root.clone(),
        workspace.db_path.clone(),
    )
}

#[allow(dead_code)]
pub(super) fn build_watched_repositories(
    config: &FriggConfig,
) -> FriggResult<Vec<WatchedRepository>> {
    config
        .repositories()
        .into_iter()
        .map(|repository| {
            let root = PathBuf::from(&repository.root_path);
            let db_path = resolve_provenance_db_path(&root)?;
            let repository_id = repository.repository_id.0;
            watched_repository_for_root(repository_id.clone(), repository_id, root, db_path)
        })
        .collect()
}

#[cfg(test)]
pub(super) fn latest_manifest_is_valid(repository: &WatchedRepository) -> FriggResult<bool> {
    let storage = Storage::new(&repository.db_path);
    let latest = storage.load_latest_manifest_for_repository(&repository.storage_repository_id)?;
    let Some(snapshot) = latest else {
        return Ok(false);
    };
    Ok(
        crate::manifest_validation::validate_manifest_snapshot_for_root(
            &repository.root,
            &snapshot,
        )
        .is_some(),
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct StartupRefreshStatus {
    pub should_refresh: bool,
    pub reason: &'static str,
    pub snapshot_id: Option<String>,
    pub refresh_class: Option<WatchRefreshClass>,
}

pub(super) fn startup_refresh_status(
    repository: &WatchedRepository,
    semantic_runtime: &SemanticRuntimeConfig,
    credentials: &SemanticRuntimeCredentials,
    validated_manifest_candidate_cache: &Arc<RwLock<ValidatedManifestCandidateCache>>,
) -> FriggResult<StartupRefreshStatus> {
    semantic_runtime
        .validate_startup(credentials)
        .map_err(|err| FriggError::InvalidInput(format!("{err}")))?;
    let storage = Storage::new(&repository.db_path);
    let freshness = crate::manifest_validation::repository_freshness_status(
        &storage,
        &repository.storage_repository_id,
        &repository.root,
        semantic_runtime,
        validated_manifest_candidate_cache,
        |path| should_ignore_watch_path(repository, path),
    )?;
    let missing_retrieval_projection_families = if matches!(
        freshness.manifest,
        crate::manifest_validation::RepositoryManifestFreshness::Ready
    ) {
        freshness
            .snapshot_id
            .as_deref()
            .map(|snapshot_id| {
                storage.stale_or_missing_retrieval_projection_families_for_repository_snapshot(
                    &repository.storage_repository_id,
                    snapshot_id,
                    &crate::searcher::required_retrieval_projection_versions(),
                    &crate::searcher::current_scip_key(&repository.root),
                )
            })
            .transpose()?
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    if !missing_retrieval_projection_families.is_empty() {
        return Ok(StartupRefreshStatus {
            should_refresh: true,
            reason: "manifest_snapshot_missing_retrieval_projections",
            snapshot_id: freshness.snapshot_id,
            refresh_class: Some(WatchRefreshClass::ManifestFast),
        });
    }
    Ok(StartupRefreshStatus {
        should_refresh: freshness.should_refresh_watch(),
        reason: freshness.watch_reason(),
        snapshot_id: freshness.snapshot_id,
        refresh_class: match freshness.manifest {
            crate::manifest_validation::RepositoryManifestFreshness::MissingSnapshot
            | crate::manifest_validation::RepositoryManifestFreshness::StaleSnapshot => {
                Some(WatchRefreshClass::ManifestFast)
            }
            crate::manifest_validation::RepositoryManifestFreshness::Ready => matches!(
                freshness.semantic,
                crate::manifest_validation::RepositorySemanticFreshness::MissingForActiveModel
            )
            .then_some(WatchRefreshClass::SemanticFollowup),
        },
    })
}

pub(super) fn repository_for_path<'a>(
    repositories: impl IntoIterator<Item = &'a WatchedRepository>,
    path: &Path,
) -> Option<&'a WatchedRepository> {
    repositories
        .into_iter()
        .filter(|repository| repository_relative_watch_path(repository, path).is_some())
        .max_by_key(|repository| repository.root.components().count())
}

pub(super) fn repository_relative_watch_path<'a>(
    repository: &'a WatchedRepository,
    path: &'a Path,
) -> Option<PathBuf> {
    if !path.is_absolute() {
        return Some(path.to_path_buf());
    }

    if let Ok(relative) = path.strip_prefix(&repository.root) {
        return Some(relative.to_path_buf());
    }

    if let Some(canonical_root) = repository.canonical_root.as_deref() {
        if let Ok(relative) = path.strip_prefix(canonical_root) {
            return Some(relative.to_path_buf());
        }
        if let Ok(canonical_path) = path.canonicalize()
            && let Ok(relative) = canonical_path.strip_prefix(canonical_root)
        {
            return Some(relative.to_path_buf());
        }
    }

    None
}

/// A watcher may report the removal of `.frigg` without reporting each file in it.
pub(super) fn is_database_or_parent(repository: &WatchedRepository, path: &Path) -> bool {
    if !path.ends_with(PROVENANCE_STORAGE_DIR) && !path.ends_with(PROVENANCE_STORAGE_DB_FILE) {
        return false;
    }
    repository_relative_watch_path(repository, path).is_some_and(|relative| {
        let dir = Path::new(PROVENANCE_STORAGE_DIR);
        relative == dir || relative == dir.join(PROVENANCE_STORAGE_DB_FILE)
    })
}

pub(super) fn should_ignore_watch_path(repository: &WatchedRepository, path: &Path) -> bool {
    let Some(relative) = repository_relative_watch_path(repository, path) else {
        return true;
    };
    let Some(component) = relative.components().next() else {
        return false;
    };
    if is_root_generated_scip_artifact(relative.as_path()) {
        return true;
    }
    let component = component.as_os_str().to_string_lossy();
    if matches!(component.as_ref(), ".frigg" | ".git" | "target") {
        return true;
    }
    if is_ignore_rule_file(path) {
        return false;
    }

    crate::workspace_ignores::should_ignore_runtime_path(
        &repository.root,
        &relative,
        Some(&repository.root_ignore_matcher),
    )
}

fn is_root_generated_scip_artifact(relative: &Path) -> bool {
    if relative.components().count() != 1 {
        return false;
    }
    let Some(file_name) = relative.file_name().and_then(|value| value.to_str()) else {
        return false;
    };
    let lower = file_name.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "index.scip"
            | "output.scip"
            | "scip.index.scip"
            | "rust.scip"
            | "go.scip"
            | "typescript.scip"
            | "php.scip"
            | "python.scip"
            | "kotlin.scip"
    ) || (lower.starts_with(".frigg-index-backup-") && lower.ends_with(".scip"))
}
