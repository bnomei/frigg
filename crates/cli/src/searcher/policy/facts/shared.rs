//! Shared intent, query overlap, path classification, and incremental selection coverage.

use std::collections::BTreeMap;
use std::path::Path;

use crate::domain::FrameworkHint;
use crate::languages::SymbolLanguage;

use super::super::super::intent::HybridRankingIntent;
use super::super::super::laravel::{LaravelUiSurfaceClass, laravel_ui_surface_class};
use super::super::super::query_terms::{
    hybrid_canonical_match_multiplier, hybrid_excerpt_has_build_flow_anchor,
    hybrid_excerpt_has_exact_identifier_anchor, hybrid_excerpt_has_test_double_anchor,
    hybrid_identifier_tokens, hybrid_overlap_count, hybrid_query_exact_terms,
    hybrid_query_has_kotlin_android_ui_terms, hybrid_query_mentions_cli_command,
    hybrid_query_overlap_terms, hybrid_specific_witness_query_terms,
    path_has_exact_query_term_match,
};
use super::super::super::surfaces::{
    HybridSourceClass, has_generic_runtime_anchor_stem, hybrid_source_class, is_bench_support_path,
    is_ci_workflow_path, is_cli_command_entrypoint_path, is_cli_test_support_path,
    is_entrypoint_build_workflow_path, is_entrypoint_reference_doc_path,
    is_entrypoint_runtime_path, is_example_support_path, is_frontend_runtime_noise_path,
    is_generic_runtime_witness_doc_path, is_kotlin_android_ui_runtime_surface_path,
    is_loose_python_test_module_path, is_navigation_reference_doc_path, is_navigation_runtime_path,
    is_non_code_test_doc_path, is_non_prefix_python_test_module_path,
    is_python_entrypoint_runtime_path, is_python_runtime_config_path, is_python_test_witness_path,
    is_repo_metadata_path, is_root_scoped_runtime_config_path,
    is_runtime_adjacent_python_test_path, is_runtime_anchor_test_support_path,
    is_runtime_config_artifact_path, is_rust_workspace_config_path, is_scripts_ops_path,
    is_test_harness_path, is_test_support_path, is_typescript_runtime_module_index_path,
};
use super::super::super::{
    is_laravel_blade_component_path, is_laravel_bootstrap_entrypoint_path,
    is_laravel_command_or_middleware_path, is_laravel_core_provider_path,
    is_laravel_form_action_blade_path, is_laravel_job_or_listener_path,
    is_laravel_layout_blade_view_path, is_laravel_livewire_component_path,
    is_laravel_livewire_view_path, is_laravel_nested_blade_component_path,
    is_laravel_non_livewire_blade_view_path, is_laravel_provider_path, is_laravel_route_path,
    is_laravel_view_component_class_path,
};

/// Query-wide witness preferences, including implicit companion goals for entrypoint
/// and runtime-config searches that do not explicitly request tests.
#[derive(Debug, Clone, Copy)]
pub(crate) struct SharedIntentFacts {
    pub(crate) wants_docs: bool,
    pub(crate) wants_readme: bool,
    pub(crate) wants_onboarding: bool,
    pub(crate) wants_contracts: bool,
    pub(crate) wants_error_taxonomy: bool,
    pub(crate) wants_tool_contracts: bool,
    pub(crate) wants_mcp_runtime_surface: bool,
    pub(crate) wants_examples: bool,
    pub(crate) wants_benchmarks: bool,
    pub(crate) wants_tests: bool,
    pub(crate) wants_fixtures: bool,
    pub(crate) wants_runtime: bool,
    pub(crate) wants_runtime_witnesses: bool,
    pub(crate) wants_runtime_config_artifacts: bool,
    pub(crate) wants_entrypoint_build_flow: bool,
    pub(crate) wants_navigation_fallbacks: bool,
    pub(crate) wants_laravel_ui_witnesses: bool,
    pub(crate) wants_laravel_form_action_witnesses: bool,
    pub(crate) wants_livewire_view_witnesses: bool,
    pub(crate) wants_laravel_layout_witnesses: bool,
    pub(crate) wants_blade_component_witnesses: bool,
    pub(crate) wants_commands_middleware_witnesses: bool,
    pub(crate) wants_jobs_listeners_witnesses: bool,
    pub(crate) wants_ci_workflow_witnesses: bool,
    pub(crate) wants_scripts_ops_witnesses: bool,
    pub(crate) wants_test_witness_recall: bool,
    pub(crate) wants_example_or_bench_witnesses: bool,
    pub(crate) penalize_generic_runtime_docs: bool,
    pub(crate) wants_python_witnesses: bool,
    pub(crate) wants_rust_workspace_config: bool,
    pub(crate) wants_python_workspace_config: bool,
    pub(crate) wants_runtime_companion_tests: bool,
    pub(crate) prefer_runtime_anchor_tests: bool,
    pub(crate) wants_language_locality_bias: bool,
}

