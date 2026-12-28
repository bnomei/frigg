//! Query-time projection lookups for path-witness recall and graph context.
//!
//! Scores path-witness candidates from cached projections, applies overlay boosts, and assembles
//! the read-only graph adjacency view used by the graph channel.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use rayon::iter::{IntoParallelRefIterator, ParallelIterator};

use crate::domain::EvidenceDocumentRef;
use crate::storage::{
    PathAnchorSketchProjection, PathRelationProjection, PathSurfaceTermProjection, Storage,
    SubtreeCoverageProjection, resolve_provenance_db_path,
};

use super::super::intent::HybridRankingIntent;
use super::super::lexical_channel::{
    HybridPathWitnessQueryContext, hybrid_path_witness_recall_score,
    hybrid_path_witness_recall_score_for_projection,
};
use super::super::overlay_projection::{
    PathOverlayBoost, StoredEntrypointSurfaceProjection, StoredTestSubjectProjection,
    accumulate_companion_surface_overlay_boosts, accumulate_relation_overlay_boosts,
    accumulate_test_subject_overlay_boosts, entrypoint_surface_overlay_boost,
};
use super::super::path_witness_projection::{
    GenericWitnessSurfaceFamily, StoredPathFacts, StoredPathWitnessProjection,
    generic_surface_families_from_bits, generic_surface_family_from_name,
};
use super::super::path_witness_search::{PathWitnessCandidate, PathWitnessScores};
use super::super::retrieval_projection::PATH_RELATION_PROJECTION_HEURISTIC_VERSION;
use super::super::surfaces::coverage_subtree_root;
use super::super::types::{HybridPathWitnessProjectionCacheKey, RepositoryCandidateUniverse};

use super::changed_files::{FileLinks, RowsByPath};
use super::{
    ProjectedGraphAdjacentRelation, ProjectedGraphContext, ProjectedGraphRelations,
    ProjectionStoreService,
};

impl ProjectionStoreService {
    pub(in crate::searcher) fn load_projected_graph_context_for_repository(
        &self,
        repository: &RepositoryCandidateUniverse,
    ) -> Option<ProjectedGraphContext> {
        let snapshot_id = repository.snapshot_id.as_deref()?;
        let graph = match self.file_links(repository, snapshot_id) {
            Some(links) => Arc::clone(&links.graph),
            None => self.load_projected_graph_relations(repository, snapshot_id, || {
                self.load_read_only_path_relation_projections_for_repository(
                    repository,
                    snapshot_id,
                )
            })?,
        };
        Some(ProjectedGraphContext {
            relations: Arc::clone(&graph.relations),
            adjacency_by_path: Arc::clone(&graph.adjacency_by_path),
            surface_terms_by_path: self.surface_terms_by_path(repository, snapshot_id)?,
            anchors_by_path: self.anchors_by_path(repository)?,
        })
    }

    /// Starts to rebuild the links between files, if files were added or removed.
    ///
    /// Ranking needs them after the text search, which is long enough to build them beside it.
    pub(in crate::searcher) fn start_file_links(&self, repository: &RepositoryCandidateUniverse) {
        let Some(snapshot_id) = repository.snapshot_id.clone() else {
            return;
        };
        if !repository.changed_files.needs_links() {
            return;
        }
        let (service, repository) = (self.clone(), repository.clone());
        // Not on rayon's workers, because questions wait for each other here. Workers that wait
        // cannot do the work that the first question needs.
        std::thread::spawn(move || _ = service.file_links(&repository, &snapshot_id));
    }

