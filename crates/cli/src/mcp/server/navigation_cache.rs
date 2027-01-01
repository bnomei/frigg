//! Cache heuristic reference scans across requests, not complete navigation responses.
//!
//! Repository invalidation advances a shared epoch so scans started before a manifest
//! refresh cannot repopulate the cache with stale results.

use super::*;
use crate::mcp::server::runtime_cache::serialized_value_estimated_bytes;

impl FriggMcpServer {
    /// Evict only this repository's entries. In-flight scans of any repository
    /// can lose their cache write when the shared epoch changes.
    pub(super) fn invalidate_repository_navigation_caches(&self, repository_id: &str) {
        self.cache_state
            .heuristic_reference_cache_epoch
            .fetch_add(1, Ordering::Relaxed);
        let mut heuristic_reference_cache = self
            .cache_state
            .heuristic_reference_cache
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let before = heuristic_reference_cache.len();
        heuristic_reference_cache.retain(|key, _| key.repository_id != repository_id);
        self.record_runtime_cache_event(
            RuntimeCacheFamily::HeuristicReference,
            RuntimeCacheEvent::Invalidation,
            before.saturating_sub(heuristic_reference_cache.len()),
        );
    }

    pub(super) fn cached_heuristic_references(
        &self,
        cache_key: &HeuristicReferenceCacheKey,
    ) -> Option<CachedHeuristicReferences> {
        let cached = self
            .cache_state
            .heuristic_reference_cache
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(cache_key)
            .cloned();
        self.record_runtime_cache_event(
            RuntimeCacheFamily::HeuristicReference,
            if cached.is_some() {
                RuntimeCacheEvent::Hit
            } else {
                RuntimeCacheEvent::Miss
            },
            1,
        );
        cached
    }

    #[cfg(test)]
    pub(super) fn cache_heuristic_references(
        &self,
        cache_key: HeuristicReferenceCacheKey,
        references: Vec<HeuristicReference>,
        source_files_discovered: usize,
        source_read_diagnostics_count: usize,
        source_files_loaded: usize,
        source_bytes_loaded: u64,
    ) {
        self.cache_heuristic_references_observing_epoch(
            cache_key,
            CachedHeuristicReferences {
                references: std::sync::Arc::new(references),
                source_files_discovered,
                source_read_diagnostics_count,
                source_files_loaded,
                source_bytes_loaded,
            },
            None,
        );
    }

    /// Pass the epoch sampled before scanning. Checking it under the write lock
    /// keeps invalidation from evicting entries between the check and insertion.
    pub(super) fn cache_heuristic_references_observing_epoch(
        &self,
        cache_key: HeuristicReferenceCacheKey,
        cached: CachedHeuristicReferences,
        cache_epoch: Option<u64>,
    ) {
        let mut cache = self
            .cache_state
            .heuristic_reference_cache
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(cache_epoch) = cache_epoch
            && self
                .cache_state
                .heuristic_reference_cache_epoch
                .load(Ordering::Relaxed)
                != cache_epoch
        {
            return;
        }

        let inserted = cache.insert(cache_key, cached).is_none();
        if inserted {
            self.record_runtime_cache_event(
                RuntimeCacheFamily::HeuristicReference,
                RuntimeCacheEvent::Insert,
                1,
            );
        }
        self.trim_runtime_cache_to_budget(
            RuntimeCacheFamily::HeuristicReference,
            &mut cache,
            |_, entry| {
                serialized_value_estimated_bytes(entry.references.as_ref())
                    .saturating_add(entry.source_files_loaded.saturating_mul(32))
            },
        );
    }
}
