//! Find implementations, callers and callees of a selected navigation target.
//! SCIP relationships can link implementations directly, but call hierarchy rows
//! require a source occurrence classified as a call. Implementation and caller
//! queries can reuse the impact bundle's selection.

use super::*;
use crate::graph::PreciseRange;
use crate::indexer::SymbolKind;
use crate::mcp::server::navigation_precise::CallSources;
use crate::mcp::server::session_result_cache::SessionResultHandleLookup;
use crate::mcp::types::{
    NextAction, NextActionRole, NextActionTarget, ResultUnit, canonical_next_action,
};

impl FriggMcpServer {
    pub(in crate::mcp::server) async fn find_implementations_impl(
        &self,
        mut params: FindImplementationsParams,
    ) -> Result<Json<FindImplementationsResponse>, ErrorData> {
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
        self.find_implementations_for_resolved_target_impl(params, None)
            .await
    }

    /// Prefer explicit SCIP relationships, then references inside Rust `impl` blocks,
    /// then heuristic declarations. Return the first nonempty set rather than merging
    /// these sources for the same target.
    pub(in crate::mcp::server) async fn find_implementations_for_resolved_target_impl(
        &self,
        params: FindImplementationsParams,
        resolved_target: Option<ResolvedNavigationTarget>,
    ) -> Result<Json<FindImplementationsResponse>, ErrorData> {
        let page_limit = self.navigation_page_limit(params.limit)?;
        let (resume_offset, continuation_binding) = self
            .navigation_continuation_context(
                "find_implementations",
                &params,
                params.repository_id.clone(),
                ResultUnit::Implementation,
            )
            .await?;
        let execution_context = self
            .read_only_tool_execution_context("find_implementations", params.repository_id.clone());
        let execution_context_for_blocking = execution_context.clone();
        let params_for_blocking = params.clone();
        let resolved_target_for_blocking = resolved_target.clone();
        let server = self.clone();
        let execution = self.run_read_only_tool_blocking(&execution_context, move || {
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
            let mut fallback_reason: Option<String> = None;
            let mut held_corpora = Vec::new();
            let result = (|| -> Result<Json<FindImplementationsResponse>, ErrorData> {
                let limit = usize::MAX;
                let include_follow_up_structural =
                    params_for_blocking.include_follow_up_structural == Some(true);
                effective_limit = Some(page_limit);
                let freshness_basis = server
                    .scoped_read_only_tool_execution_context(
                        execution_context_for_blocking.tool_name,
                        execution_context_for_blocking.repository_hint.clone(),
                        RepositoryResponseCacheFreshnessMode::ManifestOnly,
                    )?
                    .cache_freshness
                    .basis;
                let attach_freshness = |metadata| {
                    Self::metadata_with_freshness_basis(metadata, &freshness_basis)
                };

                let corpora = server.collect_repository_symbol_corpora(
                    params_for_blocking.repository_id.as_deref(),
                )?;
                held_corpora = corpora.clone();
                scoped_repository_ids = corpora
                    .iter()
                    .map(|corpus| corpus.repository_id.clone())
                    .collect::<Vec<_>>();

                let resolved_target = match resolved_target_for_blocking.clone() {
                    Some(resolved_target) => resolved_target,
                    None => server.resolve_navigation_request(
                        &corpora,
                        params_for_blocking.target.as_ref(),
                        params_for_blocking.symbol.as_deref(),
                        params_for_blocking.path.as_deref(),
                        params_for_blocking.line,
                        params_for_blocking.column,
                        params_for_blocking.repository_id.as_deref(),
                    )?,
                };
                resolution_source = Some(resolved_target.resolution_source.to_owned());
                let symbol_query = resolved_target.symbol_query;
                let target_selection = Some(Self::navigation_target_selection_summary_for_selection(
                    &corpora,
                    &symbol_query,
                    &resolved_target.selection,
                    resolved_target.resolution_source,
                ));
                let target_resolution = match resolved_target.selection {
                    NavigationTargetSelection::Resolved(target_resolution) => target_resolution,
                    selection => {
                        let (mode, metadata) = Self::answer_without_target(
                            &selection,
                            target_selection.as_ref(),
                            resolution_source.as_deref(),
                            ResultUnit::Implementation,
                        );
                        let (metadata, note) =
                            Self::metadata_note_pair(attach_freshness(metadata));
                        return Ok(Json(FindImplementationsResponse {
                            completeness: FriggMcpServer::navigation_completeness(
                                ResultUnit::Implementation,
                                0,
                                Some(0),
                                mode,
                                false,
                                None,
                            ),
                            matches: Vec::new(),
                            result_handle: None,
                            mode,
                            target_selection,
                            metadata,
                            note,
                            recovery: RecoveryFields::default(),
                        }));
                    }
                };
                let (cached_precise_graph, precise_targets) = server.precise_symbols_for_target(
                    resolved_target.precise_graph,
                    &target_resolution,
                    &symbol_query,
                    (
                        params_for_blocking.path.as_deref(),
                        params_for_blocking.line,
                        params_for_blocking.column,
                    ),
                    resolved_target.resolution_source,
                )?;
                target_selection_candidate_count = target_resolution.candidate_count;
                target_selection_same_rank_count =
                    target_resolution.selected_rank_candidate_count;
                let target = target_resolution.candidate;
                selected_symbol_id = Some(target.id.clone());
                let target_corpus = target_resolution.corpus;

                let precise_coverage = cached_precise_graph.coverage_mode;
                let graph = cached_precise_graph.graph;
                precise_artifacts_ingested = cached_precise_graph.ingest_stats.artifacts_ingested;
                precise_artifacts_failed = cached_precise_graph.ingest_stats.artifacts_failed;
                let open_places = precise_targets.first().and_then(|precise_target| {
                    graph.open_implementation_places(&target_corpus.repository_id, precise_target)
                });

                let mut precise_matches = Vec::new();
                for precise_target in &precise_targets {
                    let matches = Self::precise_implementation_matches_for_symbol(
                        graph.as_ref(),
                        &target_corpus.repository_id,
                        &target.root,
                        precise_coverage,
                        precise_target,
                    );
                    if !matches.is_empty() {
                        selected_precise_symbol = Some(precise_target.symbol.clone());
                        precise_matches = matches;
                        break;
                    }
                }
                if precise_matches.is_empty() {
                    for precise_target in &precise_targets {
                        let matches = Self::precise_implementation_matches_from_occurrences(
                            graph.as_ref(),
                            target_corpus.as_ref(),
                            &target.root,
                            &target.symbol.name,
                            precise_coverage,
                            precise_target,
                        );
                        if !matches.is_empty() {
                            selected_precise_symbol = Some(precise_target.symbol.clone());
                            precise_matches = matches;
                            break;
                        }
                    }
                }
                if precise_matches.is_empty() {
                    precise_matches = Self::heuristic_implementation_matches_from_symbols(
                        &target.symbol,
                        target_corpus.as_ref(),
                        &target.root,
                        graph.as_ref(),
                        &precise_targets,
                    );
                    resolution_precision = Some("heuristic".to_owned());
                    fallback_reason = precise_matches
                        .iter()
                        .find_map(|implementation_match| implementation_match.fallback_reason.clone())
                        .or_else(|| Some("precise_absent".to_owned()));
                    for implementation_match in &mut precise_matches {
                        if implementation_match.fallback_reason.is_none() {
                            implementation_match.fallback_reason = fallback_reason.clone();
                        }
                    }
                } else {
                    let precision =
                        Self::precision_with_open_places(precise_coverage, open_places);
                    resolution_precision = Some(precision.to_owned());
                }
                let total_implementations = precise_matches.len();
                if precise_matches.len() > limit {
                    precise_matches.truncate(limit);
                }
                if include_follow_up_structural {
                    Self::populate_implementation_match_follow_up_structural(
                        &target.root,
                        &mut precise_matches,
                    );
                }
                match_count = precise_matches.len();

                let mut metadata = json!({
                    "precision": resolution_precision.clone().unwrap_or_else(|| "heuristic".to_owned()),
                    "heuristic": resolution_precision.as_deref() == Some("heuristic"),
                    "target_symbol_id": target.id,
                    "target_precise_symbol": selected_precise_symbol.clone(),
                    "resolution_source": resolution_source.clone(),
                    "target_selection": Self::navigation_target_selection_note(
                        &symbol_query,
                        &target,
                        target_selection_candidate_count,
                        target_selection_same_rank_count,
                    ),
                    "fallback_reason": fallback_reason,
                    "precise_absence_reason": fallback_reason.as_ref().map(|_| {
                        Self::precise_absence_reason(
                            precise_coverage,
                            &cached_precise_graph.ingest_stats,
                            0,
                        )
                    }),
                    "scoped_repository_ids": scoped_repository_ids.clone(),
                    "precise_artifacts_ingested": precise_artifacts_ingested,
                    "precise_artifacts_failed": precise_artifacts_failed,
                    "precise": Self::precise_note_with_count(
                        precise_coverage,
                        &cached_precise_graph.ingest_stats,
                        "implementation_count",
                        precise_matches.len(),
                    ),
                });
                if let Some(count) = open_places {
                    metadata["open_places_with_this_name"] = json!(count);
                }
                let (metadata, note) = Self::metadata_note_pair(attach_freshness(metadata));
                Ok(Json(FindImplementationsResponse {
                    completeness: FriggMcpServer::navigation_completeness(
                        ResultUnit::Implementation,
                        precise_matches.len(),
                        Some(total_implementations),
                        Self::navigation_mode_from_precision_label(
                            resolution_precision.as_deref(),
                        ),
                        precise_matches.len() < total_implementations,
                        None,
                    ),
                    matches: precise_matches,
                    result_handle: None,
                    mode: Self::navigation_mode_from_precision_label(
                        resolution_precision.as_deref(),
                    ),
                    target_selection: target_selection.clone(),
                    metadata,
                    note,
                    recovery: RecoveryFields::default(),
                }))
            })();
            result.map(|Json(mut response)| {
                server.paginate_navigation_rows(
                    &mut response.matches,
                    &mut response.completeness,
                    response.mode,
                    page_limit,
                    resume_offset,
                    continuation_binding,
                );
                Json(server.present_find_implementations_response(
                    response,
                    params_for_blocking.response_mode,
                    &held_corpora,
                ))
            })
        });
        execution.await?
    }

