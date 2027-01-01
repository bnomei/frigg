//! Explain target selection, precision and availability in MCP navigation responses.
//! Structural follow-ups and heuristic implementation matches draw on repository source
//! even when the SCIP graph has no corresponding relationship.

use super::*;
use crate::graph::PreciseSymbolRecord;
use crate::indexer::SymbolKind;
use crate::languages::{
    ImplementationMatchCandidate, blood_implementation_candidates,
    rust_implementation_candidates_from_facts,
};
use crate::mcp::types::{NavigationResolutionSource, ResultUnit};

const PRECISE_DATA_IS_BEING_WRITTEN: &str = "precise_data_is_being_written";

impl FriggMcpServer {
    /// Suggest structural searches at a source location. Cache failed reads and parses
    /// alongside successful ones so repeated anchors in a file incur only one attempt.
    pub(in crate::mcp::server) fn generated_follow_up_structural_for_anchor(
        root: &Path,
        repository_id: &str,
        display_path: &str,
        line: usize,
        column: usize,
        file_cache: &mut BTreeMap<PathBuf, Option<StructuralFollowUpFile>>,
    ) -> Vec<GeneratedStructuralFollowUp> {
        let relative_path = PathBuf::from(display_path);
        let absolute_path = if relative_path.is_absolute() {
            relative_path
        } else {
            root.join(&relative_path)
        };

        if !Self::navigation_path_within_root(root, &absolute_path) {
            return Vec::new();
        }

        if !file_cache.contains_key(&absolute_path) {
            let file =
                supported_language_for_path(&absolute_path, LanguageCapability::StructuralSearch)
                    .and_then(|language| {
                        let source = workspace_file::read_to_string(root, &absolute_path).ok()?;
                        StructuralFollowUpFile::parse(language, &absolute_path, source).ok()
                    });
            file_cache.insert(absolute_path.clone(), file);
        }

        file_cache
            .get(&absolute_path)
            .and_then(Option::as_ref)
            .map(|file| file.suggestions_at(display_path, line, column, repository_id))
            .unwrap_or_default()
    }

    pub(in crate::mcp::server) fn populate_navigation_location_follow_up_structural(
        root: &Path,
        matches: &mut [NavigationLocation],
    ) {
        let mut file_cache: BTreeMap<PathBuf, Option<StructuralFollowUpFile>> = BTreeMap::new();
        for navigation_match in matches {
            navigation_match.follow_up_structural = Self::generated_follow_up_structural_for_anchor(
                root,
                &navigation_match.repository_id,
                &navigation_match.path,
                navigation_match.line,
                navigation_match.column,
                &mut file_cache,
            );
        }
    }

    pub(in crate::mcp::server) fn populate_reference_match_follow_up_structural(
        root: &Path,
        matches: &mut [ReferenceMatch],
    ) {
        let mut file_cache: BTreeMap<PathBuf, Option<StructuralFollowUpFile>> = BTreeMap::new();
        for reference_match in matches {
            reference_match.follow_up_structural = Self::generated_follow_up_structural_for_anchor(
                root,
                &reference_match.repository_id,
                &reference_match.path,
                reference_match.line,
                reference_match.column,
                &mut file_cache,
            );
        }
    }

    pub(in crate::mcp::server) fn populate_implementation_match_follow_up_structural(
        root: &Path,
        matches: &mut [ImplementationMatch],
    ) {
        let mut file_cache: BTreeMap<PathBuf, Option<StructuralFollowUpFile>> = BTreeMap::new();
        for implementation_match in matches {
            implementation_match.follow_up_structural =
                Self::generated_follow_up_structural_for_anchor(
                    root,
                    &implementation_match.repository_id,
                    &implementation_match.path,
                    implementation_match.line,
                    implementation_match.column,
                    &mut file_cache,
                );
        }
    }

