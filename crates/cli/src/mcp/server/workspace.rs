//! Session workspace visibility, adoption rollback, watch leases, and repository release.
//!
//! Registration keeps a root known to the runtime. A session can see startup roots before
//! adoption, but naming one in a read request does not grant access to it.

use super::*;

impl FriggMcpSessionState {
    /// Starts detached. The runtime tracks the session's result cache weakly for watch events.
    pub(super) fn new(
        runtime_state: &FriggMcpRuntimeState,
        cache_state: &FriggMcpCacheState,
    ) -> Self {
        let result_handles = Arc::new(RwLock::new(SessionResultHandleCache::default()));
        runtime_state
            .session_result_handle_caches
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(Arc::downgrade(&result_handles));
        Self {
            inner: Arc::new(FriggMcpSessionStateInner {
                display_session_id: Uuid::now_v7().simple().to_string(),
                runtime_state: runtime_state.clone(),
                cache_state: cache_state.clone(),
                adopted_repository_ids: RwLock::new(BTreeSet::new()),
                openings: Mutex::default(),
                closed_repository: AtomicBool::new(false),
                workspace_attach_states: RwLock::new(BTreeMap::new()),
                session_default_repository_id: RwLock::new(None),
                result_handles,
            }),
            call: None,
            uses: None,
        }
    }

    /// Scope for result targets, close keys, and progress events, not the transport token.
    /// Sessionless calls share the `server` scope.
    pub(super) fn display_session_id(&self) -> String {
        match &self.call {
            Some(_) => "server".to_owned(),
            None => self.inner.display_session_id.clone(),
        }
    }
}

impl FriggMcpSessionStateInner {
    /// Releases a session lease. The last session also discards caches that rely on watch events.
    /// Use [`Self::release_in_background`] on async threads.
    fn release_repository_id(&self, repository_id: &str) {
        Self::release(&self.runtime_state, &self.cache_state, repository_id);
    }

    /// Offloads cache cleanup when running inside Tokio.
    fn release_in_background(&self, repository_ids: Vec<String>) {
        if repository_ids.is_empty() {
            return;
        }
        let runtime_state = self.runtime_state.clone();
        let cache_state = self.cache_state.clone();
        let release = move || {
            for repository_id in &repository_ids {
                Self::release(&runtime_state, &cache_state, repository_id);
            }
        };
        match tokio::runtime::Handle::try_current() {
            Ok(runtime) => drop(runtime.spawn_blocking(release)),
            Err(_) => release(),
        }
    }

    fn release(
        runtime_state: &FriggMcpRuntimeState,
        cache_state: &FriggMcpCacheState,
        repository_id: &str,
    ) {
        let released_by_all = {
            let mut registry = runtime_state
                .workspace_registry
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let remaining_sessions = registry.mark_session_released(repository_id);
            registry
                .workspace_by_repository_id(repository_id)
                .filter(|_| remaining_sessions == 0)
        };
        // Invalidate before releasing the lease so a new watcher cannot inherit unwatched data.
        if let Some(workspace) = &released_by_all {
            cache_state.forget_repository(runtime_state, workspace);
        }
        if let Some(watch_runtime) = runtime_state
            .watch_runtime
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_ref()
            .cloned()
        {
            watch_runtime.release_lease(repository_id);
        }
        if released_by_all.is_some() {
            // An attach may have pinned or adopted the root while the registry was unlocked.
            runtime_state
                .workspace_registry
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .prune_inactive_ephemeral_workspace(repository_id);
        }
    }
}

/// Only the call that created an adoption can request its rollback.
#[derive(Debug)]
pub(super) struct WorkspaceAdoption {
    pub(super) newly_adopted: bool,
}

/// Keeps an ephemeral root registered during attach or for the lifetime of a sessionless open.
pub(super) struct WorkspaceResolutionGuard {
    workspace_registry: Arc<RwLock<WorkspaceRegistry>>,
    repository_id: String,
    active: bool,
}

