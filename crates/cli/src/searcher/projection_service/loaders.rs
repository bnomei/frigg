//! Rows of each projection family for a snapshot.
//!
//! They come from the cache or from SQLite. When the snapshot has none, they are built for each
//! question. Relations that need a parse of all files are left out then.

use std::sync::Arc;

use super::relations::{PathRelations, RelationBlock, RelationRow};
use super::surface_terms::{TermBlock, TermRow};
use super::{FamilyCache, ProjectionStoreService};
use crate::domain::FriggResult;
use crate::searcher::RepositoryCandidateUniverse;
use crate::searcher::overlay_projection::{
    StoredEntrypointSurfaceProjection, StoredTestSubjectProjection,
    build_entrypoint_surface_projection_records_from_paths,
    build_test_subject_projection_records as build_test_subject_projection_records_from_paths,
    decode_entrypoint_surface_projection_records, decode_test_subject_projection_records,
};
use crate::searcher::path_witness_projection::{
    PATH_WITNESS_PROJECTION_HEURISTIC_VERSION, StoredPathWitnessProjection,
    build_path_witness_projection_records_from_paths, decode_path_witness_projection_records,
};
use crate::searcher::retrieval_projection::{
    ENTRYPOINT_SURFACE_PROJECTION_HEURISTIC_VERSION,
    PATH_ANCHOR_SKETCH_PROJECTION_HEURISTIC_VERSION, PATH_RELATION_PROJECTION_HEURISTIC_VERSION,
    PATH_SURFACE_TERM_PROJECTION_HEURISTIC_VERSION, SUBTREE_COVERAGE_PROJECTION_HEURISTIC_VERSION,
    Sources, TEST_SUBJECT_PROJECTION_HEURISTIC_VERSION,
    augment_path_relation_projection_records_with_scip_evidence,
    build_path_anchor_sketch_projection_records, build_path_relation_projection_records,
    build_path_surface_term_projection_records, build_subtree_coverage_projection_records,
    normalize_path_relation_projection_records,
};
use crate::storage::{
    EntrypointSurfaceProjection, PathAnchorSketchProjection, PathRelationProjection,
    PathSurfaceTermProjection, PathWitnessProjection, ProjectionRow, ProjectionRows, Storage,
    SubtreeCoverageProjection, TestSubjectProjection, resolve_provenance_db_path, rows_of_block,
};

impl ProjectionStoreService {
    /// Rows of one family. `decode` turns stored rows into cached ones, and `build` makes the rows
    /// from the files.
    fn family_rows<R: ProjectionRow, T: Send + Sync>(
        &self,
        cache: &FamilyCache<T>,
        heuristic_version: i64,
        repository: &RepositoryCandidateUniverse,
        snapshot_id: &str,
        decode: impl Fn(&[u8]) -> FriggResult<(usize, Vec<T>)> + Sync,
        build: impl FnOnce() -> Option<Vec<T>>,
    ) -> Option<Arc<ProjectionRows<T>>> {
        let key = (repository.repository_id.clone(), repository.root.clone());
        let mut earlier = Arc::default();
        if let Some(cached) = cache.read().ok()?.get(&key) {
            if cached.snapshot_id.as_deref() == Some(snapshot_id) {
                return Some(Arc::clone(&cached.rows));
            }
            earlier = Arc::clone(&cached.rows);
        }

        let load_epoch = self.capture_projection_cache_epoch();
        let stored = resolve_provenance_db_path(&repository.root)
            .ok()
            .filter(|db_path| db_path.exists())
            .and_then(|db_path| {
                Storage::new(db_path)
                    .load_projection_family::<R, T>(
                        &repository.storage_repository_id,
                        snapshot_id,
                        heuristic_version,
                        &earlier,
                        decode,
                    )
                    .ok()?
            });
        let Some(rows) = stored.map(Arc::new) else {
            return Some(Arc::new(build()?.into()));
        };
        self.cache_rows(cache, key, snapshot_id, Arc::clone(&rows), load_epoch);
        Some(rows)
    }

