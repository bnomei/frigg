//! Recover runtime code crowded out by tests or metadata, and keep plain tests visible
//! alongside requested examples and benchmarks.

use super::*;

pub(in crate::searcher::policy::post_selection) fn apply_runtime_companion_surface_visibility(
    mut matches: Vec<HybridRankedEvidence>,
    ctx: &PostSelectionContext<'_>,
    meta: PostSelectionRuleMeta,
) -> Vec<HybridRankedEvidence> {
    let wants_runtime_companion_surface = ctx.intent.wants_runtime_witnesses
        || ctx.intent.wants_test_witness_recall
        || ctx.intent.wants_entrypoint_build_flow
        || ctx.intent.wants_runtime_config_artifacts;
    if !wants_runtime_companion_surface
        || ctx
            .selection_query_context
            .specific_witness_terms
            .is_empty()
    {
        return matches;
    }

    if ctx.intent.wants_runtime_config_artifacts {
        let has_root_runtime_config = matches
            .iter()
            .any(|entry| is_root_scoped_runtime_config_path(&entry.document.path));
        let has_specific_runtime_surface = matches.iter().any(|entry| {
            is_specific_runtime_config_surface_path(&entry.document.path)
                || surfaces::is_entrypoint_runtime_path(&entry.document.path)
        });
        if has_root_runtime_config && has_specific_runtime_surface {
            return matches;
        }
    }

    let state = selection_guardrail_state(&matches, ctx);
    let cluster_support = RuntimeClusterSupport::new(&matches, ctx);
    let query_wants_android_ui_surface = hybrid_query_has_kotlin_android_ui_terms(ctx.query_text);
    let is_surface_candidate =
        |path: &str| is_runtime_companion_surface_candidate(&ctx.path_facts(path).shared_path);
    let surface_matches_query = |candidate: &GuardrailCandidate<'_>| {
        runtime_companion_surface_supports_query(&candidate.facts, query_wants_android_ui_surface)
    };
    let surface_cmp = |left: &GuardrailCandidate<'_>, right: &GuardrailCandidate<'_>| {
        runtime_companion_surface_guardrail_cmp(left, right, &cluster_support, ctx)
    };
    let surface_has_rescue_signal = |candidate: &GuardrailCandidate<'_>| {
        candidate.facts.specific_witness_path_overlap > 0
            || candidate.facts.has_path_witness_source
            || candidate.facts.runtime_subtree_affinity > 0
    };
    let selected_surfaces = matches
        .iter()
        .enumerate()
        .filter(|(_, entry)| is_surface_candidate(&entry.document.path))
        .map(|(index, entry)| (index, GuardrailCandidate::from_match(entry, &state, ctx)))
        .filter(|(_, candidate)| surface_matches_query(candidate))
        .collect::<Vec<_>>();
    let selected_best_surface = selected_surfaces
        .iter()
        .max_by(|(_, left), (_, right)| surface_cmp(left, right));
    let selected_best = selected_best_surface.map(|(_, best)| best.entry.document.path.clone());
    let grouped_candidate = ctx
        .candidate_pool
        .iter()
        .filter(|entry| {
            !matches
                .iter()
                .any(|selected| selected.document == entry.document)
        })
        .filter(|entry| is_surface_candidate(&entry.document.path))
        .map(|entry| GuardrailCandidate::from_match(entry, &state, ctx))
        .filter(surface_matches_query)
        .max_by(surface_cmp);
    let witness_candidate = ctx
        .witness_hits
        .iter()
        .filter(|hit| {
            !matches
                .iter()
                .any(|selected| selected.document == hit.document)
        })
        .filter(|hit| is_surface_candidate(&hit.document.path))
        .map(|hit| GuardrailCandidate::from_hit(hit, &state, ctx))
        .filter(surface_matches_query)
        .max_by(selection_guardrail_cmp);
    let candidate = choose_best_candidate(grouped_candidate, witness_candidate, surface_cmp);
    let should_promote = match (candidate.as_ref(), selected_best.as_ref()) {
        (Some(candidate), Some(selected_path)) => {
            let selected = GuardrailCandidate::from_match(
                selected_match_for_path(&matches, selected_path),
                &state,
                ctx,
            );
            (surface_has_rescue_signal(candidate) && !surface_has_rescue_signal(&selected))
                || surface_cmp(candidate, &selected).is_gt()
                || candidate.score.total_cmp(&selected.score).is_gt()
        }
        (Some(_), None) => true,
        _ => false,
    };
    let reorder_selected = match (selected_surfaces.first(), selected_best_surface) {
        (Some((lead_index, lead)), Some((best_index, best))) if surface_cmp(best, lead).is_gt() => {
            Some((*lead_index, *best_index))
        }
        _ => None,
    };
    let candidate = candidate.map(GuardrailCandidate::into_match);
    if !should_promote {
        if let Some((lead_index, best_index)) = reorder_selected {
            let promoted_path = matches[best_index].document.path.clone();
            let replaced_path = matches[lead_index].document.path.clone();
            matches.swap(lead_index, best_index);
            ctx.record_repair(
                meta,
                PostSelectionRepairAction::Replaced,
                &promoted_path,
                Some(replaced_path),
            );
        }
        return matches;
    }

    let Some(candidate) = candidate else {
        return matches;
    };
    let is_surface_replacement = |path: &str| {
        is_runtime_companion_surface_guardrail_replacement(&ctx.path_facts(path).shared_path)
    };
    let preserve_selected_build_workflow = preserve_selected_build_workflow(&matches, ctx);
    if (ctx.intent.wants_jobs_listeners_witnesses || ctx.intent.wants_commands_middleware_witnesses)
        && !ctx.intent.wants_entrypoint_build_flow
        && !ctx.intent.wants_runtime_config_artifacts
        && selected_best.is_some()
        && matches
            .iter()
            .any(|entry| is_surface_replacement(&entry.document.path))
    {
        return insert_guardrail_candidate(matches, Some(candidate), ctx, meta, |entry| {
            is_surface_replacement(&entry.document.path)
                && (!preserve_selected_build_workflow
                    || (!surfaces::is_entrypoint_build_workflow_path(&entry.document.path)
                        && !surfaces::is_ci_workflow_path(&entry.document.path)))
        });
    }
    if let Some(selected_path) = selected_best
        && let Some(index) = matches
            .iter()
            .position(|entry| entry.document.path == selected_path)
    {
        let replaced_path = matches[index].document.path.clone();
        matches[index] = candidate;
        ctx.record_repair(
            meta,
            PostSelectionRepairAction::Replaced,
            &matches[index].document.path,
            Some(replaced_path),
        );
        return matches;
    }

    insert_guardrail_candidate(matches, Some(candidate), ctx, meta, |entry| {
        is_surface_replacement(&entry.document.path)
            && (!preserve_selected_build_workflow
                || (!surfaces::is_entrypoint_build_workflow_path(&entry.document.path)
                    && !surfaces::is_ci_workflow_path(&entry.document.path)))
    })
}

