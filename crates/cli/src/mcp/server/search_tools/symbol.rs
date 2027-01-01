//! `search_symbol` ranks full names, prefixes, and substring matches across repository corpora.

use super::*;
use crate::indexer::SymbolKind;
use crate::languages::blood_native_alias;
use crate::mcp::server_cache::ContinuationBinding;
use crate::mcp::types::{
    NextActionRole, NextActionTarget, ResultCompleteness, ResultIncompleteReason,
    ResultTruncationReason, ResultUnit, SearchPatternType, canonical_next_action,
};
use rayon::prelude::*;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

const NAMES_PER_TASK: usize = 4096;

impl FriggMcpServer {
    /// Pages deduplicated symbols across the selected repositories. Incomplete corpora
    /// or extraction diagnostics suppress the exact total and continuation, not the hits.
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
                    let snapshot_fingerprints = cache_freshness.file_versions.clone();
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

                    let mut files = RankedFiles::default();
                    let find = |path_class_filter, files: &mut RankedFiles| {
                        Self::ranked_symbol_matches(
                            &corpora,
                            &query,
                            path_class_filter,
                            path_regex.as_ref(),
                            files,
                        )
                    };
                    let mut path_class_filter = params_for_blocking
                        .path_class
                        .unwrap_or(SearchSymbolPathClass::Runtime);
                    let mut ranked_matches = find(path_class_filter, &mut files)?;
                    // Only the implicit runtime filter may broaden to include unclassified paths.
                    if ranked_matches.is_empty() && params_for_blocking.path_class.is_none() {
                        path_class_filter = SearchSymbolPathClass::Any;
                        // No name reached the path filters: widening cannot change the result.
                        if files.has_candidates() {
                            ranked_matches = find(path_class_filter, &mut files)?;
                        }
                    }
                    let total_symbols = ranked_matches.len();
                    let mut recovery = if total_symbols == 0 && files.has_candidates() {
                        if path_class_filter == SearchSymbolPathClass::Runtime
                            && path_regex.is_none()
                        {
                            RecoveryFields::runtime_zero_name_known(&query)
                        } else {
                            RecoveryFields::scoped_miss(
                                &query,
                                params_for_blocking.path_regex.as_deref(),
                                params_for_blocking
                                    .path_class
                                    .map(SearchSymbolPathClass::as_str),
                            )
                        }
                    } else {
                        RecoveryFields::default()
                    };
                    let mut page = ranked_matches.iter().skip(resume_offset).take(limit);
                    // Read at most one service file, and only for an exact name on this page.
                    let leaf = query.rsplit('.').next().unwrap_or_default();
                    if let Some((corpus, service, method)) = page.find_map(|row| {
                        let method = row.symbol();
                        if method.language != SymbolLanguage::Blood
                            || method.kind != SymbolKind::Method
                            || method.name != leaf
                        {
                            return None;
                        }
                        let corpus = row.corpus;
                        let service = &corpus.symbols
                            [corpus.container_symbol_index_by_index[row.symbol_index]?];
                        (service.kind == SymbolKind::Interface).then_some((corpus, service, method))
                    }) && let Some(source) = corpus.source_within_root(&method.path)
                        && let Some(alias) = blood_native_alias(&source, service, method)
                    {
                        recovery.next_actions.push(canonical_next_action(
                            "blood-native-alias",
                            NextActionRole::VerifyExact,
                            0,
                            NextActionTarget::SearchText(SearchTextParams {
                                query: alias.to_owned(),
                                repository_id: Some(corpus.repository_id.clone()),
                                pattern_type: Some(SearchPatternType::Literal),
                                word: Some(true),
                                case_sensitive: Some(true),
                                ..Default::default()
                            }),
                            format!(
                                "search this repository for the native name declared by {}.{}",
                                service.name, method.name
                            ),
                        ));
                    }
                    let matches = ranked_matches
                        .into_iter()
                        .skip(resume_offset)
                        .take(limit)
                        .map(Self::symbol_match)
                        .collect::<Vec<_>>();
                    let rows_omitted = resume_offset.saturating_add(matches.len()) < total_symbols;
                    let is_incomplete = corpora.iter().any(|corpus| corpus.is_incomplete);
                    let coverage_is_exact = diagnostics_count == 0 && !is_incomplete;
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
                        [
                            (
                                diagnostics_count > 0,
                                ResultIncompleteReason::DiagnosticCoverage,
                            ),
                            (is_incomplete, ResultIncompleteReason::IndexIsBeingWritten),
                        ]
                        .into_iter()
                        .filter_map(|(applies, reason)| applies.then_some(reason))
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
                        "path_class": path_class_filter.as_str(),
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
                        recovery,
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

