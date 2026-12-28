//! `go_to_definition` and `find_declarations` shared resolution and response assembly.
//!
//! Shared resolution and response assembly for definition and declaration location tools.

use super::*;
use crate::mcp::types::{
    DocumentSymbolsParams, NextActionRole, NextActionTarget, ResultUnit, canonical_next_action,
};

fn error_code_tag(error: &ErrorData) -> Option<&str> {
    error
        .data
        .as_ref()
        .and_then(|value| value.get("error_code"))
        .and_then(|value| value.as_str())
}

fn route_definition_name_regex(route_name: &str) -> Option<regex::Regex> {
    if route_name.is_empty()
        || route_name.contains('\n')
        || route_name.contains('\r')
        || route_name.contains('*')
    {
        return None;
    }

    let escaped = regex::escape(route_name);
    regex::Regex::new(&format!(
        r#"->\s*name\s*\(\s*(?:"(?P<double>{escaped})"|'(?P<single>{escaped})')\s*\)"#
    ))
    .ok()
}

struct SelectedNavigationLocationArgs {
    display_symbol: String,
    path: String,
    line: usize,
    column: usize,
    kind: Option<String>,
    precision: Option<String>,
}

/// The answer of [`FriggMcpServer::answer_at_place`], and what it says about its source.
struct PlaceAnswer {
    response: GoToDefinitionResponse,
    /// The repository, if the answer is only about one.
    repository_id: Option<String>,
    precise_symbol: Option<String>,
    precision: String,
    resolution_source: &'static str,
    precise_artifacts_ingested: usize,
    precise_artifacts_failed: usize,
}

impl FriggMcpServer {
    fn selected_target_navigation_location(
        target_corpus: &RepositorySymbolCorpus,
        target_root: &Path,
        target_symbol: &SymbolDefinition,
        args: SelectedNavigationLocationArgs,
    ) -> NavigationLocation {
        let (container, signature) =
            Self::symbol_context_for_stable_id(target_corpus, &target_symbol.stable_id);
        NavigationLocation {
            match_id: None,
            target_ref: None,
            stable_symbol_id: Some(target_symbol.stable_id.clone()),
            symbol: args.display_symbol,
            repository_id: target_corpus.repository_id.clone(),
            path: if args.path.is_empty() {
                Self::relative_display_path(target_root, &target_symbol.path)
            } else {
                args.path
            },
            line: args.line,
            column: args.column,
            kind: args.kind,
            container,
            signature,
            precision: args.precision,
            follow_up_structural: Vec::new(),
        }
    }

    fn route_helper_definition_matches(
        corpora: &[Arc<RepositorySymbolCorpus>],
        route_name: &str,
        include_follow_up_structural: bool,
        limit: usize,
    ) -> Vec<NavigationLocation> {
        let Some(route_name_regex) = route_definition_name_regex(route_name) else {
            return Vec::new();
        };

        let mut matches = Vec::new();
        for corpus in corpora {
            let mut corpus_matches = Vec::new();
            for path in &corpus.source_paths {
                if supported_language_for_path(path, LanguageCapability::StructuralSearch)
                    != Some(SymbolLanguage::Php)
                {
                    continue;
                }

                let relative_path = Self::relative_display_path(&corpus.root, path);
                if !relative_path.starts_with("routes/") {
                    continue;
                }

                if !Self::navigation_path_within_root(&corpus.root, path) {
                    continue;
                }

                let Ok(source) = fs::read_to_string(path) else {
                    continue;
                };

                for capture in route_name_regex.captures_iter(&source) {
                    let Some(route_literal) =
                        capture.name("single").or_else(|| capture.name("double"))
                    else {
                        continue;
                    };
                    let (line, column) =
                        crate::indexer::line_column_for_offset(&source, route_literal.start());
                    corpus_matches.push(NavigationLocation {
                        match_id: None,
                        target_ref: None,
                        stable_symbol_id: None,
                        symbol: route_name.to_owned(),
                        repository_id: corpus.repository_id.clone(),
                        path: relative_path.clone(),
                        line,
                        column,
                        kind: Some("route".to_owned()),
                        container: None,
                        signature: None,
                        precision: Some("heuristic".to_owned()),
                        follow_up_structural: Vec::new(),
                    });
                }
            }

            if include_follow_up_structural {
                Self::populate_navigation_location_follow_up_structural(
                    &corpus.root,
                    &mut corpus_matches,
                );
            }
            matches.extend(corpus_matches);
        }

        Self::sort_navigation_locations(&mut matches);
        matches.dedup_by(|left, right| {
            left.repository_id == right.repository_id
                && left.path == right.path
                && left.line == right.line
                && left.column == right.column
                && left.symbol == right.symbol
                && left.kind == right.kind
                && left.precision == right.precision
        });
        if matches.len() > limit {
            matches.truncate(limit);
        }
        matches
    }

    /// What a place refers to, as far as this is known without a search for symbols with the same
    /// name. `go_to_definition` and `find_declarations` both ask this first, so that they agree.
    /// Also returns the precise data that it loaded.
    fn answer_at_place(
        &self,
        corpora: &[Arc<RepositorySymbolCorpus>],
        (path, line, column): (&str, usize, Option<usize>),
        location_hint: Option<&NavigationLocationTokenHint>,
        include_follow_up_structural: bool,
        freshness_basis: &Value,
    ) -> Result<(Option<CachedPreciseGraph>, Option<PlaceAnswer>), ErrorData> {
        let resource_budgets = self.find_references_resource_budgets();
        let respond = |matches: Vec<NavigationLocation>,
                       mode: NavigationMode,
                       target_selection: NavigationTargetSelectionSummary,
                       metadata: Value| {
            let metadata = Self::metadata_with_freshness_basis(metadata, freshness_basis);
            let (metadata, note) = Self::metadata_note_pair(metadata);
            GoToDefinitionResponse {
                completeness: Self::navigation_completeness(
                    ResultUnit::Definition,
                    matches.len(),
                    Some(matches.len()),
                    mode,
                    false,
                    None,
                ),
                matches,
                result_handle: None,
                handle_scope: None,
                handle_expires: None,
                mode,
                target_selection: Some(target_selection),
                metadata,
                note,
                location_warning: None,
                ambiguous_location: None,
                recovery: RecoveryFields::default(),
            }
        };

        let helper =
            location_hint.filter(|hint| hint.resolution_source == "location_token_php_helper");
        if let Some(token_hint) = helper {
            if let Some(helper_kind) = token_hint.helper_kind
                && let Some(target) = self.select_direct_precise_navigation_target_for_php_helper(
                    corpora,
                    &token_hint.symbol_query,
                    helper_kind,
                    resource_budgets,
                )?
            {
                let mut matches = Self::direct_precise_definition_matches_for_target(
                    &target,
                    &token_hint.symbol_query,
                );
                if include_follow_up_structural {
                    Self::populate_navigation_location_follow_up_structural(
                        &target.root,
                        &mut matches,
                    );
                }
                if !matches.is_empty() {
                    let precision = Self::precise_resolution_precision(target.coverage_mode);
                    let precise_symbol = target.precise_target.symbol.clone();
                    let metadata = json!({
                        "precision": precision,
                        "heuristic": false,
                        "target_precise_symbol": precise_symbol,
                        "resolution_source": token_hint.resolution_source,
                        "precise": Self::precise_note_with_count(
                            target.coverage_mode,
                            &target.ingest_stats,
                            "definition_count",
                            matches.len(),
                        )
                    });
                    let selection = Self::navigation_target_selection_summary_for_direct(
                        &token_hint.symbol_query,
                        Some(precise_symbol.clone()),
                        token_hint.resolution_source,
                    );
                    let mode = Self::navigation_mode_from_precision_label(Some(precision));
                    let answer = PlaceAnswer {
                        response: respond(matches, mode, selection, metadata),
                        repository_id: None,
                        precise_symbol: Some(precise_symbol),
                        precision: precision.to_owned(),
                        resolution_source: token_hint.resolution_source,
                        precise_artifacts_ingested: target.ingest_stats.artifacts_ingested,
                        precise_artifacts_failed: target.ingest_stats.artifacts_failed,
                    };
                    return Ok((None, Some(answer)));
                }
            }

            if token_hint.helper_kind == Some(NavigationPhpHelperKind::Route) {
                let matches = Self::route_helper_definition_matches(
                    corpora,
                    &token_hint.symbol_query,
                    include_follow_up_structural,
                    usize::MAX,
                );
                if !matches.is_empty() {
                    let resolution_source = "location_token_php_helper_route_source";
                    let metadata = json!({
                        "precision": "heuristic",
                        "heuristic": true,
                        "fallback_reason": "route_helper_source",
                        "resolution_source": resolution_source,
                        "helper_kind": "route",
                        "target_route_name": token_hint.symbol_query,
                    });
                    let selection = Self::navigation_target_selection_summary_for_direct(
                        &token_hint.symbol_query,
                        None,
                        resolution_source,
                    );
                    let mode = NavigationMode::HeuristicNoPrecise;
                    let answer = PlaceAnswer {
                        response: respond(matches, mode, selection, metadata),
                        repository_id: None,
                        precise_symbol: None,
                        precision: "heuristic".to_owned(),
                        resolution_source,
                        precise_artifacts_ingested: 0,
                        precise_artifacts_failed: 0,
                    };
                    return Ok((None, Some(answer)));
                }
            }
        }

        let [corpus] = corpora else {
            return Ok((None, None));
        };
        let precise_graph = self.precise_graph_for_corpus(corpus, resource_budgets).ok();
        let found = precise_graph.clone().and_then(|precise_graph| {
            Self::try_precise_definition_fast_path(
                corpus,
                precise_graph,
                path,
                line,
                column,
                include_follow_up_structural,
                usize::MAX,
                freshness_basis,
            )
        });
        let Some((Json(mut response), repository_id, precise_symbol, precision)) = found else {
            return Ok((precise_graph, None));
        };
        let resolution_source = "location_precise_cache";
        response.target_selection = Some(Self::navigation_target_selection_summary_for_direct(
            location_hint.map_or(precise_symbol.as_str(), |hint| hint.symbol_query.as_str()),
            Some(precise_symbol.clone()),
            resolution_source,
        ));
        let answer = PlaceAnswer {
            response,
            repository_id: Some(repository_id),
            precise_symbol: Some(precise_symbol),
            precision,
            resolution_source,
            precise_artifacts_ingested: 0,
            precise_artifacts_failed: 0,
        };
        Ok((precise_graph, Some(answer)))
    }

