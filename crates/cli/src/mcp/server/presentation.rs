//! Compact and full MCP responses, recovery actions, and source-bound result handles.

use super::*;
use crate::domain::model::TextMatch;
use crate::mcp::server_cache::{ContinuationBinding, ResultHandleSourceSnapshot};
use crate::mcp::types::{
    DocumentSymbolItem, FindReferencesParams, GoToDefinitionParams, HybridPivotMatchSource,
    ImpactBundleParams, NextActionDependency, NextActionDependencyMode, NextActionId,
    NextActionOrigin, NextActionRole, NextActionTarget, ReadMatchParams, ReplayOriginTarget,
    ResultCompleteness, ResultIncompleteReason, ResultTruncationReason, ResultUnit,
    SearchHybridDiagnosticsSummary, SearchHybridMatch, SearchHybridMetadata, SearchHybridParams,
    SearchHybridRankReason, canonical_next_action,
};
use rayon::prelude::*;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

/// How much of one line a search row shows. A minified line can be megabytes long.
pub(super) const MAX_ROW_LINE_BYTES: usize = 500;
const BINARY_EXCERPT: &str = "[Binary match: excerpt omitted]";

/// Suppresses binary excerpts and clips long lines around the match at UTF-8 boundaries.
/// `None` keeps the original excerpt. The byte limit applies per line before ellipses.
pub(super) fn shorten_lines(excerpt: &str, lines_before: usize, column: usize) -> Option<String> {
    const BYTES_BEFORE_MATCH: usize = 100;
    if excerpt.contains('\0') {
        return Some(BINARY_EXCERPT.to_owned());
    }
    if excerpt.len() <= MAX_ROW_LINE_BYTES
        || excerpt
            .split('\n')
            .all(|line| line.len() <= MAX_ROW_LINE_BYTES)
    {
        return None;
    }
    let shorten = |(index, line): (usize, &str)| {
        let Some(last_start) = line.len().checked_sub(MAX_ROW_LINE_BYTES) else {
            return line.to_owned();
        };
        let wanted = if index == lines_before {
            column.saturating_sub(1 + BYTES_BEFORE_MATCH)
        } else {
            0
        };
        // Rounded up at the end of the line, or its last bytes would be cut off.
        let start = if wanted < last_start {
            line.floor_char_boundary(wanted)
        } else {
            line.ceil_char_boundary(last_start)
        };
        let end = line.floor_char_boundary(start + MAX_ROW_LINE_BYTES);
        let mark = |is_cut: bool| if is_cut { "…" } else { "" };
        format!(
            "{}{}{}",
            mark(start > 0),
            &line[start..end],
            mark(end < line.len())
        )
    };
    let lines: Vec<String> = excerpt.split('\n').enumerate().map(shorten).collect();
    Some(lines.join("\n"))
}

impl FriggMcpServer {
    /// Reuse the issued target without name or coordinate hints that could select a different symbol.
    pub(super) fn target_follow_up_actions(
        target: Option<&crate::mcp::types::TargetRef>,
    ) -> Vec<crate::mcp::types::NextAction> {
        let Some(target) = target.cloned() else {
            return Vec::new();
        };
        vec![
            canonical_next_action(
                "target-definition",
                NextActionRole::ResolveTarget,
                0,
                NextActionTarget::GoToDefinition(GoToDefinitionParams {
                    target: Some(target.clone()),
                    ..GoToDefinitionParams::default()
                }),
                "resolve this issued result target to its definition",
            ),
            canonical_next_action(
                "target-references",
                NextActionRole::ResolveTarget,
                1,
                NextActionTarget::FindReferences(FindReferencesParams {
                    target: Some(target.clone()),
                    ..FindReferencesParams::default()
                }),
                "find references for this issued result target",
            ),
            canonical_next_action(
                "target-impact",
                NextActionRole::ResolveTarget,
                2,
                NextActionTarget::ImpactBundle(ImpactBundleParams {
                    target: Some(target),
                    ..ImpactBundleParams::default()
                }),
                "inspect the impact bundle for this issued result target",
            ),
        ]
    }

