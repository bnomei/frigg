//! CLI post-selection guardrails for entrypoint and CLI-specific test visibility.

use super::*;

pub(in crate::searcher::policy::post_selection) fn apply_cli_specific_test_visibility(
    matches: Vec<HybridRankedEvidence>,
    ctx: &PostSelectionContext<'_>,
    meta: PostSelectionRuleMeta,
) -> Vec<HybridRankedEvidence> {
    let wants_cli_specific_test = query_mentions_cli_command(ctx.query_text)
        && !ctx
            .selection_query_context
            .specific_witness_terms
            .is_empty()
        && (ctx.intent.wants_entrypoint_build_flow || ctx.intent.wants_test_witness_recall);
    if !wants_cli_specific_test {
        return matches;
    }

    let state = selection_guardrail_state(&matches, ctx);
    let has_specific_overlap =
        |entry: &GuardrailCandidate<'_>| entry.facts.specific_witness_path_overlap > 0;

    let selected_best = matches
        .iter()
        .filter(|entry| surfaces::is_cli_test_support_path(&entry.document.path))
        .map(|entry| GuardrailCandidate::from_match(entry, &state, ctx))
        .filter(has_specific_overlap)
        .max_by(cli_specific_test_guardrail_cmp)
        .map(|best| best.entry.document.path.clone());
    let grouped_candidate = ctx
        .candidate_pool
        .iter()
        .filter(|entry| {
            !matches
                .iter()
                .any(|selected| selected.document == entry.document)
        })
        .filter(|entry| surfaces::is_cli_test_support_path(&entry.document.path))
        .map(|entry| GuardrailCandidate::from_match(entry, &state, ctx))
        .filter(has_specific_overlap)
        .max_by(cli_specific_test_guardrail_cmp);
    let witness_candidate = ctx
        .witness_hits
        .iter()
        .filter(|hit| {
            !matches
                .iter()
                .any(|selected| selected.document == hit.document)
        })
        .filter(|hit| surfaces::is_cli_test_support_path(&hit.document.path))
        .map(|hit| GuardrailCandidate::from_hit(hit, &state, ctx))
        .filter(has_specific_overlap)
        .max_by(cli_specific_test_guardrail_cmp);
    let candidate = choose_best_candidate(
        grouped_candidate,
        witness_candidate,
        cli_specific_test_guardrail_cmp,
    );

    let should_promote = match (candidate.as_ref(), selected_best.as_ref()) {
        (Some(candidate), Some(selected_path)) => {
            let selected = GuardrailCandidate::from_match(
                selected_match_for_path(&matches, selected_path),
                &state,
                ctx,
            );

            candidate
                .facts
                .specific_witness_path_overlap
                .cmp(&selected.facts.specific_witness_path_overlap)
                .then_with(|| selection_guardrail_cmp(candidate, &selected))
                .then_with(|| candidate.score().total_cmp(&selected.score()))
                .is_gt()
        }
        (Some(_), None) => true,
        _ => false,
    };

    if should_promote {
        insert_guardrail_candidate(
            matches,
            candidate.map(GuardrailCandidate::into_match),
            ctx,
            meta,
            is_test_support_guardrail_replacement,
        )
    } else {
        matches
    }
}

pub(in crate::searcher::policy::post_selection) fn apply_cli_entrypoint_visibility(
    matches: Vec<HybridRankedEvidence>,
    ctx: &PostSelectionContext<'_>,
    meta: PostSelectionRuleMeta,
) -> Vec<HybridRankedEvidence> {
    if !ctx.intent.wants_entrypoint_build_flow || !query_mentions_cli_command(ctx.query_text) {
        return matches;
    }

    let state = selection_guardrail_state(&matches, ctx);
    let selected_best = matches
        .iter()
        .filter(|entry| surfaces::is_cli_command_entrypoint_path(&entry.document.path))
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
        .filter(|entry| surfaces::is_cli_command_entrypoint_path(&entry.document.path))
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
        .filter(|hit| surfaces::is_cli_command_entrypoint_path(&hit.document.path))
        .map(|hit| GuardrailCandidate::from_hit(hit, &state, ctx))
        .max_by(selection_guardrail_cmp);
    let candidate = choose_best_candidate(
        grouped_candidate,
        witness_candidate,
        selection_guardrail_cmp,
    );

    let should_promote = match (candidate.as_ref(), selected_best.as_ref()) {
        (Some(candidate), Some(selected_path)) => {
            let selected = GuardrailCandidate::from_match(
                selected_match_for_path(&matches, selected_path),
                &state,
                ctx,
            );
            candidate
                .score()
                .total_cmp(&selected.score())
                .then_with(|| selection_guardrail_cmp(candidate, &selected))
                .is_gt()
        }
        (Some(_), None) => true,
        _ => false,
    };

    if should_promote {
        insert_guardrail_candidate(
            matches,
            candidate.map(GuardrailCandidate::into_match),
            ctx,
            meta,
            is_cli_entrypoint_guardrail_replacement,
        )
    } else {
        matches
    }
}
