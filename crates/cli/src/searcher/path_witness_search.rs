//! Path-witness recall search over the candidate universe.
//!
//! Ranks path-only candidates from retrieval projections and overlay seeds, resolves in-file
//! anchor lines, and emits path-witness channel hits for ranker fusion.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;

use crate::domain::{FriggResult, model::TextMatch};
use crate::storage::{PathRelationProjection, ProjectionRows};

use super::intent::HybridRankingIntent;
use super::lexical_channel::{HybridPathWitnessQueryContext, best_path_witness_anchor_in_file};
use super::overlay_projection::PathOverlayBoost;
use super::policy;
use super::projection_service::QuestionTerms;
use super::query_terms::{hybrid_excerpt_has_build_flow_anchor, hybrid_query_overlap_terms};
use super::types::{
    NormalizedSearchFilters, RepositoryCandidateUniverse, SearchCandidateFile,
    SearchCandidateUniverse,
};
use super::{
    HybridRankedEvidence, ProjectionStoreService, SearchExecutionOutput, SearchFilters,
    SearchTextQuery, TextSearcher, normalize_search_filters,
};

#[derive(Debug)]
pub(super) struct PathWitnessCandidate<'a> {
    pub(super) score: f32,
    pub(super) repository_id: &'a str,
    pub(super) rel_path: &'a str,
    pub(super) path: &'a Path,
    pub(super) provenance: PathWitnessProvenance<'a>,
}

/// What lifts a candidate. Most files are candidates and few reach the answer, so the ids are
/// spelled out only for those.
#[derive(Debug, Default)]
pub(super) struct PathWitnessProvenance<'a> {
    pub(super) surface_term: bool,
    pub(super) exact_surface_term: bool,
    pub(super) overlay: Option<(
        &'a PathOverlayBoost,
        &'a ProjectionRows<PathRelationProjection>,
    )>,
}

impl PathWitnessCandidate<'_> {
    pub(super) fn witness_provenance_ids(&self) -> Vec<String> {
        let mut ids = Vec::new();
        if self.provenance.surface_term {
            ids.push(format!("projection:path_surface_term:{}", self.rel_path));
        }
        if self.provenance.exact_surface_term {
            ids.push(format!(
                "projection:path_surface_term:exact:{}",
                self.rel_path
            ));
        }
        if let Some((boost, relations)) = self.provenance.overlay {
            ids.extend(boost.provenance_ids(relations));
        }
        ids
    }
}

#[derive(Debug, Clone, Copy)]
struct OverlaySeedCandidateRef<'a> {
    score: f32,
    has_overlay: bool,
    candidate: &'a SearchCandidateFile,
}

/// What the seed selection and the recall of one query both start from. Scoring classifies every
/// path and walks every stored path relation of a repository, so a query does it once.
pub(super) struct PathWitnessInputs {
    /// Candidate universe plus the hidden workflows and root config files that the intent asks for.
    universe: SearchCandidateUniverse,
    /// One entry per repository of `universe`.
    scores: Vec<PathWitnessScores>,
}

/// The rows that the recall found, and the candidate behind each row in the same order.
#[derive(Default)]
pub(super) struct PathWitnessRecall<'a> {
    pub(super) output: SearchExecutionOutput,
    candidates: Vec<PathWitnessCandidate<'a>>,
}

impl PathWitnessRecall<'_> {
    /// Names in `rows` what lifted their files. A file can have thousands of such ids, so only the
    /// rows of the answer carry them, and nothing may rank by them.
    pub(super) fn name_witness_sources(&self, rows: &mut [HybridRankedEvidence]) {
        for row in rows
            .iter_mut()
            .filter(|row| !row.witness_sources.is_empty())
        {
            let candidate = self.candidates.iter().find(|candidate| {
                candidate.repository_id == row.document.repository_id
                    && candidate.rel_path == row.document.path
            });
            if let Some(candidate) = candidate {
                row.witness_sources
                    .extend(candidate.witness_provenance_ids());
                row.witness_sources.sort();
                row.witness_sources.dedup();
            }
        }
    }
}

pub(super) struct PathWitnessScores {
    /// Recall score of each candidate before boosts, in candidate order.
    pub(super) base: Vec<Option<f32>>,
    /// Boost of each candidate, in candidate order.
    pub(super) overlay_boosts: Vec<PathOverlayBoost>,
    /// The relations that some of the boosts come from.
    pub(super) relations: Arc<ProjectionRows<PathRelationProjection>>,
    pub(super) surface_terms: Option<QuestionTerms>,
}

