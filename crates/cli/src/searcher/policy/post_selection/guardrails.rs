//! Compare grouped evidence and raw witness hits against the same selection coverage,
//! then promote candidates without exceeding the result limit.

use std::borrow::Cow;
use std::cmp::Ordering;

use super::super::super::HybridChannelHit;
use super::super::super::HybridRankedEvidence;
use super::super::CandidateCoverage;
use super::super::SelectionFacts;
use super::super::SelectionState;
use super::PostSelectionContext;
use super::PostSelectionRepairAction;
use super::PostSelectionRuleMeta;
use super::is_test_support_guardrail_replacement;
use super::test_support_guardrail_replacement_priority;

/// Promotion candidate with selection facts and score cached across guardrail comparisons.
pub(super) struct GuardrailCandidate<'e> {
    pub(super) entry: Cow<'e, HybridRankedEvidence>,
    pub(super) facts: SelectionFacts,
    pub(super) score: f32,
}

impl<'e> GuardrailCandidate<'e> {
    pub(super) fn from_match(
        entry: &'e HybridRankedEvidence,
        state: &SelectionState,
        ctx: &PostSelectionContext<'_>,
    ) -> Self {
        Self::new(Cow::Borrowed(entry), state, ctx)
    }

    pub(super) fn from_hit(
        hit: &HybridChannelHit,
        state: &SelectionState,
        ctx: &PostSelectionContext<'_>,
    ) -> Self {
        Self::new(
            Cow::Owned(hybrid_ranked_evidence_from_witness_hit(hit)),
            state,
            ctx,
        )
    }

    fn new(
        entry: Cow<'e, HybridRankedEvidence>,
        state: &SelectionState,
        ctx: &PostSelectionContext<'_>,
    ) -> Self {
        let candidate = ctx.selection_candidate(&entry);
        let facts = SelectionFacts::with_coverage(
            &candidate,
            ctx.intent,
            &ctx.selection_query_context,
            state
                .coverage_of(&candidate, CandidateCoverage::default())
                .snapshot,
            ctx.lexical_only_mode,
        );
        let score = ctx.selection_rules(&facts).score(&facts);
        Self {
            entry,
            facts,
            score,
        }
    }

    pub(super) fn into_match(self) -> HybridRankedEvidence {
        self.entry.into_owned()
    }
}

/// Prefer grouped evidence over a raw witness on a tie.
pub(super) fn choose_best_candidate<T>(
    grouped_candidate: Option<T>,
    witness_candidate: Option<T>,
    cmp: impl Fn(&T, &T) -> Ordering,
) -> Option<T> {
    match (grouped_candidate, witness_candidate) {
        (Some(left), Some(right)) => {
            if cmp(&left, &right).is_ge() {
                Some(left)
            } else {
                Some(right)
            }
        }
        (Some(candidate), None) | (None, Some(candidate)) => Some(candidate),
        (None, None) => None,
    }
}

/// Replace the last eligible match even below the limit. Append only when no slot
/// is replaceable and the selection has room.
pub(super) fn insert_guardrail_candidate(
    mut matches: Vec<HybridRankedEvidence>,
    candidate: Option<HybridRankedEvidence>,
    ctx: &PostSelectionContext<'_>,
    meta: PostSelectionRuleMeta,
    replacement_predicate: impl Fn(&HybridRankedEvidence) -> bool,
) -> Vec<HybridRankedEvidence> {
    let Some(candidate) = candidate else {
        return matches;
    };

    let replacement_index = matches
        .iter()
        .enumerate()
        .rev()
        .find(|(_, entry)| replacement_predicate(entry))
        .map(|(index, _)| index);

    if let Some(index) = replacement_index {
        let replaced_path = matches[index].document.path.clone();
        matches[index] = candidate;
        ctx.record_repair(
            meta,
            PostSelectionRepairAction::Replaced,
            &matches[index].document.path,
            Some(replaced_path),
        );
    } else if matches.len() < ctx.limit {
        matches.push(candidate);
        let inserted = matches
            .last()
            .expect("guardrail insertion appended a candidate");
        ctx.record_repair(
            meta,
            PostSelectionRepairAction::Inserted,
            &inserted.document.path,
            None,
        );
    }

    matches
}

pub(super) fn insert_test_support_guardrail_candidate(
    mut matches: Vec<HybridRankedEvidence>,
    candidate: Option<HybridRankedEvidence>,
    ctx: &PostSelectionContext<'_>,
    meta: PostSelectionRuleMeta,
    selected_best_path: Option<String>,
) -> Vec<HybridRankedEvidence> {
    let Some(candidate) = candidate else {
        return matches;
    };

    let replacement_index = selected_best_path
        .as_deref()
        .and_then(|selected_path| {
            matches
                .iter()
                .position(|entry| entry.document.path == selected_path)
        })
        .or_else(|| {
            matches
                .iter()
                .enumerate()
                .filter(|(_, entry)| is_test_support_guardrail_replacement(entry))
                .max_by_key(|(_, entry)| test_support_guardrail_replacement_priority(entry))
                .map(|(index, _)| index)
        });

    if let Some(index) = replacement_index {
        let replaced_path = matches[index].document.path.clone();
        matches[index] = candidate;
        ctx.record_repair(
            meta,
            PostSelectionRepairAction::Replaced,
            &matches[index].document.path,
            Some(replaced_path),
        );
    } else if matches.len() < ctx.limit {
        matches.push(candidate);
        let inserted = matches
            .last()
            .expect("guardrail insertion appended a test-support candidate");
        ctx.record_repair(
            meta,
            PostSelectionRepairAction::Inserted,
            &inserted.document.path,
            None,
        );
    }

    matches
}