    /// Use the row's caller or callee anchor rather than the separate `call_*` range.
    pub(in crate::mcp::server) fn populate_call_hierarchy_match_follow_up_structural(
        root: &Path,
        matches: &mut [CallHierarchyMatch],
    ) {
        let mut file_cache: BTreeMap<PathBuf, Option<StructuralFollowUpFile>> = BTreeMap::new();
        for call_match in matches {
            call_match.follow_up_structural = Self::generated_follow_up_structural_for_anchor(
                root,
                &call_match.repository_id,
                &call_match.path,
                call_match.line,
                call_match.column,
                &mut file_cache,
            );
        }
    }

    /// Keep the structured metadata and its JSON note in sync. Panics on non-object input.
    pub(in crate::mcp::server) fn metadata_note_pair(
        metadata: Value,
    ) -> (Option<crate::mcp::types::MetadataObject>, Option<String>) {
        let note =
            Some(serde_json::to_string(&metadata).expect("metadata payload should serialize"));
        let metadata = crate::mcp::types::MetadataObject::try_from(metadata)
            .expect("metadata payload should be a JSON object");
        (Some(metadata), note)
    }

    pub(in crate::mcp::server) fn metadata_with_freshness_basis(
        mut metadata: Value,
        freshness_basis: &Value,
    ) -> Value {
        metadata
            .as_object_mut()
            .expect("metadata payload should be an object")
            .insert("freshness_basis".to_owned(), freshness_basis.clone());
        metadata
    }

    /// Preserve the occurrence range, not the span of the full invocation. Distinct
    /// call sites can link the same caller and callee.
    #[allow(clippy::type_complexity)]
    pub(in crate::mcp::server) fn precise_call_site_fields(
        root: &Path,
        occurrence: &crate::graph::PreciseOccurrenceRecord,
    ) -> (
        Option<String>,
        Option<usize>,
        Option<usize>,
        Option<usize>,
        Option<usize>,
    ) {
        (
            Some(Self::canonicalize_navigation_path(root, &occurrence.path)),
            Some(occurrence.range.start_line),
            Some(occurrence.range.start_column),
            Some(occurrence.range.end_line),
            Some(occurrence.range.end_column),
        )
    }

    pub(in crate::mcp::server) fn navigation_target_selection_note(
        symbol_query: &str,
        target: &SymbolCandidate,
        candidate_count: usize,
        selected_rank_candidate_count: usize,
    ) -> serde_json::Value {
        json!({
            "query": symbol_query,
            "selected_symbol_id": target.id,
            "selected_symbol": target.symbol.name,
            "selected_kind": target.kind,
            "selected_repository_id": target.repository_id,
            "selected_path": Self::relative_display_path(&target.root, &target.symbol.path),
            "selected_path_class": target.path_class,
            "selected_line": target.symbol.line,
            "selected_rank": target.rank,
            "candidate_count": candidate_count,
            "same_rank_candidate_count": selected_rank_candidate_count,
            "ambiguous_query": selected_rank_candidate_count > 1,
        })
    }

    fn symbol_match_from_symbol_candidate(
        corpora: &[Arc<RepositorySymbolCorpus>],
        candidate: &SymbolCandidate,
    ) -> SymbolMatch {
        let (container, signature) = corpora
            .iter()
            .find(|corpus| corpus.repository_id == candidate.repository_id)
            .map(|corpus| Self::symbol_context_for_stable_id(corpus, candidate.symbol.stable_id))
            .unwrap_or((None, None));
        let path = Self::relative_display_path(&candidate.root, &candidate.symbol.path);
        let column =
            (candidate.symbol.span.start_column > 0).then_some(candidate.symbol.span.start_column);
        let excerpt = Some(
            signature
                .clone()
                .unwrap_or_else(|| Self::symbol_excerpt(&candidate.kind, &candidate.symbol.name)),
        );
        SymbolMatch {
            match_id: None,
            target_ref: None,
            stable_symbol_id: Some(candidate.id.clone()),
            repository_id: candidate.repository_id.clone(),
            symbol: candidate.symbol.name.clone(),
            kind: candidate.kind.clone(),
            path,
            line: candidate.symbol.line,
            column,
            excerpt,
            path_class: Some(candidate.path_class.to_owned()),
            container,
            signature,
        }
    }