    pub(crate) fn load_read_only_path_witness_projections_for_repository(
        &self,
        repository: &RepositoryCandidateUniverse,
        snapshot_id: &str,
    ) -> Option<Arc<ProjectionRows<StoredPathWitnessProjection>>> {
        self.family_rows::<PathWitnessProjection, _>(
            &self.path_witness_cache,
            PATH_WITNESS_PROJECTION_HEURISTIC_VERSION,
            repository,
            snapshot_id,
            |block| {
                let rows = rows_of_block::<PathWitnessProjection>(block)?;
                Ok((rows.len(), decode_path_witness_projection_records(rows)))
            },
            || {
                let paths = candidate_paths(repository)?;
                let rows = build_path_witness_projection_records_from_paths(&paths);
                Some(decode_path_witness_projection_records(rows))
            },
        )
    }

    pub(crate) fn load_read_only_test_subject_projections_for_repository(
        &self,
        repository: &RepositoryCandidateUniverse,
        snapshot_id: &str,
    ) -> Option<Arc<ProjectionRows<StoredTestSubjectProjection>>> {
        self.family_rows::<TestSubjectProjection, _>(
            &self.test_subject_cache,
            TEST_SUBJECT_PROJECTION_HEURISTIC_VERSION,
            repository,
            snapshot_id,
            |block| {
                let rows = rows_of_block(block)?;
                Ok((rows.len(), decode_test_subject_projection_records(&rows)?))
            },
            || {
                let paths = candidate_paths(repository)?;
                let rows = build_test_subject_projection_records_from_paths(&paths);
                decode_test_subject_projection_records(&rows).ok()
            },
        )
    }

    pub(crate) fn load_read_only_entrypoint_surface_projections_for_repository(
        &self,
        repository: &RepositoryCandidateUniverse,
        snapshot_id: &str,
    ) -> Option<Arc<ProjectionRows<StoredEntrypointSurfaceProjection>>> {
        self.family_rows::<EntrypointSurfaceProjection, _>(
            &self.entrypoint_surface_cache,
            ENTRYPOINT_SURFACE_PROJECTION_HEURISTIC_VERSION,
            repository,
            snapshot_id,
            |block| {
                let rows = rows_of_block(block)?;
                Ok((
                    rows.len(),
                    decode_entrypoint_surface_projection_records(&rows)?,
                ))
            },
            || {
                let paths = candidate_paths(repository)?;
                let rows = build_entrypoint_surface_projection_records_from_paths(&paths);
                decode_entrypoint_surface_projection_records(&rows).ok()
            },
        )
    }

    pub(crate) fn load_read_only_path_relation_projections_for_repository(
        &self,
        repository: &RepositoryCandidateUniverse,
        snapshot_id: &str,
    ) -> Option<Arc<PathRelations>> {
        self.family_rows::<PathRelationProjection, _>(
            &self.path_relation_cache,
            PATH_RELATION_PROJECTION_HEURISTIC_VERSION,
            repository,
            snapshot_id,
            |block| {
                let rows = rows_of_block::<RelationRow>(block)?;
                Ok((rows.len(), vec![Arc::new(rows.into())]))
            },
            || {
                let path_witness = self.path_witness_rows(repository, snapshot_id)?;
                let test_subject = self
                    .load_read_only_test_subject_projections_for_repository(repository, snapshot_id)
                    .map(|rows| rows.iter().cloned().collect::<Vec<_>>())
                    .unwrap_or_default();
                let mut rows = build_path_relation_projection_records(
                    Sources::All,
                    &path_witness.iter().collect::<Vec<_>>(),
                    &test_subject,
                );
                augment_path_relation_projection_records_with_scip_evidence(
                    &repository.storage_repository_id,
                    &repository.root,
                    &path_witness,
                    &mut rows,
                );
                normalize_path_relation_projection_records(&mut rows);
                Some(vec![Arc::new(RelationBlock::from(&*rows))])
            },
        )
    }

    pub(crate) fn load_read_only_subtree_coverage_projections_for_repository(
        &self,
        repository: &RepositoryCandidateUniverse,
        snapshot_id: &str,
    ) -> Option<Arc<ProjectionRows<SubtreeCoverageProjection>>> {
        self.family_rows::<SubtreeCoverageProjection, _>(
            &self.subtree_coverage_cache,
            SUBTREE_COVERAGE_PROJECTION_HEURISTIC_VERSION,
            repository,
            snapshot_id,
            |block| {
                let rows = rows_of_block::<SubtreeCoverageProjection>(block)?;
                Ok((rows.len(), rows))
            },
            || {
                let path_witness = self.load_read_only_path_witness_projections_for_repository(
                    repository,
                    snapshot_id,
                )?;
                let path_witness = path_witness.iter().collect::<Vec<_>>();
                Some(build_subtree_coverage_projection_records(&path_witness))
            },
        )
    }