impl TextSearcher {
    pub(super) fn path_witness_inputs(
        &self,
        candidate_universe: &SearchCandidateUniverse,
        filters: &NormalizedSearchFilters,
        intent: &HybridRankingIntent,
        query_context: &HybridPathWitnessQueryContext,
    ) -> PathWitnessInputs {
        let universe =
            self.candidate_universe_with_hidden_workflows(candidate_universe, filters, intent);
        let scores = candidate_universe
            .repositories
            .iter()
            .zip(&universe.repositories)
            .map(|(base_repository, repository)| {
                self.projection_store_service.path_witness_scores(
                    repository,
                    base_repository,
                    intent,
                    query_context,
                )
            })
            .collect();
        PathWitnessInputs { universe, scores }
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(super) fn search_path_witness_recall_with_filters(
        &self,
        query_text: &str,
        filters: &SearchFilters,
        limit: usize,
        intent: &HybridRankingIntent,
    ) -> FriggResult<SearchExecutionOutput> {
        if limit == 0 || !intent.wants_path_witness_recall() {
            return Ok(SearchExecutionOutput::default());
        }

        let normalized_filters = normalize_search_filters(filters.clone())?;
        let empty_query = SearchTextQuery {
            query: String::new(),
            path_regex: None,
            limit,
        };
        let candidate_universe = self.build_candidate_universe(&empty_query, &normalized_filters);
        let inputs = self.path_witness_inputs(
            &candidate_universe,
            &normalized_filters,
            intent,
            &HybridPathWitnessQueryContext::from_query_text(query_text),
        );
        let recall = self.search_path_witness_recall_in_universe(
            query_text,
            &candidate_universe,
            &inputs,
            limit,
            intent,
        );
        Ok(recall.output)
    }

    pub(super) fn search_path_witness_recall_in_universe<'a>(
        &self,
        query_text: &str,
        candidate_universe: &SearchCandidateUniverse,
        inputs: &'a PathWitnessInputs,
        limit: usize,
        intent: &HybridRankingIntent,
    ) -> PathWitnessRecall<'a> {
        let frontier = policy::plan_path_witness_frontier(intent, limit);
        let top_k = frontier.top_k;
        let materialized_limit = frontier.materialized_limit;
        let query_context = HybridPathWitnessQueryContext::from_query_text(query_text);
        let build_flow_overlap_terms = intent
            .wants_entrypoint_build_flow
            .then(|| hybrid_query_overlap_terms(query_text));
        let mut candidates = Vec::new();
        let base_repositories = candidate_universe
            .repositories
            .iter()
            .map(|repository| (repository.repository_id.as_str(), repository))
            .collect::<BTreeMap<_, _>>();
        for ((base_repository, repository), scores) in candidate_universe
            .repositories
            .iter()
            .zip(&inputs.universe.repositories)
            .zip(&inputs.scores)
        {
            let repository_candidates = self
                .projected_path_witness_candidates_for_repository(
                    repository,
                    base_repository,
                    scores,
                    &query_context,
                )
                .unwrap_or_else(|| {
                    repository
                        .candidates
                        .iter()
                        .zip(&scores.base)
                        .filter_map(|(candidate, score)| {
                            Some(PathWitnessCandidate {
                                score: (*score)?,
                                repository_id: &repository.repository_id,
                                rel_path: &candidate.relative_path,
                                path: &candidate.absolute_path,
                                provenance: PathWitnessProvenance::default(),
                            })
                        })
                        .collect::<Vec<_>>()
                });
            candidates.extend(repository_candidates);
        }