impl SharedIntentFacts {
    pub(crate) fn from_intent(intent: &HybridRankingIntent) -> Self {
        let wants_example_or_bench_witnesses = intent.wants_example_or_bench_witnesses();
        let penalize_generic_runtime_docs = intent.penalizes_generic_runtime_docs();
        let wants_python_witnesses = intent.has_framework_hint(FrameworkHint::Python);
        let wants_rust_workspace_config = intent.has_framework_hint(FrameworkHint::Rust);
        let wants_python_workspace_config = wants_python_witnesses;
        let wants_runtime_companion_tests = intent.wants_test_witness_recall
            || intent.wants_entrypoint_build_flow
            || intent.wants_runtime_config_artifacts;
        let prefer_runtime_anchor_tests =
            wants_runtime_companion_tests && !intent.wants_test_witness_recall;
        let wants_language_locality_bias = intent.wants_language_locality_bias();

        Self {
            wants_docs: intent.wants_docs,
            wants_readme: intent.wants_readme,
            wants_onboarding: intent.wants_onboarding,
            wants_contracts: intent.wants_contracts,
            wants_error_taxonomy: intent.wants_error_taxonomy,
            wants_tool_contracts: intent.wants_tool_contracts,
            wants_mcp_runtime_surface: intent.wants_mcp_runtime_surface,
            wants_examples: intent.wants_examples,
            wants_benchmarks: intent.wants_benchmarks,
            wants_tests: intent.wants_tests,
            wants_fixtures: intent.wants_fixtures,
            wants_runtime: intent.wants_runtime,
            wants_runtime_witnesses: intent.wants_runtime_witnesses,
            wants_runtime_config_artifacts: intent.wants_runtime_config_artifacts,
            wants_entrypoint_build_flow: intent.wants_entrypoint_build_flow,
            wants_navigation_fallbacks: intent.wants_navigation_fallbacks,
            wants_laravel_ui_witnesses: intent.wants_laravel_ui_witnesses,
            wants_laravel_form_action_witnesses: intent.wants_laravel_form_action_witnesses,
            wants_livewire_view_witnesses: intent.wants_livewire_view_witnesses,
            wants_laravel_layout_witnesses: intent.wants_laravel_layout_witnesses,
            wants_blade_component_witnesses: intent.wants_blade_component_witnesses,
            wants_commands_middleware_witnesses: intent.wants_commands_middleware_witnesses,
            wants_jobs_listeners_witnesses: intent.wants_jobs_listeners_witnesses,
            wants_ci_workflow_witnesses: intent.wants_ci_workflow_witnesses,
            wants_scripts_ops_witnesses: intent.wants_scripts_ops_witnesses,
            wants_test_witness_recall: intent.wants_test_witness_recall,
            wants_example_or_bench_witnesses,
            penalize_generic_runtime_docs,
            wants_python_witnesses,
            wants_rust_workspace_config,
            wants_python_workspace_config,
            wants_runtime_companion_tests,
            prefer_runtime_anchor_tests,
            wants_language_locality_bias,
        }
    }
}

