//! Watch supervisor: leases repository roots to MCP sessions, dispatches debounced index work,
//! and uses per-repository epochs to drop stale completions after a lease is released.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, RwLock};
use std::time::Duration;

use notify::{Config, ErrorKind, Event, EventKindMask, RecommendedWatcher, RecursiveMode, Watcher};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio::time::{Instant, MissedTickBehavior};
use tracing::{info, warn};

use crate::domain::{FriggError, FriggResult};
use crate::indexer::{
    IndexMode, IndexPlan, IndexProgressEvent, IndexSummary,
    index_repository_with_runtime_config_and_dirty_paths_and_progress_and_commit_callback,
};
use crate::manifest_validation::ValidatedManifestCandidateCache;
use crate::mcp::types::{RuntimeTaskKind, RuntimeTaskStatus};
use crate::mcp::workspace_registry::AttachedWorkspace;
use crate::mcp::{RuntimeTaskGuard, RuntimeTaskRegistry};
use crate::settings::{
    FriggConfig, RuntimeTransportKind, SemanticRuntimeConfig, SemanticRuntimeCredentials,
};

use super::repository::{
    DirectoryIdentity, WatchedRepository, is_database_or_parent, repository_for_path,
    repository_relative_watch_path, should_ignore_watch_path, startup_refresh_status,
    watched_repository_for_workspace,
};
use super::scheduler::{
    ScheduledRefresh, WatchRefreshClass, WatchRepositoryQueueSnapshot, WatchSchedulerState,
};

const WATCH_TICK_MS: u64 = 50;
const MAX_COMMANDS_AT_ONCE: usize = 4096;
/// How long a repository with too many directories to watch is refused before Frigg tries again.
const WATCH_LIMIT_RETRY: Duration = Duration::from_secs(60);
const WATCH_INDEX_WORKER_PANIC_MESSAGE: &str = "watch index worker panicked";
const WATCH_STALE_DISPATCH_EPOCH_MESSAGE: &str =
    "watch index dispatch epoch stale after lease release";

