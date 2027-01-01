//! Combine snapshot rows with live changes for path-witness scoring, graph expansion
//! and coverage hints. Intent supplements participate in scoring but do not define
//! the base paths used to reconstruct missing projections.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use rayon::iter::{IndexedParallelIterator, IntoParallelRefIterator, ParallelIterator};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::domain::EvidenceDocumentRef;
use crate::storage::{ProjectionRows, RowsInOrder, SubtreeCoverageProjection};

use super::super::intent::HybridRankingIntent;
use super::super::lexical_channel::{
    HybridPathWitnessQueryContext, hybrid_path_witness_recall_score,
    hybrid_path_witness_recall_score_for_projection,
};
use super::super::overlay_projection::{
    PathOverlayBoost, StoredEntrypointSurfaceProjection,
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
use super::super::surfaces::coverage_subtree_root;
use super::super::types::RepositoryCandidateUniverse;

use super::anchors::{Anchor, AnchorsByPath};
use super::changed_files::{FileLinks, StoredLinks};
use super::surface_terms::{QuestionTerms, SurfaceTerms, TermMatch};
use super::test_subjects::TestSubjects;
use super::{PathRelations, ProjectedGraphContext, ProjectionStoreService};

impl ProjectionStoreService {
    pub(in crate::searcher) fn load_projected_graph_context_for_repository(
        &self,
        repository: &RepositoryCandidateUniverse,
    ) -> Option<ProjectedGraphContext> {
        let snapshot_id = repository.snapshot_id.as_deref()?;
        Some(ProjectedGraphContext {
            relations: self.path_relations(repository, snapshot_id)?,
            surface_terms: self.surface_terms(repository, snapshot_id)?,
            anchors_by_path: self.anchors_by_path(repository)?,
        })
    }

    /// Overlap path-link reconstruction after additions or removals with the lexical scan.
    pub(in crate::searcher) fn start_file_links(&self, repository: &RepositoryCandidateUniverse) {
        let Some(snapshot_id) = repository.snapshot_id.clone() else {
            return;
        };
        if !repository.changed_files.needs_links() {
            return;
        }
        let (service, repository) = (self.clone(), repository.clone());
        // Wait outside Rayon: the request initializing shared links needs its workers.
        std::thread::spawn(move || _ = service.file_links(&repository, &snapshot_id));
    }

    fn file_links<'a>(
        &self,
        repository: &'a RepositoryCandidateUniverse,
        snapshot_id: &str,
    ) -> Option<&'a FileLinks> {
        repository.changed_files.links(|| {
            Some(StoredLinks {
                path_witness: self.load_read_only_path_witness_projections_for_repository(
                    repository,
                    snapshot_id,
                )?,
                test_subjects: self.load_read_only_test_subject_projections_for_repository(
                    repository,
                    snapshot_id,
                )?,
                relations: self.load_read_only_path_relation_projections_for_repository(
                    repository,
                    snapshot_id,
                )?,
            })
        })
    }

    fn test_subjects(
        &self,
        repository: &RepositoryCandidateUniverse,
        snapshot_id: &str,
    ) -> Option<Arc<TestSubjects>> {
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
    ) -> Option<Arc<PathRelations>> {
        match self.file_links(repository, snapshot_id) {
            Some(links) => Some(Arc::clone(&links.relations)),
            None => self
                .load_read_only_path_relation_projections_for_repository(repository, snapshot_id),
        }
    }

    pub(in crate::searcher) fn subtree_coverage(
        &self,
        repository: &RepositoryCandidateUniverse,
        snapshot_id: &str,
    ) -> Option<Arc<ProjectionRows<SubtreeCoverageProjection>>> {
        match self.file_links(repository, snapshot_id) {
            Some(links) => Some(Arc::clone(&links.coverage)),
            None => self.load_read_only_subtree_coverage_projections_for_repository(
                repository,
                snapshot_id,
            ),
        }
    }

    fn surface_terms(
        &self,
        repository: &RepositoryCandidateUniverse,
        snapshot_id: &str,
    ) -> Option<SurfaceTerms> {
        let stored = self
            .load_read_only_path_surface_term_projections_for_repository(repository, snapshot_id)?;
        Some(SurfaceTerms::new(
            Arc::clone(&repository.changed_files),
            stored,
        ))
    }

    pub(in crate::searcher) fn anchors_by_path(
        &self,
        repository: &RepositoryCandidateUniverse,
    ) -> Option<AnchorsByPath> {
        let snapshot_id = repository.snapshot_id.as_deref()?;
        let stored =
            self.load_read_only_path_anchor_sketches_for_repository(repository, snapshot_id)?;
        Some(AnchorsByPath::new(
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

    /// Score candidates in repository order. `base_repository` excludes intent-driven supplements.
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
            })
            .unwrap_or_default();
        let mut projections = RowsInOrder::new(&projections);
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
            .and_then(|snapshot_id| self.surface_terms(base_repository, snapshot_id));
        let surface_terms = surface_terms
            .as_ref()
            .map(|terms| terms.for_question(query_context));
        let term_match_of = |path| surface_terms.as_ref()?.get(path);
        let term_matches = repository
            .candidates
            .iter()
            .map(|candidate| term_match_of(&candidate.relative_path).unwrap_or_default())
            .collect();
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
            term_matches,
        }
    }

    /// A surface term or overlay alone can admit a path. If a snapshot lacks a witness
    /// for any unchanged base candidate, return `None` so the entire repository falls
    /// back to base scores rather than favoring the paths with projection coverage.
    pub(in crate::searcher) fn projected_path_witness_candidates_for_repository<'a>(
        &self,
        repository: &'a RepositoryCandidateUniverse,
        base_repository: &RepositoryCandidateUniverse,
        scores: &'a PathWitnessScores,
    ) -> Option<Vec<PathWitnessCandidate<'a>>> {
        if let Some(snapshot_id) = base_repository.snapshot_id.as_deref() {
            let projections = self.load_read_only_path_witness_projections_for_repository(
                base_repository,
                snapshot_id,
            )?;
            let changed_paths = base_repository
                .changed_files
                .paths()
                .collect::<FxHashSet<_>>();
            let mut projections = RowsInOrder::new(&projections);
            if base_repository.candidates.iter().any(|candidate| {
                let path = candidate.relative_path.as_str();
                projections.get(path).is_none() && !changed_paths.contains(path)
            }) {
                return None;
            }
        }

        let mut scored = Vec::new();
        for (((candidate, base_score), overlay_boost), term_match) in repository
            .candidates
            .iter()
            .zip(&scores.base)
            .zip(&scores.overlay_boosts)
            .zip(&scores.term_matches)
        {
            let surface_term_bonus = surface_term_bonus(*term_match);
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
                    exact_surface_term: term_match.is_exact,
                    overlay: Some((overlay_boost, &scores.relations)),
                },
            });
        }

        Some(scored)
    }

    /// Keep relation blocks alongside the boosts so provenance IDs resolve after ranking.
    /// Companion heuristics substitute for missing relation or term data; an empty set
    /// of matching relations does not trigger the fallback.
    fn overlay_boosts_for_repository(
        &self,
        repository: &RepositoryCandidateUniverse,
        base_repository: &RepositoryCandidateUniverse,
        surface_terms: Option<&QuestionTerms<'_>>,
        intent: &HybridRankingIntent,
        query_context: &HybridPathWitnessQueryContext,
    ) -> (Vec<PathOverlayBoost>, Arc<PathRelations>) {
        let positions = repository
            .candidates
            .iter()
            .enumerate()
            .map(|(position, candidate)| (candidate.relative_path.as_str(), position))
            .collect::<FxHashMap<_, _>>();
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

        for candidate in repository.candidates.iter() {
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

    /// Restrict relation-based coverage hints to channel hits, keyed by repository ID and path.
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
            let mut found_paths = found_files
                .iter()
                .filter(|document| document.repository_id == repository.repository_id)
                .map(|document| (document.path.as_str(), 0))
                .collect::<FxHashMap<_, _>>();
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
                for block in rows.iter() {
                    let mut names = block.names();
                    let Some(kind) = names.position(coverage_row_relevant_relation_kind) else {
                        continue;
                    };
                    let mut family_bits_by_path = vec![0; block.path_count()];
                    let relations = block.iter();
                    for relation in relations.filter(|relation| relation.kind as usize == kind) {
                        // Each end of a relation gets the families of the other end.
                        family_bits_by_path[relation.src as usize] |= relation.dst_family_bits;
                        family_bits_by_path[relation.dst as usize] |= relation.src_family_bits;
                    }
                    for (path, family_bits) in block.paths().zip(family_bits_by_path) {
                        if family_bits != 0
                            && let Some(known) = found_paths.get_mut(path)
                        {
                            *known |= family_bits;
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

    /// Rerank sketches by query overlap, exact text and a capped score hint. Earlier
    /// lines break ties before stored rank; zero scores leave the live scan to choose.
    pub(in crate::searcher) fn best_path_witness_anchor<'a>(
        anchors: impl Iterator<Item = Anchor<'a>>,
        query_context: &HybridPathWitnessQueryContext,
    ) -> Option<(usize, String)> {
        let mut lowercase_excerpt = String::new();
        anchors
            .filter_map(|anchor| {
                let is_in_query = |term: &&str| {
                    let mut query_terms = query_context.query_overlap_terms.iter();
                    query_terms.any(|query_term| query_term == term)
                };
                let overlap = anchor.terms().filter(is_in_query).count() as u32;
                let exact = !query_context.exact_terms.is_empty() && {
                    lowercase_excerpt.clear();
                    lowercase_excerpt.push_str(anchor.excerpt());
                    lowercase_excerpt.make_ascii_lowercase();
                    let mut exact_terms = query_context.exact_terms.iter();
                    exact_terms.any(|term| lowercase_excerpt.contains(term.as_str()))
                };
                let score = overlap
                    .saturating_mul(6)
                    .saturating_add(u32::from(exact).saturating_mul(8))
                    .saturating_add(anchor.score_hint().min(64) as u32);
                (score > 0).then_some((score, anchor))
            })
            .max_by(|(left_score, left), (right_score, right)| {
                left_score
                    .cmp(right_score)
                    .then_with(|| right.line().cmp(&left.line()))
                    .then_with(|| right.rank().cmp(&left.rank()))
            })
            .map(|(_, anchor)| (anchor.line(), anchor.excerpt().to_owned()))
    }
}

fn surface_term_bonus(found: TermMatch) -> f32 {
    found.weight as f32 * 0.01 + if found.is_exact { 0.08 } else { 0.0 }
}

fn coverage_row_relevant_relation_kind(relation_kind: &str) -> bool {
    relation_kind == "companion_surface"
}

fn live_path_witness_projections_for_repository(
    repository: &RepositoryCandidateUniverse,
) -> Arc<ProjectionRows<StoredPathWitnessProjection>> {
    Arc::new(
        repository
            .candidates
            .iter()
            .map(|candidate| StoredPathWitnessProjection::from_path(&candidate.relative_path))
            .collect::<Vec<_>>()
            .into(),
    )
}