    /// Check the outline without loading a corpus or precise graph just for a suggestion.
    /// On replay, the graph may identify an unresolved name inside the enclosing symbol.
    pub(super) fn first_resolvable_target<'a>(
        &self,
        targets: impl IntoIterator<Item = &'a crate::mcp::types::TargetRef>,
        held_corpora: &[Arc<RepositorySymbolCorpus>],
    ) -> Option<&'a crate::mcp::types::TargetRef> {
        let mut databases = BTreeMap::new();
        targets
            .into_iter()
            .take_while(|_| !crate::mcp::search_work_should_stop())
            .find(|target| self.target_names_symbol(held_corpora, &mut databases, target))
    }

    fn append_target_follow_up_actions<'a>(
        &self,
        recovery: &mut RecoveryFields,
        targets: impl IntoIterator<Item = &'a crate::mcp::types::TargetRef>,
        held_corpora: &[Arc<RepositorySymbolCorpus>],
    ) {
        let target = self.first_resolvable_target(targets, held_corpora);
        let mut actions = std::mem::take(&mut recovery.next_actions);
        let next_order = actions
            .iter()
            .map(|action| action.order)
            .max()
            .map_or(0, |order| order.saturating_add(1));
        let mut target_actions = Self::target_follow_up_actions(target);
        for (offset, action) in target_actions.iter_mut().enumerate() {
            action.order = next_order.saturating_add(offset as u16);
        }
        actions.extend(target_actions);
        recovery.set_next_actions(actions);
    }

    /// Rejects zero-width pages because replay would never advance the offset.
    pub(super) fn navigation_page_limit(
        &self,
        requested: Option<usize>,
    ) -> Result<usize, ErrorData> {
        if requested == Some(0) {
            return Err(Self::invalid_params(
                "limit must be at least 1 for pageable navigation results",
                Some(serde_json::json!({ "limit": 0 })),
            ));
        }
        Ok(requested
            .unwrap_or(self.config.max_search_results)
            .min(self.config.max_search_results.max(1)))
    }

    /// Binds the tool, arguments, and repository scope but excludes the continuation itself.
    pub(super) fn navigation_continuation_digest<T: serde::Serialize>(
        tool: &str,
        params: &T,
        repository_ids: &[String],
    ) -> String {
        let mut request = serde_json::to_value(params)
            .expect("navigation parameter DTOs must serialize for continuation binding");
        if let Some(object) = request.as_object_mut() {
            object.remove("continuation");
        }
        let normalized = serde_json::json!({
            "tool": tool,
            "request": request,
            "repository_ids": repository_ids,
        });
        let mut hasher = DefaultHasher::new();
        normalized.to_string().hash(&mut hasher);
        format!("navigation-v2:{:016x}", hasher.finish())
    }

    /// Validates a navigation offset against the resolved repository scope. Without file versions,
    /// the response cannot issue a replayable continuation.
    pub(super) async fn navigation_continuation_context<T>(
        &self,
        tool: &'static str,
        params: &T,
        repository_hint: Option<String>,
        unit: ResultUnit,
    ) -> Result<(usize, Option<ContinuationBinding>), ErrorData>
    where
        T: serde::Serialize + Clone + Send + 'static,
    {
        let server = self.clone();
        let params = params.clone();
        Self::run_blocking_task(tool, move || {
            server.navigation_continuation_context_blocking(tool, &params, repository_hint, unit)
        })
        .await?
    }

    fn navigation_continuation_context_blocking<T: serde::Serialize>(
        &self,
        tool: &'static str,
        params: &T,
        repository_hint: Option<String>,
        unit: ResultUnit,
    ) -> Result<(usize, Option<ContinuationBinding>), ErrorData> {
        let freshness = self
            .scoped_read_only_tool_execution_context(
                tool,
                repository_hint.clone(),
                RepositoryResponseCacheFreshnessMode::ManifestOnly,
            )?
            .cache_freshness;
        let mut repository_ids = self
            .attached_workspaces_for_repository(repository_hint.as_deref())?
            .into_iter()
            .map(|workspace| workspace.repository_id)
            .collect::<Vec<_>>();
        repository_ids.sort();
        let snapshot_fingerprints = freshness.file_versions.clone();
        let request_digest = Self::navigation_continuation_digest(tool, params, &repository_ids);
        let request = serde_json::to_value(params)
            .expect("navigation parameter DTOs must serialize for continuation lookup");
        let continuation = request
            .get("continuation")
            .and_then(serde_json::Value::as_str);
        let offset = match continuation {
            Some(token) => self
                .session_continuation_lookup(
                    token,
                    tool,
                    &request_digest,
                    &repository_ids,
                    &snapshot_fingerprints,
                    unit,
                )
                .map(|binding| binding.next_position)
                .map_err(|error| {
                    Self::invalid_params(
                        error.message.clone(),
                        Some(serde_json::json!({ "continuation": error })),
                    )
                })?,
            None => 0,
        };
        let binding = (!snapshot_fingerprints.is_empty()).then_some(ContinuationBinding {
            tool,
            request_digest,
            repository_ids,
            snapshot_fingerprints,
            unit,
            next_position: 0,
        });
        Ok((offset, binding))
    }

    /// Each page recomputes its rows. The continuation binds the next offset to the request
    /// and file versions.
    pub(super) fn paginate_navigation_rows<T>(
        &self,
        rows: &mut Vec<T>,
        completeness: &mut ResultCompleteness,
        mode: NavigationMode,
        page_limit: usize,
        resume_offset: usize,
        binding: Option<ContinuationBinding>,
    ) {
        let available = rows.len();
        if resume_offset >= available {
            rows.clear();
        } else if resume_offset > 0 {
            rows.drain(..resume_offset);
        }
        if rows.len() > page_limit {
            rows.truncate(page_limit);
        }
        let total = completeness.total;
        let omitted = total.is_some_and(|total| resume_offset.saturating_add(rows.len()) < total);
        let continuation = omitted
            .then(|| {
                binding.map(|mut binding| {
                    binding.next_position = resume_offset.saturating_add(rows.len());
                    self.store_session_continuation(binding)
                })
            })
            .flatten();
        *completeness = Self::navigation_completeness(
            completeness.unit,
            rows.len(),
            total,
            mode,
            omitted,
            continuation,
        );
    }

    /// `total` counts rows in the selected mode before paging. Exhausting heuristic or
    /// partially indexed results never implies full coverage.
    pub(super) fn navigation_completeness(
        unit: ResultUnit,
        returned: usize,
        total: Option<usize>,
        mode: NavigationMode,
        truncated: bool,
        continuation: Option<String>,
    ) -> ResultCompleteness {
        let incomplete_reason = match mode {
            NavigationMode::Precise => None,
            NavigationMode::PrecisePartial => {
                Some(ResultIncompleteReason::NavigationPartialCoverage)
            }
            NavigationMode::HeuristicNoPrecise => {
                Some(ResultIncompleteReason::NavigationHeuristicCoverage)
            }
            NavigationMode::UnavailableNoPrecise => {
                Some(ResultIncompleteReason::NavigationUnavailable)
            }
        };
        ResultCompleteness::try_new(
            unit,
            returned,
            total,
            mode == NavigationMode::Precise && !truncated,
            truncated,
            truncated
                .then_some(ResultTruncationReason::PageLimit)
                .into_iter()
                .collect(),
            incomplete_reason.into_iter().collect(),
            continuation,
        )
        .expect("navigation completeness arguments must be internally consistent")
    }

    pub(super) fn response_mode(mode: Option<ResponseMode>) -> ResponseMode {
        mode.unwrap_or(ResponseMode::Compact)
    }

    fn should_return_full_response(mode: Option<ResponseMode>) -> bool {
        matches!(Self::response_mode(mode), ResponseMode::Full)
    }

    /// Strong lexical anchors can guide recovery even before `rank_reasons` are populated.
    pub(super) fn hybrid_pivot_match_sources(
        matches: &[SearchHybridMatch],
    ) -> Vec<HybridPivotMatchSource<'_>> {
        matches
            .iter()
            .map(|matched| HybridPivotMatchSource {
                path: matched.path.as_str(),
                excerpt: matched.excerpt.as_str(),
                prefers_exact: matched.rank_reasons.iter().any(|reason| {
                    matches!(
                        reason,
                        SearchHybridRankReason::ExactSymbolMatch
                            | SearchHybridRankReason::ExactTextMatch
                            | SearchHybridRankReason::StrongLexicalAnchor
                    )
                }) || Self::search_hybrid_match_has_strong_lexical_anchor(matched),
            })
            .collect()
    }

    fn attach_recovery_index_if_missing(
        recovery: &mut RecoveryFields,
        index: Option<ZeroHitIndex>,
    ) {
        if recovery.index.is_none()
            && let Some(index) = index
        {
            recovery.index = Some(index);
        }
    }

    /// Maps tool names to short `match_id` scope prefixes (`search:m1`, `nav:m1`, …).
    pub(super) fn result_handle_scope_for_tool(tool_name: &str) -> &'static str {
        match tool_name {
            "search_text" => "search",
            "search_symbol" | "document_symbols" => "symbols",
            "search_hybrid" => "hybrid",
            "search_batch" => "batch",
            "find_references"
            | "go_to_definition"
            | "find_declarations"
            | "find_implementations"
            | "incoming_calls"
            | "outgoing_calls" => "nav",
            _ => "search",
        }
    }

    fn scoped_match_id(scope: &str, index: usize) -> String {
        format!("{scope}:m{}", index + 1)
    }

    /// Result targets use the session's display ID, or `server` for sessionless HTTP.
    pub(super) fn result_target_scope(&self) -> String {
        self.session_state.display_session_id()
    }

    pub(super) fn result_target(
        &self,
        result_handle: String,
        match_id: String,
    ) -> Option<crate::mcp::types::TargetRef> {
        crate::mcp::types::TargetRef::result_match(
            result_handle,
            match_id,
            self.result_target_scope(),
        )
    }

    /// Wire lifetime label. Idle release also invalidates sessionless handles.
    pub(super) fn handle_expires(&self) -> String {
        match &self.session_state.call {
            Some(_) => "source_change".to_owned(),
            None => "session".to_owned(),
        }
    }

    fn attach_handle_metadata(
        &self,
        result_handle: &Option<String>,
        tool_name: &str,
    ) -> (Option<String>, Option<String>) {
        if result_handle.is_some() {
            (
                Some(Self::result_handle_scope_for_tool(tool_name).to_owned()),
                Some(self.handle_expires()),
            )
        } else {
            (None, None)
        }
    }

    /// Read each file once. A `None` entry means binary; unreadable files have no entry.
    fn bind_result_handle_source_snapshots(
        &self,
        pending: impl IntoIterator<Item = (String, String)>,
    ) -> BTreeMap<(String, String), Option<Arc<ResultHandleSourceSnapshot>>> {
        let mut files = BTreeMap::<String, BTreeSet<String>>::new();
        for (repository_id, path) in pending {
            files.entry(repository_id).or_default().insert(path);
        }
        let mut snapshots = BTreeMap::new();
        for (repository_id, paths) in files {
            // Root resolution records repository use, so do it once per repository.
            let Ok(roots) = self.canonical_roots_for_repository(Some(&repository_id)) else {
                continue;
            };
            let paths = paths.into_iter().collect::<Vec<_>>();
            let of_file = |path: String| {
                let file =
                    Self::resolve_file_path_in_roots(&roots, &path, Some(&repository_id)).ok()?;
                if file.repository_id != repository_id {
                    return None;
                }
                let revision = self.text_proof_revision(&file.root, &file.path).ok()?;
                let snapshot = revision.map(|revision| {
                    Arc::new(ResultHandleSourceSnapshot {
                        repository_id: file.repository_id,
                        path: path.clone(),
                        revision,
                    })
                });
                Some(((repository_id.clone(), path), snapshot))
            };
            snapshots.par_extend(paths.into_par_iter().with_min_len(8).filter_map(of_file));
        }
        snapshots
    }

    /// Preserves row positions for unbound matches and omits the handle if no anchors are bound.
    fn issue_result_handle(
        &self,
        tool_name: &'static str,
        anchors: Vec<Option<crate::mcp::server_cache::ResultHandleMatchAnchor>>,
    ) -> (Option<String>, Vec<Option<String>>) {
        if anchors.iter().all(Option::is_none) {
            return (None, vec![None; anchors.len()]);
        }
        if let Some(call) = &self.session_state.call {
            let (handle, match_ids) = call.issue_match_ids(tool_name, &anchors);
            return (Some(handle), match_ids);
        }
        let scope = Self::result_handle_scope_for_tool(tool_name);
        let mut stored = BTreeMap::new();
        let match_ids = anchors
            .into_iter()
            .enumerate()
            .map(|(index, anchor)| {
                let match_id = Self::scoped_match_id(scope, index);
                stored.insert(match_id.clone(), anchor?);
                Some(match_id)
            })
            .collect();
        let handle = self.store_session_result_handle(tool_name, stored);
        (handle, match_ids)
    }

    /// Assigns match ids and navigation targets only after binding source revisions.
    fn assign_bound_result_handle<T>(
        &self,
        tool_name: &'static str,
        matches: &mut [T],
        source: impl Fn(&T) -> (String, String, usize, Option<usize>, usize, Option<String>),
        omit_binary: impl Fn(&mut T),
        assign_match_id: impl Fn(&mut T, Option<String>, Option<crate::mcp::types::TargetRef>),
    ) -> Option<String> {
        let snapshots = self.bind_result_handle_source_snapshots(matches.iter().map(|found| {
            let (repository_id, path, ..) = source(found);
            (repository_id, path)
        }));
        let anchors = matches
            .iter_mut()
            .map(|found| {
                let (repository_id, path, line, column, matched_bytes, stable_symbol_id) =
                    source(found);
                let Some(snapshot) = snapshots.get(&(repository_id, path))? else {
                    omit_binary(found);
                    return None;
                };
                Some(crate::mcp::server_cache::ResultHandleMatchAnchor {
                    source: Arc::clone(snapshot),
                    line,
                    column,
                    matched_bytes,
                    stable_symbol_id,
                })
            })
            .collect();
        let (handle, match_ids) = self.issue_result_handle(tool_name, anchors);
        for (found, match_id) in matches.iter_mut().zip(match_ids) {
            let target = handle
                .clone()
                .and_then(|handle| self.result_target(handle, match_id.clone()?));
            assign_match_id(found, match_id, target);
        }
        handle
    }

    fn assign_result_handle_for_text_matches(
        &self,
        tool_name: &'static str,
        matches: &mut [TextMatch],
    ) -> Option<String> {
        self.assign_bound_result_handle(
            tool_name,
            matches,
            |found| {
                (
                    found.repository_id.clone(),
                    found.path.clone(),
                    found.line,
                    Some(found.column),
                    found.matched_bytes,
                    None,
                )
            },
            |found| found.excerpt = BINARY_EXCERPT.into(),
            |found, match_id, target| {
                found.match_id = match_id;
                found.target_ref = target;
            },
        )
    }

    fn assign_result_handle_for_symbol_matches(
        &self,
        tool_name: &'static str,
        matches: &mut [SymbolMatch],
    ) -> Option<String> {
        self.assign_bound_result_handle(
            tool_name,
            matches,
            |found| {
                (
                    found.repository_id.clone(),
                    found.path.clone(),
                    found.line,
                    found.column,
                    0,
                    found.stable_symbol_id.clone(),
                )
            },
            |_| {},
            |found, match_id, target| {
                found.match_id = match_id;
                found.target_ref = target;
            },
        )
    }

    pub(super) fn assign_result_handle_for_batch_matches(
        &self,
        tool_name: &'static str,
        matches: &mut [crate::mcp::types::SearchBatchMatch],
    ) -> Option<String> {
        self.assign_bound_result_handle(
            tool_name,
            matches,
            |found| {
                (
                    found.repository_id.clone(),
                    found.path.clone(),
                    found.line,
                    found.column,
                    found.matched_bytes,
                    found.stable_symbol_id.clone(),
                )
            },
            |found| found.excerpt = Some(BINARY_EXCERPT.into()),
            |found, match_id, target| {
                found.match_id = match_id;
                found.target_ref = target;
            },
        )
    }

    fn assign_result_handle_for_hybrid_matches(
        &self,
        tool_name: &'static str,
        matches: &mut [SearchHybridMatch],
    ) -> Option<String> {
        self.assign_bound_result_handle(
            tool_name,
            matches,
            |found| {
                (
                    found.repository_id.clone(),
                    found.path.clone(),
                    found.line,
                    Some(found.column),
                    0,
                    None,
                )
            },
            |found| found.excerpt = BINARY_EXCERPT.into(),
            |found, match_id, target| {
                found.match_id = match_id;
                found.target_ref = target;
            },
        )
    }

    fn assign_result_handle_for_reference_matches(
        &self,
        tool_name: &'static str,
        matches: &mut [ReferenceMatch],
    ) -> Option<String> {
        self.assign_bound_result_handle(
            tool_name,
            matches,
            |found| {
                (
                    found.repository_id.clone(),
                    found.path.clone(),
                    found.line,
                    Some(found.column),
                    0,
                    found.stable_symbol_id.clone(),
                )
            },
            |_| {},
            |found, match_id, target| {
                found.match_id = match_id;
                found.target_ref = target;
            },
        )
    }

    fn assign_result_handle_for_navigation_locations(
        &self,
        tool_name: &'static str,
        matches: &mut [NavigationLocation],
    ) -> Option<String> {
        self.assign_bound_result_handle(
            tool_name,
            matches,
            |found| {
                (
                    found.repository_id.clone(),
                    found.path.clone(),
                    found.line,
                    Some(found.column),
                    0,
                    found.stable_symbol_id.clone(),
                )
            },
            |_| {},
            |found, match_id, target| {
                found.match_id = match_id;
                // PHP source strings support read_match, but have no executable symbol target.
                found.target_ref = target.filter(|_| {
                    !matches!(found.kind.as_deref(), Some("route" | "translation"))
                        || found.precision.as_deref() != Some("heuristic")
                });
            },
        )
    }

    fn assign_result_handle_for_implementation_matches(
        &self,
        tool_name: &'static str,
        matches: &mut [ImplementationMatch],
    ) -> Option<String> {
        self.assign_bound_result_handle(
            tool_name,
            matches,
            |found| {
                (
                    found.repository_id.clone(),
                    found.path.clone(),
                    found.line,
                    Some(found.column),
                    0,
                    found.stable_symbol_id.clone(),
                )
            },
            |_| {},
            |found, match_id, target| {
                found.match_id = match_id;
                found.target_ref = target;
            },
        )
    }

    fn assign_result_handle_for_call_hierarchy_matches(
        &self,
        tool_name: &'static str,
        matches: &mut [CallHierarchyMatch],
    ) -> Option<String> {
        self.assign_bound_result_handle(
            tool_name,
            matches,
            |found| {
                let stable_symbol_id = match tool_name {
                    "incoming_calls" => found.source_stable_symbol_id.clone(),
                    "outgoing_calls" => found.target_stable_symbol_id.clone(),
                    _ => None,
                };
                // Read the invocation, not the start of a potentially distant declaration.
                // The stored caller ID keeps incoming navigation on the caller.
                (
                    found.repository_id.clone(),
                    found.call_path.as_ref().unwrap_or(&found.path).clone(),
                    found.call_line.unwrap_or(found.line),
                    Some(found.call_column.unwrap_or(found.column)),
                    0,
                    stable_symbol_id,
                )
            },
            |_| {},
            |found, match_id, target| {
                found.match_id = match_id;
                found.target_ref = target;
            },
        )
    }

    fn assign_result_handle_for_document_symbols(
        &self,
        tool_name: &'static str,
        symbols: &mut [DocumentSymbolItem],
    ) -> Option<String> {
        /// Lists symbols with their children, each parent first.
        fn flatten<'a>(symbols: &'a [DocumentSymbolItem], all: &mut Vec<&'a DocumentSymbolItem>) {
            for symbol in symbols {
                all.push(symbol);
                flatten(&symbol.children, all);
            }
        }
        /// Takes one match id per symbol, in the order of [`flatten`].
        fn assign(
            server: &FriggMcpServer,
            result_handle: &Option<String>,
            symbols: &mut [DocumentSymbolItem],
            match_ids: &mut impl Iterator<Item = Option<String>>,
        ) {
            for symbol in symbols {
                symbol.match_id = match_ids.next().flatten();
                symbol.target_ref = result_handle
                    .as_ref()
                    .zip(symbol.match_id.as_ref())
                    .and_then(|(handle, match_id)| {
                        server.result_target(handle.clone(), match_id.clone())
                    });
                assign(server, result_handle, &mut symbol.children, match_ids);
            }
        }

        let mut all = Vec::new();
        flatten(symbols, &mut all);
        let snapshots = self.bind_result_handle_source_snapshots(
            all.iter()
                .map(|symbol| (symbol.repository_id.clone(), symbol.path.clone())),
        );
        let anchors = all
            .iter()
            .map(|symbol| {
                let source = (symbol.repository_id.clone(), symbol.path.clone());
                Some(crate::mcp::server_cache::ResultHandleMatchAnchor {
                    source: snapshots.get(&source)?.clone()?,
                    line: symbol.line,
                    column: Some(symbol.column),
                    matched_bytes: 0,
                    stable_symbol_id: symbol.stable_symbol_id.clone(),
                })
            })
            .collect();
        let (result_handle, match_ids) = self.issue_result_handle(tool_name, anchors);
        assign(self, &result_handle, symbols, &mut match_ids.into_iter());
        result_handle
    }

    fn expand_text_match_excerpt(
        &self,
        found: &mut TextMatch,
        context_lines: usize,
    ) -> Result<(), ErrorData> {
        let read_params = ReadFileParams {
            path: found.path.clone(),
            repository_id: Some(found.repository_id.clone()),
            max_bytes: None,
            start_line: None,
            end_line: None,
            line_count: None,
            presentation_mode: None,
            include_context_efficiency: None,
        };
        let file = self.resolve_file_path(&read_params)?;
        let snapshot = self.file_content_snapshot(&file.root, &file.path)?;
        let line_start = found.line.saturating_sub(context_lines).max(1);
        let line_end = found.line.saturating_add(context_lines);
        let slice = snapshot
            .read_line_slice_lossy(line_start, Some(line_end), self.config.max_file_bytes)
            .map_err(|err| Self::map_lossy_line_slice_error(&file.path, err))?;
        if slice.bytes > self.config.max_file_bytes {
            return Err(Self::invalid_params(
                format!(
                    "selected line range exceeds max_file_bytes={}",
                    self.config.max_file_bytes
                ),
                Some(json!({
                    "path": found.path.clone(),
                    "bytes": slice.bytes,
                    "max_bytes": self.config.max_file_bytes,
                    "start_line": line_start,
                    "end_line": line_end,
                    "total_lines": slice.total_lines,
                })),
            ));
        }
        found.excerpt = slice.content.into();
        Ok(())
    }

    /// Keeps unbound rows in the page totals but issues match IDs only for verified text.
    /// Count-only responses retain the occurrence count without rows or a handle.
    pub(super) fn present_search_text_response(
        &self,
        mut response: SearchTextResponse,
        params: &SearchTextParams,
    ) -> Result<SearchTextResponse, ErrorData> {
        let context_lines = params.context_lines.unwrap_or(0).min(MAX_CONTEXT_LINES);
        for found in &mut response.matches {
            if context_lines > 0 {
                self.expand_text_match_excerpt(found, context_lines)?;
            }
            let lines_before = found.line.saturating_sub(1).min(context_lines);
            if let Some(excerpt) = shorten_lines(&found.excerpt, lines_before, found.column) {
                found.excerpt = excerpt.into();
            }
        }

        if params.count_only == Some(true) {
            response.matches.clear();
            response.result_handle = None;
            response.handle_scope = None;
            response.handle_expires = None;
            response.count_only = Some(true);
            if response.latency_class.is_none() {
                response.latency_class = Some(crate::mcp::types::LatencyClass::Hot);
            }
            if !Self::should_return_full_response(params.response_mode) {
                response.metadata = None;
            }
            self.validate_recovery_actions(&mut response.recovery);
            return Ok(response);
        }

        response.result_handle =
            self.assign_result_handle_for_text_matches("search_text", &mut response.matches);
        if let Some(unbound) = response.matches.iter().find(|row| row.match_id.is_none()) {
            response.recovery.correction_hint = Some(
                "Rows without match_id count toward the total but have no verified text snapshot. \
                 Binary files can match too. Use read_match only on rows with an ID, or narrow the search."
                    .to_owned(),
            );
            // Keep raw counts and paging intact. A narrower retry starts a new search.
            if params.exclude_glob.is_none()
                && let Some((_, ext @ ("tar" | "zip" | "gz" | "tgz" | "jar" | "7z"))) =
                    unbound.path.rsplit_once('.')
                && !response.matches.iter().any(|row| {
                    row.match_id.is_some()
                        && row.path.rsplit_once('.').is_some_and(|(_, e)| e == ext)
                })
            {
                response.recovery.next_actions.push(canonical_next_action(
                    "exclude-archives",
                    NextActionRole::Retry,
                    0,
                    NextActionTarget::SearchText(SearchTextParams {
                        exclude_glob: Some(format!("*.{ext}")),
                        continuation: None,
                        ..params.clone()
                    }),
                    format!("search outside .{ext} archives for source matches"),
                ));
            }
        }
        self.append_target_follow_up_actions(
            &mut response.recovery,
            response
                .matches
                .iter()
                .filter_map(|matched| matched.target_ref.as_ref()),
            &[],
        );
        let (handle_scope, handle_expires) =
            self.attach_handle_metadata(&response.result_handle, "search_text");
        response.handle_scope = handle_scope;
        response.handle_expires = handle_expires;
        if response.latency_class.is_none() {
            response.latency_class = Some(Self::search_text_latency_class(
                params,
                response.total_matches,
            ));
        }
        if response.total_matches == 0 {
            let repository_ids = params.repository_id.clone().into_iter().collect::<Vec<_>>();
            let index = self.zero_hit_index_for_repositories(&repository_ids);
            if response.recovery.is_empty() {
                response.recovery = RecoveryFields::for_text_miss(params, index);
                crate::mcp::routing_stats::record_zero_hit();
            } else {
                Self::attach_recovery_index_if_missing(&mut response.recovery, index);
            }
        } else if response.recovery.scope.is_none() {
            response.recovery.scope = ZeroHitScope::for_search_text(params);
        }
        if !Self::should_return_full_response(params.response_mode) {
            response.metadata = None;
        }
        self.validate_recovery_actions(&mut response.recovery);
        Ok(response)
    }

    fn search_text_latency_class(
        params: &SearchTextParams,
        total_matches: usize,
    ) -> crate::mcp::types::LatencyClass {
        use crate::mcp::types::LatencyClass;
        if params.count_only == Some(true) || params.files_with_matches == Some(true) {
            return LatencyClass::Hot;
        }
        let scoped =
            params.path_regex.is_some() || params.glob.is_some() || params.repository_id.is_some();
        if scoped && total_matches < 50 {
            LatencyClass::Hot
        } else if scoped {
            LatencyClass::Warm
        } else {
            LatencyClass::Cold
        }
    }

    /// Preserves the ranking caveat in compact mode: graph evidence helps rank candidates
    /// but does not establish call edges for navigation.
    pub(super) fn present_search_hybrid_response(
        &self,
        mut response: SearchHybridResponse,
        response_mode: Option<ResponseMode>,
        query: Option<&str>,
        params: Option<&SearchHybridParams>,
    ) -> SearchHybridResponse {
        response.result_handle =
            self.assign_result_handle_for_hybrid_matches("search_hybrid", &mut response.matches);
        let (handle_scope, handle_expires) =
            self.attach_handle_metadata(&response.result_handle, "search_hybrid");
        response.handle_scope = handle_scope;
        response.handle_expires = handle_expires;
        if response.latency_class.is_none() {
            response.latency_class = Some(if response.matches.is_empty() {
                crate::mcp::types::LatencyClass::Warm
            } else {
                crate::mcp::types::LatencyClass::Cold
            });
        }
        let lexical_only = response
            .metadata
            .as_ref()
            .and_then(|metadata| metadata.lexical_only_mode)
            .unwrap_or(false);
        let graph_channel_contributed = response.matches.iter().any(|matched| {
            matched.graph_score > 0.0
                || !matched.graph_sources.is_empty()
                || matched.graph_mode.is_some()
        });
        response.ranking_note = Some(match (lexical_only, graph_channel_contributed) {
            (true, true) => {
                "discovery_only; lexical_only (semantic not contributing); hybrid graph is ranking signal (not nav call edges); confirm with exact search"
                    .to_owned()
            }
            (true, false) => {
                "discovery_only; lexical_only (semantic not contributing); confirm with exact search"
                    .to_owned()
            }
            (false, true) => {
                "discovery_only; hybrid graph is ranking signal (not nav call edges); confirm with exact search"
                    .to_owned()
            }
            (false, false) => "discovery_only; confirm with exact search".to_owned(),
        });
        if response.best_pivot_path.is_none() {
            response.best_pivot_path = response
                .metadata
                .as_ref()
                .and_then(|metadata| metadata.utility.as_ref())
                .and_then(|utility| utility.best_pivot_path.clone())
                .or_else(|| {
                    response
                        .matches
                        .iter()
                        .find(|matched| {
                            matched
                                .navigation_hint
                                .as_ref()
                                .is_some_and(|hint| hint.pivotable)
                        })
                        .or_else(|| response.matches.first())
                        .map(|matched| matched.path.clone())
                });
        }
        if response.matches.is_empty() {
            let index = self.zero_hit_index_for_repositories(&[]);
            if response.recovery.is_empty() {
                response.recovery = RecoveryFields::for_zero_hit(ZeroHitInput {
                    tool: "search_hybrid",
                    query,
                    pattern_type_is_literal: Some(true),
                    scope: None,
                    index,
                    reason_override: None,
                });
                crate::mcp::routing_stats::record_zero_hit();
            } else {
                Self::attach_recovery_index_if_missing(&mut response.recovery, index);
            }
        } else if !response.matches.is_empty() && response.recovery.next_actions.is_empty() {
            response.recovery = Self::hybrid_discovery_recovery(
                query.unwrap_or(""),
                response.best_pivot_path.as_deref(),
                &response.matches,
            );
            if let (Some(params), Some(result_handle), Some(match_id)) = (
                params,
                response.result_handle.as_ref(),
                response
                    .matches
                    .first()
                    .and_then(|matched| matched.match_id.as_ref()),
            ) {
                let mut actions = std::mem::take(&mut response.recovery.next_actions);
                for (order, action) in actions.iter_mut().enumerate() {
                    action.id = NextActionId(format!("hybrid-verify:{order}"));
                    action.order = order as u16;
                    action.dependencies.clear();
                }
                let dependencies = actions
                    .iter()
                    .map(|action| action.id.clone())
                    .collect::<Vec<_>>();
                let proof_order = actions.len() as u16;
                let mut proof = canonical_next_action(
                    "hybrid-proof",
                    NextActionRole::ProofRead,
                    proof_order,
                    NextActionTarget::ReadMatch(ReadMatchParams {
                        result_handle: result_handle.clone(),
                        match_id: match_id.clone(),
                        before: None,
                        after: None,
                        presentation_mode: None,
                        include_context_efficiency: None,
                        origin: Some(NextActionOrigin(ReplayOriginTarget::SearchHybrid(
                            params.clone(),
                        ))),
                    }),
                    "proof-read the ranked hybrid pivot after an exact verification action",
                );
                if !dependencies.is_empty() {
                    proof.dependencies = vec![NextActionDependency {
                        mode: NextActionDependencyMode::Any,
                        action_ids: dependencies,
                    }];
                }
                actions.push(proof);
                response.recovery.set_next_actions(actions);
            }
            crate::mcp::routing_stats::record_recovery_issued();
        }
        if !Self::should_return_full_response(response_mode) {
            response.metadata = response.metadata.and_then(|mut metadata| {
                let context_efficiency = metadata.context_efficiency.take();
                context_efficiency.as_ref()?;
                Some(SearchHybridMetadata {
                    channels: BTreeMap::new(),
                    lexical_backend: None,
                    lexical_backend_note: None,
                    semantic_requested: None,
                    semantic_enabled: None,
                    semantic_status: None,
                    semantic_reason: None,
                    semantic_candidate_count: None,
                    semantic_hit_count: None,
                    semantic_match_count: None,
                    lexical_only_mode: None,
                    query_shape: None,
                    warning: None,
                    exact_pivot_assistance: None,
                    witness_demotion_applied: None,
                    diagnostics_count: 0,
                    diagnostics: SearchHybridDiagnosticsSummary {
                        walk: 0,
                        read: 0,
                        total: 0,
                    },
                    stage_attribution: None,
                    semantic_capability: None,
                    utility: None,
                    context_efficiency,
                    cache_debug: None,
                })
            });
        }
        self.append_target_follow_up_actions(
            &mut response.recovery,
            response
                .matches
                .iter()
                // An outline can enclose a comment or a string without naming the hit.
                .filter(|matched| {
                    matched.anchor.as_ref().is_some_and(|anchor| {
                        anchor.kind == crate::domain::EvidenceAnchorKind::Symbol
                    }) || matched
                        .rank_reasons
                        .contains(&SearchHybridRankReason::ExactSymbolMatch)
                })
                .filter_map(|matched| matched.target_ref.as_ref()),
            &[],
        );
        self.validate_recovery_actions(&mut response.recovery);
        // Derive follow-up actions from the full line before shortening excerpts.
        for matched in &mut response.matches {
            if let Some(excerpt) = shorten_lines(&matched.excerpt, 0, matched.column) {
                matched.excerpt = excerpt;
            }
        }
        response
    }

    pub(super) fn present_search_symbol_response(
        &self,
        mut response: SearchSymbolResponse,
        response_mode: Option<ResponseMode>,
        params: Option<&SearchSymbolParams>,
        held_corpora: &[Arc<RepositorySymbolCorpus>],
    ) -> SearchSymbolResponse {
        response.result_handle =
            self.assign_result_handle_for_symbol_matches("search_symbol", &mut response.matches);
        self.append_target_follow_up_actions(
            &mut response.recovery,
            response
                .matches
                .iter()
                .filter_map(|matched| matched.target_ref.as_ref()),
            held_corpora,
        );
        let (handle_scope, handle_expires) =
            self.attach_handle_metadata(&response.result_handle, "search_symbol");
        response.handle_scope = handle_scope;
        response.handle_expires = handle_expires;
        if response.latency_class.is_none() {
            let scoped = params.is_some_and(|params| {
                params.path_regex.is_some()
                    || params.repository_id.is_some()
                    || params
                        .path_class
                        .is_none_or(|class| class != SearchSymbolPathClass::Any)
            });
            response.latency_class = Some(if scoped {
                crate::mcp::types::LatencyClass::Hot
            } else {
                crate::mcp::types::LatencyClass::Warm
            });
        }
        let zero_hits = response.matches.is_empty() && !response.completeness.truncated;
        if zero_hits {
            let repository_ids = params
                .and_then(|params| params.repository_id.clone())
                .into_iter()
                .collect::<Vec<_>>();
            let index = self.zero_hit_index_for_repositories(&repository_ids);
            let mut scope = ZeroHitScope::default();
            if let Some(params) = params {
                if let Some(path_regex) = params.path_regex.as_ref() {
                    scope = scope.with_path_regex(path_regex.clone());
                }
                if let Some(path_class) = params.path_class {
                    scope = scope.with_path_class(path_class.as_str());
                }
                if let Some(repository_id) = params.repository_id.as_ref() {
                    scope = scope.with_repository_id(repository_id.clone());
                }
            }
            let scope = Some(scope).filter(|scope| !scope.is_empty());
            response.recovery = if response.recovery.is_empty() {
                RecoveryFields::for_zero_hit(ZeroHitInput {
                    tool: "search_symbol",
                    query: params.map(|params| params.query.as_str()),
                    scope,
                    index,
                    ..Default::default()
                })
            } else {
                response
                    .recovery
                    .with_diagnostics(ZeroHitDiagnostics { scope, index })
            };
            // Locals and fields can occur inside the requested paths without an outline entry.
            if let Some(params) = params
                && params.path_regex.is_some()
                && matches!(
                    response.recovery.zero_hit_reason,
                    Some(
                        ZeroHitReason::IndexedSearchComplete
                            | ZeroHitReason::ScopeExcludedAllCandidates
                    )
                )
                && params
                    .query
                    .chars()
                    .all(|c| c.is_alphanumeric() || c == '_')
            {
                let mut actions = std::mem::take(&mut response.recovery.next_actions);
                for action in &mut actions {
                    action.order += 1;
                }
                actions.push(canonical_next_action(
                    "verify-scoped-name",
                    NextActionRole::VerifyExact,
                    0,
                    NextActionTarget::SearchText(SearchTextParams {
                        query: params.query.clone(),
                        repository_id: params.repository_id.clone(),
                        path_regex: params.path_regex.clone(),
                        word: Some(true),
                        ..Default::default()
                    }),
                    "check the same paths for this name before widening the search",
                ));
                response.recovery.set_next_actions(actions);
                response.recovery.correction_hint = Some(
                    "Try search_text with word=true and the same path_regex before widening the search.".to_owned(),
                );
            } else if let Some(params) = params
                && params.path_regex.is_none()
                && !params
                    .path_class
                    .is_some_and(SearchSymbolPathClass::is_concrete_filter)
                && response.recovery.zero_hit_reason == Some(ZeroHitReason::IndexedSearchComplete)
                && let [corpus] = held_corpora
                // Only an explicit all-paths lookup should load a cold graph for a suggestion.
                && (params.path_class == Some(SearchSymbolPathClass::Any)
                    || self.cached_precise_graph(&corpus.repository_id, &corpus.root).is_some())
                && self.resolve_name_beside_file(held_corpora, &params.query, (None, None), None).is_some()
            {
                response.recovery.next_actions.push(canonical_next_action(
                    "resolve-name",
                    NextActionRole::ResolveTarget,
                    0,
                    NextActionTarget::GoToDefinition(GoToDefinitionParams {
                        symbol: Some(params.query.clone()),
                        repository_id: Some(corpus.repository_id.clone()),
                        ..Default::default()
                    }),
                    "check for a field or local declaration omitted from the outline",
                ));
                response.recovery.correction_hint = Some(
                    "Outlines can omit fields and locals. Try go_to_definition with symbol. For a shared name, use search_text with word=true and follow the intended occurrence’s target_ref.".to_owned(),
                );
            }
            crate::mcp::routing_stats::record_zero_hit();
        }
        if held_corpora.iter().any(|corpus| corpus.is_incomplete) {
            response.recovery.announce_index(zero_hits);
        }
        if !Self::should_return_full_response(response_mode) {
            response.note = None;
        }
        self.validate_recovery_actions(&mut response.recovery);
        response
    }

    /// An ambiguous target needs disambiguation even when SCIP coverage is missing.
    pub(super) fn navigation_zero_hit_recovery(
        tool: &'static str,
        mode: NavigationMode,
        target_selection: Option<&crate::mcp::types::NavigationTargetSelectionSummary>,
        index: Option<ZeroHitIndex>,
    ) -> RecoveryFields {
        let query = target_selection.map(|selection| selection.symbol_query.as_str());
        if let Some(selection) = target_selection.filter(|selection| {
            selection.status
                == crate::mcp::types::NavigationTargetSelectionStatus::DisambiguationRequired
        }) {
            let mut recovery = RecoveryFields::disambiguation_required(&selection.candidates);
            Self::attach_recovery_index_if_missing(&mut recovery, index);
            return recovery;
        }
        if let Some(selection) = target_selection.filter(|selection| {
            selection.status == NavigationTargetSelectionStatus::ImplicitParameter
        }) {
            let name = Self::bounded_text(&selection.symbol_query);
            return RecoveryFields {
                error_code: Some("IMPLICIT_PARAMETER".to_owned()),
                message: Some(format!(
                    "`{name}` is an implicit block parameter supplied by the compiler. It has no declaration in the source."
                )),
                zero_hit_reason: Some(ZeroHitReason::QueryMiss),
                index,
                ..RecoveryFields::default()
            };
        }
        let outside = target_selection.filter(|selection| {
            selection.status
                == crate::mcp::types::NavigationTargetSelectionStatus::OutsideRepository
        });
        if let Some(selection) = outside {
            let name = Self::bounded_text(&selection.symbol_query);
            let mut recovery =
                RecoveryFields::outside_repository(&name, mode == NavigationMode::Precise);
            Self::attach_recovery_index_if_missing(&mut recovery, index);
            return recovery;
        }
        let unresolved = target_selection.filter(|selection| {
            selection.status == crate::mcp::types::NavigationTargetSelectionStatus::Unresolved
        });
        if let Some(selection) = unresolved {
            let name = Self::bounded_text(&selection.symbol_query);
            let mut recovery = match &selection.self_type {
                Some(own_type) => RecoveryFields::undeclared_type(own_type),
                None => RecoveryFields::unresolved_name(&name),
            };
            Self::attach_recovery_index_if_missing(&mut recovery, index);
            return recovery;
        }
        // A heuristic miss cannot establish absence without precise coverage.
        let reason_override = matches!(
            mode,
            NavigationMode::HeuristicNoPrecise | NavigationMode::UnavailableNoPrecise
        )
        .then_some(ZeroHitReason::PreciseGraphUnavailable);
        let recovery = RecoveryFields::for_zero_hit(ZeroHitInput {
            tool,
            query,
            pattern_type_is_literal: None,
            scope: None,
            index,
            reason_override,
        });
        if mode == NavigationMode::PrecisePartial
            && recovery.zero_hit_reason == Some(ZeroHitReason::IndexedSearchComplete)
        {
            let mut partial = RecoveryFields::query_miss(tool, query);
            partial.index = recovery.index;
            partial.correction_hint = Some(
                "Navigation covers only part of the code. Check the name with search_text before concluding there are no matches."
                    .to_owned(),
            );
            return partial;
        }
        recovery
    }

    /// Reports missing index or precise data. Pending writes can reorder any page, so those
    /// responses require a fresh request instead of a continuation.
    fn announce_missing_data(
        &self,
        recovery: &mut RecoveryFields,
        completeness: &mut ResultCompleteness,
        metadata: Option<&crate::mcp::types::MetadataObject>,
        mode: NavigationMode,
        held_corpora: &[Arc<RepositorySymbolCorpus>],
        is_empty: bool,
    ) {
        if held_corpora.iter().any(|corpus| corpus.is_incomplete) {
            recovery.announce_index(is_empty);
        } else if Self::awaits_precise_data(metadata) {
            recovery.announce_precise_data(is_empty);
        } else {
            if mode != NavigationMode::Precise {
                let ids = held_corpora
                    .iter()
                    .map(|corpus| corpus.repository_id.as_str());
                self.announce_if_not_indexed(recovery, ids, is_empty);
            }
            return;
        }
        completeness.continuation = None;
    }

    /// A partial graph can miss uses inside macros, callbacks or templates. Keep text
    /// matches separate from resolved edges, including when the graph found some uses.
    fn offer_partial_graph_check(
        recovery: &mut RecoveryFields,
        repository_id: &str,
        symbol: &str,
        metadata: Option<&crate::mcp::types::MetadataObject>,
    ) {
        let identifier = symbol.chars().all(|c| c.is_alphanumeric() || c == '_');
        let reason = match metadata
            .and_then(|data| data.get("open_places_with_this_name")?.as_u64())
        {
            Some(count @ 1..) => format!(
                "Unresolved sites with this name: {count}. Some may refer to other symbols. Verify text matches in source."
            ),
            _ => "check for possible uses outside the partial graph; verify each text match"
                .to_owned(),
        };
        recovery.next_actions.push(canonical_next_action(
            "verify-partial-graph",
            NextActionRole::VerifyExact,
            0,
            NextActionTarget::SearchText(SearchTextParams {
                query: symbol.to_owned(),
                repository_id: Some(repository_id.to_owned()),
                word: identifier.then_some(true),
                ..Default::default()
            }),
            reason,
        ));
    }

    /// A qualified call can survive a missing import or receiver edge. Keep the bare
    /// name search too, since aliases and unqualified calls can omit the receiver.
    fn offer_qualified_call_check(
        recovery: &mut RecoveryFields,
        mode: NavigationMode,
        selection: Option<&NavigationTargetSelectionSummary>,
        held_corpora: &[Arc<RepositorySymbolCorpus>],
    ) {
        if matches!(
            mode,
            NavigationMode::Precise | NavigationMode::PrecisePartial
        ) && let [corpus] = held_corpora
            && let Some(id) = selection
                .and_then(|s| s.selected_stable_symbol_id.as_deref())
                .and_then(StableSymbolId::parse)
            && let Some(index) = corpus.symbol_index(id)
            && let Some(method) = corpus.symbols.get(index)
        {
            use crate::indexer::SymbolKind;
            let (query, path_regex) = match (method.language, method.kind) {
                (SymbolLanguage::Blood, SymbolKind::Function) => {
                    if let Some(source) = corpus.source_within_root(&method.path)
                        && let Some(alias) = crate::languages::blood_export_alias(&source, method)
                    {
                        recovery.next_actions.insert(0, canonical_next_action(
                            "blood-export",
                            NextActionRole::VerifyExact,
                            0,
                            NextActionTarget::SearchText(SearchTextParams {
                                query: alias.to_owned(),
                                repository_id: Some(corpus.repository_id.clone()),
                                pattern_type: Some(crate::mcp::types::SearchPatternType::Literal),
                                word: Some(true),
                                case_sensitive: Some(true),
                                ..Default::default()
                            }),
                            "check uses of the exported name outside Blood; verify each text match",
                        ));
                    }
                    return;
                }
                _ if mode != NavigationMode::PrecisePartial => return,
                (SymbolLanguage::Python, SymbolKind::Method) => {
                    let Some(owner) = Self::symbol_context_for_index(corpus, index).0 else {
                        return;
                    };
                    (format!("{owner}.{}(", method.name), None)
                }
                (SymbolLanguage::Java | SymbolLanguage::Kotlin, SymbolKind::Method) => (
                    format!(".{}(", method.name),
                    Some(r"\.(?:java|kt|kts)$".to_owned()),
                ),
                (SymbolLanguage::TypeScript, SymbolKind::Method | SymbolKind::Function)
                    if corpus.container_symbol_index_by_index[index].is_some() =>
                {
                    (
                        format!(".{}(", method.name),
                        Some(r"\.(?:[jt]sx?|[cm][jt]s)$".to_owned()),
                    )
                }
                _ => return,
            };
            recovery.next_actions.push(canonical_next_action(
                "verify-qualified-call",
                NextActionRole::VerifyExact,
                0,
                NextActionTarget::SearchText(SearchTextParams {
                    query,
                    path_regex,
                    repository_id: Some(corpus.repository_id.clone()),
                    ..Default::default()
                }),
                "check possible qualified calls in text; verify each receiver against the source",
            ));
        }
    }

    pub(super) fn present_find_references_response(
        &self,
        mut response: FindReferencesResponse,
        response_mode: Option<ResponseMode>,
        held_corpora: &[Arc<RepositorySymbolCorpus>],
    ) -> FindReferencesResponse {
        response.result_handle = self
            .assign_result_handle_for_reference_matches("find_references", &mut response.matches);
        if response.mode == NavigationMode::PrecisePartial
            && let Some(first) = response.matches.first()
        {
            Self::offer_partial_graph_check(
                &mut response.recovery,
                &first.repository_id,
                &first.symbol,
                response.metadata.as_ref(),
            );
        }
        self.append_target_follow_up_actions(
            &mut response.recovery,
            response
                .matches
                .iter()
                .filter_map(|matched| matched.target_ref.as_ref()),
            held_corpora,
        );
        let (handle_scope, handle_expires) =
            self.attach_handle_metadata(&response.result_handle, "find_references");
        response.handle_scope = handle_scope;
        response.handle_expires = handle_expires;
        if response.total_matches == 0 || response.matches.is_empty() {
            let index = self.zero_hit_index_for_repositories(&[]);
            if response.recovery.is_empty() {
                response.recovery = Self::navigation_zero_hit_recovery(
                    "find_references",
                    response.mode,
                    response.target_selection.as_ref(),
                    index,
                );
            } else {
                Self::attach_recovery_index_if_missing(&mut response.recovery, index);
            }
            Self::offer_qualified_call_check(
                &mut response.recovery,
                response.mode,
                response.target_selection.as_ref(),
                held_corpora,
            );
        }
        self.announce_missing_data(
            &mut response.recovery,
            &mut response.completeness,
            response.metadata.as_ref(),
            response.mode,
            held_corpora,
            response.matches.is_empty(),
        );
        // Lead with the name mismatch even when other recovery guidance applies.
        let name_off_line = response
            .metadata
            .as_ref()
            .and_then(|metadata| metadata.get("symbol_not_in_line")?.as_str());
        if let Some(name) = name_off_line {
            let mut hint = format!(
                "`{name}` is not in this line, so the answer is about the symbol there. \
                 Leave out the line to ask about `{name}`."
            );
            if let Some(other) = &response.recovery.correction_hint {
                hint = format!("{hint} {other}");
            }
            response.recovery.correction_hint = Some(hint);
        }
        if !Self::should_return_full_response(response_mode) {
            response.metadata = None;
            response.note = None;
        }
        self.validate_recovery_actions(&mut response.recovery);
        response
    }

    /// Both cursor and issued-target answers retain the selected SCIP identity until compacting.
    fn present_rust_build_scope(
        corpora: &[Arc<RepositorySymbolCorpus>],
        matches: &mut [NavigationLocation],
        mode: &mut NavigationMode,
        completeness: &mut ResultCompleteness,
        metadata: &mut Option<crate::mcp::types::MetadataObject>,
        note: &mut Option<String>,
        recovery: &mut RecoveryFields,
    ) {
        // With several definitions the metadata only identifies the first symbol, not each row.
        let [row] = matches else { return };
        let precise = matches!(
            *mode,
            NavigationMode::Precise | NavigationMode::PrecisePartial
        );
        if !precise || completeness.total != Some(1) {
            return;
        }
        let Some(line) = metadata.as_ref().and_then(|data| {
            Self::rust_runtime_namesake(corpora, row, data.get("target_precise_symbol")?.as_str()?)
        }) else {
            return;
        };
        let Some(data) = metadata.take() else { return };
        let mut data = data.into_inner();
        let coverage = PreciseCoverageMode::Partial;
        *mode = NavigationMode::PrecisePartial;
        *completeness = Self::navigation_completeness(
            completeness.unit,
            completeness.returned,
            completeness.total,
            *mode,
            completeness.truncated,
            completeness.continuation.take(),
        );
        row.precision = Some(Self::precise_match_precision(coverage).to_owned());
        data["precision"] = json!(Self::precise_resolution_precision(coverage));
        data["precise"]["coverage"] = json!(coverage.as_str());
        data["precise"]["rust_cfg"] = json!({
            "test": true, "debug_assertions": true, "non_test_candidate_line": line,
        });
        (*metadata, *note) = Self::metadata_note_pair(data);

        let mut hint = format!(
            "Frigg's Rust index enables cfg(test) and debug_assertions. `{}` at {}:{} looks test-only. \
             Use `search_symbol` with path_class=runtime to check the non-test candidate at {}:{line}.",
            row.symbol, row.path, row.line, row.path,
        );
        if let Some(other) = &recovery.correction_hint {
            hint = format!("{hint} {other}");
        }
        recovery.correction_hint = Some(hint);
        recovery.next_actions.push(canonical_next_action(
            "rust-runtime-symbol",
            NextActionRole::VerifyExact,
            0,
            NextActionTarget::SearchSymbol(SearchSymbolParams {
                query: row.symbol.clone(),
                repository_id: Some(row.repository_id.clone()),
                path_class: Some(SearchSymbolPathClass::Runtime),
                path_regex: Some(format!("^{}$", regex::escape(&row.path))),
                ..Default::default()
            }),
            "inspect the non-test candidate before relying on this result for a runtime build",
        ));
    }

    pub(super) fn present_go_to_definition_response(
        &self,
        mut response: GoToDefinitionResponse,
        response_mode: Option<ResponseMode>,
        held_corpora: &[Arc<RepositorySymbolCorpus>],
    ) -> GoToDefinitionResponse {
        response.result_handle = self.assign_result_handle_for_navigation_locations(
            "go_to_definition",
            &mut response.matches,
        );
        self.append_target_follow_up_actions(
            &mut response.recovery,
            response
                .matches
                .iter()
                .filter_map(|matched| matched.target_ref.as_ref()),
            held_corpora,
        );
        let (handle_scope, handle_expires) =
            self.attach_handle_metadata(&response.result_handle, "go_to_definition");
        response.handle_scope = handle_scope;
        response.handle_expires = handle_expires;
        if response.matches.is_empty() {
            let index = self.zero_hit_index_for_repositories(&[]);
            if response.recovery.is_empty() {
                response.recovery = Self::navigation_zero_hit_recovery(
                    "go_to_definition",
                    response.mode,
                    response.target_selection.as_ref(),
                    index,
                );
            } else {
                Self::attach_recovery_index_if_missing(&mut response.recovery, index);
            }
        }
        self.announce_missing_data(
            &mut response.recovery,
            &mut response.completeness,
            response.metadata.as_ref(),
            response.mode,
            held_corpora,
            response.matches.is_empty(),
        );
        Self::present_rust_build_scope(
            held_corpora,
            &mut response.matches,
            &mut response.mode,
            &mut response.completeness,
            &mut response.metadata,
            &mut response.note,
            &mut response.recovery,
        );
        if !Self::should_return_full_response(response_mode) {
            response.metadata = None;
            response.note = None;
        }
        self.validate_recovery_actions(&mut response.recovery);
        response
    }

    pub(super) fn present_find_declarations_response(
        &self,
        mut response: FindDeclarationsResponse,
        response_mode: Option<ResponseMode>,
        held_corpora: &[Arc<RepositorySymbolCorpus>],
    ) -> FindDeclarationsResponse {
        response.result_handle = self.assign_result_handle_for_navigation_locations(
            "find_declarations",
            &mut response.matches,
        );
        self.append_target_follow_up_actions(
            &mut response.recovery,
            response
                .matches
                .iter()
                .filter_map(|matched| matched.target_ref.as_ref()),
            held_corpora,
        );
        if response.matches.is_empty() {
            let index = self.zero_hit_index_for_repositories(&[]);
            if response.recovery.is_empty() {
                response.recovery = Self::navigation_zero_hit_recovery(
                    "find_declarations",
                    response.mode,
                    response.target_selection.as_ref(),
                    index,
                );
            } else {
                Self::attach_recovery_index_if_missing(&mut response.recovery, index);
            }
        }
        self.announce_missing_data(
            &mut response.recovery,
            &mut response.completeness,
            response.metadata.as_ref(),
            response.mode,
            held_corpora,
            response.matches.is_empty(),
        );
        Self::present_rust_build_scope(
            held_corpora,
            &mut response.matches,
            &mut response.mode,
            &mut response.completeness,
            &mut response.metadata,
            &mut response.note,
            &mut response.recovery,
        );
        if !Self::should_return_full_response(response_mode) {
            response.metadata = None;
            response.note = None;
        }
        self.validate_recovery_actions(&mut response.recovery);
        response
    }

    pub(super) fn present_find_implementations_response(
        &self,
        mut response: FindImplementationsResponse,
        response_mode: Option<ResponseMode>,
        held_corpora: &[Arc<RepositorySymbolCorpus>],
    ) -> FindImplementationsResponse {
        response.result_handle = self.assign_result_handle_for_implementation_matches(
            "find_implementations",
            &mut response.matches,
        );
        self.append_target_follow_up_actions(
            &mut response.recovery,
            response
                .matches
                .iter()
                .filter_map(|matched| matched.target_ref.as_ref()),
            held_corpora,
        );
        if response.matches.is_empty() {
            let index = self.zero_hit_index_for_repositories(&[]);
            if response.recovery.is_empty() {
                response.recovery = Self::navigation_zero_hit_recovery(
                    "find_implementations",
                    response.mode,
                    response.target_selection.as_ref(),
                    index,
                );
            } else {
                Self::attach_recovery_index_if_missing(&mut response.recovery, index);
            }
        }
        self.announce_missing_data(
            &mut response.recovery,
            &mut response.completeness,
            response.metadata.as_ref(),
            response.mode,
            held_corpora,
            response.matches.is_empty(),
        );
        if !Self::should_return_full_response(response_mode) {
            response.metadata = None;
            response.note = None;
        }
        self.validate_recovery_actions(&mut response.recovery);
        response
    }

    pub(super) fn present_incoming_calls_response(
        &self,
        mut response: IncomingCallsResponse,
        response_mode: Option<ResponseMode>,
        held_corpora: &[Arc<RepositorySymbolCorpus>],
        interface_callers: Option<crate::mcp::types::NextAction>,
    ) -> IncomingCallsResponse {
        response.result_handle = self.assign_result_handle_for_call_hierarchy_matches(
            "incoming_calls",
            &mut response.matches,
        );
        if response.mode == NavigationMode::PrecisePartial
            && let Some(first) = response.matches.first()
        {
            Self::offer_partial_graph_check(
                &mut response.recovery,
                &first.repository_id,
                &first.target_symbol,
                response.metadata.as_ref(),
            );
        }
        self.append_target_follow_up_actions(
            &mut response.recovery,
            response
                .matches
                .iter()
                .filter_map(|matched| matched.target_ref.as_ref()),
            held_corpora,
        );
        if response.matches.is_empty() {
            let index = self.zero_hit_index_for_repositories(&[]);
            if response.recovery.is_empty() {
                response.recovery = Self::navigation_zero_hit_recovery(
                    "incoming_calls",
                    response.mode,
                    response.target_selection.as_ref(),
                    index,
                );
            } else {
                Self::attach_recovery_index_if_missing(&mut response.recovery, index);
            }
            Self::offer_qualified_call_check(
                &mut response.recovery,
                response.mode,
                response.target_selection.as_ref(),
                held_corpora,
            );
        }
        self.announce_missing_data(
            &mut response.recovery,
            &mut response.completeness,
            response.metadata.as_ref(),
            response.mode,
            held_corpora,
            response.matches.is_empty(),
        );
        // This independent query must not suppress the direct call's zero-hit diagnosis.
        response.recovery.next_actions.extend(interface_callers);
        if !Self::should_return_full_response(response_mode) {
            response.metadata = None;
            response.note = None;
        }
        self.validate_recovery_actions(&mut response.recovery);
        response
    }

    pub(super) fn present_outgoing_calls_response(
        &self,
        mut response: OutgoingCallsResponse,
        response_mode: Option<ResponseMode>,
        held_corpora: &[Arc<RepositorySymbolCorpus>],
    ) -> OutgoingCallsResponse {
        response.result_handle = self.assign_result_handle_for_call_hierarchy_matches(
            "outgoing_calls",
            &mut response.matches,
        );
        self.append_target_follow_up_actions(
            &mut response.recovery,
            response
                .matches
                .iter()
                .filter_map(|matched| matched.target_ref.as_ref()),
            held_corpora,
        );
        response = response.with_provisional_honesty();
        if response.matches.is_empty() {
            let index = self.zero_hit_index_for_repositories(&[]);
            if response.recovery.is_empty() {
                response.recovery = Self::navigation_zero_hit_recovery(
                    "outgoing_calls",
                    response.mode,
                    response.target_selection.as_ref(),
                    index,
                );
            } else {
                Self::attach_recovery_index_if_missing(&mut response.recovery, index);
            }
        }
        self.announce_missing_data(
            &mut response.recovery,
            &mut response.completeness,
            response.metadata.as_ref(),
            response.mode,
            held_corpora,
            response.matches.is_empty(),
        );
        if !Self::should_return_full_response(response_mode) {
            response.metadata = None;
            response.note = None;
        }
        self.validate_recovery_actions(&mut response.recovery);
        response
    }

    pub(super) fn present_document_symbols_response(
        &self,
        mut response: DocumentSymbolsResponse,
        params: &DocumentSymbolsParams,
        resume_offset: usize,
        partial: bool,
        continuation_binding: Option<ContinuationBinding>,
    ) -> DocumentSymbolsResponse {
        let total_symbols = response.total_symbols;
        let next_position = resume_offset.saturating_add(response.returned);
        let truncated = next_position < total_symbols;
        response.truncated = truncated;
        response.resume_from = truncated.then_some(next_position);
        let continuation = truncated
            .then(|| {
                continuation_binding.map(|mut binding| {
                    binding.next_position = next_position;
                    self.store_session_continuation(binding)
                })
            })
            .flatten();
        response.completeness = ResultCompleteness::try_new(
            ResultUnit::DocumentSymbol,
            response.returned,
            (!partial).then_some(total_symbols),
            !truncated && !partial,
            truncated,
            truncated
                .then_some(ResultTruncationReason::PageLimit)
                .into_iter()
                .collect(),
            partial
                .then_some(ResultIncompleteReason::DiagnosticCoverage)
                .into_iter()
                .collect(),
            continuation,
        )
        .expect("document symbol pagination has internally consistent completeness");

        response.result_handle = self
            .assign_result_handle_for_document_symbols("document_symbols", &mut response.symbols);
        if !Self::should_return_full_response(params.response_mode) {
            response.metadata = None;
            response.note = None;
        }
        response
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::server::session_result_cache::SessionResultHandleLookup;
    use crate::mcp::types::{NavigationResolutionSource, ResultCompleteness, SearchPatternType};
    use crate::settings::FriggConfig;
    use rmcp::model::ErrorCode;
    use std::fs;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn continuation_binding(repository_id: &str) -> ContinuationBinding {
        ContinuationBinding {
            tool: "search_text",
            request_digest: "normalized-request-v1".to_owned(),
            repository_ids: vec![repository_id.to_owned()],
            snapshot_fingerprints: vec!["snapshot-v1".to_owned()],
            unit: ResultUnit::Occurrence,
            next_position: 10,
        }
    }

    #[test]
    fn continuation_is_bound_to_session_request_scope_and_repository_snapshot() {
        let server = presentation_test_server();
        let repository_id = server.known_workspaces()[0].repository_id.clone();
        let token = server.store_session_continuation(continuation_binding(&repository_id));

        let resolved = server
            .session_continuation_lookup(
                &token,
                "search_text",
                "normalized-request-v1",
                std::slice::from_ref(&repository_id),
                &["snapshot-v1".to_owned()],
                ResultUnit::Occurrence,
            )
            .expect("matching continuation should resolve");
        assert_eq!(resolved.next_position, 10);

        let error = server
            .session_continuation_lookup(
                &token,
                "search_text",
                "different-normalized-request",
                std::slice::from_ref(&repository_id),
                &["snapshot-v1".to_owned()],
                ResultUnit::Occurrence,
            )
            .expect_err("changed request must reject the token");
        assert_eq!(
            error.kind,
            crate::mcp::types::ContinuationErrorKind::ScopeMismatch
        );

        let other_session = server.clone_for_new_session();
        let error = other_session
            .session_continuation_lookup(
                &token,
                "search_text",
                "normalized-request-v1",
                std::slice::from_ref(&repository_id),
                &["snapshot-v1".to_owned()],
                ResultUnit::Occurrence,
            )
            .expect_err("another session must reject the token");
        assert_eq!(
            error.kind,
            crate::mcp::types::ContinuationErrorKind::ScopeMismatch
        );
    }

    #[test]
    fn continuation_expires_and_repository_lifecycle_invalidation_makes_it_stale() {
        let server = presentation_test_server();
        let repository_id = server.known_workspaces()[0].repository_id.clone();
        let token = server.store_session_continuation(continuation_binding(&repository_id));
        {
            let mut cache = server
                .session_state
                .inner
                .result_handles
                .write()
                .expect("continuation cache lock");
            cache
                .continuations
                .entries
                .get_mut(&token)
                .expect("stored continuation")
                .generated_at =
                Instant::now() - FriggMcpServer::SESSION_CONTINUATION_TTL - Duration::from_secs(1);
        }
        let error = server
            .session_continuation_lookup(
                &token,
                "search_text",
                "normalized-request-v1",
                std::slice::from_ref(&repository_id),
                &["snapshot-v1".to_owned()],
                ResultUnit::Occurrence,
            )
            .expect_err("expired continuation must be stale");
        assert_eq!(error.kind, crate::mcp::types::ContinuationErrorKind::Stale);

        let token = server.store_session_continuation(continuation_binding(&repository_id));
        server.invalidate_session_result_handles_for_repository_ids([repository_id.as_str()]);
        let error = server
            .session_continuation_lookup(
                &token,
                "search_text",
                "normalized-request-v1",
                std::slice::from_ref(&repository_id),
                &["snapshot-v1".to_owned()],
                ResultUnit::Occurrence,
            )
            .expect_err("repository invalidation must make continuation stale");
        assert_eq!(error.kind, crate::mcp::types::ContinuationErrorKind::Stale);
    }

    fn temp_workspace_root(test_name: &str) -> PathBuf {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        std::env::temp_dir().join(format!(
            "frigg-presentation-{test_name}-{nonce}-{}",
            std::process::id()
        ))
    }

    #[cfg(unix)]
    #[test]
    fn search_text_excerpt_rejects_symlink_escape_hit() {
        let workspace_root = temp_workspace_root("search-text-symlink-escape");
        let repo_root = workspace_root.join("repo");
        let src_root = repo_root.join("src");
        fs::create_dir_all(repo_root.join(".git")).expect("repo git marker should be creatable");
        fs::create_dir_all(&src_root).expect("fixture src root should be creatable");
        fs::write(src_root.join("lib.rs"), "pub fn safe() {}\n")
            .expect("safe source fixture should be writable");
        let outside_path = workspace_root.join("outside_secret.rs");
        fs::write(&outside_path, "pub fn secret_token() {}\n")
            .expect("outside source fixture should be writable");
        std::os::unix::fs::symlink(&outside_path, src_root.join("leak.rs"))
            .expect("symlink fixture should be creatable");

        let server = FriggMcpServer::new(
            FriggConfig::from_workspace_roots(vec![repo_root.clone()])
                .expect("workspace root must produce valid config"),
        );
        let workspace = server
            .known_workspaces()
            .into_iter()
            .next()
            .expect("server should register workspace");
        server
            .adopt_workspace(&workspace, true)
            .expect("server should adopt fixture workspace");

        let error = server
            .present_search_text_response(
                SearchTextResponse {
                    total_matches: 1,
                    matches: vec![TextMatch {
                        match_id: None,
                        target_ref: None,
                        repository_id: workspace.repository_id.clone(),
                        path: "src/leak.rs".to_owned(),
                        line: 1,
                        column: 8,
                        matched_bytes: 5,
                        excerpt: "secret_token".into(),
                        witness_score_hint_millis: None,
                    }],
                    completeness: ResultCompleteness::complete(ResultUnit::Occurrence, 1, 1)
                        .expect("complete fixture"),
                    result_handle: None,
                    handle_scope: None,
                    handle_expires: None,
                    count_only: None,
                    latency_class: None,
                    metadata: None,
                    recovery: RecoveryFields::default(),
                },
                &SearchTextParams {
                    query: "secret_token".to_owned(),
                    pattern_type: Some(SearchPatternType::Literal),
                    repository_id: Some(workspace.repository_id),
                    context_lines: Some(2),
                    limit: Some(5),
                    ..Default::default()
                },
            )
            .expect_err("search_text excerpt expansion should reject symlink escapes");

        assert_eq!(error.code, ErrorCode::INVALID_REQUEST);
        assert!(
            error.message.contains("outside workspace roots"),
            "unexpected symlink escape error message: {}",
            error.message
        );

        let _ = fs::remove_dir_all(workspace_root);
    }

    fn presentation_test_server() -> FriggMcpServer {
        let workspace_root = temp_workspace_root("limit-zero-presentation");
        fs::create_dir_all(workspace_root.join(".git"))
            .expect("fixture git marker should be creatable");
        let server = FriggMcpServer::new(
            FriggConfig::from_workspace_roots(vec![workspace_root])
                .expect("workspace root must produce valid config"),
        );
        let workspace = server
            .known_workspaces()
            .into_iter()
            .next()
            .expect("presentation fixture workspace");
        server
            .adopt_workspace(&workspace, true)
            .expect("presentation fixture workspace should be adopted");
        server
    }

    fn seed_ready_manifest_snapshot(workspace: &AttachedWorkspace) {
        let db_path = crate::storage::ensure_provenance_db_parent_dir(&workspace.root)
            .expect("presentation fixture storage path should work");
        let storage = Storage::new(db_path);
        storage
            .initialize()
            .expect("presentation fixture storage should initialize");
        storage
            .upsert_manifest(
                &workspace.runtime_repository_id,
                "presentation-ready-snapshot",
                &[crate::storage::ManifestEntry {
                    path: "src/lib.rs".to_owned(),
                    sha256: "presentation-fixture".to_owned(),
                    size_bytes: 0,
                    mtime_ns: None,
                }],
            )
            .expect("presentation fixture should seed a ready manifest snapshot");
    }

    fn sample_text_match(repository_id: &str, path: &str) -> TextMatch {
        TextMatch {
            match_id: None,
            target_ref: None,
            repository_id: repository_id.to_owned(),
            path: path.to_owned(),
            line: 1,
            column: 1,
            matched_bytes: 6,
            excerpt: "needle".into(),
            witness_score_hint_millis: None,
        }
    }

    fn bound_text_match(server: &FriggMcpServer, path: &str) -> TextMatch {
        let workspace = server
            .known_workspaces()
            .into_iter()
            .next()
            .expect("presentation fixture workspace");
        let source = workspace.root.join(path);
        fs::create_dir_all(source.parent().expect("source parent"))
            .expect("source parent should be creatable");
        fs::write(&source, "fn proof_fixture() {}\n").expect("source should be writable");
        sample_text_match(&workspace.repository_id, path)
    }

    fn call_hierarchy_match(
        server: &FriggMcpServer,
        source_stable_symbol_id: Option<&str>,
        target_stable_symbol_id: Option<&str>,
        line: usize,
        column: usize,
    ) -> CallHierarchyMatch {
        let workspace = server
            .known_workspaces()
            .into_iter()
            .next()
            .expect("presentation fixture workspace");
        let path = "src/calls.rs";
        let source = workspace.root.join(path);
        fs::create_dir_all(source.parent().expect("source parent"))
            .expect("source parent should be creatable");
        fs::write(&source, "    fn caller() {}\n    fn callee() {}\n")
            .expect("source should be writable");
        CallHierarchyMatch {
            match_id: None,
            target_ref: None,
            source_stable_symbol_id: source_stable_symbol_id.map(str::to_owned),
            target_stable_symbol_id: target_stable_symbol_id.map(str::to_owned),
            source_symbol: "caller".to_owned(),
            target_symbol: "callee".to_owned(),
            repository_id: workspace.repository_id,
            path: path.to_owned(),
            line,
            column,
            relation: "calls".to_owned(),
            source_container: None,
            target_container: None,
            source_signature: None,
            target_signature: None,
            precision: Some("heuristic".to_owned()),
            call_path: None,
            call_line: None,
            call_column: None,
            call_end_line: None,
            call_end_column: None,
            enclosing_anonymous_callback: None,
            follow_up_structural: Vec::new(),
        }
    }

    #[test]
    fn search_text_limit_zero_with_collapse_by_file_returns_no_matches() {
        let server = presentation_test_server();
        let response = server
            .present_search_text_response(
                SearchTextResponse {
                    total_matches: 2,
                    matches: vec![
                        bound_text_match(&server, "src/a.rs"),
                        bound_text_match(&server, "src/b.rs"),
                    ],
                    completeness: ResultCompleteness::complete(ResultUnit::Occurrence, 2, 2)
                        .expect("complete fixture"),
                    result_handle: None,
                    handle_scope: None,
                    handle_expires: None,
                    count_only: None,
                    latency_class: None,
                    metadata: None,
                    recovery: RecoveryFields::default(),
                },
                &SearchTextParams {
                    query: "needle".to_owned(),
                    limit: Some(0),
                    collapse_by_file: Some(true),
                    ..Default::default()
                },
            )
            .expect("presentation should preserve handler-selected rows");

        assert_eq!(response.matches.len(), 2);
        assert_eq!(response.total_matches, 2);
        assert!(response.result_handle.is_some());
    }

    #[test]
    fn search_text_limit_zero_with_files_with_matches_returns_no_matches() {
        let server = presentation_test_server();
        let response = server
            .present_search_text_response(
                SearchTextResponse {
                    total_matches: 1,
                    matches: vec![bound_text_match(&server, "src/a.rs")],
                    completeness: ResultCompleteness::complete(ResultUnit::Occurrence, 1, 1)
                        .expect("complete fixture"),
                    result_handle: None,
                    handle_scope: None,
                    handle_expires: None,
                    count_only: None,
                    latency_class: None,
                    metadata: None,
                    recovery: RecoveryFields::default(),
                },
                &SearchTextParams {
                    query: "needle".to_owned(),
                    limit: Some(0),
                    files_with_matches: Some(true),
                    ..Default::default()
                },
            )
            .expect("presentation should preserve handler-selected rows");

        assert_eq!(response.matches.len(), 1);
        assert_eq!(response.total_matches, 1);
        assert!(response.result_handle.is_some());
    }

    #[test]
    fn search_text_zero_hit_serializes_recovery_at_top_level() {
        let server = presentation_test_server();
        let response = server
            .present_search_text_response(
                SearchTextResponse {
                    total_matches: 0,
                    matches: Vec::new(),
                    completeness: ResultCompleteness::complete(ResultUnit::Occurrence, 0, 0)
                        .expect("complete fixture"),
                    result_handle: None,
                    handle_scope: None,
                    handle_expires: None,
                    count_only: None,
                    latency_class: None,
                    metadata: None,
                    recovery: RecoveryFields::default(),
                },
                &SearchTextParams {
                    query: "zzznomatch_unique_token".to_owned(),
                    path_regex: Some("^src/".to_owned()),
                    ..Default::default()
                },
            )
            .expect("zero-hit search_text should shape");

        assert!(!response.recovery.is_empty());
        assert!(response.recovery.zero_hit_reason.is_some());
        let value = serde_json::to_value(&response).expect("serialize");
        assert!(value.get("zero_hit_reason").is_some());
        assert!(value.get("message").is_some());
        assert!(value.get("correction_hint").is_some());
        assert!(value.get("suggested_next").is_some());
        assert_eq!(value["scope"]["path_regex"], "^src/");
        assert!(
            value.get("index").is_some(),
            "zero-hit should serialize index block when workspace signals exist: {value}"
        );
        assert!(value["index"].get("index_state").is_some());
        assert!(
            value.get("recovery").is_none(),
            "recovery must be flattened"
        );
    }

    #[test]
    fn search_text_zero_hit_index_includes_dirty_changed_paths() {
        let server = presentation_test_server();
        let workspace = server
            .known_workspaces()
            .into_iter()
            .next()
            .expect("startup workspace");
        seed_ready_manifest_snapshot(&workspace);
        server.test_record_gate_dirty_paths(
            &workspace.repository_id,
            &[String::from("src/lib.rs")],
            &[],
        );

        let response = server
            .present_search_text_response(
                SearchTextResponse {
                    total_matches: 0,
                    matches: Vec::new(),
                    completeness: ResultCompleteness::complete(ResultUnit::Occurrence, 0, 0)
                        .expect("complete fixture"),
                    result_handle: None,
                    handle_scope: None,
                    handle_expires: None,
                    count_only: None,
                    latency_class: None,
                    metadata: None,
                    recovery: RecoveryFields::default(),
                },
                &SearchTextParams {
                    query: "zzznomatch_dirty_index_token".to_owned(),
                    repository_id: Some(workspace.repository_id.clone()),
                    ..Default::default()
                },
            )
            .expect("zero-hit search_text with dirty paths should shape");

        let index = response.recovery.index.as_ref().expect("index block");
        assert_eq!(index.working_tree_dirty, Some(true));
        assert!(
            index
                .changed_paths_since_snapshot
                .iter()
                .any(|path| path == "src/lib.rs"),
            "changed paths should surface on zero-hit index: {:?}",
            index.changed_paths_since_snapshot
        );
        assert!(index.stale_warning.is_some());
        assert_eq!(
            response.recovery.zero_hit_reason,
            Some(ZeroHitReason::IndexStalePossible)
        );

        let value = serde_json::to_value(&response).expect("serialize");
        assert_eq!(value["index"]["working_tree_dirty"], true);
        assert!(
            value["index"]["changed_paths_since_snapshot"]
                .as_array()
                .is_some_and(|paths| paths.iter().any(|path| path == "src/lib.rs"))
        );
    }

    #[test]
    fn scoped_match_ids_and_handle_metadata_are_assigned() {
        let server = presentation_test_server();
        let matched = bound_text_match(&server, "src/a.rs");
        let response = server
            .present_search_text_response(
                SearchTextResponse {
                    total_matches: 1,
                    matches: vec![matched],
                    completeness: ResultCompleteness::complete(ResultUnit::Occurrence, 1, 1)
                        .expect("complete fixture"),
                    result_handle: None,
                    handle_scope: None,
                    handle_expires: None,
                    count_only: None,
                    latency_class: None,
                    metadata: None,
                    recovery: RecoveryFields::default(),
                },
                &SearchTextParams {
                    query: "needle".to_owned(),
                    limit: Some(5),
                    ..Default::default()
                },
            )
            .expect("search_text with matches should shape");

        assert_eq!(response.matches[0].match_id.as_deref(), Some("search:m1"));
        assert_eq!(response.handle_scope.as_deref(), Some("search"));
        assert_eq!(response.handle_expires.as_deref(), Some("session"));
        let handle = response.result_handle.expect("handle");

        assert!(matches!(
            server.session_result_handle_lookup(&handle, "search:m1"),
            SessionResultHandleLookup::Found(_)
        ));
        assert!(matches!(
            server.session_result_handle_lookup("result-missing", "search:m1"),
            SessionResultHandleLookup::StaleHandle
        ));
        assert!(matches!(
            server.session_result_handle_lookup(&handle, "nav:m9"),
            SessionResultHandleLookup::MixedHandle { .. }
        ));
    }

    #[test]
    fn symbol_binder_preserves_stable_identity_in_the_verified_anchor() {
        let server = presentation_test_server();
        let workspace = server
            .known_workspaces()
            .into_iter()
            .next()
            .expect("presentation fixture workspace");
        let source = workspace.root.join("src/symbol.rs");
        fs::create_dir_all(source.parent().expect("source parent"))
            .expect("source parent should be creatable");
        fs::write(&source, "fn stable_target() {}\n").expect("source should be writable");
        let mut matches = vec![SymbolMatch {
            match_id: None,
            target_ref: None,
            stable_symbol_id: Some("scip-rust pkg repo#stable_target".to_owned()),
            repository_id: workspace.repository_id,
            symbol: "stable_target".to_owned(),
            kind: "function".to_owned(),
            path: "src/symbol.rs".to_owned(),
            line: 1,
            column: Some(4),
            excerpt: Some("fn stable_target()".to_owned()),
            path_class: Some("runtime".to_owned()),
            container: None,
            signature: None,
        }];

        let handle = server
            .assign_result_handle_for_symbol_matches("search_symbol", &mut matches)
            .expect("bound symbol should create a handle");
        let match_id = matches[0]
            .match_id
            .as_deref()
            .expect("bound symbol should create a match id");
        assert!(matches[0].target_ref.is_some());
        let anchor = server
            .session_result_handle_match(&handle, match_id)
            .expect("bound symbol anchor should be stored");
        assert_eq!(
            anchor.stable_symbol_id.as_deref(),
            Some("scip-rust pkg repo#stable_target")
        );
    }

    #[test]
    fn call_hierarchy_binder_uses_the_row_side_identity_and_coordinate() {
        let server = presentation_test_server();
        let mut incoming = vec![call_hierarchy_match(
            &server,
            Some("caller-stable-id"),
            Some("selected-target-id"),
            1,
            5,
        )];
        let incoming_handle = server
            .assign_result_handle_for_call_hierarchy_matches("incoming_calls", &mut incoming)
            .expect("incoming row should bind");
        let incoming_anchor = server
            .session_result_handle_match(
                &incoming_handle,
                incoming[0].match_id.as_deref().expect("incoming match id"),
            )
            .expect("incoming anchor");
        assert_eq!(
            incoming_anchor.stable_symbol_id.as_deref(),
            Some("caller-stable-id")
        );
        assert_eq!(incoming_anchor.column, Some(5));

        let mut outgoing = vec![call_hierarchy_match(
            &server,
            Some("selected-source-id"),
            Some("callee-stable-id"),
            2,
            5,
        )];
        let outgoing_handle = server
            .assign_result_handle_for_call_hierarchy_matches("outgoing_calls", &mut outgoing)
            .expect("outgoing row should bind");
        let outgoing_anchor = server
            .session_result_handle_match(
                &outgoing_handle,
                outgoing[0].match_id.as_deref().expect("outgoing match id"),
            )
            .expect("outgoing anchor");
        assert_eq!(
            outgoing_anchor.stable_symbol_id.as_deref(),
            Some("callee-stable-id")
        );
        assert_eq!(outgoing_anchor.column, Some(5));
    }

    #[test]
    fn orphan_text_target_is_retained_without_navigation_actions() {
        let server = presentation_test_server();
        let workspace = server
            .known_workspaces()
            .into_iter()
            .next()
            .expect("presentation fixture workspace");
        let path = "src/orphan.rs";
        let source = workspace.root.join(path);
        fs::create_dir_all(source.parent().expect("source parent"))
            .expect("source parent should be creatable");
        fs::write(&source, "// orphan_marker\n").expect("source should be writable");

        let response = server
            .present_search_text_response(
                SearchTextResponse {
                    total_matches: 1,
                    matches: vec![sample_text_match(&workspace.repository_id, path)],
                    completeness: ResultCompleteness::complete(ResultUnit::Occurrence, 1, 1)
                        .expect("complete fixture"),
                    result_handle: None,
                    handle_scope: None,
                    handle_expires: None,
                    count_only: None,
                    latency_class: None,
                    metadata: None,
                    recovery: RecoveryFields::default(),
                },
                &SearchTextParams {
                    query: "orphan_marker".to_owned(),
                    repository_id: Some(workspace.repository_id),
                    ..Default::default()
                },
            )
            .expect("orphan text result should still be presented");

        assert!(response.matches[0].target_ref.is_some());
        assert!(
            response
                .recovery
                .next_actions
                .iter()
                .all(|action| !matches!(
                    &action.target,
                    NextActionTarget::GoToDefinition(_)
                        | NextActionTarget::FindReferences(_)
                        | NextActionTarget::ImpactBundle(_)
                )),
            "unresolvable anchors must not advertise target navigation"
        );
    }

    #[test]
    fn targets_name_the_same_symbols_with_and_without_a_corpus() {
        let server = presentation_test_server();
        let workspace = server.known_workspaces().remove(0);
        let write = |path: &str, source: &str| {
            let path = workspace.root.join(path);
            fs::create_dir_all(path.parent().expect("fixture parent"))
                .expect("fixture directory should be creatable");
            fs::write(path, source).expect("fixture should be writable");
        };
        let python = "class Tool:\n    def run(self): return 1\n";
        write(
            "src/lib.rs",
            "// Comment\npub struct Job;\nimpl Job { fn run(&self) {\n    let a = 1;\n} }\n",
        );
        write("src/Edited.php", "<?php\nclass Before {}\n");
        write(
            "src/pair.ts",
            "export const first = 1, second = 2;\nlet x;\n",
        );
        write(
            "views/page.blade.php",
            "@section('body')\n<x-card />\n@endsection\n",
        );
        write(
            "cart/line.blood",
            "module cart.line\nstruct Line { amount: Int }\nfn total(line: Line) -> Int { line.amount }\n",
        );
        write("tool.py", python);
        write(
            ".gitignore",
            "/setup.py\n/generated/*\n!/generated/kept.py\n",
        );
        write("setup.py", python);
        write("generated/kept.py", python);
        write("generated/ignored.py", python);
        crate::indexer::index_repository_with_runtime_config(
            &workspace.runtime_repository_id,
            &workspace.root,
            &crate::storage::ensure_provenance_db_parent_dir(&workspace.root)
                .expect("storage path should resolve"),
            IndexMode::Full,
            &SemanticRuntimeConfig::default(),
            &SemanticRuntimeCredentials::default(),
        )
        .expect("index should succeed");
        // Same length, so only the content tells the stored symbols apart from the file.
        write("src/Edited.php", "<?php\n\nclass After {}\n");
        write("src/New.php", "<?php\nclass Added { function go() {} }\n");

        let paths = [
            "src/lib.rs",
            "src/Edited.php",
            "src/New.php",
            "src/pair.ts",
            "views/page.blade.php",
            "cart/line.blood",
            "tool.py",
            "setup.py",
            "generated/kept.py",
            "generated/ignored.py",
            ".gitignore",
        ];
        let mut matches = Vec::new();
        for path in paths {
            for (line, column) in (1..=5).flat_map(|line| (1..=40).map(move |at| (line, at))) {
                let mut found = sample_text_match(&workspace.repository_id, path);
                (found.line, found.column) = (line, column);
                matches.push(found);
            }
        }
        server
            .assign_result_handle_for_text_matches("search_text", &mut matches)
            .expect("readable rows should create a handle");
        let named = |corpora: &[Arc<RepositorySymbolCorpus>]| {
            let mut databases = BTreeMap::new();
            matches
                .iter()
                .filter(|found| {
                    let target = found.target_ref.as_ref().expect("bound target");
                    server.target_names_symbol(corpora, &mut databases, target)
                })
                .map(|found| (found.path.as_str(), found.line, found.column))
                .collect::<Vec<_>>()
        };

        let from_files = named(&[]);
        assert!(
            server
                .take_cached_symbol_corpus(&workspace.repository_id)
                .is_none(),
            "a suggestion must not build a corpus"
        );
        let corpora = server
            .collect_repository_symbol_corpora(Some(&workspace.repository_id))
            .expect("symbol corpus should build");
        assert_eq!(from_files, named(&corpora));
        let named_paths = from_files
            .iter()
            .map(|found| found.0)
            .collect::<BTreeSet<_>>();
        assert_eq!(
            named_paths,
            BTreeSet::from([
                "cart/line.blood",
                "generated/kept.py",
                "src/Edited.php",
                "src/New.php",
                "src/lib.rs",
                "src/pair.ts",
                "tool.py",
                "views/page.blade.php",
            ])
        );
        let _ = fs::remove_dir_all(&workspace.root);
    }

    #[test]
    fn bound_anchors_share_one_source_snapshot_and_skip_unreadable_rows() {
        let server = presentation_test_server();
        let mut matches = vec![
            bound_text_match(&server, "src/shared.rs"),
            bound_text_match(&server, "src/shared.rs"),
            sample_text_match("missing-repository", "src/missing.rs"),
        ];

        let handle = server
            .assign_result_handle_for_text_matches("search_text", &mut matches)
            .expect("readable rows should create a handle");
        assert_eq!(matches[0].match_id.as_deref(), Some("search:m1"));
        assert_eq!(matches[1].match_id.as_deref(), Some("search:m2"));
        assert!(matches[2].match_id.is_none());

        let cache = server
            .session_state
            .inner
            .result_handles
            .read()
            .expect("handle cache lock");
        let entry = cache.entries.get(&handle).expect("stored handle");
        assert_eq!(entry.origin_tool, "search_text");
        let first = entry.matches.get("search:m1").expect("first anchor");
        let second = entry.matches.get("search:m2").expect("second anchor");
        assert!(Arc::ptr_eq(&first.source, &second.source));
        assert_eq!(entry.matches.len(), 2);
    }

    #[test]
    fn hybrid_compact_ranking_note_signals_lexical_only_without_metadata_dump() {
        use crate::mcp::types::{ResponseMode, SearchHybridMetadata};

        let server = presentation_test_server();
        let with_lexical_only = server.present_search_hybrid_response(
            SearchHybridResponse {
                matches: Vec::new(),
                completeness: ResultCompleteness::try_new(
                    ResultUnit::Occurrence,
                    0,
                    None,
                    false,
                    false,
                    vec![],
                    vec![crate::mcp::types::ResultIncompleteReason::RankedDiscovery],
                    None,
                )
                .expect("ranked discovery completeness"),
                result_handle: None,
                handle_scope: None,
                handle_expires: None,
                ranking_note: Some("discovery_only; confirm with exact search".to_owned()),
                best_pivot_path: None,
                latency_class: None,
                metadata: Some(SearchHybridMetadata {
                    channels: BTreeMap::new(),
                    lexical_backend: None,
                    lexical_backend_note: None,
                    semantic_requested: Some(false),
                    semantic_enabled: Some(false),
                    semantic_status: None,
                    semantic_reason: None,
                    semantic_candidate_count: None,
                    semantic_hit_count: None,
                    semantic_match_count: None,
                    lexical_only_mode: Some(true),
                    query_shape: None,
                    warning: Some(
                        "semantic retrieval is disabled; results are ranked from lexical and graph signals only"
                            .to_owned(),
                    ),
                    exact_pivot_assistance: None,
                    witness_demotion_applied: None,
                    diagnostics_count: 0,
                    diagnostics: crate::mcp::types::SearchHybridDiagnosticsSummary {
                        walk: 0,
                        read: 0,
                        total: 0,
                    },
                    stage_attribution: None,
                    semantic_capability: None,
                    utility: None,
                    context_efficiency: None,
                    cache_debug: None,
                }),
                recovery: RecoveryFields::default(),
            },
            Some(ResponseMode::Compact),
            Some("where is catalog"),
            None,
        );
        assert_eq!(
            with_lexical_only.ranking_note.as_deref(),
            Some(
                "discovery_only; lexical_only (semantic not contributing); confirm with exact search"
            ),
            "compact must surface lexical-only mode via ranking_note"
        );
        assert!(
            with_lexical_only.metadata.is_none(),
            "compact must still strip readiness metadata dump: {:?}",
            with_lexical_only.metadata
        );

        let multi_channel = server.present_search_hybrid_response(
            SearchHybridResponse {
                matches: Vec::new(),
                completeness: ResultCompleteness::try_new(
                    ResultUnit::Occurrence,
                    0,
                    None,
                    false,
                    false,
                    vec![],
                    vec![crate::mcp::types::ResultIncompleteReason::RankedDiscovery],
                    None,
                )
                .expect("ranked discovery completeness"),
                result_handle: None,
                handle_scope: None,
                handle_expires: None,
                ranking_note: None,
                best_pivot_path: None,
                latency_class: None,
                metadata: Some(SearchHybridMetadata {
                    channels: BTreeMap::new(),
                    lexical_backend: None,
                    lexical_backend_note: None,
                    semantic_requested: Some(true),
                    semantic_enabled: Some(true),
                    semantic_status: None,
                    semantic_reason: None,
                    semantic_candidate_count: None,
                    semantic_hit_count: Some(3),
                    semantic_match_count: Some(2),
                    lexical_only_mode: Some(false),
                    query_shape: None,
                    warning: None,
                    exact_pivot_assistance: None,
                    witness_demotion_applied: None,
                    diagnostics_count: 0,
                    diagnostics: crate::mcp::types::SearchHybridDiagnosticsSummary {
                        walk: 0,
                        read: 0,
                        total: 0,
                    },
                    stage_attribution: None,
                    semantic_capability: None,
                    utility: None,
                    context_efficiency: None,
                    cache_debug: None,
                }),
                recovery: RecoveryFields::default(),
            },
            Some(ResponseMode::Compact),
            Some("where is catalog"),
            None,
        );
        assert_eq!(
            multi_channel.ranking_note.as_deref(),
            Some("discovery_only; confirm with exact search"),
            "when semantic contributes, ranking_note stays the short discovery form"
        );

        let with_graph = server.present_search_hybrid_response(
            SearchHybridResponse {
                matches: vec![SearchHybridMatch {
                    match_id: None,
                    target_ref: None,
                    repository_id: "repo".to_owned(),
                    path: "src/a.rs".to_owned(),
                    line: 1,
                    column: 1,
                    excerpt: "fn a".to_owned(),
                    anchor: None,
                    blended_score: 1.0,
                    lexical_score: 0.5,
                    graph_score: 0.4,
                    semantic_score: 0.0,
                    lexical_sources: vec![],
                    graph_sources: vec!["graph:foo:calls:src/a.rs:1".to_owned()],
                    semantic_sources: vec![],
                    graph_mode: Some("heuristic_symbol_graph".to_owned()),
                    path_class: None,
                    source_class: None,
                    surface_families: vec![],
                    navigation_hint: None,
                    rank_reasons: vec![],
                }],
                completeness: ResultCompleteness::try_new(
                    ResultUnit::Occurrence,
                    1,
                    None,
                    false,
                    false,
                    vec![],
                    vec![crate::mcp::types::ResultIncompleteReason::RankedDiscovery],
                    None,
                )
                .expect("ranked discovery completeness"),
                result_handle: None,
                handle_scope: None,
                handle_expires: None,
                ranking_note: None,
                best_pivot_path: None,
                latency_class: None,
                metadata: Some(SearchHybridMetadata {
                    channels: BTreeMap::new(),
                    lexical_backend: None,
                    lexical_backend_note: None,
                    semantic_requested: Some(true),
                    semantic_enabled: Some(true),
                    semantic_status: None,
                    semantic_reason: None,
                    semantic_candidate_count: None,
                    semantic_hit_count: Some(0),
                    semantic_match_count: Some(0),
                    lexical_only_mode: Some(false),
                    query_shape: None,
                    warning: None,
                    exact_pivot_assistance: None,
                    witness_demotion_applied: None,
                    diagnostics_count: 0,
                    diagnostics: crate::mcp::types::SearchHybridDiagnosticsSummary {
                        walk: 0,
                        read: 0,
                        total: 0,
                    },
                    stage_attribution: None,
                    semantic_capability: None,
                    utility: None,
                    context_efficiency: None,
                    cache_debug: None,
                }),
                recovery: RecoveryFields::default(),
            },
            Some(ResponseMode::Compact),
            Some("where is catalog"),
            None,
        );
        assert_eq!(
            with_graph.ranking_note.as_deref(),
            Some(
                "discovery_only; hybrid graph is ranking signal (not nav call edges); confirm with exact search"
            ),
            "compact must surface hybrid-graph≠nav honesty when graph contributes"
        );
        assert_eq!(
            with_graph.matches[0].graph_mode.as_deref(),
            Some("heuristic_symbol_graph"),
            "graph_mode must survive compact presentation"
        );

        let lexical_only_and_graph = server.present_search_hybrid_response(
            SearchHybridResponse {
                matches: vec![SearchHybridMatch {
                    match_id: None,
                    target_ref: None,
                    repository_id: "repo".to_owned(),
                    path: "src/a.rs".to_owned(),
                    line: 1,
                    column: 1,
                    excerpt: "fn a".to_owned(),
                    anchor: None,
                    blended_score: 1.0,
                    lexical_score: 0.5,
                    graph_score: 0.4,
                    semantic_score: 0.0,
                    lexical_sources: vec![],
                    graph_sources: vec!["graph_projection:t:src/a.rs:1".to_owned()],
                    semantic_sources: vec![],
                    graph_mode: Some("projection".to_owned()),
                    path_class: None,
                    source_class: None,
                    surface_families: vec![],
                    navigation_hint: None,
                    rank_reasons: vec![],
                }],
                completeness: ResultCompleteness::try_new(
                    ResultUnit::Occurrence,
                    1,
                    None,
                    false,
                    false,
                    vec![],
                    vec![crate::mcp::types::ResultIncompleteReason::RankedDiscovery],
                    None,
                )
                .expect("ranked discovery completeness"),
                result_handle: None,
                handle_scope: None,
                handle_expires: None,
                ranking_note: None,
                best_pivot_path: None,
                latency_class: None,
                metadata: Some(SearchHybridMetadata {
                    channels: BTreeMap::new(),
                    lexical_backend: None,
                    lexical_backend_note: None,
                    semantic_requested: Some(false),
                    semantic_enabled: Some(false),
                    semantic_status: None,
                    semantic_reason: None,
                    semantic_candidate_count: None,
                    semantic_hit_count: None,
                    semantic_match_count: None,
                    lexical_only_mode: Some(true),
                    query_shape: None,
                    warning: None,
                    exact_pivot_assistance: None,
                    witness_demotion_applied: None,
                    diagnostics_count: 0,
                    diagnostics: crate::mcp::types::SearchHybridDiagnosticsSummary {
                        walk: 0,
                        read: 0,
                        total: 0,
                    },
                    stage_attribution: None,
                    semantic_capability: None,
                    utility: None,
                    context_efficiency: None,
                    cache_debug: None,
                }),
                recovery: RecoveryFields::default(),
            },
            Some(ResponseMode::Compact),
            Some("where is catalog"),
            None,
        );
        assert_eq!(
            lexical_only_and_graph.ranking_note.as_deref(),
            Some(
                "discovery_only; lexical_only (semantic not contributing); hybrid graph is ranking signal (not nav call edges); confirm with exact search"
            ),
            "lexical_only + graph must combine both honesty tokens"
        );
    }

    #[test]
    fn hybrid_and_symbol_zero_hit_include_recovery() {
        let server = presentation_test_server();
        let hybrid = server.present_search_hybrid_response(
            SearchHybridResponse {
                matches: Vec::new(),
                completeness: ResultCompleteness::try_new(
                    ResultUnit::Occurrence,
                    0,
                    None,
                    false,
                    false,
                    vec![],
                    vec![crate::mcp::types::ResultIncompleteReason::RankedDiscovery],
                    None,
                )
                .expect("ranked discovery completeness"),
                result_handle: None,
                handle_scope: None,
                handle_expires: None,
                ranking_note: None,
                best_pivot_path: None,
                latency_class: None,
                metadata: None,
                recovery: RecoveryFields::default(),
            },
            None,
            Some("where is catalog"),
            None,
        );
        assert!(!hybrid.recovery.is_empty());
        assert_eq!(
            hybrid.ranking_note.as_deref(),
            Some("discovery_only; confirm with exact search"),
            "no metadata → no lexical_only signal"
        );
        let hybrid_value = serde_json::to_value(&hybrid).expect("serialize hybrid");
        assert!(hybrid_value.get("zero_hit_reason").is_some());
        assert!(
            hybrid_value.get("index").is_some(),
            "hybrid zero-hit should include index block: {hybrid_value}"
        );

        let symbol = server.present_search_symbol_response(
            SearchSymbolResponse {
                matches: Vec::new(),
                completeness: ResultCompleteness::complete(ResultUnit::Symbol, 0, 0)
                    .expect("empty symbol completeness"),
                result_handle: None,
                handle_scope: None,
                handle_expires: None,
                latency_class: None,
                metadata: None,
                note: None,
                recovery: RecoveryFields::default(),
            },
            None,
            Some(&SearchSymbolParams {
                query: "MissingSymbol".to_owned(),
                path_class: Some(SearchSymbolPathClass::Runtime),
                ..Default::default()
            }),
            &[],
        );
        assert!(!symbol.recovery.is_empty());
        let symbol_value = serde_json::to_value(&symbol).expect("serialize symbol");
        assert_eq!(symbol_value["scope"]["path_class"], "runtime");
        assert!(symbol_value.get("suggested_next").is_some());
        assert!(
            symbol_value.get("index").is_some(),
            "symbol zero-hit should include index block: {symbol_value}"
        );
    }

    #[test]
    fn find_references_and_go_to_definition_zero_hit_include_recovery() {
        let server = presentation_test_server();
        let refs = server.present_find_references_response(
            FindReferencesResponse {
                total_matches: 0,
                completeness: FriggMcpServer::navigation_completeness(
                    ResultUnit::Reference,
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
                recovery: RecoveryFields::default(),
            },
            None,
            &[],
        );
        assert_eq!(
            refs.recovery.zero_hit_reason,
            Some(ZeroHitReason::PreciseGraphUnavailable)
        );
        let refs_value = serde_json::to_value(&refs).expect("serialize refs");
        assert!(refs_value.get("zero_hit_reason").is_some());
        assert!(refs_value.get("correction_hint").is_some());

        let defs = server.present_go_to_definition_response(
            GoToDefinitionResponse {
                completeness: FriggMcpServer::navigation_completeness(
                    ResultUnit::Definition,
                    0,
                    Some(0),
                    NavigationMode::HeuristicNoPrecise,
                    false,
                    None,
                ),
                matches: Vec::new(),
                result_handle: None,
                handle_scope: None,
                handle_expires: None,
                mode: NavigationMode::HeuristicNoPrecise,
                target_selection: None,
                metadata: None,
                note: None,
                location_warning: None,
                ambiguous_location: None,
                recovery: RecoveryFields::default(),
            },
            None,
            &[],
        );
        assert_eq!(
            defs.recovery.zero_hit_reason,
            Some(ZeroHitReason::PreciseGraphUnavailable)
        );
    }

    #[test]
    fn drop_session_result_handle_removes_entry() {
        let server = presentation_test_server();
        let mut matches = vec![bound_text_match(&server, "src/lib.rs")];
        let handle = server
            .assign_result_handle_for_text_matches("search_text", &mut matches)
            .expect("handle should be stored");
        assert!(matches!(
            server.session_result_handle_lookup(
                &handle,
                matches[0].match_id.as_deref().expect("match id")
            ),
            SessionResultHandleLookup::Found(_)
        ));
        server.drop_session_result_handle(&handle);
        assert!(matches!(
            server.session_result_handle_lookup(
                &handle,
                matches[0].match_id.as_deref().expect("match id")
            ),
            SessionResultHandleLookup::StaleHandle
        ));
    }

    #[test]
    fn path_scoped_handle_invalidation_drops_only_dirty_anchors() {
        let server = presentation_test_server();
        let repository_id = server.known_workspaces()[0].repository_id.clone();
        let mut dirty_matches = vec![bound_text_match(&server, "src/dirty.rs")];
        let mut clean_matches = vec![bound_text_match(&server, "src/clean.rs")];
        let mut mixed_matches = vec![
            bound_text_match(&server, "src/dirty.rs"),
            bound_text_match(&server, "src/other.rs"),
        ];
        let dirty_handle = server
            .assign_result_handle_for_text_matches("search_text", &mut dirty_matches)
            .expect("dirty handle");
        let clean_handle = server
            .assign_result_handle_for_text_matches("search_text", &mut clean_matches)
            .expect("clean handle");
        let mixed_handle = server
            .assign_result_handle_for_text_matches("search_text", &mut mixed_matches)
            .expect("mixed handle");
        let dirty_mid = dirty_matches[0].match_id.clone().expect("dirty match_id");
        let clean_mid = clean_matches[0].match_id.clone().expect("clean match_id");
        let mixed_dirty_mid = mixed_matches[0]
            .match_id
            .clone()
            .expect("mixed dirty match_id");
        let mixed_clean_mid = mixed_matches[1]
            .match_id
            .clone()
            .expect("mixed clean match_id");

        server.invalidate_session_result_handles_for_paths(
            &[&repository_id],
            &["src/dirty.rs".to_owned()],
        );

        assert!(
            matches!(
                server.session_result_handle_lookup(&dirty_handle, &dirty_mid),
                SessionResultHandleLookup::StaleHandle
            ),
            "handle with only dirty anchors must be removed"
        );
        assert!(
            matches!(
                server.session_result_handle_lookup(&clean_handle, &clean_mid),
                SessionResultHandleLookup::Found(_)
            ),
            "untouched-path handle must survive path-scoped invalidation"
        );
        assert!(
            matches!(
                server.session_result_handle_lookup(&mixed_handle, &mixed_clean_mid),
                SessionResultHandleLookup::Found(_)
            ),
            "clean anchors on a multi-path handle must survive"
        );
        assert!(
            matches!(
                server.session_result_handle_lookup(&mixed_handle, &mixed_dirty_mid),
                SessionResultHandleLookup::MixedHandle { .. }
            ),
            "dirty match_id on a surviving handle must not resolve"
        );
    }

    #[test]
    fn empty_dirty_paths_skips_handle_invalidation() {
        let server = presentation_test_server();
        let repository_id = server.known_workspaces()[0].repository_id.clone();
        let mut matches = vec![bound_text_match(&server, "src/a.rs")];
        let handle = server
            .assign_result_handle_for_text_matches("search_text", &mut matches)
            .expect("handle");
        let mid = matches[0].match_id.clone().expect("match_id");

        server.invalidate_session_result_handles_for_paths(&[&repository_id], &[]);

        assert!(matches!(
            server.session_result_handle_lookup(&handle, &mid),
            SessionResultHandleLookup::Found(_)
        ));
    }

    #[test]
    fn whole_repo_invalidation_drops_all_repo_handles() {
        let server = presentation_test_server();
        let repository_id = server.known_workspaces()[0].repository_id.clone();
        let mut matches = vec![bound_text_match(&server, "src/a.rs")];
        let handle = server
            .assign_result_handle_for_text_matches("search_text", &mut matches)
            .expect("handle");
        let mid = matches[0].match_id.clone().expect("match_id");

        server.invalidate_session_result_handles_for_repository_ids([repository_id.as_str()]);

        assert!(matches!(
            server.session_result_handle_lookup(&handle, &mid),
            SessionResultHandleLookup::StaleHandle
        ));
    }

    #[test]
    fn directory_dirty_path_invalidates_nested_anchors() {
        let server = presentation_test_server();
        let repository_id = server.known_workspaces()[0].repository_id.clone();
        let mut matches = vec![bound_text_match(&server, "src/nested/lib.rs")];
        let handle = server
            .assign_result_handle_for_text_matches("search_text", &mut matches)
            .expect("handle");
        let mid = matches[0].match_id.clone().expect("match_id");

        server.invalidate_session_result_handles_for_paths(&[&repository_id], &["src".to_owned()]);

        assert!(matches!(
            server.session_result_handle_lookup(&handle, &mid),
            SessionResultHandleLookup::StaleHandle
        ));
    }

    #[test]
    fn basename_dirty_does_not_overmatch_nested_paths() {
        let server = presentation_test_server();
        let repository_id = server.known_workspaces()[0].repository_id.clone();
        let mut matches = vec![bound_text_match(&server, "src/nested/foo.rs")];
        let handle = server
            .assign_result_handle_for_text_matches("search_text", &mut matches)
            .expect("handle");
        let mid = matches[0].match_id.clone().expect("match_id");

        server
            .invalidate_session_result_handles_for_paths(&[&repository_id], &["foo.rs".to_owned()]);

        assert!(matches!(
            server.session_result_handle_lookup(&handle, &mid),
            SessionResultHandleLookup::Found(_)
        ));
    }

    #[test]
    fn path_scoped_invalidation_does_not_touch_other_paths() {
        let server = presentation_test_server();
        let repository_id = server.known_workspaces()[0].repository_id.clone();
        let mut repo_a = vec![bound_text_match(&server, "src/lib.rs")];
        let mut repo_b = vec![bound_text_match(&server, "src/other.rs")];
        let handle_a = server
            .assign_result_handle_for_text_matches("search_text", &mut repo_a)
            .expect("handle a");
        let handle_b = server
            .assign_result_handle_for_text_matches("search_text", &mut repo_b)
            .expect("handle b");
        let mid_a = repo_a[0].match_id.clone().expect("mid a");
        let mid_b = repo_b[0].match_id.clone().expect("mid b");

        server.invalidate_session_result_handles_for_paths(
            &[&repository_id],
            &["src/lib.rs".to_owned()],
        );

        assert!(matches!(
            server.session_result_handle_lookup(&handle_a, &mid_a),
            SessionResultHandleLookup::StaleHandle
        ));
        assert!(matches!(
            server.session_result_handle_lookup(&handle_b, &mid_b),
            SessionResultHandleLookup::Found(_)
        ));
    }

    #[test]
    fn find_references_disambiguation_does_not_claim_precise_graph_unavailable() {
        let server = presentation_test_server();
        let refs = server.present_find_references_response(
            FindReferencesResponse {
                total_matches: 0,
                completeness: FriggMcpServer::navigation_completeness(
                    ResultUnit::Reference,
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
                target_selection: Some(NavigationTargetSelectionSummary {
                    status: NavigationTargetSelectionStatus::DisambiguationRequired,
                    resolution_source: NavigationResolutionSource::DirectSymbol,
                    symbol_query: "Handler".to_owned(),
                    selected_stable_symbol_id: None,
                    candidate_count: 2,
                    same_rank_candidate_count: 2,
                    ambiguous_query: true,
                    candidates: Vec::new(),
                    self_type: None,
                }),
                metadata: None,
                note: None,
                recovery: RecoveryFields::default(),
            },
            None,
            &[],
        );
        assert_eq!(
            refs.recovery.error_code.as_deref(),
            Some("DISAMBIGUATION_REQUIRED")
        );
        assert_ne!(
            refs.recovery.zero_hit_reason,
            Some(ZeroHitReason::PreciseGraphUnavailable),
            "disambiguation must not be presented as SCIP absence: {:?}",
            refs.recovery
        );
    }

    #[test]
    fn go_to_definition_disambiguation_does_not_claim_precise_graph_unavailable() {
        let server = presentation_test_server();
        let defs = server.present_go_to_definition_response(
            GoToDefinitionResponse {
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
                target_selection: Some(NavigationTargetSelectionSummary {
                    status: NavigationTargetSelectionStatus::DisambiguationRequired,
                    resolution_source: NavigationResolutionSource::DirectSymbol,
                    symbol_query: "Handler".to_owned(),
                    selected_stable_symbol_id: None,
                    candidate_count: 2,
                    same_rank_candidate_count: 2,
                    ambiguous_query: true,
                    candidates: Vec::new(),
                    self_type: None,
                }),
                metadata: None,
                note: None,
                location_warning: None,
                ambiguous_location: None,
                recovery: RecoveryFields::default(),
            },
            None,
            &[],
        );
        assert_eq!(
            defs.recovery.error_code.as_deref(),
            Some("DISAMBIGUATION_REQUIRED")
        );
        assert_ne!(
            defs.recovery.zero_hit_reason,
            Some(ZeroHitReason::PreciseGraphUnavailable)
        );
        assert!(
            defs.recovery
                .correction_hint
                .as_ref()
                .is_some_and(|hint| !hint.to_ascii_lowercase().contains("scip")
                    || hint.contains("not a missing SCIP")),
            "disambiguation must not be presented as SCIP absence: {:?}",
            defs.recovery.correction_hint
        );
    }

    #[test]
    fn target_follow_up_actions_replay_the_issued_target_unchanged() {
        let target = crate::mcp::types::TargetRef::result_match(
            "result-000001".to_owned(),
            "search:m1".to_owned(),
            "session-scope".to_owned(),
        )
        .expect("non-empty target");

        let actions = FriggMcpServer::target_follow_up_actions(Some(&target));
        assert_eq!(actions.len(), 3);
        for action in actions {
            let copied = match action.target {
                NextActionTarget::GoToDefinition(params) => {
                    assert!(params.symbol.is_none());
                    assert!(params.path.is_none());
                    params.target
                }
                NextActionTarget::FindReferences(params) => {
                    assert!(params.symbol.is_none());
                    assert!(params.path.is_none());
                    params.target
                }
                NextActionTarget::ImpactBundle(params) => {
                    assert!(params.symbol.is_empty());
                    params.target
                }
                _ => None,
            };
            assert!(copied.is_some(), "target action must use a supported tool");
            assert_eq!(copied, Some(target.clone()));
        }
    }
}