pub(in crate::searcher::policy::post_selection) fn apply_runtime_witness_rescue_visibility(
    matches: Vec<HybridRankedEvidence>,
    ctx: &PostSelectionContext<'_>,
    meta: PostSelectionRuleMeta,
) -> Vec<HybridRankedEvidence> {
    let wants_runtime_rescue = ctx.intent.wants_runtime_witnesses
        || ctx.intent.wants_test_witness_recall
        || ctx.intent.wants_entrypoint_build_flow
        || ctx.intent.wants_runtime_config_artifacts;
    if !wants_runtime_rescue {
        return matches;
    }

    let state = selection_guardrail_state(&matches, ctx);
    let wants_specific_runtime_family =
        ctx.intent.wants_jobs_listeners_witnesses || ctx.intent.wants_commands_middleware_witnesses;
    let satisfies_requested_runtime_family = |candidate: &GuardrailCandidate<'_>| {
        let GuardrailCandidate { entry, facts, .. } = candidate;
        let witness_backed = facts.has_path_witness_source
            || facts.specific_witness_path_overlap > 0
            || facts.runtime_subtree_affinity > 0;
        let graph_backed = entry.graph_score > 0.0 || !entry.graph_sources.is_empty();
        let path_family_match = (ctx.intent.wants_jobs_listeners_witnesses
            && facts.is_laravel_job_or_listener)
            || (ctx.intent.wants_commands_middleware_witnesses
                && facts.is_laravel_command_or_middleware);
        path_family_match
            && (witness_backed || graph_backed)
            && !facts.is_ci_workflow
            && !facts.is_repo_metadata
            && !facts.is_generic_runtime_witness_doc
            && !facts.is_frontend_runtime_noise
    };
    let is_rescue_candidate = |candidate: &GuardrailCandidate<'_>| {
        let GuardrailCandidate { entry, facts, .. } = candidate;
        let candidate_surface = matches!(
            facts.class,
            HybridSourceClass::Runtime | HybridSourceClass::Support | HybridSourceClass::Tests
        ) || facts.is_runtime_config_artifact
            || facts.is_entrypoint_runtime
            || facts.is_test_support;
        let witness_backed = facts.has_path_witness_source
            || facts.specific_witness_path_overlap > 0
            || facts.runtime_subtree_affinity > 0;
        let graph_backed_runtime = (ctx.intent.wants_jobs_listeners_witnesses
            || ctx.intent.wants_commands_middleware_witnesses)
            && (entry.graph_score > 0.0 || !entry.graph_sources.is_empty())
            && (facts.has_exact_query_term_match
                || facts.path_overlap > 0
                || facts.is_laravel_job_or_listener
                || facts.is_laravel_command_or_middleware);
        candidate_surface
            && (witness_backed || graph_backed_runtime)
            && !facts.is_ci_workflow
            && !facts.is_repo_metadata
            && !facts.is_generic_runtime_witness_doc
            && !facts.is_frontend_runtime_noise
    };
    let selected = matches
        .iter()
        .map(|entry| GuardrailCandidate::from_match(entry, &state, ctx))
        .collect::<Vec<_>>();
    let has_noise_slot = selected.iter().any(|candidate| {
        candidate.facts.is_ci_workflow
            || candidate.facts.is_repo_metadata
            || candidate.facts.is_generic_runtime_witness_doc
            || candidate.facts.is_frontend_runtime_noise
    });
    // A generic runtime hit cannot satisfy an explicit Laravel family request.
    let has_satisfied_runtime_rescue = if wants_specific_runtime_family {
        selected.iter().any(satisfies_requested_runtime_family)
    } else {
        selected.iter().any(is_rescue_candidate)
    };
    if !has_noise_slot || has_satisfied_runtime_rescue {
        return matches;
    }

    let grouped_candidate = ctx
        .candidate_pool
        .iter()
        .filter(|entry| {
            !matches
                .iter()
                .any(|selected| selected.document == entry.document)
        })
        .map(|entry| GuardrailCandidate::from_match(entry, &state, ctx))
        .filter(is_rescue_candidate)
        .max_by(selection_guardrail_cmp);
    let witness_candidate = ctx
        .witness_hits
        .iter()
        .filter(|hit| {
            !matches
                .iter()
                .any(|selected| selected.document == hit.document)
        })
        .map(|hit| GuardrailCandidate::from_hit(hit, &state, ctx))
        .filter(is_rescue_candidate)
        .max_by(selection_guardrail_cmp);
    let candidate = choose_best_candidate(
        grouped_candidate,
        witness_candidate,
        selection_guardrail_cmp,
    );

    let is_surface_replacement = |path: &str| {
        is_runtime_companion_surface_guardrail_replacement(&ctx.path_facts(path).shared_path)
    };
    let preserve_selected_build_workflow = preserve_selected_build_workflow(&matches, ctx);
    let candidate = candidate.map(GuardrailCandidate::into_match);
    insert_guardrail_candidate(matches, candidate, ctx, meta, |entry| {
        is_surface_replacement(&entry.document.path)
            && (!preserve_selected_build_workflow
                || (!surfaces::is_entrypoint_build_workflow_path(&entry.document.path)
                    && !surfaces::is_ci_workflow_path(&entry.document.path)))
    })
}

