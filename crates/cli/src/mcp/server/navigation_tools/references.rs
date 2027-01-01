//! `find_references` combines SCIP occurrences with cached, budgeted source scans.
//! A heuristic row can carry a stable symbol ID for follow-ups without proving
//! that the occurrence refers to that symbol.

use super::*;
use crate::languages::GooseReferences;
use crate::mcp::server_cache::ContinuationBinding;
use crate::mcp::types::{
    NextActionRole, NextActionTarget, ResultUnit, SearchPatternType, canonical_next_action,
};

fn error_code_tag(error: &ErrorData) -> Option<&str> {
    error
        .data
        .as_ref()
        .and_then(|value| value.get("error_code"))
        .and_then(|value| value.as_str())
}

struct LoadedHeuristicReferences {
    references: Vec<HeuristicReference>,
    source_files_discovered: usize,
    source_read_diagnostics_count: usize,
    source_files_loaded: usize,
    source_bytes_loaded: u64,
}

struct SelectedReferenceMatchArgs {
    display_symbol: String,
    path: String,
    line: usize,
    column: usize,
    match_kind: ReferenceMatchKind,
    precision: Option<String>,
    fallback_reason: Option<String>,
}

impl FriggMcpServer {
    /// Both cursor and copied targets can name a field absent from the syntax corpus.
    /// A member search narrows the text check without claiming a receiver type.
    fn field_reference_recovery(
        precision: &str,
        graph: &SymbolGraph,
        target: Option<&crate::graph::PreciseSymbolRecord>,
    ) -> RecoveryFields {
        let mut recovery = RecoveryFields::default();
        if precision == "precise_partial"
            && let Some(field) = target
            && field.kind == "field"
            && graph.language_of_precise_symbol(&field.repository_id, &field.symbol)
                == Some(SymbolLanguage::Rust)
        {
            let name = Self::precise_symbol_label(field);
            recovery.next_actions.push(canonical_next_action(
                "verify-field-access",
                NextActionRole::VerifyExact,
                0,
                NextActionTarget::SearchText(SearchTextParams {
                    // `x.name(...)` calls a method. Callable fields use `(x.name)(...)`.
                    query: format!(r"\.\s*{}\b\s*(?:[^\s(]|$)", regex::escape(&name)),
                    pattern_type: Some(SearchPatternType::Regex),
                    path_regex: Some(r"\.rs$".into()),
                    case_sensitive: Some(true),
                    repository_id: Some(field.repository_id.clone()),
                    ..Default::default()
                }),
                "check possible Rust field accesses; verify the receiver type in source",
            ));
        }
        recovery
    }

    fn selected_target_reference_match(
        target_corpus: &RepositorySymbolCorpus,
        target: &SymbolCandidate,
        args: SelectedReferenceMatchArgs,
    ) -> ReferenceMatch {
        let (container, signature) =
            Self::symbol_context_for_stable_id(target_corpus, target.symbol.stable_id);
        ReferenceMatch {
            match_id: None,
            target_ref: None,
            stable_symbol_id: Some(target.id.clone()),
            repository_id: target_corpus.repository_id.clone(),
            symbol: args.display_symbol,
            path: if args.path.is_empty() {
                Self::relative_display_path(&target.root, &target.symbol.path)
            } else {
                args.path
            },
            line: args.line,
            column: args.column,
            match_kind: args.match_kind,
            precision: args.precision,
            fallback_reason: args.fallback_reason,
            container,
            signature,
            follow_up_structural: Vec::new(),
        }
    }

    fn heuristic_reference_probe_terms(
        target_corpus: &RepositorySymbolCorpus,
        target_symbol: &SymbolDefinition,
    ) -> Vec<String> {
        let mut terms = Vec::new();
        let mut seen = BTreeSet::new();
        let raw_name = target_symbol.name.trim();
        if !raw_name.is_empty() && seen.insert(raw_name.to_owned()) {
            terms.push(raw_name.to_owned());
        }
        if let Some(canonical_name) = target_corpus
            .canonical_symbol_name(target_symbol.stable_id)
            .map(str::trim)
            .filter(|value| !value.is_empty() && *value != raw_name)
            && seen.insert(canonical_name.to_owned())
        {
            terms.push(canonical_name.to_owned());
        }
        terms
    }

    fn heuristic_reference_candidate_paths(
        &self,
        target_corpus: &RepositorySymbolCorpus,
        target_symbol: &SymbolDefinition,
        resource_budgets: FindReferencesResourceBudgets,
    ) -> Vec<PathBuf> {
        let available_source_paths = target_corpus
            .source_paths
            .iter()
            .cloned()
            .collect::<BTreeSet<_>>();
        let mut candidate_paths = BTreeSet::new();
        if available_source_paths.contains(target_symbol.path.as_ref()) {
            candidate_paths.insert(target_symbol.path.to_path_buf());
        }

        let probe_terms = Self::heuristic_reference_probe_terms(target_corpus, target_symbol);
        if !probe_terms.is_empty() {
            let searcher = self.runtime_text_searcher_with_repository_ids(
                FriggConfig {
                    workspace_roots: vec![target_corpus.root.clone()],
                    ..(*self.config).clone()
                },
                vec![SearchRepositoryId {
                    repository_id: target_corpus.repository_id.clone(),
                    storage_repository_id: target_corpus.runtime_repository_id.clone(),
                }],
            );
            let limit = resource_budgets
                .source_max_files
                .saturating_mul(32)
                .clamp(256, 8_192);
            for term in probe_terms {
                let output = searcher.search_literal_with_filters_diagnostics(
                    SearchTextQuery {
                        query: term,
                        path_regex: None,
                        limit,
                    },
                    SearchFilters {
                        repository_id: Some(target_corpus.repository_id.clone()),
                        language: None,
                        include_hidden: true,
                    },
                );
                let Ok(output) = output else {
                    continue;
                };
                for matched in output.matches {
                    let absolute_path = target_corpus.root.join(&matched.path);
                    if available_source_paths.contains(&absolute_path) {
                        candidate_paths.insert(absolute_path);
                    }
                }
            }
        }

        if candidate_paths.len() <= 1 {
            let full_sweep_limit = resource_budgets.source_max_files.min(64);
            if target_corpus.source_paths.len() <= full_sweep_limit {
                return target_corpus.source_paths.clone();
            }
        }

        candidate_paths.into_iter().collect()
    }