    fn file_links<'a>(
        &self,
        repository: &'a RepositoryCandidateUniverse,
        snapshot_id: &str,
    ) -> Option<&'a FileLinks> {
        repository.changed_files.links(|| {
            let storage = Storage::new(resolve_provenance_db_path(&repository.root).ok()?);
            let relations = storage
                .load_path_relations_from_content(&repository.storage_repository_id, snapshot_id)
                .ok()??;
            // The rebuilt links take the place of the stored ones and are as large.
            self.forget_stored_links(&repository.repository_id);
            Some(relations)
        })
    }

    fn test_subjects(
        &self,
        repository: &RepositoryCandidateUniverse,
        snapshot_id: &str,
    ) -> Option<Arc<Vec<StoredTestSubjectProjection>>> {
        match self.file_links(repository, snapshot_id) {
            Some(links) => Some(Arc::clone(&links.test_subjects)),
            None => {
                self.load_read_only_test_subject_projections_for_repository(repository, snapshot_id)
            }
        }
    }

    fn path_relations(
        &self,
        repository: &RepositoryCandidateUniverse,
        snapshot_id: &str,
    ) -> Option<Arc<Vec<PathRelationProjection>>> {
        match self.file_links(repository, snapshot_id) {
            Some(links) => Some(Arc::clone(&links.graph.relations)),
            None => self
                .load_read_only_path_relation_projections_for_repository(repository, snapshot_id),
        }
    }

    fn subtree_coverage(
        &self,
        repository: &RepositoryCandidateUniverse,
        snapshot_id: &str,
    ) -> Option<Arc<Vec<SubtreeCoverageProjection>>> {
        match self.file_links(repository, snapshot_id) {
            Some(links) => Some(Arc::clone(&links.coverage)),
            None => self.load_read_only_subtree_coverage_projections_for_repository(
                repository,
                snapshot_id,
            ),
        }
    }

    fn surface_terms_by_path(
        &self,
        repository: &RepositoryCandidateUniverse,
        snapshot_id: &str,
    ) -> Option<RowsByPath<PathSurfaceTermProjection>> {
        let stored = self
            .load_read_only_path_surface_term_projections_for_repository(repository, snapshot_id)?;
        Some(RowsByPath::surface_terms(
            Arc::clone(&repository.changed_files),
            stored,
        ))
    }

    pub(in crate::searcher) fn anchors_by_path(
        &self,
        repository: &RepositoryCandidateUniverse,
    ) -> Option<RowsByPath<Vec<PathAnchorSketchProjection>>> {
        let snapshot_id = repository.snapshot_id.as_deref()?;
        let stored =
            self.load_read_only_path_anchor_sketches_for_repository(repository, snapshot_id)?;
        Some(RowsByPath::anchors(
            Arc::clone(&repository.changed_files),
            stored,
        ))
    }

    fn load_projected_graph_relations(
        &self,
        repository: &RepositoryCandidateUniverse,
        snapshot_id: &str,
        load_relations: impl FnOnce() -> Option<Arc<Vec<PathRelationProjection>>>,
    ) -> Option<Arc<ProjectedGraphRelations>> {
        let cache_key = HybridPathWitnessProjectionCacheKey {
            repository_id: repository.repository_id.clone(),
            root: repository.root.clone(),
            snapshot_id: snapshot_id.to_owned(),
            heuristic_version: PATH_RELATION_PROJECTION_HEURISTIC_VERSION,
        };
        if let Some(cached) = self
            .projected_graph_adjacency_cache
            .read()
            .ok()?
            .get(&cache_key)
            .cloned()
        {
            return Some(cached);
        }

        let load_epoch = self.capture_projection_cache_epoch();
        let relations = load_relations()?;
        let graph = Arc::new(ProjectedGraphRelations::new(relations));
        self.insert_cached_projection_entry(
            &self.projected_graph_adjacency_cache,
            cache_key,
            Arc::clone(&graph),
            load_epoch,
        )?;
        Some(graph)
    }

    pub(in crate::searcher) fn stored_path_facts(
        &self,
        repositories: &[RepositoryCandidateUniverse],
    ) -> StoredPathFacts {
        StoredPathFacts(
            repositories
                .iter()
                .filter_map(|repository| {
                    self.load_read_only_path_witness_projections_for_repository(
                        repository,
                        repository.snapshot_id.as_deref()?,
                    )
                })
                .collect(),
        )
    }

    /// Scores every candidate of `repository`. `base_repository` holds the same files without the
    /// hidden ones that the intent adds.
    pub(in crate::searcher) fn path_witness_scores(
        &self,
        repository: &RepositoryCandidateUniverse,
        base_repository: &RepositoryCandidateUniverse,
        intent: &HybridRankingIntent,
        query_context: &HybridPathWitnessQueryContext,
    ) -> PathWitnessScores {
        let projections = base_repository
            .snapshot_id
            .as_deref()
            .and_then(|snapshot_id| {
                self.load_read_only_path_witness_projections_for_repository(
                    base_repository,
                    snapshot_id,
                )
            });
        let projections_by_path = projections
            .iter()
            .flat_map(|projections| projections.iter())
            .map(|projection| (projection.path.as_str(), projection))
            .collect::<HashMap<_, _>>();
        let base = repository
            .candidates
            .par_iter()
            .map(|candidate| {
                let path = candidate.relative_path.as_str();
                match projections_by_path.get(path) {
                    Some(projection) => hybrid_path_witness_recall_score_for_projection(
                        path,
                        projection,
                        intent,
                        query_context,
                    ),
                    None => hybrid_path_witness_recall_score(path, intent, query_context),
                }
            })
            .collect();
        PathWitnessScores {
            base,
            overlay_boosts: self.overlay_boosts_for_repository(
                repository,
                base_repository,
                intent,
                query_context,
            ),
        }
    }

    pub(in crate::searcher) fn projected_path_witness_candidates_for_repository(
        &self,
        repository: &RepositoryCandidateUniverse,
        base_repository: &RepositoryCandidateUniverse,
        base_scores: &[Option<f32>],
        mut overlay_boosts: BTreeMap<String, PathOverlayBoost>,
        query_context: &HybridPathWitnessQueryContext,
    ) -> Option<Vec<PathWitnessCandidate>> {
        let mut surface_terms_by_path = None;
        if let Some(snapshot_id) = base_repository.snapshot_id.as_deref() {
            let projections = self.load_read_only_path_witness_projections_for_repository(
                base_repository,
                snapshot_id,
            )?;
            let projected_paths = projections
                .iter()
                .map(|projection| projection.path.as_str())
                .chain(base_repository.changed_files.paths())
                .collect::<HashSet<_>>();
            if base_repository
                .candidates
                .iter()
                .any(|candidate| !projected_paths.contains(candidate.relative_path.as_str()))
            {
                return None;
            }
            surface_terms_by_path = self.surface_terms_by_path(base_repository, snapshot_id);
        }

        let mut scored = Vec::new();
        for (candidate, base_score) in repository.candidates.iter().zip(base_scores) {
            let (surface_term_bonus, mut surface_term_provenance_ids) = path_surface_term_bonus(
                surface_terms_by_path
                    .as_ref()
                    .and_then(|surface_terms| surface_terms.get(&candidate.relative_path)),
                query_context,
            );
            let overlay_boost = overlay_boosts
                .remove(&candidate.relative_path)
                .unwrap_or_default();
            let Some(score) = base_score
                .map(|score| score + surface_term_bonus + overlay_boost.bonus_score())
                .or_else(|| {
                    (overlay_boost.bonus_millis > 0 || surface_term_bonus > 0.0)
                        .then_some(surface_term_bonus + overlay_boost.bonus_score())
                })
            else {
                continue;
            };
            surface_term_provenance_ids.extend(overlay_boost.provenance_ids);
            scored.push(PathWitnessCandidate {
                score,
                repository_id: repository.repository_id.clone(),
                rel_path: candidate.relative_path.clone(),
                path: candidate.absolute_path.clone(),
                witness_provenance_ids: surface_term_provenance_ids,
            });
        }

        Some(scored)
    }

    fn overlay_boosts_for_repository(
        &self,
        repository: &RepositoryCandidateUniverse,
        base_repository: &RepositoryCandidateUniverse,
        intent: &HybridRankingIntent,
        query_context: &HybridPathWitnessQueryContext,
    ) -> BTreeMap<String, PathOverlayBoost> {
        let mut overlay_boosts_by_path = BTreeMap::<String, PathOverlayBoost>::new();
        // The relations below touch most files.
        base_repository.changed_files.read_all();

        if (intent.wants_tests || intent.wants_test_witness_recall)
            && let Some(snapshot_id) = base_repository.snapshot_id.as_deref()
            && let Some(test_subject_projections) = self.test_subjects(base_repository, snapshot_id)
        {
            for (path, boost) in accumulate_test_subject_overlay_boosts(
                test_subject_projections.as_ref(),
                intent,
                query_context,
            ) {
                merge_path_overlay_boost(&mut overlay_boosts_by_path, path, boost);
            }
        }

        if let Some(snapshot_id) = base_repository.snapshot_id.as_deref() {
            let relation_overlay_applied = match (
                self.path_relations(base_repository, snapshot_id),
                self.surface_terms_by_path(base_repository, snapshot_id),
            ) {
                (Some(path_relations), Some(path_surface_terms)) => {
                    for (path, boost) in accumulate_relation_overlay_boosts(
                        path_relations.as_ref(),
                        &path_surface_terms,
                        intent,
                        query_context,
                    ) {
                        merge_path_overlay_boost(&mut overlay_boosts_by_path, path, boost);
                    }
                    true
                }
                _ => false,
            };

            if !relation_overlay_applied
                && let Some(path_witness_projections) = self
                    .load_read_only_path_witness_projections_for_repository(
                        base_repository,
                        snapshot_id,
                    )
            {
                for (path, boost) in accumulate_companion_surface_overlay_boosts(
                    path_witness_projections.as_ref(),
                    intent,
                    query_context,
                ) {
                    merge_path_overlay_boost(&mut overlay_boosts_by_path, path, boost);
                }
            }
        } else {
            let path_witness_projections =
                live_path_witness_projections_for_repository(base_repository);
            for (path, boost) in accumulate_companion_surface_overlay_boosts(
                path_witness_projections.as_ref(),
                intent,
                query_context,
            ) {
                merge_path_overlay_boost(&mut overlay_boosts_by_path, path, boost);
            }
        }

        let wants_entrypoint_overlay = intent.wants_entrypoint_build_flow
            || intent.wants_runtime_config_artifacts
            || intent.wants_ci_workflow_witnesses
            || intent.wants_scripts_ops_witnesses;
        if !wants_entrypoint_overlay {
            return overlay_boosts_by_path;
        }

        let mut stored_projection_paths = BTreeSet::<String>::new();
        if let Some(snapshot_id) = base_repository.snapshot_id.as_deref()
            && let Some(entrypoint_surface_projections) = self
                .load_read_only_entrypoint_surface_projections_for_repository(
                    base_repository,
                    snapshot_id,
                )
        {
            for projection in entrypoint_surface_projections.iter() {
                stored_projection_paths.insert(projection.path.clone());
                if let Some(boost) =
                    entrypoint_surface_overlay_boost(projection, intent, query_context)
                {
                    merge_path_overlay_boost(
                        &mut overlay_boosts_by_path,
                        projection.path.clone(),
                        boost,
                    );
                }
            }
        }

        for candidate in &repository.candidates {
            if stored_projection_paths.contains(&candidate.relative_path) {
                continue;
            }
            if let Some(projection) =
                StoredEntrypointSurfaceProjection::from_path(&candidate.relative_path)
                && let Some(boost) =
                    entrypoint_surface_overlay_boost(&projection, intent, query_context)
            {
                merge_path_overlay_boost(
                    &mut overlay_boosts_by_path,
                    candidate.relative_path.clone(),
                    boost,
                );
            }
        }

        overlay_boosts_by_path
    }

    /// Coverage hints of the found files, keyed by repository id and path. A repository can hold
    /// tens of thousands of relations, and ranking only asks about files that a channel found.
    pub(crate) fn coverage_hint_keys_for_repositories(
        &self,
        repositories: &[RepositoryCandidateUniverse],
        found_files: &[&EvidenceDocumentRef],
    ) -> BTreeMap<(String, String), Vec<(GenericWitnessSurfaceFamily, String)>> {
        let mut hints =
            BTreeMap::<(String, String), Vec<(GenericWitnessSurfaceFamily, String)>>::new();
        for repository in repositories {
            let Some(snapshot_id) = repository.snapshot_id.as_deref() else {
                continue;
            };
            // Each found file with the families that its relations add.
            let mut found_paths = found_files
                .iter()
                .filter(|document| document.repository_id == repository.repository_id)
                .map(|document| (document.path.as_str(), 0))
                .collect::<HashMap<_, _>>();
            let Some(rows) = self.subtree_coverage(repository, snapshot_id) else {
                continue;
            };
            for row in rows.iter() {
                if !found_paths.contains_key(row.exemplar_path.as_str()) {
                    continue;
                }
                let Some(family) = generic_surface_family_from_name(&row.family) else {
                    continue;
                };
                hints
                    .entry((repository.repository_id.clone(), row.exemplar_path.clone()))
                    .or_default()
                    .push((family, row.subtree_root.clone()));
            }

            if let Some(rows) = self.path_relations(repository, snapshot_id) {
                for row in rows.iter() {
                    if !coverage_row_relevant_relation_kind(&row.relation_kind) {
                        continue;
                    }

                    // Each end of a relation gets the families of the other end.
                    for (path, other_family_bits) in [
                        (&row.src_path, row.dst_family_bits),
                        (&row.dst_path, row.src_family_bits),
                    ] {
                        if let Some(family_bits) = found_paths.get_mut(path.as_str()) {
                            *family_bits |= other_family_bits;
                        }
                    }
                }
            }
            for (path, family_bits) in found_paths {
                let Some(subtree_root) = coverage_subtree_root(path) else {
                    continue;
                };
                for family in generic_surface_families_from_bits(family_bits) {
                    hints
                        .entry((repository.repository_id.clone(), path.to_owned()))
                        .or_default()
                        .push((family, subtree_root.clone()));
                }
            }
        }

        for values in hints.values_mut() {
            values.sort();
            values.dedup();
        }
        hints
    }

    /// Line and excerpt of the anchor that fits the query best.
    pub(crate) fn best_path_witness_anchor(
        anchors: &[PathAnchorSketchProjection],
        query_context: &HybridPathWitnessQueryContext,
    ) -> Option<(usize, String)> {
        anchors
            .iter()
            .filter_map(|anchor| {
                let overlap = anchor
                    .terms
                    .iter()
                    .filter(|term| {
                        query_context
                            .query_overlap_terms
                            .iter()
                            .any(|candidate| candidate == *term)
                    })
                    .count() as u32;
                let exact = query_context
                    .exact_terms
                    .iter()
                    .any(|term| anchor.excerpt.to_ascii_lowercase().contains(term.as_str()));
                let score = overlap
                    .saturating_mul(6)
                    .saturating_add(u32::from(exact).saturating_mul(8))
                    .saturating_add(anchor.score_hint.min(64) as u32);
                (score > 0).then_some((
                    score,
                    anchor.line,
                    anchor.excerpt.clone(),
                    anchor.anchor_rank,
                ))
            })
            .max_by(|left, right| {
                left.0
                    .cmp(&right.0)
                    .then_with(|| right.1.cmp(&left.1))
                    .then_with(|| right.3.cmp(&left.3))
            })
            .map(|(_, line, excerpt, _)| (line, excerpt))
    }
}