#[derive(Debug, Clone)]
/// Normalized query terms and overlap helpers shared across policy stages.
pub(crate) struct PolicyQueryContext {
    pub(crate) exact_terms: Vec<String>,
    pub(crate) query_overlap_terms: Vec<String>,
    pub(crate) specific_witness_terms: Vec<String>,
    pub(crate) blade_component_specific_terms: Vec<String>,
    pub(crate) query_mentions_cli: bool,
    pub(crate) query_has_identifier_anchor: bool,
    pub(crate) query_has_specific_blade_anchors: bool,
    pub(crate) wants_kotlin_android_ui_witnesses: bool,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct SharedPathQueryMatch {
    pub(crate) path_overlap: usize,
    pub(crate) specific_witness_path_overlap: usize,
    pub(crate) has_exact_query_term_match: bool,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct SharedExcerptQueryMatch {
    pub(crate) excerpt_overlap: usize,
    pub(crate) excerpt_has_exact_identifier_anchor: bool,
    pub(crate) excerpt_has_build_flow_anchor: bool,
    pub(crate) excerpt_has_test_double_anchor: bool,
}

impl PolicyQueryContext {
    pub(crate) fn new(intent: &HybridRankingIntent, query_text: &str) -> Self {
        let shared_intent = SharedIntentFacts::from_intent(intent);
        let exact_terms = hybrid_query_exact_terms(query_text);
        let query_overlap_terms = hybrid_query_overlap_terms(query_text);
        let specific_witness_terms = hybrid_specific_witness_query_terms(query_text);
        // Only the Laravel UI rules read these, and looking for them splits every path into words.
        let blade_component_specific_terms = if shared_intent.wants_laravel_ui_witnesses {
            blade_component_specific_query_terms(query_text)
        } else {
            Vec::new()
        };
        let query_mentions_cli = hybrid_query_mentions_cli_command(query_text);
        let query_has_identifier_anchor = query_overlap_terms.len() > exact_terms.len();
        let query_has_specific_blade_anchors =
            shared_intent.wants_laravel_ui_witnesses && !specific_witness_terms.is_empty();

        Self {
            exact_terms,
            query_overlap_terms,
            specific_witness_terms,
            blade_component_specific_terms,
            query_mentions_cli,
            query_has_identifier_anchor,
            query_has_specific_blade_anchors,
            wants_kotlin_android_ui_witnesses: hybrid_query_has_kotlin_android_ui_terms(query_text),
        }
    }

    pub(crate) fn from_query_text(query_text: &str) -> Self {
        let intent = HybridRankingIntent::from_query(query_text);
        Self::new(&intent, query_text)
    }

    pub(crate) fn has_exact_terms(&self) -> bool {
        !self.exact_terms.is_empty()
    }

    pub(crate) fn has_specific_witness_terms(&self) -> bool {
        !self.specific_witness_terms.is_empty()
    }

    pub(crate) fn match_excerpt(
        &self,
        excerpt: &str,
        intent: &SharedIntentFacts,
    ) -> SharedExcerptQueryMatch {
        SharedExcerptQueryMatch {
            excerpt_overlap: if self.query_has_identifier_anchor
                && (intent.wants_runtime_witnesses || intent.wants_entrypoint_build_flow)
            {
                hybrid_overlap_count(hybrid_identifier_tokens(excerpt), &self.query_overlap_terms)
            } else {
                0
            },
            excerpt_has_exact_identifier_anchor: self.has_exact_terms()
                && hybrid_excerpt_has_exact_identifier_anchor(excerpt, &self.exact_terms.join(" ")),
            excerpt_has_build_flow_anchor: intent.wants_entrypoint_build_flow
                && hybrid_excerpt_has_build_flow_anchor(excerpt, &self.query_overlap_terms),
            excerpt_has_test_double_anchor: intent.wants_entrypoint_build_flow
                && hybrid_excerpt_has_test_double_anchor(excerpt),
        }
    }

    pub(crate) fn match_projection_path(
        &self,
        path: &str,
        path_terms: impl IntoIterator<Item = impl AsRef<str>> + Clone,
    ) -> SharedPathQueryMatch {
        SharedPathQueryMatch {
            path_overlap: hybrid_overlap_count(path_terms.clone(), &self.query_overlap_terms),
            specific_witness_path_overlap: hybrid_overlap_count(
                path_terms,
                &self.specific_witness_terms,
            ),
            has_exact_query_term_match: path_has_exact_query_term_match(path, &self.exact_terms),
        }
    }

    pub(crate) fn blade_specific_path_overlap(&self, path: &str) -> usize {
        blade_component_specific_path_overlap_count(path, &self.blade_component_specific_terms)
    }

    pub(crate) fn canonical_match_multiplier(&self, path: &str) -> f32 {
        hybrid_canonical_match_multiplier(path, &self.exact_terms)
    }
}

/// Query-independent file classification that a stored projection can reuse across searches.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SharedPathFacts {
    pub(crate) class: HybridSourceClass,
    pub(crate) language: Option<SymbolLanguage>,
    pub(crate) path_depth: usize,
    pub(crate) is_root_readme: bool,
    pub(crate) is_entrypoint_runtime: bool,
    pub(crate) is_cli_command_entrypoint: bool,
    pub(crate) is_entrypoint_build_workflow: bool,
    pub(crate) is_navigation_runtime: bool,
    pub(crate) is_navigation_reference_doc: bool,
    pub(crate) is_ci_workflow: bool,
    pub(crate) is_typescript_runtime_module_index: bool,
    pub(crate) is_runtime_config_artifact: bool,
    pub(crate) is_repo_root_runtime_config_artifact: bool,
    pub(crate) is_example_support: bool,
    pub(crate) is_bench_support: bool,
    pub(crate) is_test_support: bool,
    pub(crate) is_runtime_anchor_test_support: bool,
    pub(crate) is_generic_runtime_witness_doc: bool,
    pub(crate) is_python_runtime_config: bool,
    pub(crate) is_entrypoint_reference_doc: bool,
    pub(crate) is_repo_metadata: bool,
    pub(crate) is_python_entrypoint_runtime: bool,
    pub(crate) is_python_test_witness: bool,
    pub(crate) is_loose_python_test_module: bool,
    pub(crate) is_runtime_adjacent_python_test: bool,
    pub(crate) is_non_prefix_python_test_module: bool,
    pub(crate) is_cli_test_support: bool,
    pub(crate) is_test_harness: bool,
    pub(crate) is_non_code_test_doc: bool,
    pub(crate) is_scripts_ops: bool,
    pub(crate) is_rust_workspace_config: bool,
    pub(crate) has_generic_runtime_anchor_stem: bool,
    pub(crate) is_frontend_runtime_noise: bool,
    pub(crate) is_kotlin_android_ui_runtime_surface: bool,
    pub(crate) path_stem_is_server_or_cli: bool,
    pub(crate) path_stem_is_main: bool,
    pub(crate) is_examples_rs: bool,
    pub(crate) is_laravel_non_livewire_blade_view: bool,
    pub(crate) is_laravel_livewire_view: bool,
    pub(crate) is_laravel_partial_view: bool,
    pub(crate) is_laravel_top_level_blade_view: bool,
    pub(crate) is_laravel_blade_component: bool,
    pub(crate) is_laravel_nested_blade_component: bool,
    pub(crate) is_laravel_form_action_blade: bool,
    pub(crate) is_laravel_livewire_component: bool,
    pub(crate) is_laravel_view_component_class: bool,
    pub(crate) is_laravel_command_or_middleware: bool,
    pub(crate) is_laravel_job_or_listener: bool,
    pub(crate) is_laravel_layout_blade_view: bool,
    pub(crate) is_laravel_route: bool,
    pub(crate) is_laravel_bootstrap_entrypoint: bool,
    pub(crate) is_laravel_core_provider: bool,
    pub(crate) is_laravel_provider: bool,
    pub(crate) laravel_surface: Option<LaravelUiSurfaceClass>,
}

impl SharedPathFacts {
    pub(crate) fn from_path(path: &str) -> Self {
        let normalized_path = path.trim_start_matches("./");
        let file_name = Path::new(path)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default();
        let path_stem = Path::new(path)
            .file_stem()
            .and_then(|stem| stem.to_str())
            .map(|stem| stem.trim().to_ascii_lowercase())
            .unwrap_or_default();
        let is_test_support = is_test_support_path(path);
        let is_laravel_non_livewire_blade_view = is_laravel_non_livewire_blade_view_path(path);
        let is_laravel_layout_blade_view = is_laravel_layout_blade_view_path(path);
        let is_laravel_partial_view = path.contains("/parts/") || path.contains("/partials/");

        Self {
            class: hybrid_source_class(path),
            language: SymbolLanguage::from_path(Path::new(path)),
            path_depth: path_depth(path),
            is_root_readme: normalized_path.eq_ignore_ascii_case("README.md"),
            is_entrypoint_runtime: is_entrypoint_runtime_path(path),
            is_cli_command_entrypoint: is_cli_command_entrypoint_path(path),
            is_entrypoint_build_workflow: is_entrypoint_build_workflow_path(path),
            is_navigation_runtime: is_navigation_runtime_path(path),
            is_navigation_reference_doc: is_navigation_reference_doc_path(path),
            is_ci_workflow: is_ci_workflow_path(path),
            is_typescript_runtime_module_index: is_typescript_runtime_module_index_path(path),
            is_runtime_config_artifact: is_runtime_config_artifact_path(path),
            is_repo_root_runtime_config_artifact: is_root_scoped_runtime_config_path(path),
            is_example_support: is_example_support_path(path),
            is_bench_support: is_bench_support_path(path),
            is_test_support,
            is_runtime_anchor_test_support: is_runtime_anchor_test_support_path(path),
            is_generic_runtime_witness_doc: is_generic_runtime_witness_doc_path(path),
            is_python_runtime_config: is_python_runtime_config_path(path),
            is_entrypoint_reference_doc: is_entrypoint_reference_doc_path(path),
            is_repo_metadata: is_repo_metadata_path(path),
            is_python_entrypoint_runtime: is_python_entrypoint_runtime_path(path),
            is_python_test_witness: is_python_test_witness_path(path),
            is_loose_python_test_module: is_loose_python_test_module_path(path),
            is_runtime_adjacent_python_test: is_runtime_adjacent_python_test_path(path),
            is_non_prefix_python_test_module: is_non_prefix_python_test_module_path(path),
            is_cli_test_support: is_cli_test_support_path(path),
            is_test_harness: is_test_harness_path(path),
            is_non_code_test_doc: is_non_code_test_doc_path(path),
            is_scripts_ops: is_scripts_ops_path(path),
            is_rust_workspace_config: is_rust_workspace_config_path(path),
            has_generic_runtime_anchor_stem: has_generic_runtime_anchor_stem(path),
            is_frontend_runtime_noise: is_frontend_runtime_noise_path(path),
            is_kotlin_android_ui_runtime_surface: is_kotlin_android_ui_runtime_surface_path(path),
            path_stem_is_server_or_cli: matches!(path_stem.as_str(), "server" | "cli"),
            path_stem_is_main: path_stem == "main",
            is_examples_rs: is_test_support && file_name.eq_ignore_ascii_case("examples.rs"),
            is_laravel_non_livewire_blade_view,
            is_laravel_livewire_view: is_laravel_livewire_view_path(path),
            is_laravel_partial_view,
            is_laravel_top_level_blade_view: is_laravel_non_livewire_blade_view
                && !is_laravel_layout_blade_view
                && !is_laravel_partial_view,
            is_laravel_blade_component: is_laravel_blade_component_path(path),
            is_laravel_nested_blade_component: is_laravel_nested_blade_component_path(path),
            is_laravel_form_action_blade: is_laravel_form_action_blade_path(path),
            is_laravel_livewire_component: is_laravel_livewire_component_path(path),
            is_laravel_view_component_class: is_laravel_view_component_class_path(path),
            is_laravel_command_or_middleware: is_laravel_command_or_middleware_path(path),
            is_laravel_job_or_listener: is_laravel_job_or_listener_path(path),
            is_laravel_layout_blade_view,
            is_laravel_route: is_laravel_route_path(path),
            is_laravel_bootstrap_entrypoint: is_laravel_bootstrap_entrypoint_path(path),
            is_laravel_core_provider: is_laravel_core_provider_path(path),
            is_laravel_provider: is_laravel_provider_path(path),
            laravel_surface: laravel_ui_surface_class(path),
        }
    }