    pub(in crate::mcp::server) fn navigation_target_selection_summary_for_resolved(
        symbol_query: &str,
        target: &ResolvedSymbolTarget,
        resolution_source: &str,
    ) -> NavigationTargetSelectionSummary {
        NavigationTargetSelectionSummary {
            status: NavigationTargetSelectionStatus::Resolved,
            resolution_source: Self::public_navigation_resolution_source(resolution_source),
            symbol_query: symbol_query.to_owned(),
            selected_stable_symbol_id: Some(target.candidate.id.clone()),
            candidate_count: target.candidate_count,
            same_rank_candidate_count: target.selected_rank_candidate_count,
            ambiguous_query: target.selected_rank_candidate_count > 1,
            candidates: Vec::new(),
            self_type: None,
        }
    }

    pub(in crate::mcp::server) fn navigation_target_selection_summary_for_disambiguation(
        corpora: &[Arc<RepositorySymbolCorpus>],
        symbol_query: &str,
        target: &DisambiguationRequiredSymbolTarget,
        resolution_source: &str,
    ) -> NavigationTargetSelectionSummary {
        NavigationTargetSelectionSummary {
            status: NavigationTargetSelectionStatus::DisambiguationRequired,
            resolution_source: Self::public_navigation_resolution_source(resolution_source),
            symbol_query: symbol_query.to_owned(),
            selected_stable_symbol_id: None,
            candidate_count: target.candidate_count,
            same_rank_candidate_count: target.selected_rank_candidate_count,
            ambiguous_query: true,
            candidates: target
                .candidates
                .iter()
                .map(|candidate| Self::symbol_match_from_symbol_candidate(corpora, candidate))
                .collect(),
            self_type: None,
        }
    }

    pub(in crate::mcp::server) fn navigation_target_selection_summary_for_selection(
        corpora: &[Arc<RepositorySymbolCorpus>],
        symbol_query: &str,
        selection: &NavigationTargetSelection,
        resolution_source: &str,
    ) -> NavigationTargetSelectionSummary {
        match selection {
            NavigationTargetSelection::Resolved(target) => {
                Self::navigation_target_selection_summary_for_resolved(
                    symbol_query,
                    target,
                    resolution_source,
                )
            }
            NavigationTargetSelection::DisambiguationRequired(target) => {
                Self::navigation_target_selection_summary_for_disambiguation(
                    corpora,
                    symbol_query,
                    target,
                    resolution_source,
                )
            }
            NavigationTargetSelection::ImplicitParameter { .. }
            | NavigationTargetSelection::Outside { .. }
            | NavigationTargetSelection::Unresolved(_) => {
                let (status, self_type) = match selection {
                    NavigationTargetSelection::ImplicitParameter { .. } => {
                        (NavigationTargetSelectionStatus::ImplicitParameter, None)
                    }
                    NavigationTargetSelection::Unresolved(self_type) => (
                        NavigationTargetSelectionStatus::Unresolved,
                        self_type.clone(),
                    ),
                    _ => (NavigationTargetSelectionStatus::OutsideRepository, None),
                };
                NavigationTargetSelectionSummary {
                    status,
                    resolution_source: Self::public_navigation_resolution_source(resolution_source),
                    symbol_query: symbol_query.to_owned(),
                    selected_stable_symbol_id: None,
                    candidate_count: 0,
                    same_rank_candidate_count: 0,
                    ambiguous_query: false,
                    candidates: Vec::new(),
                    self_type,
                }
            }
        }
    }