impl ProjectedGraphRelations {
    pub(super) fn new(relations: Arc<Vec<PathRelationProjection>>) -> Self {
        Self {
            adjacency_by_path: Arc::new(build_projected_graph_adjacency_index(&relations)),
            relations,
        }
    }
}

fn merge_path_overlay_boost(
    boosts_by_path: &mut BTreeMap<String, PathOverlayBoost>,
    path: String,
    boost: PathOverlayBoost,
) {
    boosts_by_path.entry(path).or_default().merge(boost);
}

fn build_projected_graph_adjacency_index(
    relations: &[PathRelationProjection],
) -> BTreeMap<String, Vec<ProjectedGraphAdjacentRelation>> {
    let mut adjacency = BTreeMap::<String, Vec<ProjectedGraphAdjacentRelation>>::new();
    for (relation_index, relation) in relations.iter().enumerate() {
        adjacency
            .entry(relation.src_path.clone())
            .or_default()
            .push(ProjectedGraphAdjacentRelation {
                direction_rank: 0,
                target_path: relation.dst_path.clone(),
                relation_index,
            });
        adjacency
            .entry(relation.dst_path.clone())
            .or_default()
            .push(ProjectedGraphAdjacentRelation {
                direction_rank: 1,
                target_path: relation.src_path.clone(),
                relation_index,
            });
    }

    for entries in adjacency.values_mut() {
        entries.sort_by(|left, right| {
            let left_relation = &relations[left.relation_index];
            let right_relation = &relations[right.relation_index];
            projected_graph_relation_order_key(left_relation)
                .cmp(&projected_graph_relation_order_key(right_relation))
                .reverse()
                .then(left.direction_rank.cmp(&right.direction_rank))
                .then(left.target_path.cmp(&right.target_path))
        });
    }

    adjacency
}