    pub(crate) fn load_read_only_path_surface_term_projections_for_repository(
        &self,
        repository: &RepositoryCandidateUniverse,
        snapshot_id: &str,
    ) -> Option<Arc<ProjectionRows<TermBlock>>> {
        self.family_rows::<PathSurfaceTermProjection, _>(
            &self.path_surface_term_cache,
            PATH_SURFACE_TERM_PROJECTION_HEURISTIC_VERSION,
            repository,
            snapshot_id,
            |block| {
                let rows = rows_of_block::<TermRow>(block)?;
                Ok((rows.len(), vec![rows.into()]))
            },
            || {
                let rows = self.build_surface_terms(repository, snapshot_id)?;
                Some(vec![TermBlock::from(&*rows)])
            },
        )
    }

    /// Anchors of each file, sorted by path.
    pub(crate) fn load_read_only_path_anchor_sketches_for_repository(
        &self,
        repository: &RepositoryCandidateUniverse,
        snapshot_id: &str,
    ) -> Option<Arc<ProjectionRows<Vec<PathAnchorSketchProjection>>>> {
        self.family_rows::<PathAnchorSketchProjection, _>(
            &self.path_anchor_sketch_cache,
            PATH_ANCHOR_SKETCH_PROJECTION_HEURISTIC_VERSION,
            repository,
            snapshot_id,
            |block| {
                let rows = rows_of_block(block)?;
                Ok((rows.len(), anchors_by_file(rows)))
            },
            || {
                let mut rows = build_path_anchor_sketch_projection_records(
                    &repository.root,
                    &self.path_witness_rows(repository, snapshot_id)?,
                    &self.build_surface_terms(repository, snapshot_id)?,
                );
                rows.sort_by(|left, right| {
                    (&left.path, left.anchor_rank, left.line).cmp(&(
                        &right.path,
                        right.anchor_rank,
                        right.line,
                    ))
                });
                Some(anchors_by_file(rows))
            },
        )
    }

    fn build_surface_terms(
        &self,
        repository: &RepositoryCandidateUniverse,
        snapshot_id: &str,
    ) -> Option<Vec<PathSurfaceTermProjection>> {
        Some(build_path_surface_term_projection_records(
            &self.path_witness_rows(repository, snapshot_id)?,
            &self.entrypoint_surface_rows(repository, snapshot_id),
        ))
    }

    fn path_witness_rows(
        &self,
        repository: &RepositoryCandidateUniverse,
        snapshot_id: &str,
    ) -> Option<Vec<StoredPathWitnessProjection>> {
        let rows =
            self.load_read_only_path_witness_projections_for_repository(repository, snapshot_id)?;
        Some(rows.iter().cloned().collect())
    }

    fn entrypoint_surface_rows(
        &self,
        repository: &RepositoryCandidateUniverse,
        snapshot_id: &str,
    ) -> Vec<StoredEntrypointSurfaceProjection> {
        self.load_read_only_entrypoint_surface_projections_for_repository(repository, snapshot_id)
            .map(|rows| rows.iter().cloned().collect())
            .unwrap_or_default()
    }
}

fn candidate_paths(repository: &RepositoryCandidateUniverse) -> Option<Vec<String>> {
    let paths = repository
        .candidates
        .iter()
        .map(|candidate| candidate.relative_path.clone())
        .collect::<Vec<_>>();
    (!paths.is_empty()).then_some(paths)
}

/// Splits rows that are sorted by path and rank.
fn anchors_by_file(rows: Vec<PathAnchorSketchProjection>) -> Vec<Vec<PathAnchorSketchProjection>> {
    let mut files = Vec::<Vec<PathAnchorSketchProjection>>::new();
    for row in rows {
        match files.last_mut() {
            Some(anchors) if anchors[0].path == row.path => anchors.push(row),
            _ => files.push(vec![row]),
        }
    }
    files
}