    pub(in crate::mcp::server) async fn incoming_calls_impl(
        &self,
        mut params: IncomingCallsParams,
    ) -> Result<Json<IncomingCallsResponse>, ErrorData> {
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
        self.incoming_calls_for_resolved_target_impl(params, None)
            .await
    }

    /// Go records implementation edges from the implementing method to the interface
    /// method. They prove compatibility, not which receiver an interface call used.
    fn go_interface_callers(
        graph: &SymbolGraph,
        corpus: &RepositorySymbolCorpus,
        target: &SymbolDefinition,
        method: &crate::graph::PreciseSymbolRecord,
    ) -> Option<NextAction> {
        let id = &corpus.repository_id;
        let mut implemented = graph
            .precise_relationships_from_symbol(id, &method.symbol)
            .into_iter()
            .filter(|edge| edge.kind == PreciseRelationshipKind::Implementation);
        let edge = implemented.next()?;
        // A promoted interface method can itself have implementation edges. Only
        // start from a concrete (top-level) method and never choose among contracts.
        let source = corpus.symbol_index(target.stable_id)?;
        if implemented.next().is_some()
            || edge.to_symbol == method.symbol
            || method.kind != "method"
            || method.display_name != target.name
            || corpus.container_symbol_index_by_index[source].is_some()
        {
            return None;
        }
        let contract = graph.precise_symbol(id, &edge.to_symbol)?;
        if contract.kind != "method" || contract.display_name != target.name {
            return None;
        }
        let definitions = graph.precise_definitions_for_symbol(id, &contract.symbol);
        let [site] = definitions.as_slice() else {
            return None;
        };
        let (line, column) = (site.range.start_line, site.range.start_column);
        let at = (line, column);
        if !site.range.is_name()
            || graph
                .precise_definitions_in(id, &site.path, at..=at)
                .nth(1)
                .is_some()
        {
            return None;
        }
        // Go interface method outlines start at the name. Require one local outline
        // at that exact position and its enclosing interface, not just a namesake.
        let file = corpus.symbols_by_relative_path.get(&site.path)?;
        let start = |i: usize| {
            let span = &corpus.symbols[i].span;
            (span.start_line, span.start_column)
        };
        let first = file.partition_point(|&i| start(i) < at);
        let end = file.partition_point(|&i| start(i) <= at);
        let &[index] = &file[first..end] else {
            return None;
        };
        let outline = &corpus.symbols[index];
        let owner = &corpus.symbols[corpus.container_symbol_index_by_index[index]?];
        if outline.language != SymbolLanguage::Go
            || outline.kind != SymbolKind::Method
            || outline.name != target.name
            || owner.kind != SymbolKind::Interface
        {
            return None;
        }
        Some(canonical_next_action(
            "go-interface-callers",
            NextActionRole::Inspect,
            0,
            NextActionTarget::IncomingCalls(IncomingCallsParams {
                repository_id: Some(id.clone()),
                path: Some(site.path.clone()),
                line: Some(line),
                column: Some(column),
                ..Default::default()
            }),
            format!(
                "inspect callers of the Go interface method {}.{} separately; they may dispatch to another implementation",
                owner.name, outline.name,
            ),
        ))
    }