    pub(crate) fn matches_query_language(&self, intent: &HybridRankingIntent) -> bool {
        self.language
            .is_some_and(|language| intent.prefers_symbol_language(language))
    }

    /// Identify the workspace shared by source and test trees. For example, both
    /// `packages/cli/src` and `packages/cli/tests` contribute `cli`, not `packages`.
    pub(crate) fn workspace_subtree_segments(path: &str) -> Vec<String> {
        let normalized = path.trim_start_matches("./");
        let parts = normalized
            .split('/')
            .filter(|segment| !segment.is_empty())
            .collect::<Vec<_>>();
        if parts.len() <= 1 {
            return Vec::new();
        }

        let directory_parts = &parts[..parts.len() - 1];
        let mut index = usize::from(
            directory_parts
                .first()
                .is_some_and(|segment| GENERIC_WORKSPACE_BUCKETS.contains(segment)),
        );
        let mut root = Vec::new();

        while let Some(segment) = directory_parts.get(index) {
            let normalized_segment = segment.trim();
            if normalized_segment.is_empty() {
                index += 1;
                continue;
            }
            if !root.is_empty() && WORKSPACE_SUBTREE_BOUNDARIES.contains(&normalized_segment) {
                break;
            }
            root.push(normalized_segment.to_ascii_lowercase());
            index += 1;
            if root.len() >= 6 {
                break;
            }
        }

        root
    }

    pub(crate) fn workspace_subtree_affinity(left: &str, right: &str) -> usize {
        shared_leading_segments(
            &Self::workspace_subtree_segments(left),
            &Self::workspace_subtree_segments(right),
        )
    }