fn projected_graph_relation_order_key(relation: &PathRelationProjection) -> (usize, &str, &str) {
    (
        relation.score_hint,
        relation.relation_kind.as_str(),
        relation.evidence_source.as_str(),
    )
}

fn path_surface_term_bonus(
    projection: Option<&PathSurfaceTermProjection>,
    query_context: &HybridPathWitnessQueryContext,
) -> (f32, Vec<String>) {
    let Some(projection) = projection else {
        return (0.0, Vec::new());
    };
    let weighted_overlap = query_context
        .query_overlap_terms
        .iter()
        .filter_map(|term| projection.term_weights.get(term))
        .map(|weight| *weight as u32)
        .sum::<u32>()
        .min(20);
    let exact_term_match = query_context.exact_terms.iter().any(|term| {
        projection
            .exact_terms
            .iter()
            .any(|candidate| candidate == term)
    });
    let bonus = weighted_overlap as f32 * 0.01 + if exact_term_match { 0.08 } else { 0.0 };
    if bonus == 0.0 {
        return (0.0, Vec::new());
    }

    let mut provenance_ids = vec![format!("projection:path_surface_term:{}", projection.path)];
    if exact_term_match {
        provenance_ids.push(format!(
            "projection:path_surface_term:exact:{}",
            projection.path
        ));
    }
    (bonus, provenance_ids)
}