    fn declarations_of(definitions: GoToDefinitionResponse) -> FindDeclarationsResponse {
        let mut metadata = definitions.metadata.map_or_else(|| json!({}), Value::from);
        metadata["declaration_mode"] = json!("definition_anchor_v1");
        if let Some(precise) = metadata.get_mut("precise").and_then(Value::as_object_mut)
            && let Some(count) = precise.remove("definition_count")
        {
            precise.insert("declaration_count".to_owned(), count);
        }
        let (metadata, note) = Self::metadata_note_pair(metadata);
        let count = definitions.matches.len();
        FindDeclarationsResponse {
            completeness: Self::navigation_completeness(
                ResultUnit::Declaration,
                count,
                Some(count),
                definitions.mode,
                false,
                None,
            ),
            matches: definitions.matches,
            result_handle: None,
            mode: definitions.mode,
            target_selection: definitions.target_selection,
            metadata,
            note,
            recovery: RecoveryFields::default(),
        }
    }

    /// Resolve definition anchors. Path+line without `symbol` always sets `ambiguous_location`
    /// and a soft warning; prefer `symbol=` (column only when the hit includes a real span).
    pub(in crate::mcp::server) async fn go_to_definition_impl(
        &self,
        mut params: GoToDefinitionParams,
    ) -> Result<Json<GoToDefinitionResponse>, ErrorData> {
        struct GoToDefinitionExecution {
            result: Result<Json<GoToDefinitionResponse>, ErrorData>,
            provenance_result: Result<(), ErrorData>,
        }

        let has_symbol = params
            .symbol
            .as_ref()
            .is_some_and(|symbol| !symbol.trim().is_empty());
        let has_location = params
            .path
            .as_ref()
            .is_some_and(|path| !path.trim().is_empty())
            && params.line.is_some();
        Self::validate_navigation_target_inputs(
            params.target.as_ref(),
            params.symbol.as_deref(),
            params.path.as_deref(),
            params.line,
            params.column,
        )?;
        params.repository_id = self.navigation_target_repository_hint(
            params.target.as_ref(),
            params.repository_id.as_deref(),
        )?;
        let page_limit = self.navigation_page_limit(params.limit)?;
        if params.target.is_none() && !has_symbol && !has_location {
            let response = GoToDefinitionResponse {
                completeness: Self::navigation_completeness(
                    ResultUnit::Definition,
                    0,
                    Some(0),
                    NavigationMode::UnavailableNoPrecise,
                    false,
                    None,
                ),
                matches: Vec::new(),
                result_handle: None,
                handle_scope: None,
                handle_expires: None,
                mode: NavigationMode::UnavailableNoPrecise,
                target_selection: None,
                metadata: None,
                note: None,
                location_warning: None,
                ambiguous_location: None,
                recovery: RecoveryFields::empty_go_to_definition(),
            };
            return Ok(Json(self.present_go_to_definition_response(
                response,
                params.response_mode,
                &[],
            )));
        }

        let (resume_offset, continuation_binding) = self
            .navigation_continuation_context(
                "go_to_definition",
                &params,
                params.repository_id.clone(),
                ResultUnit::Definition,
            )
            .await?;

        let execution_context =
            self.read_only_tool_execution_context("go_to_definition", params.repository_id.clone());
        let execution_context_for_blocking = execution_context.clone();
        let resource_budgets = self.find_references_resource_budgets();
        let params_for_blocking = params.clone();
        let server = self.clone();
        let execution = self
            .run_read_only_tool_blocking(&execution_context, move || {
                let mut scoped_repository_ids: Vec<String> = Vec::new();
                let mut selected_symbol_id: Option<String> = None;
                let mut selected_precise_symbol: Option<String> = None;
                let mut resolution_precision: Option<String> = None;
                let mut resolution_source: Option<String> = None;
                let mut target_selection_candidate_count = 0usize;
                let mut target_selection_same_rank_count = 0usize;
                let mut effective_limit: Option<usize> = None;
                let mut precise_artifacts_ingested = 0usize;
                let mut precise_artifacts_failed = 0usize;
                let mut match_count = 0usize;
                let mut held_corpora = Vec::new();
                let result = (|| -> Result<Json<GoToDefinitionResponse>, ErrorData> {
                    let limit = usize::MAX;
                    let include_follow_up_structural =
                        params_for_blocking.include_follow_up_structural == Some(true);
                    effective_limit = Some(page_limit);
                    let scoped_execution_context = server.scoped_read_only_tool_execution_context(
                        execution_context_for_blocking.tool_name,
                        execution_context_for_blocking.repository_hint.clone(),
                        RepositoryResponseCacheFreshnessMode::ManifestOnly,
                    )?;
                    let cache_freshness = scoped_execution_context.cache_freshness.clone();

                    let response = if params_for_blocking.symbol.is_none() {
                        if let (Some(path), Some(line)) = (
                            params_for_blocking.path.as_deref(),
                            params_for_blocking.line,
                        ) {
                            let corpora = server.collect_repository_symbol_corpora(
                                params_for_blocking.repository_id.as_deref(),
                            )?;
                            held_corpora = corpora.clone();
                            scoped_repository_ids = corpora
                                .iter()
                                .map(|corpus| corpus.repository_id.clone())
                                .collect::<Vec<_>>();

                            let location_hint = params_for_blocking.column.and_then(|column| {
                                Self::navigation_symbol_query_token_from_location(
                                    &corpora,
                                    params_for_blocking.repository_id.as_deref(),
                                    path,
                                    line,
                                    column,
                                )
                            });

                            // What follows uses the same data, because Frigg can finish its own
                            // index in between.
                            let (precise_graph, answer) = server.answer_at_place(
                                &corpora,
                                (path, line, params_for_blocking.column),
                                location_hint.as_ref(),
                                include_follow_up_structural,
                                &cache_freshness.basis,
                            )?;
                            if let Some(answer) = answer {
                                if let Some(repository_id) = answer.repository_id {
                                    scoped_repository_ids = vec![repository_id];
                                }
                                selected_precise_symbol = answer.precise_symbol;
                                resolution_source = Some(answer.resolution_source.to_owned());
                                resolution_precision = Some(answer.precision);
                                precise_artifacts_ingested = answer.precise_artifacts_ingested;
                                precise_artifacts_failed = answer.precise_artifacts_failed;
                                match_count = answer.response.matches.len();
                                Json(answer.response)
                            } else {
                                let resolved_target =
                                    Self::resolve_navigation_target_from_location_hint(
                                        &corpora,
                                        path,
                                        line,
                                        params_for_blocking.column,
                                        params_for_blocking.repository_id.as_deref(),
                                        location_hint,
                                    )?;
                                resolution_source =
                                    Some(resolved_target.resolution_source.to_owned());
                                let symbol_query = resolved_target.symbol_query;
                                let target_selection = Some(
                                    Self::navigation_target_selection_summary_for_selection(
                                        &corpora,
                                        &symbol_query,
                                        &resolved_target.selection,
                                        resolved_target.resolution_source,
                                    ),
                                );
                                let target_resolution = match resolved_target.selection {
                                    NavigationTargetSelection::Resolved(target_resolution) => {
                                        target_resolution
                                    }
                                    NavigationTargetSelection::DisambiguationRequired(_) => {
                                        let metadata = json!({
                                            "precision": "unavailable",
                                            "heuristic": false,
                                            "disambiguation_required": true,
                                            "resolution_source": resolution_source.clone(),
                                            "target_selection": Self::navigation_target_selection_summary_value(
                                                target_selection
                                                    .as_ref()
                                                    .expect("target selection summary should be present"),
                                            ),
                                        });
                                        let metadata = Self::metadata_with_freshness_basis(
                                            metadata,
                                            &cache_freshness.basis,
                                        );
                                        let (metadata, note) = Self::metadata_note_pair(metadata);
                                        return Ok(Json(GoToDefinitionResponse {
                                            completeness: FriggMcpServer::navigation_completeness(
                                                ResultUnit::Definition,
                                                0,
                                                Some(0),
                                                NavigationMode::UnavailableNoPrecise,
                                                false,
                                                None,
                                            ),
                                            matches: Vec::new(),
                                            result_handle: None,
                    handle_scope: None,
                    handle_expires: None,
                                            mode: NavigationMode::UnavailableNoPrecise,
                                            target_selection,
                                            metadata,
                                            note,
                    location_warning: None,
                    ambiguous_location: None,
                    recovery: RecoveryFields::default(),
                }));
                                    }
                                };
                                target_selection_candidate_count =
                                    target_resolution.candidate_count;
                                target_selection_same_rank_count =
                                    target_resolution.selected_rank_candidate_count;
                                let target = target_resolution.candidate;
                                selected_symbol_id = Some(target.symbol.stable_id.clone());
                                let target_corpus = target_resolution.corpus;

                                let cached_precise_graph = server.precise_graph_for_symbol(
                                    precise_graph,
                                    target_corpus.as_ref(),
                                    &target.symbol,
                                    resource_budgets,
                                )?;
                                let precise_coverage = cached_precise_graph.coverage_mode;
                                let graph = cached_precise_graph.graph;
                                precise_artifacts_ingested =
                                    cached_precise_graph.ingest_stats.artifacts_ingested;
                                precise_artifacts_failed =
                                    cached_precise_graph.ingest_stats.artifacts_failed;
                                let is_guess = Self::is_guess_beside_precise_index(
                                    graph.as_ref(),
                                    target_corpus.as_ref(),
                                    &target.symbol,
                                    Some(path),
                                    Some(line),
                                    params_for_blocking.column,
                                    resolution_source.as_deref(),
                                );
                                let precise_target =
                                    Self::select_precise_symbol_for_resolved_target(
                                        graph.as_ref(),
                                        &target_corpus.repository_id,
                                        &target.root,
                                        &symbol_query,
                                        &target.symbol,
                                    )
                                    .filter(|_| !is_guess);
                                if let Some(precise_target) = &precise_target {
                                    selected_precise_symbol = Some(precise_target.symbol.clone());
                                }

                                let mut precise_matches = precise_target
                                    .as_ref()
                                    .map(|precise_target| {
                                        graph
                                            .precise_definitions_for_symbol(&target_corpus.repository_id, &precise_target.symbol)
                                            .into_iter()
                                            .map(|occurrence| {
                                                Self::selected_target_navigation_location(
                                                    target_corpus.as_ref(),
                                                    &target.root,
                                                    &target.symbol,
                                                    SelectedNavigationLocationArgs {
                                                        display_symbol: if precise_target
                                                            .display_name
                                                            .is_empty()
                                                        {
                                                            target.symbol.name.clone()
                                                        } else {
                                                            precise_target.display_name.clone()
                                                        },
                                                        path: Self::canonicalize_navigation_path(
                                                            &target.root,
                                                            &occurrence.path,
                                                        ),
                                                        line: occurrence.range.start_line,
                                                        column: occurrence.range.start_column,
                                                        kind: Self::display_symbol_kind(
                                                            &precise_target.kind,
                                                        ),
                                                        precision: Some(
                                                            Self::precise_match_precision(
                                                                precise_coverage,
                                                            )
                                                            .to_owned(),
                                                        ),
                                                    },
                                                )
                                            })
                                            .collect::<Vec<_>>()
                                    })
                                    .unwrap_or_default();
                                Self::sort_navigation_locations(&mut precise_matches);
                                if precise_matches.len() > limit {
                                    precise_matches.truncate(limit);
                                }
                                if include_follow_up_structural {
                                    Self::populate_navigation_location_follow_up_structural(
                                        &target.root,
                                        &mut precise_matches,
                                    );
                                }

                                if !precise_matches.is_empty() {
                                    let precision =
                                        Self::precise_resolution_precision(precise_coverage);
                                    resolution_precision = Some(precision.to_owned());
                                    match_count = precise_matches.len();
                                    let target_selection = Some(
                                        Self::navigation_target_selection_summary_for_direct(
                                            &symbol_query,
                                            selected_precise_symbol.clone(),
                                            "symbol_precise_direct",
                                        ),
                                    );
                                    let metadata = json!({
                                        "precision": precision,
                                        "heuristic": false,
                                        "target_symbol_id": target.symbol.stable_id.clone(),
                                        "target_precise_symbol": selected_precise_symbol.clone(),
                                        "resolution_source": resolution_source.clone(),
                                        "target_selection": Self::navigation_target_selection_note(
                                            &symbol_query,
                                            &target,
                                            target_selection_candidate_count,
                                            target_selection_same_rank_count,
                                        ),
                                        "precise": Self::precise_note_with_count(
                                            precise_coverage,
                                            &cached_precise_graph.ingest_stats,
                                            "definition_count",
                                            precise_matches.len(),
                                        )
                                    });
                                    let metadata = Self::metadata_with_freshness_basis(
                                        metadata,
                                        &cache_freshness.basis,
                                    );
                                    let (metadata, note) = Self::metadata_note_pair(metadata);
                                    Json(GoToDefinitionResponse {
                                        completeness: FriggMcpServer::navigation_completeness(
                                            ResultUnit::Definition,
                                            precise_matches.len(),
                                            Some(precise_matches.len()),
                                            FriggMcpServer::navigation_mode_from_precision_label(Some(precision)),
                                            false,
                                            None,
                                        ),
                                        matches: precise_matches,
                                        result_handle: None,
                    handle_scope: None,
                    handle_expires: None,
                                        mode: FriggMcpServer::navigation_mode_from_precision_label(
                                            Some(precision),
                                        ),
                                        target_selection: target_selection.clone(),
                                        metadata,
                                        note,
                    location_warning: None,
                    ambiguous_location: None,
                    recovery: RecoveryFields::default(),
                })
                                } else {
                                    let mut matches = vec![Self::selected_target_navigation_location(
                                        target_corpus.as_ref(),
                                        &target.root,
                                        &target.symbol,
                                        SelectedNavigationLocationArgs {
                                            display_symbol: target.symbol.name.clone(),
                                            path: String::new(),
                                            line: target.symbol.line,
                                            column: 1,
                                            kind: Self::display_symbol_kind(
                                                target.symbol.kind.as_str(),
                                            ),
                                            precision: Some("heuristic".to_owned()),
                                        },
                                    )];
                                    Self::sort_navigation_locations(&mut matches);
                                    if matches.len() > limit {
                                        matches.truncate(limit);
                                    }
                                    if include_follow_up_structural {
                                        Self::populate_navigation_location_follow_up_structural(
                                            &target.root,
                                            &mut matches,
                                        );
                                    }

                                    resolution_precision = Some("heuristic".to_owned());
                                    match_count = matches.len();
                                    let metadata = json!({
                                        "precision": "heuristic",
                                        "heuristic": true,
                                        "fallback_reason": "precise_absent",
                                        "precise_absence_reason": Self::precise_absence_reason(
                                            precise_coverage,
                                            &cached_precise_graph.ingest_stats,
                                            0,
                                        ),
                                        "target_symbol_id": target.symbol.stable_id.clone(),
                                        "resolution_source": resolution_source.clone(),
                                        "target_selection": Self::navigation_target_selection_note(
                                            &symbol_query,
                                            &target,
                                            target_selection_candidate_count,
                                            target_selection_same_rank_count,
                                        ),
                                        "precise": Self::precise_note_with_count(
                                            precise_coverage,
                                            &cached_precise_graph.ingest_stats,
                                            "definition_count",
                                            0,
                                        )
                                    });
                                    let metadata = Self::metadata_with_freshness_basis(
                                        metadata,
                                        &cache_freshness.basis,
                                    );
                                    let (metadata, note) = Self::metadata_note_pair(metadata);
                                    Json(GoToDefinitionResponse {
                                        completeness: FriggMcpServer::navigation_completeness(
                                            ResultUnit::Definition,
                                            matches.len(),
                                            Some(matches.len()),
                                            NavigationMode::HeuristicNoPrecise,
                                            false,
                                            None,
                                        ),
                                        matches,
                                        result_handle: None,
                    handle_scope: None,
                    handle_expires: None,
                                        mode: NavigationMode::HeuristicNoPrecise,
                                        target_selection: target_selection.clone(),
                                        metadata,
                                        note,
                    location_warning: None,
                    ambiguous_location: None,
                    recovery: RecoveryFields::default(),
                })
                                }
                            }
                        } else {
                            let corpora = server.collect_repository_symbol_corpora(
                                params_for_blocking.repository_id.as_deref(),
                            )?;
                            held_corpora = corpora.clone();
                            scoped_repository_ids = corpora
                                .iter()
                                .map(|corpus| corpus.repository_id.clone())
                                .collect::<Vec<_>>();

                            let resolved_target = server.resolve_navigation_request(
                                &corpora,
                                params_for_blocking.target.as_ref(),
                                params_for_blocking.symbol.as_deref(),
                                params_for_blocking.path.as_deref(),
                                params_for_blocking.line,
                                params_for_blocking.column,
                                params_for_blocking.repository_id.as_deref(),
                            )?;
                            resolution_source = Some(resolved_target.resolution_source.to_owned());
                            let symbol_query = resolved_target.symbol_query;
                            let target_selection = Some(
                                Self::navigation_target_selection_summary_for_selection(
                                    &corpora,
                                    &symbol_query,
                                    &resolved_target.selection,
                                    resolved_target.resolution_source,
                                ),
                            );
                            let target_resolution = match resolved_target.selection {
                                NavigationTargetSelection::Resolved(target_resolution) => {
                                    target_resolution
                                }
                                NavigationTargetSelection::DisambiguationRequired(_) => {
                                    let metadata = json!({
                                        "precision": "unavailable",
                                        "heuristic": false,
                                        "disambiguation_required": true,
                                        "resolution_source": resolution_source.clone(),
                                        "target_selection": Self::navigation_target_selection_summary_value(
                                            target_selection
                                                .as_ref()
                                                .expect("target selection summary should be present"),
                                        ),
                                    });
                                    let metadata = Self::metadata_with_freshness_basis(
                                        metadata,
                                        &cache_freshness.basis,
                                    );
                                    let (metadata, note) = Self::metadata_note_pair(metadata);
                                    return Ok(Json(GoToDefinitionResponse {
                                        completeness: FriggMcpServer::navigation_completeness(
                                            ResultUnit::Definition,
                                            0,
                                            Some(0),
                                            NavigationMode::UnavailableNoPrecise,
                                            false,
                                            None,
                                        ),
                                        matches: Vec::new(),
                                        result_handle: None,
                    handle_scope: None,
                    handle_expires: None,
                                        mode: NavigationMode::UnavailableNoPrecise,
                                        target_selection,
                                        metadata,
                                        note,
                    location_warning: None,
                    ambiguous_location: None,
                    recovery: RecoveryFields::default(),
                }));
                                }
                            };
                            target_selection_candidate_count =
                                target_resolution.candidate_count;
                            target_selection_same_rank_count =
                                target_resolution.selected_rank_candidate_count;
                            let target = target_resolution.candidate;
                            selected_symbol_id = Some(target.symbol.stable_id.clone());
                            let target_corpus = target_resolution.corpus;

                            let cached_precise_graph = server.precise_graph_for_symbol(
                                resolved_target.precise_graph,
                                target_corpus.as_ref(),
                                &target.symbol,
                                resource_budgets,
                            )?;
                            let precise_coverage = cached_precise_graph.coverage_mode;
                            let graph = cached_precise_graph.graph;
                            precise_artifacts_ingested =
                                cached_precise_graph.ingest_stats.artifacts_ingested;
                            precise_artifacts_failed =
                                cached_precise_graph.ingest_stats.artifacts_failed;
                            let is_guess = Self::is_guess_beside_precise_index(
                                graph.as_ref(),
                                target_corpus.as_ref(),
                                &target.symbol,
                                params_for_blocking.path.as_deref(),
                                params_for_blocking.line,
                                params_for_blocking.column,
                                resolution_source.as_deref(),
                            );
                            let precise_target = Self::select_precise_symbol_for_resolved_target(
                                graph.as_ref(),
                                &target_corpus.repository_id,
                                &target.root,
                                &symbol_query,
                                &target.symbol,
                            )
                                .filter(|_| !is_guess);
                            if let Some(precise_target) = &precise_target {
                                selected_precise_symbol = Some(precise_target.symbol.clone());
                            }

                            let mut precise_matches = precise_target
                                .as_ref()
                                .map(|precise_target| {
                                    graph
                                        .precise_definitions_for_symbol(&target_corpus.repository_id, &precise_target.symbol)
                                        .into_iter()
                                        .map(|occurrence| {
                                            Self::selected_target_navigation_location(
                                                target_corpus.as_ref(),
                                                &target.root,
                                                &target.symbol,
                                                SelectedNavigationLocationArgs {
                                                    display_symbol: if precise_target
                                                        .display_name
                                                        .is_empty()
                                                    {
                                                        target.symbol.name.clone()
                                                    } else {
                                                        precise_target.display_name.clone()
                                                    },
                                                    path: Self::canonicalize_navigation_path(
                                                        &target.root,
                                                        &occurrence.path,
                                                    ),
                                                    line: occurrence.range.start_line,
                                                    column: occurrence.range.start_column,
                                                    kind: Self::display_symbol_kind(
                                                        &precise_target.kind,
                                                    ),
                                                    precision: Some(
                                                        Self::precise_match_precision(
                                                            precise_coverage,
                                                        )
                                                        .to_owned(),
                                                    ),
                                                },
                                            )
                                        })
                                        .collect::<Vec<_>>()
                                })
                                .unwrap_or_default();
                            Self::sort_navigation_locations(&mut precise_matches);
                            if precise_matches.len() > limit {
                                precise_matches.truncate(limit);
                            }
                            if include_follow_up_structural {
                                Self::populate_navigation_location_follow_up_structural(
                                    &target.root,
                                    &mut precise_matches,
                                );
                            }

                            if !precise_matches.is_empty() {
                                let precision =
                                    Self::precise_resolution_precision(precise_coverage);
                                resolution_precision = Some(precision.to_owned());
                                match_count = precise_matches.len();
                                let metadata = json!({
                                    "precision": precision,
                                    "heuristic": false,
                                    "target_symbol_id": target.symbol.stable_id.clone(),
                                    "target_precise_symbol": selected_precise_symbol.clone(),
                                    "resolution_source": resolution_source.clone(),
                                    "target_selection": Self::navigation_target_selection_note(
                                        &symbol_query,
                                        &target,
                                        target_selection_candidate_count,
                                        target_selection_same_rank_count,
                                    ),
                                    "precise": Self::precise_note_with_count(
                                        precise_coverage,
                                        &cached_precise_graph.ingest_stats,
                                        "definition_count",
                                        precise_matches.len(),
                                    )
                                });
                                let metadata = Self::metadata_with_freshness_basis(
                                    metadata,
                                    &cache_freshness.basis,
                                );
                                let (metadata, note) = Self::metadata_note_pair(metadata);
                                Json(GoToDefinitionResponse {
                                    completeness: FriggMcpServer::navigation_completeness(
                                        ResultUnit::Definition,
                                        precise_matches.len(),
                                        Some(precise_matches.len()),
                                        FriggMcpServer::navigation_mode_from_precision_label(Some(precision)),
                                        false,
                                        None,
                                    ),
                                    matches: precise_matches,
                                    result_handle: None,
                    handle_scope: None,
                    handle_expires: None,
                                    mode: FriggMcpServer::navigation_mode_from_precision_label(
                                        Some(precision),
                                    ),
                                    target_selection: target_selection.clone(),
                                    metadata,
                                    note,
                    location_warning: None,
                    ambiguous_location: None,
                    recovery: RecoveryFields::default(),
                })
                            } else {
                                let mut matches = vec![Self::selected_target_navigation_location(
                                    target_corpus.as_ref(),
                                    &target.root,
                                    &target.symbol,
                                    SelectedNavigationLocationArgs {
                                        display_symbol: target.symbol.name.clone(),
                                        path: String::new(),
                                        line: target.symbol.line,
                                        column: 1,
                                        kind: Self::display_symbol_kind(
                                            target.symbol.kind.as_str(),
                                        ),
                                        precision: Some("heuristic".to_owned()),
                                    },
                                )];
                                Self::sort_navigation_locations(&mut matches);
                                if matches.len() > limit {
                                    matches.truncate(limit);
                                }
                                if include_follow_up_structural {
                                    Self::populate_navigation_location_follow_up_structural(
                                        &target.root,
                                        &mut matches,
                                    );
                                }

                                resolution_precision = Some("heuristic".to_owned());
                                match_count = matches.len();
                                let metadata = json!({
                                    "precision": "heuristic",
                                    "heuristic": true,
                                    "fallback_reason": "precise_absent",
                                    "precise_absence_reason": Self::precise_absence_reason(
                                        precise_coverage,
                                        &cached_precise_graph.ingest_stats,
                                        0,
                                    ),
                                    "target_symbol_id": target.symbol.stable_id.clone(),
                                    "resolution_source": resolution_source.clone(),
                                    "target_selection": Self::navigation_target_selection_note(
                                        &symbol_query,
                                        &target,
                                        target_selection_candidate_count,
                                        target_selection_same_rank_count,
                                    ),
                                    "precise": Self::precise_note_with_count(
                                        precise_coverage,
                                        &cached_precise_graph.ingest_stats,
                                        "definition_count",
                                        0,
                                    )
                                });
                                let metadata = Self::metadata_with_freshness_basis(
                                    metadata,
                                    &cache_freshness.basis,
                                );
                                let (metadata, note) = Self::metadata_note_pair(metadata);
                                Json(GoToDefinitionResponse {
                                    completeness: FriggMcpServer::navigation_completeness(
                                        ResultUnit::Definition,
                                        matches.len(),
                                        Some(matches.len()),
                                        NavigationMode::HeuristicNoPrecise,
                                        false,
                                        None,
                                    ),
                                    matches,
                                    result_handle: None,
                    handle_scope: None,
                    handle_expires: None,
                                    mode: NavigationMode::HeuristicNoPrecise,
                                    target_selection: target_selection.clone(),
                                    metadata,
                                    note,
                    location_warning: None,
                    ambiguous_location: None,
                    recovery: RecoveryFields::default(),
                })
                            }
                        }
                    } else {
                        let corpora = server.collect_repository_symbol_corpora(
                            params_for_blocking.repository_id.as_deref(),
                        )?;
                        held_corpora = corpora.clone();
                        scoped_repository_ids = corpora
                            .iter()
                            .map(|corpus| corpus.repository_id.clone())
                            .collect::<Vec<_>>();

                        match server.resolve_navigation_request(
                            &corpora,
                            params_for_blocking.target.as_ref(),
                            params_for_blocking.symbol.as_deref(),
                            params_for_blocking.path.as_deref(),
                            params_for_blocking.line,
                            params_for_blocking.column,
                            params_for_blocking.repository_id.as_deref(),
                        ) {
                            Ok(resolved_target) => {
                                resolution_source =
                                    Some(resolved_target.resolution_source.to_owned());
                                let symbol_query = resolved_target.symbol_query;
                                let target_selection = Some(
                                    Self::navigation_target_selection_summary_for_selection(
                                        &corpora,
                                        &symbol_query,
                                        &resolved_target.selection,
                                        resolved_target.resolution_source,
                                    ),
                                );
                                let target_resolution = match resolved_target.selection {
                                    NavigationTargetSelection::Resolved(target_resolution) => {
                                        target_resolution
                                    }
                                    NavigationTargetSelection::DisambiguationRequired(_) => {
                                        let metadata = json!({
                                            "precision": "unavailable",
                                            "heuristic": false,
                                            "disambiguation_required": true,
                                            "resolution_source": resolution_source.clone(),
                                            "target_selection": Self::navigation_target_selection_summary_value(
                                                target_selection
                                                    .as_ref()
                                                    .expect("target selection summary should be present"),
                                            ),
                                        });
                                        let metadata = Self::metadata_with_freshness_basis(
                                            metadata,
                                            &cache_freshness.basis,
                                        );
                                        let (metadata, note) = Self::metadata_note_pair(metadata);
                                        return Ok(Json(GoToDefinitionResponse {
                                            completeness: FriggMcpServer::navigation_completeness(
                                                ResultUnit::Definition, 0, Some(0),
                                                NavigationMode::UnavailableNoPrecise, false, None,
                                            ),
                                            matches: Vec::new(),
                                            result_handle: None,
                    handle_scope: None,
                    handle_expires: None,
                                            mode: NavigationMode::UnavailableNoPrecise,
                                            target_selection,
                                            metadata,
                                            note,
                    location_warning: None,
                    ambiguous_location: None,
                    recovery: RecoveryFields::default(),
                }));
                                    }
                                };
                                target_selection_candidate_count =
                                    target_resolution.candidate_count;
                                target_selection_same_rank_count =
                                    target_resolution.selected_rank_candidate_count;
                                let target = target_resolution.candidate;
                                selected_symbol_id = Some(target.symbol.stable_id.clone());
                                let target_corpus = target_resolution.corpus;

                                let cached_precise_graph = server.precise_graph_for_symbol(
                                    resolved_target.precise_graph,
                                    target_corpus.as_ref(),
                                    &target.symbol,
                                    resource_budgets,
                                )?;
                                let precise_coverage = cached_precise_graph.coverage_mode;
                                let graph = cached_precise_graph.graph;
                                precise_artifacts_ingested =
                                    cached_precise_graph.ingest_stats.artifacts_ingested;
                                precise_artifacts_failed =
                                    cached_precise_graph.ingest_stats.artifacts_failed;
                                let precise_target = Self::select_precise_symbol_for_resolved_target(
                                    graph.as_ref(),
                                    &target_corpus.repository_id,
                                    &target.root,
                                    &symbol_query,
                                    &target.symbol,
                                );
                                if let Some(precise_target) = &precise_target {
                                    selected_precise_symbol = Some(precise_target.symbol.clone());
                                }

                                let mut precise_matches = precise_target
                                    .as_ref()
                                    .map(|precise_target| {
                                        graph
                                        .precise_definitions_for_symbol(&target_corpus.repository_id, &precise_target.symbol)
                                        .into_iter()
                                        .map(|occurrence| {
                                            Self::selected_target_navigation_location(
                                                target_corpus.as_ref(),
                                                &target.root,
                                                &target.symbol,
                                                SelectedNavigationLocationArgs {
                                                    display_symbol: if precise_target
                                                        .display_name
                                                        .is_empty()
                                                    {
                                                        target.symbol.name.clone()
                                                    } else {
                                                        precise_target.display_name.clone()
                                                    },
                                                    path: Self::canonicalize_navigation_path(
                                                        &target.root,
                                                        &occurrence.path,
                                                    ),
                                                    line: occurrence.range.start_line,
                                                    column: occurrence.range.start_column,
                                                    kind: Self::display_symbol_kind(
                                                        &precise_target.kind,
                                                    ),
                                                    precision: Some(
                                                        Self::precise_match_precision(
                                                            precise_coverage,
                                                        )
                                                        .to_owned(),
                                                    ),
                                                },
                                            )
                                        })
                                        .collect::<Vec<_>>()
                                    })
                                    .unwrap_or_default();
                                Self::sort_navigation_locations(&mut precise_matches);
                                if precise_matches.len() > limit {
                                    precise_matches.truncate(limit);
                                }
                                if include_follow_up_structural {
                                    Self::populate_navigation_location_follow_up_structural(
                                        &target.root,
                                        &mut precise_matches,
                                    );
                                }

                                if !precise_matches.is_empty() {
                                    let precision = Self::precise_resolution_precision(precise_coverage);
                                    resolution_precision = Some(precision.to_owned());
                                    match_count = precise_matches.len();
                                    let metadata = json!({
                                        "precision": precision,
                                        "heuristic": false,
                                        "target_symbol_id": target.symbol.stable_id.clone(),
                                        "target_precise_symbol": selected_precise_symbol.clone(),
                                        "resolution_source": resolution_source.clone(),
                                        "target_selection": Self::navigation_target_selection_note(
                                            &symbol_query,
                                            &target,
                                            target_selection_candidate_count,
                                            target_selection_same_rank_count,
                                        ),
                                        "precise": Self::precise_note_with_count(
                                            precise_coverage,
                                            &cached_precise_graph.ingest_stats,
                                            "definition_count",
                                            precise_matches.len(),
                                        )
                                    });
                                    let metadata = Self::metadata_with_freshness_basis(
                                        metadata,
                                        &cache_freshness.basis,
                                    );
                                    let (metadata, note) = Self::metadata_note_pair(metadata);
                                    Json(GoToDefinitionResponse {
                                        completeness: FriggMcpServer::navigation_completeness(
                                            ResultUnit::Definition, precise_matches.len(), Some(precise_matches.len()),
                                            FriggMcpServer::navigation_mode_from_precision_label(Some(precision)), false, None,
                                        ),
                                        matches: precise_matches,
                                        result_handle: None,
                    handle_scope: None,
                    handle_expires: None,
                                        mode: FriggMcpServer::navigation_mode_from_precision_label(Some(
                                            precision,
                                        )),
                                        target_selection: target_selection.clone(),
                                        metadata,
                                        note,
                    location_warning: None,
                    ambiguous_location: None,
                    recovery: RecoveryFields::default(),
                })
                                } else {
                                    let mut matches = vec![Self::selected_target_navigation_location(
                                        target_corpus.as_ref(),
                                        &target.root,
                                        &target.symbol,
                                        SelectedNavigationLocationArgs {
                                            display_symbol: target.symbol.name.clone(),
                                            path: String::new(),
                                            line: target.symbol.line,
                                            column: 1,
                                            kind: Self::display_symbol_kind(
                                                target.symbol.kind.as_str(),
                                            ),
                                            precision: Some("heuristic".to_owned()),
                                        },
                                    )];
                                    Self::sort_navigation_locations(&mut matches);
                                    if matches.len() > limit {
                                        matches.truncate(limit);
                                    }
                                    if include_follow_up_structural {
                                        Self::populate_navigation_location_follow_up_structural(
                                            &target.root,
                                            &mut matches,
                                        );
                                    }

                                    resolution_precision = Some("heuristic".to_owned());
                                    match_count = matches.len();
                                    let metadata = json!({
                                        "precision": "heuristic",
                                        "heuristic": true,
                                        "fallback_reason": "precise_absent",
                                        "precise_absence_reason": Self::precise_absence_reason(
                                            precise_coverage,
                                            &cached_precise_graph.ingest_stats,
                                            0,
                                        ),
                                        "target_symbol_id": target.symbol.stable_id.clone(),
                                        "resolution_source": resolution_source.clone(),
                                        "target_selection": Self::navigation_target_selection_note(
                                            &symbol_query,
                                            &target,
                                            target_selection_candidate_count,
                                            target_selection_same_rank_count,
                                        ),
                                        "precise": Self::precise_note_with_count(
                                            precise_coverage,
                                            &cached_precise_graph.ingest_stats,
                                            "definition_count",
                                            0,
                                        )
                                    });
                                    let metadata = Self::metadata_with_freshness_basis(
                                        metadata,
                                        &cache_freshness.basis,
                                    );
                                    let (metadata, note) = Self::metadata_note_pair(metadata);
                                    Json(GoToDefinitionResponse {
                                        completeness: FriggMcpServer::navigation_completeness(
                                            ResultUnit::Definition, matches.len(), Some(matches.len()),
                                            NavigationMode::HeuristicNoPrecise, false, None,
                                        ),
                                        matches,
                                        result_handle: None,
                    handle_scope: None,
                    handle_expires: None,
                                        mode: NavigationMode::HeuristicNoPrecise,
                                        target_selection: target_selection.clone(),
                                        metadata,
                                        note,
                    location_warning: None,
                    ambiguous_location: None,
                    recovery: RecoveryFields::default(),
                })
                                }
                            }
                            Err(error) if error_code_tag(&error) == Some("resource_not_found") => {
                                let symbol_query = params_for_blocking
                                    .symbol
                                    .as_deref()
                                    .unwrap_or_default()
                                    .trim()
                                    .to_owned();
                                if let Some(direct_precise_target) = server
                                    .select_direct_precise_navigation_target(
                                        &corpora,
                                        &symbol_query,
                                        resource_budgets,
                                    )?
                                {
                                    resolution_source = Some("symbol_precise_direct".to_owned());
                                    selected_precise_symbol =
                                        Some(direct_precise_target.precise_target.symbol.clone());
                                    precise_artifacts_ingested =
                                        direct_precise_target.ingest_stats.artifacts_ingested;
                                    precise_artifacts_failed =
                                        direct_precise_target.ingest_stats.artifacts_failed;
                                    let mut precise_matches =
                                        Self::direct_precise_definition_matches_for_target(
                                            &direct_precise_target,
                                            &symbol_query,
                                        );
                                    if precise_matches.len() > limit {
                                        precise_matches.truncate(limit);
                                    }
                                    if include_follow_up_structural {
                                        Self::populate_navigation_location_follow_up_structural(
                                            &direct_precise_target.root,
                                            &mut precise_matches,
                                        );
                                    }
                                    let precision = Self::precise_resolution_precision(
                                        direct_precise_target.coverage_mode,
                                    );
                                    resolution_precision = Some(precision.to_owned());
                                    match_count = precise_matches.len();
                                    let target_selection = Some(
                                        Self::navigation_target_selection_summary_for_direct(
                                            &symbol_query,
                                            selected_precise_symbol.clone(),
                                            "symbol_precise_direct",
                                        ),
                                    );
                                    let metadata = json!({
                                        "precision": precision,
                                        "heuristic": false,
                                        "target_precise_symbol": selected_precise_symbol.clone(),
                                        "resolution_source": resolution_source.clone(),
                                        "precise": Self::precise_note_with_count(
                                            direct_precise_target.coverage_mode,
                                            &direct_precise_target.ingest_stats,
                                            "definition_count",
                                            precise_matches.len(),
                                        )
                                    });
                                    let metadata = Self::metadata_with_freshness_basis(
                                        metadata,
                                        &cache_freshness.basis,
                                    );
                                    let (metadata, note) = Self::metadata_note_pair(metadata);
                                    Json(GoToDefinitionResponse {
                                        completeness: FriggMcpServer::navigation_completeness(
                                            ResultUnit::Definition, precise_matches.len(), Some(precise_matches.len()),
                                            FriggMcpServer::navigation_mode_from_precision_label(Some(precision)), false, None,
                                        ),
                                        matches: precise_matches,
                                        result_handle: None,
                    handle_scope: None,
                    handle_expires: None,
                                        mode: FriggMcpServer::navigation_mode_from_precision_label(
                                            Some(precision),
                                        ),
                                        target_selection,
                                        metadata,
                                        note,
                    location_warning: None,
                    ambiguous_location: None,
                    recovery: RecoveryFields::default(),
                })
                                } else {
                                    return Err(error);
                                }
                            }
                            Err(error) => return Err(error),
                        }
                    };

                    Ok(response)
                })();
                let precision_mode = FriggMcpServer::provenance_precision_mode_from_label(
                    resolution_precision.as_deref(),
                );
                let fallback_reason = if precision_mode == WorkloadPrecisionMode::Heuristic {
                    Some(WorkloadFallbackReason::PreciseAbsent)
                } else {
                    None
                };
                let metadata = FriggMcpServer::provenance_normalized_workload_metadata(
                    "go_to_definition",
                    &scoped_repository_ids,
                    precision_mode,
                    fallback_reason,
                    None,
                    None,
                );
                let provenance_result = server.record_provenance_with_outcome_and_metadata(
                    execution_context_for_blocking.tool_name,
                    execution_context_for_blocking.repository_hint.as_deref(),
                    json!({
                        "symbol": params_for_blocking
                            .symbol
                            .as_ref()
                            .map(|symbol| Self::bounded_text(symbol)),
                        "repository_id": execution_context_for_blocking.repository_hint,
                        "path": params_for_blocking
                            .path
                            .as_ref()
                            .map(|path| Self::bounded_text(path)),
                        "line": params_for_blocking.line,
                        "column": params_for_blocking.column,
                        "limit": params_for_blocking.limit,
                        "effective_limit": effective_limit,
                    }),
                    json!({
                        "scoped_repository_ids": scoped_repository_ids,
                        "total_matches": match_count,
                        "selected_symbol_id": selected_symbol_id,
                        "selected_precise_symbol": selected_precise_symbol,
                        "resolution_precision": resolution_precision,
                        "resolution_source": resolution_source,
                        "precise_artifacts_ingested": precise_artifacts_ingested,
                        "precise_artifacts_failed": precise_artifacts_failed,
                        "match_count": match_count,
                    }),
                    Self::provenance_outcome(&result),
                    Some(metadata),
                );

                let result = result.map(|Json(mut response)| {
                    if !has_symbol && has_location {
                        let dense = server.dense_location_warning_for_params(&params_for_blocking);
                        if response.location_warning.is_none() {
                            response.location_warning = dense.or_else(|| {
                                Some(
                                    "path+line without symbol can be ambiguous on dense lines; prefer symbol=<name> or pass column when known."
                                        .to_owned(),
                                )
                            });
                        }
                        response.ambiguous_location = Some(true);
                        if !response.matches.is_empty() {
                            if response.recovery.correction_hint.is_none() {
                                response.recovery.correction_hint = Some(
                                    "Path+line without symbol is ambiguous. Retry go_to_definition with symbol=<name> from search_symbol (pass column when the hit includes one)."
                                        .to_owned(),
                                );
                            }
                            if response.recovery.related_tools.is_empty() {
                                response.recovery.related_tools =
                                    vec!["search_symbol".to_owned(), "go_to_definition".to_owned()];
                            }
                            // This branch knows an exact file but not a symbol. Keep the warning and
                            // offer only the complete document-symbol target; never invent a symbol
                            // retry from the ambiguous path+line anchor.
                            if let Some(path) = params_for_blocking
                                .path
                                .as_ref()
                                .filter(|path| !path.trim().is_empty())
                            {
                                response.recovery.set_next_actions([canonical_next_action(
                                    "definition-document-symbols",
                                    NextActionRole::ResolveTarget,
                                    0,
                                    NextActionTarget::DocumentSymbols(DocumentSymbolsParams {
                                        target: None,
                                        path: path.clone(),
                                        repository_id: params_for_blocking.repository_id.clone(),
                                        include_follow_up_structural: None,
                                        top_level_only: None,
                                        limit: None,
                                        resume_from: None,
                                        continuation: None,
                                        response_mode: params_for_blocking.response_mode,
                                    }),
                                    "inspect document symbols to choose a concrete symbol before retrying definition lookup",
                                )]);
                            }
                        }
                    }
                    server.paginate_navigation_rows(
                        &mut response.matches,
                        &mut response.completeness,
                        response.mode,
                        page_limit,
                        resume_offset,
                        continuation_binding,
                    );
                    Json(server.present_go_to_definition_response(
                        response,
                        params_for_blocking.response_mode,
                        &held_corpora,
                    ))
                });
                GoToDefinitionExecution {
                    result,
                    provenance_result,
                }
            })
            .await?;

        self.finalize_read_only_tool(
            &execution_context,
            execution.result,
            execution.provenance_result,
        )
    }

