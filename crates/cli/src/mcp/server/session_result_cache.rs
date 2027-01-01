//! Session-local match anchors and continuation bindings, never result rows.
//!
//! Detach affects only the current session. Watch events invalidate results across all live
//! sessions. Sessionless HTTP uses `SessionlessCall` to issue and validate tokens instead.

use super::*;
use crate::mcp::server_cache::{ContinuationBinding, SessionContinuationCache};
use crate::mcp::types::{ContinuationValidationError, ResultUnit};

/// Source anchor or failure reason for a proof read or navigation target.
#[derive(Debug, Clone)]
pub(super) enum SessionResultHandleLookup {
    Found(crate::mcp::server_cache::ResultHandleMatchAnchor),
    /// Not a result match in the current scope. No lookup was attempted.
    #[allow(dead_code)]
    TargetScopeMismatch,
    /// Unknown or expired handle, or a sessionless match that no longer validates.
    StaleHandle,
    /// The session still has this handle but not the requested match under it.
    MixedHandle {
        foreign_handle_has_match: bool,
        foreign_handle: Option<String>,
    },
}

impl FriggMcpServer {
    /// Stores bound matches for a stateful session. Sessionless calls issue match ids directly.
    pub(super) fn store_session_result_handle(
        &self,
        _tool_name: &'static str,
        matches: BTreeMap<String, crate::mcp::server_cache::ResultHandleMatchAnchor>,
    ) -> Option<String> {
        if matches.is_empty() {
            return None;
        }

        let now = Instant::now();
        let mut cache = self
            .session_state
            .inner
            .result_handles
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Self::prune_session_result_handles(&mut cache, now);
        cache.next_id = cache.next_id.saturating_add(1);
        let handle = format!("result-{:06}", cache.next_id);
        cache.insertion_order.push_back(handle.clone());
        cache.entries.insert(
            handle.clone(),
            SessionResultHandleEntry {
                generated_at: now,
                origin_tool: _tool_name,
                matches,
            },
        );
        while cache.entries.len() > Self::SESSION_RESULT_HANDLE_MAX_ENTRIES {
            if let Some(oldest) = cache.insertion_order.pop_front() {
                cache.entries.remove(&oldest);
            } else {
                break;
            }
        }
        Some(handle)
    }

    fn prune_session_result_handles(cache: &mut SessionResultHandleCache, now: Instant) {
        while let Some(oldest) = cache.insertion_order.front().cloned() {
            let Some(entry) = cache.entries.get(&oldest) else {
                cache.insertion_order.pop_front();
                continue;
            };
            if now.duration_since(entry.generated_at) < Self::SESSION_RESULT_HANDLE_TTL {
                break;
            }
            cache.insertion_order.pop_front();
            cache.entries.remove(&oldest);
        }
    }

    /// Stateful tokens name a cached binding; sessionless tokens carry the offset themselves.
    #[allow(dead_code)]
    pub(super) fn store_session_continuation(&self, binding: ContinuationBinding) -> String {
        if let Some(call) = &self.session_state.call {
            return call.continuation(&binding);
        }
        let now = Instant::now();
        let mut cache = self
            .session_state
            .inner
            .result_handles
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Self::prune_session_continuations(&mut cache.continuations, now);
        cache.continuations.next_id = cache.continuations.next_id.saturating_add(1);
        let session_prefix = self.session_state.display_session_id();
        let token = format!(
            "continuation-{}-{:06}",
            session_prefix, cache.continuations.next_id
        );
        cache.continuations.insertion_order.push_back(token.clone());
        cache.continuations.entries.insert(
            token.clone(),
            crate::mcp::server_cache::SessionContinuationEntry {
                generated_at: now,
                binding,
            },
        );
        while cache.continuations.entries.len() > Self::SESSION_CONTINUATION_MAX_ENTRIES {
            if let Some(oldest) = cache.continuations.insertion_order.pop_front() {
                cache.continuations.entries.remove(&oldest);
            } else {
                break;
            }
        }
        token
    }

    /// A sizing hint only. Sessionless offsets must match the request before allocation;
    /// both modes still require [`Self::session_continuation_lookup`] before replay.
    pub(super) fn session_continuation_position(
        &self,
        token: &str,
        binding: ContinuationBinding,
    ) -> Result<usize, ContinuationValidationError> {
        if let Some(call) = &self.session_state.call {
            return call.continuation_position(token, binding);
        }
        let position = self
            .session_state
            .inner
            .result_handles
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .continuations
            .entries
            .get(token)
            .map_or(0, |entry| entry.binding.next_position);
        Ok(position)
    }