fn coverage_row_relevant_relation_kind(relation_kind: &str) -> bool {
    relation_kind == "companion_surface"
}

fn live_path_witness_projections_for_repository(
    repository: &RepositoryCandidateUniverse,
) -> Arc<Vec<StoredPathWitnessProjection>> {
    Arc::new(
        repository
            .candidates
            .iter()
            .map(|candidate| StoredPathWitnessProjection::from_path(&candidate.relative_path))
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn graph_positions_never_outlive_the_relations_they_point_into() {
        let relations = |targets: &[&str]| {
            let relation = |target: &&str| PathRelationProjection {
                src_path: "src/user.rs".to_owned(),
                dst_path: (*target).to_owned(),
                relation_kind: "symbol_reference".to_owned(),
                evidence_source: "scip".to_owned(),
                src_symbol_id: None,
                dst_symbol_id: None,
                src_family_bits: 0,
                dst_family_bits: 0,
                shared_terms: Vec::new(),
                score_hint: 120,
            };
            Some(Arc::new(targets.iter().map(relation).collect::<Vec<_>>()))
        };
        let targets = |graph: &ProjectedGraphRelations| {
            graph.adjacency_by_path["src/user.rs"]
                .iter()
                .map(|adjacent| graph.relations[adjacent.relation_index].dst_path.clone())
                .collect::<Vec<_>>()
        };
        let service = ProjectionStoreService::new();
        let repository = RepositoryCandidateUniverse {
            repository_id: "repo-001".to_owned(),
            storage_repository_id: "repo-001".to_owned(),
            root: "/tmp/repo-001".into(),
            snapshot_id: Some("snapshot-001".to_owned()),
            changed_files: Arc::default(),
            candidates: Vec::new(),
        };

        // While one query loads the rows, they are replaced and the caches are dropped.
        let running = service.load_projected_graph_relations(&repository, "snapshot-001", || {
            let old = relations(&["src/a.rs", "src/b.rs", "src/c.rs"]);
            service.invalidate_repository("repo-001");
            old
        });
        assert_eq!(targets(&running.expect("running query")).len(), 3);

        let next = service.load_projected_graph_relations(&repository, "snapshot-001", || {
            relations(&["src/d.rs"])
        });
        assert_eq!(targets(&next.expect("next query")), ["src/d.rs"]);
    }
}
