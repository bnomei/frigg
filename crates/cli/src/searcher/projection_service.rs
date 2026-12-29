//! Snapshot-scoped decoded retrieval projection caches.
//!
//! The projection service keeps decoded projection families in process-wide caches so repeated
//! search and navigation requests can reuse them across requests. An index run leaves most rows as
//! they were, so the next question reloads only the blocks that changed.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError, RwLock, Weak};

use crate::indexer::FileMetadataDigest;
use crate::storage::{
    PathAnchorSketchProjection, PathRelationProjection, PathSurfaceTermProjection, ProjectionRows,
    SubtreeCoverageProjection,
};

use super::graph_channel::HybridGraphStore;
use super::overlay_projection::StoredEntrypointSurfaceProjection;
use super::overlay_projection::StoredTestSubjectProjection;
use super::path_witness_projection::StoredPathWitnessProjection;
use super::types::SearchCandidateFiles;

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

type IndexedFiles = (Weak<Vec<FileMetadataDigest>>, SearchCandidateFiles);

/// Repository id and root of a [`FamilyCache`] entry.
type RepositoryKey = (String, PathBuf);

/// Rows of one family by repository.
type FamilyCache<T> = Arc<RwLock<BTreeMap<RepositoryKey, CachedRows<T>>>>;

struct CachedRows<T> {
    /// The snapshot that has these rows. `None` after an index run, until a question loads the rows
    /// of the new snapshot, which takes over the blocks that did not change.
    snapshot_id: Option<String>,
    rows: Arc<ProjectionRows<T>>,
}

/// Shared decoded projection cache service reused by request-scoped searchers.
#[derive(Clone, Default)]
pub(crate) struct ProjectionStoreService {
    path_witness_cache: FamilyCache<StoredPathWitnessProjection>,
    test_subject_cache: FamilyCache<StoredTestSubjectProjection>,
    entrypoint_surface_cache: FamilyCache<StoredEntrypointSurfaceProjection>,
    path_relation_cache: FamilyCache<PathRelationProjection>,
    subtree_coverage_cache: FamilyCache<SubtreeCoverageProjection>,
    path_surface_term_cache: FamilyCache<PathSurfaceTermProjection>,
    path_anchor_sketch_cache: FamilyCache<Vec<PathAnchorSketchProjection>>,
    /// Changed files per repository, as the last question found them.
    changed_files: Arc<Mutex<BTreeMap<String, Arc<ChangedFiles>>>>,
    /// Files per repository, and the checked index that they were listed from.
    indexed_files: Arc<Mutex<BTreeMap<String, IndexedFiles>>>,
    /// Graphs for queries that stored relations cannot answer.
    pub(super) hybrid_graphs: Arc<HybridGraphStore>,
    projection_cache_epoch: Arc<AtomicU64>,
    /// SCIP key of the stored rows per repository, as the last query read it.
    observed_scip_keys: Arc<Mutex<BTreeMap<String, String>>>,
}

/// A relation as seen from the file at one of its ends.
#[derive(Debug, Clone, Copy)]
pub(super) struct ProjectedGraphAdjacentRelation<'a> {
    pub direction_rank: u8,
    pub target_path: &'a str,
    pub relation: &'a PathRelationProjection,
}

#[derive(Clone)]
/// Read-only projected graph view assembled from snapshot-scoped relation and surface families.
pub(super) struct ProjectedGraphContext {
    pub relations: Arc<ProjectionRows<PathRelationProjection>>,
    pub surface_terms_by_path: RowsByPath<PathSurfaceTermProjection>,
    pub anchors_by_path: RowsByPath<Vec<PathAnchorSketchProjection>>,
}

impl ProjectionStoreService {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    fn capture_projection_cache_epoch(&self) -> u64 {
        self.projection_cache_epoch.load(Ordering::Relaxed)
    }