impl WorkspaceResolutionGuard {
    /// Takes ownership of a pending count already incremented under the registry lock.
    pub(super) fn new(
        workspace_registry: Arc<RwLock<WorkspaceRegistry>>,
        repository_id: String,
    ) -> Self {
        Self {
            workspace_registry,
            repository_id,
            active: true,
        }
    }

    fn release(&mut self) {
        if !self.active {
            return;
        }
        self.active = false;
        let mut registry = self
            .workspace_registry
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        registry.mark_workspace_pending_released(&self.repository_id);
        registry.prune_inactive_ephemeral_workspace(&self.repository_id);
    }
}

impl Drop for WorkspaceResolutionGuard {
    fn drop(&mut self) {
        self.release();
    }
}

/// Overlapping path attaches share one adoption. The last guard rolls it back only if none
/// succeeded. Keeping the adoption and confirming the session default are separate decisions.
pub(super) struct WorkspaceAttachRollbackGuard {
    session_state: FriggMcpSessionState,
    repository_id: String,
    previous_default_repository_id: Option<String>,
    set_default: bool,
    created_adoption: bool,
    active: bool,
}

impl WorkspaceAttachRollbackGuard {
    fn new(
        session_state: FriggMcpSessionState,
        repository_id: String,
        previous_default_repository_id: Option<String>,
        set_default: bool,
    ) -> Self {
        {
            let mut states = session_state
                .inner
                .workspace_attach_states
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let state = states.entry(repository_id.clone()).or_default();
            state.in_flight = state.in_flight.saturating_add(1);
        }

        Self {
            session_state,
            repository_id,
            previous_default_repository_id,
            set_default,
            created_adoption: false,
            active: true,
        }
    }

    pub(super) fn mark_created_adoption(&mut self) {
        self.created_adoption = true;
    }

    /// Confirms adoption and, if requested, the new default.
    pub(super) fn disarm(mut self) {
        self.finish(true);
    }

    fn finish(&mut self, completed: bool) {
        if !self.active {
            return;
        }
        self.active = false;

        let (rollback_previous_default_repository_id, restore_previous_default_repository_id) = {
            let mut states = self
                .session_state
                .inner
                .workspace_attach_states
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let state = states.entry(self.repository_id.clone()).or_default();
            state.in_flight = state.in_flight.saturating_sub(1);

            if completed {
                state.completed = true;
                state.rollback_requested = false;
                state.rollback_previous_default_repository_id = None;
                if self.set_default {
                    state.default_confirmed = true;
                    state.default_restore_requested = false;
                    state.default_restore_previous_default_repository_id = None;
                }
            } else if self.created_adoption {
                if !state.completed {
                    state.rollback_requested = true;
                    state.rollback_previous_default_repository_id =
                        self.previous_default_repository_id.clone();
                }
                if self.set_default && !state.default_confirmed {
                    state.default_restore_requested = true;
                    state.default_restore_previous_default_repository_id =
                        self.previous_default_repository_id.clone();
                }
            }

            let should_rollback =
                !state.completed && state.rollback_requested && state.in_flight == 0;
            let rollback_previous_default_repository_id =
                should_rollback.then(|| state.rollback_previous_default_repository_id.clone());
            let should_restore_default = state.completed
                && state.default_restore_requested
                && !state.default_confirmed
                && state.in_flight == 0;
            let restore_previous_default_repository_id = should_restore_default
                .then(|| state.default_restore_previous_default_repository_id.clone());
            if state.in_flight == 0
                && (state.completed || should_rollback || !state.rollback_requested)
            {
                states.remove(&self.repository_id);
            }
            (
                rollback_previous_default_repository_id,
                restore_previous_default_repository_id,
            )
        };

        if let Some(previous_default_repository_id) = rollback_previous_default_repository_id {
            self.rollback_adoption(previous_default_repository_id);
        } else if let Some(previous_default_repository_id) = restore_previous_default_repository_id
        {
            self.restore_previous_default(previous_default_repository_id);
        }
    }