/// Why MCP caches of a repository are out of date. Paths are repository-relative when available.
#[derive(Debug, Clone, Copy)]
pub enum RepositoryCacheInvalidation<'a> {
    /// These files changed. The stored index is still the same.
    FilesChanged(&'a [String]),
    /// An index run ended that took up these files. Without files it changed nothing.
    IndexChanged(&'a [String]),
    /// Nobody knows what changed: file events were lost or a refresh failed.
    Unknown,
}

/// Callback invoked with a repository id when watched files or their index change.
pub type RepositoryCacheInvalidationCallback =
    Arc<dyn Fn(&str, RepositoryCacheInvalidation<'_>) + Send + Sync + 'static>;

fn startup_refresh_error_blocks_retry(error: &FriggError) -> bool {
    matches!(error, FriggError::InvalidInput(_))
}

/// Callback invoked for user-facing watch progress events.
pub type WatchEventReporter = Arc<dyn Fn(WatchEvent) + Send + Sync + 'static>;

/// User-facing watch lifecycle and index-progress events emitted by the shared supervisor.
#[derive(Debug, Clone)]
pub enum WatchEvent {
    RuntimeStarted {
        watch_mode: String,
        transport: RuntimeTransportKind,
        debounce_ms: u64,
        retry_ms: u64,
    },
    RuntimeDisabled {
        watch_mode: String,
        transport: RuntimeTransportKind,
    },
    LeaseAcquired {
        repository_id: String,
        lease_count: usize,
        root: PathBuf,
    },
    LeaseReleased {
        repository_id: String,
        remaining: usize,
        root: Option<PathBuf>,
    },
    PathAccepted {
        repository_id: String,
        path: PathBuf,
    },
    StartupFresh {
        repository_id: String,
        root: PathBuf,
        snapshot_id: Option<String>,
    },
    RefreshQueued {
        repository_id: String,
        root: PathBuf,
        refresh_class: &'static str,
        reason: String,
        snapshot_id: Option<String>,
        debounce_ms: Option<u64>,
    },
    RefreshStarting {
        repository_id: String,
        root: PathBuf,
        refresh_class: &'static str,
        debounce_ms: u64,
        sampled_paths: usize,
    },
    RefreshDeferred {
        repository_id: String,
        root: PathBuf,
        refresh_class: &'static str,
        reason: &'static str,
        retry_ms: u128,
    },
    IndexPlan {
        repository_id: String,
        refresh_class: &'static str,
        plan: IndexPlan,
    },
    IndexProgress {
        repository_id: String,
        refresh_class: &'static str,
        progress: IndexProgressEvent,
    },
    RefreshSucceeded {
        repository_id: String,
        root: PathBuf,
        refresh_class: &'static str,
        summary: IndexSummary,
    },
    RefreshFailed {
        repository_id: String,
        root: PathBuf,
        refresh_class: &'static str,
        retry_ms: u128,
        error: String,
    },
    RefreshBlocked {
        repository_id: String,
        root: PathBuf,
        refresh_class: &'static str,
        reason: &'static str,
        error: String,
    },
    StaleCompletionIgnored {
        repository_id: String,
        refresh_class: &'static str,
        completion_epoch: u64,
        current_epoch: u64,
    },
    NotifyDropped {
        error: String,
    },
}

fn report_watch_event(reporter: &Option<WatchEventReporter>, event: WatchEvent) {
    if let Some(reporter) = reporter {
        reporter(event);
    }
}

enum SupervisorCommand {
    PathsChanged(BTreeSet<PathBuf>),
    NotifyDropped {
        error: String,
    },
    LeaseAcquired {
        repository: WatchedRepository,
    },
    LeaseReleased {
        repository_id: String,
    },
    IndexCompleted {
        repository_id: String,
        epoch: u64,
        class: WatchRefreshClass,
        result: Result<crate::indexer::IndexSummary, WatchRefreshFailure>,
    },
}

impl From<notify::Result<Event>> for SupervisorCommand {
    fn from(result: notify::Result<Event>) -> Self {
        match result {
            // The queue of the system was full, and the event cannot name the changes that were lost.
            Ok(event) if event.need_rescan() => Self::NotifyDropped {
                error: "the system dropped file events".to_owned(),
            },
            Ok(event) => Self::PathsChanged(event.paths.into_iter().collect()),
            Err(error) => Self::NotifyDropped {
                error: error.to_string(),
            },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WatchRefreshFailureKind {
    Retryable,
    StorageSchemaIncompatible,
    /// The run was to make an index where there was none.
    NoIndex,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct WatchRefreshFailure {
    message: String,
    kind: WatchRefreshFailureKind,
}

impl WatchRefreshFailure {
    fn from_error(error: FriggError) -> Self {
        let kind = if matches!(&error, FriggError::StorageSchemaIncompatible { .. }) {
            WatchRefreshFailureKind::StorageSchemaIncompatible
        } else {
            WatchRefreshFailureKind::Retryable
        };
        Self {
            message: error.to_string(),
            kind,
        }
    }

    /// Why the run is not repeated before a file changes.
    fn blocked_reason(&self) -> Option<&'static str> {
        match self.kind {
            WatchRefreshFailureKind::Retryable => None,
            WatchRefreshFailureKind::StorageSchemaIncompatible => {
                Some("storage_schema_incompatible")
            }
            WatchRefreshFailureKind::NoIndex => Some("no_index"),
        }
    }
}

#[derive(Debug, Default)]
struct RepositoryEpochs {
    epochs: BTreeMap<String, u64>,
}

impl RepositoryEpochs {
    fn ensure(&mut self, repository_id: &str) {
        self.epochs.entry(repository_id.to_owned()).or_insert(0);
    }

    fn bump(&mut self, repository_id: &str) {
        self.epochs
            .entry(repository_id.to_owned())
            .and_modify(|epoch| *epoch = epoch.wrapping_add(1))
            .or_insert(0);
    }

    fn current(&self, repository_id: &str) -> u64 {
        self.epochs.get(repository_id).copied().unwrap_or(0)
    }
}

fn watch_dispatch_epoch_is_stale(
    epochs: &RepositoryEpochs,
    repository_id: &str,
    dispatch_epoch: u64,
) -> bool {
    epochs.current(repository_id) != dispatch_epoch
}

fn abort_watch_index_plan_if_dispatch_epoch_stale(
    epochs: &RepositoryEpochs,
    repository_id: &str,
    dispatch_epoch: u64,
) -> FriggResult<()> {
    if watch_dispatch_epoch_is_stale(epochs, repository_id, dispatch_epoch) {
        return Err(FriggError::Internal(
            WATCH_STALE_DISPATCH_EPOCH_MESSAGE.to_owned(),
        ));
    }
    Ok(())
}

fn should_invalidate_watch_worker_cache(
    epochs: &RepositoryEpochs,
    repository_id: &str,
    dispatch_epoch: u64,
) -> bool {
    !watch_dispatch_epoch_is_stale(epochs, repository_id, dispatch_epoch)
}

/// Lease snapshot for a repository root watched by the shared supervisor.
#[derive(Debug, Clone, Copy, Default)]
pub struct WatchLeaseStatus {
    /// At least one session currently holds a watch lease for this repository.
    pub active: bool,
    /// Number of concurrent lease holders; zero means the root can be unwatched.
    pub lease_count: usize,
}

/// Shared filesystem watch supervisor for long-lived runtimes. It leases repository watches to
/// sessions so multiple clients can benefit from incremental freshness without duplicate watchers.
pub struct WatchRuntime {
    watcher: Mutex<RecommendedWatcher>,
    /// Repositories with more directories than the system lets Frigg watch. Each try walks them
    /// until the limit, which can take seconds, and every call needs the watch.
    beyond_watch_limit: Mutex<BTreeMap<String, (Option<DirectoryIdentity>, Instant)>>,
    repositories: Arc<RwLock<BTreeMap<String, WatchedRepository>>>,
    lease_counts: Arc<RwLock<BTreeMap<String, usize>>>,
    /// Dual-class queue depth / dirty hints for agents (EXP-hotpath-queue D). No third class.
    queue_snapshots: Arc<RwLock<BTreeMap<String, WatchRepositoryQueueSnapshot>>>,
    validated_manifest_candidate_cache: Arc<RwLock<ValidatedManifestCandidateCache>>,
    supervisor_handle: JoinHandle<()>,
    command_tx: mpsc::UnboundedSender<SupervisorCommand>,
    reporter: Option<WatchEventReporter>,
}

impl WatchRuntime {
    /// Registers a watch lease for one attached workspace and queues startup refresh on first
    /// holder. Returns whether the directory has replaced one that was watched before, which makes
    /// everything known about the repository wrong.
    pub(crate) fn acquire_lease(&self, workspace: &AttachedWorkspace) -> FriggResult<bool> {
        let mut watcher = self.lock_watcher();
        let is_replacement = self.watch_current_directory(&mut watcher, workspace)?;
        let lease_count = self.lease_status(&workspace.repository_id).lease_count + 1;
        self.set_lease_count(&workspace.repository_id, lease_count);
        drop(watcher);

        report_watch_event(
            &self.reporter,
            WatchEvent::LeaseAcquired {
                repository_id: workspace.repository_id.clone(),
                lease_count,
                root: workspace.root.clone(),
            },
        );
        Ok(is_replacement)
    }

    /// Does for the holder of a lease what [`Self::acquire_lease`] does for a new one when the
    /// directory was deleted and created again.
    pub(crate) fn renew_lease(&self, workspace: &AttachedWorkspace) -> FriggResult<bool> {
        // Every call asks this. It must not wait for a watch that starts on another repository.
        if self.watches_current_directory(workspace) {
            return Ok(false);
        }
        let mut watcher = self.lock_watcher();
        if !self.lease_status(&workspace.repository_id).active {
            return Ok(false);
        }
        self.watch_current_directory(&mut watcher, workspace)
    }

    fn watches_current_directory(&self, workspace: &AttachedWorkspace) -> bool {
        let directory = DirectoryIdentity::of(&workspace.root);
        self.repositories
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(&workspace.repository_id)
            .is_some_and(|watched| watched.directory == directory)
    }

    fn watch_current_directory(
        &self,
        watcher: &mut RecommendedWatcher,
        workspace: &AttachedWorkspace,
    ) -> FriggResult<bool> {
        if self.watches_current_directory(workspace) {
            return Ok(false);
        }
        let is_replacement = self.lease_status(&workspace.repository_id).active;
        if is_replacement {
            self.stop_watching(watcher, &workspace.repository_id);
        }

        let repository = watched_repository_for_workspace(workspace)?;
        self.start_watching(watcher, &repository).map_err(|error| {
            FriggError::Internal(format!(
                "failed to register watcher for root {}: {error}",
                repository.root.display()
            ))
        })?;
        self.set_watched(&repository.root, true);
        self.repositories
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(repository.repository_id.clone(), repository.clone());
        let _ = self
            .command_tx
            .send(SupervisorCommand::LeaseAcquired { repository });
        Ok(is_replacement)
    }

    fn start_watching(
        &self,
        watcher: &mut impl Watcher,
        repository: &WatchedRepository,
    ) -> Result<(), String> {
        const TOO_MANY_DIRECTORIES: &str = "it has more directories than the system lets a \
            program watch. Raise the limit, on Linux `fs.inotify.max_user_watches`, or start \
            Frigg with `--watch-mode off`";
        let mut beyond_limit = self
            .beyond_watch_limit
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some((directory, since)) = beyond_limit.get(&repository.repository_id)
            && *directory == repository.directory
            && since.elapsed() < WATCH_LIMIT_RETRY
        {
            return Err(TOO_MANY_DIRECTORIES.to_owned());
        }
        beyond_limit.remove(&repository.repository_id);
        let Err(error) = watcher.watch(&repository.root, RecursiveMode::Recursive) else {
            return Ok(());
        };
        // The directories that it reached stay watched. They would use up the limit, which all
        // programs of the user share.
        let _ = watcher.unwatch(&repository.root);
        if !matches!(error.kind, ErrorKind::MaxFilesWatch) {
            return Err(error.to_string());
        }
        beyond_limit.insert(
            repository.repository_id.clone(),
            (repository.directory.clone(), Instant::now()),
        );
        Err(TOO_MANY_DIRECTORIES.to_owned())
    }

    /// Releases one watch lease and unregisters the watcher when the last holder drops.
    pub(crate) fn release_lease(&self, repository_id: &str) -> usize {
        let mut watcher = self.lock_watcher();
        let Some(remaining) = self.lease_status(repository_id).lease_count.checked_sub(1) else {
            return 0;
        };
        self.set_lease_count(repository_id, remaining);
        let root = if remaining == 0 {
            self.stop_watching(&mut watcher, repository_id)
        } else {
            self.repositories
                .read()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .get(repository_id)
                .map(|repository| repository.root.clone())
        };
        drop(watcher);

        report_watch_event(
            &self.reporter,
            WatchEvent::LeaseReleased {
                repository_id: repository_id.to_owned(),
                remaining,
                root,
            },
        );
        remaining
    }

    /// Returns the root that was watched.
    fn stop_watching(
        &self,
        watcher: &mut RecommendedWatcher,
        repository_id: &str,
    ) -> Option<PathBuf> {
        let root = self
            .repositories
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(repository_id)
            .map(|repository| repository.root);
        if let Some(root) = &root {
            self.set_watched(root, false);
        }
        if let Some(root) = &root
            && let Err(error) = watcher.unwatch(root)
            // The system ends the watch of a directory that is deleted.
            && !matches!(error.kind, ErrorKind::WatchNotFound)
        {
            warn!(
                repository_id,
                root = %root.display(),
                error = %error,
                "built-in watch mode failed to unregister workspace root"
            );
        }
        let _ = self.command_tx.send(SupervisorCommand::LeaseReleased {
            repository_id: repository_id.to_owned(),
        });
        root
    }

    /// Whoever changes a lease holds this lock until the watch and the supervisor know about it.
    /// Otherwise a lease that is taken while the last one ends loses its new watch.
    fn lock_watcher(&self) -> MutexGuard<'_, RecommendedWatcher> {
        self.watcher
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn set_lease_count(&self, repository_id: &str, lease_count: usize) {
        let mut lease_counts = self
            .lease_counts
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if lease_count == 0 {
            lease_counts.remove(repository_id);
        } else {
            lease_counts.insert(repository_id.to_owned(), lease_count);
        }
    }

    fn set_watched(&self, root: &std::path::Path, watched: bool) {
        self.validated_manifest_candidate_cache
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .set_watched(root, watched);
    }

    /// Returns whether a repository root currently has active watch leases.
    pub(crate) fn lease_status(&self, repository_id: &str) -> WatchLeaseStatus {
        let lease_count = self
            .lease_counts
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(repository_id)
            .copied()
            .unwrap_or(0);
        WatchLeaseStatus {
            active: lease_count > 0,
            lease_count,
        }
    }

    /// Dual-class queue snapshot for a repository (pending/in-flight units + dirty hint count).
    ///
    /// Used by MCP `runtime.watch_status` so agents can choose `wait_watch` vs
    /// `use_live_disk_for_touched_files` without inventing a third hot-path class.
    pub(crate) fn queue_status(&self, repository_id: &str) -> Option<WatchRepositoryQueueSnapshot> {
        self.queue_snapshots
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(repository_id)
            .cloned()
    }

    /// Test helper: install a dual-class queue snapshot without driving notify events.
    #[cfg(test)]
    pub(crate) fn test_set_queue_snapshot(
        &self,
        repository_id: &str,
        snapshot: WatchRepositoryQueueSnapshot,
    ) {
        self.queue_snapshots
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(repository_id.to_owned(), snapshot);
    }

    /// Test helper: set lease count without registering a filesystem watcher root.
    #[cfg(test)]
    pub(crate) fn test_set_lease_count(&self, repository_id: &str, lease_count: usize) {
        self.set_lease_count(repository_id, lease_count);
    }

    #[cfg(test)]
    pub(crate) fn inject_test_event(&self, event: Event) {
        let _ = self.command_tx.send(Ok(event).into());
    }

    #[cfg(test)]
    pub(crate) fn inject_test_notify_dropped(&self, error: impl Into<String>) {
        let _ = self.command_tx.send(SupervisorCommand::NotifyDropped {
            error: error.into(),
        });
    }
}

impl Drop for WatchRuntime {
    fn drop(&mut self) {
        self.supervisor_handle.abort();
    }
}

/// Starts the shared watch supervisor only when the resolved runtime profile makes incremental
/// freshness worthwhile.
pub fn maybe_start_watch_runtime(
    config: &FriggConfig,
    transport: RuntimeTransportKind,
    task_registry: Arc<RwLock<RuntimeTaskRegistry>>,
    validated_manifest_candidate_cache: Arc<RwLock<ValidatedManifestCandidateCache>>,
    repository_cache_invalidation_callback: Option<RepositoryCacheInvalidationCallback>,
) -> FriggResult<Option<WatchRuntime>> {
    maybe_start_watch_runtime_with_reporter(
        config,
        transport,
        task_registry,
        validated_manifest_candidate_cache,
        repository_cache_invalidation_callback,
        None,
    )
}

/// Starts the shared watch supervisor with an optional user-facing event reporter.
pub fn maybe_start_watch_runtime_with_reporter(
    config: &FriggConfig,
    transport: RuntimeTransportKind,
    task_registry: Arc<RwLock<RuntimeTaskRegistry>>,
    validated_manifest_candidate_cache: Arc<RwLock<ValidatedManifestCandidateCache>>,
    repository_cache_invalidation_callback: Option<RepositoryCacheInvalidationCallback>,
    reporter: Option<WatchEventReporter>,
) -> FriggResult<Option<WatchRuntime>> {
    config.watch.validate()?;

    if !config.watch.enabled_for_transport(transport) {
        info!(
            watch_mode = %config.watch.mode.as_str(),
            transport = ?transport,
            "built-in watch mode disabled for resolved transport"
        );
        report_watch_event(
            &reporter,
            WatchEvent::RuntimeDisabled {
                watch_mode: config.watch.mode.as_str().to_owned(),
                transport,
            },
        );
        return Ok(None);
    }

    let repositories = Arc::new(RwLock::new(BTreeMap::new()));
    let lease_counts = Arc::new(RwLock::new(BTreeMap::new()));
    let queue_snapshots = Arc::new(RwLock::new(BTreeMap::new()));
    let (command_tx, command_rx) = mpsc::unbounded_channel();
    let callback_tx = command_tx.clone();
    // Without access events. Linux would report every file that Frigg opens itself, and each write
    // is reported as a modification before the file is closed.
    let events = Config::default().with_event_kinds(EventKindMask::CORE);
    let watcher = RecommendedWatcher::new(
        move |result: notify::Result<Event>| {
            let _ = callback_tx.send(result.into());
        },
        events,
    )
    .map_err(|err| FriggError::Internal(format!("failed to create filesystem watcher: {err}")))?;

    let watch_config = config.watch.clone();
    let semantic_runtime = config.semantic_runtime.clone();
    let semantic_credentials = SemanticRuntimeCredentials::from_process_env();
    let supervisor_handle = tokio::spawn(run_supervisor(
        Arc::clone(&repositories),
        Arc::clone(&queue_snapshots),
        watch_config,
        semantic_runtime,
        semantic_credentials,
        task_registry,
        Arc::clone(&validated_manifest_candidate_cache),
        repository_cache_invalidation_callback,
        reporter.clone(),
        command_rx,
        command_tx.clone(),
    ));
    report_watch_event(
        &reporter,
        WatchEvent::RuntimeStarted {
            watch_mode: config.watch.mode.as_str().to_owned(),
            transport,
            debounce_ms: config.watch.debounce_ms,
            retry_ms: config.watch.retry_ms,
        },
    );

    Ok(Some(WatchRuntime {
        watcher: Mutex::new(watcher),
        beyond_watch_limit: Mutex::default(),
        repositories,
        lease_counts,
        queue_snapshots,
        validated_manifest_candidate_cache,
        supervisor_handle,
        command_tx,
        reporter,
    }))
}

fn publish_scheduler_queue_snapshots(
    scheduler: &WatchSchedulerState,
    queue_snapshots: &Arc<RwLock<BTreeMap<String, WatchRepositoryQueueSnapshot>>>,
) {
    let mut guard = queue_snapshots
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    scheduler.publish_queue_snapshots(&mut guard);
}

#[allow(clippy::too_many_arguments)]
async fn run_supervisor(
    repositories: Arc<RwLock<BTreeMap<String, WatchedRepository>>>,
    queue_snapshots: Arc<RwLock<BTreeMap<String, WatchRepositoryQueueSnapshot>>>,
    watch_config: crate::settings::WatchConfig,
    semantic_runtime: SemanticRuntimeConfig,
    semantic_credentials: SemanticRuntimeCredentials,
    task_registry: Arc<RwLock<RuntimeTaskRegistry>>,
    validated_manifest_candidate_cache: Arc<RwLock<ValidatedManifestCandidateCache>>,
    repository_cache_invalidation_callback: Option<RepositoryCacheInvalidationCallback>,
    reporter: Option<WatchEventReporter>,
    mut command_rx: mpsc::UnboundedReceiver<SupervisorCommand>,
    command_tx: mpsc::UnboundedSender<SupervisorCommand>,
) {
    let debounce = Duration::from_millis(watch_config.debounce_ms);
    let retry = Duration::from_millis(watch_config.retry_ms);
    let mut scheduler = WatchSchedulerState::with_concurrency_limits(
        0,
        watch_config.manifest_fast_concurrency,
        watch_config.semantic_followup_concurrency,
    );
    let repository_epochs = Arc::new(Mutex::new(RepositoryEpochs::default()));
    let mut ticker = tokio::time::interval(Duration::from_millis(WATCH_TICK_MS));
    ticker.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let mut received = VecDeque::new();

    loop {
        tokio::select! {
            maybe_command = next_command(&mut received, &mut command_rx) => {
                let Some(command) = maybe_command else {
                    break;
                };
                let now = Instant::now();
                match command {
                    SupervisorCommand::PathsChanged(paths) => handle_changed_paths(
                        &repositories,
                        &mut scheduler,
                        &validated_manifest_candidate_cache,
                        repository_cache_invalidation_callback.as_ref(),
                        paths,
                        now,
                        debounce,
                        &reporter,
                    ),
                    SupervisorCommand::NotifyDropped { error } => handle_notify_dropped(
                        &repositories,
                        &mut scheduler,
                        &validated_manifest_candidate_cache,
                        repository_cache_invalidation_callback.as_ref(),
                        error,
                        now,
                        debounce,
                        &reporter,
                    ),
                    SupervisorCommand::LeaseAcquired { repository } => {
                        repository_epochs
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner())
                            .ensure(&repository.repository_id);
                        scheduler.add_repository(&repository.repository_id);
                        scheduler.notice_database(
                            &repository.repository_id,
                            repository.db_path.is_file(),
                        );
                        queue_startup_refresh_if_needed(
                            &repository,
                            &mut scheduler,
                            now,
                            &semantic_runtime,
                            &semantic_credentials,
                            &validated_manifest_candidate_cache,
                            watch_config.debounce_ms,
                            &reporter,
                        );
                    }
                    SupervisorCommand::LeaseReleased { repository_id } => {
                        repository_epochs
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner())
                            .bump(&repository_id);
                        scheduler.remove_repository(&repository_id);
                    }
                    SupervisorCommand::IndexCompleted {
                        repository_id,
                        epoch,
                        class,
                        result,
                    } => {
                        let current_epoch = repository_epochs
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner())
                            .current(&repository_id);
                        if epoch != current_epoch {
                            warn!(
                                repository_id = %repository_id,
                                refresh_class = %class.as_str(),
                                completion_epoch = epoch,
                                current_epoch,
                                "built-in watch mode ignoring stale index completion"
                            );
                            report_watch_event(
                                &reporter,
                                WatchEvent::StaleCompletionIgnored {
                                    repository_id: repository_id.clone(),
                                    refresh_class: class.as_str(),
                                    completion_epoch: epoch,
                                    current_epoch,
                                },
                            );
                            invalidate_caches_for_stale_completion(
                                &repository_id,
                                &result,
                                repository_cache_invalidation_callback.as_ref(),
                            );
                        } else {
                            handle_index_completed(
                                &repositories,
                                &mut scheduler,
                                &repository_id,
                                class,
                                result,
                                &validated_manifest_candidate_cache,
                                repository_cache_invalidation_callback.as_ref(),
                                now,
                                retry,
                                &semantic_runtime,
                                &semantic_credentials,
                                &reporter,
                            );
                        }
                    }
                }
                // Counting dirty paths visits all of them, so a burst publishes once at its end.
                if received.is_empty() && command_rx.is_empty() {
                    publish_scheduler_queue_snapshots(&scheduler, &queue_snapshots);
                }
            }
            _ = ticker.tick() => {}
        }

        let now = Instant::now();
        if let Some(ScheduledRefresh {
            repository_id,
            class,
            ..
        }) = scheduler.next_ready_refresh(now)
        {
            let repository = repositories
                .read()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .get(&repository_id)
                .cloned();
            let Some(repository) = repository else {
                continue;
            };
            let task_guard = RuntimeTaskGuard::try_start_if_no_active_for_any_repository(
                Arc::clone(&task_registry),
                conflicting_task_kinds_for_class(class),
                &[repository.repository_id.as_str()],
                watch_task_kind_for_class(class),
                repository.repository_id.clone(),
                watch_task_phase_for_class(class),
                Some(format!(
                    "watch root {} class {}",
                    repository.root.display(),
                    class.as_str()
                )),
            );
            let mut task_guard = match task_guard {
                Ok(task_guard) => task_guard,
                Err(_) => {
                    let is_first_wait = scheduler.defer(&repository_id, class, now, retry);
                    publish_scheduler_queue_snapshots(&scheduler, &queue_snapshots);
                    if is_first_wait {
                        report_watch_event(
                            &reporter,
                            WatchEvent::RefreshDeferred {
                                repository_id: repository.repository_id.clone(),
                                root: repository.root.clone(),
                                refresh_class: class.as_str(),
                                reason: "active_task",
                                retry_ms: retry.as_millis(),
                            },
                        );
                    }
                    continue;
                }
            };
            let debounce_to_start_ms =
                scheduler.pending_age_ms(&repository.repository_id, class, now);
            let recent_paths = scheduler.mark_started(&repository_id, class);
            publish_scheduler_queue_snapshots(&scheduler, &queue_snapshots);
            let dispatch_epoch = repository_epochs
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .current(&repository.repository_id);
            info!(
                repository_id = %repository.repository_id,
                root = %repository.root.display(),
                refresh_class = %class.as_str(),
                debounce_ms = watch_config.debounce_ms,
                debounce_to_start_ms = debounce_to_start_ms,
                "built-in watch mode starting refresh"
            );
            report_watch_event(
                &reporter,
                WatchEvent::RefreshStarting {
                    repository_id: repository.repository_id.clone(),
                    root: repository.root.clone(),
                    refresh_class: class.as_str(),
                    debounce_ms: watch_config.debounce_ms,
                    sampled_paths: recent_paths.len(),
                },
            );
            let completion_tx = command_tx.clone();
            let semantic_runtime = semantic_runtime.clone();
            let semantic_credentials = semantic_credentials.clone();
            let repository_cache_invalidation_callback =
                repository_cache_invalidation_callback.clone();
            let reporter = reporter.clone();
            let worker_epochs = Arc::clone(&repository_epochs);
            // Side effect: blocking index runs off the supervisor tick loop.
            tokio::task::spawn_blocking(move || {
                let invalidation_epochs = Arc::clone(&worker_epochs);
                // A failed recovery waits for an edit. Startup and embeddings keep their own retry policy.
                let rebuilding = class == WatchRefreshClass::ManifestFast
                    && !recent_paths.is_empty()
                    && !repository.db_path.is_file();
                let mut result = run_caught_watch_index_work(|| match class {
                    WatchRefreshClass::ManifestFast => {
                        if rebuilding {
                            crate::storage::ensure_provenance_db_parent_dir(&repository.root)?;
                        }
                        let mut lexical_only_runtime = semantic_runtime.clone();
                        lexical_only_runtime.enabled = false;
                        let plan_reporter = reporter.clone();
                        let progress_reporter = reporter.clone();
                        let plan_repository_id = repository.repository_id.clone();
                        let commit_repository_id = repository.repository_id.clone();
                        let progress_repository_id = repository.repository_id.clone();
                        let plan_epochs = Arc::clone(&worker_epochs);
                        let commit_epochs = Arc::clone(&worker_epochs);
                        index_repository_with_runtime_config_and_dirty_paths_and_progress_and_commit_callback(
                            &repository.storage_repository_id,
                            &repository.root,
                            &repository.db_path,
                            IndexMode::ChangedOnly,
                            &lexical_only_runtime,
                            &semantic_credentials,
                            &recent_paths,
                            move |plan| {
                                report_watch_event(
                                    &plan_reporter,
                                    WatchEvent::IndexPlan {
                                        repository_id: plan_repository_id.clone(),
                                        refresh_class: class.as_str(),
                                        plan: plan.clone(),
                                    },
                                );
                                let epochs = plan_epochs
                                    .lock()
                                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                                abort_watch_index_plan_if_dispatch_epoch_stale(
                                    &epochs,
                                    &plan_repository_id,
                                    dispatch_epoch,
                                )
                            },
                            move |_plan| {
                                let epochs = commit_epochs
                                    .lock()
                                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                                abort_watch_index_plan_if_dispatch_epoch_stale(
                                    &epochs,
                                    &commit_repository_id,
                                    dispatch_epoch,
                                )
                            },
                            move |progress| {
                                report_watch_event(
                                    &progress_reporter,
                                    WatchEvent::IndexProgress {
                                        repository_id: progress_repository_id.clone(),
                                        refresh_class: class.as_str(),
                                        progress,
                                    },
                                );
                            },
                        )
                    }
                    WatchRefreshClass::SemanticFollowup => {
                        let plan_reporter = reporter.clone();
                        let progress_reporter = reporter.clone();
                        let plan_repository_id = repository.repository_id.clone();
                        let progress_repository_id = repository.repository_id.clone();
                        let plan_epochs = Arc::clone(&worker_epochs);
                        let commit_repository_id = repository.repository_id.clone();
                        let commit_epochs = Arc::clone(&worker_epochs);
                        index_repository_with_runtime_config_and_dirty_paths_and_progress_and_commit_callback(
                            &repository.storage_repository_id,
                            &repository.root,
                            &repository.db_path,
                            // Also when no embeddings exist yet. They need no second parse.
                            IndexMode::ChangedOnly,
                            &semantic_runtime,
                            &semantic_credentials,
                            &recent_paths,
                            move |plan| {
                                report_watch_event(
                                    &plan_reporter,
                                    WatchEvent::IndexPlan {
                                        repository_id: plan_repository_id.clone(),
                                        refresh_class: class.as_str(),
                                        plan: plan.clone(),
                                    },
                                );
                                let epochs = plan_epochs
                                    .lock()
                                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                                abort_watch_index_plan_if_dispatch_epoch_stale(
                                    &epochs,
                                    &plan_repository_id,
                                    dispatch_epoch,
                                )
                            },
                            move |_plan| {
                                let epochs = commit_epochs
                                    .lock()
                                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                                abort_watch_index_plan_if_dispatch_epoch_stale(
                                    &epochs,
                                    &commit_repository_id,
                                    dispatch_epoch,
                                )
                            },
                            move |progress| {
                                report_watch_event(
                                    &progress_reporter,
                                    WatchEvent::IndexProgress {
                                        repository_id: progress_repository_id.clone(),
                                        refresh_class: class.as_str(),
                                        progress,
                                    },
                                );
                            },
                        )
                    }
                });
                if let Err(failure) = &mut result
                    && rebuilding
                    && failure.kind == WatchRefreshFailureKind::Retryable
                {
                    failure.kind = WatchRefreshFailureKind::NoIndex;
                }
                let detail = match &result {
                    Ok(summary) => Some(format!(
                        "refresh_class={} snapshot={} files_changed={} files_deleted={} changed_paths={} deleted_paths={} duration_ms={}",
                        class.as_str(),
                        summary.snapshot_id,
                        summary.files_changed,
                        summary.files_deleted,
                        summary.changed_paths.len(),
                        summary.deleted_paths.len(),
                        summary.duration_ms
                    )),
                    Err(err) => Some(format!(
                        "refresh_class={} error={}",
                        class.as_str(),
                        err.message
                    )),
                };
                let status = if result.is_ok() {
                    RuntimeTaskStatus::Succeeded
                } else {
                    RuntimeTaskStatus::Failed
                };
                let should_invalidate_worker_cache = {
                    let epochs = invalidation_epochs
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    should_invalidate_watch_worker_cache(
                        &epochs,
                        &repository.repository_id,
                        dispatch_epoch,
                    )
                };
                if should_invalidate_worker_cache
                    && let Some(callback) = repository_cache_invalidation_callback.as_ref()
                {
                    report_index_result(&repository.repository_id, &result, callback);
                }
                task_guard.finish(status, detail);
                let _ = completion_tx.send(SupervisorCommand::IndexCompleted {
                    repository_id: repository.repository_id.clone(),
                    epoch: dispatch_epoch,
                    class,
                    result,
                });
            });
        }
    }
}

fn run_caught_watch_index_work<F>(
    work: F,
) -> Result<crate::indexer::IndexSummary, WatchRefreshFailure>
where
    F: FnOnce() -> FriggResult<crate::indexer::IndexSummary>,
{
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)) {
        Ok(result) => result.map_err(WatchRefreshFailure::from_error),
        Err(_) => Err(WatchRefreshFailure {
            message: WATCH_INDEX_WORKER_PANIC_MESSAGE.to_owned(),
            kind: WatchRefreshFailureKind::Retryable,
        }),
    }
}