    fn cache_rows<T>(
        &self,
        cache: &FamilyCache<T>,
        key: RepositoryKey,
        snapshot_id: &str,
        rows: Arc<ProjectionRows<T>>,
        load_epoch: u64,
    ) {
        let Ok(mut cache) = cache.write() else {
            return;
        };
        // Invalidation raises the epoch before it marks the entries, so with the lock held either
        // the new epoch is visible or this entry is still going to be marked.
        if self.projection_cache_epoch.load(Ordering::Relaxed) != load_epoch {
            return;
        }
        let snapshot_id = Some(snapshot_id.to_owned());
        cache.insert(key, CachedRows { snapshot_id, rows });
        trim_projection_cache(&mut cache);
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
        forget_rows(&self.test_subject_cache, repository_id);
        forget_rows(&self.path_relation_cache, repository_id);
        forget_rows(&self.subtree_coverage_cache, repository_id);
    }

    /// Frees everything about a repository that no session uses any more.
    pub(crate) fn forget_repository(&self, repository_id: &str) {
        // Raises the epoch first, so a question that is still loading rows does not cache them.
        self.invalidate_repository(repository_id);
        self.forget_stored_links(repository_id);
        forget_rows(&self.path_witness_cache, repository_id);
        forget_rows(&self.entrypoint_surface_cache, repository_id);
        forget_rows(&self.path_surface_term_cache, repository_id);
        forget_rows(&self.path_anchor_sketch_cache, repository_id);
    }

    /// Frees the graphs of a repository whose files changed. They describe the files, not the index.
    pub(crate) fn forget_graphs(&self, repository_id: &str) {
        self.hybrid_graphs.invalidate_repository(repository_id);
    }

    /// Makes the next question look at the stored rows again.
    pub(crate) fn invalidate_repository(&self, repository_id: &str) {
        fn expire<T>(cache: &FamilyCache<T>, repository_id: &str) {
            if let Ok(mut cache) = cache.write() {
                for ((id, _), cached) in cache.iter_mut() {
                    if id == repository_id {
                        cached.snapshot_id = None;
                    }
                }
            }
        }
        self.projection_cache_epoch.fetch_add(1, Ordering::Relaxed);
        self.hybrid_graphs.invalidate_repository(repository_id);
        self.forget_changed_files(repository_id);
        self.forget_indexed_files(repository_id);
        expire(&self.path_witness_cache, repository_id);
        expire(&self.test_subject_cache, repository_id);
        expire(&self.entrypoint_surface_cache, repository_id);
        expire(&self.path_relation_cache, repository_id);
        expire(&self.subtree_coverage_cache, repository_id);
        expire(&self.path_surface_term_cache, repository_id);
        expire(&self.path_anchor_sketch_cache, repository_id);
    }

    #[cfg(test)]
    pub(crate) fn entrypoint_surface_cache_len(&self) -> usize {
        current_entries(&self.entrypoint_surface_cache)
    }

    #[cfg(test)]
    pub(crate) fn path_witness_cache_len(&self) -> usize {
        current_entries(&self.path_witness_cache)
    }

    #[cfg(test)]
    pub(crate) fn path_relation_cache_len(&self) -> usize {
        current_entries(&self.path_relation_cache)
    }

    #[cfg(test)]
    pub(crate) fn holds_path_witness_rows(&self) -> bool {
        !self
            .path_witness_cache
            .read()
            .expect("cache lock")
            .is_empty()
    }

    #[cfg(test)]
    pub(crate) fn cache_path_relations_loaded_in_epoch(
        &self,
        repository_id: &str,
        snapshot_id: &str,
        relations: Vec<PathRelationProjection>,
        load_epoch: u64,
    ) {
        self.cache_rows(
            &self.path_relation_cache,
            (repository_id.to_owned(), PathBuf::new()),
            snapshot_id,
            Arc::new(relations.into()),
            load_epoch,
        );
    }
}

fn forget_rows<T>(cache: &FamilyCache<T>, repository_id: &str) {
    if let Ok(mut cache) = cache.write() {
        cache.retain(|(id, _), _| id != repository_id);
    }
}

/// Entries whose rows need no look at the stored ones.
#[cfg(test)]
fn current_entries<T>(cache: &FamilyCache<T>) -> usize {
    let cache = cache.read().expect("cache lock");
    cache
        .values()
        .filter(|cached| cached.snapshot_id.is_some())
        .count()
}