    fn rollback_adoption(&self, previous_default_repository_id: Option<String>) {
        let previous_default_repository_id = {
            let mut adopted = self
                .session_state
                .inner
                .adopted_repository_ids
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if !adopted.remove(&self.repository_id) {
                return;
            }
            previous_default_repository_id
                .as_ref()
                .filter(|repository_id| adopted.contains(repository_id.as_str()))
                .cloned()
        };

        {
            let mut current = self
                .session_state
                .inner
                .session_default_repository_id
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if current.as_deref() == Some(self.repository_id.as_str()) {
                *current = previous_default_repository_id;
            }
        }

        self.session_state
            .inner
            .release_in_background(vec![self.repository_id.clone()]);
    }

    fn restore_previous_default(&self, previous_default_repository_id: Option<String>) {
        let previous_default_repository_id = {
            let adopted = self
                .session_state
                .inner
                .adopted_repository_ids
                .read()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            previous_default_repository_id
                .as_ref()
                .filter(|repository_id| adopted.contains(repository_id.as_str()))
                .cloned()
        };

        let mut current = self
            .session_state
            .inner
            .session_default_repository_id
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if current.as_deref() == Some(self.repository_id.as_str()) {
            *current = previous_default_repository_id;
        }
    }
}

impl Drop for WorkspaceAttachRollbackGuard {
    fn drop(&mut self) {
        self.finish(false);
    }
}

impl Drop for FriggMcpSessionStateInner {
    fn drop(&mut self) {
        let adopted_repository_ids = self
            .adopted_repository_ids
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .iter()
            .cloned()
            .collect::<Vec<_>>();
        self.release_in_background(adopted_repository_ids);
        self.runtime_state
            .session_result_handle_caches
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .retain(|cache| !std::ptr::eq(cache.as_ptr(), Arc::as_ptr(&self.result_handles)));
    }
}

impl FriggMcpServer {
    /// All roots registered with this server, including other sessions' ephemeral workspaces.
    pub(super) fn known_workspaces(&self) -> Vec<AttachedWorkspace> {
        self.runtime_state
            .workspace_registry
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .known_workspaces()
    }

    /// Configured startup roots that may be auto-adopted when the session is detached.
    pub(super) fn startup_workspaces(&self) -> Vec<AttachedWorkspace> {
        self.runtime_state
            .workspace_registry
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .startup_workspaces()
    }

    /// Only startup roots qualify. Another session's path attach cannot expand this set.
    pub(super) fn auto_adoptable_workspaces(&self) -> Vec<AttachedWorkspace> {
        self.startup_workspaces()
    }

    /// Sessions see adopted and startup roots; sessionless calls see all open repositories.
    pub(super) fn visible_workspaces(&self) -> Vec<AttachedWorkspace> {
        if let Some(call) = &self.session_state.call {
            return call.open_workspaces();
        }
        let mut visible = BTreeMap::new();
        {
            let registry = self
                .runtime_state
                .workspace_registry
                .read()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            for workspace in registry.startup_workspaces() {
                visible.insert(workspace.repository_id.clone(), workspace);
            }
            for repository_id in self
                .session_state
                .inner
                .adopted_repository_ids
                .read()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .iter()
            {
                if let Some(workspace) = registry.workspace_by_repository_id(repository_id) {
                    visible.insert(workspace.repository_id.clone(), workspace);
                }
            }
        }
        visible.into_values().collect()
    }

    /// Excludes unadopted startup roots in a session. Sessionless calls use all open repositories.
    pub(super) fn attached_workspaces(&self) -> Vec<AttachedWorkspace> {
        if let Some(call) = &self.session_state.call {
            return call.open_workspaces();
        }
        let adopted_repository_ids = self
            .session_state
            .inner
            .adopted_repository_ids
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .iter()
            .cloned()
            .collect::<Vec<_>>();
        let registry = self
            .runtime_state
            .workspace_registry
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        adopted_repository_ids
            .into_iter()
            .filter_map(|repository_id| registry.workspace_by_repository_id(&repository_id))
            .collect()
    }