fn watch_task_kind_for_class(class: WatchRefreshClass) -> RuntimeTaskKind {
    match class {
        WatchRefreshClass::ManifestFast => RuntimeTaskKind::ChangedIndex,
        WatchRefreshClass::SemanticFollowup => RuntimeTaskKind::SemanticRefresh,
    }
}

fn conflicting_task_kinds_for_class(class: WatchRefreshClass) -> &'static [RuntimeTaskKind] {
    match class {
        WatchRefreshClass::ManifestFast => &[
            RuntimeTaskKind::ChangedIndex,
            RuntimeTaskKind::WorkspaceIndex,
            RuntimeTaskKind::WorkspacePrepare,
        ],
        WatchRefreshClass::SemanticFollowup => &[
            RuntimeTaskKind::SemanticRefresh,
            RuntimeTaskKind::WorkspaceIndex,
            RuntimeTaskKind::WorkspacePrepare,
        ],
    }
}

#[cfg(test)]
fn active_refresh_task_running_for_repository(
    registry: &RuntimeTaskRegistry,
    class: WatchRefreshClass,
    repository_id: &str,
) -> bool {
    !registry
        .active_tasks_for_kinds_and_any_repository(
            conflicting_task_kinds_for_class(class),
            &[repository_id],
        )
        .is_empty()
}