    /// Checks request identity and snapshot freshness before accepting a replay offset.
    #[allow(clippy::too_many_arguments)]
    #[allow(dead_code)]
    pub(super) fn session_continuation_lookup(
        &self,
        token: &str,
        tool: &'static str,
        request_digest: &str,
        repository_ids: &[String],
        snapshot_fingerprints: &[String],
        unit: ResultUnit,
    ) -> Result<ContinuationBinding, ContinuationValidationError> {
        if let Some(call) = &self.session_state.call {
            let binding = ContinuationBinding {
                tool,
                request_digest: request_digest.to_owned(),
                repository_ids: repository_ids.to_vec(),
                snapshot_fingerprints: snapshot_fingerprints.to_vec(),
                unit,
                next_position: 0,
            };
            return call.continue_from(token, binding);
        }
        let now = Instant::now();
        let session_prefix = self.session_state.display_session_id();
        let expected_prefix = format!("continuation-{session_prefix}-");
        if !token.starts_with(&expected_prefix) {
            return Err(ContinuationValidationError::scope_mismatch());
        }
        let mut cache = self
            .session_state
            .inner
            .result_handles
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Self::prune_session_continuations(&mut cache.continuations, now);
        let Some(entry) = cache.continuations.entries.get(token) else {
            return Err(ContinuationValidationError::stale());
        };
        let binding = &entry.binding;
        if binding.tool != tool
            || binding.request_digest != request_digest
            || binding.repository_ids != repository_ids
            || binding.unit != unit
        {
            return Err(ContinuationValidationError::scope_mismatch());
        }
        if binding.snapshot_fingerprints != snapshot_fingerprints {
            return Err(ContinuationValidationError::stale());
        }
        Ok(binding.clone())
    }

    #[allow(dead_code)]
    fn prune_session_continuations(cache: &mut SessionContinuationCache, now: Instant) {
        while let Some(oldest) = cache.insertion_order.front().cloned() {
            let Some(entry) = cache.entries.get(&oldest) else {
                cache.insertion_order.pop_front();
                continue;
            };
            if now.duration_since(entry.generated_at) < Self::SESSION_CONTINUATION_TTL {
                break;
            }
            cache.insertion_order.pop_front();
            cache.entries.remove(&oldest);
        }
    }

    #[cfg(test)]
    pub(super) fn session_result_handle_match(
        &self,
        result_handle: &str,
        match_id: &str,
    ) -> Option<crate::mcp::server_cache::ResultHandleMatchAnchor> {
        match self.session_result_handle_lookup(result_handle, match_id) {
            SessionResultHandleLookup::Found(anchor) => Some(anchor),
            SessionResultHandleLookup::StaleHandle
            | SessionResultHandleLookup::TargetScopeMismatch
            | SessionResultHandleLookup::MixedHandle { .. } => None,
        }
    }

    /// Only a session cache can distinguish a mixed handle from a stale one.
    pub(super) fn session_result_handle_lookup(
        &self,
        result_handle: &str,
        match_id: &str,
    ) -> SessionResultHandleLookup {
        if let Some(call) = &self.session_state.call {
            return match call.anchor(result_handle, match_id) {
                Some((_, anchor)) => SessionResultHandleLookup::Found(anchor),
                None => SessionResultHandleLookup::StaleHandle,
            };
        }
        let now = Instant::now();
        let mut cache = self
            .session_state
            .inner
            .result_handles
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Self::prune_session_result_handles(&mut cache, now);
        let Some(entry) = cache.entries.get(result_handle) else {
            return SessionResultHandleLookup::StaleHandle;
        };
        if let Some(anchor) = entry.matches.get(match_id).cloned() {
            return SessionResultHandleLookup::Found(anchor);
        }
        let foreign_handle = cache.entries.iter().find_map(|(handle, other)| {
            if handle == result_handle {
                return None;
            }
            other.matches.contains_key(match_id).then(|| handle.clone())
        });
        SessionResultHandleLookup::MixedHandle {
            foreign_handle_has_match: foreign_handle.is_some(),
            foreign_handle,
        }
    }

    /// Check the issued target's scope first: different sessions can reuse the same handle id.
    pub(super) fn session_result_target_lookup(
        &self,
        target: &crate::mcp::types::TargetRef,
    ) -> SessionResultHandleLookup {
        let crate::mcp::types::TargetRef::ResultMatch {
            result_handle,
            match_id,
            target_scope,
        } = target
        else {
            return SessionResultHandleLookup::TargetScopeMismatch;
        };
        if target_scope != &self.session_state.display_session_id() {
            return SessionResultHandleLookup::TargetScopeMismatch;
        }
        self.session_result_handle_lookup(result_handle, match_id)
    }