    /// Soft warning when path+line without `symbol` sits on a dense/ambiguous line.
    fn dense_location_warning_for_params(&self, params: &GoToDefinitionParams) -> Option<String> {
        let path = params.path.as_deref()?;
        let line = params.line?;
        if line == 0 {
            return None;
        }
        let read_params = ReadFileParams {
            path: path.to_owned(),
            repository_id: params.repository_id.clone(),
            max_bytes: None,
            start_line: Some(line),
            end_line: Some(line),
            line_count: None,
            presentation_mode: None,
            include_context_efficiency: None,
        };
        let (_, absolute_path, _) = self.resolve_file_path(&read_params).ok()?;
        let source = fs::read_to_string(absolute_path).ok()?;
        let line_text = source.lines().nth(line.saturating_sub(1))?;
        let identifier_count = Self::count_identifier_tokens_on_line(line_text);
        let dense_threshold = if params.column.is_some() { 5 } else { 3 };
        if identifier_count < dense_threshold {
            return None;
        }
        Some(format!(
            "path+line without symbol looks dense/ambiguous ({identifier_count} identifier tokens on line {line}); pass symbol=<name> or a precise column."
        ))
    }

    fn count_identifier_tokens_on_line(line: &str) -> usize {
        let mut count = 0usize;
        let mut in_ident = false;
        for byte in line.bytes() {
            let is_ident = byte.is_ascii_alphanumeric() || byte == b'_';
            if is_ident {
                if !in_ident {
                    count = count.saturating_add(1);
                    in_ident = true;
                }
            } else {
                in_ident = false;
            }
        }
        count
    }

