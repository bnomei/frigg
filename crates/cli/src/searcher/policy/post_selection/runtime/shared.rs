//! Shared post-selection helpers for path classification and guardrail comparison.

use super::*;

pub(super) fn selected_match_for_path<'a>(
    matches: &'a [HybridRankedEvidence],
    path: &str,
) -> &'a HybridRankedEvidence {
    matches
        .iter()
        .find(|entry| entry.document.path == path)
        .expect("selected evidence path should exist in matches")
}

pub(super) fn preserve_selected_build_workflow(
    matches: &[HybridRankedEvidence],
    ctx: &PostSelectionContext<'_>,
) -> bool {
    ctx.intent.wants_entrypoint_build_flow
        && matches.iter().any(|entry| {
            surfaces::is_entrypoint_build_workflow_path(&entry.document.path)
                || surfaces::is_ci_workflow_path(&entry.document.path)
        })
}

pub(super) fn runtime_config_artifact_guardrail_cmp(
    left: &str,
    right: &str,
    prefer_repo_root: bool,
) -> Ordering {
    let left_is_root_scoped = is_root_scoped_runtime_config_path(left);
    let right_is_root_scoped = is_root_scoped_runtime_config_path(right);
    let left_depth = left.trim_start_matches("./").split('/').count();
    let right_depth = right.trim_start_matches("./").split('/').count();

    (if prefer_repo_root {
        left_is_root_scoped.cmp(&right_is_root_scoped)
    } else {
        Ordering::Equal
    })
    .then_with(|| right_depth.cmp(&left_depth))
}

pub(super) fn query_mentions_cli_command(query_text: &str) -> bool {
    hybrid_query_mentions_cli_command(query_text)
}

pub(super) fn cli_specific_test_guardrail_cmp(
    left: &GuardrailCandidate<'_>,
    right: &GuardrailCandidate<'_>,
) -> Ordering {
    left.facts
        .specific_witness_path_overlap
        .cmp(&right.facts.specific_witness_path_overlap)
        .then_with(|| {
            left.facts
                .has_exact_query_term_match
                .cmp(&right.facts.has_exact_query_term_match)
        })
        .then_with(|| selection_guardrail_cmp(left, right))
}

pub(super) fn runtime_companion_surface_supports_query(
    facts: &SelectionFacts,
    query_wants_android_ui_surface: bool,
) -> bool {
    query_wants_android_ui_surface
        || facts.specific_witness_path_overlap > 0
        || (facts.runtime_subtree_affinity > 0
            && matches!(
                facts.class,
                HybridSourceClass::Runtime | HybridSourceClass::Support | HybridSourceClass::Tests
            ))
        || (facts.has_path_witness_source && facts.path_overlap > 0)
}

/// How many other support surfaces of the query share a workspace with a path. Counted once for a
/// match list, because picking the best candidate asks about the same paths in every comparison.
pub(super) struct RuntimeClusterSupport<'a> {
    support_paths: FxHashSet<&'a str>,
    count_by_workspace: FxHashMap<String, usize>,
}

impl<'a> RuntimeClusterSupport<'a> {
    pub(super) fn new(
        matches: &'a [HybridRankedEvidence],
        ctx: &'a PostSelectionContext<'_>,
    ) -> Self {
        let shared_intent = SharedIntentFacts::from_intent(ctx.intent);
        let mut support_paths = FxHashSet::default();
        let mut count_by_workspace = FxHashMap::default();
        let paths = matches
            .iter()
            .chain(ctx.candidate_pool)
            .map(|entry| entry.document.path.as_str())
            .chain(
                ctx.witness_hits
                    .iter()
                    .map(|hit| hit.document.path.as_str()),
            );
        for path in paths {
            if support_paths.contains(path) {
                continue;
            }

            let path_facts = ctx.path_facts(path);
            let facts = &path_facts.shared_path;
            let support_surface = matches!(
                facts.class,
                HybridSourceClass::Runtime | HybridSourceClass::Support | HybridSourceClass::Tests
            ) || facts.is_runtime_config_artifact
                || facts.is_entrypoint_runtime
                || facts.is_test_support;
            if !support_surface
                || facts.is_ci_workflow
                || facts.is_repo_metadata
                || facts.is_generic_runtime_witness_doc
                || facts.effective_frontend_runtime_noise(&shared_intent)
            {
                continue;
            }

            if let Some(workspace) = path_facts.workspace() {
                support_paths.insert(path);
                *count_by_workspace.entry(workspace.to_owned()).or_insert(0) += 1;
            }
        }

        Self {
            support_paths,
            count_by_workspace,
        }
    }

