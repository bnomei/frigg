//! Frees the caches of repositories that nobody asks about any more.
//!
//! The rule is the same for all clients: the caches of a repository go when no tool call has used
//! it for [`KEPT_UNUSED`]. Edits and index runs are no use. A session keeps the watcher of its
//! repositories, so their index stays up to date.

use super::symbol_index::lock;
use super::*;

/// How long a repository keeps its caches after the last call that used it.
const KEPT_UNUSED: Duration = Duration::from_secs(15 * 60);
/// How often to look whether the index run that delays a release has ended.
const RUNNING_TASK_CHECK: Duration = Duration::from_secs(1);

pub(super) struct RepositoryUses {
    /// Repositories that calls have used since their caches were last freed.
    repositories: Mutex<BTreeMap<String, RepositoryUse>>,
    kept_unused: Mutex<Duration>,
}

struct RepositoryUse {
    running_calls: usize,
    /// When the last call ended.
    last_use: Instant,
}

impl Default for RepositoryUses {
    fn default() -> Self {
        Self {
            repositories: Mutex::default(),
            kept_unused: Mutex::new(KEPT_UNUSED),
        }
    }
}

impl RepositoryUses {
    /// Returns whether this is the first use since the caches were freed.
    fn begin(&self, repository_id: &str) -> bool {
        let mut repositories = lock(&self.repositories);
        if let Some(repository) = repositories.get_mut(repository_id) {
            repository.running_calls += 1;
            return false;
        }
        repositories.insert(
            repository_id.to_owned(),
            RepositoryUse {
                running_calls: 1,
                last_use: Instant::now(),
            },
        );
        true
    }

    pub(super) fn has_running_call(&self, repository_id: &str) -> bool {
        lock(&self.repositories)
            .get(repository_id)
            .is_some_and(|repository| repository.running_calls > 0)
    }

    fn end(&self, repository_id: &str) {
        if let Some(repository) = lock(&self.repositories).get_mut(repository_id) {
            repository.running_calls -= 1;
            repository.last_use = Instant::now();
        }
    }
}

/// The repositories that one call uses. All clones of the server that work for the call share it,
/// so it lasts until the last of them is done, also when nobody waits for the answer any more.
pub(super) struct CallUses {
    all: Arc<RepositoryUses>,
    repository_ids: Mutex<BTreeSet<String>>,
}

impl Drop for CallUses {
    fn drop(&mut self) {
        for repository_id in lock(&self.repository_ids).iter() {
            self.all.end(repository_id);
        }
    }
}

/// A repository whose caches go once it is unused.
struct UsedRepository {
    workspace: AttachedWorkspace,
    runtime_state: FriggMcpRuntimeState,
    cache_state: FriggMcpCacheState,
    sessionless: Arc<SessionlessState>,
}

impl UsedRepository {
    /// Frees the caches, or returns when to look again.
    fn free_if_unused(&self) -> Result<(), Instant> {
        let repository_id = &self.workspace.repository_id;
        let uses = &self.runtime_state.repository_uses;
        let watcher = {
            let mut repositories = lock(&uses.repositories);
            let Some(repository) = repositories.get(repository_id) else {
                return Ok(());
            };
            let now = Instant::now();
            let last_use = match repository.running_calls {
                0 => repository.last_use,
                _ => now,
            };
            let unused_at = last_use + *lock(&uses.kept_unused);
            if unused_at > now {
                return Err(unused_at);
            }
            let has_running_task = self
                .runtime_state
                .runtime_task_registry
                .read()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .active_tasks()
                .iter()
                .any(|task| task.repository_id == *repository_id);
            if has_running_task {
                return Err(now + RUNNING_TASK_CHECK);
            }
            repositories.remove(repository_id);
            // A call that comes now waits for the lock, and then finds no watcher and gets one.
            self.sessionless.take_watcher(repository_id)
        };
        self.cache_state
            .forget_repository(&self.runtime_state, &self.workspace);
        drop(watcher);
        Ok(())
    }

    async fn free_when_unused(self: Arc<Self>) {
        loop {
            let repository = Arc::clone(&self);
            // Freeing hundreds of megabytes takes a while.
            let freed = task::spawn_blocking(move || repository.free_if_unused()).await;
            let Ok(Err(look_again_at)) = freed else {
                return;
            };
            tokio::time::sleep_until(look_again_at.into()).await;
        }
    }
}

impl FriggMcpServer {
    /// Test helper: frees unused caches earlier than after [`KEPT_UNUSED`].
    #[doc(hidden)]
    pub fn test_set_kept_unused(&self, kept_unused: Duration) {
        *lock(&self.runtime_state.repository_uses.kept_unused) = kept_unused;
    }

    /// The server for one tool call.
    pub(super) fn recording_uses(mut self) -> Self {
        self.session_state.uses = Some(Arc::new(CallUses {
            all: Arc::clone(&self.runtime_state.repository_uses),
            repository_ids: Mutex::default(),
        }));
        self
    }

    /// The server for work that goes on after the call that started it.
    pub(super) fn for_background_work(&self) -> Self {
        let mut server = self.clone();
        server.session_state.uses = None;
        server
    }

    /// Keeps the caches of `workspace` while the current call runs and for a while after it.
    pub(super) fn record_use(&self, workspace: &AttachedWorkspace) {
        let Some(call) = &self.session_state.uses else {
            return;
        };
        let repository_id = &workspace.repository_id;
        if lock(&call.repository_ids).insert(repository_id.clone()) && call.all.begin(repository_id)
        {
            let repository = UsedRepository {
                workspace: workspace.clone(),
                runtime_state: self.runtime_state.clone(),
                cache_state: self.cache_state.clone(),
                sessionless: Arc::clone(&self.sessionless),
            };
            task::spawn(Arc::new(repository).free_when_unused());
        }
    }
}
