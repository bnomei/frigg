//! Snapshot-scoped retrieval projection caches shared by search and navigation requests.
//! Invalidation expires snapshot IDs but retains decoded blocks for incremental reload.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError, RwLock, Weak};

use crate::indexer::FileMetadataDigest;
use crate::storage::{ProjectionRows, SubtreeCoverageProjection};

use super::candidates::ListedFiles;
use super::graph_channel::HybridGraphStore;
use super::overlay_projection::StoredEntrypointSurfaceProjection;
use super::path_witness_projection::StoredPathWitnessProjection;

mod anchors;
mod changed_files;
mod loaders;
mod query;
mod relations;
mod surface_terms;
mod test_subjects;
mod texts;

pub(super) use anchors::{AnchorBlock, AnchorsByPath};
pub(crate) use changed_files::{ChangedFiles, FileChanges};
pub(super) use relations::{
    AdjacentRelation, PathRelation, PathRelations, RelationBlock, adjacent_relations,
};
pub(super) use surface_terms::{QuestionTerms, SurfaceTerms, TermMatch};
pub(super) use test_subjects::{TestSubjectBlock, TestSubjectLink, TestSubjects};
pub(super) use texts::Texts;

/// Each family counts repository/root pairs, including expired rows kept for block reuse.
/// Overflow evicts the lowest key, not the least recently used entry.
const PROJECTION_SERVICE_CACHE_MAX_ENTRIES: usize = 16;

fn trim_projection_cache<K, V>(cache: &mut BTreeMap<K, V>)
where
    K: Ord,
{
    while cache.len() > PROJECTION_SERVICE_CACHE_MAX_ENTRIES {
        let _ = cache.pop_first();
    }
}

type LastListedFiles = (Weak<Vec<FileMetadataDigest>>, Arc<ListedFiles>);

/// Repository id and root of a [`FamilyCache`] entry.
type RepositoryKey = (String, PathBuf);

/// Rows of one family by repository.
type FamilyCache<T> = Arc<RwLock<BTreeMap<RepositoryKey, CachedRows<T>>>>;

struct CachedRows<T> {
    /// `None` requires revalidation before reuse, even if the snapshot ID has not changed.
    snapshot_id: Option<String>,
    rows: Arc<ProjectionRows<T>>,
}

/// Shared decoded projection cache service reused by request-scoped searchers.
#[derive(Clone, Default)]
pub(crate) struct ProjectionStoreService {
    path_witness_cache: FamilyCache<StoredPathWitnessProjection>,
    test_subject_cache: FamilyCache<TestSubjectBlock>,
    entrypoint_surface_cache: FamilyCache<StoredEntrypointSurfaceProjection>,
    path_relation_cache: FamilyCache<Arc<RelationBlock>>,
    subtree_coverage_cache: FamilyCache<SubtreeCoverageProjection>,
    path_surface_term_cache: FamilyCache<surface_terms::TermBlock>,
    path_anchor_sketch_cache: FamilyCache<AnchorBlock>,
    /// Live changes and lazily loaded rows from the last observed workspace state.
    changed_files: Arc<Mutex<BTreeMap<String, Arc<ChangedFiles>>>>,
    /// Sorted candidate lists shared while repository paths remain unchanged.
    listed_files: Arc<Mutex<BTreeMap<String, LastListedFiles>>>,
    /// Graphs for queries that stored relations cannot answer.
    pub(super) hybrid_graphs: Arc<HybridGraphStore>,
    projection_cache_epoch: Arc<AtomicU64>,
    /// SCIP key of the stored rows per repository, as the last query read it.
    observed_scip_keys: Arc<Mutex<BTreeMap<String, String>>>,
}

#[derive(Clone)]
/// Read-only projected graph view assembled from snapshot-scoped relation and surface families.
pub(super) struct ProjectedGraphContext {
    pub relations: Arc<PathRelations>,
    pub surface_terms: SurfaceTerms,
    pub anchors_by_path: AnchorsByPath,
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

    /// Invalidate on SCIP input changes: another process can rebuild projections without
    /// changing the manifest snapshot ID.
    pub(crate) fn observe_scip_key(&self, repository_id: &str, scip_key: String) {
        // Hold the key lock through invalidation so observers cannot reuse stale rows.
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

    /// Release candidate lists and projection blocks when the last session detaches.
    pub(crate) fn forget_repository(&self, repository_id: &str) {
        // Advance the epoch before eviction so older family loads cannot restore these rows.
        self.invalidate_repository(repository_id);
        self.forget_listed_files(repository_id);
        forget_rows(&self.test_subject_cache, repository_id);
        forget_rows(&self.path_relation_cache, repository_id);
        forget_rows(&self.subtree_coverage_cache, repository_id);
        forget_rows(&self.path_witness_cache, repository_id);
        forget_rows(&self.entrypoint_surface_cache, repository_id);
        forget_rows(&self.path_surface_term_cache, repository_id);
        forget_rows(&self.path_anchor_sketch_cache, repository_id);
    }

    /// Live graphs depend on workspace edits, not just index updates.
    pub(crate) fn forget_graphs(&self, repository_id: &str) {
        self.hybrid_graphs.invalidate_repository(repository_id);
    }

    /// Drop live graphs and change overlays, then mark stored families for incremental reload.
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
        relations: Vec<crate::storage::PathRelationProjection>,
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

/// Exclude expired entries retained only for block reuse.
#[cfg(test)]
fn current_entries<T>(cache: &FamilyCache<T>) -> usize {
    let cache = cache.read().expect("cache lock");
    cache
        .values()
        .filter(|cached| cached.snapshot_id.is_some())
        .count()
}