fn watch_task_phase_for_class(class: WatchRefreshClass) -> &'static str {
    match class {
        WatchRefreshClass::ManifestFast => "watch_manifest_fast",
        WatchRefreshClass::SemanticFollowup => "watch_semantic_followup",
    }
}

async fn next_command(
    received: &mut VecDeque<SupervisorCommand>,
    command_rx: &mut mpsc::UnboundedReceiver<SupervisorCommand>,
) -> Option<SupervisorCommand> {
    if received.is_empty() {
        let mut commands = Vec::new();
        command_rx
            .recv_many(&mut commands, MAX_COMMANDS_AT_ONCE)
            .await;
        *received = merge_changed_paths(commands);
    }
    received.pop_front()
}

/// A branch switch reports several events for each of thousands of files. One set of paths takes
/// their place, so each file is looked at once and the caches are cleared once.
fn merge_changed_paths(
    commands: impl IntoIterator<Item = SupervisorCommand>,
) -> VecDeque<SupervisorCommand> {
    let mut merged = VecDeque::new();
    for command in commands {
        match (merged.back_mut(), command) {
            (
                Some(SupervisorCommand::PathsChanged(earlier)),
                SupervisorCommand::PathsChanged(paths),
            ) => earlier.extend(paths),
            (_, command) => merged.push_back(command),
        }
    }
    merged
}

#[allow(clippy::too_many_arguments)]
fn handle_changed_paths(
    repositories: &Arc<RwLock<BTreeMap<String, WatchedRepository>>>,
    scheduler: &mut WatchSchedulerState,
    validated_manifest_candidate_cache: &Arc<RwLock<ValidatedManifestCandidateCache>>,
    repository_cache_invalidation_callback: Option<&RepositoryCacheInvalidationCallback>,
    paths: BTreeSet<PathBuf>,
    now: Instant,
    debounce: Duration,
    reporter: &Option<WatchEventReporter>,
) {
    let repositories = repositories
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone();
    let mut dirty_paths_by_repo: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for path in paths {
        let Some(repository) = repository_for_path(repositories.values(), &path) else {
            continue;
        };
        if should_ignore_watch_path(repository, &path) {
            // `git clean -fdx` deletes the index too.
            if is_database_or_parent(repository, &path)
                && scheduler
                    .notice_database(&repository.repository_id, repository.db_path.is_file())
            {
                queue_whole_repository(
                    repository,
                    scheduler,
                    validated_manifest_candidate_cache,
                    repository_cache_invalidation_callback,
                    now,
                    debounce,
                );
                report_watch_event(
                    reporter,
                    WatchEvent::RefreshQueued {
                        repository_id: repository.repository_id.clone(),
                        root: repository.root.clone(),
                        refresh_class: WatchRefreshClass::ManifestFast.as_str(),
                        reason: "index_deleted".to_owned(),
                        snapshot_id: None,
                        debounce_ms: u64::try_from(debounce.as_millis()).ok(),
                    },
                );
            }
            continue;
        }

        scheduler.record_path_change(&repository.repository_id, path.clone(), now, debounce);
        let relative_path =
            repository_relative_watch_path(repository, &path).unwrap_or_else(|| path.clone());
        dirty_paths_by_repo
            .entry(repository.repository_id.clone())
            .or_insert_with(|| {
                validated_manifest_candidate_cache
                    .write()
                    .expect("validated manifest candidate cache poisoned")
                    .mark_dirty_root(&repository.root);
                Vec::new()
            })
            .push(relative_path.display().to_string().replace('\\', "/"));
        info!(
            repository_id = %repository.repository_id,
            path = %path.display(),
            "built-in watch mode accepted path change"
        );
        report_watch_event(
            reporter,
            WatchEvent::PathAccepted {
                repository_id: repository.repository_id.clone(),
                path: relative_path,
            },
        );
    }
    if let Some(callback) = repository_cache_invalidation_callback {
        for (repository_id, dirty_paths) in dirty_paths_by_repo {
            callback(
                &repository_id,
                RepositoryCacheInvalidation::FilesChanged(&dirty_paths),
            );
        }
    }
}