        // Loaded once per question, because the shared cache can be cleared at any time.
        let mut anchors_by_repository = BTreeMap::new();
        let mut candidates = best_candidates(candidates, top_k, path_witness_candidate_order);
        candidates.truncate(materialized_limit);
        let mut matches = Vec::with_capacity(candidates.len());
        for candidate in &candidates {
            let PathWitnessCandidate {
                score,
                repository_id,
                rel_path,
                path,
                ..
            } = *candidate;
            let projected_anchor = anchors_by_repository
                .entry(repository_id)
                .or_insert_with(|| {
                    let repository = base_repositories.get(repository_id)?;
                    self.projection_store_service.anchors_by_path(repository)
                })
                .as_ref()
                .and_then(|anchors| {
                    let anchors = anchors.get(rel_path)?;
                    ProjectionStoreService::best_path_witness_anchor(anchors, &query_context)
                });
            let projected_needs_build_anchor_upgrade =
                projected_anchor.as_ref().is_some_and(|(_, excerpt)| {
                    build_flow_overlap_terms
                        .as_ref()
                        .is_some_and(|terms| !hybrid_excerpt_has_build_flow_anchor(excerpt, terms))
                });
            let file_anchor = if projected_anchor.is_none() || projected_needs_build_anchor_upgrade
            {
                best_path_witness_anchor_in_file(rel_path, path, &query_context)
            } else {
                None
            };
            let preferred_file_anchor = file_anchor.as_ref().filter(|(_, excerpt)| {
                build_flow_overlap_terms
                    .as_ref()
                    .is_some_and(|terms| hybrid_excerpt_has_build_flow_anchor(excerpt, terms))
            });
            let (line, excerpt) = preferred_file_anchor
                .cloned()
                .or(projected_anchor)
                .or(file_anchor)
                .unwrap_or_else(|| (1, rel_path.to_owned()));
            matches.push(TextMatch {
                match_id: None,
                target_ref: None,
                repository_id: repository_id.to_owned(),
                path: rel_path.to_owned(),
                line,
                column: 1,
                excerpt: excerpt.into(),
                witness_score_hint_millis: Some(path_witness_score_hint_millis(score)),
            });
        }

        PathWitnessRecall {
            output: SearchExecutionOutput {
                total_matches: matches.len(),
                matches,
                file_matches: Default::default(),
                diagnostics: inputs.universe.diagnostics.clone(),
                lexical_backend: None,
                lexical_backend_note: None,
            },
            candidates,
        }
    }

    pub(super) fn projected_path_witness_candidates_for_repository<'a>(
        &self,
        repository: &'a RepositoryCandidateUniverse,
        base_repository: &RepositoryCandidateUniverse,
        scores: &'a PathWitnessScores,
        query_context: &HybridPathWitnessQueryContext,
    ) -> Option<Vec<PathWitnessCandidate<'a>>> {
        self.projection_store_service
            .projected_path_witness_candidates_for_repository(
                repository,
                base_repository,
                scores,
                query_context,
            )
    }

    pub(super) fn build_overlay_aware_path_witness_seed_universe(
        &self,
        inputs: &PathWitnessInputs,
        intent: &HybridRankingIntent,
        lexical_limit: usize,
    ) -> Option<SearchCandidateUniverse> {
        let per_repository_limit = lexical_limit.saturating_div(2).saturating_add(4).max(10);
        let overlay_reserve = overlay_seed_reserve_slots(intent, per_repository_limit);
        let mut repositories = Vec::new();
        for (repository, scores) in inputs.universe.repositories.iter().zip(&inputs.scores) {
            let mut scored = Vec::new();
            let mut overlay_scored = Vec::new();
            for ((candidate, base_score), overlay_boost) in repository
                .candidates
                .iter()
                .zip(&scores.base)
                .zip(&scores.overlay_boosts)
            {
                // SCIP relations score files, but they do not choose which files are searched. A seed
                // file without a query term in its path is not searched, so they could hide a file.
                let boost_millis = overlay_boost.bonus_millis_without_scip();
                let boost_score = boost_millis as f32 / 1000.0;
                let has_overlay = boost_millis > 0;
                let Some(score) = base_score
                    .map(|score| score + boost_score)
                    .or_else(|| has_overlay.then_some(boost_score))
                else {
                    continue;
                };
                let scored_candidate = OverlaySeedCandidateRef {
                    score,
                    has_overlay,
                    candidate,
                };
                scored.push(scored_candidate);
                if scored_candidate.has_overlay {
                    overlay_scored.push(scored_candidate);
                }
            }
            let scored =
                best_candidates(scored, per_repository_limit, overlay_seed_candidate_order);
            if scored.is_empty() {
                continue;
            }
            let overlay_scored = best_candidates(
                overlay_scored,
                per_repository_limit,
                overlay_seed_candidate_order,
            );
            let mut candidates = Vec::<SearchCandidateFile>::new();
            let mut selected_paths = BTreeSet::<String>::new();
            let base_take = per_repository_limit.saturating_sub(overlay_reserve);
            for scored_candidate in scored.iter().take(base_take) {
                let candidate = scored_candidate.candidate;
                selected_paths.insert(candidate.relative_path.clone());
                candidates.push(SearchCandidateFile {
                    relative_path: candidate.relative_path.clone(),
                    absolute_path: candidate.absolute_path.clone(),
                });
            }
            if overlay_reserve > 0 {
                for scored_candidate in &overlay_scored {
                    let candidate = scored_candidate.candidate;
                    if !selected_paths.insert(candidate.relative_path.clone()) {
                        continue;
                    }
                    candidates.push(SearchCandidateFile {
                        relative_path: candidate.relative_path.clone(),
                        absolute_path: candidate.absolute_path.clone(),
                    });
                    if candidates.len() >= per_repository_limit {
                        break;
                    }
                }
            }
            if candidates.len() < per_repository_limit {
                for scored_candidate in scored {
                    let candidate = scored_candidate.candidate;
                    if !selected_paths.insert(candidate.relative_path.clone()) {
                        continue;
                    }
                    candidates.push(SearchCandidateFile {
                        relative_path: candidate.relative_path.clone(),
                        absolute_path: candidate.absolute_path.clone(),
                    });
                    if candidates.len() >= per_repository_limit {
                        break;
                    }
                }
            }
            repositories.push(RepositoryCandidateUniverse {
                repository_id: repository.repository_id.clone(),
                storage_repository_id: repository.storage_repository_id.clone(),
                root: repository.root.clone(),
                snapshot_id: repository.snapshot_id.clone(),
                changed_files: Arc::clone(&repository.changed_files),
                candidates,
            });
        }
        if repositories.is_empty() {
            return None;
        }

        Some(SearchCandidateUniverse {
            repositories,
            diagnostics: inputs.universe.diagnostics.clone(),
        })
    }
}