    /// Session-default repository id used when tools omit `repository_id`.
    pub(super) fn current_repository_id(&self) -> Option<String> {
        self.session_state
            .inner
            .session_default_repository_id
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    /// Sets or clears the session-default repository (does not by itself adopt).
    pub(super) fn set_current_repository_id(&self, repository_id: Option<String>) {
        let mut current = self
            .session_state
            .inner
            .session_default_repository_id
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *current = repository_id;
    }

    /// Whether a repository id is in the session-visible set (adopted or startup-known).
    pub(super) fn is_visible_repository_id(&self, repository_id: &str) -> bool {
        let registry = self
            .runtime_state
            .workspace_registry
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if registry.is_startup_repository_id(repository_id) {
            return true;
        }
        let Some(workspace) = registry.workspace_by_any_repository_id(repository_id) else {
            return false;
        };
        self.session_state
            .inner
            .adopted_repository_ids
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .contains(&workspace.repository_id)
    }

    /// Repeated adoption can change the default without taking another watch lease.
    pub(super) fn adopt_workspace(
        &self,
        workspace: &AttachedWorkspace,
        set_default: bool,
    ) -> Result<WorkspaceAdoption, ErrorData> {
        self.record_use(workspace);
        // Visibility checks take the registry lock first. Release the adoption lock
        // before acquiring a lease or updating the registry.
        let newly_adopted = {
            let mut adopted = self
                .session_state
                .inner
                .adopted_repository_ids
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            adopted.insert(workspace.repository_id.clone())
        };

        if newly_adopted {
            // Acquire the lease before incrementing the session count so a concurrent release
            // cannot stop the watcher while leaving its caches in use.
            if let Some(watch_runtime) = self.watch_runtime() {
                match watch_runtime.acquire_lease(workspace) {
                    Ok(false) => {}
                    Ok(true) => self.forget_replaced_repository(workspace),
                    Err(err) => {
                        self.session_state
                            .inner
                            .adopted_repository_ids
                            .write()
                            .unwrap_or_else(|poisoned| poisoned.into_inner())
                            .remove(&workspace.repository_id);
                        return Err(Self::map_frigg_error(err));
                    }
                }
            }
            self.runtime_state
                .workspace_registry
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .mark_session_adopted(&workspace.repository_id);
        } else {
            self.watch_replaced_directory(workspace);
        }

        if set_default {
            self.set_current_repository_id(Some(workspace.repository_id.clone()));
        }

        Ok(WorkspaceAdoption { newly_adopted })
    }

    fn watch_runtime(&self) -> Option<Arc<crate::watch::WatchRuntime>> {
        self.runtime_state
            .watch_runtime
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    /// Renews the watch lease if the directory was replaced at the same path.
    pub(super) fn watch_replaced_directory(&self, workspace: &AttachedWorkspace) {
        let Some(watch_runtime) = self.watch_runtime() else {
            return;
        };
        match watch_runtime.renew_lease(workspace) {
            Ok(false) => {}
            Ok(true) => self.forget_replaced_repository(workspace),
            Err(error) => warn!(
                repository_id = %workspace.repository_id,
                error = %error,
                "failed to watch a repository again"
            ),
        }
    }

    /// Discard state that may have changed during the gap between watchers.
    fn forget_replaced_repository(&self, workspace: &AttachedWorkspace) {
        if let Some(resolvers) = self
            .runtime_state
            .workspace_registry
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .active_resolvers_mut(&workspace.repository_id)
        {
            resolvers.clear();
        }
        crate::manifest_validation::forget_file_checks(&workspace.root);
        self.cache_state
            .forget_repository(&self.runtime_state, workspace);
    }

    /// Path-based attach only: arms a rollback guard so failed attach can reverse adoption.
    pub(super) fn workspace_attach_path_rollback_guard(
        &self,
        path: Option<&str>,
        previous_default_repository_id: Option<String>,
        workspace: &AttachedWorkspace,
        set_default: bool,
    ) -> Option<WorkspaceAttachRollbackGuard> {
        path?;

        Some(WorkspaceAttachRollbackGuard::new(
            self.session_state.clone(),
            workspace.repository_id.clone(),
            previous_default_repository_id,
            set_default,
        ))
    }

    /// Drops this session's opening and result bindings. Other sessions keep their leases.
    pub(super) fn detach_workspace(
        &self,
        repository_id: &str,
    ) -> Result<Option<AttachedWorkspace>, ErrorData> {
        let canonical_repository_id = {
            let registry = self
                .runtime_state
                .workspace_registry
                .read()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            registry
                .workspace_by_any_repository_id(repository_id)
                .map(|workspace| workspace.repository_id)
                .unwrap_or_else(|| repository_id.to_owned())
        };
        let removed = {
            let mut adopted = self
                .session_state
                .inner
                .adopted_repository_ids
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            adopted.remove(&canonical_repository_id)
        };
        if !removed {
            return Ok(None);
        }
        self.session_state
            .inner
            .workspace_attach_states
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&canonical_repository_id);
        self.session_state
            .inner
            .openings
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&canonical_repository_id);
        self.session_state
            .inner
            .closed_repository
            .store(true, Ordering::Relaxed);

        if self.current_repository_id().as_deref() == Some(canonical_repository_id.as_str()) {
            self.set_current_repository_id(None);
        }
        let detached_workspace = self
            .runtime_state
            .workspace_registry
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .workspace_by_repository_id(&canonical_repository_id);
        self.forget_own_result_handles(&canonical_repository_id);
        self.session_state
            .inner
            .release_repository_id(&canonical_repository_id);

        Ok(detached_workspace)
    }