fn queue_whole_repository(
    repository: &WatchedRepository,
    scheduler: &mut WatchSchedulerState,
    validated_manifest_candidate_cache: &Arc<RwLock<ValidatedManifestCandidateCache>>,
    repository_cache_invalidation_callback: Option<&RepositoryCacheInvalidationCallback>,
    now: Instant,
    debounce: Duration,
) {
    scheduler.record_path_change(
        &repository.repository_id,
        repository.root.clone(),
        now,
        debounce,
    );
    validated_manifest_candidate_cache
        .write()
        .expect("validated manifest candidate cache poisoned")
        .mark_changes_lost(&repository.root);
    if let Some(callback) = repository_cache_invalidation_callback {
        callback(
            &repository.repository_id,
            RepositoryCacheInvalidation::Unknown,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn handle_notify_dropped(
    repositories: &Arc<RwLock<BTreeMap<String, WatchedRepository>>>,
    scheduler: &mut WatchSchedulerState,
    validated_manifest_candidate_cache: &Arc<RwLock<ValidatedManifestCandidateCache>>,
    repository_cache_invalidation_callback: Option<&RepositoryCacheInvalidationCallback>,
    error: String,
    now: Instant,
    debounce: Duration,
    reporter: &Option<WatchEventReporter>,
) {
    warn!(error = %error, "built-in watch mode dropped notify event");
    report_watch_event(
        reporter,
        WatchEvent::NotifyDropped {
            error: error.clone(),
        },
    );

    let repositories = repositories
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .values()
        .cloned()
        .collect::<Vec<_>>();
    for repository in repositories {
        queue_whole_repository(
            &repository,
            scheduler,
            validated_manifest_candidate_cache,
            repository_cache_invalidation_callback,
            now,
            debounce,
        );
        info!(
            repository_id = %repository.repository_id,
            root = %repository.root.display(),
            "built-in watch mode conservatively invalidated repository after dropped notify event"
        );
    }
}

pub(crate) fn reconcile_validated_manifest_cache_after_manifest_fast_success(
    scheduler: &WatchSchedulerState,
    repository_id: &str,
    root: &std::path::Path,
    summary: &crate::indexer::IndexSummary,
    validated_manifest_candidate_cache: &Arc<RwLock<ValidatedManifestCandidateCache>>,
) {
    let changed_since =
        scheduler.repository_pending(repository_id, WatchRefreshClass::ManifestFast);
    validated_manifest_candidate_cache
        .write()
        .expect("validated manifest candidate cache poisoned")
        .end_index_run(root, summary, changed_since);
}

fn invalidate_caches_for_stale_completion(
    repository_id: &str,
    result: &Result<crate::indexer::IndexSummary, WatchRefreshFailure>,
    repository_cache_invalidation_callback: Option<&RepositoryCacheInvalidationCallback>,
) -> bool {
    if let Some(callback) = repository_cache_invalidation_callback {
        report_index_result(repository_id, result, callback);
        return true;
    }
    false
}

fn report_index_result(
    repository_id: &str,
    result: &Result<crate::indexer::IndexSummary, WatchRefreshFailure>,
    callback: &RepositoryCacheInvalidationCallback,
) {
    match result {
        Ok(summary) => {
            let mut paths = summary.changed_paths.clone();
            paths.extend(summary.deleted_paths.iter().cloned());
            callback(
                repository_id,
                RepositoryCacheInvalidation::IndexChanged(&paths),
            );
        }
        Err(_) => callback(repository_id, RepositoryCacheInvalidation::Unknown),
    }
}

#[allow(clippy::too_many_arguments)]
fn handle_index_completed(
    repositories: &Arc<RwLock<BTreeMap<String, WatchedRepository>>>,
    scheduler: &mut WatchSchedulerState,
    repository_id: &str,
    class: WatchRefreshClass,
    result: Result<crate::indexer::IndexSummary, WatchRefreshFailure>,
    validated_manifest_candidate_cache: &Arc<RwLock<ValidatedManifestCandidateCache>>,
    repository_cache_invalidation_callback: Option<&RepositoryCacheInvalidationCallback>,
    now: Instant,
    retry: Duration,
    semantic_runtime: &SemanticRuntimeConfig,
    semantic_credentials: &SemanticRuntimeCredentials,
    reporter: &Option<WatchEventReporter>,
) {
    let repository = repositories
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(repository_id)
        .cloned();
    let Some(repository) = repository else {
        return;
    };
    if let Some(callback) = repository_cache_invalidation_callback {
        report_index_result(&repository.repository_id, &result, callback);
    }

    match result {
        Ok(summary) => {
            scheduler.mark_succeeded(repository_id, class, now);
            if class == WatchRefreshClass::ManifestFast {
                // The index can be created before the OS starts watching the new directory.
                scheduler.notice_database(repository_id, true);
                reconcile_validated_manifest_cache_after_manifest_fast_success(
                    scheduler,
                    repository_id,
                    &repository.root,
                    &summary,
                    validated_manifest_candidate_cache,
                );
            }
            info!(
                repository_id = %repository.repository_id,
                root = %repository.root.display(),
                refresh_class = %class.as_str(),
                snapshot_id = %summary.snapshot_id,
                files_scanned = summary.files_scanned,
                files_changed = summary.files_changed,
                files_deleted = summary.files_deleted,
                duration_ms = summary.duration_ms,
                "built-in watch mode refresh succeeded"
            );
            report_watch_event(
                reporter,
                WatchEvent::RefreshSucceeded {
                    repository_id: repository.repository_id.clone(),
                    root: repository.root.clone(),
                    refresh_class: class.as_str(),
                    summary: summary.clone(),
                },
            );
            if class == WatchRefreshClass::ManifestFast {
                queue_semantic_followup_if_needed(
                    &repository,
                    scheduler,
                    now,
                    semantic_runtime,
                    semantic_credentials,
                    validated_manifest_candidate_cache,
                    reporter,
                );
            }
        }
        Err(failure) => {
            if let Some(reason) = failure.blocked_reason() {
                if failure.kind == WatchRefreshFailureKind::NoIndex {
                    // Finish without a retry, keeping edits that arrived during the run.
                    scheduler.mark_succeeded(repository_id, class, now);
                } else {
                    scheduler.mark_blocked(repository_id, class);
                }
                if reporter.is_none() {
                    warn!(
                        repository_id = %repository.repository_id,
                        root = %repository.root.display(),
                        refresh_class = %class.as_str(),
                        error = %failure.message,
                        "built-in watch mode refresh blocked; waiting for a change"
                    );
                }
                report_watch_event(
                    reporter,
                    WatchEvent::RefreshBlocked {
                        repository_id: repository.repository_id,
                        root: repository.root,
                        refresh_class: class.as_str(),
                        reason,
                        error: failure.message,
                    },
                );
            } else {
                let retry_delay = scheduler
                    .mark_failed(repository_id, class, now, retry)
                    .unwrap_or(retry);
                if reporter.is_none() {
                    warn!(
                        repository_id = %repository.repository_id,
                        root = %repository.root.display(),
                        refresh_class = %class.as_str(),
                        retry_ms = retry_delay.as_millis(),
                        error = %failure.message,
                        "built-in watch mode refresh failed; retry scheduled"
                    );
                }
                report_watch_event(
                    reporter,
                    WatchEvent::RefreshFailed {
                        repository_id: repository.repository_id,
                        root: repository.root,
                        refresh_class: class.as_str(),
                        retry_ms: retry_delay.as_millis(),
                        error: failure.message,
                    },
                );
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn queue_startup_refresh_if_needed(
    repository: &WatchedRepository,
    scheduler: &mut WatchSchedulerState,
    now: Instant,
    semantic_runtime: &SemanticRuntimeConfig,
    semantic_credentials: &SemanticRuntimeCredentials,
    validated_manifest_candidate_cache: &Arc<RwLock<ValidatedManifestCandidateCache>>,
    debounce_ms: u64,
    reporter: &Option<WatchEventReporter>,
) {
    let startup_status = match startup_refresh_status(
        repository,
        semantic_runtime,
        semantic_credentials,
        validated_manifest_candidate_cache,
    ) {
        Ok(status) => status,
        Err(error) => {
            if startup_refresh_error_blocks_retry(&error) {
                warn!(
                    repository_id = %repository.repository_id,
                    root = %repository.root.display(),
                    error = %error,
                    "built-in watch mode failed startup freshness validation; skipping doomed refresh"
                );
                return;
            }
            warn!(
                repository_id = %repository.repository_id,
                root = %repository.root.display(),
                error = %error,
                "built-in watch mode failed to evaluate startup freshness; queueing manifest-fast refresh"
            );
            scheduler.enqueue_initial_sync(
                &repository.repository_id,
                WatchRefreshClass::ManifestFast,
                now,
            );
            report_watch_event(
                reporter,
                WatchEvent::RefreshQueued {
                    repository_id: repository.repository_id.clone(),
                    root: repository.root.clone(),
                    refresh_class: WatchRefreshClass::ManifestFast.as_str(),
                    reason: "startup_freshness_error".to_owned(),
                    snapshot_id: None,
                    debounce_ms: Some(debounce_ms),
                },
            );
            return;
        }
    };
    if !startup_status.should_refresh {
        info!(
            repository_id = %repository.repository_id,
            root = %repository.root.display(),
            snapshot_id = startup_status.snapshot_id.as_deref().unwrap_or("-"),
            "built-in watch mode found refreshable startup state already satisfied"
        );
        report_watch_event(
            reporter,
            WatchEvent::StartupFresh {
                repository_id: repository.repository_id.clone(),
                root: repository.root.clone(),
                snapshot_id: startup_status.snapshot_id,
            },
        );
        return;
    }

    let class = startup_status
        .refresh_class
        .unwrap_or(WatchRefreshClass::ManifestFast);
    scheduler.enqueue_initial_sync(&repository.repository_id, class, now);
    info!(
        repository_id = %repository.repository_id,
        root = %repository.root.display(),
        refresh_class = %class.as_str(),
        startup_reason = %startup_status.reason,
        snapshot_id = startup_status.snapshot_id.as_deref().unwrap_or("-"),
        debounce_ms,
        "built-in watch mode queued initial refresh"
    );
    report_watch_event(
        reporter,
        WatchEvent::RefreshQueued {
            repository_id: repository.repository_id.clone(),
            root: repository.root.clone(),
            refresh_class: class.as_str(),
            reason: startup_status.reason.to_owned(),
            snapshot_id: startup_status.snapshot_id,
            debounce_ms: Some(debounce_ms),
        },
    );
}

pub(super) fn queue_semantic_followup_if_needed(
    repository: &WatchedRepository,
    scheduler: &mut WatchSchedulerState,
    now: Instant,
    semantic_runtime: &SemanticRuntimeConfig,
    semantic_credentials: &SemanticRuntimeCredentials,
    validated_manifest_candidate_cache: &Arc<RwLock<ValidatedManifestCandidateCache>>,
    reporter: &Option<WatchEventReporter>,
) {
    let status = match startup_refresh_status(
        repository,
        semantic_runtime,
        semantic_credentials,
        validated_manifest_candidate_cache,
    ) {
        Ok(status) => status,
        Err(error) => {
            if startup_refresh_error_blocks_retry(&error) {
                warn!(
                    repository_id = %repository.repository_id,
                    root = %repository.root.display(),
                    error = %error,
                    "built-in watch mode failed semantic follow-up validation; skipping doomed refresh"
                );
                return;
            }
            warn!(
                repository_id = %repository.repository_id,
                root = %repository.root.display(),
                error = %error,
                "built-in watch mode failed to evaluate semantic follow-up freshness; queueing semantic follow-up conservatively"
            );
            scheduler.enqueue_semantic_followup(&repository.repository_id, now);
            info!(
                repository_id = %repository.repository_id,
                root = %repository.root.display(),
                "built-in watch mode queued semantic follow-up after manifest refresh freshness probe error"
            );
            report_watch_event(
                reporter,
                WatchEvent::RefreshQueued {
                    repository_id: repository.repository_id.clone(),
                    root: repository.root.clone(),
                    refresh_class: WatchRefreshClass::SemanticFollowup.as_str(),
                    reason: "semantic_followup_freshness_error".to_owned(),
                    snapshot_id: None,
                    debounce_ms: None,
                },
            );
            return;
        }
    };
    if status.refresh_class != Some(WatchRefreshClass::SemanticFollowup) {
        return;
    }

    scheduler.enqueue_semantic_followup(&repository.repository_id, now);
    info!(
        repository_id = %repository.repository_id,
        root = %repository.root.display(),
        startup_reason = %status.reason,
        snapshot_id = status.snapshot_id.as_deref().unwrap_or("-"),
        "built-in watch mode queued semantic follow-up after manifest refresh"
    );
    report_watch_event(
        reporter,
        WatchEvent::RefreshQueued {
            repository_id: repository.repository_id.clone(),
            root: repository.root.clone(),
            refresh_class: WatchRefreshClass::SemanticFollowup.as_str(),
            reason: status.reason.to_owned(),
            snapshot_id: status.snapshot_id,
            debounce_ms: None,
        },
    );
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    use tokio::time::Instant;

    use super::*;

    #[test]
    fn repository_epochs_invalidate_stale_completion_across_detach_reattach() {
        let mut epochs = RepositoryEpochs::default();

        epochs.ensure("repo-001");
        let dispatch_epoch = epochs.current("repo-001");
        assert_eq!(dispatch_epoch, 0);

        epochs.bump("repo-001");

        epochs.ensure("repo-001");
        assert_eq!(epochs.current("repo-001"), 1);

        assert_ne!(dispatch_epoch, epochs.current("repo-001"));

        let fresh_dispatch_epoch = epochs.current("repo-001");
        assert_eq!(fresh_dispatch_epoch, epochs.current("repo-001"));
    }

    /// A repository in a new directory, and a runtime that does not watch it yet.
    fn unwatched_repository(name: &str) -> (WatchRuntime, AttachedWorkspace) {
        let root = std::env::temp_dir().join(format!("frigg-{name}-{}", uuid::Uuid::now_v7()));
        std::fs::create_dir_all(root.join(".git")).expect("root should be creatable");
        let mut config =
            FriggConfig::from_workspace_roots(vec![root.clone()]).expect("config should load");
        config.watch.mode = crate::settings::WatchMode::On;
        let runtime = maybe_start_watch_runtime(
            &config,
            RuntimeTransportKind::Stdio,
            Arc::default(),
            Arc::default(),
            None,
        )
        .expect("watch runtime should start")
        .expect("watch runtime should be enabled");
        let workspace = AttachedWorkspace {
            repository_id: "repo-001".to_owned(),
            runtime_repository_id: "repo-001".to_owned(),
            display_name: name.to_owned(),
            db_path: root.join("storage.sqlite3"),
            root,
        };
        (runtime, workspace)
    }

    /// Watches nothing, like a system at its limit.
    #[derive(Default)]
    struct FullWatcher {
        tries: u32,
        given_back: u32,
    }

    impl Watcher for FullWatcher {
        fn new<F: notify::EventHandler>(_: F, _: Config) -> notify::Result<Self> {
            Ok(Self::default())
        }

        fn watch(&mut self, _: &std::path::Path, _: RecursiveMode) -> notify::Result<()> {
            self.tries += 1;
            Err(notify::Error::new(ErrorKind::MaxFilesWatch))
        }

        fn unwatch(&mut self, _: &std::path::Path) -> notify::Result<()> {
            self.given_back += 1;
            Ok(())
        }

        fn kind() -> notify::WatcherKind {
            notify::WatcherKind::NullWatcher
        }
    }

    #[tokio::test]
    async fn a_repository_with_too_many_directories_is_not_walked_for_every_call() {
        let (runtime, workspace) = unwatched_repository("too-many-directories");
        let mut watcher = FullWatcher::default();
        let mut start = |workspace: &AttachedWorkspace| {
            let repository = watched_repository_for_workspace(workspace).expect("a repository");
            let started = runtime.start_watching(&mut watcher, &repository);
            let error = started.expect_err("the system is at its limit");
            assert!(error.contains("fs.inotify.max_user_watches"), "{error}");
            (watcher.tries, watcher.given_back)
        };

        assert_eq!(start(&workspace), (1, 1));
        assert_eq!(start(&workspace), (1, 1), "the limit is known");
        let other = AttachedWorkspace {
            repository_id: "repo-002".to_owned(),
            ..workspace.clone()
        };
        assert_eq!(start(&other), (2, 2), "another repository can be smaller");

        let mut known = runtime.beyond_watch_limit.lock().expect("limits");
        let (_, since) = known.get_mut("repo-001").expect("a known limit");
        *since = since
            .checked_sub(WATCH_LIMIT_RETRY)
            .expect("the system runs for longer");
        drop(known);
        assert_eq!(start(&workspace), (3, 3), "the limit can be higher now");
        let _ = std::fs::remove_dir_all(&workspace.root);
    }

    #[tokio::test]
    async fn a_lease_taken_while_the_last_one_ends_keeps_its_watch() {
        let (runtime, workspace) = unwatched_repository("lease-race");
        let root = &workspace.root;
        runtime.acquire_lease(&workspace).expect("first lease");
        // The release needs this lock to forget the repository, so it stops halfway.
        let repositories = runtime.repositories.read().expect("repositories");
        std::thread::scope(|scope| {
            scope.spawn(|| runtime.release_lease("repo-001"));
            while runtime.lease_status("repo-001").active {
                std::thread::yield_now();
            }
            scope.spawn(|| runtime.acquire_lease(&workspace).expect("second lease"));
            // Until the second lease is taken or waits for the release.
            while !runtime.lease_status("repo-001").active && runtime.watcher.try_lock().is_ok() {
                std::thread::yield_now();
            }
            drop(repositories);
        });

        assert_eq!(runtime.lease_status("repo-001").lease_count, 1);
        assert!(
            runtime
                .repositories
                .read()
                .expect("repositories")
                .contains_key("repo-001"),
            "events of the repository are ignored"
        );
        let mut watcher = runtime.lock_watcher();
        watcher.unwatch(root).expect("the root should be watched");
        let _ = std::fs::remove_dir_all(root);
    }

    fn sample_index_summary() -> crate::indexer::IndexSummary {
        crate::indexer::IndexSummary {
            repository_id: "repo-001".to_owned(),
            snapshot_id: "snap-1".to_owned(),
            previous_snapshot_id: None,
            snapshot_plan: "persist_new".to_owned(),
            files_scanned: 1,
            files_changed: 1,
            files_deleted: 0,
            files: Default::default(),
            changed_paths: vec!["src/lib.rs".to_owned()],
            deleted_paths: Vec::new(),
            semantic_refresh_mode: crate::indexer::SemanticRefreshMode::Disabled,
            semantic_provider: None,
            semantic_model: None,
            semantic_records: 0,
            diagnostics: Default::default(),
            duration_ms: 1,
        }
    }

    fn temp_supervisor_db_path(test_name: &str) -> PathBuf {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock should be after unix epoch")
            .as_nanos();
        std::env::temp_dir().join(format!(
            "frigg-watch-supervisor-{test_name}-{}-{unique}.sqlite3",
            std::process::id()
        ))
    }

    fn seed_incompatible_schema_version(db_path: &std::path::Path) {
        let conn =
            rusqlite::Connection::open(db_path).expect("test incompatible sqlite db should open");
        conn.execute_batch(
            r#"
            CREATE TABLE schema_version (
              id INTEGER PRIMARY KEY CHECK (id = 1),
              version INTEGER NOT NULL,
              updated_at TEXT NOT NULL
            );
            INSERT INTO schema_version (id, version, updated_at)
            VALUES (1, 10, CURRENT_TIMESTAMP);
            "#,
        )
        .expect("test incompatible schema version should seed");
    }

    #[test]
    fn changed_paths_are_merged_only_between_other_commands() {
        let changed = |paths: &[&str]| {
            SupervisorCommand::PathsChanged(paths.iter().map(PathBuf::from).collect())
        };
        let released = SupervisorCommand::LeaseReleased {
            repository_id: "repo-001".to_owned(),
        };
        let commands = [
            changed(&["b.rs"]),
            changed(&["a.rs", "b.rs"]),
            released,
            changed(&["b.rs"]),
            changed(&["c.rs"]),
        ];

        let merged = merge_changed_paths(commands)
            .into_iter()
            .map(|command| match command {
                SupervisorCommand::PathsChanged(paths) => paths
                    .iter()
                    .map(|path| path.display().to_string())
                    .collect::<Vec<_>>()
                    .join(" "),
                SupervisorCommand::LeaseReleased { repository_id } => repository_id,
                _ => unreachable!("no other command was sent"),
            })
            .collect::<Vec<_>>();
        assert_eq!(merged, ["a.rs b.rs", "repo-001", "b.rs c.rs"]);
    }

    #[test]
    fn stale_successful_completion_invalidates_repository_caches() {
        let invalidated: Arc<std::sync::Mutex<Vec<String>>> =
            Arc::new(std::sync::Mutex::new(Vec::new()));
        let recorded = Arc::clone(&invalidated);
        let callback: RepositoryCacheInvalidationCallback = Arc::new(
            move |repository_id: &str, _change: RepositoryCacheInvalidation<'_>| {
                recorded
                    .lock()
                    .expect("invalidation record poisoned")
                    .push(repository_id.to_owned());
            },
        );

        let invoked = invalidate_caches_for_stale_completion(
            "repo-001",
            &Ok(sample_index_summary()),
            Some(&callback),
        );

        assert!(invoked, "stale success must invalidate repository caches");
        assert_eq!(
            *invalidated.lock().expect("invalidation record poisoned"),
            vec!["repo-001".to_owned()],
        );
    }

    #[test]
    fn stale_failed_completion_invalidates_repository_caches() {
        let invalidated: Arc<std::sync::Mutex<Vec<String>>> =
            Arc::new(std::sync::Mutex::new(Vec::new()));
        let recorded = Arc::clone(&invalidated);
        let callback: RepositoryCacheInvalidationCallback = Arc::new(
            move |repository_id: &str, _change: RepositoryCacheInvalidation<'_>| {
                recorded
                    .lock()
                    .expect("invalidation record poisoned")
                    .push(repository_id.to_owned());
            },
        );

        let invoked = invalidate_caches_for_stale_completion(
            "repo-001",
            &Err(WatchRefreshFailure {
                message: "boom".to_owned(),
                kind: WatchRefreshFailureKind::Retryable,
            }),
            Some(&callback),
        );

        assert!(
            invoked,
            "stale failure must conservatively invalidate caches"
        );
        assert_eq!(
            *invalidated.lock().expect("invalidation record poisoned"),
            vec!["repo-001".to_owned()],
        );
    }

    #[test]
    fn repository_epochs_match_for_undisturbed_lifecycle() {
        let mut epochs = RepositoryEpochs::default();
        epochs.ensure("repo-001");
        let dispatch_epoch = epochs.current("repo-001");
        assert_eq!(dispatch_epoch, epochs.current("repo-001"));
    }

    #[test]
    fn repository_epochs_default_to_zero_for_unknown_repository() {
        let epochs = RepositoryEpochs::default();
        assert_eq!(epochs.current("never-seen"), 0);
    }

    #[test]
    fn active_changed_index_defers_manifest_fast_without_draining_scheduler() {
        let now = Instant::now();
        let retry = Duration::from_millis(250);
        let mut scheduler = WatchSchedulerState::new(0);
        scheduler.add_repository("repo-001");
        scheduler.enqueue_initial_sync("repo-001", WatchRefreshClass::ManifestFast, now);

        let mut registry = RuntimeTaskRegistry::new();
        let task_id = registry.start_task(
            RuntimeTaskKind::ChangedIndex,
            "repo-001".to_owned(),
            "watch_manifest_fast",
            None,
        );

        let ready = scheduler
            .next_ready_refresh(now)
            .expect("manifest refresh should be ready");
        assert_eq!(ready.class, WatchRefreshClass::ManifestFast);
        assert!(active_refresh_task_running_for_repository(
            &registry,
            ready.class,
            &ready.repository_id,
        ));

        assert!(scheduler.defer(&ready.repository_id, ready.class, now, retry));
        assert!(scheduler.repository_pending("repo-001", WatchRefreshClass::ManifestFast));
        assert!(
            scheduler.next_ready_refresh(now).is_none(),
            "pending manifest refresh should wait while old task is active"
        );
        // A long task must not lengthen the wait after its end, and is reported once.
        let now = now + retry;
        assert!(!scheduler.defer(&ready.repository_id, ready.class, now, retry));
        assert_eq!(
            scheduler.next_ready_refresh(now + retry),
            Some(ready.clone())
        );

        registry.finish_task(&task_id, RuntimeTaskStatus::Succeeded, None);
        assert!(!active_refresh_task_running_for_repository(
            &registry,
            ready.class,
            &ready.repository_id,
        ));
        assert!(
            scheduler.next_ready_refresh(now + retry).is_some(),
            "manifest refresh should become ready after the active task finishes and retry elapses"
        );
    }

    #[test]
    fn refresh_task_dedup_is_per_repository_and_class() {
        let mut registry = RuntimeTaskRegistry::new();
        let _task_id = registry.start_task(
            RuntimeTaskKind::SemanticRefresh,
            "repo-001".to_owned(),
            "semantic_attach_refresh",
            None,
        );

        assert!(active_refresh_task_running_for_repository(
            &registry,
            WatchRefreshClass::SemanticFollowup,
            "repo-001",
        ));
        assert!(
            !active_refresh_task_running_for_repository(
                &registry,
                WatchRefreshClass::ManifestFast,
                "repo-001",
            ),
            "semantic refresh should not block manifest-fast changed index"
        );
        assert!(!active_refresh_task_running_for_repository(
            &registry,
            WatchRefreshClass::SemanticFollowup,
            "repo-002",
        ));
    }

    #[test]
    fn manifest_fast_defers_to_active_mcp_workspace_index() {
        let mut registry = RuntimeTaskRegistry::new();
        let _task_id = registry.start_task(
            RuntimeTaskKind::WorkspaceIndex,
            "repo-001".to_owned(),
            "workspace_index",
            None,
        );

        assert!(
            active_refresh_task_running_for_repository(
                &registry,
                WatchRefreshClass::ManifestFast,
                "repo-001",
            ),
            "manifest-fast must defer to an active MCP workspace_index on the same db"
        );
        assert!(
            active_refresh_task_running_for_repository(
                &registry,
                WatchRefreshClass::SemanticFollowup,
                "repo-001",
            ),
            "semantic followup must also defer to an active MCP workspace_index"
        );
    }

    #[test]
    fn startup_refresh_validation_failure_does_not_queue_doomed_manifest_fast() {
        use super::super::repository::watched_repository_for_root;
        use crate::settings::SemanticRuntimeProvider;

        let now = Instant::now();
        let repository = watched_repository_for_root(
            "repo-001".to_owned(),
            "repo-001".to_owned(),
            std::path::PathBuf::from("/nonexistent/frigg-watch-startup-eval"),
            std::path::PathBuf::from("/nonexistent/frigg-watch-startup-eval/frigg.db"),
        )
        .expect("watched repository should build for a missing root");

        let semantic_runtime = SemanticRuntimeConfig {
            enabled: true,
            provider: Some(SemanticRuntimeProvider::OpenAi),
            model: Some("text-embedding-3-small".to_owned()),
            strict_mode: false,
            openai_compat_endpoint: None,
        };
        let credentials = SemanticRuntimeCredentials::default();

        let mut scheduler = WatchSchedulerState::new(0);
        scheduler.add_repository("repo-001");
        queue_startup_refresh_if_needed(
            &repository,
            &mut scheduler,
            now,
            &semantic_runtime,
            &credentials,
            &Default::default(),
            0,
            &None,
        );

        assert!(
            !scheduler.repository_pending("repo-001", WatchRefreshClass::ManifestFast),
            "a startup validation failure must not queue a doomed manifest-fast refresh"
        );
    }

    #[test]
    fn incompatible_storage_schema_errors_do_not_retry_forever() {
        let failure = WatchRefreshFailure::from_error(FriggError::StorageSchemaIncompatible {
            found_version: 10,
            expected_version: 11,
            db_path: "/tmp/frigg.db".into(),
        });

        assert_eq!(
            failure.kind,
            WatchRefreshFailureKind::StorageSchemaIncompatible
        );
        assert_eq!(
            failure.blocked_reason(),
            Some("storage_schema_incompatible")
        );
        assert!(failure.message.contains("storage schema is incompatible"));

        let transient =
            WatchRefreshFailure::from_error(FriggError::Internal("transient read failed".into()));
        assert_eq!(transient.kind, WatchRefreshFailureKind::Retryable);
        assert_eq!(transient.blocked_reason(), None);
    }

    #[test]
    fn incompatible_storage_schema_completion_blocks_watch_refresh() {
        use super::super::repository::watched_repository_for_root;

        let db_path = temp_supervisor_db_path("incompatible-completion");
        seed_incompatible_schema_version(&db_path);
        let storage_error = crate::storage::Storage::new(&db_path)
            .require_current_schema()
            .expect_err("incompatible schema should reject current-schema requirement");
        let failure = WatchRefreshFailure::from_error(storage_error);

        let root = std::env::temp_dir().join("frigg-watch-supervisor-incompatible-root");
        let repository = watched_repository_for_root(
            "repo-001".to_owned(),
            "repo-001".to_owned(),
            root.clone(),
            db_path.clone(),
        )
        .expect("watched repository should build for test root");
        let repositories = Arc::new(RwLock::new(BTreeMap::from([(
            repository.repository_id.clone(),
            repository,
        )])));
        let mut scheduler = WatchSchedulerState::new(0);
        scheduler.add_repository("repo-001");
        let now = Instant::now();
        let retry = Duration::from_millis(250);
        scheduler.enqueue_initial_sync("repo-001", WatchRefreshClass::ManifestFast, now);
        scheduler.mark_started("repo-001", WatchRefreshClass::ManifestFast);

        let events = Arc::new(std::sync::Mutex::new(Vec::new()));
        let recorded_events = Arc::clone(&events);
        let reporter: WatchEventReporter = Arc::new(move |event| {
            recorded_events
                .lock()
                .expect("watch event log poisoned")
                .push(event);
        });
        let validated_manifest_candidate_cache =
            Arc::new(RwLock::new(ValidatedManifestCandidateCache::default()));
        handle_index_completed(
            &repositories,
            &mut scheduler,
            "repo-001",
            WatchRefreshClass::ManifestFast,
            Err(failure),
            &validated_manifest_candidate_cache,
            None,
            now,
            retry,
            &SemanticRuntimeConfig::default(),
            &SemanticRuntimeCredentials::default(),
            &Some(reporter),
        );

        assert!(!scheduler.repository_pending("repo-001", WatchRefreshClass::ManifestFast));
        assert_eq!(scheduler.next_ready_refresh(now + retry), None);
        let events = events.lock().expect("watch event log poisoned");
        assert!(
            events.iter().any(|event| matches!(
                event,
                WatchEvent::RefreshBlocked {
                    repository_id,
                    refresh_class,
                    reason,
                    error,
                    ..
                } if repository_id == "repo-001"
                    && *refresh_class == WatchRefreshClass::ManifestFast.as_str()
                    && *reason == "storage_schema_incompatible"
                    && error.contains("storage schema is incompatible")
            )),
            "typed storage schema errors should emit RefreshBlocked"
        );
        assert!(
            !events
                .iter()
                .any(|event| matches!(event, WatchEvent::RefreshFailed { .. })),
            "typed storage schema errors must not schedule RefreshFailed retry events"
        );

        let _ = std::fs::remove_file(&db_path);
    }

    #[test]
    #[allow(clippy::panic)]
    fn watch_panic_worker_maps_to_retryable_refresh_failure() {
        let result = run_caught_watch_index_work(|| {
            panic!("simulate watch index worker panic");
        });

        let failure = result.expect_err("panicked watch worker should become a refresh failure");
        assert_eq!(failure.message, WATCH_INDEX_WORKER_PANIC_MESSAGE);
        assert_eq!(failure.kind, WatchRefreshFailureKind::Retryable);
        assert_eq!(failure.blocked_reason(), None);
    }

    #[test]
    fn watch_panic_orphan_scheduler_clears_latch_via_synthetic_failure() {
        use super::super::repository::watched_repository_for_root;

        let root = std::env::temp_dir().join("frigg-watch-supervisor-panic-orphan-root");
        let db_path = temp_supervisor_db_path("panic-orphan-completion");
        let repository = watched_repository_for_root(
            "repo-001".to_owned(),
            "repo-001".to_owned(),
            root.clone(),
            db_path.clone(),
        )
        .expect("watched repository should build for test root");
        let repositories = Arc::new(RwLock::new(BTreeMap::from([(
            repository.repository_id.clone(),
            repository,
        )])));
        let mut scheduler = WatchSchedulerState::new(0);
        scheduler.add_repository("repo-001");
        let now = Instant::now();
        let retry = Duration::from_millis(250);
        scheduler.enqueue_initial_sync("repo-001", WatchRefreshClass::ManifestFast, now);
        scheduler.mark_started("repo-001", WatchRefreshClass::ManifestFast);

        assert!(
            scheduler.next_ready_refresh(now).is_none(),
            "latched scheduler should not dispatch while a refresh is active"
        );

        let events = Arc::new(std::sync::Mutex::new(Vec::new()));
        let recorded_events = Arc::clone(&events);
        let reporter: WatchEventReporter = Arc::new(move |event| {
            recorded_events
                .lock()
                .expect("watch event log poisoned")
                .push(event);
        });
        let validated_manifest_candidate_cache =
            Arc::new(RwLock::new(ValidatedManifestCandidateCache::default()));
        handle_index_completed(
            &repositories,
            &mut scheduler,
            "repo-001",
            WatchRefreshClass::ManifestFast,
            Err(WatchRefreshFailure {
                message: WATCH_INDEX_WORKER_PANIC_MESSAGE.to_owned(),
                kind: WatchRefreshFailureKind::Retryable,
            }),
            &validated_manifest_candidate_cache,
            None,
            now,
            retry,
            &SemanticRuntimeConfig::default(),
            &SemanticRuntimeCredentials::default(),
            &Some(reporter),
        );

        assert!(
            scheduler.repository_pending("repo-001", WatchRefreshClass::ManifestFast),
            "panic completion should schedule a retry instead of leaving the latch stuck"
        );
        assert_eq!(
            scheduler.next_ready_refresh(now + retry),
            Some(ScheduledRefresh {
                root_idx: 0,
                repository_id: "repo-001".to_owned(),
                class: WatchRefreshClass::ManifestFast,
            })
        );
        let events = events.lock().expect("watch event log poisoned");
        assert!(
            events.iter().any(|event| matches!(
                event,
                WatchEvent::RefreshFailed {
                    repository_id,
                    refresh_class,
                    error,
                    ..
                } if repository_id == "repo-001"
                    && *refresh_class == WatchRefreshClass::ManifestFast.as_str()
                    && error == WATCH_INDEX_WORKER_PANIC_MESSAGE
            )),
            "synthetic panic completion should emit RefreshFailed"
        );

        let _ = std::fs::remove_file(&db_path);
    }

    #[test]
    fn stale_dispatch_epoch_blocks_worker_side_effects_before_completion() {
        use std::fs;

        use crate::indexer::index_repository_with_runtime_config_and_dirty_paths_and_progress_callback;
        use crate::settings::SemanticRuntimeCredentials;
        use crate::storage::Storage;

        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock should be after unix epoch")
            .as_nanos();
        let workspace_root = std::env::temp_dir().join(format!(
            "frigg-watch-stale-epoch-{}-{unique}",
            std::process::id()
        ));
        fs::create_dir_all(workspace_root.join("src")).expect("workspace src should be creatable");
        fs::write(
            workspace_root.join("src/lib.rs"),
            "pub fn stale_epoch_guard() {}\n",
        )
        .expect("workspace source should be writable");

        let db_path = temp_supervisor_db_path("stale-dispatch-side-effects");
        index_repository_with_runtime_config_and_dirty_paths_and_progress_callback(
            "repo-001",
            &workspace_root,
            &db_path,
            IndexMode::ChangedOnly,
            &SemanticRuntimeConfig::default(),
            &SemanticRuntimeCredentials::default(),
            &[],
            |_| Ok(()),
            |_| {},
        )
        .expect("baseline index should succeed");

        let baseline_snapshot = Storage::new(&db_path)
            .load_latest_manifest_for_repository("repo-001")
            .expect("baseline manifest should load")
            .expect("baseline snapshot should exist")
            .snapshot_id;

        fs::write(
            workspace_root.join("src/lib.rs"),
            "pub fn stale_epoch_guard() { 1 }\n",
        )
        .expect("workspace source should be writable for refresh attempt");

        let epochs = Arc::new(Mutex::new(RepositoryEpochs::default()));
        epochs
            .lock()
            .expect("repository epochs poisoned")
            .ensure("repo-001");
        let dispatch_epoch = epochs
            .lock()
            .expect("repository epochs poisoned")
            .current("repo-001");
        epochs
            .lock()
            .expect("repository epochs poisoned")
            .bump("repo-001");

        let worker_epochs = Arc::clone(&epochs);
        let invalidated: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let recorded = Arc::clone(&invalidated);
        let callback: RepositoryCacheInvalidationCallback = Arc::new(
            move |repository_id: &str, _change: RepositoryCacheInvalidation<'_>| {
                recorded
                    .lock()
                    .expect("invalidation record poisoned")
                    .push(repository_id.to_owned());
            },
        );

        let dirty_path = workspace_root.join("src/lib.rs");
        let result = index_repository_with_runtime_config_and_dirty_paths_and_progress_callback(
            "repo-001",
            &workspace_root,
            &db_path,
            IndexMode::ChangedOnly,
            &SemanticRuntimeConfig::default(),
            &SemanticRuntimeCredentials::default(),
            &[dirty_path],
            move |_plan| {
                let epochs = worker_epochs
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                abort_watch_index_plan_if_dispatch_epoch_stale(&epochs, "repo-001", dispatch_epoch)
            },
            |_| {},
        );

        assert!(
            result.is_err(),
            "stale dispatch epoch must abort index before storage commit"
        );
        assert!(
            result
                .expect_err("stale dispatch epoch should return an error")
                .to_string()
                .contains(WATCH_STALE_DISPATCH_EPOCH_MESSAGE),
            "stale dispatch epoch should surface the watch abort message"
        );

        let after_snapshot = Storage::new(&db_path)
            .load_latest_manifest_for_repository("repo-001")
            .expect("manifest should still load after aborted refresh")
            .expect("baseline snapshot should remain")
            .snapshot_id;
        assert_eq!(
            after_snapshot, baseline_snapshot,
            "stale dispatch epoch must not commit sqlite"
        );

        let epochs_guard = epochs.lock().expect("repository epochs poisoned");
        if should_invalidate_watch_worker_cache(&epochs_guard, "repo-001", dispatch_epoch) {
            callback("repo-001", RepositoryCacheInvalidation::Unknown);
        }
        assert!(
            invalidated
                .lock()
                .expect("invalidation record poisoned")
                .is_empty(),
            "stale dispatch epoch must skip worker-side cache invalidation"
        );

        let _ = fs::remove_dir_all(&workspace_root);
        let _ = std::fs::remove_file(&db_path);
    }

    #[test]
    fn stale_dispatch_epoch_blocks_worker_side_effects_after_plan_before_commit() {
        use std::fs;

        use crate::indexer::{
            index_repository_with_runtime_config_and_dirty_paths_and_progress_and_commit_callback,
            index_repository_with_runtime_config_and_dirty_paths_and_progress_callback,
        };
        use crate::settings::SemanticRuntimeCredentials;
        use crate::storage::Storage;

        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock should be after unix epoch")
            .as_nanos();
        let workspace_root = std::env::temp_dir().join(format!(
            "frigg-watch-stale-commit-{}-{unique}",
            std::process::id()
        ));
        fs::create_dir_all(workspace_root.join("src")).expect("workspace src should be creatable");
        fs::write(
            workspace_root.join("src/lib.rs"),
            "pub fn stale_commit_guard() {}\n",
        )
        .expect("workspace source should be writable");

        let db_path = temp_supervisor_db_path("stale-dispatch-commit-side-effects");
        index_repository_with_runtime_config_and_dirty_paths_and_progress_callback(
            "repo-001",
            &workspace_root,
            &db_path,
            IndexMode::ChangedOnly,
            &SemanticRuntimeConfig::default(),
            &SemanticRuntimeCredentials::default(),
            &[],
            |_| Ok(()),
            |_| {},
        )
        .expect("baseline index should succeed");

        let baseline_snapshot = Storage::new(&db_path)
            .load_latest_manifest_for_repository("repo-001")
            .expect("baseline manifest should load")
            .expect("baseline snapshot should exist")
            .snapshot_id;

        fs::write(
            workspace_root.join("src/lib.rs"),
            "pub fn stale_commit_guard() { 1 }\n",
        )
        .expect("workspace source should be writable for refresh attempt");

        let epochs = Arc::new(Mutex::new(RepositoryEpochs::default()));
        epochs
            .lock()
            .expect("repository epochs poisoned")
            .ensure("repo-001");
        let dispatch_epoch = epochs
            .lock()
            .expect("repository epochs poisoned")
            .current("repo-001");

        let commit_epochs = Arc::clone(&epochs);
        let dirty_path = workspace_root.join("src/lib.rs");
        let result =
            index_repository_with_runtime_config_and_dirty_paths_and_progress_and_commit_callback(
                "repo-001",
                &workspace_root,
                &db_path,
                IndexMode::ChangedOnly,
                &SemanticRuntimeConfig::default(),
                &SemanticRuntimeCredentials::default(),
                &[dirty_path],
                |_plan| Ok(()),
                move |_plan| {
                    let mut epochs = commit_epochs
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    epochs.bump("repo-001");
                    abort_watch_index_plan_if_dispatch_epoch_stale(
                        &epochs,
                        "repo-001",
                        dispatch_epoch,
                    )
                },
                |_| {},
            );

        assert!(
            result.is_err(),
            "stale dispatch epoch must abort immediately before storage commit"
        );
        assert!(
            result
                .expect_err("stale dispatch epoch should return an error")
                .to_string()
                .contains(WATCH_STALE_DISPATCH_EPOCH_MESSAGE),
            "stale dispatch epoch should surface the watch abort message"
        );

        let after_snapshot = Storage::new(&db_path)
            .load_latest_manifest_for_repository("repo-001")
            .expect("manifest should still load after aborted refresh")
            .expect("baseline snapshot should remain")
            .snapshot_id;
        assert_eq!(
            after_snapshot, baseline_snapshot,
            "stale dispatch epoch must not commit sqlite after a successful plan callback"
        );

        let _ = fs::remove_dir_all(&workspace_root);
        let _ = std::fs::remove_file(&db_path);
    }

    #[test]
    fn manifest_fast_defers_to_active_mcp_workspace_prepare() {
        let mut registry = RuntimeTaskRegistry::new();
        let _task_id = registry.start_task(
            RuntimeTaskKind::WorkspacePrepare,
            "repo-001".to_owned(),
            "workspace_prepare",
            None,
        );

        assert!(
            active_refresh_task_running_for_repository(
                &registry,
                WatchRefreshClass::ManifestFast,
                "repo-001",
            ),
            "manifest-fast must defer to an active MCP workspace_prepare on the same db"
        );
    }
}