    fn of(&self, path: &str, ctx: &PostSelectionContext<'_>) -> usize {
        let path_facts = ctx.path_facts(path);
        let in_workspace = path_facts
            .workspace()
            .and_then(|workspace| self.count_by_workspace.get(workspace))
            .copied()
            .unwrap_or(0);
        in_workspace - usize::from(self.support_paths.contains(path))
    }
}

pub(super) fn runtime_companion_surface_guardrail_cmp(
    left: &GuardrailCandidate<'_>,
    right: &GuardrailCandidate<'_>,
    cluster_support: &RuntimeClusterSupport<'_>,
    ctx: &PostSelectionContext<'_>,
) -> Ordering {
    let left_cluster_support = cluster_support.of(&left.entry.document.path, ctx);
    let right_cluster_support = cluster_support.of(&right.entry.document.path, ctx);

    left_cluster_support
        .cmp(&right_cluster_support)
        .then_with(|| {
            left.facts
                .specific_witness_path_overlap
                .cmp(&right.facts.specific_witness_path_overlap)
        })
        .then_with(|| {
            left.facts
                .runtime_subtree_affinity
                .cmp(&right.facts.runtime_subtree_affinity)
        })
        .then_with(|| selection_guardrail_cmp(left, right))
}

pub(super) fn is_runtime_config_ordering_candidate_path(path: &str) -> bool {
    surfaces::is_package_surface_path(path)
        || surfaces::is_workspace_config_surface_path(path)
        || surfaces::is_build_config_surface_path(path)
        || is_specific_runtime_config_surface_path(path)
}

pub(super) fn runtime_config_ordering_cmp(
    left: &GuardrailCandidate<'_>,
    right: &GuardrailCandidate<'_>,
) -> Ordering {
    let left_facts = &left.facts;
    let right_facts = &right.facts;
    let prefer_python_workspace_config =
        left_facts.wants_python_workspace_config && !left_facts.wants_rust_workspace_config;
    let prefer_rust_workspace_config =
        left_facts.wants_rust_workspace_config && !left_facts.wants_python_workspace_config;

    (if prefer_rust_workspace_config {
        left_facts
            .is_rust_workspace_config
            .cmp(&right_facts.is_rust_workspace_config)
    } else {
        Ordering::Equal
    })
    .then_with(|| {
        if prefer_python_workspace_config {
            left_facts
                .is_python_runtime_config
                .cmp(&right_facts.is_python_runtime_config)
        } else {
            Ordering::Equal
        }
    })
    .then_with(|| {
        right_facts
            .is_frontend_runtime_noise
            .cmp(&left_facts.is_frontend_runtime_noise)
    })
    .then_with(|| {
        left_facts
            .specific_witness_path_overlap
            .cmp(&right_facts.specific_witness_path_overlap)
    })
    .then_with(|| {
        left_facts
            .runtime_subtree_affinity
            .cmp(&right_facts.runtime_subtree_affinity)
    })
    .then_with(|| {
        runtime_config_surface_guardrail_priority_for_path(&left.entry.document.path).cmp(
            &runtime_config_surface_guardrail_priority_for_path(&right.entry.document.path),
        )
    })
    .then_with(|| {
        left_facts
            .is_repo_root_runtime_config_artifact
            .cmp(&right_facts.is_repo_root_runtime_config_artifact)
    })
    .then_with(|| selection_guardrail_cmp(left, right))
    .then_with(|| left_facts.path_overlap.cmp(&right_facts.path_overlap))
    .then_with(|| {
        left_facts
            .has_exact_query_term_match
            .cmp(&right_facts.has_exact_query_term_match)
    })
}
