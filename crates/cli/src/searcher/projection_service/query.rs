//! Query-time projection lookups for path-witness recall and graph context.
//!
//! Scores path-witness candidates from cached projections, applies overlay boosts, and assembles
//! the read-only graph adjacency view used by the graph channel.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use rayon::iter::{IndexedParallelIterator, IntoParallelRefIterator, ParallelIterator};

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
use super::super::path_witness_search::{
    PathWitnessCandidate, PathWitnessProvenance, PathWitnessScores,
};
use super::super::retrieval_projection::PATH_RELATION_PROJECTION_HEURISTIC_VERSION;
use super::super::surfaces::coverage_subtree_root;
use super::super::types::{HybridPathWitnessProjectionCacheKey, RepositoryCandidateUniverse};

use super::changed_files::{FileLinks, QuestionTerms, RowsByPath};
use super::{ProjectedGraphAdjacentRelation, ProjectedGraphContext, ProjectionStoreService};

impl ProjectionStoreService {
    pub(in crate::searcher) fn load_projected_graph_context_for_repository(
        &self,
        repository: &RepositoryCandidateUniverse,
    ) -> Option<ProjectedGraphContext> {
        let snapshot_id = repository.snapshot_id.as_deref()?;
        Some(ProjectedGraphContext {
            relations: self.path_relations(repository, snapshot_id)?,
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
            Some(links) => Some(Arc::clone(&links.relations)),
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
        let mut projections =
            ProjectionsInOrder::new(projections.as_deref().map_or(&[], Vec::as_slice));
        let projections = repository
            .candidates
            .iter()
            .map(|candidate| projections.get(&candidate.relative_path))
            .collect::<Vec<_>>();
        let base = repository
            .candidates
            .par_iter()
            .zip(projections)
            .map(|(candidate, projection)| {
                let path = candidate.relative_path.as_str();
                match projection {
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
        let surface_terms = base_repository
            .snapshot_id
            .as_deref()
            .and_then(|snapshot_id| self.surface_terms_by_path(base_repository, snapshot_id))
            .map(|terms| terms.for_question(query_context));
        let (overlay_boosts, relations) = self.overlay_boosts_for_repository(
            repository,
            base_repository,
            surface_terms.as_ref(),
            intent,
            query_context,
        );
        PathWitnessScores {
            base,
            overlay_boosts,
            relations,
            surface_terms,
        }
    }

    pub(in crate::searcher) fn projected_path_witness_candidates_for_repository<'a>(
        &self,
        repository: &'a RepositoryCandidateUniverse,
        base_repository: &RepositoryCandidateUniverse,
        scores: &'a PathWitnessScores,
        query_context: &HybridPathWitnessQueryContext,
    ) -> Option<Vec<PathWitnessCandidate<'a>>> {
        if let Some(snapshot_id) = base_repository.snapshot_id.as_deref() {
            let projections = self.load_read_only_path_witness_projections_for_repository(
                base_repository,
                snapshot_id,
            )?;
            let changed_paths = base_repository
                .changed_files
                .paths()
                .collect::<HashSet<_>>();
            let mut projections = ProjectionsInOrder::new(&projections);
            if base_repository.candidates.iter().any(|candidate| {
                let path = candidate.relative_path.as_str();
                projections.get(path).is_none() && !changed_paths.contains(path)
            }) {
                return None;
            }
        }

        let mut scored = Vec::new();
        for ((candidate, base_score), overlay_boost) in repository
            .candidates
            .iter()
            .zip(&scores.base)
            .zip(&scores.overlay_boosts)
        {
            let (surface_term_bonus, exact_surface_term) = path_surface_term_bonus(
                scores
                    .surface_terms
                    .as_ref()
                    .and_then(|surface_terms| surface_terms.get(&candidate.relative_path)),
                query_context,
            );
            let Some(score) = base_score
                .map(|score| score + surface_term_bonus + overlay_boost.bonus_score())
                .or_else(|| {
                    (overlay_boost.bonus_millis > 0 || surface_term_bonus > 0.0)
                        .then_some(surface_term_bonus + overlay_boost.bonus_score())
                })
            else {
                continue;
            };
            scored.push(PathWitnessCandidate {
                score,
                repository_id: &repository.repository_id,
                rel_path: &candidate.relative_path,
                path: &candidate.absolute_path,
                provenance: PathWitnessProvenance {
                    surface_term: surface_term_bonus > 0.0,
                    exact_surface_term,
                    overlay: Some((overlay_boost, &scores.relations)),
                },
            });
        }

        Some(scored)
    }

    /// The boost of each candidate in candidate order, and the relations that some come from.
    fn overlay_boosts_for_repository(
        &self,
        repository: &RepositoryCandidateUniverse,
        base_repository: &RepositoryCandidateUniverse,
        surface_terms: Option<&QuestionTerms>,
        intent: &HybridRankingIntent,
        query_context: &HybridPathWitnessQueryContext,
    ) -> (Vec<PathOverlayBoost>, Arc<Vec<PathRelationProjection>>) {
        let positions = repository
            .candidates
            .iter()
            .enumerate()
            .map(|(position, candidate)| (candidate.relative_path.as_str(), position))
            .collect::<HashMap<_, _>>();
        let mut overlay_boosts = vec![PathOverlayBoost::default(); repository.candidates.len()];
        let mut add_boost = |path: &str, boost: PathOverlayBoost| {
            if let Some(&position) = positions.get(path) {
                overlay_boosts[position].merge(boost);
            }
        };
        let mut relations = Arc::default();

        if (intent.wants_tests || intent.wants_test_witness_recall)
            && let Some(snapshot_id) = base_repository.snapshot_id.as_deref()
            && let Some(test_subject_projections) = self.test_subjects(base_repository, snapshot_id)
        {
            for (path, boost) in accumulate_test_subject_overlay_boosts(
                test_subject_projections.as_ref(),
                intent,
                query_context,
            ) {
                add_boost(&path, boost);
            }
        }

        if let Some(snapshot_id) = base_repository.snapshot_id.as_deref() {
            let relation_overlay_applied = match (
                self.path_relations(base_repository, snapshot_id),
                surface_terms,
            ) {
                (Some(path_relations), Some(path_surface_terms)) => {
                    for (path, boost) in accumulate_relation_overlay_boosts(
                        path_relations.as_ref(),
                        path_surface_terms,
                        intent,
                        query_context,
                    ) {
                        add_boost(path, boost);
                    }
                    relations = path_relations;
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
                    add_boost(&path, boost);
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
                add_boost(&path, boost);
            }
        }

        let wants_entrypoint_overlay = intent.wants_entrypoint_build_flow
            || intent.wants_runtime_config_artifacts
            || intent.wants_ci_workflow_witnesses
            || intent.wants_scripts_ops_witnesses;
        if !wants_entrypoint_overlay {
            return (overlay_boosts, relations);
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
                    add_boost(&projection.path, boost);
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
                add_boost(&candidate.relative_path, boost);
            }
        }

        (overlay_boosts, relations)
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

impl ProjectedGraphContext {
    /// Relations of a file, strongest first. A question asks for a handful of files, so it looks
    /// through all relations rather than keeping an index of them.
    pub(in crate::searcher) fn adjacent_relations(
        &self,
        path: &str,
    ) -> Vec<ProjectedGraphAdjacentRelation<'_>> {
        let mut adjacent = Vec::new();
        for relation in self.relations.iter() {
            for (direction_rank, own_path, target_path) in [
                (0, &relation.src_path, &relation.dst_path),
                (1, &relation.dst_path, &relation.src_path),
            ] {
                if own_path == path {
                    adjacent.push(ProjectedGraphAdjacentRelation {
                        direction_rank,
                        target_path,
                        relation,
                    });
                }
            }
        }
        adjacent.sort_by(|left, right| {
            projected_graph_relation_order_key(left.relation)
                .cmp(&projected_graph_relation_order_key(right.relation))
                .reverse()
                .then(left.direction_rank.cmp(&right.direction_rank))
                .then(left.target_path.cmp(right.target_path))
        });
        adjacent
    }
}

fn projected_graph_relation_order_key(relation: &PathRelationProjection) -> (usize, &str, &str) {
    (
        relation.score_hint,
        relation.relation_kind.as_str(),
        relation.evidence_source.as_str(),
    )
}

/// Looks up projections, which are sorted by path, for files that mostly come in the same order. The
/// next projection is then nearly always the right one, and no path has to be hashed.
struct ProjectionsInOrder<'a> {
    projections: &'a [StoredPathWitnessProjection],
    next: usize,
}

impl<'a> ProjectionsInOrder<'a> {
    fn new(projections: &'a [StoredPathWitnessProjection]) -> Self {
        Self {
            projections,
            next: 0,
        }
    }

    fn get(&mut self, path: &str) -> Option<&'a StoredPathWitnessProjection> {
        let position = match self.projections.get(self.next) {
            Some(projection) if projection.path == path => self.next,
            _ => self
                .projections
                .binary_search_by(|projection| projection.path.as_str().cmp(path))
                .ok()?,
        };
        self.next = position + 1;
        Some(&self.projections[position])
    }
}

/// The bonus of a file for its surface terms, and whether one of them is an exact query term.
fn path_surface_term_bonus(
    projection: Option<&PathSurfaceTermProjection>,
    query_context: &HybridPathWitnessQueryContext,
) -> (f32, bool) {
    let Some(projection) = projection else {
        return (0.0, false);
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
    (bonus, exact_term_match)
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