    /// A conclusive absence of a declaration does not imply a complete list of uses.
    pub(in crate::mcp::server) fn answer_without_target(
        selection: &NavigationTargetSelection,
        summary: Option<&NavigationTargetSelectionSummary>,
        resolution_source: Option<&str>,
        unit: ResultUnit,
    ) -> (NavigationMode, Value) {
        let asks_for_declaration = matches!(unit, ResultUnit::Definition | ResultUnit::Declaration);
        let (mode, precision) = match selection {
            NavigationTargetSelection::ImplicitParameter { is_sure: true }
            | NavigationTargetSelection::Outside { is_sure: true, .. }
                if asks_for_declaration =>
            {
                (NavigationMode::Precise, "precise")
            }
            NavigationTargetSelection::ImplicitParameter { .. }
            | NavigationTargetSelection::Outside { .. } => {
                (NavigationMode::PrecisePartial, "precise_partial")
            }
            NavigationTargetSelection::Unresolved(_) => {
                (NavigationMode::HeuristicNoPrecise, "heuristic")
            }
            _ => (NavigationMode::UnavailableNoPrecise, "unavailable"),
        };
        let is_ambiguous = matches!(
            selection,
            NavigationTargetSelection::DisambiguationRequired(_)
        );
        let metadata = json!({
            "precision": precision,
            "heuristic": precision == "heuristic",
            "disambiguation_required": is_ambiguous,
            "resolution_source": resolution_source,
            "target_selection": summary,
        });
        (mode, metadata)
    }

    pub(in crate::mcp::server) fn availability_without_target(
        selection: &NavigationTargetSelection,
    ) -> NavigationAvailability {
        let reason = match selection {
            NavigationTargetSelection::ImplicitParameter { .. } => "implicit_parameter",
            NavigationTargetSelection::Outside { .. } => "outside_repository",
            NavigationTargetSelection::Unresolved(_) => "unresolved_name",
            _ => "disambiguation_required",
        };
        NavigationAvailability {
            status: "unavailable".to_owned(),
            reason: Some(reason.to_owned()),
            precise_required_for_complete_results: false,
        }
    }

    pub(in crate::mcp::server) fn navigation_target_selection_summary_for_direct(
        symbol_query: &str,
        selected_stable_symbol_id: Option<String>,
        resolution_source: &str,
    ) -> NavigationTargetSelectionSummary {
        NavigationTargetSelectionSummary {
            status: NavigationTargetSelectionStatus::Resolved,
            resolution_source: Self::public_navigation_resolution_source(resolution_source),
            symbol_query: symbol_query.to_owned(),
            selected_stable_symbol_id,
            candidate_count: 1,
            same_rank_candidate_count: 1,
            ambiguous_query: false,
            candidates: Vec::new(),
            self_type: None,
        }
    }

    fn public_navigation_resolution_source(source: &str) -> NavigationResolutionSource {
        match source {
            "result_match" => NavigationResolutionSource::ResultMatch,
            "stable_symbol" => NavigationResolutionSource::StableSymbol,
            "symbol" | "symbol_precise_direct" => NavigationResolutionSource::DirectSymbol,
            _ => NavigationResolutionSource::DirectLocation,
        }
    }

    pub(in crate::mcp::server) fn awaits_precise_data(
        metadata: Option<&crate::mcp::types::MetadataObject>,
    ) -> bool {
        let reason = metadata.and_then(|metadata| metadata.get("precise_absence_reason"));
        reason.is_some_and(|reason| reason == PRECISE_DATA_IS_BEING_WRITTEN)
    }

    pub(in crate::mcp::server) fn precise_absence_reason(
        coverage_mode: PreciseCoverageMode,
        stats: &PreciseIngestStats,
        precise_match_count: usize,
    ) -> &'static str {
        if !stats.being_written.is_empty() {
            return PRECISE_DATA_IS_BEING_WRITTEN;
        }
        if stats.artifacts_discovered == 0 {
            return "no_scip_artifacts_discovered";
        }