    pub(crate) fn path_quality_base_multiplier(&self, path: &str) -> f32 {
        if self.class == HybridSourceClass::Other {
            return match Path::new(path).extension().and_then(|ext| ext.to_str()) {
                Some(
                    "rs" | "php" | "go" | "py" | "ts" | "tsx" | "js" | "jsx" | "java" | "kt"
                    | "kts",
                ) => 1.0,
                _ => 0.9,
            };
        }

        match self.class {
            HybridSourceClass::ErrorContracts => 1.0,
            HybridSourceClass::ToolContracts => 1.0,
            HybridSourceClass::BenchmarkDocs => 0.98,
            HybridSourceClass::Documentation => 0.88,
            HybridSourceClass::Readme => 0.78,
            HybridSourceClass::Specs => 0.82,
            HybridSourceClass::Fixtures => 0.92,
            HybridSourceClass::Project => 0.94,
            HybridSourceClass::Support => 0.78,
            HybridSourceClass::Tests => 0.97,
            HybridSourceClass::Runtime => 1.0,
            _ => 0.94,
        }
    }

    pub(crate) fn effective_frontend_runtime_noise(&self, intent: &SharedIntentFacts) -> bool {
        self.is_frontend_runtime_noise
            && !(self.is_repo_root_runtime_config_artifact
                && (intent.wants_entrypoint_build_flow || intent.wants_runtime_config_artifacts))
    }

    pub(crate) fn runtime_witness_path_overlap_multiplier(&self, overlap: usize) -> f32 {
        match self.class {
            HybridSourceClass::Runtime => match overlap {
                0 => 1.0,
                1 => 1.32,
                2 => 1.58,
                _ => 1.84,
            },
            HybridSourceClass::Support | HybridSourceClass::Tests => match overlap {
                0 => 1.0,
                1 => 1.18,
                2 => 1.30,
                _ => 1.42,
            },
            _ => 1.0,
        }
    }