    /// Drops whole handles and continuations touching these repositories across all live sessions.
    pub(super) fn invalidate_session_result_handles_for_repository_ids<'a>(
        &self,
        repository_ids: impl IntoIterator<Item = &'a str>,
    ) {
        let repository_ids = repository_ids.into_iter().collect::<Vec<_>>();
        if repository_ids.is_empty() {
            return;
        }
        self.for_each_session_result_handle_cache(|cache| {
            Self::drop_repository_handles(cache, &repository_ids);
            Self::drop_repository_continuations(cache, &repository_ids);
        });
    }

    fn drop_repository_handles(cache: &mut SessionResultHandleCache, repository_ids: &[&str]) {
        cache.entries.retain(|_, entry| {
            !entry
                .matches
                .values()
                .any(|anchor| repository_ids.contains(&anchor.repository_id.as_str()))
        });
        let entries = &cache.entries;
        cache
            .insertion_order
            .retain(|handle| entries.contains_key(handle));
    }

    fn drop_repository_continuations(
        cache: &mut SessionResultHandleCache,
        repository_ids: &[&str],
    ) {
        let SessionContinuationCache {
            entries,
            insertion_order,
            ..
        } = &mut cache.continuations;
        entries.retain(|_, entry| {
            !entry
                .binding
                .repository_ids
                .iter()
                .any(|repository_id| repository_ids.contains(&repository_id.as_str()))
        });
        insertion_order.retain(|token| entries.contains_key(token));
    }

    /// Drops the handles and continuations of a repository that this session no longer uses.
    pub(super) fn forget_own_result_handles(&self, repository_id: &str) {
        let mut cache = self
            .session_state
            .inner
            .result_handles
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Self::drop_repository_handles(&mut cache, &[repository_id]);
        Self::drop_repository_continuations(&mut cache, &[repository_id]);
    }

    /// Removes dirty anchors across live sessions, preserving handles with clean matches.
    /// An empty list means no changes. For unknown paths, use
    /// [`Self::invalidate_session_result_handles_for_repository_ids`].
    pub(super) fn invalidate_session_result_handles_for_paths(
        &self,
        repository_ids: &[&str],
        dirty_paths: &[String],
    ) {
        if repository_ids.is_empty() || dirty_paths.is_empty() {
            return;
        }
        let dirty: BTreeSet<String> = dirty_paths
            .iter()
            .map(|path| Self::normalize_handle_path(path))
            .filter(|path| !path.is_empty())
            .collect();
        if dirty.is_empty() {
            return;
        }

        self.for_each_session_result_handle_cache(|cache| {
            let mut empty_handles = Vec::new();
            for (handle, entry) in cache.entries.iter_mut() {
                entry.matches.retain(|_, anchor| {
                    let repo_hit = repository_ids
                        .iter()
                        .any(|repository_id| anchor.repository_id == *repository_id);
                    if !repo_hit {
                        return true;
                    }
                    let anchor_path = Self::normalize_handle_path(&anchor.path);
                    !Self::handle_path_is_dirty(&anchor_path, &dirty)
                });
                if entry.matches.is_empty() {
                    empty_handles.push(handle.clone());
                }
            }
            for handle in empty_handles {
                cache.entries.remove(&handle);
                cache.insertion_order.retain(|h| h != &handle);
            }
        });
        // A single edit can reorder the whole result set, invalidating every page in scope.
        self.for_each_session_result_handle_cache(|cache| {
            Self::drop_repository_continuations(cache, repository_ids);
        });
    }

    fn normalize_handle_path(path: &str) -> String {
        let mut normalized = path.replace('\\', "/");
        while normalized.starts_with("./") {
            normalized = normalized[2..].to_owned();
        }
        normalized = normalized.trim_start_matches('/').to_owned();
        while normalized.ends_with('/') && !normalized.is_empty() {
            normalized.pop();
        }
        normalized
    }

    /// Compare normalized repository-relative paths and ancestors, never basenames alone.
    fn handle_path_is_dirty(anchor_path: &str, dirty: &BTreeSet<String>) -> bool {
        Path::new(anchor_path)
            .ancestors()
            .filter_map(Path::to_str)
            .any(|path| dirty.contains(path))
    }

    /// The callback holds the registry write lock, then the session cache write lock.
    /// Registering or releasing a session here would reacquire the registry lock.
    fn for_each_session_result_handle_cache(
        &self,
        mut f: impl FnMut(&mut SessionResultHandleCache),
    ) {
        let mut registry = self
            .runtime_state
            .session_result_handle_caches
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        registry.retain(|weak| {
            if let Some(cache) = weak.upgrade() {
                let mut guard = cache
                    .write()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                f(&mut guard);
                true
            } else {
                false
            }
        });
    }

    /// `search_batch` discards probe handles because clients only receive the batch results.
    pub(super) fn drop_session_result_handle(&self, result_handle: &str) {
        if result_handle.is_empty() {
            return;
        }
        let mut cache = self
            .session_state
            .inner
            .result_handles
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        cache.entries.remove(result_handle);
        cache
            .insertion_order
            .retain(|handle| handle != result_handle);
    }
}