    /// Reuses one close key per session opening. Persistent roots have no close key.
    pub(super) fn close_key_for_session(&self, workspace: &AttachedWorkspace) -> Option<String> {
        if self.stays_open(workspace) {
            return None;
        }
        let opening = *self
            .session_state
            .inner
            .openings
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .entry(workspace.repository_id.clone())
            .or_insert_with(|| self.sessionless.next_number());
        Some(
            self.sessionless
                .close_key(&self.result_target_scope(), 0, opening),
        )
    }

    pub(super) fn has_closed_repository(&self) -> bool {
        self.session_state
            .inner
            .closed_repository
            .load(Ordering::Relaxed)
    }

    pub(super) fn session_has_adopted_repository(&self, repository_id: &str) -> bool {
        if let Some(call) = &self.session_state.call {
            return call
                .open_workspaces()
                .iter()
                .any(|workspace| workspace.repository_id == repository_id);
        }
        self.session_state
            .inner
            .adopted_repository_ids
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .contains(repository_id)
    }

    pub(super) fn ensure_workspace_attach_still_adopted(
        &self,
        repository_id: &str,
    ) -> Result<(), ErrorData> {
        if self.session_has_adopted_repository(repository_id) {
            return Ok(());
        }

        Err(Self::invalid_params(
            "workspace_attach was cancelled by workspace_detach before completion",
            Some(json!({ "repository_id": repository_id })),
        ))
    }

    /// Session-default workspace when one is set and still registered.
    pub(super) fn current_workspace(&self) -> Option<AttachedWorkspace> {
        let repository_id = self.current_repository_id()?;
        self.runtime_state
            .workspace_registry
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .workspace_by_repository_id(&repository_id)
    }

    pub(super) fn no_attached_workspaces_error(action: &str) -> ErrorData {
        let attach_path = std::env::current_dir()
            .ok()
            .map(|path| path.display().to_string())
            .unwrap_or_else(|| "<repo root or any file inside it>".to_owned());
        Self::resource_not_found(
            "no repositories are adopted for this session",
            Some(json!({
                "attached_repositories": [],
                "action": action,
                "hint": "Call workspace with next_params.path, then retry.",
                "next_tool": "workspace",
                "next_params": { "path": attach_path },
            })),
        )
    }