pub(super) fn selection_guardrail_state(
    matches: &[HybridRankedEvidence],
    ctx: &PostSelectionContext<'_>,
) -> SelectionState {
    let mut state = SelectionState::default();
    for entry in matches {
        state.observe(&ctx.selection_candidate(entry));
    }
    state
}

pub(super) fn selection_guardrail_score_for_path(
    path: &str,
    matches: &[HybridRankedEvidence],
    state: &SelectionState,
    ctx: &PostSelectionContext<'_>,
) -> f32 {
    matches
        .iter()
        .find(|entry| entry.document.path == path)
        .map(|entry| GuardrailCandidate::from_match(entry, state, ctx).score)
        .unwrap_or(f32::NEG_INFINITY)
}

/// Companion-test fit, live navigation, and language locality can outweigh the
/// selection score. `Greater` favors the left candidate.
pub(super) fn selection_guardrail_cmp(
    left: &GuardrailCandidate<'_>,
    right: &GuardrailCandidate<'_>,
) -> Ordering {
    let left_facts = &left.facts;
    let right_facts = &right.facts;

    let score_cmp = left.score.total_cmp(&right.score);
    let language_locality_cmp = if left_facts.wants_language_locality_bias
        && left_facts.candidate_language_known
        && right_facts.candidate_language_known
        && (left_facts.specific_witness_path_overlap > 0
            || right_facts.specific_witness_path_overlap > 0
            || left_facts.path_overlap > 0
            || right_facts.path_overlap > 0)
    {
        left_facts
            .matches_query_language
            .cmp(&right_facts.matches_query_language)
    } else {
        Ordering::Equal
    };
    let live_navigation_cmp = if wants_live_navigation_pivot_bias(left_facts)
        && wants_live_navigation_pivot_bias(right_facts)
    {
        live_navigation_pivot_priority(left_facts).cmp(&live_navigation_pivot_priority(right_facts))
    } else {
        Ordering::Equal
    };
    let companion_cmp = if left_facts.wants_runtime_companion_tests
        && right_facts.wants_runtime_companion_tests
        && left_facts.is_test_support
        && right_facts.is_test_support
    {
        let guardrail_cmp = if left_facts.prefer_runtime_anchor_tests {
            left_facts
                .path_overlap
                .cmp(&right_facts.path_overlap)
                .then_with(|| {
                    left_facts
                        .has_exact_query_term_match
                        .cmp(&right_facts.has_exact_query_term_match)
                })
                .then_with(|| {
                    companion_test_guardrail_priority(left_facts)
                        .cmp(&companion_test_guardrail_priority(right_facts))
                })
                .then_with(|| {
                    left_facts
                        .runtime_subtree_affinity
                        .cmp(&right_facts.runtime_subtree_affinity)
                })
                .then_with(|| left_facts.path_depth.cmp(&right_facts.path_depth))
        } else {
            let prefer_package_locality_first = left_facts.wants_entrypoint_build_flow
                && left_facts.wants_test_witness_recall
                && !left_facts.is_example_support
                && !left_facts.is_bench_support
                && !right_facts.is_example_support
                && !right_facts.is_bench_support;
            if prefer_package_locality_first {
                left_facts
                    .runtime_family_prefix_overlap
                    .cmp(&right_facts.runtime_family_prefix_overlap)
                    .then_with(|| {
                        left_facts
                            .runtime_subtree_affinity
                            .cmp(&right_facts.runtime_subtree_affinity)
                    })
                    .then_with(|| {
                        companion_test_guardrail_priority(left_facts)
                            .cmp(&companion_test_guardrail_priority(right_facts))
                    })
                    .then_with(|| left_facts.path_overlap.cmp(&right_facts.path_overlap))
                    .then_with(|| {
                        left_facts
                            .has_exact_query_term_match
                            .cmp(&right_facts.has_exact_query_term_match)
                    })
                    .then_with(|| left_facts.path_depth.cmp(&right_facts.path_depth))
            } else {
                left_facts
                    .path_overlap
                    .cmp(&right_facts.path_overlap)
                    .then_with(|| {
                        left_facts
                            .has_exact_query_term_match
                            .cmp(&right_facts.has_exact_query_term_match)
                    })
                    .then_with(|| {
                        left_facts
                            .runtime_subtree_affinity
                            .cmp(&right_facts.runtime_subtree_affinity)
                    })
                    .then_with(|| {
                        companion_test_guardrail_priority(left_facts)
                            .cmp(&companion_test_guardrail_priority(right_facts))
                    })
                    .then_with(|| left_facts.path_depth.cmp(&right_facts.path_depth))
            }
        };
        let prefer_family_affinity_first = !left_facts.prefer_runtime_anchor_tests
            && (!left_facts.wants_example_or_bench_witnesses
                || (left_facts.wants_entrypoint_build_flow
                    && left_facts.wants_test_witness_recall));
        if !prefer_family_affinity_first {
            guardrail_cmp
                .then_with(|| {
                    left_facts
                        .is_runtime_adjacent_python_test
                        .cmp(&right_facts.is_runtime_adjacent_python_test)
                })
                .then_with(|| {
                    left_facts
                        .runtime_family_prefix_overlap
                        .cmp(&right_facts.runtime_family_prefix_overlap)
                })
        } else {
            left_facts
                .is_runtime_adjacent_python_test
                .cmp(&right_facts.is_runtime_adjacent_python_test)
                .then_with(|| guardrail_cmp)
                .then_with(|| {
                    left_facts
                        .runtime_family_prefix_overlap
                        .cmp(&right_facts.runtime_family_prefix_overlap)
                })
        }
    } else {
        Ordering::Equal
    };

    companion_cmp
        .then(live_navigation_cmp)
        .then(language_locality_cmp)
        .then(score_cmp)
        .then_with(|| {
            left_facts
                .is_runtime_anchor_test_support
                .cmp(&right_facts.is_runtime_anchor_test_support)
        })
        .then_with(|| {
            left_facts
                .is_runtime_adjacent_python_test
                .cmp(&right_facts.is_runtime_adjacent_python_test)
        })
        .then_with(|| {
            left_facts
                .runtime_subtree_affinity
                .cmp(&right_facts.runtime_subtree_affinity)
        })
        .then_with(|| {
            left_facts
                .runtime_family_prefix_overlap
                .cmp(&right_facts.runtime_family_prefix_overlap)
        })
        .then_with(|| {
            left_facts
                .has_exact_query_term_match
                .cmp(&right_facts.has_exact_query_term_match)
        })
        .then_with(|| {
            left_facts
                .specific_witness_path_overlap
                .cmp(&right_facts.specific_witness_path_overlap)
        })
        .then_with(|| left_facts.path_overlap.cmp(&right_facts.path_overlap))
        .then_with(|| left_facts.path_depth.cmp(&right_facts.path_depth))
        .then_with(|| {
            left.entry
                .blended_score
                .total_cmp(&right.entry.blended_score)
        })
        .then_with(|| left.entry.document.cmp(&right.entry.document).reverse())
}