    /// Find call sites in the selected repository, including uses of an external
    /// symbol when the index supplies a shared identity. Resolver guesses follow
    /// indexed calls and retain heuristic precision.
    pub(in crate::mcp::server) async fn incoming_calls_for_resolved_target_impl(
        &self,
        params: IncomingCallsParams,
        resolved_target: Option<ResolvedNavigationTarget>,
    ) -> Result<Json<IncomingCallsResponse>, ErrorData> {
        let page_limit = self.navigation_page_limit(params.limit)?;
        let (resume_offset, continuation_binding) = self
            .navigation_continuation_context(
                "incoming_calls",
                &params,
                params.repository_id.clone(),
                ResultUnit::IncomingCall,
            )
            .await?;
        let execution_context =
            self.read_only_tool_execution_context("incoming_calls", params.repository_id.clone());
        let execution_context_for_blocking = execution_context.clone();
        let params_for_blocking = params.clone();
        let resolved_target_for_blocking = resolved_target.clone();
        let server = self.clone();
        let execution = self.run_read_only_tool_blocking(&execution_context, move || {
            let mut scoped_repository_ids: Vec<String> = Vec::new();
            let mut selected_symbol_id: Option<String> = None;
            let mut selected_precise_symbol: Option<String> = None;
            let mut resolution_precision: Option<String> = None;
            let mut resolution_source: Option<String> = None;
            let mut target_selection_candidate_count = 0usize;
            let mut target_selection_same_rank_count = 0usize;
            let mut precise_artifacts_ingested = 0usize;
            let mut precise_artifacts_failed = 0usize;
            let mut held_corpora = Vec::new();
            let mut interface_callers = None;
            let result = (|| -> Result<Json<IncomingCallsResponse>, ErrorData> {
                let limit = usize::MAX;
                let include_follow_up_structural =
                    params_for_blocking.include_follow_up_structural == Some(true);
                let freshness_basis = server
                    .scoped_read_only_tool_execution_context(
                        execution_context_for_blocking.tool_name,
                        execution_context_for_blocking.repository_hint.clone(),
                        RepositoryResponseCacheFreshnessMode::ManifestOnly,
                    )?
                    .cache_freshness
                    .basis;
                let attach_freshness =
                    |metadata| Self::metadata_with_freshness_basis(metadata, &freshness_basis);
                let corpora = server.collect_repository_symbol_corpora(
                    params_for_blocking.repository_id.as_deref(),
                )?;
                held_corpora = corpora.clone();
                scoped_repository_ids = corpora
                    .iter()
                    .map(|corpus| corpus.repository_id.clone())
                    .collect::<Vec<_>>();

                let resolved_target = match resolved_target_for_blocking.clone() {
                    Some(resolved_target) => resolved_target,
                    None => server.resolve_navigation_request(
                        &corpora,
                        params_for_blocking.target.as_ref(),
                        params_for_blocking.symbol.as_deref(),
                        params_for_blocking.path.as_deref(),
                        params_for_blocking.line,
                        params_for_blocking.column,
                        params_for_blocking.repository_id.as_deref(),
                    )?,
                };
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
                    NavigationTargetSelection::Outside {
                        uses: Some(uses), ..
                    } => {
                        let corpus = corpora
                            .iter()
                            .find(|corpus| corpus.repository_id == uses.repository_id)
                            .ok_or_else(|| {
                                Self::internal("the repository of a name is gone", None)
                            })?;
                        let target = &uses.precise_target;
                        let (graph, coverage) = (&uses.graph, uses.coverage_mode);
                        let (mut matches, uncertain) =
                            Self::precise_incoming_matches_from_occurrences(
                                graph,
                                corpus,
                                &uses.root,
                                &symbol_query,
                                Self::precise_match_precision(coverage),
                                target,
                                graph.precise_references_for_symbol(
                                    &uses.repository_id,
                                    &target.symbol,
                                ),
                            );
                        production_first(&mut matches, |row| &row.path);
                        if include_follow_up_structural {
                            Self::populate_call_hierarchy_match_follow_up_structural(
                                &uses.root,
                                &mut matches,
                            );
                        }
                        let open_places =
                            graph.open_places_with_name_of(&uses.repository_id, target);
                        let coverage = if uncertain && coverage == PreciseCoverageMode::Full {
                            PreciseCoverageMode::Partial
                        } else {
                            coverage
                        };
                        let precision = Self::precision_with_open_places(coverage, open_places);
                        let mode = Self::navigation_mode_from_precision_label(Some(precision));
                        selected_precise_symbol = Some(target.symbol.clone());
                        resolution_precision = Some(precision.to_owned());
                        let availability = Self::call_hierarchy_availability(
                            coverage,
                            &uses.ingest_stats,
                            matches.len(),
                            0,
                        );
                        let metadata = json!({
                            "precision": precision,
                            "heuristic": false,
                            "availability": &availability,
                            "target_precise_symbol": &selected_precise_symbol,
                            "resolution_source": &resolution_source,
                            "target_selection": &target_selection,
                            "open_places_with_this_name": open_places,
                            "precise": Self::precise_note_with_count(
                                coverage,
                                &uses.ingest_stats,
                                "incoming_count",
                                matches.len(),
                            ),
                        });
                        let (metadata, note) = Self::metadata_note_pair(attach_freshness(metadata));
                        return Ok(Json(IncomingCallsResponse {
                            completeness: FriggMcpServer::navigation_completeness(
                                ResultUnit::IncomingCall,
                                matches.len(),
                                Some(matches.len()),
                                mode,
                                false,
                                None,
                            ),
                            matches,
                            result_handle: None,
                            mode,
                            availability: Some(availability),
                            target_selection,
                            metadata,
                            note,

                            recovery: RecoveryFields::default(),
                        }));
                    }
                    selection => {
                        let availability = Self::availability_without_target(&selection);
                        let (mode, mut metadata) = Self::answer_without_target(
                            &selection,
                            target_selection.as_ref(),
                            resolution_source.as_deref(),
                            ResultUnit::IncomingCall,
                        );
                        metadata["availability"] = json!(&availability);
                        let (metadata, note) = Self::metadata_note_pair(attach_freshness(metadata));
                        return Ok(Json(IncomingCallsResponse {
                            completeness: FriggMcpServer::navigation_completeness(
                                ResultUnit::IncomingCall,
                                0,
                                Some(0),
                                mode,
                                false,
                                None,
                            ),
                            matches: Vec::new(),
                            result_handle: None,
                            mode,
                            availability: Some(availability),
                            target_selection,
                            metadata,
                            note,

                            recovery: RecoveryFields::default(),
                        }));
                    }
                };
                let (cached_precise_graph, precise_targets) = server.precise_symbols_for_target(
                    resolved_target.precise_graph,
                    &target_resolution,
                    &symbol_query,
                    (
                        params_for_blocking.path.as_deref(),
                        params_for_blocking.line,
                        params_for_blocking.column,
                    ),
                    resolved_target.resolution_source,
                )?;
                target_selection_candidate_count = target_resolution.candidate_count;
                target_selection_same_rank_count = target_resolution.selected_rank_candidate_count;
                let target = target_resolution.candidate;
                selected_symbol_id = Some(target.id.clone());

                let target_corpus = target_resolution.corpus;
                let mut precise_coverage = cached_precise_graph.coverage_mode;
                let graph = cached_precise_graph.graph;
                precise_artifacts_ingested = cached_precise_graph.ingest_stats.artifacts_ingested;
                precise_artifacts_failed = cached_precise_graph.ingest_stats.artifacts_failed;

                let mut precise_matches = Vec::new();
                let open_places = precise_targets.first().and_then(|precise_target| {
                    graph.open_places_with_name_of(&target_corpus.repository_id, precise_target)
                });
                // SCIP reference relationships have no call site. A call elsewhere in the
                // same file cannot prove that the related symbol invoked this target.
                for precise_target in &precise_targets {
                    // Without a `constructor` keyword, Kotlin's primary constructor is
                    // declared at the class name. Follow that exact overload's links,
                    // not type references or constructors with their own declarations.
                    let id = &target_corpus.repository_id;
                    let primary = if target.symbol.language == SymbolLanguage::Kotlin
                        && precise_target.kind == "class"
                        && let Some(class) = graph
                            .precise_definition_occurrence_for_symbol(id, &precise_target.symbol)
                        && graph.is_file_of_own_index(id, &class.path)
                    {
                        let at = (class.range.start_line, class.range.start_column);
                        graph
                            .precise_definitions_in(id, &class.path, at..=at)
                            .filter(|site| site.range == class.range && site.symbol != class.symbol)
                            .filter_map(|site| graph.precise_symbol(id, &site.symbol))
                            .find(|symbol| symbol.kind == "constructor")
                    } else {
                        None
                    };
                    let callee = primary.as_ref().unwrap_or(precise_target);
                    let (matches, uncertain) = Self::precise_incoming_matches_from_occurrences(
                        &graph,
                        target_corpus.as_ref(),
                        &target.root,
                        &target.symbol.name,
                        Self::precise_match_precision(precise_coverage),
                        callee,
                        graph.precise_call_candidates(id, callee),
                    );
                    if uncertain && precise_coverage == PreciseCoverageMode::Full {
                        precise_coverage = PreciseCoverageMode::Partial;
                    }
                    if !matches.is_empty() {
                        selected_precise_symbol = Some(precise_target.symbol.clone());
                        precise_matches = matches;
                        break;
                    }
                }
                production_first(&mut precise_matches, |row| &row.path);
                if let Some(precise_target) = precise_targets.first() {
                    selected_precise_symbol.get_or_insert_with(|| precise_target.symbol.clone());
                    let (guesses, _) = Self::precise_incoming_matches_from_occurrences(
                        &graph,
                        target_corpus.as_ref(),
                        &target.root,
                        &target.symbol.name,
                        "heuristic",
                        precise_target,
                        Self::guessed_references(
                            graph.as_ref(),
                            &target_corpus.repository_id,
                            &target.root,
                            precise_target,
                            true,
                        ),
                    );
                    precise_matches.extend(guesses);
                }

                // An indexed target can have only non-call references. Keep coverage and
                // unresolved-name diagnostics even when filtering leaves no callers.
                if !precise_targets.is_empty() && precise_coverage != PreciseCoverageMode::None {
                    // Check all direct rows, not just a page that may contain only tests.
                    if target.symbol.language == SymbolLanguage::Go
                        && target.symbol.kind == SymbolKind::Method
                        && target_selection_same_rank_count == 1
                        && let [method] = precise_targets.as_slice()
                        && precise_matches
                            .iter()
                            .all(|row| TEST_MENTION_PATH.is_match(&row.path))
                    {
                        interface_callers = Self::go_interface_callers(
                            &graph,
                            &target_corpus,
                            &target.symbol,
                            method,
                        );
                    }
                    let total_incoming_calls = precise_matches.len();
                    if precise_matches.len() > limit {
                        precise_matches.truncate(limit);
                    }
                    if include_follow_up_structural {
                        Self::populate_call_hierarchy_match_follow_up_structural(
                            &target.root,
                            &mut precise_matches,
                        );
                    }
                    let delegate = Self::kotlin_delegate_recovery(
                        &graph,
                        &target.root,
                        precise_targets.iter().find(|method| {
                            Some(&method.symbol) == selected_precise_symbol.as_ref()
                        }),
                        &mut precise_coverage,
                        "incoming_calls",
                        precise_matches.is_empty(),
                    );
                    let precision =
                        Self::precision_with_open_places(precise_coverage, open_places).to_owned();
                    resolution_precision = Some(precision.clone());
                    let availability = Self::call_hierarchy_availability(
                        precise_coverage,
                        &cached_precise_graph.ingest_stats,
                        precise_matches.len(),
                        0,
                    );
                    let mut metadata = json!({
                        "precision": precision,
                        "heuristic": false,
                        "availability": availability.clone(),
                        "target_symbol_id": target.id,
                        "target_precise_symbol": selected_precise_symbol.clone(),
                        "resolution_source": resolution_source.clone(),
                        "target_selection": Self::navigation_target_selection_note(
                            &symbol_query,
                            &target,
                            target_selection_candidate_count,
                            target_selection_same_rank_count,
                        ),
                        "precise_artifacts_ingested": precise_artifacts_ingested,
                        "precise_artifacts_failed": precise_artifacts_failed,
                        "precise": Self::precise_note_with_count(
                            precise_coverage,
                            &cached_precise_graph.ingest_stats,
                            "incoming_count",
                            precise_matches.len(),
                        ),
                    });
                    if let Some(count) = open_places {
                        metadata["open_places_with_this_name"] = json!(count);
                    }
                    let (metadata, note) = Self::metadata_note_pair(attach_freshness(metadata));
                    return Ok(Json(IncomingCallsResponse {
                        completeness: FriggMcpServer::navigation_completeness(
                            ResultUnit::IncomingCall,
                            precise_matches.len(),
                            Some(total_incoming_calls),
                            Self::navigation_mode_from_precision_label(
                                resolution_precision.as_deref(),
                            ),
                            precise_matches.len() < total_incoming_calls,
                            None,
                        ),
                        matches: precise_matches,
                        result_handle: None,
                        mode: Self::navigation_mode_from_precision_label(
                            resolution_precision.as_deref(),
                        ),
                        availability: Some(availability),
                        target_selection: target_selection.clone(),
                        metadata,
                        note,
                        recovery: delegate.unwrap_or_default(),
                    }));
                }

                resolution_precision = Some("heuristic".to_owned());
                let fallback_reason = "precise_absent";
                let availability = NavigationAvailability {
                    status: "heuristic".to_owned(),
                    reason: Some(
                        Self::precise_absence_reason(
                            precise_coverage,
                            &cached_precise_graph.ingest_stats,
                            0,
                        )
                        .to_owned(),
                    ),
                    precise_required_for_complete_results: true,
                };
                let metadata = json!({
                    "precision": "heuristic",
                    "heuristic": true,
                    "fallback_reason": fallback_reason,
                    "precise_absence_reason": Self::precise_absence_reason(
                        precise_coverage,
                        &cached_precise_graph.ingest_stats,
                        0,
                    ),
                    "availability": availability.clone(),
                    "target_symbol_id": target.id,
                    "target_precise_symbol": selected_precise_symbol.clone(),
                    "resolution_source": resolution_source.clone(),
                    "target_selection": Self::navigation_target_selection_note(
                        &symbol_query,
                        &target,
                        target_selection_candidate_count,
                        target_selection_same_rank_count,
                    ),
                    "precise_artifacts_ingested": precise_artifacts_ingested,
                    "precise_artifacts_failed": precise_artifacts_failed,
                    "precise": Self::precise_note_with_count(
                        precise_coverage,
                        &cached_precise_graph.ingest_stats,
                        "incoming_count",
                        0,
                    ),
                });
                let (metadata, note) = Self::metadata_note_pair(attach_freshness(metadata));
                Ok(Json(IncomingCallsResponse {
                    completeness: FriggMcpServer::navigation_completeness(
                        ResultUnit::IncomingCall,
                        0,
                        Some(0),
                        Self::navigation_mode_from_precision_label(resolution_precision.as_deref()),
                        false,
                        None,
                    ),
                    matches: Vec::new(),
                    result_handle: None,
                    mode: Self::navigation_mode_from_precision_label(
                        resolution_precision.as_deref(),
                    ),
                    availability: Some(availability),
                    target_selection: target_selection.clone(),
                    metadata,
                    note,

                    recovery: RecoveryFields::default(),
                }))
            })();
            result.map(|Json(mut response)| {
                server.paginate_navigation_rows(
                    &mut response.matches,
                    &mut response.completeness,
                    response.mode,
                    page_limit,
                    resume_offset,
                    continuation_binding,
                );
                Json(server.present_incoming_calls_response(
                    response,
                    params_for_blocking.response_mode,
                    &held_corpora,
                    interface_callers,
                ))
            })
        });
        execution.await?
    }

    /// A contextual object key references a method or callback property, but its own outline
    /// owns the calls. Only a cursor on that key can select this particular body.
    fn typescript_contextual_body(
        &self,
        params: &OutgoingCallsParams,
        target: &ResolvedSymbolTarget,
        graph: &SymbolGraph,
    ) -> Option<SymbolCandidate> {
        let contract = target.precise_symbol.as_ref()?;
        if target.candidate.symbol.language != SymbolLanguage::TypeScript
            || !matches!(contract.kind.as_str(), "method" | "property")
        {
            return None;
        }
        let corpus = &target.corpus;
        let (path, line, column) = match &params.target {
            // Resolution already checked the handle, repository and source revision.
            Some(reference) => {
                let SessionResultHandleLookup::Found(hit) =
                    self.session_result_target_lookup(reference)
                else {
                    return None;
                };
                if hit.stable_symbol_id.is_some() {
                    return None;
                }
                (hit.path.clone(), hit.line, hit.column?)
            }
            None => (
                Self::requested_location_path_for_corpus(corpus, params.path.as_deref()?),
                params.line?,
                params.column?,
            ),
        };
        let id = &corpus.repository_id;
        if !graph.is_file_of_own_index(id, &path) {
            return None;
        }
        let index = Self::unique_coordinate_symbol_index(corpus, &path, line, Some(column))?;
        let body = &corpus.symbols[index];
        if body.language != SymbolLanguage::TypeScript
            || !matches!(body.kind, SymbolKind::Method | SymbolKind::Function)
            || body.name != contract.display_name
            || body.line != line
        {
            return None;
        }
        // The outline starts at modifiers such as `async`. Only the first indexed
        // name can be the key, even if the body calls a namesake on the same line.
        let name = graph
            .precise_names_in_line(id, &path, line)
            .find(|name| name.start + 1 >= body.span.start_column)?;
        let key = PreciseRange {
            start_line: line,
            start_column: name.start + 1,
            end_line: line,
            end_column: name.end + 1,
        };
        (name.len() == body.name.len()
            && (key.start_column..key.end_column).contains(&column)
            && graph
                .precise_reference_kinds_at(id, &path, key)
                .eq([contract.kind.as_str()]))
        .then(|| Self::symbol_candidate(corpus, body.clone(), target.candidate.rank))
    }

    /// Report provisional edges from the selected body. The result can be partial
    /// because calls lack targets or because returned targets are tentative.
    pub(in crate::mcp::server) async fn outgoing_calls_impl(
        &self,
        mut params: OutgoingCallsParams,
    ) -> Result<Json<OutgoingCallsResponse>, ErrorData> {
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
        let (resume_offset, continuation_binding) = self
            .navigation_continuation_context(
                "outgoing_calls",
                &params,
                params.repository_id.clone(),
                ResultUnit::OutgoingCall,
            )
            .await?;
        let execution_context =
            self.read_only_tool_execution_context("outgoing_calls", params.repository_id.clone());
        let execution_context_for_blocking = execution_context.clone();
        let params_for_blocking = params.clone();
        let server = self.clone();
        let execution = self.run_read_only_tool_blocking(&execution_context, move || {
            let mut scoped_repository_ids: Vec<String> = Vec::new();
            let mut selected_symbol_id: Option<String> = None;
            let mut selected_precise_symbol: Option<String> = None;
            let mut resolution_precision: Option<String> = None;
            let mut resolution_source: Option<String> = None;
            let mut target_selection_candidate_count = 0usize;
            let mut target_selection_same_rank_count = 0usize;
            let mut precise_artifacts_ingested = 0usize;
            let mut precise_artifacts_failed = 0usize;
            let mut held_corpora = Vec::new();
            let result = (|| -> Result<Json<OutgoingCallsResponse>, ErrorData> {
                let limit = usize::MAX;
                let include_follow_up_structural =
                    params_for_blocking.include_follow_up_structural == Some(true);
                let freshness_basis = server
                    .scoped_read_only_tool_execution_context(
                        execution_context_for_blocking.tool_name,
                        execution_context_for_blocking.repository_hint.clone(),
                        RepositoryResponseCacheFreshnessMode::ManifestOnly,
                    )?
                    .cache_freshness
                    .basis;
                let attach_freshness =
                    |metadata| Self::metadata_with_freshness_basis(metadata, &freshness_basis);
                let corpora = server.collect_repository_symbol_corpora(
                    params_for_blocking.repository_id.as_deref(),
                )?;
                held_corpora = corpora.clone();
                scoped_repository_ids = corpora
                    .iter()
                    .map(|corpus| corpus.repository_id.clone())
                    .collect::<Vec<_>>();

                let mut resolved_target = server.resolve_navigation_request(
                    &corpora,
                    params_for_blocking.target.as_ref(),
                    params_for_blocking.symbol.as_deref(),
                    params_for_blocking.path.as_deref(),
                    params_for_blocking.line,
                    params_for_blocking.column,
                    params_for_blocking.repository_id.as_deref(),
                )?;
                let mut contextual_body = false;
                if let NavigationTargetSelection::Resolved(target) = &mut resolved_target.selection
                    && matches!(
                        resolved_target.resolution_source,
                        "location_precise" | "result_match"
                    )
                    && let Some(index) = &resolved_target.precise_graph
                    && let Some(body) = server.typescript_contextual_body(
                        &params_for_blocking,
                        target,
                        &index.graph,
                    )
                {
                    contextual_body = true;
                    target.candidate = body;
                }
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
                    selection => {
                        let availability = Self::availability_without_target(&selection);
                        let (mode, mut metadata) = Self::answer_without_target(
                            &selection,
                            target_selection.as_ref(),
                            resolution_source.as_deref(),
                            ResultUnit::OutgoingCall,
                        );
                        metadata["availability"] = json!(&availability);
                        let (metadata, note) = Self::metadata_note_pair(attach_freshness(metadata));
                        return Ok(Json(OutgoingCallsResponse {
                            completeness: FriggMcpServer::navigation_completeness(
                                ResultUnit::OutgoingCall,
                                0,
                                Some(0),
                                mode,
                                false,
                                None,
                            ),
                            matches: Vec::new(),
                            result_handle: None,
                            mode,
                            availability: Some(availability),
                            target_selection,
                            metadata,
                            note,

                            trust: NavigationEdgeTrust::Provisional,
                            trust_note: crate::mcp::types::OUTGOING_CALLS_TRUST_NOTE.to_owned(),
                            recovery: RecoveryFields::default(),
                        }));
                    }
                };
                let (cached_precise_graph, precise_targets) = server.precise_symbols_for_target(
                    resolved_target.precise_graph,
                    &target_resolution,
                    &symbol_query,
                    (
                        params_for_blocking.path.as_deref(),
                        params_for_blocking.line,
                        params_for_blocking.column,
                    ),
                    resolved_target.resolution_source,
                )?;
                target_selection_candidate_count = target_resolution.candidate_count;
                target_selection_same_rank_count = target_resolution.selected_rank_candidate_count;
                let target = target_resolution.candidate;
                selected_symbol_id = Some(target.id.clone());

                let target_corpus = target_resolution.corpus;
                let precise_coverage = cached_precise_graph.coverage_mode;
                let graph = cached_precise_graph.graph;
                precise_artifacts_ingested = cached_precise_graph.ingest_stats.artifacts_ingested;
                precise_artifacts_failed = cached_precise_graph.ingest_stats.artifacts_failed;

                let mut precise_matches = Vec::new();
                let mut precise_occurrence_cache = std::collections::BTreeMap::<
                    String,
                    Vec<crate::graph::PreciseOccurrenceRecord>,
                >::new();
                let mut precise_sources = CallSources::default();
                let source = if target.symbol.language == SymbolLanguage::TypeScript
                    && target.symbol.kind == SymbolKind::Method
                    && let [method] = precise_targets.as_slice()
                {
                    Self::typescript_overload_body(&graph, &target_corpus, &target.symbol, method)
                        .unwrap_or(&target.symbol)
                } else {
                    &target.symbol
                };
                let callable_outline =
                    matches!(source.kind, SymbolKind::Function | SymbolKind::Method)
                        && target_corpus.symbol_index(source.stable_id).is_some();
                let follow_body = callable_outline
                    && match source.language {
                        // Test titles own indexed calls but have no SCIP declaration.
                        SymbolLanguage::Blood => {
                            precise_targets.is_empty()
                                && (source.name.starts_with("test \"")
                                    || source.name.starts_with("prop \""))
                        }
                        SymbolLanguage::TypeScript => {
                            // A copied outline can start on `async`, before the indexed name.
                            let params = &params_for_blocking;
                            let at_outline = |path: &str| {
                                let span = &source.span;
                                let corpus = &target_corpus;
                                params.line == Some(span.start_line)
                                    && params.column == Some(span.start_column)
                                    && Self::unique_coordinate_symbol_index(
                                        corpus,
                                        &Self::requested_location_path_for_corpus(corpus, path),
                                        span.start_line,
                                        params.column,
                                    )
                                    .is_some_and(|i| {
                                        corpus.symbols[i].stable_id == source.stable_id
                                    })
                            };
                            contextual_body
                                || (precise_targets.is_empty() || source.kind == SymbolKind::Method)
                                    && (params.target.is_some()
                                        || params.path.as_deref().is_some_and(at_outline))
                        }
                        _ => false,
                    };
                for precise_target in precise_targets
                    .iter()
                    .map(Some)
                    .chain(follow_body.then_some(None))
                {
                    let matches = Self::precise_outgoing_matches_from_occurrences(
                        graph.as_ref(),
                        target_corpus.as_ref(),
                        &target.root,
                        source,
                        precise_coverage,
                        precise_target,
                        &mut precise_occurrence_cache,
                        &mut precise_sources,
                    );
                    if !matches.is_empty() {
                        selected_precise_symbol =
                            precise_target.map(|target| target.symbol.clone());
                        precise_matches = matches;
                        break;
                    }
                }

                let open_calls = Self::open_calls_in_symbol(
                    graph.as_ref(),
                    target_corpus.as_ref(),
                    &target.root,
                    source,
                    &mut precise_occurrence_cache,
                    &mut precise_sources,
                );

                if !precise_matches.is_empty() {
                    let total_outgoing_calls = precise_matches.len();
                    // Open calls count omitted edges, not tentative ones. Check all pages.
                    let precision = if precise_coverage == PreciseCoverageMode::Full
                        && source.language == SymbolLanguage::Goose
                        && precise_matches
                            .iter()
                            .any(|row| row.precision.as_deref() == Some("heuristic"))
                    {
                        "precise_partial".to_owned()
                    } else {
                        Self::precision_with_open_places(precise_coverage, open_calls).to_owned()
                    };
                    if precise_matches.len() > limit {
                        precise_matches.truncate(limit);
                    }
                    if include_follow_up_structural {
                        Self::populate_call_hierarchy_match_follow_up_structural(
                            &target.root,
                            &mut precise_matches,
                        );
                    }
                    resolution_precision = Some(precision.clone());
                    let availability = Self::call_hierarchy_availability(
                        precise_coverage,
                        &cached_precise_graph.ingest_stats,
                        precise_matches.len(),
                        0,
                    );
                    let mut metadata = json!({
                        "precision": precision,
                        "heuristic": false,
                        "availability": availability.clone(),
                        "target_symbol_id": target.id,
                        "target_precise_symbol": selected_precise_symbol.clone(),
                        "resolution_source": resolution_source.clone(),
                        "target_selection": Self::navigation_target_selection_note(
                            &symbol_query,
                            &target,
                            target_selection_candidate_count,
                            target_selection_same_rank_count,
                        ),
                        "scoped_repository_ids": scoped_repository_ids.clone(),
                        "precise_artifacts_ingested": precise_artifacts_ingested,
                        "precise_artifacts_failed": precise_artifacts_failed,
                        "precise": Self::precise_note_with_count(
                            precise_coverage,
                            &cached_precise_graph.ingest_stats,
                            "outgoing_count",
                            precise_matches.len(),
                        ),
                    });
                    if let Some(count) = open_calls {
                        metadata["open_calls"] = json!(count);
                    }
                    let (metadata, note) = Self::metadata_note_pair(attach_freshness(metadata));
                    return Ok(Json(OutgoingCallsResponse {
                        completeness: FriggMcpServer::navigation_completeness(
                            ResultUnit::OutgoingCall,
                            precise_matches.len(),
                            Some(total_outgoing_calls),
                            Self::navigation_mode_from_precision_label(
                                resolution_precision.as_deref(),
                            ),
                            precise_matches.len() < total_outgoing_calls,
                            None,
                        ),
                        matches: precise_matches,
                        result_handle: None,
                        mode: Self::navigation_mode_from_precision_label(
                            resolution_precision.as_deref(),
                        ),
                        availability: Some(availability),
                        target_selection: target_selection.clone(),
                        metadata,
                        note,

                        trust: NavigationEdgeTrust::Provisional,
                        trust_note: crate::mcp::types::OUTGOING_CALLS_TRUST_NOTE.to_owned(),
                        recovery: RecoveryFields::default(),
                    }));
                }

                // A precise empty result needs a callable outline and no known open calls.
                // External indexes can lack an open-call count. A variable alone does
                // not identify the body of its value.
                if precise_coverage == PreciseCoverageMode::Full
                    && !precise_targets.is_empty()
                    && callable_outline
                    && open_calls.unwrap_or_default() == 0
                {
                    let precision = Self::precise_resolution_precision(precise_coverage).to_owned();
                    resolution_precision = Some(precision.clone());
                    let availability = Self::call_hierarchy_availability(
                        precise_coverage,
                        &cached_precise_graph.ingest_stats,
                        0,
                        0,
                    );
                    let metadata = json!({
                        "precision": precision,
                        "heuristic": false,
                        "availability": availability.clone(),
                        "target_symbol_id": target.id,
                        "target_precise_symbol": selected_precise_symbol.clone(),
                        "resolution_source": resolution_source.clone(),
                        "target_selection": Self::navigation_target_selection_note(
                            &symbol_query,
                            &target,
                            target_selection_candidate_count,
                            target_selection_same_rank_count,
                        ),
                        "scoped_repository_ids": scoped_repository_ids.clone(),
                        "precise_artifacts_ingested": precise_artifacts_ingested,
                        "precise_artifacts_failed": precise_artifacts_failed,
                        "precise": Self::precise_note_with_count(
                            precise_coverage,
                            &cached_precise_graph.ingest_stats,
                            "outgoing_count",
                            0,
                        ),
                    });
                    let (metadata, note) = Self::metadata_note_pair(attach_freshness(metadata));
                    return Ok(Json(OutgoingCallsResponse {
                        completeness: FriggMcpServer::navigation_completeness(
                            ResultUnit::OutgoingCall,
                            0,
                            Some(0),
                            Self::navigation_mode_from_precision_label(
                                resolution_precision.as_deref(),
                            ),
                            false,
                            None,
                        ),
                        matches: Vec::new(),
                        result_handle: None,
                        mode: Self::navigation_mode_from_precision_label(
                            resolution_precision.as_deref(),
                        ),
                        availability: Some(availability),
                        target_selection: target_selection.clone(),
                        metadata,
                        note,

                        trust: NavigationEdgeTrust::Provisional,
                        trust_note: crate::mcp::types::OUTGOING_CALLS_TRUST_NOTE.to_owned(),
                        recovery: RecoveryFields::default(),
                    }));
                }

                resolution_precision = Some("heuristic".to_owned());
                let fallback_reason = "precise_absent";
                let availability = NavigationAvailability {
                    status: "heuristic".to_owned(),
                    reason: Some(
                        Self::precise_absence_reason(
                            precise_coverage,
                            &cached_precise_graph.ingest_stats,
                            0,
                        )
                        .to_owned(),
                    ),
                    precise_required_for_complete_results: true,
                };
                let metadata = json!({
                    "precision": "heuristic",
                    "heuristic": true,
                    "fallback_reason": fallback_reason,
                    "precise_absence_reason": Self::precise_absence_reason(
                        precise_coverage,
                        &cached_precise_graph.ingest_stats,
                        0,
                    ),
                    "availability": availability.clone(),
                    "target_symbol_id": target.id,
                    "target_precise_symbol": selected_precise_symbol.clone(),
                    "resolution_source": resolution_source.clone(),
                    "target_selection": Self::navigation_target_selection_note(
                        &symbol_query,
                        &target,
                        target_selection_candidate_count,
                        target_selection_same_rank_count,
                    ),
                    "scoped_repository_ids": scoped_repository_ids.clone(),
                    "precise_artifacts_ingested": precise_artifacts_ingested,
                    "precise_artifacts_failed": precise_artifacts_failed,
                    "precise": Self::precise_note_with_count(
                        precise_coverage,
                        &cached_precise_graph.ingest_stats,
                        "outgoing_count",
                        0,
                    ),
                });
                let (metadata, note) = Self::metadata_note_pair(attach_freshness(metadata));
                Ok(Json(OutgoingCallsResponse {
                    completeness: FriggMcpServer::navigation_completeness(
                        ResultUnit::OutgoingCall,
                        0,
                        Some(0),
                        Self::navigation_mode_from_precision_label(resolution_precision.as_deref()),
                        false,
                        None,
                    ),
                    matches: Vec::new(),
                    result_handle: None,
                    mode: Self::navigation_mode_from_precision_label(
                        resolution_precision.as_deref(),
                    ),
                    availability: Some(availability),
                    target_selection: target_selection.clone(),
                    metadata,
                    note,

                    trust: NavigationEdgeTrust::Provisional,
                    trust_note: crate::mcp::types::OUTGOING_CALLS_TRUST_NOTE.to_owned(),
                    recovery: RecoveryFields::default(),
                }))
            })();
            result.map(|Json(mut response)| {
                server.paginate_navigation_rows(
                    &mut response.matches,
                    &mut response.completeness,
                    response.mode,
                    page_limit,
                    resume_offset,
                    continuation_binding,
                );
                Json(server.present_outgoing_calls_response(
                    response,
                    params_for_blocking.response_mode,
                    &held_corpora,
                ))
            })
        });
        execution.await?
    }
}