pub(in crate::searcher::policy::post_selection) fn apply_mixed_support_visibility(
    mut matches: Vec<HybridRankedEvidence>,
    ctx: &PostSelectionContext<'_>,
    meta: PostSelectionRuleMeta,
) -> Vec<HybridRankedEvidence> {
    if !ctx.intent.wants_test_witness_recall
        || !(ctx.intent.wants_examples || ctx.intent.wants_benchmarks)
    {
        return matches;
    }

    if ctx.intent.wants_examples {
        let state = selection_guardrail_state(&matches, ctx);
        let selected_best = matches
            .iter()
            .filter(|entry| surfaces::is_example_support_path(&entry.document.path))
            .map(|entry| GuardrailCandidate::from_match(entry, &state, ctx))
            .max_by(selection_guardrail_cmp)
            .map(|best| best.entry.document.path.clone());
        let grouped_candidate = ctx
            .candidate_pool
            .iter()
            .filter(|entry| {
                !matches
                    .iter()
                    .any(|selected| selected.document == entry.document)
            })
            .filter(|entry| surfaces::is_example_support_path(&entry.document.path))
            .map(|entry| GuardrailCandidate::from_match(entry, &state, ctx))
            .max_by(selection_guardrail_cmp);
        let witness_candidate = ctx
            .witness_hits
            .iter()
            .filter(|hit| {
                !matches
                    .iter()
                    .any(|selected| selected.document == hit.document)
            })
            .filter(|hit| surfaces::is_example_support_path(&hit.document.path))
            .map(|hit| GuardrailCandidate::from_hit(hit, &state, ctx))
            .max_by(selection_guardrail_cmp);
        let candidate = choose_best_candidate(
            grouped_candidate,
            witness_candidate,
            selection_guardrail_cmp,
        );

        let should_promote = match (candidate.as_ref(), selected_best.as_ref()) {
            (Some(candidate), Some(selected_path)) => candidate
                .score
                .total_cmp(&selection_guardrail_score_for_path(
                    selected_path,
                    &matches,
                    &state,
                    ctx,
                ))
                .is_gt(),
            (Some(_), None) => true,
            _ => false,
        };

        let candidate = candidate.map(GuardrailCandidate::into_match);
        if should_promote {
            matches = if selected_best.is_some() {
                insert_test_support_guardrail_candidate(
                    matches,
                    candidate,
                    ctx,
                    meta,
                    selected_best,
                )
            } else {
                insert_guardrail_candidate(
                    matches,
                    candidate,
                    ctx,
                    meta,
                    is_example_support_guardrail_replacement,
                )
            };
        }
    }

    if ctx.intent.wants_benchmarks && !matches.iter().any(is_bench_support_document) {
        let state = selection_guardrail_state(&matches, ctx);
        let grouped_candidate = ctx
            .candidate_pool
            .iter()
            .filter(|entry| {
                !matches
                    .iter()
                    .any(|selected| selected.document == entry.document)
            })
            .filter(|entry| is_bench_support_candidate_path(&entry.document.path))
            .map(|entry| GuardrailCandidate::from_match(entry, &state, ctx))
            .max_by(selection_guardrail_cmp);
        let witness_candidate = ctx
            .witness_hits
            .iter()
            .filter(|hit| {
                !matches
                    .iter()
                    .any(|selected| selected.document == hit.document)
            })
            .filter(|hit| is_bench_support_candidate_path(&hit.document.path))
            .map(|hit| GuardrailCandidate::from_hit(hit, &state, ctx))
            .max_by(selection_guardrail_cmp);
        let candidate = choose_best_candidate(
            grouped_candidate,
            witness_candidate,
            selection_guardrail_cmp,
        );

        matches = insert_guardrail_candidate(
            matches,
            candidate.map(GuardrailCandidate::into_match),
            ctx,
            meta,
            is_plain_test_support_document,
        );
    }

    if !matches.iter().any(is_plain_test_support_document) {
        let state = selection_guardrail_state(&matches, ctx);
        let grouped_candidate = ctx
            .candidate_pool
            .iter()
            .filter(|entry| {
                !matches
                    .iter()
                    .any(|selected| selected.document == entry.document)
            })
            .filter(|entry| ctx.is_plain_test_support(&entry.document.path))
            .map(|entry| GuardrailCandidate::from_match(entry, &state, ctx))
            .max_by(selection_guardrail_cmp);
        let witness_candidate = ctx
            .witness_hits
            .iter()
            .filter(|hit| {
                !matches
                    .iter()
                    .any(|selected| selected.document == hit.document)
            })
            .filter(|hit| ctx.is_plain_test_support(&hit.document.path))
            .map(|hit| GuardrailCandidate::from_hit(hit, &state, ctx))
            .max_by(selection_guardrail_cmp);
        let candidate = choose_best_candidate(
            grouped_candidate,
            witness_candidate,
            selection_guardrail_cmp,
        );

        matches = insert_guardrail_candidate(
            matches,
            candidate.map(GuardrailCandidate::into_match),
            ctx,
            meta,
            is_bench_or_benchmark_support_document,
        );
    }

    matches
}