    /// Scan candidate files in the target repository. Unreadable or out-of-root
    /// paths count as diagnostics, but a budget error aborts the scan without caching it.
    fn load_heuristic_references(
        &self,
        target_corpus: &RepositorySymbolCorpus,
        target_symbol: &SymbolDefinition,
        heuristic_scip_signature: String,
        resource_budgets: FindReferencesResourceBudgets,
    ) -> Result<LoadedHeuristicReferences, ErrorData> {
        let mut resolver = HeuristicReferenceResolver::new(
            &target_corpus.repository_id,
            target_symbol,
            &target_corpus.symbols,
            target_corpus.relations(),
        );
        if target_symbol.language == SymbolLanguage::Blood {
            let full_name = target_corpus
                .canonical_symbol_name(target_symbol.stable_id)
                .unwrap_or(&target_symbol.name);
            resolver = resolver.for_blood_name(full_name.to_owned());
        }
        let heuristic_cache_key = HeuristicReferenceCacheKey {
            repository_id: target_corpus.repository_id.clone(),
            symbol_id: target_symbol.stable_id.to_string(),
            corpus_signature: target_corpus.root_signature.clone(),
            scip_signature: heuristic_scip_signature,
        };

        if let Some(cached) = self.cached_heuristic_references(&heuristic_cache_key) {
            return Ok(LoadedHeuristicReferences {
                references: (*cached.references).clone(),
                source_files_discovered: cached.source_files_discovered,
                source_read_diagnostics_count: cached.source_read_diagnostics_count,
                source_files_loaded: cached.source_files_loaded,
                source_bytes_loaded: cached.source_bytes_loaded,
            });
        }

        let cache_epoch = self
            .cache_state
            .heuristic_reference_cache_epoch
            .load(Ordering::Relaxed);

        // Goose resolution reads every file defining a function with this name.
        if target_symbol.language == SymbolLanguage::Goose
            && let Some(target) = target_corpus.symbol_index(target_symbol.stable_id)
        {
            resolver = resolver.for_goose_references(GooseReferences::new(
                target_corpus.goose_symbols(),
                target,
                |path| target_corpus.source_within_root(path),
            ));
        }
        let candidate_source_paths = self.heuristic_reference_candidate_paths(
            target_corpus,
            target_symbol,
            resource_budgets,
        );
        let source_files_discovered = candidate_source_paths.len();
        let mut source_read_diagnostics_count = 0usize;
        let mut source_files_loaded = 0usize;
        let mut source_bytes_loaded = 0u64;
        let source_started_at = Instant::now();
        let source_max_elapsed = Duration::from_millis(resource_budgets.source_max_elapsed_ms);
        // Blood resolves a receiver type per mention, so enforce the deadline within files.
        let stops_in_files = target_symbol.language == SymbolLanguage::Blood;
        if stops_in_files {
            resolver = resolver.stop_at(source_started_at + source_max_elapsed);
        }
        let check_elapsed = |files_loaded: usize, bytes_loaded: u64| {
            let elapsed = source_started_at.elapsed();
            if elapsed <= source_max_elapsed {
                return Ok(());
            }
            Err(Self::find_references_resource_budget_error(
                "source",
                "source_elapsed_ms",
                "find_references source processing exceeded time budget",
                json!({
                    "repository_id": target_corpus.repository_id,
                    "actual": u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX),
                    "limit": resource_budgets.source_max_elapsed_ms,
                    "files_loaded": Self::usize_to_u64(files_loaded),
                    "bytes_loaded": bytes_loaded,
                }),
            ))
        };
        let source_max_file_bytes = Self::usize_to_u64(resource_budgets.source_max_file_bytes);
        let source_max_total_bytes = Self::usize_to_u64(resource_budgets.source_max_total_bytes);

        for (index, path) in candidate_source_paths.iter().enumerate() {
            if !Self::navigation_path_within_root(&target_corpus.root, path) {
                source_read_diagnostics_count += 1;
                warn!(
                    repository_id = target_corpus.repository_id,
                    path = %path.display(),
                    root = %target_corpus.root.display(),
                    "skipping source file outside repository root while resolving heuristic references"
                );
                continue;
            }

            check_elapsed(source_files_loaded, source_bytes_loaded)?;

            if index >= resource_budgets.source_max_files {
                return Err(Self::find_references_resource_budget_error(
                    "source",
                    "source_file_count",
                    "find_references source file count exceeds configured budget",
                    json!({
                        "repository_id": target_corpus.repository_id,
                        "actual": Self::usize_to_u64(index.saturating_add(1)),
                        "limit": Self::usize_to_u64(resource_budgets.source_max_files),
                    }),
                ));
            }

            let metadata = match fs::metadata(path) {
                Ok(metadata) => Some(metadata),
                Err(err) => {
                    source_read_diagnostics_count += 1;
                    warn!(
                        repository_id = target_corpus.repository_id,
                        path = %path.display(),
                        error = %err,
                        "skipping source file while resolving heuristic references"
                    );
                    None
                }
            };

            if let Some(metadata) = metadata {
                let pre_read_bytes = metadata.len();
                if pre_read_bytes > source_max_file_bytes {
                    return Err(Self::find_references_resource_budget_error(
                        "source",
                        "source_file_bytes",
                        "find_references source file exceeds per-file byte budget",
                        json!({
                            "repository_id": target_corpus.repository_id,
                            "path": path.display().to_string(),
                            "actual": pre_read_bytes,
                            "limit": source_max_file_bytes,
                        }),
                    ));
                }
                let projected_total = source_bytes_loaded.saturating_add(pre_read_bytes);
                if projected_total > source_max_total_bytes {
                    return Err(Self::find_references_resource_budget_error(
                        "source",
                        "source_total_bytes",
                        "find_references source bytes exceed configured budget",
                        json!({
                            "repository_id": target_corpus.repository_id,
                            "path": path.display().to_string(),
                            "actual": projected_total,
                            "limit": source_max_total_bytes,
                        }),
                    ));
                }
            }

            match workspace_file::read_to_string(&target_corpus.root, path) {
                Ok(source) => {
                    let source_bytes = Self::usize_to_u64(source.len());
                    if source_bytes > source_max_file_bytes {
                        return Err(Self::find_references_resource_budget_error(
                            "source",
                            "source_file_bytes",
                            "find_references source file exceeds per-file byte budget",
                            json!({
                                "repository_id": target_corpus.repository_id,
                                "path": path.display().to_string(),
                                "actual": source_bytes,
                                "limit": source_max_file_bytes,
                            }),
                        ));
                    }
                    let projected_total = source_bytes_loaded.saturating_add(source_bytes);
                    if projected_total > source_max_total_bytes {
                        return Err(Self::find_references_resource_budget_error(
                            "source",
                            "source_total_bytes",
                            "find_references source bytes exceed configured budget",
                            json!({
                                "repository_id": target_corpus.repository_id,
                                "path": path.display().to_string(),
                                "actual": projected_total,
                                "limit": source_max_total_bytes,
                            }),
                        ));
                    }

                    resolver.ingest_source(path, &source);
                    source_files_loaded = source_files_loaded.saturating_add(1);
                    source_bytes_loaded = projected_total;
                }
                Err(err) => {
                    source_read_diagnostics_count += 1;
                    warn!(
                        repository_id = target_corpus.repository_id,
                        path = %path.display(),
                        error = %err,
                        "skipping source file while resolving heuristic references"
                    );
                }
            }
        }

        if stops_in_files {
            check_elapsed(source_files_loaded, source_bytes_loaded)?;
        }