    pub(crate) fn shared_prefix_segments(left: &str, right: &str) -> usize {
        let [left, right] = [left, right].map(|path| without_current_directory(path).as_bytes());
        let shared = left
            .iter()
            .zip(right)
            .take_while(|(left, right)| left == right);
        let shared = shared.count();
        // A shared prefix counts only through the last complete segment in both paths.
        let ends = |path: &[u8]| path.get(shared).is_none_or(|byte| *byte == b'/');
        let slashes = left[..shared].iter().filter(|byte| **byte == b'/');
        slashes.count() + usize::from(ends(left) && ends(right))
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SelectionCoverageSnapshot {
    pub(crate) seen_count: usize,
    /// Saturates at one: later runtime picks must not invalidate scores on presence alone.
    pub(crate) runtime_seen: usize,
    pub(crate) seen_ci_workflows: usize,
    pub(crate) seen_example_support: usize,
    pub(crate) seen_bench_support: usize,
    pub(crate) seen_plain_test_support: usize,
    pub(crate) seen_repo_root_runtime_configs: usize,
    pub(crate) seen_typescript_runtime_module_indexes: usize,
    pub(crate) laravel_surface_seen: usize,
    pub(crate) runtime_family_prefix_overlap: usize,
    pub(crate) runtime_subtree_affinity: usize,
}

/// Coverage and runtime-anchor cursor for a single candidate in one selection run.
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct CandidateCoverage {
    pub(crate) snapshot: SelectionCoverageSnapshot,
    /// How many of the selected runtime anchors the overlaps in `snapshot` include.
    anchors: usize,
}

#[derive(Debug, Default, Clone)]
pub(crate) struct SelectionCoverageState {
    seen_classes: BTreeMap<HybridSourceClass, usize>,
    seen_laravel_ui_surfaces: BTreeMap<LaravelUiSurfaceClass, usize>,
    /// Path and workspace subtree segments of each selected runtime anchor.
    runtime_anchors: Vec<(String, Vec<String>)>,
    seen_ci_workflows: usize,
    seen_example_support: usize,
    seen_bench_support: usize,
    seen_plain_test_support: usize,
    seen_repo_root_runtime_configs: usize,
    seen_typescript_runtime_module_indexes: usize,
}

impl SelectionCoverageState {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn observe(
        &mut self,
        path: &str,
        workspace_segments: &[String],
        shared_path: &SharedPathFacts,
        class: HybridSourceClass,
        is_ci_workflow: bool,
        is_example_support: bool,
        is_repo_root_runtime_config_artifact: bool,
        is_typescript_runtime_module_index: bool,
    ) {
        *self.seen_classes.entry(class).or_insert(0) += 1;
        if let Some(surface) = shared_path.laravel_surface {
            *self.seen_laravel_ui_surfaces.entry(surface).or_insert(0) += 1;
        }
        if is_ci_workflow {
            self.seen_ci_workflows += 1;
        }
        if shared_path.is_entrypoint_runtime || shared_path.is_runtime_config_artifact {
            self.runtime_anchors
                .push((path.to_owned(), workspace_segments.to_vec()));
        }
        if is_example_support {
            self.seen_example_support += 1;
        }
        if shared_path.is_bench_support {
            self.seen_bench_support += 1;
        }
        if shared_path.is_test_support && !is_example_support && !shared_path.is_bench_support {
            self.seen_plain_test_support += 1;
        }
        if is_repo_root_runtime_config_artifact {
            self.seen_repo_root_runtime_configs += 1;
        }
        if is_typescript_runtime_module_index {
            self.seen_typescript_runtime_module_indexes += 1;
        }
    }

    /// Runtime anchors are append-only, so only newly selected anchors need comparison.
    pub(crate) fn update(
        &self,
        known: CandidateCoverage,
        path: &str,
        workspace_segments: &[String],
        class: HybridSourceClass,
        laravel_surface: Option<LaravelUiSurfaceClass>,
    ) -> CandidateCoverage {
        let new_anchors = &self.runtime_anchors[known.anchors..];
        let snapshot = SelectionCoverageSnapshot {
            seen_count: self.seen_classes.get(&class).copied().unwrap_or(0),
            runtime_seen: usize::from(self.seen_classes.contains_key(&HybridSourceClass::Runtime)),
            seen_ci_workflows: self.seen_ci_workflows,
            seen_example_support: self.seen_example_support,
            seen_bench_support: self.seen_bench_support,
            seen_plain_test_support: self.seen_plain_test_support,
            seen_repo_root_runtime_configs: self.seen_repo_root_runtime_configs,
            seen_typescript_runtime_module_indexes: self.seen_typescript_runtime_module_indexes,
            laravel_surface_seen: laravel_surface
                .and_then(|surface| self.seen_laravel_ui_surfaces.get(&surface).copied())
                .unwrap_or(0),
            runtime_family_prefix_overlap: new_anchors
                .iter()
                .map(|(anchor, _)| SharedPathFacts::shared_prefix_segments(path, anchor))
                .fold(known.snapshot.runtime_family_prefix_overlap, usize::max),
            runtime_subtree_affinity: new_anchors
                .iter()
                .map(|(_, anchor)| shared_leading_segments(workspace_segments, anchor))
                .fold(known.snapshot.runtime_subtree_affinity, usize::max),
        };
        CandidateCoverage {
            snapshot,
            anchors: self.runtime_anchors.len(),
        }
    }
}

const GENERIC_WORKSPACE_BUCKETS: &[&str] = &["apps", "packages", "crates", "libs", "services"];
const WORKSPACE_SUBTREE_BOUNDARIES: &[&str] = &[
    "src",
    "source",
    "lib",
    "app",
    "pages",
    "tests",
    "test",
    "__tests__",
    "benches",
    "bench",
    "examples",
    "example",
    "docs",
    "doc",
    "scripts",
    "script",
    "fixtures",
    "migrations",
    "resources",
    "public",
    "dist",
    "build",
    "out",
    "generated",
    "vendor",
    "node_modules",
    "wrapper",
];

/// Same as `trim_start_matches("./")`, which sets up a string search on every call.
pub(super) fn without_current_directory(mut path: &str) -> &str {
    while let Some(rest) = path.strip_prefix("./") {
        path = rest;
    }
    path
}

fn shared_leading_segments(left: &[String], right: &[String]) -> usize {
    left.iter()
        .zip(right)
        .take_while(|(left, right)| left == right)
        .count()
}

fn blade_component_specific_query_terms(query_text: &str) -> Vec<String> {
    const GENERIC_TERMS: &[&str] = &[
        "app",
        "application",
        "blade",
        "component",
        "components",
        "company",
        "create",
        "creates",
        "footer",
        "header",
        "layout",
        "layouts",
        "page",
        "pages",
        "pest",
        "render",
        "report",
        "reports",
        "resources",
        "section",
        "slot",
        "test",
        "tests",
        "view",
        "views",
    ];

    hybrid_query_exact_terms(query_text)
        .into_iter()
        .filter(|term| {
            !GENERIC_TERMS
                .iter()
                .any(|generic| generic == &term.as_str())
        })
        .collect()
}

fn path_depth(path: &str) -> usize {
    path.trim_start_matches("./")
        .split('/')
        .filter(|segment| !segment.is_empty())
        .count()
}

fn blade_component_specific_path_overlap_count(path: &str, specific_terms: &[String]) -> usize {
    if specific_terms.is_empty() {
        return 0;
    }

    let path_terms = hybrid_identifier_tokens(path);
    specific_terms
        .iter()
        .filter(|term| path_terms.iter().any(|path_term| path_term == *term))
        .count()
}

#[cfg(test)]
mod tests {
    use crate::domain::{EvidenceAnchor, EvidenceAnchorKind, EvidenceDocumentRef};

    use super::super::path_quality::PathQualityFacts;
    use super::super::path_witness::PathWitnessFacts;
    use super::super::selection::{SelectionCandidate, SelectionFacts, SelectionState};
    use super::*;
    use crate::searcher::path_witness_projection::StoredPathWitnessProjection;
    use crate::searcher::types::HybridRankedEvidence;

    fn make_ranked(path: &str, score: f32) -> HybridRankedEvidence {
        HybridRankedEvidence {
            document: EvidenceDocumentRef {
                repository_id: "repo".to_owned(),
                path: path.to_owned(),
                line: 1,
                column: 1,
            },
            anchor: EvidenceAnchor::new(EvidenceAnchorKind::PathWitness, 1, 1, 1, 1),
            excerpt: path.into(),
            blended_score: score,
            lexical_score: score,
            witness_score: 0.0,
            graph_score: 0.0,
            semantic_score: 0.0,
            lexical_sources: Vec::new(),
            witness_sources: Vec::new(),
            graph_sources: Vec::new(),
            semantic_sources: Vec::new(),
        }
    }

    #[test]
    fn shared_intent_facts_normalize_test_and_config_biases() {
        let intent = HybridRankingIntent::from_query(
            "config examples benches benchmark pyproject requirements tests",
        );
        let facts = SharedIntentFacts::from_intent(&intent);

        assert!(facts.wants_example_or_bench_witnesses);
        assert!(facts.penalize_generic_runtime_docs);
        assert!(facts.wants_python_witnesses);
        assert!(facts.wants_python_workspace_config);
        assert!(facts.wants_runtime_companion_tests);
        assert!(!facts.prefer_runtime_anchor_tests);
    }

    #[test]
    fn policy_query_context_normalizes_cli_blade_and_android_signals() {
        let intent = HybridRankingIntent::from_query(
            "blade component invoice view cli android activity screen viewmodel",
        );
        let context = PolicyQueryContext::new(
            &intent,
            "blade component invoice view cli android activity screen viewmodel",
        );

        assert!(context.query_mentions_cli);
        assert!(context.query_has_specific_blade_anchors);
        assert!(context.wants_kotlin_android_ui_witnesses);
        assert!(
            context
                .blade_component_specific_terms
                .iter()
                .any(|term| term == "invoice")
        );
    }

    #[test]
    fn policy_query_context_excerpt_matching_tracks_identifier_and_build_anchors() {
        struct Case {
            query: &'static str,
            excerpt: &'static str,
            expect_overlap: bool,
            expect_exact_identifier_anchor: bool,
            expect_build_anchor: bool,
            expect_test_double_anchor: bool,
        }

        let cases = [
            Case {
                query: "server_main entrypoint",
                excerpt: "server_main entrypoint helper",
                expect_overlap: true,
                expect_exact_identifier_anchor: true,
                expect_build_anchor: false,
                expect_test_double_anchor: false,
            },
            Case {
                query: "entrypoint build workflow server",
                excerpt: "build server runner = build_ mock contract",
                expect_overlap: false,
                expect_exact_identifier_anchor: false,
                expect_build_anchor: true,
                expect_test_double_anchor: true,
            },
            Case {
                query: "docs readme onboarding",
                excerpt: "general documentation without anchor terms",
                expect_overlap: false,
                expect_exact_identifier_anchor: false,
                expect_build_anchor: false,
                expect_test_double_anchor: false,
            },
        ];

        for case in cases {
            let intent = HybridRankingIntent::from_query(case.query);
            let shared_intent = SharedIntentFacts::from_intent(&intent);
            let context = PolicyQueryContext::new(&intent, case.query);
            let match_result = context.match_excerpt(case.excerpt, &shared_intent);

            assert_eq!(
                match_result.excerpt_overlap > 0,
                case.expect_overlap,
                "query={}",
                case.query
            );
            assert_eq!(
                match_result.excerpt_has_exact_identifier_anchor,
                case.expect_exact_identifier_anchor,
                "query={}",
                case.query
            );
            assert_eq!(
                match_result.excerpt_has_build_flow_anchor, case.expect_build_anchor,
                "query={}",
                case.query
            );
            assert_eq!(
                match_result.excerpt_has_test_double_anchor, case.expect_test_double_anchor,
                "query={}",
                case.query
            );
        }
    }

    #[test]
    fn shared_path_facts_normalize_runtime_config_and_laravel_shape_flags() {
        let config = SharedPathFacts::from_path("gradle/wrapper/gradle-wrapper.properties");
        let laravel =
            SharedPathFacts::from_path("resources/views/components/invoice-table.blade.php");

        assert!(config.is_runtime_config_artifact);
        assert!(config.is_repo_root_runtime_config_artifact);
        assert!(laravel.is_laravel_blade_component);
        assert!(laravel.laravel_surface.is_some());
    }

    #[test]
    fn shared_core_keeps_runtime_config_flags_consistent_across_stages() {
        let query = "config pyproject requirements tests";
        let intent = HybridRankingIntent::from_query(query);
        let query_context = PolicyQueryContext::new(&intent, query);
        let path = "gradle/wrapper/gradle-wrapper.properties";
        let projection = StoredPathWitnessProjection::from_path(path);
        let path_quality = PathQualityFacts::from_path(path, &intent);
        let path_witness =
            PathWitnessFacts::from_projection(path, &projection, &intent, &query_context);
        let evidence = make_ranked(path, 1.0);
        let candidate = SelectionCandidate::new(&evidence, &intent, &query_context);
        let selection = SelectionFacts::from_candidate(
            &candidate,
            &intent,
            &query_context,
            &SelectionState::default(),
        );

        assert!(path_quality.is_runtime_config_artifact);
        assert!(path_witness.is_config_artifact);
        assert!(selection.is_runtime_config_artifact);
        assert!(path_quality.is_repo_root_runtime_config_artifact);
        assert!(path_witness.is_repo_root_runtime_config_artifact);
        assert!(selection.is_repo_root_runtime_config_artifact);
        assert_eq!(
            path_quality.wants_example_or_bench_witnesses,
            path_witness.wants_example_or_bench_witnesses
        );
        assert_eq!(
            path_witness.wants_example_or_bench_witnesses,
            selection.wants_example_or_bench_witnesses
        );
    }

    #[test]
    fn shared_core_keeps_laravel_component_flags_consistent_across_stages() {
        let query = "blade component invoice layout slot view render";
        let intent = HybridRankingIntent::from_query(query);
        let query_context = PolicyQueryContext::new(&intent, query);
        let path = "resources/views/components/invoice-table.blade.php";
        let projection = StoredPathWitnessProjection::from_path(path);
        let shared_path = SharedPathFacts::from_path(path);
        let path_quality = PathQualityFacts::from_path(path, &intent);
        let path_witness =
            PathWitnessFacts::from_projection(path, &projection, &intent, &query_context);
        let evidence = make_ranked(path, 1.0);
        let candidate = SelectionCandidate::new(&evidence, &intent, &query_context);
        let selection = SelectionFacts::from_candidate(
            &candidate,
            &intent,
            &query_context,
            &SelectionState::default(),
        );

        assert!(path_quality.is_laravel_blade_component);
        assert!(path_witness.is_laravel_blade_component);
        assert!(selection.is_laravel_blade_component);
        assert_eq!(
            path_quality.is_laravel_non_livewire_blade_view,
            path_witness.is_laravel_non_livewire_blade_view
        );
        assert_eq!(
            path_witness.is_laravel_non_livewire_blade_view,
            selection.is_laravel_non_livewire_blade_view
        );
        assert_eq!(
            shared_path.is_laravel_top_level_blade_view,
            path_witness.is_laravel_top_level_blade_view
        );
        assert!(!path_witness.is_laravel_top_level_blade_view);
        assert_eq!(
            path_quality.is_laravel_layout_blade_view,
            selection.is_laravel_layout_blade_view
        );
    }

    #[test]
    fn selection_coverage_state_snapshots_accumulate_expected_state() {
        let runtime_path = "src/main.rs";
        let runtime_shared = SharedPathFacts::from_path(runtime_path);
        let support_path = "tests/integration/main_test.rs";
        let support_shared = SharedPathFacts::from_path(support_path);
        let blade_path = "resources/views/components/invoice-table.blade.php";
        let blade_shared = SharedPathFacts::from_path(blade_path);

        let mut coverage = SelectionCoverageState::default();
        coverage.observe(
            runtime_path,
            &SharedPathFacts::workspace_subtree_segments(runtime_path),
            &runtime_shared,
            runtime_shared.class,
            runtime_shared.is_ci_workflow,
            runtime_shared.is_example_support,
            runtime_shared.is_repo_root_runtime_config_artifact,
            runtime_shared.is_typescript_runtime_module_index,
        );
        coverage.observe(
            support_path,
            &SharedPathFacts::workspace_subtree_segments(support_path),
            &support_shared,
            support_shared.class,
            support_shared.is_ci_workflow,
            support_shared.is_example_support,
            support_shared.is_repo_root_runtime_config_artifact,
            support_shared.is_typescript_runtime_module_index,
        );

        let runtime_snapshot = coverage
            .update(
                CandidateCoverage::default(),
                runtime_path,
                &SharedPathFacts::workspace_subtree_segments(runtime_path),
                runtime_shared.class,
                runtime_shared.laravel_surface,
            )
            .snapshot;
        let blade_snapshot = coverage
            .update(
                CandidateCoverage::default(),
                blade_path,
                &SharedPathFacts::workspace_subtree_segments(blade_path),
                blade_shared.class,
                blade_shared.laravel_surface,
            )
            .snapshot;

        assert_eq!(runtime_snapshot.seen_count, 1);
        assert_eq!(runtime_snapshot.runtime_seen, 1);
        assert_eq!(runtime_snapshot.seen_plain_test_support, 1);
        assert_eq!(runtime_snapshot.runtime_family_prefix_overlap, 2);
        assert_eq!(blade_snapshot.seen_count, 0);
        assert_eq!(blade_snapshot.runtime_seen, 1);
        assert_eq!(blade_snapshot.seen_plain_test_support, 1);
        assert_eq!(blade_snapshot.laravel_surface_seen, 0);
        assert_eq!(blade_snapshot.runtime_family_prefix_overlap, 0);
    }

    #[test]
    fn selection_facts_seed_subtree_affinity_from_path_witness_sources() {
        let query = "workflow runtime executions cli integrations typescript tests";
        let intent = HybridRankingIntent::from_query(query);
        let query_context = PolicyQueryContext::new(&intent, query);
        let mut ranked = make_ranked("packages/cli/src/workflow_runner.ts", 1.0);
        ranked.witness_sources = vec![
            "path_witness:packages/cli/test/integration/workflow_runner.test.ts:1:1".to_owned(),
        ];

        let candidate = SelectionCandidate::new(&ranked, &intent, &query_context);
        let selection = SelectionFacts::from_candidate(
            &candidate,
            &intent,
            &query_context,
            &SelectionState::default(),
        );

        assert_eq!(selection.runtime_subtree_affinity, 1);
        assert!(selection.has_path_witness_source);
    }

    #[test]
    fn selection_facts_cap_self_sourced_subtree_affinity() {
        let query = "graphite editor panels canvas layout messages desktop wrapper svelte";
        let intent = HybridRankingIntent::from_query(query);
        let query_context = PolicyQueryContext::new(&intent, query);
        let mut ranked = make_ranked("desktop/wrapper/src/messages.rs", 1.0);
        ranked.lexical_sources =
            vec!["path_witness:desktop/wrapper/src/messages.rs:1:1".to_owned()];

        let candidate = SelectionCandidate::new(&ranked, &intent, &query_context);
        let selection = SelectionFacts::from_candidate(
            &candidate,
            &intent,
            &query_context,
            &SelectionState::default(),
        );

        assert_eq!(selection.runtime_subtree_affinity, 0);
        assert!(selection.has_path_witness_source);
    }

    #[test]
    fn shared_path_facts_match_query_language_for_typescript_intent() {
        let intent = HybridRankingIntent::from_query("editor ui playwright tsconfig tests");
        let ts_path = SharedPathFacts::from_path("packages/editor-ui/src/app.ts");
        let py_path = SharedPathFacts::from_path("sdk/python/firecrawl/client.py");

        assert!(ts_path.matches_query_language(&intent));
        assert!(!py_path.matches_query_language(&intent));
    }

    #[test]
    fn workspace_subtree_affinity_uses_meaningful_workspace_segments() {
        assert_eq!(
            SharedPathFacts::workspace_subtree_affinity(
                "packages/cli/src/commands/start.ts",
                "packages/cli/test/integration/start.test.ts",
            ),
            1
        );
        assert_eq!(
            SharedPathFacts::workspace_subtree_affinity(
                "packages/cli/src/commands/start.ts",
                "packages/editor-ui/src/app.ts",
            ),
            0
        );
        assert_eq!(
            SharedPathFacts::workspace_subtree_affinity(
                "crates/ruff/src/commands/check.rs",
                "crates/ruff/tests/cli/check.rs",
            ),
            1
        );
        assert_eq!(
            SharedPathFacts::workspace_subtree_affinity(
                "desktop/wrapper/src/messages.rs",
                "desktop/wrapper/tests/messages.rs",
            ),
            1
        );
    }
}