    pub(super) fn workspace_detach_requires_repository_id_error(
        attached: &[AttachedWorkspace],
    ) -> ErrorData {
        let attached_repositories = attached
            .iter()
            .map(|workspace| workspace.repository_id.clone())
            .collect::<Vec<_>>();
        Self::invalid_params(
            "repository_id is required when no session default repository is set",
            Some(json!({
                "attached_repositories": attached_repositories,
                "action": "workspace_detach",
                "hint": "Pass one of the attached repository ids as repository_id.",
            })),
        )
    }

    /// Resolve the tool's read scope and record repository use. Without an id or default,
    /// a stateful call can span all adoptions; a sessionless call must select one root.
    pub(super) fn attached_workspaces_for_repository(
        &self,
        repository_id: Option<&str>,
    ) -> Result<Vec<AttachedWorkspace>, ErrorData> {
        if let Some(call) = &self.session_state.call {
            let workspace = self.workspace_without_session(call, repository_id)?;
            return Ok(vec![workspace]);
        }
        let workspaces = self.adopted_workspaces_for_repository(repository_id)?;
        for workspace in &workspaces {
            self.record_use(workspace);
            self.watch_replaced_directory(workspace);
        }
        Ok(workspaces)
    }

    fn adopted_workspaces_for_repository(
        &self,
        repository_id: Option<&str>,
    ) -> Result<Vec<AttachedWorkspace>, ErrorData> {
        let adopted_repository_ids = self
            .session_state
            .inner
            .adopted_repository_ids
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .iter()
            .cloned()
            .collect::<Vec<_>>();

        if let Some(repository_id) = repository_id.map(str::to_owned) {
            let workspace = {
                let registry = self
                    .runtime_state
                    .workspace_registry
                    .read()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                registry.workspace_by_repository_id(&repository_id)
            };
            let Some(workspace) = workspace else {
                return Err(Self::resource_not_found(
                    "repository_id not found",
                    Some(json!({ "repository_id": repository_id })),
                ));
            };

            let is_adopted = adopted_repository_ids
                .iter()
                .any(|id| id == &workspace.repository_id);
            if is_adopted {
                return Ok(vec![workspace]);
            }
            return Err(Self::resource_not_found(
                "repository_id is not adopted for this session",
                Some(json!({
                    "repository_id": repository_id,
                    "attached_repositories": adopted_repository_ids,
                    "hint": "Call workspace with next_params, then retry.",
                    "next_tool": "workspace",
                    "next_params": { "repository_id": workspace.repository_id },
                })),
            ));
        }

        if let Some(repository_id) = self.current_repository_id() {
            let registry = self
                .runtime_state
                .workspace_registry
                .read()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let Some(workspace) = registry.workspace_by_repository_id(&repository_id) else {
                return Err(Self::resource_not_found(
                    "repository_id not found",
                    Some(json!({ "repository_id": repository_id })),
                ));
            };
            if adopted_repository_ids
                .iter()
                .any(|id| id == &workspace.repository_id)
            {
                return Ok(vec![workspace]);
            }
            return Err(Self::resource_not_found(
                "current repository is not adopted for this session",
                Some(json!({
                    "repository_id": repository_id,
                    "attached_repositories": adopted_repository_ids,
                    "hint": "Call workspace with next_params, then retry.",
                    "next_tool": "workspace",
                    "next_params": { "repository_id": repository_id },
                })),
            ));
        }

        // An explicit close disables working-directory fallback, not startup-root selection.
        if adopted_repository_ids.is_empty() {
            let auto_adoptable_workspaces = self.auto_adoptable_workspaces();
            if let [workspace] = auto_adoptable_workspaces.as_slice() {
                self.adopt_workspace(workspace, true)?;
                self.repeat_stopped_index_run(workspace);
                return Ok(vec![workspace.clone()]);
            }
            if !self.has_closed_repository()
                && let Ok(current_dir) = std::env::current_dir()
            {
                let current_dir = current_dir.display().to_string();
                if let Ok((workspace, _, _, _)) = self.resolve_workspace_target(
                    Some(&current_dir),
                    None,
                    WorkspaceResolveMode::GitRoot,
                ) {
                    self.adopt_workspace(&workspace, true)?;
                    self.repeat_stopped_index_run(&workspace);
                    return Ok(vec![workspace]);
                }
            }
        }

        let registry = self
            .runtime_state
            .workspace_registry
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let workspaces = adopted_repository_ids
            .into_iter()
            .filter_map(|repository_id| registry.workspace_by_repository_id(&repository_id))
            .collect::<Vec<_>>();
        if workspaces.is_empty() {
            return Err(Self::no_attached_workspaces_error("workspace"));
        }

        Ok(workspaces)
    }