fn overlay_seed_reserve_slots(intent: &HybridRankingIntent, per_repository_limit: usize) -> usize {
    let mut reserve = 0;
    if intent.wants_runtime_witnesses {
        reserve += 1;
    }
    if intent.wants_tests || intent.wants_test_witness_recall {
        reserve += 1;
    }
    if intent.wants_entrypoint_build_flow
        || intent.wants_runtime_config_artifacts
        || intent.wants_ci_workflow_witnesses
        || intent.wants_scripts_ops_witnesses
    {
        reserve += 1;
    }

    reserve.min(per_repository_limit.saturating_sub(1)).min(2)
}

fn path_witness_score_hint_millis(score: f32) -> u32 {
    let millis = score.max(0.0).mul_add(1000.0, 0.0).round();
    if !millis.is_finite() {
        return u32::MAX;
    }
    millis.clamp(0.0, u32::MAX as f32) as u32
}

pub(super) fn path_witness_candidate_order(
    left: &PathWitnessCandidate<'_>,
    right: &PathWitnessCandidate<'_>,
) -> Ordering {
    right
        .score
        .total_cmp(&left.score)
        .then_with(|| left.repository_id.cmp(right.repository_id))
        .then_with(|| left.rel_path.cmp(right.rel_path))
        .then_with(|| left.path.cmp(right.path))
}

/// The best `limit` candidates, best first. Selecting once costs one pass over the candidates, while
/// a bounded list has to find its worst entry again for every file of the repository.
fn best_candidates<T>(
    mut candidates: Vec<T>,
    limit: usize,
    order: impl Fn(&T, &T) -> Ordering + Copy,
) -> Vec<T> {
    if candidates.len() > limit {
        candidates.select_nth_unstable_by(limit, order);
        candidates.truncate(limit);
    }
    candidates.sort_by(order);
    candidates
}

fn overlay_seed_candidate_order(
    left: &OverlaySeedCandidateRef<'_>,
    right: &OverlaySeedCandidateRef<'_>,
) -> Ordering {
    right
        .score
        .total_cmp(&left.score)
        .then_with(|| right.has_overlay.cmp(&left.has_overlay))
        .then_with(|| {
            left.candidate
                .relative_path
                .cmp(&right.candidate.relative_path)
        })
        .then_with(|| {
            left.candidate
                .absolute_path
                .cmp(&right.candidate.absolute_path)
        })
}