fn wants_live_navigation_pivot_bias(facts: &SelectionFacts) -> bool {
    (facts.wants_runtime_witnesses
        || facts.wants_navigation_fallbacks
        || facts.wants_test_witness_recall)
        && !facts.wants_runtime_config_artifacts
}

fn live_navigation_pivot_priority(
    facts: &SelectionFacts,
) -> (u8, bool, bool, bool, usize, usize, usize) {
    (
        match facts.class {
            crate::searcher::surfaces::HybridSourceClass::Runtime => 3,
            crate::searcher::surfaces::HybridSourceClass::Support => 2,
            crate::searcher::surfaces::HybridSourceClass::Tests => 1,
            _ => 0,
        },
        facts.candidate_language_known,
        !facts.is_repo_metadata,
        !facts.is_frontend_runtime_noise,
        facts.specific_witness_path_overlap,
        facts.path_overlap,
        usize::from(facts.has_exact_query_term_match),
    )
}

fn companion_test_guardrail_priority(facts: &SelectionFacts) -> usize {
    if facts.prefer_runtime_anchor_tests {
        if facts.is_runtime_anchor_test_support {
            if facts.is_runtime_adjacent_python_test {
                if facts.is_non_prefix_python_test_module {
                    4
                } else {
                    5
                }
            } else if facts.is_non_prefix_python_test_module {
                3
            } else {
                4
            }
        } else if facts.is_cli_test_support {
            3
        } else {
            0
        }
    } else if facts.is_cli_test_support
        || facts.is_test_harness
        || facts.is_runtime_adjacent_python_test
    {
        2
    } else if facts.is_runtime_anchor_test_support {
        if facts.is_non_prefix_python_test_module {
            1
        } else {
            2
        }
    } else {
        1
    }
}

pub(super) fn hybrid_ranked_evidence_from_witness_hit(
    hit: &HybridChannelHit,
) -> HybridRankedEvidence {
    HybridRankedEvidence {
        document: hit.document.clone(),
        anchor: hit.anchor.clone(),
        excerpt: hit.excerpt.clone(),
        blended_score: hit.raw_score.max(0.0),
        lexical_score: 0.0,
        witness_score: hit.raw_score.max(0.0),
        graph_score: 0.0,
        semantic_score: 0.0,
        lexical_sources: Vec::new(),
        witness_sources: hit.provenance_ids.clone(),
        graph_sources: Vec::new(),
        semantic_sources: Vec::new(),
    }
}
