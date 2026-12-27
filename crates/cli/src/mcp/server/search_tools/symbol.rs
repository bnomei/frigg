//! `search_symbol` implementation over cached repository symbol corpora.
//!
//! Queries cached per-repository symbol corpora with manifest freshness bounds for
//! navigation-oriented lookup.

use super::*;
use crate::mcp::server_cache::ContinuationBinding;
use crate::mcp::types::{
    ResultCompleteness, ResultIncompleteReason, ResultTruncationReason, ResultUnit,
};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

impl FriggMcpServer {
    pub(crate) async fn search_symbol_impl(
        &self,
        params: SearchSymbolParams,
    ) -> Result<Json<SearchSymbolResponse>, ErrorData> {
        let execution_context =
            self.read_only_tool_execution_context("search_symbol", params.repository_id.clone());
        let execution_context_for_blocking = execution_context.clone();
        let params_for_blocking = params.clone();
        let server = self.clone();
        let execution = self
            .run_cancellable_search_blocking(&execution_context, move || {
                let mut scoped_repository_ids: Vec<String> = Vec::new();
                let mut diagnostics_count = 0usize;
                let mut manifest_walk_diagnostics_count = 0usize;
                let mut manifest_read_diagnostics_count = 0usize;
                let mut symbol_extraction_diagnostics_count = 0usize;
                let mut effective_limit: Option<usize> = None;
                let result = (|| -> Result<Json<SearchSymbolResponse>, ErrorData> {
                    let query = params_for_blocking.query.trim().to_owned();
                    if query.is_empty() {
                        return Err(Self::invalid_params("query must not be empty", None));
                    }

                    let path_regex = match params_for_blocking.path_regex.clone() {
                        Some(raw) => Some(compile_safe_regex(&raw).map_err(|err| {
                            Self::invalid_params(
                                format!("invalid path_regex: {err}"),
                                Some(serde_json::json!({
                                    "path_regex": raw,
                                    "regex_error_code": err.code(),
                                })),
                            )
                        })?),
                        None => None,
                    };
                    let path_class_filter = Some(
                        params_for_blocking
                            .path_class
                            .unwrap_or(SearchSymbolPathClass::Runtime),
                    );
                    let query_lower = query.to_ascii_lowercase();
                    let query_looks_canonical =
                        query.contains('\\') || query.contains("::") || query.contains('$');
                    let limit = params_for_blocking
                        .limit
                        .unwrap_or(server.config.max_search_results)
                        .min(server.config.max_search_results.max(1));
                    effective_limit = Some(limit);
                    let scoped_execution_context = server.scoped_read_only_tool_execution_context(
                        execution_context_for_blocking.tool_name,
                        execution_context_for_blocking.repository_hint.clone(),
                        RepositoryResponseCacheFreshnessMode::ManifestOnly,
                    )?;
                    let cache_freshness = scoped_execution_context.cache_freshness;

                    let corpora = server.collect_repository_symbol_corpora(
                        params_for_blocking.repository_id.as_deref(),
                    )?;
                    scoped_repository_ids = corpora
                        .iter()
                        .map(|corpus| corpus.repository_id.clone())
                        .collect::<Vec<_>>();
                    let snapshot_fingerprints = cache_freshness
                        .scopes
                        .as_ref()
                        .map(|scopes| {
                            scopes
                                .iter()
                                .map(|scope| {
                                    format!("{}:{}", scope.repository_id, scope.snapshot_id)
                                })
                                .collect::<Vec<_>>()
                        })
                        .unwrap_or_default();
                    let request_digest = Self::search_symbol_continuation_digest(
                        &query,
                        &params_for_blocking,
                        &scoped_repository_ids,
                    );
                    let resume_offset = match params_for_blocking.continuation.as_deref() {
                        Some(token) => server
                            .session_continuation_lookup(
                                token,
                                "search_symbol",
                                &request_digest,
                                &scoped_repository_ids,
                                &snapshot_fingerprints,
                                ResultUnit::Symbol,
                            )
                            .map(|binding| binding.next_position)
                            .map_err(|error| {
                                Self::invalid_params(
                                    error.message.clone(),
                                    Some(json!({ "continuation": error })),
                                )
                            })?,
                        None => 0,
                    };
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

                    let mut ranked_matches: Vec<RankedSymbolMatch> = Vec::new();
                    for corpus in &corpora {
                        if crate::mcp::search_work_should_stop() {
                            return Err(Self::timeout(
                                "search_symbol was cancelled",
                                Some(json!({ "operation": "search_symbol" })),
                            ));
                        }
                        ranked_matches.extend(Self::ranked_blood_matches(
                            corpus,
                            &query,
                            path_class_filter,
                            path_regex.as_ref(),
                        ));
                        if query_looks_canonical {
                            if let Some(symbol_indices) =
                                corpus.symbol_indices_by_canonical_name.get(&query)
                            {
                                for symbol_index in symbol_indices {
                                    if let Some(candidate) = Self::build_ranked_symbol_match(
                                        corpus,
                                        *symbol_index,
                                        0,
                                        path_class_filter,
                                        path_regex.as_ref(),
                                    ) {
                                        ranked_matches.push(candidate);
                                    }
                                }
                            }
                            if let Some(symbol_indices) = corpus
                                .symbol_indices_by_lower_canonical_name
                                .get(&query_lower)
                            {
                                for symbol_index in symbol_indices {
                                    if corpus
                                        .canonical_symbol_name_by_stable_id
                                        .get(corpus.symbols[*symbol_index].stable_id.as_str())
                                        .is_some_and(|canonical| canonical != &query)
                                        && let Some(candidate) = Self::build_ranked_symbol_match(
                                            corpus,
                                            *symbol_index,
                                            1,
                                            path_class_filter,
                                            path_regex.as_ref(),
                                        )
                                    {
                                        ranked_matches.push(candidate);
                                    }
                                }
                            }
                            let canonical_matches: std::collections::btree_map::Range<
                                '_,
                                String,
                                Vec<usize>,
                            > = corpus
                                .symbol_indices_by_lower_canonical_name
                                .range(query_lower.clone()..);
                            for (canonical_name, symbol_indices) in canonical_matches {
                                if !canonical_name.starts_with(&query_lower) {
                                    break;
                                }
                                if canonical_name == &query_lower {
                                    continue;
                                }
                                for symbol_index in symbol_indices {
                                    if let Some(candidate) = Self::build_ranked_symbol_match(
                                        corpus,
                                        *symbol_index,
                                        2,
                                        path_class_filter,
                                        path_regex.as_ref(),
                                    ) {
                                        ranked_matches.push(candidate);
                                    }
                                }
                            }
                        }

                        let name_rank_offset = if query_looks_canonical { 3 } else { 0 };
                        if let Some(symbol_indices) = corpus.symbol_indices_by_name.get(&query) {
                            for symbol_index in symbol_indices {
                                if let Some(candidate) = Self::build_ranked_symbol_match(
                                    corpus,
                                    *symbol_index,
                                    name_rank_offset,
                                    path_class_filter,
                                    path_regex.as_ref(),
                                ) {
                                    ranked_matches.push(candidate);
                                }
                            }
                        }
                        if let Some(symbol_indices) =
                            corpus.symbol_indices_by_lower_name.get(&query_lower)
                        {
                            for symbol_index in symbol_indices {
                                if corpus.symbols[*symbol_index].name != query
                                    && let Some(candidate) = Self::build_ranked_symbol_match(
                                        corpus,
                                        *symbol_index,
                                        name_rank_offset + 1,
                                        path_class_filter,
                                        path_regex.as_ref(),
                                    )
                                {
                                    ranked_matches.push(candidate);
                                }
                            }
                        }
                        let normalized_matches: std::collections::btree_map::Range<
                            '_,
                            String,
                            Vec<usize>,
                        > = corpus
                            .symbol_indices_by_lower_name
                            .range(query_lower.clone()..);
                        for (normalized_name, symbol_indices) in normalized_matches {
                            if !normalized_name.starts_with(&query_lower) {
                                break;
                            }
                            if normalized_name == &query_lower {
                                continue;
                            }
                            for symbol_index in symbol_indices {
                                if let Some(candidate) = Self::build_ranked_symbol_match(
                                    corpus,
                                    *symbol_index,
                                    name_rank_offset + 2,
                                    path_class_filter,
                                    path_regex.as_ref(),
                                ) {
                                    ranked_matches.push(candidate);
                                }
                            }
                        }
                    }
                    for corpus in &corpora {
                        for (symbol_index, symbol) in corpus.symbols.iter().enumerate() {
                            if symbol_index % 256 == 0 && crate::mcp::search_work_should_stop() {
                                return Err(Self::timeout(
                                    "search_symbol was cancelled",
                                    Some(json!({ "operation": "search_symbol" })),
                                ));
                            }
                            if Self::symbol_name_match_rank(&symbol.name, &query, &query_lower)
                                != Some(3)
                            {
                                continue;
                            }
                            if let Some(candidate) = Self::build_ranked_symbol_match(
                                corpus,
                                symbol_index,
                                if query_looks_canonical { 6 } else { 3 },
                                path_class_filter,
                                path_regex.as_ref(),
                            ) {
                                ranked_matches.push(candidate);
                            }
                        }
                    }

                    Self::sort_ranked_symbol_matches(&mut ranked_matches);
                    Self::dedup_ranked_symbol_matches(&mut ranked_matches);
                    let total_symbols = ranked_matches.len();
                    let matches = ranked_matches
                        .into_iter()
                        .skip(resume_offset)
                        .take(limit)
                        .map(|ranked| ranked.matched)
                        .collect::<Vec<_>>();
                    let rows_omitted = resume_offset.saturating_add(matches.len()) < total_symbols;
                    let coverage_is_exact = diagnostics_count == 0;
                    let continuation = (rows_omitted
                        && !matches.is_empty()
                        && coverage_is_exact
                        && !snapshot_fingerprints.is_empty())
                    .then(|| {
                        server.store_session_continuation(ContinuationBinding {
                            tool: "search_symbol",
                            request_digest: request_digest.clone(),
                            repository_ids: scoped_repository_ids.clone(),
                            snapshot_fingerprints: snapshot_fingerprints.clone(),
                            unit: ResultUnit::Symbol,
                            next_position: resume_offset.saturating_add(matches.len()),
                        })
                    });
                    let completeness = ResultCompleteness::try_new(
                        ResultUnit::Symbol,
                        matches.len(),
                        coverage_is_exact.then_some(total_symbols),
                        coverage_is_exact && !rows_omitted,
                        rows_omitted,
                        rows_omitted
                            .then_some(ResultTruncationReason::PageLimit)
                            .into_iter()
                            .collect(),
                        (!coverage_is_exact)
                            .then_some(ResultIncompleteReason::DiagnosticCoverage)
                            .into_iter()
                            .collect(),
                        continuation,
                    )
                    .map_err(|error| {
                        Self::invalid_params(
                            format!("invalid search completeness state: {error}"),
                            None,
                        )
                    })?;

                    let metadata = json!({
                        "source": "tree_sitter",
                        "freshness_basis": cache_freshness.basis.clone(),
                        "diagnostics_count": diagnostics_count,
                        "diagnostics": {
                            "manifest_walk": manifest_walk_diagnostics_count,
                            "manifest_read": manifest_read_diagnostics_count,
                            "symbol_extraction": symbol_extraction_diagnostics_count,
                            "total": diagnostics_count,
                        },
                        "heuristic": false,
                        "path_class": path_class_filter.map(|value| value.as_str()),
                        "path_regex": params_for_blocking.path_regex.clone(),
                        "path_class_sort": "runtime_first",
                        "path_class_default": "runtime",
                    });
                    let (metadata, note) = Self::metadata_note_pair(metadata);
                    let response = SearchSymbolResponse {
                        matches,
                        completeness,
                        result_handle: None,
                        handle_scope: None,
                        handle_expires: None,
                        latency_class: None,
                        metadata,
                        note,
                        recovery: RecoveryFields::default(),
                    };
                    Ok(Json(server.present_search_symbol_response(
                        response,
                        params_for_blocking.response_mode,
                        Some(&params_for_blocking),
                        &corpora,
                    )))
                })();

                SearchSymbolExecution {
                    result,
                    scoped_repository_ids,
                    diagnostics_count,
                    manifest_walk_diagnostics_count,
                    manifest_read_diagnostics_count,
                    symbol_extraction_diagnostics_count,
                    effective_limit,
                }
            })
            .await?;

        let result = execution.result;
        let metadata = execution_context.normalized_workload(
            &execution.scoped_repository_ids,
            WorkloadPrecisionMode::Precise,
        );
        let provenance_result = self
            .record_provenance_blocking_with_metadata(
                "search_symbol",
                execution_context.repository_hint.as_deref(),
                json!({
                    "repository_id": execution_context.repository_hint,
                    "query": Self::bounded_text(&params.query),
                    "path_class": params.path_class.map(|value| value.as_str().to_owned()),
                    "path_regex": params.path_regex.map(|value| Self::bounded_text(&value)),
                    "limit": params.limit,
                    "effective_limit": execution.effective_limit,
                }),
                json!({
                    "scoped_repository_ids": execution.scoped_repository_ids,
                    "diagnostics_count": execution.diagnostics_count,
                    "diagnostics": {
                        "manifest_walk": execution.manifest_walk_diagnostics_count,
                        "manifest_read": execution.manifest_read_diagnostics_count,
                        "symbol_extraction": execution.symbol_extraction_diagnostics_count,
                        "total": execution.diagnostics_count,
                    },
                }),
                Some(metadata),
                &result,
            )
            .await;
        self.finalize_read_only_tool(&execution_context, result, provenance_result)
    }

    fn search_symbol_continuation_digest(
        query: &str,
        params: &SearchSymbolParams,
        repository_ids: &[String],
    ) -> String {
        let normalized = json!({
            "query": query,
            "repository_id": params.repository_id,
            "repository_ids": repository_ids,
            "path_class": params.path_class,
            "path_regex": params.path_regex,
            "limit": params.limit,
            "unit": ResultUnit::Symbol,
        });
        let mut hasher = DefaultHasher::new();
        normalized.to_string().hash(&mut hasher);
        format!("search-symbol-v2:{:016x}", hasher.finish())
    }
}