    fn ranked_symbol_matches<'a>(
        corpora: &'a [Arc<RepositorySymbolCorpus>],
        query: &str,
        path_class_filter: SearchSymbolPathClass,
        path_regex: Option<&regex::Regex>,
        files: &mut RankedFiles,
    ) -> Result<Vec<RankedSymbolMatch<'a>>, ErrorData> {
        let path_class_filter = Some(path_class_filter);
        let query_lower = query.to_ascii_lowercase();
        let query_looks_canonical =
            query.contains('\\') || query.contains("::") || query.contains('$');
        let mut ranked_matches: Vec<RankedSymbolMatch<'a>> = Vec::new();
        for corpus in corpora {
            if crate::mcp::search_work_should_stop() {
                return Err(Self::timeout(
                    "search_symbol was cancelled",
                    Some(json!({ "operation": "search_symbol" })),
                ));
            }
            ranked_matches.extend(Self::ranked_full_name_matches(
                files,
                corpus,
                query,
                path_class_filter,
                path_regex,
            ));
            let name_rank_offset = if query_looks_canonical { 3 } else { 0 };
            // Prefix lookup already matched case-insensitively, so equal length means a full match.
            let mut add = |symbol_index: usize, name: &str, rank_offset: u8| {
                let rank = match name {
                    _ if name == query => 0,
                    _ if name.len() == query.len() => 1,
                    _ => 2,
                };
                ranked_matches.extend(Self::build_ranked_symbol_match(
                    files,
                    corpus,
                    symbol_index,
                    rank_offset + rank,
                    path_class_filter,
                    path_regex,
                ));
            };
            if query_looks_canonical {
                for position in corpus.symbols_by_canonical_name().starting_with(query) {
                    let name = corpus.canonical_symbol_names[position].as_deref();
                    add(position, name.unwrap_or_default(), 0);
                }
            }
            for position in corpus.symbols_by_name().starting_with(query) {
                add(position, &corpus.symbols[position].name, name_rank_offset);
            }
        }
        // Scan substrings in corpus order to avoid an indirect lookup for every name.
        let contains_query = memchr::memmem::Finder::new(&query_lower);
        let cancellation = crate::mcp::search_work_cancellation_token();
        let containing_in = |(chunk, symbols): (usize, &[SymbolDefinition])| {
            crate::mcp::with_search_work_cancellation(cancellation.clone(), || {
                let mut containing = Vec::new();
                if crate::mcp::search_work_should_stop() {
                    return containing;
                }
                let mut lower_name = Vec::new();
                for (index, symbol) in symbols.iter().enumerate() {
                    lower_name.clear();
                    lower_name.extend_from_slice(symbol.name.as_bytes());
                    lower_name.make_ascii_lowercase();
                    if contains_query.find(&lower_name).is_some_and(|at| at > 0) {
                        containing.push(chunk * NAMES_PER_TASK + index);
                    }
                }
                containing
            })
        };
        for corpus in corpora {
            let containing = corpus
                .symbols
                .par_chunks(NAMES_PER_TASK)
                .enumerate()
                .map(containing_in)
                .collect::<Vec<_>>();
            if crate::mcp::search_work_should_stop() {
                return Err(Self::timeout(
                    "search_symbol was cancelled",
                    Some(json!({ "operation": "search_symbol" })),
                ));
            }
            for symbol_index in containing.into_iter().flatten() {
                if let Some(candidate) = Self::build_ranked_symbol_match(
                    files,
                    corpus,
                    symbol_index,
                    if query_looks_canonical { 6 } else { 3 },
                    path_class_filter,
                    path_regex,
                ) {
                    ranked_matches.push(candidate);
                }
            }
        }

        Self::sort_ranked_symbol_matches(&mut ranked_matches);
        Self::dedup_ranked_symbol_matches(&mut ranked_matches);
        Ok(ranked_matches)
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