        match coverage_mode {
            PreciseCoverageMode::Partial if precise_match_count == 0 => {
                return "precise_partial_non_authoritative_absence";
            }
            PreciseCoverageMode::None if stats.artifacts_failed > 0 => {
                return "scip_artifact_ingest_failed";
            }
            PreciseCoverageMode::Full | PreciseCoverageMode::Partial
                if stats.artifacts_ingested > 0 && precise_match_count == 0 =>
            {
                return "required_precise_matches_not_present_in_precise_graph";
            }
            PreciseCoverageMode::None => {
                return "no_usable_precise_data";
            }
            _ => {}
        }

        "precise_unavailable"
    }

    /// Report whether the hierarchy can answer, separately from completeness.
    /// With full coverage, even an empty result is available.
    pub(in crate::mcp::server) fn call_hierarchy_availability(
        coverage_mode: PreciseCoverageMode,
        stats: &PreciseIngestStats,
        precise_match_count: usize,
        heuristic_match_count: usize,
    ) -> NavigationAvailability {
        if precise_match_count > 0 {
            return NavigationAvailability {
                status: "available".to_owned(),
                reason: None,
                precise_required_for_complete_results: false,
            };
        }
        if heuristic_match_count > 0 {
            return NavigationAvailability {
                status: "heuristic".to_owned(),
                reason: Some(
                    Self::precise_absence_reason(coverage_mode, stats, precise_match_count)
                        .to_owned(),
                ),
                precise_required_for_complete_results: true,
            };
        }
        if coverage_mode == PreciseCoverageMode::Full {
            return NavigationAvailability {
                status: "available".to_owned(),
                reason: None,
                precise_required_for_complete_results: false,
            };
        }

        NavigationAvailability {
            status: "unavailable".to_owned(),
            reason: Some(
                Self::precise_absence_reason(coverage_mode, stats, precise_match_count).to_owned(),
            ),
            precise_required_for_complete_results: true,
        }
    }

    pub(in crate::mcp::server) fn navigation_mode_from_precision_label(
        label: Option<&str>,
    ) -> NavigationMode {
        match label {
            Some("precise") => NavigationMode::Precise,
            Some("precise_partial") => NavigationMode::PrecisePartial,
            Some("heuristic") => NavigationMode::HeuristicNoPrecise,
            _ => NavigationMode::UnavailableNoPrecise,
        }
    }

    /// Measure artifact ingestion only. Full coverage here does not establish that
    /// a particular file was indexed or that all occurrences resolved.
    pub(in crate::mcp::server) fn precise_coverage_mode(
        stats: &PreciseIngestStats,
    ) -> PreciseCoverageMode {
        if stats.artifacts_ingested == 0 {
            return PreciseCoverageMode::None;
        }
        if stats.artifacts_failed > 0 {
            return PreciseCoverageMode::Partial;
        }
        PreciseCoverageMode::Full
    }

    pub(in crate::mcp::server) fn precise_resolution_precision(
        coverage_mode: PreciseCoverageMode,
    ) -> &'static str {
        match coverage_mode {
            PreciseCoverageMode::Full => "precise",
            PreciseCoverageMode::Partial => "precise_partial",
            PreciseCoverageMode::None => "heuristic",
        }
    }

    /// Unresolved occurrences make the result partial even with full artifact coverage.
    pub(in crate::mcp::server) fn precision_with_open_places(
        coverage_mode: PreciseCoverageMode,
        open_places: Option<usize>,
    ) -> &'static str {
        match open_places {
            Some(1..) => "precise_partial",
            _ => Self::precise_resolution_precision(coverage_mode),
        }
    }

    pub(in crate::mcp::server) fn precise_match_precision(
        coverage_mode: PreciseCoverageMode,
    ) -> &'static str {
        match coverage_mode {
            PreciseCoverageMode::Full => "precise",
            PreciseCoverageMode::Partial => "precise_partial",
            PreciseCoverageMode::None => "heuristic",
        }
    }

    fn precise_note_metadata(
        coverage_mode: PreciseCoverageMode,
        stats: &PreciseIngestStats,
    ) -> serde_json::Value {
        json!({
            "coverage": coverage_mode.as_str(),
            "candidate_directories": Self::bounded_text_values(&stats.candidate_directories),
            "discovered_artifacts": Self::bounded_text_values(&stats.discovered_artifacts),
            "artifacts_discovered": stats.artifacts_discovered,
            "artifacts_discovered_bytes": stats.artifacts_discovered_bytes,
            "artifacts_ingested": stats.artifacts_ingested,
            "artifacts_ingested_bytes": stats.artifacts_ingested_bytes,
            "artifacts_failed": stats.artifacts_failed,
            "artifacts_failed_bytes": stats.artifacts_failed_bytes,
            "failed_artifacts": Self::precise_failure_note_entries(stats),
        })
    }

    pub(in crate::mcp::server) fn precise_note_with_count(
        coverage_mode: PreciseCoverageMode,
        stats: &PreciseIngestStats,
        count_key: &str,
        count: usize,
    ) -> serde_json::Value {
        let mut precise = Self::precise_note_metadata(coverage_mode, stats);
        precise[count_key] = json!(count);
        precise
    }

    pub(in crate::mcp::server) fn push_precise_failure_sample(
        stats: &mut PreciseIngestStats,
        artifact_label: impl Into<String>,
        stage: &str,
        detail: impl AsRef<str>,
    ) {
        if stats.failed_artifacts.len() >= Self::PRECISE_FAILURE_SAMPLE_LIMIT {
            return;
        }

        let artifact_label = artifact_label.into();
        stats.failed_artifacts.push(PreciseArtifactFailureSample {
            artifact_label: Self::bounded_text(&artifact_label),
            stage: stage.to_owned(),
            detail: Self::bounded_text(detail.as_ref()),
        });
    }

    fn precise_failure_note_entries(stats: &PreciseIngestStats) -> Vec<Value> {
        stats
            .failed_artifacts
            .iter()
            .map(|sample| {
                json!({
                    "artifact_label": sample.artifact_label,
                    "stage": sample.stage,
                    "detail": sample.detail,
                })
            })
            .collect()
    }

    fn bounded_text_values(values: &[String]) -> Vec<String> {
        values
            .iter()
            .map(|value| Self::bounded_text(value))
            .collect::<Vec<_>>()
    }

    /// Infer implementations from language-specific declarations. A SCIP receiver
    /// can rule out a Rust namesake without making the remaining matches precise.
    pub(in crate::mcp::server) fn heuristic_implementation_matches_from_symbols(
        target_symbol: &SymbolDefinition,
        target_corpus: &RepositorySymbolCorpus,
        target_root: &Path,
        graph: &SymbolGraph,
        precise_targets: &[PreciseSymbolRecord],
    ) -> Vec<ImplementationMatch> {
        match heuristic_implementation_strategy(target_symbol.language) {
            Some(HeuristicImplementationStrategy::RustImplBlocks) => {
                Self::heuristic_rust_implementation_matches_from_symbols(
                    target_symbol,
                    target_corpus,
                    target_root,
                    graph,
                    precise_targets,
                )
            }
            Some(HeuristicImplementationStrategy::PhpDeclarationRelations) => {
                Self::heuristic_php_implementation_matches_from_symbols(
                    target_symbol,
                    target_corpus,
                    target_root,
                )
            }
            Some(HeuristicImplementationStrategy::BloodImplsAndLayers) => {
                let Some(target_index) = target_corpus.symbol_index(target_symbol.stable_id) else {
                    return Vec::new();
                };
                let candidates = blood_implementation_candidates(
                    target_index,
                    &target_corpus.symbols,
                    &target_corpus.symbols_by_relative_path,
                    &target_corpus.canonical_symbol_names,
                    &target_corpus.container_symbol_index_by_index,
                    |path| {
                        Self::navigation_path_within_root(target_root, path)
                            .then(|| workspace_file::read_to_string(target_root, path).ok())
                            .flatten()
                    },
                );
                Self::implementation_matches_from_candidates(candidates, target_corpus, target_root)
            }
            None => Vec::new(),
        }
    }

    fn heuristic_rust_implementation_matches_from_symbols(
        target_symbol: &SymbolDefinition,
        target_corpus: &RepositorySymbolCorpus,
        target_root: &Path,
        graph: &SymbolGraph,
        precise_targets: &[PreciseSymbolRecord],
    ) -> Vec<ImplementationMatch> {
        let mut candidates = if target_corpus.rust_implementation_facts.is_empty() {
            heuristic_rust_implementation_candidates(target_symbol, &target_corpus.symbols)
        } else {
            let indexed = rust_implementation_candidates_from_facts(
                target_symbol,
                &target_corpus.symbols,
                &target_corpus.rust_implementation_facts,
            );
            if indexed.is_empty() {
                heuristic_rust_implementation_candidates(target_symbol, &target_corpus.symbols)
            } else {
                indexed
            }
        };
        // An index can resolve the receiver without recording an implementation edge.
        // Missing or ambiguous receiver evidence must not suppress the fallback.
        if target_symbol.kind != SymbolKind::Trait && !precise_targets.is_empty() {
            // In `impl<T> Trait for path::Widget<T>`, only `Widget` identifies the receiver.
            let receiver = |item: frigg_syntax::Node<'_>| {
                if item.kind() != "impl_item" {
                    return None;
                }
                let mut ty = item.child_by_field_name("type")?;
                if ty.kind() == "generic_type" {
                    ty = ty.child_by_field_name("type")?;
                }
                if ty.kind() == "scoped_type_identifier" {
                    ty = ty.child_by_field_name("name")?;
                }
                (ty.kind() == "type_identifier").then(|| (item.start_byte(), ty.start_position()))
            };
            let repository = &target_corpus.repository_id;
            let mut path = String::new();
            let mut receivers = BTreeMap::new();
            candidates.retain(|candidate| {
                let symbol = candidate.source_symbol;
                let relative = Self::relative_display_path(target_root, &symbol.path);
                if path != relative {
                    path = relative;
                    receivers.clear();
                    if graph.has_precise_file(repository, &path)
                        && let Some(source) = target_corpus.source_within_root(&symbol.path)
                        && let Ok(mut parser) =
                            crate::languages::parser_for_path(symbol.language, &symbol.path)
                        && let Some(tree) = parser.parse(&source)
                    {
                        receivers.extend(tree.root_node().descendants().filter_map(receiver));
                    }
                }
                let Some(at) = receivers.get(&symbol.span.start_byte) else {
                    return true;
                };
                let found = graph.precise_symbols_at_location(
                    repository,
                    &path,
                    at.row + 1,
                    Some(at.column + 1),
                );
                let [receiver] = found.as_slice() else {
                    return true;
                };
                Self::precise_symbol_label(receiver) != target_symbol.name
                    || precise_targets
                        .iter()
                        .any(|target| target.symbol == receiver.symbol)
            });
        }
        Self::implementation_matches_from_candidates(candidates, target_corpus, target_root)
    }

    fn implementation_matches_from_candidates(
        candidates: Vec<ImplementationMatchCandidate<'_>>,
        target_corpus: &RepositorySymbolCorpus,
        target_root: &Path,
    ) -> Vec<ImplementationMatch> {
        let matches = candidates
            .into_iter()
            .map(|candidate| {
                let (container, signature) = Self::symbol_context_for_stable_id(
                    target_corpus,
                    candidate.source_symbol.stable_id,
                );
                ImplementationMatch {
                    match_id: None,
                    target_ref: None,
                    stable_symbol_id: Some(candidate.source_symbol.stable_id.to_string()),
                    symbol: candidate.symbol,
                    kind: Self::display_symbol_kind(candidate.source_symbol.kind.as_str()),
                    repository_id: target_corpus.repository_id.clone(),
                    path: Self::relative_display_path(target_root, &candidate.source_symbol.path),
                    line: candidate.source_symbol.line,
                    column: candidate.source_symbol.span.start_column,
                    relation: Some(candidate.relation.to_owned()),
                    container,
                    signature,
                    precision: Some("heuristic".to_owned()),
                    fallback_reason: Some(candidate.fallback_reason.to_owned()),
                    follow_up_structural: Vec::new(),
                }
            })
            .collect::<Vec<_>>();

        Self::dedup_sorted_implementation_matches(matches)
    }

    fn heuristic_php_implementation_matches_from_symbols(
        target_symbol: &SymbolDefinition,
        target_corpus: &RepositorySymbolCorpus,
        target_root: &Path,
    ) -> Vec<ImplementationMatch> {
        let mut matches = Vec::new();
        for (source_symbol_index, relation) in php_heuristic_implementation_candidates_for_target(
            target_symbol,
            &target_corpus.php_evidence_by_relative_path,
            &target_corpus.symbols,
            &target_corpus.symbols_by_relative_path,
            target_corpus.symbols_by_name(),
        ) {
            let source_symbol = &target_corpus.symbols[source_symbol_index];
            if source_symbol.stable_id == target_symbol.stable_id {
                continue;
            }

            let (container, signature) =
                Self::symbol_context_for_stable_id(target_corpus, source_symbol.stable_id);
            matches.push(ImplementationMatch {
                match_id: None,
                target_ref: None,
                stable_symbol_id: Some(source_symbol.stable_id.to_string()),
                symbol: source_symbol.name.clone(),
                kind: Self::display_symbol_kind(source_symbol.kind.as_str()),
                repository_id: target_corpus.repository_id.clone(),
                path: Self::relative_display_path(target_root, &source_symbol.path),
                line: source_symbol.line,
                column: source_symbol.span.start_column,
                relation: Some(RelationKind::as_str(relation).to_owned()),
                container,
                signature,
                precision: Some("heuristic".to_owned()),
                fallback_reason: Some("precise_absent".to_owned()),
                follow_up_structural: Vec::new(),
            });
        }

        Self::dedup_sorted_implementation_matches(matches)
    }

    fn dedup_sorted_implementation_matches(
        mut matches: Vec<ImplementationMatch>,
    ) -> Vec<ImplementationMatch> {
        Self::sort_implementation_matches(&mut matches);
        matches.dedup_by(|left, right| {
            left.repository_id == right.repository_id
                && left.path == right.path
                && left.line == right.line
                && left.column == right.column
                && left.symbol == right.symbol
                && left.kind == right.kind
                && left.relation == right.relation
                && left.precision == right.precision
                && left.fallback_reason == right.fallback_reason
        });
        matches
    }

    pub(in crate::mcp::server) fn sort_call_hierarchy_matches(matches: &mut [CallHierarchyMatch]) {
        matches.sort_by(|left, right| {
            left.repository_id
                .cmp(&right.repository_id)
                .then(left.path.cmp(&right.path))
                .then(left.line.cmp(&right.line))
                .then(left.column.cmp(&right.column))
                .then(left.source_symbol.cmp(&right.source_symbol))
                .then(left.target_symbol.cmp(&right.target_symbol))
                .then(left.relation.cmp(&right.relation))
                .then(left.call_path.cmp(&right.call_path))
                .then(left.call_line.cmp(&right.call_line))
                .then(left.call_column.cmp(&right.call_column))
                .then(left.call_end_line.cmp(&right.call_end_line))
                .then(left.call_end_column.cmp(&right.call_end_column))
                .then(left.precision.cmp(&right.precision))
        });
    }
}