pub(in crate::searcher::policy::post_selection) fn apply_runtime_companion_test_visibility(
    matches: Vec<HybridRankedEvidence>,
    ctx: &PostSelectionContext<'_>,
    meta: PostSelectionRuleMeta,
) -> Vec<HybridRankedEvidence> {
    let wants_runtime_companion_tests = ctx.intent.wants_test_witness_recall
        || ctx.intent.wants_entrypoint_build_flow
        || ctx.intent.wants_runtime_config_artifacts;
    if !wants_runtime_companion_tests {
        return matches;
    }

    let has_cli_specific_witness_candidate = {
        let state = selection_guardrail_state(&matches, ctx);
        let specific_witness_overlap = |entry: &HybridRankedEvidence| {
            let candidate = GuardrailCandidate::from_match(entry, &state, ctx);
            candidate.facts.specific_witness_path_overlap > 0
        };
        let specific_witness_hit_overlap = |hit: &HybridChannelHit| {
            let candidate = GuardrailCandidate::from_hit(hit, &state, ctx);
            candidate.facts.specific_witness_path_overlap > 0
        };
        let has_cli_query = query_mentions_cli_command(ctx.query_text)
            && !ctx
                .selection_query_context
                .specific_witness_terms
                .is_empty();

        has_cli_query
            && (matches.iter().any(|entry| {
                ctx.is_cli_test_support(&entry.document.path) && specific_witness_overlap(entry)
            }) || ctx.witness_hits.iter().any(|hit| {
                ctx.is_cli_test_support(&hit.document.path) && specific_witness_hit_overlap(hit)
            }))
    };

    // Leave a specific CLI test to the CLI guardrail, even if it appears only in witness hits.
    if has_cli_specific_witness_candidate {
        return matches;
    }

    let prefer_runtime_adjacent_python =
        ctx.intent.wants_test_witness_recall && !ctx.intent.wants_entrypoint_build_flow;
    let prefer_non_scripts_plain_tests = !ctx.intent.wants_scripts_ops_witnesses;
    let state = selection_guardrail_state(&matches, ctx);
    let selected_best = matches
        .iter()
        .filter(|entry| {
            ctx.is_plain_test_support(&entry.document.path)
                && (!prefer_runtime_adjacent_python
                    || surfaces::is_runtime_adjacent_python_test_path(&entry.document.path))
                && (!prefer_non_scripts_plain_tests
                    || !surfaces::is_scripts_ops_path(&entry.document.path))
        })
        .map(|entry| GuardrailCandidate::from_match(entry, &state, ctx))
        .max_by(selection_guardrail_cmp)
        .map(|best| best.entry.document.path.clone());
    let selected_best = selected_best.or_else(|| {
        matches
            .iter()
            .filter(|entry| {
                ctx.is_plain_test_support(&entry.document.path)
                    && (!prefer_non_scripts_plain_tests
                        || !surfaces::is_scripts_ops_path(&entry.document.path))
            })
            .map(|entry| GuardrailCandidate::from_match(entry, &state, ctx))
            .max_by(selection_guardrail_cmp)
            .map(|best| best.entry.document.path.clone())
    });

    let benchmark_candidate =
        if ctx.intent.wants_benchmarks && !matches.iter().any(is_bench_support_document) {
            let grouped_candidate = ctx
                .candidate_pool
                .iter()
                .filter(|entry| {
                    !matches
                        .iter()
                        .any(|selected| selected.document == entry.document)
                })
                .filter(|entry| is_bench_support_candidate_path(&entry.document.path))
                .map(|entry| GuardrailCandidate::from_match(entry, &state, ctx))
                .max_by(selection_guardrail_cmp);
            let witness_candidate = ctx
                .witness_hits
                .iter()
                .filter(|hit| {
                    !matches
                        .iter()
                        .any(|selected| selected.document == hit.document)
                })
                .filter(|hit| is_bench_support_candidate_path(&hit.document.path))
                .map(|hit| GuardrailCandidate::from_hit(hit, &state, ctx))
                .max_by(selection_guardrail_cmp);
            choose_best_candidate(
                grouped_candidate,
                witness_candidate,
                selection_guardrail_cmp,
            )
        } else {
            None
        };

    let grouped_candidate = ctx
        .candidate_pool
        .iter()
        .filter(|entry| {
            !matches
                .iter()
                .any(|selected| selected.document == entry.document)
        })
        .filter(|entry| {
            ctx.is_plain_test_support(&entry.document.path)
                && (!prefer_runtime_adjacent_python
                    || surfaces::is_runtime_adjacent_python_test_path(&entry.document.path))
                && (!prefer_non_scripts_plain_tests
                    || !surfaces::is_scripts_ops_path(&entry.document.path))
        })
        .map(|entry| GuardrailCandidate::from_match(entry, &state, ctx))
        .max_by(selection_guardrail_cmp);
    let witness_candidate = ctx
        .witness_hits
        .iter()
        .filter(|hit| {
            !matches
                .iter()
                .any(|selected| selected.document == hit.document)
        })
        .filter(|hit| {
            ctx.is_plain_test_support(&hit.document.path)
                && (!prefer_runtime_adjacent_python
                    || surfaces::is_runtime_adjacent_python_test_path(&hit.document.path))
                && (!prefer_non_scripts_plain_tests
                    || !surfaces::is_scripts_ops_path(&hit.document.path))
        })
        .map(|hit| GuardrailCandidate::from_hit(hit, &state, ctx))
        .max_by(selection_guardrail_cmp);
    let candidate = benchmark_candidate
        .or_else(|| {
            choose_best_candidate(
                grouped_candidate,
                witness_candidate,
                selection_guardrail_cmp,
            )
        })
        .or_else(|| {
            let grouped_candidate = ctx
                .candidate_pool
                .iter()
                .filter(|entry| {
                    !matches
                        .iter()
                        .any(|selected| selected.document == entry.document)
                })
                .filter(|entry| ctx.is_plain_test_support(&entry.document.path))
                .map(|entry| GuardrailCandidate::from_match(entry, &state, ctx))
                .max_by(selection_guardrail_cmp);
            let witness_candidate = ctx
                .witness_hits
                .iter()
                .filter(|hit| {
                    !matches
                        .iter()
                        .any(|selected| selected.document == hit.document)
                })
                .filter(|hit| ctx.is_plain_test_support(&hit.document.path))
                .map(|hit| GuardrailCandidate::from_hit(hit, &state, ctx))
                .max_by(selection_guardrail_cmp);
            choose_best_candidate(
                grouped_candidate,
                witness_candidate,
                selection_guardrail_cmp,
            )
        });
    let selected_best_is_benchmark_test = selected_best
        .as_deref()
        .is_some_and(is_benchmark_test_support_path);
    let candidate_is_benchmark_test = candidate
        .as_ref()
        .is_some_and(|best| is_benchmark_test_support_path(&best.entry.document.path));

    let should_promote = match (candidate.as_ref(), selected_best.as_ref()) {
        (Some(_), Some(_))
            if ctx.intent.wants_benchmarks
                && selected_best_is_benchmark_test
                && !candidate_is_benchmark_test =>
        {
            false
        }
        (Some(candidate), Some(selected_path)) => {
            let selected = GuardrailCandidate::from_match(
                selected_match_for_path(&matches, selected_path),
                &state,
                ctx,
            );
            selection_guardrail_cmp(candidate, &selected)
                .then_with(|| candidate.score.total_cmp(&selected.score))
                .is_gt()
        }
        (Some(_), None) => true,
        _ => false,
    };

    let candidate = candidate.map(GuardrailCandidate::into_match);
    if should_promote {
        if ctx.intent.wants_entrypoint_build_flow
            && ctx.intent.wants_test_witness_recall
            && selected_best.is_none()
        {
            insert_guardrail_candidate(matches, candidate, ctx, meta, |entry| {
                is_test_support_guardrail_replacement(entry)
                    && !surfaces::is_entrypoint_runtime_path(&entry.document.path)
            })
        } else {
            insert_test_support_guardrail_candidate(matches, candidate, ctx, meta, selected_best)
        }
    } else {
        matches
    }
}

