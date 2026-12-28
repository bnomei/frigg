//! Snapshot-scoped decoded retrieval projection caches.
//!
//! The projection service keeps decoded projection families in process-wide caches so repeated
//! search and navigation requests can reuse them across requests. These caches are intentionally
//! bounded and repository-invalidated to keep long-lived MCP servers memory-stable.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError, RwLock};

use crate::storage::{
    PathAnchorSketchProjection, PathRelationProjection, PathSurfaceTermProjection,
    SubtreeCoverageProjection,
};

use super::graph_channel::HybridGraphStore;
use super::overlay_projection::StoredEntrypointSurfaceProjection;
use super::overlay_projection::StoredTestSubjectProjection;
use super::path_witness_projection::StoredPathWitnessProjection;
use super::types::HybridPathWitnessProjectionCacheKey;

mod changed_files;
mod loaders;
mod query;

pub(crate) use changed_files::{ChangedFiles, FileChanges};
pub(super) use changed_files::{QuestionTerms, RowsByPath};

const PROJECTION_SERVICE_CACHE_MAX_ENTRIES: usize = 16;

fn trim_projection_cache<K, V>(cache: &mut BTreeMap<K, V>)
where
    K: Ord,
{
    while cache.len() > PROJECTION_SERVICE_CACHE_MAX_ENTRIES {
        let _ = cache.pop_first();
    }
}

#[allow(clippy::type_complexity)]
#[derive(Clone, Default)]
/// Shared decoded projection cache service reused by request-scoped searchers.
pub(crate) struct ProjectionStoreService {
    path_witness_cache: Arc<
        RwLock<
            BTreeMap<HybridPathWitnessProjectionCacheKey, Arc<Vec<StoredPathWitnessProjection>>>,
        >,
    >,
    test_subject_cache: Arc<
        RwLock<
            BTreeMap<HybridPathWitnessProjectionCacheKey, Arc<Vec<StoredTestSubjectProjection>>>,
        >,
    >,
    entrypoint_surface_cache: Arc<
        RwLock<
            BTreeMap<
                HybridPathWitnessProjectionCacheKey,
                Arc<Vec<StoredEntrypointSurfaceProjection>>,
            >,
        >,
    >,
    path_relation_cache: Arc<
        RwLock<BTreeMap<HybridPathWitnessProjectionCacheKey, Arc<Vec<PathRelationProjection>>>>,
    >,
    subtree_coverage_cache: Arc<
        RwLock<BTreeMap<HybridPathWitnessProjectionCacheKey, Arc<Vec<SubtreeCoverageProjection>>>>,
    >,
    path_surface_term_cache: Arc<
        RwLock<
            BTreeMap<
                HybridPathWitnessProjectionCacheKey,
                Arc<BTreeMap<String, PathSurfaceTermProjection>>,
            >,
        >,
    >,
    path_anchor_sketch_cache: Arc<
        RwLock<
            BTreeMap<
                HybridPathWitnessProjectionCacheKey,
                Arc<BTreeMap<String, Vec<PathAnchorSketchProjection>>>,
            >,
        >,
    >,
    projected_graph_adjacency_cache:
        Arc<RwLock<BTreeMap<HybridPathWitnessProjectionCacheKey, Arc<ProjectedGraphRelations>>>>,
    /// Changed files per repository, as the last question found them.
    changed_files: Arc<Mutex<BTreeMap<String, Arc<ChangedFiles>>>>,
    /// Graphs for queries that stored relations cannot answer.
    pub(super) hybrid_graphs: Arc<HybridGraphStore>,
    projection_cache_epoch: Arc<AtomicU64>,
    /// SCIP key of the stored rows per repository, as the last query read it.
    observed_scip_keys: Arc<Mutex<BTreeMap<String, String>>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ProjectedGraphAdjacentRelation {
    pub direction_rank: u8,
    pub target_path: String,
    pub relation_index: usize,
}

/// Relations of a snapshot with the positions that touch each path. They are cached as one value,
/// because a snapshot's rows can be rebuilt and positions into other rows are wrong.
#[derive(Debug)]
struct ProjectedGraphRelations {
    relations: Arc<Vec<PathRelationProjection>>,
    adjacency_by_path: Arc<BTreeMap<String, Vec<ProjectedGraphAdjacentRelation>>>,
}

#[derive(Clone)]
/// Read-only projected graph view assembled from snapshot-scoped relation and surface families.
pub(super) struct ProjectedGraphContext {
    pub relations: Arc<Vec<PathRelationProjection>>,
    pub surface_terms_by_path: RowsByPath<PathSurfaceTermProjection>,
    pub anchors_by_path: RowsByPath<Vec<PathAnchorSketchProjection>>,
    pub adjacency_by_path: Arc<BTreeMap<String, Vec<ProjectedGraphAdjacentRelation>>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ProjectionLoadMode {
    Retrieval,
    Repairing,
}

impl ProjectionStoreService {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    fn capture_projection_cache_epoch(&self) -> u64 {
        self.projection_cache_epoch.load(Ordering::Relaxed)
    }