    pub(super) fn roots_for_repository(
        &self,
        repository_id: Option<&str>,
    ) -> Result<Vec<(String, PathBuf)>, ErrorData> {
        Ok(self
            .attached_workspaces_for_repository(repository_id)?
            .into_iter()
            .map(|workspace| (workspace.repository_id, workspace.root))
            .collect())
    }

    pub(super) fn effective_attach_directory(path: &Path) -> Result<PathBuf, ErrorData> {
        if path.exists() {
            let metadata = fs::metadata(path).map_err(|err| {
                Self::invalid_params(
                    format!("failed to inspect attach path {}: {err}", path.display()),
                    Some(json!({ "path": path.display().to_string() })),
                )
            })?;
            let directory = if metadata.is_dir() {
                path.to_path_buf()
            } else {
                path.parent().map(Path::to_path_buf).ok_or_else(|| {
                    Self::invalid_params(
                        "workspace_attach path has no parent directory",
                        Some(json!({ "path": path.display().to_string() })),
                    )
                })?
            };
            return directory.canonicalize().map_err(|err| {
                Self::invalid_params(
                    format!(
                        "failed to canonicalize attach path {}: {err}",
                        directory.display()
                    ),
                    Some(json!({ "path": path.display().to_string() })),
                )
            });
        }

        Self::canonicalize_existing_ancestor(path)?.ok_or_else(|| {
            Self::invalid_params(
                "workspace_attach path does not exist and has no existing ancestor",
                Some(json!({ "path": path.display().to_string() })),
            )
        })
    }

    pub(super) fn find_git_root(start: &Path) -> Option<PathBuf> {
        start.ancestors().find_map(|ancestor| {
            ancestor
                .join(".git")
                .exists()
                .then(|| ancestor.to_path_buf())
        })
    }

    pub(super) fn relative_attach_path_has_parent(path: &Path) -> bool {
        path.components()
            .any(|component| matches!(component, std::path::Component::ParentDir))
    }

    pub(super) fn authorized_attach_roots(&self) -> Vec<PathBuf> {
        let mut roots = BTreeSet::new();
        for workspace in self.startup_workspaces() {
            roots.insert(workspace.root);
        }
        for workspace in self.attached_workspaces() {
            roots.insert(workspace.root);
        }
        if let Ok(current_dir) = std::env::current_dir() {
            let current_root = Self::find_git_root(&current_dir).unwrap_or(current_dir);
            roots.insert(
                current_root
                    .canonicalize()
                    .unwrap_or_else(|_| current_root.to_path_buf()),
            );
        }
        roots.into_iter().collect()
    }

    pub(super) fn authorize_attach_root(&self, root: &Path) -> Result<(), ErrorData> {
        let root = root.canonicalize().map_err(|err| {
            Self::invalid_params(
                format!(
                    "failed to canonicalize attach root {}: {err}",
                    root.display()
                ),
                Some(json!({ "path": root.display().to_string() })),
            )
        })?;
        let authorized_roots = self.authorized_attach_roots();
        if authorized_roots
            .iter()
            .any(|authorized_root| root.starts_with(authorized_root))
        {
            return Ok(());
        }

        Err(Self::access_denied(
            "workspace attach path is outside authorized workspace roots",
            Some(json!({
                "path": root.display().to_string(),
                "authorized_roots": authorized_roots
                    .iter()
                    .map(|root| root.display().to_string())
                    .collect::<Vec<_>>(),
            })),
        ))
    }
}