pub(in crate::searcher::policy::post_selection) fn apply_runtime_companion_test_ordering(
    mut matches: Vec<HybridRankedEvidence>,
    ctx: &PostSelectionContext<'_>,
    _meta: PostSelectionRuleMeta,
) -> Vec<HybridRankedEvidence> {
    let wants_runtime_companion_tests = ctx.intent.wants_test_witness_recall
        || ctx.intent.wants_entrypoint_build_flow
        || ctx.intent.wants_runtime_config_artifacts;
    if !wants_runtime_companion_tests {
        return matches;
    }

    let test_indices = matches
        .iter()
        .enumerate()
        .filter(|(_, entry)| ctx.is_plain_test_support(&entry.document.path))
        .map(|(index, _)| index)
        .collect::<Vec<_>>();
    if test_indices.len() < 2 {
        return matches;
    }

    let state = selection_guardrail_state(&matches, ctx);
    let mut ordered_tests = test_indices
        .iter()
        .map(|index| GuardrailCandidate::from_match(&matches[*index], &state, ctx))
        .collect::<Vec<_>>();
    ordered_tests.sort_by(|left, right| {
        selection_guardrail_cmp(right, left)
            .then_with(|| left.entry.document.path.cmp(&right.entry.document.path))
    });
    let ordered_tests = ordered_tests
        .into_iter()
        .map(GuardrailCandidate::into_match)
        .collect::<Vec<_>>();

    for (slot_index, ordered_entry) in test_indices.into_iter().zip(ordered_tests) {
        matches[slot_index] = ordered_entry;
    }

    matches
}