    fn insert_cached_projection_entry<V>(
        &self,
        cache: &Arc<RwLock<BTreeMap<HybridPathWitnessProjectionCacheKey, Arc<V>>>>,
        cache_key: HybridPathWitnessProjectionCacheKey,
        value: Arc<V>,
        load_epoch: u64,
    ) -> Option<()> {
        let mut cache = cache.write().ok()?;
        // Invalidation raises the epoch before it clears the cache, so with the lock held either
        // the new epoch is visible or this entry is still going to be cleared.
        if self.projection_cache_epoch.load(Ordering::Relaxed) != load_epoch {
            return Some(());
        }
        cache.insert(cache_key, value);
        trim_projection_cache(&mut cache);
        Some(())
    }

    /// Drops the cached projections of a repository when its rows were built from other SCIP files.
    ///
    /// Another process, such as `frigg index`, can rebuild the rows of a snapshot under the same id,
    /// and the cache keys only name the snapshot.
    pub(crate) fn observe_scip_key(&self, repository_id: &str, scip_key: String) {
        // Held during the invalidation, so a query that sees the new key never finds old rows.
        let mut observed = self
            .observed_scip_keys
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if observed.get(repository_id) == Some(&scip_key) {
            return;
        }
        if observed
            .insert(repository_id.to_owned(), scip_key)
            .is_some()
        {
            self.invalidate_repository(repository_id);
        }
    }

    /// Frees the stored rows about links between files. They are loaded again if a question needs them.
    fn forget_stored_links(&self, repository_id: &str) {
        fn forget<V>(
            cache: &RwLock<BTreeMap<HybridPathWitnessProjectionCacheKey, V>>,
            repository_id: &str,
        ) {
            if let Ok(mut cache) = cache.write() {
                cache.retain(|key, _| key.repository_id != repository_id);
            }
        }
        forget(&self.test_subject_cache, repository_id);
        forget(&self.path_relation_cache, repository_id);
        forget(&self.subtree_coverage_cache, repository_id);
        forget(&self.projected_graph_adjacency_cache, repository_id);
    }

    /// Frees the graphs of a repository whose files changed. They describe the files, not the index.
    pub(crate) fn forget_graphs(&self, repository_id: &str) {
        self.hybrid_graphs.invalidate_repository(repository_id);
    }

    pub(crate) fn invalidate_repository(&self, repository_id: &str) {
        self.projection_cache_epoch.fetch_add(1, Ordering::Relaxed);
        self.hybrid_graphs.invalidate_repository(repository_id);
        self.forget_changed_files(repository_id);
        self.forget_stored_links(repository_id);
        let retain_repository =
            |key: &HybridPathWitnessProjectionCacheKey| key.repository_id != repository_id;

        if let Ok(mut cache) = self.path_witness_cache.write() {
            cache.retain(|key, _| retain_repository(key));
        }
        if let Ok(mut cache) = self.entrypoint_surface_cache.write() {
            cache.retain(|key, _| retain_repository(key));
        }
        if let Ok(mut cache) = self.path_surface_term_cache.write() {
            cache.retain(|key, _| retain_repository(key));
        }
        if let Ok(mut cache) = self.path_anchor_sketch_cache.write() {
            cache.retain(|key, _| retain_repository(key));
        }
    }

    #[cfg(test)]
    pub(crate) fn entrypoint_surface_cache_len(&self) -> usize {
        self.entrypoint_surface_cache
            .read()
            .map(|cache| cache.len())
            .unwrap_or_default()
    }

    #[cfg(test)]
    pub(crate) fn path_witness_cache_len(&self) -> usize {
        self.path_witness_cache
            .read()
            .map(|cache| cache.len())
            .unwrap_or_default()
    }

    #[cfg(test)]
    pub(crate) fn projected_graph_adjacency_cache_len(&self) -> usize {
        self.projected_graph_adjacency_cache
            .read()
            .map(|cache| cache.len())
            .unwrap_or_default()
    }

    #[cfg(test)]
    pub(crate) fn path_relation_cache_len(&self) -> usize {
        self.path_relation_cache
            .read()
            .map(|cache| cache.len())
            .unwrap_or_default()
    }

    #[cfg(test)]
    pub(crate) fn insert_path_relation_cache_entry_observing_epoch(
        &self,
        cache_key: HybridPathWitnessProjectionCacheKey,
        value: Arc<Vec<crate::storage::PathRelationProjection>>,
        load_epoch: Option<u64>,
    ) {
        let load_epoch = load_epoch.unwrap_or_else(|| self.capture_projection_cache_epoch());
        let _ = self.insert_cached_projection_entry(
            &self.path_relation_cache,
            cache_key,
            value,
            load_epoch,
        );
    }

    #[cfg(test)]
    pub(crate) fn cached_path_relation_projections(
        &self,
        cache_key: &HybridPathWitnessProjectionCacheKey,
    ) -> Option<Arc<Vec<crate::storage::PathRelationProjection>>> {
        self.path_relation_cache
            .read()
            .ok()?
            .get(cache_key)
            .cloned()
    }
}