    pub(in crate::mcp::server) async fn find_declarations_impl(
        &self,
        mut params: FindDeclarationsParams,
    ) -> Result<Json<FindDeclarationsResponse>, ErrorData> {
        Self::validate_navigation_target_inputs(
            params.target.as_ref(),
            params.symbol.as_deref(),
            params.path.as_deref(),
            params.line,
            params.column,
        )?;
        params.repository_id = self.navigation_target_repository_hint(
            params.target.as_ref(),
            params.repository_id.as_deref(),
        )?;
        struct FindDeclarationsExecution {
            result: Result<Json<FindDeclarationsResponse>, ErrorData>,
            provenance_result: Result<(), ErrorData>,
        }

        let page_limit = self.navigation_page_limit(params.limit)?;
        let (resume_offset, continuation_binding) = self
            .navigation_continuation_context(
                "find_declarations",
                &params,
                params.repository_id.clone(),
                ResultUnit::Declaration,
            )
            .await?;

        let execution_context = self
            .read_only_tool_execution_context("find_declarations", params.repository_id.clone());
        let execution_context_for_blocking = execution_context.clone();
        let resource_budgets = self.find_references_resource_budgets();
        let params_for_blocking = params.clone();
        let server = self.clone();
        let execution = self
            .run_read_only_tool_blocking(&execution_context, move || {
                let mut scoped_repository_ids: Vec<String> = Vec::new();
                let mut selected_symbol_id: Option<String> = None;
                let mut selected_precise_symbol: Option<String> = None;
                let mut resolution_precision: Option<String> = None;
                let mut resolution_source: Option<String> = None;
                let mut target_selection_candidate_count = 0usize;
                let mut target_selection_same_rank_count = 0usize;
                let mut effective_limit: Option<usize> = None;
                let mut precise_artifacts_ingested = 0usize;
                let mut precise_artifacts_failed = 0usize;
                let mut match_count = 0usize;

                let mut held_corpora = Vec::new();
                let result = (|| -> Result<Json<FindDeclarationsResponse>, ErrorData> {
                    let limit = usize::MAX;
                    let include_follow_up_structural =
                        params_for_blocking.include_follow_up_structural == Some(true);
                    effective_limit = Some(page_limit);
                    let scoped_execution_context = server.scoped_read_only_tool_execution_context(
                        execution_context_for_blocking.tool_name,
                        execution_context_for_blocking.repository_hint.clone(),
                        RepositoryResponseCacheFreshnessMode::ManifestOnly,
                    )?;
                    let cache_freshness = scoped_execution_context.cache_freshness.clone();

                    let corpora = server.collect_repository_symbol_corpora(
                        params_for_blocking.repository_id.as_deref(),
                    )?;
                    held_corpora = corpora.clone();
                    scoped_repository_ids = corpora
                        .iter()
                        .map(|corpus| corpus.repository_id.clone())
                        .collect::<Vec<_>>();

                    if params_for_blocking.target.is_none()
                        && params_for_blocking.symbol.is_none()
                        && let (Some(path), Some(line)) = (
                            params_for_blocking.path.as_deref(),
                            params_for_blocking.line,
                        )
                    {
                        let column = params_for_blocking.column;
                        let location_hint = column.and_then(|column| {
                            Self::navigation_symbol_query_token_from_location(
                                &corpora,
                                params_for_blocking.repository_id.as_deref(),
                                path,
                                line,
                                column,
                            )
                        });
                        let (_, answer) = server.answer_at_place(
                            &corpora,
                            (path, line, column),
                            location_hint.as_ref(),
                            include_follow_up_structural,
                            &cache_freshness.basis,
                        )?;
                        if let Some(answer) = answer {
                            if let Some(repository_id) = answer.repository_id {
                                scoped_repository_ids = vec![repository_id];
                            }
                            selected_precise_symbol = answer.precise_symbol;
                            resolution_source = Some(answer.resolution_source.to_owned());
                            resolution_precision = Some(answer.precision);
                            precise_artifacts_ingested = answer.precise_artifacts_ingested;
                            precise_artifacts_failed = answer.precise_artifacts_failed;
                            match_count = answer.response.matches.len();
                            return Ok(Json(Self::declarations_of(answer.response)));
                        }
                    }

                    let resolved_target = server.resolve_navigation_request(
                        &corpora,
                        params_for_blocking.target.as_ref(),
                        params_for_blocking.symbol.as_deref(),
                        params_for_blocking.path.as_deref(),
                        params_for_blocking.line,
                        params_for_blocking.column,
                        params_for_blocking.repository_id.as_deref(),
                    )?;
                    resolution_source = Some(resolved_target.resolution_source.to_owned());
                    let symbol_query = resolved_target.symbol_query;
                    let target_selection =
                        Some(Self::navigation_target_selection_summary_for_selection(
                            &corpora,
                            &symbol_query,
                            &resolved_target.selection,
                            resolved_target.resolution_source,
                        ));
                    let target_resolution = match resolved_target.selection {
                        NavigationTargetSelection::Resolved(target_resolution) => target_resolution,
                        NavigationTargetSelection::DisambiguationRequired(_) => {
                            let metadata = json!({
                                "precision": "unavailable",
                                "heuristic": false,
                                "disambiguation_required": true,
                                "declaration_mode": "definition_anchor_v1",
                                "resolution_source": resolution_source.clone(),
                                "target_selection": Self::navigation_target_selection_summary_value(
                                    target_selection
                                        .as_ref()
                                        .expect("target selection summary should be present"),
                                ),
                            });
                            let metadata = Self::metadata_with_freshness_basis(
                                metadata,
                                &cache_freshness.basis,
                            );
                            let (metadata, note) = Self::metadata_note_pair(metadata);
                            let response = FindDeclarationsResponse {
                                completeness: FriggMcpServer::navigation_completeness(
                                    ResultUnit::Declaration,
                                    0,
                                    Some(0),
                                    NavigationMode::UnavailableNoPrecise,
                                    false,
                                    None,
                                ),
                                matches: Vec::new(),
                                result_handle: None,
                                mode: NavigationMode::UnavailableNoPrecise,
                                target_selection,
                                metadata,
                                note,

                                recovery: RecoveryFields::default(),
                            };
                            return Ok(Json(response));
                        }
                    };
                    target_selection_candidate_count = target_resolution.candidate_count;
                    target_selection_same_rank_count =
                        target_resolution.selected_rank_candidate_count;
                    let target = target_resolution.candidate;
                    selected_symbol_id = Some(target.symbol.stable_id.clone());
                    let target_corpus = target_resolution.corpus;

                    let cached_precise_graph = server.precise_graph_for_symbol(
                        resolved_target.precise_graph,
                        target_corpus.as_ref(),
                        &target.symbol,
                        resource_budgets,
                    )?;
                    let precise_coverage = cached_precise_graph.coverage_mode;
                    let graph = cached_precise_graph.graph;
                    precise_artifacts_ingested =
                        cached_precise_graph.ingest_stats.artifacts_ingested;
                    precise_artifacts_failed = cached_precise_graph.ingest_stats.artifacts_failed;
                    let is_guess = Self::is_guess_beside_precise_index(
                        graph.as_ref(),
                        target_corpus.as_ref(),
                        &target.symbol,
                        params_for_blocking.path.as_deref(),
                        params_for_blocking.line,
                        params_for_blocking.column,
                        resolution_source.as_deref(),
                    );
                    let precise_target = Self::select_precise_symbol_for_resolved_target(
                        graph.as_ref(),
                        &target_corpus.repository_id,
                        &target.root,
                        &symbol_query,
                        &target.symbol,
                    )
                    .filter(|_| !is_guess);
                    if let Some(precise_target) = &precise_target {
                        selected_precise_symbol = Some(precise_target.symbol.clone());
                    }

                    let mut precise_matches = precise_target
                        .as_ref()
                        .map(|precise_target| {
                            graph
                                .precise_occurrences_for_symbol(
                                    &target_corpus.repository_id,
                                    &precise_target.symbol,
                                )
                                .into_iter()
                                .filter(|occurrence| occurrence.is_definition())
                                .map(|occurrence| {
                                    Self::selected_target_navigation_location(
                                        target_corpus.as_ref(),
                                        &target.root,
                                        &target.symbol,
                                        SelectedNavigationLocationArgs {
                                            display_symbol: if precise_target
                                                .display_name
                                                .is_empty()
                                            {
                                                target.symbol.name.clone()
                                            } else {
                                                precise_target.display_name.clone()
                                            },
                                            path: Self::canonicalize_navigation_path(
                                                &target.root,
                                                &occurrence.path,
                                            ),
                                            line: occurrence.range.start_line,
                                            column: occurrence.range.start_column,
                                            kind: Self::display_symbol_kind(&precise_target.kind),
                                            precision: Some(
                                                Self::precise_match_precision(precise_coverage)
                                                    .to_owned(),
                                            ),
                                        },
                                    )
                                })
                                .collect::<Vec<_>>()
                        })
                        .unwrap_or_default();
                    Self::sort_navigation_locations(&mut precise_matches);
                    if precise_matches.len() > limit {
                        precise_matches.truncate(limit);
                    }
                    if include_follow_up_structural {
                        Self::populate_navigation_location_follow_up_structural(
                            &target.root,
                            &mut precise_matches,
                        );
                    }

                    if !precise_matches.is_empty() {
                        let precision = Self::precise_resolution_precision(precise_coverage);
                        resolution_precision = Some(precision.to_owned());
                        match_count = precise_matches.len();
                        let metadata = json!({
                            "precision": precision,
                            "heuristic": false,
                            "declaration_mode": "definition_anchor_v1",
                            "target_symbol_id": target.symbol.stable_id.clone(),
                            "target_precise_symbol": selected_precise_symbol.clone(),
                            "resolution_source": resolution_source.clone(),
                            "target_selection": Self::navigation_target_selection_note(
                                &symbol_query,
                                &target,
                                target_selection_candidate_count,
                                target_selection_same_rank_count,
                            ),
                            "precise": Self::precise_note_with_count(
                                precise_coverage,
                                &cached_precise_graph.ingest_stats,
                                "declaration_count",
                                precise_matches.len(),
                            )
                        });
                        let metadata =
                            Self::metadata_with_freshness_basis(metadata, &cache_freshness.basis);
                        let (metadata, note) = Self::metadata_note_pair(metadata);
                        let response = FindDeclarationsResponse {
                            completeness: FriggMcpServer::navigation_completeness(
                                ResultUnit::Declaration,
                                precise_matches.len(),
                                Some(precise_matches.len()),
                                FriggMcpServer::navigation_mode_from_precision_label(Some(
                                    precision,
                                )),
                                false,
                                None,
                            ),
                            matches: precise_matches,
                            result_handle: None,
                            mode: FriggMcpServer::navigation_mode_from_precision_label(Some(
                                precision,
                            )),
                            target_selection: target_selection.clone(),
                            metadata,
                            note,

                            recovery: RecoveryFields::default(),
                        };
                        return Ok(Json(response));
                    }

                    let mut matches = vec![Self::selected_target_navigation_location(
                        target_corpus.as_ref(),
                        &target.root,
                        &target.symbol,
                        SelectedNavigationLocationArgs {
                            display_symbol: target.symbol.name.clone(),
                            path: String::new(),
                            line: target.symbol.line,
                            column: 1,
                            kind: Self::display_symbol_kind(target.symbol.kind.as_str()),
                            precision: Some("heuristic".to_owned()),
                        },
                    )];
                    Self::sort_navigation_locations(&mut matches);
                    if matches.len() > limit {
                        matches.truncate(limit);
                    }
                    if include_follow_up_structural {
                        Self::populate_navigation_location_follow_up_structural(
                            &target.root,
                            &mut matches,
                        );
                    }

                    resolution_precision = Some("heuristic".to_owned());
                    match_count = matches.len();
                    let metadata = json!({
                        "precision": "heuristic",
                        "heuristic": true,
                        "fallback_reason": "precise_absent",
                        "precise_absence_reason": Self::precise_absence_reason(
                            precise_coverage,
                            &cached_precise_graph.ingest_stats,
                            0,
                        ),
                        "declaration_mode": "definition_anchor_v1",
                        "target_symbol_id": target.symbol.stable_id.clone(),
                        "resolution_source": resolution_source.clone(),
                        "target_selection": Self::navigation_target_selection_note(
                            &symbol_query,
                            &target,
                            target_selection_candidate_count,
                            target_selection_same_rank_count,
                        ),
                        "precise": Self::precise_note_with_count(
                            precise_coverage,
                            &cached_precise_graph.ingest_stats,
                            "declaration_count",
                            0,
                        )
                    });
                    let metadata =
                        Self::metadata_with_freshness_basis(metadata, &cache_freshness.basis);
                    let (metadata, note) = Self::metadata_note_pair(metadata);
                    let response = FindDeclarationsResponse {
                        completeness: FriggMcpServer::navigation_completeness(
                            ResultUnit::Declaration,
                            matches.len(),
                            Some(matches.len()),
                            NavigationMode::HeuristicNoPrecise,
                            false,
                            None,
                        ),
                        matches,
                        result_handle: None,
                        mode: NavigationMode::HeuristicNoPrecise,
                        target_selection: target_selection.clone(),
                        metadata,
                        note,

                        recovery: RecoveryFields::default(),
                    };
                    Ok(Json(response))
                })();

                let precision_mode = FriggMcpServer::provenance_precision_mode_from_label(
                    resolution_precision.as_deref(),
                );
                let fallback_reason = if precision_mode == WorkloadPrecisionMode::Heuristic {
                    Some(WorkloadFallbackReason::PreciseAbsent)
                } else {
                    None
                };
                let finalization = server.tool_execution_finalization(
                    json!({
                        "scoped_repository_ids": scoped_repository_ids,
                        "selected_symbol_id": selected_symbol_id,
                        "selected_precise_symbol": selected_precise_symbol,
                        "resolution_precision": resolution_precision,
                        "resolution_source": resolution_source,
                        "precise_artifacts_ingested": precise_artifacts_ingested,
                        "precise_artifacts_failed": precise_artifacts_failed,
                        "match_count": match_count,
                    }),
                    Some(FriggMcpServer::provenance_normalized_workload_metadata(
                        execution_context_for_blocking.tool_name,
                        &scoped_repository_ids,
                        precision_mode,
                        fallback_reason,
                        None,
                        None,
                    )),
                );
                let provenance_result = server.record_provenance_with_outcome_and_metadata(
                    execution_context_for_blocking.tool_name,
                    execution_context_for_blocking.repository_hint.as_deref(),
                    json!({
                        "symbol": params_for_blocking
                            .symbol
                            .as_ref()
                            .map(|symbol| Self::bounded_text(symbol)),
                        "repository_id": execution_context_for_blocking.repository_hint,
                        "path": params_for_blocking
                            .path
                            .as_ref()
                            .map(|path| Self::bounded_text(path)),
                        "line": params_for_blocking.line,
                        "column": params_for_blocking.column,
                        "limit": params_for_blocking.limit,
                        "effective_limit": effective_limit,
                    }),
                    finalization.source_refs,
                    Self::provenance_outcome(&result),
                    finalization.normalized_workload,
                );

                let result = result.map(|Json(mut response)| {
                    server.paginate_navigation_rows(
                        &mut response.matches,
                        &mut response.completeness,
                        response.mode,
                        page_limit,
                        resume_offset,
                        continuation_binding,
                    );
                    Json(server.present_find_declarations_response(
                        response,
                        params_for_blocking.response_mode,
                        &held_corpora,
                    ))
                });
                FindDeclarationsExecution {
                    result,
                    provenance_result,
                }
            })
            .await?;

        self.finalize_read_only_tool(
            &execution_context,
            execution.result,
            execution.provenance_result,
        )
    }
}