        let references = resolver.finish();
        // Incomplete and complete corpora can share a cache key.
        if !target_corpus.is_incomplete {
            self.cache_heuristic_references_observing_epoch(
                heuristic_cache_key,
                CachedHeuristicReferences {
                    references: std::sync::Arc::new(references.clone()),
                    source_files_discovered,
                    source_read_diagnostics_count,
                    source_files_loaded,
                    source_bytes_loaded,
                },
                Some(cache_epoch),
            );
        }
        Ok(LoadedHeuristicReferences {
            references,
            source_files_discovered,
            source_read_diagnostics_count,
            source_files_loaded,
            source_bytes_loaded,
        })
    }

    pub(in crate::mcp::server) async fn find_references_impl(
        &self,
        mut params: FindReferencesParams,
    ) -> Result<Json<FindReferencesResponse>, ErrorData> {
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
        self.find_references_for_resolved_target_impl(params, None)
            .await
    }

    /// Reuse the impact bundle's selection when supplied. Include definition rows
    /// by default and bind continuation offsets to the request, repositories and snapshots.
    pub(in crate::mcp::server) async fn find_references_for_resolved_target_impl(
        &self,
        params: FindReferencesParams,
        resolved_target: Option<ResolvedNavigationTarget>,
    ) -> Result<Json<FindReferencesResponse>, ErrorData> {
        let requested_page_limit = self.navigation_page_limit(params.limit)?;
        let execution_context =
            self.read_only_tool_execution_context("find_references", params.repository_id.clone());
        let execution_context_for_blocking = execution_context.clone();
        let resource_budgets = self.find_references_resource_budgets();
        let resource_budget_metadata = Self::find_references_budget_metadata(resource_budgets);
        let params_for_blocking = params.clone();
        let resolved_target_for_blocking = resolved_target.clone();
        let server = self.clone();
        let resource_budget_metadata_for_blocking = resource_budget_metadata.clone();
        let execution = self.run_read_only_tool_blocking(&execution_context, move || {
            let mut scoped_repository_ids: Vec<String> = Vec::new();
            let mut total_matches = 0usize;
            let mut selected_symbol_id: Option<String> = None;
            let mut selected_precise_symbol: Option<String> = None;
            let mut resolution_precision: Option<String> = None;
            let mut resolution_source: Option<String> = None;
            let mut diagnostics_count = 0usize;
            let mut manifest_walk_diagnostics_count = 0usize;
            let mut manifest_read_diagnostics_count = 0usize;
            let mut symbol_extraction_diagnostics_count = 0usize;
            let mut source_read_diagnostics_count = 0usize;
            let mut precise_artifacts_discovered = 0usize;
            let mut precise_artifacts_discovered_bytes = 0u64;
            let mut precise_artifacts_ingested = 0usize;
            let mut precise_artifacts_ingested_bytes = 0u64;
            let mut precise_artifacts_failed = 0usize;
            let mut precise_artifacts_failed_bytes = 0u64;
            let mut precise_reference_count = 0usize;
            let mut source_files_discovered = 0usize;
            let mut source_files_loaded = 0usize;
            let mut source_bytes_loaded = 0u64;
            let mut effective_limit: Option<usize> = None;
            let page_limit = requested_page_limit;
            let mut resume_offset = 0usize;
            let mut continuation_binding: Option<ContinuationBinding> = None;
            let mut target_selection_candidate_count = 0usize;
            let mut target_selection_same_rank_count = 0usize;
            let mut held_corpora = Vec::new();
            let mut name_off_line: Option<String> = None;
            let result = (|| -> Result<Json<FindReferencesResponse>, ErrorData> {
                let scoped_execution_context = server.scoped_read_only_tool_execution_context(
                    execution_context_for_blocking.tool_name,
                    execution_context_for_blocking.repository_hint.clone(),
                    RepositoryResponseCacheFreshnessMode::ManifestOnly,
                )?;
                let cache_freshness = scoped_execution_context.cache_freshness;
                let limit = page_limit;
                let include_definition = params_for_blocking.include_definition.unwrap_or(true);
                effective_limit = Some(limit);
                let freshness_basis = cache_freshness.basis.clone();
                let attach_freshness = |metadata| {
                    Self::metadata_with_freshness_basis(metadata, &freshness_basis)
                };

                let corpora = server
                    .collect_repository_symbol_corpora(params_for_blocking.repository_id.as_deref())?;
                held_corpora = corpora.clone();
                scoped_repository_ids = corpora
                    .iter()
                    .map(|corpus| corpus.repository_id.clone())
                    .collect::<Vec<_>>();
                let snapshot_fingerprints = cache_freshness.file_versions.clone();
                let request_digest = Self::navigation_continuation_digest(
                    "find_references",
                    &params_for_blocking,
                    &scoped_repository_ids,
                );
                resume_offset = match params_for_blocking.continuation.as_deref() {
                    Some(token) => server.session_continuation_lookup(
                        token,
                        "find_references",
                        &request_digest,
                        &scoped_repository_ids,
                        &snapshot_fingerprints,
                        ResultUnit::Reference,
                    ).map(|binding| binding.next_position).map_err(|error| {
                        Self::invalid_params(error.message.clone(), Some(json!({ "continuation": error })))
                    })?,
                    None => 0,
                };
                continuation_binding = (!snapshot_fingerprints.is_empty()).then_some(ContinuationBinding {
                    tool: "find_references",
                    request_digest,
                    repository_ids: scoped_repository_ids.clone(),
                    snapshot_fingerprints,
                    unit: ResultUnit::Reference,
                    next_position: 0,
                });
                // Count all matches in the selected mode before paging. I/O budgets still apply.
                let limit = usize::MAX;
                effective_limit = Some(page_limit);
                manifest_walk_diagnostics_count = corpora
                    .iter()
                    .map(|corpus| corpus.diagnostics.manifest_walk_count)
                    .sum::<usize>();
                manifest_read_diagnostics_count = corpora
                    .iter()
                    .map(|corpus| corpus.diagnostics.manifest_read_count)
                    .sum::<usize>();
                symbol_extraction_diagnostics_count = corpora
                    .iter()
                    .map(|corpus| corpus.diagnostics.symbol_extraction_count)
                    .sum::<usize>();
                diagnostics_count = manifest_walk_diagnostics_count
                    + manifest_read_diagnostics_count
                    + symbol_extraction_diagnostics_count;

                let (symbol, line, column) = server.symbol_or_place(
                    &corpora,
                    params_for_blocking.symbol.as_deref(),
                    (
                        params_for_blocking.path.as_deref(),
                        params_for_blocking.line,
                        params_for_blocking.column,
                    ),
                    params_for_blocking.repository_id.as_deref(),
                );
                // A conflicting line takes precedence over the name but limits precision.
                let place = params_for_blocking.path.as_deref().zip(line);
                let symbol = symbol.filter(|name| {
                    let repository_id = params_for_blocking.repository_id.as_deref();
                    let is_off_line = place.is_some_and(|place| {
                        server.is_name_off_line(&corpora, name, place, repository_id)
                    });
                    name_off_line = is_off_line.then(|| Self::bounded_text(name.trim()));
                    !is_off_line
                });
                let attach_freshness = |mut metadata: Value| {
                    if let Some(name) = &name_off_line {
                        metadata["symbol_not_in_line"] = json!(name);
                    }
                    attach_freshness(metadata)
                };
                let covered = |coverage: PreciseCoverageMode| match coverage {
                    PreciseCoverageMode::Full if name_off_line.is_some() => {
                        PreciseCoverageMode::Partial
                    }
                    coverage => coverage,
                };
                let resolve_by_location = params_for_blocking.target.is_none() && symbol.is_none();
                let symbol_query = symbol
                    .unwrap_or_default()
                    .trim()
                    .to_owned();
                // Targets absent from the corpus rely on SCIP alone.
                let mut resolved_target = if let Some(resolved_target) = resolved_target_for_blocking.clone() {
                    Ok(resolved_target)
                } else if resolve_by_location {
                    let place = (params_for_blocking.path.as_deref(), line, column);
                    match place {
                        (Some(path), Some(line), Some(column)) => {
                            let (precise_graph, found) =
                                server.precise_target_at(&corpora, path, line, column);
                            match found {
                                Some((_, Some(resolved_target))) => Ok(resolved_target),
                                Some((direct_precise_target, None)) => {
                                    Err((direct_precise_target, "location_precise"))
                                }
                                None => {
                                    let place = (path, line, &[column][..]);
                                    let outside = Self::outside_target_at(
                                        &corpora,
                                        precise_graph.as_ref(),
                                        place,
                                    );
                                    Ok(match outside {
                                        Some(outside) => outside,
                                        None => {
                                            let resolved = Self::resolve_navigation_target(
                                                &corpora,
                                                None,
                                                Some(path),
                                                Some(line),
                                                Some(column),
                                                params_for_blocking.repository_id.as_deref(),
                                            );
                                            let resolved = Self::unless_open(
                                                resolved,
                                                &corpora,
                                                precise_graph.as_ref(),
                                                (path, line, column),
                                            )?;
                                            ResolvedNavigationTarget {
                                                precise_graph,
                                                ..resolved
                                            }
                                        }
                                    })
                                }
                            }
                        }
                        _ => Ok(server.resolve_navigation_request(
                            &corpora,
                            None,
                            None,
                            params_for_blocking.path.as_deref(),
                            params_for_blocking.line,
                            params_for_blocking.column,
                            params_for_blocking.repository_id.as_deref(),
                        )?),
                    }
                } else {
                    match server.resolve_navigation_request(
                        &corpora,
                        params_for_blocking.target.as_ref(),
                        symbol,
                        params_for_blocking.path.as_deref(),
                        params_for_blocking.line,
                        params_for_blocking.column,
                        params_for_blocking.repository_id.as_deref(),
                    ) {
                        Ok(resolved_target) => Ok(resolved_target),
                        Err(error) if error_code_tag(&error) == Some("resource_not_found") => {
                            let direct_precise_target = server
                                .select_direct_precise_navigation_target(
                                    &corpora,
                                    &symbol_query,
                                    Self::file_beside_symbol(
                                        &corpora,
                                        params_for_blocking.path.as_deref(),
                                        params_for_blocking.repository_id.as_deref(),
                                    )
                                    .as_deref(),
                                    resource_budgets,
                                )?;
                            Err((direct_precise_target.ok_or(error)?, "symbol_precise_direct"))
                        }
                        Err(error) => return Err(error),
                    }
                };
                // The index can name uses of an external symbol, but there is no local
                // declaration for a client to open with a stable symbol id.
                let mut outside_selection = None;
                if let Ok(target) = &mut resolved_target
                    && let NavigationTargetSelection::Outside { uses, .. } = &mut target.selection
                    && let Some(uses) = uses.take()
                {
                    outside_selection = Some(Self::navigation_target_selection_summary_for_selection(
                        &corpora,
                        &target.symbol_query,
                        &target.selection,
                        target.resolution_source,
                    ));
                    resolved_target = Err((*uses, target.resolution_source));
                }
                let resolved_target = match resolved_target {
                    Ok(resolved_target) => resolved_target,
                    Err((mut direct_precise_target, source)) => {
                    if let Some(property) = direct_precise_target.graph
                        .typescript_accessor_property(&direct_precise_target.precise_target)
                    {
                        direct_precise_target.precise_target = property;
                    }
                    direct_precise_target.coverage_mode = covered(direct_precise_target.coverage_mode);
                    resolution_source = Some(source.to_owned());
                    selected_precise_symbol =
                        Some(direct_precise_target.precise_target.symbol.clone());
                    precise_artifacts_discovered =
                        direct_precise_target.ingest_stats.artifacts_discovered;
                    precise_artifacts_discovered_bytes =
                        direct_precise_target.ingest_stats.artifacts_discovered_bytes;
                    precise_artifacts_ingested =
                        direct_precise_target.ingest_stats.artifacts_ingested;
                    precise_artifacts_ingested_bytes =
                        direct_precise_target.ingest_stats.artifacts_ingested_bytes;
                    precise_artifacts_failed =
                        direct_precise_target.ingest_stats.artifacts_failed;
                    precise_artifacts_failed_bytes =
                        direct_precise_target.ingest_stats.artifacts_failed_bytes;
                    source_files_discovered =
                        direct_precise_target.source_files_discovered;

                    // A cursor selects one local variable. A name can match locals in several files.
                    let symbols = if resolve_by_location {
                        vec![direct_precise_target.precise_target.clone()]
                    } else {
                        Self::symbols_of_direct_precise_target(
                            &direct_precise_target,
                            &symbol_query,
                        )
                    };
                    let mut precise_references = symbols
                        .iter()
                        .flat_map(|symbol| {
                            let graph = &direct_precise_target.graph;
                            let repository_id = &direct_precise_target.repository_id;
                            if include_definition {
                                graph.precise_occurrences_for_symbol(repository_id, &symbol.symbol)
                            } else {
                                graph.precise_references_for_symbol(repository_id, &symbol.symbol)
                            }
                        })
                        .collect::<Vec<_>>();
                    precise_references.sort_by(|left, right| {
                        (&left.path, &left.range).cmp(&(&right.path, &right.range))
                    });
                    precise_reference_count = precise_references.len();
                    total_matches = precise_reference_count;
                    let open_places = direct_precise_target.graph.open_places_with_name_of(
                        &direct_precise_target.repository_id,
                        &direct_precise_target.precise_target,
                    );

                    let display_symbol = if direct_precise_target
                        .precise_target
                        .display_name
                        .is_empty()
                    {
                        // scip-go and scip-python can omit display names.
                        match symbol_query.is_empty() {
                            true => Self::precise_symbol_label(&direct_precise_target.precise_target),
                            false => symbol_query.clone(),
                        }
                    } else {
                        direct_precise_target.precise_target.display_name.clone()
                    };
                    let possible = direct_precise_target.graph
                        .possible_goose_references(Some(&direct_precise_target.precise_target));
                    let mut matches = precise_references
                        .into_iter()
                        .take(limit)
                        .map(|reference| ReferenceMatch {
                            match_id: None,
                            target_ref: None,
                            repository_id: direct_precise_target.repository_id.clone(),
                            symbol: display_symbol.clone(),
                            path: Self::canonicalize_navigation_path(
                                &direct_precise_target.root,
                                &reference.path,
                            ),
                            line: reference.range.start_line,
                            column: reference.range.start_column,
                            match_kind: if reference.is_definition() {
                                ReferenceMatchKind::Definition
                            } else {
                                ReferenceMatchKind::Reference
                            },
                            precision: Some(if possible(&reference) {
                                "heuristic"
                            } else {
                                Self::precise_match_precision(direct_precise_target.coverage_mode)
                            }.to_owned()),
                            // A field and a variable can share one shorthand span. Replaying
                            // just its coordinates would always select the field.
                            stable_symbol_id: (outside_selection.is_none()
                                && SymbolLanguage::of_names_in(Path::new(&reference.path)).is_some())
                                .then_some(reference.symbol),
                            fallback_reason: None,
                            container: None,
                            signature: None,
                            follow_up_structural: Vec::new(),
                        })
                        .collect::<Vec<_>>();
                    production_first(&mut matches, |row| &row.path);
                    let guesses = Self::guessed_references(
                        &direct_precise_target.graph,
                        &direct_precise_target.repository_id,
                        &direct_precise_target.root,
                        &direct_precise_target.precise_target,
                        false,
                    );
                    total_matches += guesses.len();
                    matches.extend(guesses.into_iter().map(|place| ReferenceMatch {
                        match_id: None,
                        target_ref: None,
                        stable_symbol_id: None,
                        repository_id: direct_precise_target.repository_id.clone(),
                        symbol: display_symbol.clone(),
                        path: Self::canonicalize_navigation_path(
                            &direct_precise_target.root,
                            &place.path,
                        ),
                        line: place.range.start_line,
                        column: place.range.start_column,
                        match_kind: ReferenceMatchKind::Reference,
                        precision: Some("heuristic".to_owned()),
                        fallback_reason: Some("precise_supplemented".to_owned()),
                        container: None,
                        signature: None,
                        follow_up_structural: Vec::new(),
                    }));
                    if params_for_blocking.include_follow_up_structural == Some(true) {
                        Self::populate_reference_match_follow_up_structural(
                            &direct_precise_target.root,
                            &mut matches,
                        );
                    }

                    let delegate = Self::kotlin_delegate_recovery(
                        &direct_precise_target.graph,
                        &direct_precise_target.root,
                        Some(&direct_precise_target.precise_target),
                        &mut direct_precise_target.coverage_mode,
                        "find_references",
                        matches.is_empty(),
                    );
                    let precision = if open_places.unwrap_or_default() > 0 {
                        "precise_partial"
                    } else {
                        Self::precise_resolution_precision(direct_precise_target.coverage_mode)
                    };
                    resolution_precision = Some(precision.to_owned());
                    let target_selection = outside_selection.unwrap_or_else(|| {
                        Self::navigation_target_selection_summary_for_direct(
                            if symbol_query.is_empty() {
                                &display_symbol
                            } else {
                                &symbol_query
                            },
                            Some(direct_precise_target.precise_target.symbol.clone()),
                            source,
                        )
                    });
                    let mut metadata = json!({
                        "precision": precision,
                        "heuristic": false,
                        "target_precise_symbol": direct_precise_target.precise_target.symbol,
                        "resolution_source": resolution_source.clone(),
                        "diagnostics_count": diagnostics_count,
                        "diagnostics": {
                            "manifest_walk": manifest_walk_diagnostics_count,
                            "manifest_read": manifest_read_diagnostics_count,
                            "symbol_extraction": symbol_extraction_diagnostics_count,
                            "source_read": source_read_diagnostics_count,
                            "total": diagnostics_count,
                        },
                        "precise": Self::precise_note_with_count(
                            direct_precise_target.coverage_mode,
                            &direct_precise_target.ingest_stats,
                            "reference_count",
                            precise_reference_count,
                        ),
                        "resource_budgets": resource_budget_metadata_for_blocking.clone(),
                        "resource_usage": {
                            "scip": {
                                "artifacts_discovered": direct_precise_target.ingest_stats.artifacts_discovered,
                                "artifacts_discovered_bytes": direct_precise_target.ingest_stats.artifacts_discovered_bytes,
                                "artifacts_ingested": direct_precise_target.ingest_stats.artifacts_ingested,
                                "artifacts_ingested_bytes": direct_precise_target.ingest_stats.artifacts_ingested_bytes,
                                "artifacts_failed": direct_precise_target.ingest_stats.artifacts_failed,
                                "artifacts_failed_bytes": direct_precise_target.ingest_stats.artifacts_failed_bytes,
                            },
                            "source": {
                                "files_discovered": source_files_discovered,
                                "files_loaded": source_files_loaded,
                                "bytes_loaded": source_bytes_loaded,
                            },
                        },
                    });
                    if let Some(count) = open_places {
                        metadata["open_places_with_this_name"] = json!(count);
                    }
                    let (metadata, note) =
                        Self::metadata_note_pair(attach_freshness(metadata));

                    return Ok(Json(FindReferencesResponse {
                        total_matches,
                        completeness: FriggMcpServer::navigation_completeness(
                            ResultUnit::Reference,
                            matches.len(),
                            Some(total_matches),
                            FriggMcpServer::navigation_mode_from_precision_label(
                                Some(precision),
                            ),
                            matches.len() < total_matches,
                            None,
                        ),
                        matches,
                        result_handle: None,
        handle_scope: None,
        handle_expires: None,
                        mode: FriggMcpServer::navigation_mode_from_precision_label(
                            Some(precision),
                        ),
                        target_selection: Some(target_selection),
                        metadata,
                        note,
                        recovery: delegate.unwrap_or_else(|| Self::field_reference_recovery(
                            precision, &direct_precise_target.graph, Some(&direct_precise_target.precise_target),
                        )),
                    }));
                    }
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
                        let (mode, mut metadata) = Self::answer_without_target(
                            &selection,
                            target_selection.as_ref(),
                            resolution_source.as_deref(),
                            ResultUnit::Reference,
                        );
                        metadata["diagnostics_count"] = json!(diagnostics_count);
                        metadata["resource_budgets"] = json!(resource_budget_metadata_for_blocking);
                        metadata["diagnostics"] = json!({
                                "manifest_walk": manifest_walk_diagnostics_count,
                                "manifest_read": manifest_read_diagnostics_count,
                                "symbol_extraction": symbol_extraction_diagnostics_count,
                                "source_read": source_read_diagnostics_count,
                                "total": diagnostics_count,
                            });
                        let (metadata, note) =
                            Self::metadata_note_pair(attach_freshness(metadata));
                        return Ok(Json(FindReferencesResponse {
                            total_matches: 0,
                            completeness: FriggMcpServer::navigation_completeness(
                                ResultUnit::Reference,
                                0,
                                Some(0),
                                mode,
                                false,
                                None,
                            ),
                            matches: Vec::new(),
                            result_handle: None,
                    handle_scope: None,
                    handle_expires: None,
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
                target_selection_same_rank_count = target_resolution.selected_rank_candidate_count;
                let target = target_resolution.candidate;
                selected_symbol_id = Some(target.id.clone());

                let target_corpus = target_resolution.corpus;
                source_files_discovered = target_corpus.source_paths.len();

                let heuristic_scip_signature =
                    Self::scip_signature(&cached_precise_graph.discovery.artifact_digests);
                let mut precise_coverage = covered(cached_precise_graph.coverage_mode);
                let graph = cached_precise_graph.graph;
                let target_precise_stats = cached_precise_graph.ingest_stats;
                precise_artifacts_discovered = target_precise_stats.artifacts_discovered;
                precise_artifacts_discovered_bytes = target_precise_stats.artifacts_discovered_bytes;
                precise_artifacts_ingested = target_precise_stats.artifacts_ingested;
                precise_artifacts_ingested_bytes = target_precise_stats.artifacts_ingested_bytes;
                precise_artifacts_failed = target_precise_stats.artifacts_failed;
                precise_artifacts_failed_bytes = target_precise_stats.artifacts_failed_bytes;

                // Keep the selected outline for follow-ups, but count and qualify
                // references against the property, not the accessor's local body.
                let precise_target = precise_targets.into_iter().next().map(|selected| {
                    graph.typescript_accessor_property(&selected).unwrap_or(selected)
                });
                if let Some(precise_target) = &precise_target {
                    selected_precise_symbol = Some(precise_target.symbol.clone());
                }

                let precise_references = precise_target
                    .as_ref()
                    .map(|precise_target| {
                        if include_definition {
                            graph.precise_occurrences_for_symbol(
                                &target_corpus.repository_id,
                                &precise_target.symbol,
                            )
                        } else {
                            graph.precise_references_for_symbol(
                                &target_corpus.repository_id,
                                &precise_target.symbol,
                            )
                        }
                    })
                    .unwrap_or_default();
                precise_reference_count = precise_references.len();

                // A known count, even zero, lets the built-in resolver limit guesses to
                // unresolved occurrences instead of scanning for every same-named token.
                let open_places = precise_target.as_ref().and_then(|target| {
                    graph.open_places_with_name_of(&target_corpus.repository_id, target)
                });
                // An outline can start before the indexed name. Trust an empty local
                // result only for a direct binding or an exact round trip to that outline.
                let indexed_local = || {
                    let id = &target_corpus.repository_id;
                    let Some(binding) = precise_target.as_ref() else { return false };
                    let Some(path) = crate::graph::local_symbol_file(&binding.symbol) else { return false };
                    graph.is_file_of_own_index(id, path)
                        && (target_resolution.precise_symbol.is_some()
                            || graph.precise_definition_occurrence_for_symbol(id, &binding.symbol)
                                .and_then(|site| Self::annotated_outline(&target_corpus, &graph, binding, &site))
                                .is_some_and(|outline| outline.stable_id == target.symbol.stable_id))
                };

                if !precise_references.is_empty()
                    || open_places.is_some()
                    || !include_definition
                        && precise_coverage == PreciseCoverageMode::Full
                        && indexed_local()
                {
                    let possible = graph.possible_goose_references(precise_target.as_ref());
                    let mut matches = precise_references
                        .into_iter()
                        .take(limit)
                        .map(|reference| {
                            let reference_path = PathBuf::from(&reference.path);
                            let absolute_path = if reference_path.is_absolute() {
                                reference_path
                            } else {
                                target.root.join(reference_path)
                            };

                            Self::selected_target_reference_match(
                                target_corpus.as_ref(),
                                &target,
                                SelectedReferenceMatchArgs {
                                    display_symbol: precise_target
                                        .as_ref()
                                        .map(|selected| selected.display_name.clone())
                                        .filter(|display_name| !display_name.is_empty())
                                        .unwrap_or_else(|| target.symbol.name.clone()),
                                    path: Self::relative_display_path(
                                        &target.root,
                                        &absolute_path,
                                    ),
                                    line: reference.range.start_line,
                                    column: reference.range.start_column,
                                    match_kind: if reference.is_definition() {
                                        ReferenceMatchKind::Definition
                                    } else {
                                        ReferenceMatchKind::Reference
                                    },
                                    precision: Some(if possible(&reference) {
                                        "heuristic"
                                    } else {
                                        Self::precise_match_precision(precise_coverage)
                                    }.to_owned()),
                                    fallback_reason: None,
                                },
                            )
                        })
                        .collect::<Vec<_>>();
                    production_first(&mut matches, |row| &row.path);
                    // A broad PHP scan would reintroduce names resolved to other symbols.
                    let should_supplement_php_method_references = open_places.is_none()
                        && target.symbol.language == SymbolLanguage::Php
                        && target.symbol.kind.as_str() == "method";
                    let guesses = precise_target.as_ref().map(|precise_target| {
                        Self::guessed_references(
                            graph.as_ref(),
                            &target_corpus.repository_id,
                            &target.root,
                            precise_target,
                            false,
                        )
                    });
                    let guesses = guesses.unwrap_or_default();
                    let mut heuristic_supplement_match_count = guesses.len();
                    matches.extend(guesses.into_iter().map(|place| {
                        Self::selected_target_reference_match(
                            target_corpus.as_ref(),
                            &target,
                            SelectedReferenceMatchArgs {
                                display_symbol: target.symbol.name.clone(),
                                path: Self::canonicalize_navigation_path(
                                    &target.root,
                                    &place.path,
                                ),
                                line: place.range.start_line,
                                column: place.range.start_column,
                                match_kind: ReferenceMatchKind::Reference,
                                precision: Some("heuristic".to_owned()),
                                fallback_reason: Some("precise_supplemented".to_owned()),
                            },
                        )
                    }));
                    let mut heuristic_supplement_error: Option<Value> = None;
                    if should_supplement_php_method_references {
                        match server.load_heuristic_references(
                            target_corpus.as_ref(),
                            &target.symbol,
                            heuristic_scip_signature.clone(),
                            resource_budgets,
                        ) {
                            Ok(loaded) => {
                                source_files_discovered = loaded.source_files_discovered;
                                source_read_diagnostics_count =
                                    loaded.source_read_diagnostics_count;
                                source_files_loaded = loaded.source_files_loaded;
                                source_bytes_loaded = loaded.source_bytes_loaded;
                                diagnostics_count += source_read_diagnostics_count;

                                let mut existing_match_locations = matches
                                    .iter()
                                    .map(|matched| {
                                        (
                                            matched.repository_id.clone(),
                                            matched.path.clone(),
                                            matched.line,
                                            matched.column,
                                        )
                                    })
                                    .collect::<BTreeSet<_>>();
                                let mut supplemental_matches = loaded
                                    .references
                                    .into_iter()
                                    .filter(|reference| {
                                        matches!(
                                            supported_language_for_path(
                                                &reference.path,
                                                LanguageCapability::StructuralSearch,
                                            ),
                                            Some(SymbolLanguage::Php | SymbolLanguage::Blade)
                                        )
                                    })
                                    .filter_map(|reference| {
                                        let relative_path = Self::relative_display_path(
                                            &target.root,
                                            &reference.path,
                                        );
                                        let key = (
                                            reference.repository_id.clone(),
                                            relative_path.clone(),
                                            reference.line,
                                            reference.column,
                                        );
                                        if !existing_match_locations.insert(key) {
                                            return None;
                                        }

                                        let (container, signature) = Self::symbol_context_for_stable_id(
                                            target_corpus.as_ref(),
                                            target.symbol.stable_id,
                                        );
                                        Some(ReferenceMatch {
                                            match_id: None,
                                            target_ref: None,
                                            stable_symbol_id: Some(target.id.clone()),
                                            repository_id: reference.repository_id,
                                            symbol: reference.symbol_name,
                                            path: relative_path,
                                            line: reference.line,
                                            column: reference.column,
                                            match_kind: ReferenceMatchKind::Reference,
                                            precision: Some("heuristic".to_owned()),
                                            fallback_reason: Some(
                                                "precise_supplemented".to_owned(),
                                            ),
                                            container,
                                            signature,
                                            follow_up_structural: Vec::new(),
                                        })
                                    })
                                    .collect::<Vec<_>>();
                                heuristic_supplement_match_count = supplemental_matches.len();
                                let remaining = limit.saturating_sub(matches.len());
                                if supplemental_matches.len() > remaining {
                                    supplemental_matches.truncate(remaining);
                                }
                                matches.extend(supplemental_matches);
                            }
                            Err(error) => {
                                heuristic_supplement_error = Some(json!({
                                    "code": error_code_tag(&error),
                                    "message": error.message,
                                    "data": error.data,
                                }));
                            }
                        }
                    }
                    if params_for_blocking.include_follow_up_structural == Some(true) {
                        Self::populate_reference_match_follow_up_structural(
                            &target.root,
                            &mut matches,
                        );
                    }
                    total_matches = precise_reference_count + heuristic_supplement_match_count;

                    let delegate = Self::kotlin_delegate_recovery(
                        &graph,
                        &target.root,
                        precise_target.as_ref(),
                        &mut precise_coverage,
                        "find_references",
                        matches.is_empty(),
                    );
                    let precision = if heuristic_supplement_match_count > 0
                        || open_places.unwrap_or_default() > 0
                    {
                        "precise_partial"
                    } else {
                        Self::precise_resolution_precision(precise_coverage)
                    };
                    resolution_precision = Some(precision.to_owned());
                    let mut metadata = json!({
                        "precision": precision,
                        "heuristic": false,
                        "target_symbol_id": target.id,
                        "target_precise_symbol": precise_target
                            .as_ref()
                            .map(|selected| selected.symbol.clone()),
                        "resolution_source": resolution_source.clone(),
                        "target_selection": Self::navigation_target_selection_note(
                            &symbol_query,
                            &target,
                            target_selection_candidate_count,
                            target_selection_same_rank_count,
                        ),
                        "diagnostics_count": diagnostics_count,
                        "diagnostics": {
                            "manifest_walk": manifest_walk_diagnostics_count,
                            "manifest_read": manifest_read_diagnostics_count,
                            "symbol_extraction": symbol_extraction_diagnostics_count,
                            "source_read": source_read_diagnostics_count,
                            "total": diagnostics_count,
                        },
                        "precise": Self::precise_note_with_count(
                            precise_coverage,
                            &target_precise_stats,
                            "reference_count",
                            precise_reference_count,
                        ),
                        "resource_budgets": resource_budget_metadata_for_blocking.clone(),
                        "resource_usage": {
                            "scip": {
                                "artifacts_discovered": target_precise_stats.artifacts_discovered,
                                "artifacts_discovered_bytes": target_precise_stats.artifacts_discovered_bytes,
                                "artifacts_ingested": target_precise_stats.artifacts_ingested,
                                "artifacts_ingested_bytes": target_precise_stats.artifacts_ingested_bytes,
                                "artifacts_failed": target_precise_stats.artifacts_failed,
                                "artifacts_failed_bytes": target_precise_stats.artifacts_failed_bytes,
                            },
                            "source": {
                                "files_discovered": source_files_discovered,
                                "files_loaded": source_files_loaded,
                                "bytes_loaded": source_bytes_loaded,
                            },
                        },
                        "heuristic_supplement": if should_supplement_php_method_references
                            || heuristic_supplement_match_count > 0
                        {
                            Some(json!({
                                "eligible": true,
                                "applied": heuristic_supplement_match_count > 0,
                                "match_count": heuristic_supplement_match_count,
                                "error": heuristic_supplement_error,
                            }))
                        } else {
                            None
                        },
                    });
                    if let Some(count) = open_places {
                        metadata["open_places_with_this_name"] = json!(count);
                    }
                    let (metadata, note) = Self::metadata_note_pair(attach_freshness(metadata));

                    return Ok(Json(FindReferencesResponse {
                        total_matches,
                        completeness: FriggMcpServer::navigation_completeness(
                            ResultUnit::Reference,
                            matches.len(),
                            Some(total_matches),
                            FriggMcpServer::navigation_mode_from_precision_label(Some(precision)),
                            matches.len() < total_matches,
                            None,
                        ),
                        matches,
                        result_handle: None,
                    handle_scope: None,
                    handle_expires: None,
                        mode: FriggMcpServer::navigation_mode_from_precision_label(Some(
                            precision,
                        )),
                        target_selection: target_selection.clone(),
                        metadata,
                        note,
                        recovery: delegate.unwrap_or_else(|| {
                            Self::field_reference_recovery(precision, &graph, precise_target.as_ref())
                        }),
                    }));
                }

                let loaded = server.load_heuristic_references(
                    target_corpus.as_ref(),
                    &target.symbol,
                    heuristic_scip_signature,
                    resource_budgets,
                )?;
                source_files_discovered = loaded.source_files_discovered;
                source_read_diagnostics_count = loaded.source_read_diagnostics_count;
                source_files_loaded = loaded.source_files_loaded;
                source_bytes_loaded = loaded.source_bytes_loaded;
                let all_references = loaded.references;
                total_matches = all_references.len() + usize::from(include_definition);
                let references = all_references.into_iter().take(limit).collect::<Vec<_>>();

                let mut high_confidence = 0usize;
                let mut medium_confidence = 0usize;
                let mut low_confidence = 0usize;
                let mut graph_evidence = 0usize;
                let mut lexical_evidence = 0usize;

                let mut matches = Vec::new();
                if include_definition {
                    matches.push(Self::selected_target_reference_match(
                        target_corpus.as_ref(),
                        &target,
                        SelectedReferenceMatchArgs {
                            display_symbol: target.symbol.name.clone(),
                            path: String::new(),
                            line: target.symbol.line,
                            column: target.symbol.span.start_column,
                            match_kind: ReferenceMatchKind::Definition,
                            precision: Some("heuristic".to_owned()),
                            fallback_reason: Some("precise_absent".to_owned()),
                        },
                    ));
                }

                matches.extend(references.iter().map(|reference| {
                        match reference.confidence {
                            HeuristicReferenceConfidence::High => high_confidence += 1,
                            HeuristicReferenceConfidence::Medium => medium_confidence += 1,
                            HeuristicReferenceConfidence::Low => low_confidence += 1,
                        }
                        match &reference.evidence {
                            HeuristicReferenceEvidence::GraphRelation { .. } => graph_evidence += 1,
                            HeuristicReferenceEvidence::LexicalToken => lexical_evidence += 1,
                        }

                        Self::selected_target_reference_match(
                            target_corpus.as_ref(),
                            &target,
                            SelectedReferenceMatchArgs {
                                display_symbol: reference.symbol_name.clone(),
                                path: Self::relative_display_path(
                                    &target.root,
                                    &reference.path,
                                ),
                                line: reference.line,
                                column: reference.column,
                                match_kind: ReferenceMatchKind::Reference,
                                precision: Some("heuristic".to_owned()),
                                fallback_reason: Some("precise_absent".to_owned()),
                            },
                        )
                    }));
                if matches.len() > limit {
                    matches.truncate(limit);
                }
                if params_for_blocking.include_follow_up_structural == Some(true) {
                    Self::populate_reference_match_follow_up_structural(&target.root, &mut matches);
                }

                diagnostics_count += source_read_diagnostics_count;
                let metadata = json!({
                    "precision": "heuristic",
                    "heuristic": true,
                    "fallback_reason": "precise_absent",
                    "precise_absence_reason": Self::precise_absence_reason(
                        precise_coverage,
                        &target_precise_stats,
                        precise_reference_count,
                    ),
                    "target_symbol_id": target.id,
                    "resolution_source": resolution_source.clone(),
                    "target_selection": Self::navigation_target_selection_note(
                        &symbol_query,
                        &target,
                        target_selection_candidate_count,
                        target_selection_same_rank_count,
                    ),
                    "confidence": {
                        "high": high_confidence,
                        "medium": medium_confidence,
                        "low": low_confidence,
                    },
                    "evidence": {
                        "graph_relation": graph_evidence,
                        "lexical_token": lexical_evidence,
                    },
                    "diagnostics_count": diagnostics_count,
                    "diagnostics": {
                        "manifest_walk": manifest_walk_diagnostics_count,
                        "manifest_read": manifest_read_diagnostics_count,
                        "symbol_extraction": symbol_extraction_diagnostics_count,
                        "source_read": source_read_diagnostics_count,
                        "total": diagnostics_count,
                    },
                    "precise": Self::precise_note_with_count(
                        precise_coverage,
                        &target_precise_stats,
                        "reference_count",
                        precise_reference_count,
                    ),
                    "resource_budgets": resource_budget_metadata_for_blocking.clone(),
                    "resource_usage": {
                        "scip": {
                            "artifacts_discovered": target_precise_stats.artifacts_discovered,
                            "artifacts_discovered_bytes": target_precise_stats.artifacts_discovered_bytes,
                            "artifacts_ingested": target_precise_stats.artifacts_ingested,
                            "artifacts_ingested_bytes": target_precise_stats.artifacts_ingested_bytes,
                            "artifacts_failed": target_precise_stats.artifacts_failed,
                            "artifacts_failed_bytes": target_precise_stats.artifacts_failed_bytes,
                        },
                        "source": {
                            "files_discovered": source_files_discovered,
                            "files_loaded": source_files_loaded,
                            "bytes_loaded": source_bytes_loaded,
                        },
                    },
                });
                let (metadata, note) = Self::metadata_note_pair(attach_freshness(metadata));
                resolution_precision = Some("heuristic".to_owned());

                Ok(Json(FindReferencesResponse {
                    total_matches,
                    completeness: FriggMcpServer::navigation_completeness(
                        ResultUnit::Reference,
                        matches.len(),
                        Some(total_matches),
                        NavigationMode::HeuristicNoPrecise,
                        matches.len() < total_matches,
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
                    recovery: RecoveryFields::default(),
                }))
            })();
            let precision_mode =
                FriggMcpServer::provenance_precision_mode_from_label(resolution_precision.as_deref());
            let fallback_reason = if precision_mode == WorkloadPrecisionMode::Heuristic {
                Some(WorkloadFallbackReason::PreciseAbsent)
            } else {
                None
            };
            let metadata = FriggMcpServer::provenance_normalized_workload_metadata(
                execution_context_for_blocking.tool_name,
                &scoped_repository_ids,
                precision_mode,
                fallback_reason,
                None,
                None,
            );
            let result = result.map(|Json(mut response)| {
                server.paginate_navigation_rows(
                    &mut response.matches,
                    &mut response.completeness,
                    response.mode,
                    page_limit,
                    resume_offset,
                    continuation_binding.clone(),
                );
                response.total_matches = response.completeness.total.unwrap_or(response.matches.len());
                Json(response)
            });
            let provenance_result = server.record_provenance_with_outcome_and_metadata(
                execution_context_for_blocking.tool_name,
                execution_context_for_blocking.repository_hint.as_deref(),
                json!({
                    "repository_id": execution_context_for_blocking.repository_hint,
                    "symbol": params_for_blocking
                        .symbol
                        .as_ref()
                        .map(|symbol| Self::bounded_text(symbol)),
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
                    "scoped_repository_ids": scoped_repository_ids.clone(),
                    "total_matches": total_matches,
                    "selected_symbol_id": selected_symbol_id.clone(),
                    "selected_precise_symbol": selected_precise_symbol.clone(),
                    "resolution_precision": resolution_precision.clone(),
                    "resolution_source": resolution_source.clone(),
                    "diagnostics_count": diagnostics_count,
                    "diagnostics": {
                        "manifest_walk": manifest_walk_diagnostics_count,
                        "manifest_read": manifest_read_diagnostics_count,
                        "symbol_extraction": symbol_extraction_diagnostics_count,
                        "source_read": source_read_diagnostics_count,
                        "total": diagnostics_count,
                    },
                    "precise_artifacts_discovered": precise_artifacts_discovered,
                    "precise_artifacts_discovered_bytes": precise_artifacts_discovered_bytes,
                    "precise_artifacts_ingested": precise_artifacts_ingested,
                    "precise_artifacts_ingested_bytes": precise_artifacts_ingested_bytes,
                    "precise_artifacts_failed": precise_artifacts_failed,
                    "precise_artifacts_failed_bytes": precise_artifacts_failed_bytes,
                    "precise_reference_count": precise_reference_count,
                    "resource_budgets": resource_budget_metadata_for_blocking.clone(),
                    "source_files_discovered": source_files_discovered,
                    "source_files_loaded": source_files_loaded,
                    "source_bytes_loaded": source_bytes_loaded,
                }),
                Self::provenance_outcome(&result),
                Some(metadata),
            );

            let result = result.map(|Json(response)| {
                Json(server.present_find_references_response(
                    response,
                    params_for_blocking.response_mode,
                    &held_corpora,
                ))
            });
            FindReferencesExecution {
                result,
                provenance_result,
                scoped_repository_ids,
                total_matches,
                selected_symbol_id,
                selected_precise_symbol,
                resolution_precision,
                resolution_source,
                diagnostics_count,
                manifest_walk_diagnostics_count,
                manifest_read_diagnostics_count,
                symbol_extraction_diagnostics_count,
                source_read_diagnostics_count,
                precise_artifacts_discovered,
                precise_artifacts_discovered_bytes,
                precise_artifacts_ingested,
                precise_artifacts_ingested_bytes,
                precise_artifacts_failed,
                precise_artifacts_failed_bytes,
                precise_reference_count,
                source_files_discovered,
                source_files_loaded,
                source_bytes_loaded,
                effective_limit,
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::indexer::SymbolKind;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_workspace_root(test_name: &str) -> PathBuf {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        std::env::temp_dir().join(format!(
            "frigg-find-references-{test_name}-{nonce}-{}",
            std::process::id()
        ))
    }

    fn test_symbol(path: PathBuf) -> SymbolDefinition {
        SymbolDefinition {
            stable_id: blake3::hash(b"repo::Target").into(),
            language: SymbolLanguage::Rust,
            kind: SymbolKind::Function,
            name: "Target".to_owned(),
            path: path.into(),
            line: 1,
            span: SourceSpan {
                start_byte: 0,
                end_byte: 6,
                start_line: 1,
                start_column: 1,
                end_line: 1,
                end_column: 7,
            },
        }
    }

    fn test_corpus(
        root: PathBuf,
        source_paths: Vec<PathBuf>,
        target_symbol: SymbolDefinition,
    ) -> RepositorySymbolCorpus {
        RepositorySymbolCorpus {
            repository_id: "repo".to_owned(),
            runtime_repository_id: "repo".to_owned(),
            root,
            root_signature: "test-root-signature".to_owned(),
            source_paths,
            symbols: vec![target_symbol],
            container_symbol_index_by_index: vec![None],
            canonical_symbol_names: vec![None],
            rust_symbol_context_by_index: vec![None],
            ..RepositorySymbolCorpus::default()
        }
    }

    #[cfg(unix)]
    #[test]
    fn load_heuristic_references_rejects_symlink_escape_source() {
        let workspace_root = temp_workspace_root("symlink-escape-source");
        let repo_root = workspace_root.join("repo");
        let src_root = repo_root.join("src");
        fs::create_dir_all(repo_root.join(".git")).expect("repo git marker should be creatable");
        fs::create_dir_all(&src_root).expect("fixture src root should be creatable");

        let target_path = src_root.join("target.rs");
        let safe_path = src_root.join("safe.rs");
        let symlink_path = src_root.join("leak.rs");
        let outside_path = workspace_root.join("outside_secret.rs");
        fs::write(&target_path, "fn Target() {}\n").expect("target fixture should be writable");
        fs::write(&safe_path, "fn inside() { Target(); }\n")
            .expect("inside fixture should be writable");
        fs::write(&outside_path, "fn outside() { Target(); }\n")
            .expect("outside fixture should be writable");
        std::os::unix::fs::symlink(&outside_path, &symlink_path)
            .expect("symlink fixture should be creatable");

        let server = FriggMcpServer::new_with_runtime_options(
            FriggConfig::from_workspace_roots(vec![repo_root.clone()])
                .expect("workspace root must produce valid config"),
            false,
        );
        let target_symbol = test_symbol(target_path.clone());
        let corpus = test_corpus(
            repo_root,
            vec![safe_path.clone(), symlink_path.clone()],
            target_symbol.clone(),
        );

        let loaded = server
            .load_heuristic_references(
                &corpus,
                &target_symbol,
                "test-scip-signature".to_owned(),
                server.find_references_resource_budgets(),
            )
            .expect("heuristic references should load");

        assert_eq!(loaded.source_files_discovered, 2);
        assert_eq!(loaded.source_files_loaded, 1);
        assert_eq!(loaded.source_read_diagnostics_count, 1);
        assert!(loaded.source_bytes_loaded > 0);
        assert_eq!(loaded.references.len(), 1);
        assert_eq!(loaded.references[0].path, safe_path);

        let _ = fs::remove_dir_all(workspace_root);
    }
}
