//! Zero-hit diagnostics and recovery actions for MCP search, navigation, and reads.
//! Compact responses retain the diagnosis even when no exact retry is available.

use super::{
    FindReferencesParams, GoToDefinitionParams, IncomingCallsParams, ListFilesParams, NextAction,
    NextActionId, NextActionOrigin, NextActionRole, NextActionTarget, ReadFileParams,
    SearchPatternType, SearchSymbolParams, SearchSymbolPathClass, SearchTextParams, UndeclaredType,
    WorkspaceDirtyScope, WorkspaceFreshnessSummary, WorkspaceParams, WorkspacePostEditStrategy,
};

/// Builds an independent action. The response derives legacy suggestions after normalization.
pub(crate) fn canonical_next_action(
    id: impl Into<String>,
    role: NextActionRole,
    order: u16,
    target: NextActionTarget,
    reason: impl Into<String>,
) -> NextAction {
    NextAction {
        id: NextActionId(id.into()),
        role,
        order,
        dependencies: Vec::new(),
        target,
        reason: reason.into(),
    }
}
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Stable snake_case reason codes for empty search/navigation results.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ZeroHitReason {
    /// Indexed search finished; no match within the stated scope.
    IndexedSearchComplete,
    /// Session default or explicit repository may not be the intended repo.
    WrongRepositoryPossible,
    /// Requested path class is not covered by the index.
    PathClassNotIndexed,
    /// Filters (path_regex/glob/path_class/exclusions) eliminated all candidates.
    ScopeExcludedAllCandidates,
    /// Working tree may have changed since the last successful index.
    IndexStalePossible,
    /// Literal query contains regex metacharacters; retry as regex may help.
    QueryLooksLikeRegex,
    /// Requested tool is unavailable on this surface/profile/runtime.
    ToolUnavailable,
    /// Precise graph/SCIP data is not available for this navigation request.
    PreciseGraphUnavailable,
    /// No index coverage for the adopted repository or path set.
    NoIndexCoverage,
    /// The snapshot is not ready, so a zero cannot be treated as a complete indexed miss.
    IndexNotReady,
    /// Query simply did not match; no stronger diagnostic applies yet.
    QueryMiss,
}

/// One suggested follow-up tool invocation for recovery.
///
/// Optional fields are only set when relevant so compact payloads stay small.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Default)]
pub struct SuggestedNext {
    /// MCP tool name to call next (for example `search_text`, `workspace`).
    pub tool: String,
    /// Text or hybrid query payload when the next tool accepts `query`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub query: Option<String>,
    /// `search_text` / explore pattern mode (`literal` or `regex`) when applicable.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pattern_type: Option<String>,
    /// Repository-relative path regex scope.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path_regex: Option<String>,
    /// Repository-relative include glob.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub glob: Option<String>,
    /// Visibility of hidden paths for `search_text` and `list_files`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub include_hidden: Option<bool>,
    /// Path class filter (`runtime`, `project`, `support`) when applicable.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path_class: Option<String>,
    /// Symbol name for symbol/navigation tools.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub symbol: Option<String>,
    /// Explicit repository scope when wrong-repo recovery applies.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repository_id: Option<String>,
    /// Absolute or workspace path for `workspace` / `read_file` style next steps.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Result handle when re-binding reads after a handle failure.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result_handle: Option<String>,
    /// Human-readable why this step is the next action.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// Hybrid evidence used to choose identifiers for exact searches.
#[derive(Debug, Clone, Copy)]
pub struct HybridPivotMatchSource<'a> {
    pub path: &'a str,
    pub excerpt: &'a str,
    /// Boosts tokens from rows with strong lexical evidence.
    pub prefers_exact: bool,
}

impl SuggestedNext {
    /// Starts a legacy suggestion with no arguments.
    pub fn tool(tool: impl Into<String>) -> Self {
        Self {
            tool: tool.into(),
            ..Self::default()
        }
    }

    pub fn with_query(mut self, query: impl Into<String>) -> Self {
        self.query = Some(query.into());
        self
    }

    pub fn with_pattern_type(mut self, pattern_type: impl Into<String>) -> Self {
        self.pattern_type = Some(pattern_type.into());
        self
    }

    pub fn with_path_regex(mut self, path_regex: impl Into<String>) -> Self {
        self.path_regex = Some(path_regex.into());
        self
    }

    pub fn with_glob(mut self, glob: impl Into<String>) -> Self {
        self.glob = Some(glob.into());
        self
    }

    pub fn with_path_class(mut self, path_class: impl Into<String>) -> Self {
        self.path_class = Some(path_class.into());
        self
    }

    pub fn with_symbol(mut self, symbol: impl Into<String>) -> Self {
        self.symbol = Some(symbol.into());
        self
    }

    pub fn with_repository_id(mut self, repository_id: impl Into<String>) -> Self {
        self.repository_id = Some(repository_id.into());
        self
    }

    pub fn with_path(mut self, path: impl Into<String>) -> Self {
        self.path = Some(path.into());
        self
    }

    pub fn with_result_handle(mut self, result_handle: impl Into<String>) -> Self {
        self.result_handle = Some(result_handle.into());
        self
    }

    pub fn with_reason(mut self, reason: impl Into<String>) -> Self {
        self.reason = Some(reason.into());
        self
    }
}

/// Partial recovery inputs, never serialized as executable actions.
#[derive(Default)]
struct CanonicalActionDraft {
    tool: String,
    query: Option<String>,
    pattern_type: Option<String>,
    path_regex: Option<String>,
    glob: Option<String>,
    include_hidden: Option<bool>,
    path_class: Option<String>,
    symbol: Option<String>,
    repository_id: Option<String>,
    path: Option<String>,
    reason: Option<String>,
}

impl CanonicalActionDraft {
    fn with_query(mut self, query: impl Into<String>) -> Self {
        self.query = Some(query.into());
        self
    }

    fn with_pattern_type(mut self, pattern_type: impl Into<String>) -> Self {
        self.pattern_type = Some(pattern_type.into());
        self
    }

    fn with_path_regex(mut self, path_regex: impl Into<String>) -> Self {
        self.path_regex = Some(path_regex.into());
        self
    }

    fn with_path_class(mut self, path_class: impl Into<String>) -> Self {
        self.path_class = Some(path_class.into());
        self
    }

    fn with_symbol(mut self, symbol: impl Into<String>) -> Self {
        self.symbol = Some(symbol.into());
        self
    }

    fn with_path(mut self, path: impl Into<String>) -> Self {
        self.path = Some(path.into());
        self
    }

    fn with_reason(mut self, reason: impl Into<String>) -> Self {
        self.reason = Some(reason.into());
        self
    }
}

impl From<SuggestedNext> for CanonicalActionDraft {
    fn from(suggestion: SuggestedNext) -> Self {
        Self {
            tool: suggestion.tool,
            query: suggestion.query,
            pattern_type: suggestion.pattern_type,
            path_regex: suggestion.path_regex,
            glob: suggestion.glob,
            include_hidden: suggestion.include_hidden,
            path_class: suggestion.path_class,
            symbol: suggestion.symbol,
            repository_id: suggestion.repository_id,
            path: suggestion.path,
            reason: suggestion.reason,
        }
    }
}

fn legacy_suggestion(tool: impl Into<String>) -> CanonicalActionDraft {
    CanonicalActionDraft {
        tool: tool.into(),
        ..CanonicalActionDraft::default()
    }
}

/// Applied search/navigation scope echo for zero-hit diagnostics.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Default)]
pub struct ZeroHitScope {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path_regex: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub glob: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub include_hidden: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path_class: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repository_id: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub excluded_by_policy: Vec<String>,
}

impl ZeroHitScope {
    /// True when no scope fields would serialize.
    pub fn is_empty(&self) -> bool {
        self.path_regex.is_none()
            && self.glob.is_none()
            && self.include_hidden.is_none()
            && self.path_class.is_none()
            && self.repository_id.is_none()
            && self.excluded_by_policy.is_empty()
    }

    pub(crate) fn for_search_text(params: &SearchTextParams) -> Option<Self> {
        let mut scope = Self {
            include_hidden: params.include_hidden,
            ..Self::default()
        };
        if let Some(path_regex) = &params.path_regex {
            scope = scope.with_path_regex(path_regex);
        }
        if let Some(glob) = &params.glob {
            scope = scope.with_glob(glob);
        }
        if let Some(repository_id) = &params.repository_id {
            scope = scope.with_repository_id(repository_id);
        }
        (!scope.is_empty()).then_some(scope)
    }

    /// Ignores an empty filter rather than replacing an existing scope.
    pub fn with_path_regex(mut self, path_regex: impl Into<String>) -> Self {
        let value = path_regex.into();
        if !value.is_empty() {
            self.path_regex = Some(value);
        }
        self
    }

    /// Ignores an empty glob.
    pub fn with_glob(mut self, glob: impl Into<String>) -> Self {
        let value = glob.into();
        if !value.is_empty() {
            self.glob = Some(value);
        }
        self
    }

    /// Ignores an empty path class.
    pub fn with_path_class(mut self, path_class: impl Into<String>) -> Self {
        let value = path_class.into();
        if !value.is_empty() {
            self.path_class = Some(value);
        }
        self
    }

    /// Ignores an empty repository ID.
    pub fn with_repository_id(mut self, repository_id: impl Into<String>) -> Self {
        let value = repository_id.into();
        if !value.is_empty() {
            self.repository_id = Some(value);
        }
        self
    }

    /// Replaces the policy exclusions, dropping empty entries.
    pub fn with_excluded_by_policy(mut self, excluded: impl IntoIterator<Item = String>) -> Self {
        self.excluded_by_policy = excluded.into_iter().filter(|v| !v.is_empty()).collect();
        self
    }
}

/// Index freshness block for zero-hit diagnostics.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Default)]
pub struct ZeroHitIndex {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub index_state: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_index_success_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub working_tree_dirty: Option<bool>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub changed_paths_since_snapshot: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stale_warning: Option<String>,
    /// Authoritative workspace freshness projected from the same captured server state.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub freshness: Option<WorkspaceFreshnessSummary>,
}

impl ZeroHitIndex {
    /// True when no index fields would serialize.
    pub fn is_empty(&self) -> bool {
        self.index_state.is_none()
            && self.last_index_success_at.is_none()
            && self.working_tree_dirty.is_none()
            && self.changed_paths_since_snapshot.is_empty()
            && self.stale_warning.is_none()
            && self.freshness.is_none()
    }
}

/// Optional scope + index diagnostics bundled for zero-hit responses.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Default)]
pub struct ZeroHitDiagnostics {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scope: Option<ZeroHitScope>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub index: Option<ZeroHitIndex>,
}

impl ZeroHitDiagnostics {
    /// True when both scope and index blocks would omit every serializable field.
    pub fn is_empty(&self) -> bool {
        self.scope.as_ref().is_none_or(ZeroHitScope::is_empty)
            && self.index.as_ref().is_none_or(ZeroHitIndex::is_empty)
    }
}

/// Tool-specific evidence for classifying an empty result.
#[derive(Debug, Clone, Default)]
pub struct ZeroHitInput<'a> {
    pub tool: &'a str,
    /// Original search query or navigation symbol.
    pub query: Option<&'a str>,
    /// The requested pattern mode; absent means literal.
    pub pattern_type_is_literal: Option<bool>,
    pub scope: Option<ZeroHitScope>,
    pub index: Option<ZeroHitIndex>,
    /// A tool's diagnosis takes precedence over workspace freshness.
    pub reason_override: Option<ZeroHitReason>,
}

const PRECISE_DATA_MESSAGE: &str = "Frigg is still writing the precise navigation data for this code. This answer is heuristic and \
     can lack results, also when it is empty.";
/// Retry guidance while precise navigation data is being written.
pub(crate) const PRECISE_DATA_HINT: &str =
    "Repeat the same call in a moment. It will be precise then and can find more.";
const INDEX_MESSAGE: &str = "Frigg is still writing the index of this repository. This answer can lack results, also when \
     it is empty.";
/// Retry guidance while the symbol index is being written.
pub(crate) const INDEX_HINT: &str = "Repeat the same call in a moment. It can find more then. `search_text` already searches all files.";
const NOT_INDEXED_MESSAGE: &str =
    "This repository has no index. This answer can lack results, also when it is empty.";

/// Embeddable recovery grammar for empty/failed search, nav, and read paths. Flatten onto responses; all fields optional.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, Default)]
pub struct RecoveryFields {
    /// Stable machine code (SCREAMING_SNAKE), for example `ZERO_HIT_SCOPE_TOO_TIGHT`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_code: Option<String>,
    /// Short human summary of what happened.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// How to correct the request or re-plan without leaving Frigg.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub correction_hint: Option<String>,
    /// Related MCP tools agents should consider next.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub related_tools: Vec<String>,
    /// Canonical executable follow-up actions. These are authoritative when present.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub next_actions: Vec<NextAction>,
    /// Deprecated lossy compatibility projection of [`Self::next_actions`]. New producers must
    /// use [`Self::set_next_actions`] rather than authoring rows independently.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub suggested_next: Vec<SuggestedNext>,
    /// Structured zero-hit reason when the result set is empty.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub zero_hit_reason: Option<ZeroHitReason>,
    /// Echo of applied scope filters for zero-hit trust.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scope: Option<ZeroHitScope>,
    /// Index freshness block for zero-hit trust.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub index: Option<ZeroHitIndex>,
}

impl RecoveryFields {
    /// True when no recovery fields would serialize.
    pub fn is_empty(&self) -> bool {
        self.error_code.is_none()
            && self.message.is_none()
            && self.correction_hint.is_none()
            && self.related_tools.is_empty()
            && self.next_actions.is_empty()
            && self.suggested_next.is_empty()
            && self.zero_hit_reason.is_none()
            && self.scope.as_ref().is_none_or(ZeroHitScope::is_empty)
            && self.index.as_ref().is_none_or(ZeroHitIndex::is_empty)
    }

    /// Warns that precise data is pending. Only empty results get a zero-hit reason.
    pub fn announce_precise_data(&mut self, is_empty: bool) {
        if is_empty {
            self.error_code = Some("PRECISE_GRAPH_UNAVAILABLE".to_owned());
            self.zero_hit_reason = Some(ZeroHitReason::PreciseGraphUnavailable);
        }
        self.message = Some(PRECISE_DATA_MESSAGE.to_owned());
        self.correction_hint = Some(PRECISE_DATA_HINT.to_owned());
    }

    pub fn announces_precise_data(&self) -> bool {
        self.message.as_deref() == Some(PRECISE_DATA_MESSAGE)
    }

    /// Warns about partial symbol coverage without treating nonempty results as misses.
    pub fn announce_index(&mut self, is_empty: bool) {
        if is_empty {
            self.error_code = Some("INDEX_NOT_READY".to_owned());
            self.zero_hit_reason = Some(ZeroHitReason::IndexNotReady);
        }
        self.message = Some(INDEX_MESSAGE.to_owned());
        self.correction_hint = Some(INDEX_HINT.to_owned());
    }

    pub fn announces_index(&self) -> bool {
        self.message.as_deref() == Some(INDEX_MESSAGE)
    }

    /// Replaces generic workspace actions with a request to index the unindexed root.
    pub fn announce_missing_index(&mut self, root: &str, is_empty: bool) {
        if is_empty {
            self.error_code = Some("INDEX_NOT_READY".to_owned());
            self.zero_hit_reason = Some(ZeroHitReason::IndexNotReady);
        }
        self.message = Some(NOT_INDEXED_MESSAGE.to_owned());
        self.correction_hint = Some(format!(
            "Call `workspace` with path {root:?} to index it, then repeat the same call. \
             `search_text` already searches all files."
        ));
        let mut actions = std::mem::take(&mut self.next_actions);
        actions.retain(|action| !matches!(action.target, NextActionTarget::Workspace(_)));
        actions.push(canonical_next_action(
            "index-repository",
            NextActionRole::Diagnose,
            0,
            NextActionTarget::Workspace(WorkspaceParams {
                path: Some(root.to_owned()),
                ..WorkspaceParams::default()
            }),
            "index the repository, then repeat the same call",
        ));
        self.set_next_actions(actions);
    }

    pub fn announces_missing_index(&self) -> bool {
        self.message.as_deref() == Some(NOT_INDEXED_MESSAGE)
    }

    /// Normalizes canonical actions and regenerates the deprecated compatibility projection.
    pub fn set_next_actions(&mut self, actions: impl IntoIterator<Item = NextAction>) {
        self.next_actions = super::normalize_next_actions(actions);
        self.suggested_next = self
            .next_actions
            .iter()
            .map(NextAction::to_legacy_suggestion)
            .collect();
    }

    /// Builder form of [`Self::set_next_actions`].
    pub fn with_next_actions(mut self, actions: impl IntoIterator<Item = NextAction>) -> Self {
        self.set_next_actions(actions);
        self
    }

    /// Attaches scope and index diagnostics without replacing the diagnosis.
    pub fn with_diagnostics(self, diagnostics: ZeroHitDiagnostics) -> Self {
        self.attach_scope_index(diagnostics.scope, diagnostics.index)
    }

    pub(crate) fn for_text_miss(params: &SearchTextParams, index: Option<ZeroHitIndex>) -> Self {
        let mut recovery = Self::for_zero_hit(ZeroHitInput {
            tool: "search_text",
            query: Some(&params.query),
            pattern_type_is_literal: Some(params.pattern_type != Some(SearchPatternType::Regex)),
            scope: ZeroHitScope::for_search_text(params),
            index,
            reason_override: None,
        });
        if recovery.zero_hit_reason == Some(ZeroHitReason::IndexedSearchComplete)
            && let Some(glob) = &params.glob
        {
            if params.include_hidden.is_none()
                && glob
                    .trim()
                    .split('/')
                    .any(|part| part.starts_with('.') && !matches!(part, "." | ".."))
            {
                for action in &mut recovery.next_actions {
                    action.order += 1;
                }
                recovery.next_actions.push(canonical_next_action(
                    "include-hidden",
                    NextActionRole::Retry,
                    0,
                    NextActionTarget::SearchText(SearchTextParams {
                        include_hidden: Some(true),
                        continuation: None,
                        ..params.clone()
                    }),
                    "check hidden paths matching the same glob",
                ));
                recovery.correction_hint = Some(
                    "The glob names a hidden path. Try include_hidden=true before removing filters.".to_owned(),
                );
            } else {
                recovery = recovery.with_non_recursive_glob_hint(&params.query, glob);
            }
        }
        // Widen the scope without changing the expression. A literal-to-regex hint sets its own mode.
        let mut actions = std::mem::take(&mut recovery.next_actions);
        for action in &mut actions {
            if let NextActionTarget::SearchText(retry) = &mut action.target
                && retry.query == params.query
            {
                retry.pattern_type = retry
                    .pattern_type
                    .take()
                    .or_else(|| params.pattern_type.clone());
                retry.case_sensitive = params.case_sensitive;
                retry.ignore_case = params.ignore_case;
                retry.word = params.word;
                retry.repository_id.clone_from(&params.repository_id);
            }
        }
        recovery.with_next_actions(actions)
    }

    /// Widen a single directory wildcard. Basenames already match at every depth.
    pub fn with_non_recursive_glob_hint(mut self, query: &str, glob: &str) -> Self {
        let glob = glob.trim();
        let Some(stripped) = glob.strip_prefix("*/") else {
            return self;
        };
        let recursive = format!("**/{stripped}");
        let mut actions = std::mem::take(&mut self.next_actions);
        actions.insert(
            0,
            NextAction {
                id: NextActionId("recovery-recursive-glob".to_owned()),
                role: NextActionRole::Retry,
                order: 0,
                dependencies: Vec::new(),
                target: NextActionTarget::SearchText(SearchTextParams {
                    query: query.to_owned(),
                    glob: Some(recursive.clone()),
                    repository_id: self
                        .scope
                        .as_ref()
                        .and_then(|scope| scope.repository_id.clone()),
                    include_hidden: self.scope.as_ref().and_then(|scope| scope.include_hidden),
                    ..SearchTextParams::default()
                }),
                reason: "non-recursive glob zero; retry with recursive ** form".to_owned(),
            },
        );
        for (order, action) in actions.iter_mut().enumerate() {
            action.order = order as u16;
            action.dependencies.clear();
        }
        self.set_next_actions(actions);
        if self
            .correction_hint
            .as_ref()
            .is_none_or(|hint| !hint.contains("**"))
        {
            self.correction_hint = Some(format!(
                "To search deeper directories, retry with glob={recursive:?}."
            ));
        }
        self
    }

    fn attach_scope_index(
        mut self,
        scope: Option<ZeroHitScope>,
        index: Option<ZeroHitIndex>,
    ) -> Self {
        if let Some(scope) = scope.filter(|scope| !scope.is_empty()) {
            // Retries may widen the path, but inspection must show the original file set.
            let scoped_miss = matches!(
                self.zero_hit_reason,
                Some(
                    ZeroHitReason::ScopeExcludedAllCandidates
                        | ZeroHitReason::IndexedSearchComplete
                )
            );
            if scope.include_hidden.is_some() || scoped_miss {
                let mut actions = std::mem::take(&mut self.next_actions);
                for action in &mut actions {
                    match &mut action.target {
                        NextActionTarget::SearchText(params) => {
                            params.include_hidden = scope.include_hidden;
                            if scoped_miss {
                                params.repository_id.clone_from(&scope.repository_id);
                            }
                        }
                        NextActionTarget::ListFiles(params) => {
                            params.include_hidden = scope.include_hidden;
                            if scoped_miss {
                                params.repository_id.clone_from(&scope.repository_id);
                                params.path_regex.clone_from(&scope.path_regex);
                                params.glob.clone_from(&scope.glob);
                                params.path_class = legacy_path_class(scope.path_class.as_deref());
                            }
                        }
                        _ => {}
                    }
                }
                self.set_next_actions(actions);
            }
            self.scope = Some(scope);
        }
        if let Some(index) = index.filter(|index| !index.is_empty()) {
            self.index = Some(index);
        }
        self
    }

    /// Detects regex-like syntax in a literal query without validating it as a regex.
    pub fn query_looks_like_regex(query: &str) -> bool {
        let q = query.trim();
        if q.is_empty() {
            return false;
        }
        if q.contains('|') {
            return true;
        }
        if q.contains(".*") || q.contains(".+") {
            return true;
        }
        if q.contains('^') || q.contains('$') {
            return true;
        }
        if let Some(open) = q.find('[')
            && let Some(close_rel) = q[open + 1..].find(']')
            && close_rel > 0
        {
            return true;
        }
        false
    }

    /// Diagnoses a text miss using the requested pattern mode, before any rewrite for
    /// `ignore_case` or `word`.
    pub fn for_search_text_zero_hit(query: &str, pattern_type_is_literal: bool) -> Self {
        Self::for_zero_hit(ZeroHitInput {
            tool: "search_text",
            query: Some(query),
            pattern_type_is_literal: Some(pattern_type_is_literal),
            scope: None,
            index: None,
            reason_override: None,
        })
    }

    /// Classifies an empty result and retains nonempty scope and index diagnostics.
    pub fn for_zero_hit(input: ZeroHitInput<'_>) -> Self {
        let query = input.query.filter(|value| !value.trim().is_empty());
        let scope = input.scope.filter(|scope| !scope.is_empty());
        let index = input.index.filter(|index| !index.is_empty());
        let tool = if input.tool.trim().is_empty() {
            "search_text"
        } else {
            input.tool.trim()
        };

        // A workspace refresh must not mask a tool-specific failure such as missing SCIP data.
        if let Some(reason) = input.reason_override {
            return Self::for_zero_hit_reason(tool, query, reason, scope, index);
        }

        if let Some(freshness) = index.as_ref().and_then(|index| index.freshness.as_ref()) {
            match freshness.post_edit.strategy {
                WorkspacePostEditStrategy::AdoptRepo => {
                    return Self::detached_session().attach_scope_index(scope, index);
                }
                WorkspacePostEditStrategy::FriggUnavailable => {
                    return Self::frigg_unavailable(tool).attach_scope_index(scope, index);
                }
                WorkspacePostEditStrategy::WaitForRefresh
                | WorkspacePostEditStrategy::UseLiveDiskForTouchedFiles
                    if freshness.dirty_scope != WorkspaceDirtyScope::Clean =>
                {
                    return Self::stale_dirty_paths(&freshness.changed_paths_since_snapshot)
                        .attach_scope_index(scope, index);
                }
                // A missing index alone does not invalidate live file searches. Index-dependent
                // tools report that gap through `announce_missing_index`.
                WorkspacePostEditStrategy::RunCliIndex
                | WorkspacePostEditStrategy::UseSnapshot
                | WorkspacePostEditStrategy::WaitForRefresh
                | WorkspacePostEditStrategy::UseLiveDiskForTouchedFiles => {}
            }
        }

        let pattern_type_is_literal = input.pattern_type_is_literal.unwrap_or(true);
        if matches!(tool, "search_text" | "search_hybrid" | "explore")
            && pattern_type_is_literal
            && query.is_some_and(Self::query_looks_like_regex)
        {
            return Self::literal_looks_like_regex(query.unwrap_or(""))
                .attach_scope_index(scope, index);
        }

        let index_stale = index.as_ref().is_some_and(|index| {
            index.working_tree_dirty == Some(true)
                || index.stale_warning.is_some()
                || !index.changed_paths_since_snapshot.is_empty()
        });
        if index_stale {
            let changed = index
                .as_ref()
                .map(|index| index.changed_paths_since_snapshot.as_slice())
                .unwrap_or(&[]);
            return Self::stale_dirty_paths(changed).attach_scope_index(scope, index);
        }

        // A filter alone doesn't establish that any hits exist outside it.
        if tool == "search_text"
            && let Some(filters) = &scope
            && (filters.path_regex.is_some()
                || filters.glob.is_some()
                || filters.path_class.is_some())
        {
            return Self::scoped_zero(
                query.unwrap_or(""),
                filters.path_regex.as_deref(),
                filters.path_class.as_deref(),
            )
            .attach_scope_index(scope, index);
        }

        Self::indexed_search_complete(tool, query).attach_scope_index(scope, index)
    }

    fn for_zero_hit_reason(
        tool: &str,
        query: Option<&str>,
        reason: ZeroHitReason,
        scope: Option<ZeroHitScope>,
        index: Option<ZeroHitIndex>,
    ) -> Self {
        let recovery = match reason {
            ZeroHitReason::QueryLooksLikeRegex => {
                Self::literal_looks_like_regex(query.unwrap_or(""))
            }
            ZeroHitReason::ScopeExcludedAllCandidates => {
                let path_regex = scope.as_ref().and_then(|scope| scope.path_regex.as_deref());
                let path_class = scope.as_ref().and_then(|scope| scope.path_class.as_deref());
                Self::scoped_miss(query.unwrap_or(""), path_regex, path_class)
            }
            ZeroHitReason::IndexStalePossible => {
                let changed = index
                    .as_ref()
                    .map(|index| index.changed_paths_since_snapshot.as_slice())
                    .unwrap_or(&[]);
                Self::stale_dirty_paths(changed)
            }
            ZeroHitReason::WrongRepositoryPossible => Self::wrong_repo_possible(None),
            ZeroHitReason::NoIndexCoverage => Self::detached_session(),
            ZeroHitReason::IndexNotReady => Self::index_not_ready(),
            ZeroHitReason::ToolUnavailable => Self::tool_unavailable(tool),
            ZeroHitReason::PreciseGraphUnavailable => Self::precise_graph_unavailable(tool, query),
            ZeroHitReason::PathClassNotIndexed => {
                Self::path_class_not_indexed(query, scope.as_ref())
            }
            ZeroHitReason::QueryMiss => Self::query_miss(tool, query),
            ZeroHitReason::IndexedSearchComplete => Self::indexed_search_complete(tool, query),
        };
        recovery.attach_scope_index(scope, index)
    }

    /// Indexed search completed with zero matches inside the applied scope.
    pub fn indexed_search_complete(tool: &str, query: Option<&str>) -> Self {
        let tool = tool.trim();
        let query_label = query.unwrap_or("<empty>");
        let navigation = matches!(
            tool,
            "find_references"
                | "go_to_definition"
                | "find_declarations"
                | "find_implementations"
                | "incoming_calls"
                | "outgoing_calls"
                | "impact_bundle"
        );
        let mut suggested_next = vec![
            legacy_suggestion("workspace")
                .with_reason("confirm repository adoption and index freshness"),
        ];
        if let Some(query) = query {
            if tool == "search_symbol" {
                suggested_next.push(
                    legacy_suggestion("search_text")
                        .with_query(query)
                        .with_reason("textual fallback after symbol zero"),
                );
            } else if tool == "search_hybrid" {
                suggested_next.push(
                    legacy_suggestion("search_symbol")
                        .with_query(query)
                        .with_reason("exact symbol pivot after hybrid zero"),
                );
                suggested_next.push(
                    legacy_suggestion("search_text")
                        .with_query(query)
                        .with_reason("exact text pivot after hybrid zero"),
                );
            } else if navigation {
                suggested_next.insert(
                    0,
                    legacy_suggestion("search_text")
                        .with_query(query)
                        .with_reason(
                            "check for indirect uses such as names in attributes or templates",
                        ),
                );
                suggested_next.push(
                    legacy_suggestion("search_symbol")
                        .with_symbol(query)
                        .with_reason("resolve symbol before navigation retry"),
                );
            } else {
                suggested_next.push(
                    legacy_suggestion("search_text")
                        .with_query(query)
                        .with_path_regex("^src/")
                        .with_reason("retry with an explicit runtime path_regex"),
                );
                suggested_next.push(
                    legacy_suggestion("search_symbol")
                        .with_query(query)
                        .with_reason("try symbol search if the query is a known name"),
                );
            }
        } else {
            suggested_next.push(
                legacy_suggestion(tool).with_reason("retry with a more specific query or symbol"),
            );
        }
        Self {
            error_code: Some("ZERO_HIT".to_owned()),
            message: Some(format!(
                "Indexed search via {tool} returned no matches for {query_label:?}."
            )),
            correction_hint: Some(if tool == "search_symbol" {
                "Check workspace and index freshness, or try search_text for textual matches.".to_owned()
            } else if navigation {
                "No indexed links matched. Before renaming or deleting, use search_text to check for indirect uses in strings, attributes or templates.".to_owned()
            } else {
                "Trust this zero when scope and index look right; broaden path_regex/path_class, check workspace, or pivot tools before shell grep."
                    .to_owned()
            }),
            related_tools: vec![
                tool.to_owned(),
                "workspace".to_owned(),
                "search_text".to_owned(),
                "search_symbol".to_owned(),
            ],
            zero_hit_reason: Some(ZeroHitReason::IndexedSearchComplete),
            scope: None,
            index: None,
            ..Self::default()
        }
        .with_next_actions(legacy_actions(suggested_next))
    }

    /// Generic query miss when a stronger diagnostic does not apply.
    pub fn query_miss(tool: &str, query: Option<&str>) -> Self {
        let tool = tool.trim();
        let query_label = query.unwrap_or("<empty>");
        let mut suggested_next = vec![
            legacy_suggestion("workspace")
                .with_reason("confirm repository and freshness if the miss is surprising"),
        ];
        if let Some(query) = query {
            suggested_next.push(
                legacy_suggestion("search_text")
                    .with_query(query)
                    .with_reason("retry or rephrase as exact text"),
            );
        }
        Self {
            error_code: Some("QUERY_MISS".to_owned()),
            message: Some(format!(
                "No matches for {query_label:?} via {tool}."
            )),
            correction_hint: Some(
                "Rephrase the query, drop tight filters, or call workspace if adoption may be wrong."
                    .to_owned(),
            ),
            related_tools: vec![tool.to_owned(), "workspace".to_owned(), "search_text".to_owned()],
            zero_hit_reason: Some(ZeroHitReason::QueryMiss),
            scope: None,
            index: None,
            ..Self::default()
        }
        .with_next_actions(legacy_actions(suggested_next))
    }

    /// Precise graph / SCIP data is unavailable for navigation.
    pub fn precise_graph_unavailable(tool: &str, query: Option<&str>) -> Self {
        let tool = tool.trim();
        let mut suggested_next = vec![
            legacy_suggestion("search_symbol")
                .with_reason("heuristic symbol search when precise graph is absent"),
            legacy_suggestion("search_text")
                .with_reason("textual fallback when precise navigation is unavailable"),
            legacy_suggestion("workspace")
                .with_reason("check precise generation / index readiness"),
        ];
        if let Some(query) = query {
            suggested_next[0] = legacy_suggestion("search_symbol")
                .with_symbol(query)
                .with_reason("heuristic symbol search when precise graph is absent");
            suggested_next[1] = legacy_suggestion("search_text")
                .with_query(query)
                .with_reason("textual fallback when precise navigation is unavailable");
        }
        Self {
            error_code: Some("PRECISE_GRAPH_UNAVAILABLE".to_owned()),
            message: Some(format!(
                "{tool} has no precise graph/SCIP data for this request."
            )),
            correction_hint: Some(
                "Use search_symbol/search_text, or wait for precise generation via workspace when SCIP artifacts are expected."
                    .to_owned(),
            ),
            related_tools: vec![
                tool.to_owned(),
                "search_symbol".to_owned(),
                "search_text".to_owned(),
                "workspace".to_owned(),
            ],
            zero_hit_reason: Some(ZeroHitReason::PreciseGraphUnavailable),
            scope: None,
            index: None,
            ..Self::default()
        }
        .with_next_actions(legacy_actions(suggested_next))
    }

    /// Requested path class is not covered by the index.
    pub fn path_class_not_indexed(query: Option<&str>, scope: Option<&ZeroHitScope>) -> Self {
        let path_class = scope
            .and_then(|scope| scope.path_class.as_deref())
            .unwrap_or("requested");
        let mut suggested_next = vec![
            legacy_suggestion("search_text")
                .with_reason("search without path_class when class coverage is missing"),
            legacy_suggestion("list_files").with_reason("verify which path classes are present"),
        ];
        if let Some(query) = query {
            suggested_next[0] = legacy_suggestion("search_text")
                .with_query(query)
                .with_reason("search without path_class when class coverage is missing");
        }
        Self {
            error_code: Some("PATH_CLASS_NOT_INDEXED".to_owned()),
            message: Some(format!(
                "Path class {path_class:?} is not covered by the index for this request."
            )),
            correction_hint: Some(
                "Drop path_class, switch to project/support, or verify list_files under the intended roots."
                    .to_owned(),
            ),
            related_tools: vec![
                "search_symbol".to_owned(),
                "search_text".to_owned(),
                "list_files".to_owned(),
            ],
            zero_hit_reason: Some(ZeroHitReason::PathClassNotIndexed),
            scope: None,
            index: None,
            ..Self::default()
        }
        .with_next_actions(legacy_actions(suggested_next))
    }

    /// Literal query appears regex-shaped and returned zero hits.
    pub fn literal_looks_like_regex(query: &str) -> Self {
        let suggested_next = vec![
            legacy_suggestion("search_text")
                .with_query(query)
                .with_pattern_type("regex")
                .with_reason("literal query contains regex metacharacters"),
        ];
        Self {
            error_code: Some("QUERY_LOOKS_LIKE_REGEX".to_owned()),
            message: Some(format!(
                "No literal matches for query that looks like a regular expression: {query:?}."
            )),
            correction_hint: Some(
                "Retry search_text with pattern_type=regex (default is literal).".to_owned(),
            ),
            related_tools: vec!["search_text".to_owned()],
            zero_hit_reason: Some(ZeroHitReason::QueryLooksLikeRegex),
            scope: None,
            index: None,
            ..Self::default()
        }
        .with_next_actions(legacy_actions(suggested_next))
    }

    /// Runtime-scoped zero with a known name: broaden path_class or fall back to text.
    pub fn runtime_zero_name_known(name: &str) -> Self {
        let name = name.trim();
        let suggested_next = vec![
            legacy_suggestion("search_symbol")
                .with_symbol(name)
                .with_path_class("any")
                .with_reason("broaden path_class after runtime zero"),
            legacy_suggestion("search_text")
                .with_query(name)
                .with_reason("textual search when symbol class filter misses"),
        ];
        Self {
            error_code: Some("ZERO_HIT_RUNTIME_SCOPE".to_owned()),
            message: Some(format!("No runtime-class hits for known name {name:?}.")),
            correction_hint: Some(
                "Broaden path_class beyond runtime, or retry with search_text for textual hits."
                    .to_owned(),
            ),
            related_tools: vec![
                "search_symbol".to_owned(),
                "search_text".to_owned(),
                "list_files".to_owned(),
            ],
            zero_hit_reason: Some(ZeroHitReason::ScopeExcludedAllCandidates),
            scope: None,
            index: None,
            ..Self::default()
        }
        .with_next_actions(legacy_actions(suggested_next))
    }

    /// Wrong repository may explain an empty result.
    pub fn wrong_repo_possible(path_hint: Option<&str>) -> Self {
        let mut next = legacy_suggestion("workspace")
            .with_reason("confirm adoption and session default repository");
        if let Some(path) = path_hint.filter(|value| !value.trim().is_empty()) {
            next = next.with_path(path);
        }
        let suggested_next = vec![next];
        Self {
            error_code: Some("WRONG_REPOSITORY_POSSIBLE".to_owned()),
            message: Some(
                "No matches; the session default or repository_id may not be the intended repo."
                    .to_owned(),
            ),
            correction_hint: Some(
                "Call workspace(path=...) to adopt the correct repository, then retry with that repository_id."
                    .to_owned(),
            ),
            related_tools: vec!["workspace".to_owned(), "search_text".to_owned()],
            zero_hit_reason: Some(ZeroHitReason::WrongRepositoryPossible),
            scope: None,
            index: None,
            ..Self::default()
        }
        .with_next_actions(legacy_actions(suggested_next))
    }

    /// Dirty / stale index may explain a surprising zero.
    pub fn stale_dirty_paths(changed_paths: &[String]) -> Self {
        let summary = if changed_paths.is_empty() {
            "working tree may have changed since the last index".to_owned()
        } else {
            let preview = changed_paths
                .iter()
                .take(3)
                .cloned()
                .collect::<Vec<_>>()
                .join(", ");
            let extra = changed_paths.len().saturating_sub(3);
            if extra == 0 {
                format!("recently changed paths: {preview}")
            } else {
                format!("recently changed paths: {preview} (+{extra} more)")
            }
        };
        let mut suggested_next = vec![
            legacy_suggestion("workspace").with_reason("check dirty paths and index freshness"),
        ];
        if let Some(path) = changed_paths.first() {
            suggested_next.push(
                legacy_suggestion("read_file")
                    .with_path(path.clone())
                    .with_reason("live-disk read of a touched path only"),
            );
        }
        Self {
            error_code: Some("INDEX_STALE_POSSIBLE".to_owned()),
            message: Some(format!("No matches; index may be stale ({summary}).")),
            correction_hint: Some(
                "Use workspace for freshness; live-read only touched paths, not repo-wide shell grep."
                    .to_owned(),
            ),
            related_tools: vec![
                "workspace".to_owned(),
                "read_file".to_owned(),
                "search_text".to_owned(),
            ],
            zero_hit_reason: Some(ZeroHitReason::IndexStalePossible),
            scope: None,
            index: None,
            ..Self::default()
        }
        .with_next_actions(legacy_actions(suggested_next))
    }

    /// The index snapshot is absent or failed, so a zero cannot prove a complete miss.
    pub fn index_not_ready() -> Self {
        let suggested_next = vec![
            legacy_suggestion("workspace")
                .with_reason("index the repository by its path, or check its state"),
        ];
        Self {
            error_code: Some("INDEX_NOT_READY".to_owned()),
            message: Some(NOT_INDEXED_MESSAGE.to_owned()),
            correction_hint: Some(super::INDEX_REPAIR_HINT.to_owned()),
            related_tools: vec!["workspace".to_owned()],
            zero_hit_reason: Some(ZeroHitReason::IndexNotReady),
            scope: None,
            index: None,
            ..Self::default()
        }
        .with_next_actions(legacy_actions(suggested_next))
    }

    /// Frigg cannot serve a reliable recovery action while its runtime is unavailable.
    pub fn frigg_unavailable(tool_name: &str) -> Self {
        Self {
            error_code: Some("FRIGG_UNAVAILABLE".to_owned()),
            message: Some(format!(
                "Tool {tool_name:?} cannot classify this zero because Frigg is unavailable."
            )),
            correction_hint: Some(
                "Restore the Frigg runtime before retrying; no MCP recovery action is available."
                    .to_owned(),
            ),
            related_tools: Vec::new(),
            zero_hit_reason: Some(ZeroHitReason::ToolUnavailable),
            scope: None,
            index: None,
            ..Self::default()
        }
    }

    /// Suggests independent exact searches for up to six candidate queries.
    pub fn multi_hypothesis(probes: &[&str]) -> Self {
        let suggested_next = if probes.is_empty() {
            vec![
                legacy_suggestion("search_batch")
                    .with_reason("multi-hypothesis: batch probes when available"),
                legacy_suggestion("search_text")
                    .with_reason("interim: same-turn parallel search_text probes"),
            ]
        } else {
            probes
                .iter()
                .take(6)
                .map(|probe| {
                    legacy_suggestion("search_text")
                        .with_query(*probe)
                        .with_reason("parallel exact probe for multi-hypothesis task")
                })
                .collect()
        };
        Self {
            error_code: Some("MULTI_HYPOTHESIS".to_owned()),
            message: Some(
                "Several plausible probes fit this task better than a single wide search."
                    .to_owned(),
            ),
            correction_hint: Some(
                "Prefer search_batch when available; otherwise issue same-turn parallel search_text/search_symbol probes."
                    .to_owned(),
            ),
            related_tools: vec![
                "search_batch".to_owned(),
                "search_text".to_owned(),
                "search_symbol".to_owned(),
            ],
            zero_hit_reason: Some(ZeroHitReason::QueryMiss),
            scope: None,
            index: None,
            ..Self::default()
        }
        .with_next_actions(legacy_actions(suggested_next))
    }

    /// Uses the strongest probe diagnosis when every search in a batch misses.
    pub fn batch_all_zero(
        strongest_reason: Option<ZeroHitReason>,
        suggestions: Vec<SuggestedNext>,
    ) -> Self {
        let zero_hit_reason = strongest_reason.unwrap_or(ZeroHitReason::QueryMiss);
        let suggested_next = if suggestions.is_empty() {
            vec![
                legacy_suggestion("workspace")
                    .with_reason("confirm adoption, dirty paths, and index freshness"),
                legacy_suggestion("search_text").with_reason(
                    "retry one exact probe with broader scope after reading probe_summary",
                ),
            ]
        } else {
            suggestions
                .into_iter()
                .map(CanonicalActionDraft::from)
                .collect()
        };
        Self {
            error_code: Some("BATCH_ALL_ZERO".to_owned()),
            message: Some(
                "All search_batch probes returned zero hits; inspect probe_summary for per-probe diagnostics."
                    .to_owned(),
            ),
            correction_hint: Some(
                "Inspect probe_summary zero_hit_reason/scope; broaden filters, fix the query, or refresh the index. Do not re-issue the same multi-hypothesis batch unchanged."
                    .to_owned(),
            ),
            related_tools: vec![
                "search_text".to_owned(),
                "search_symbol".to_owned(),
                "workspace".to_owned(),
            ],
            zero_hit_reason: Some(zero_hit_reason),
            scope: None,
            index: None,
            ..Self::default()
        }
        .with_next_actions(legacy_actions(suggested_next))
    }

    /// Gives merged actions batch-local IDs and stages, discarding probe-local dependencies.
    pub fn batch_all_zero_actions(
        strongest_reason: Option<ZeroHitReason>,
        actions: impl IntoIterator<Item = NextAction>,
    ) -> Self {
        let mut recovery = Self::batch_all_zero(strongest_reason, Vec::new());
        let rebuilt = actions
            .into_iter()
            .enumerate()
            .map(|(index, mut action)| {
                action.id = NextActionId(format!("batch-zero:{index}"));
                action.order = index as u16;
                action.dependencies.clear();
                action
            })
            .collect::<Vec<_>>();
        if !rebuilt.is_empty() {
            recovery.set_next_actions(rebuilt);
        }
        recovery
    }

    /// Suggests checking references and callers of a resolved symbol.
    pub fn impact_after_symbol(symbol: &str) -> Self {
        let symbol = symbol.trim();
        let suggested_next = vec![
            legacy_suggestion("find_references")
                .with_symbol(symbol)
                .with_reason("usages for impact analysis"),
            legacy_suggestion("incoming_calls")
                .with_symbol(symbol)
                .with_reason("callers for blast radius"),
        ];
        Self {
            error_code: Some("IMPACT_AFTER_SYMBOL".to_owned()),
            message: Some(format!(
                "Symbol {symbol:?} is resolved; gather references and callers for impact."
            )),
            correction_hint: Some(
                "Run find_references and incoming_calls (or impact_bundle when available) before whole-repo text search."
                    .to_owned(),
            ),
            related_tools: vec![
                "find_references".to_owned(),
                "incoming_calls".to_owned(),
                "find_implementations".to_owned(),
                "impact_bundle".to_owned(),
            ],
            zero_hit_reason: None,
            scope: None,
            index: None,
            ..Self::default()
        }
        .with_next_actions(legacy_actions(suggested_next))
    }

    /// Suggests exact searches or a file read to verify ranked hybrid candidates.
    /// Only code-shaped identifiers qualify for symbol search.
    pub fn hybrid_discovery_exact_pivot(
        query: &str,
        pivot_path: Option<&str>,
        matches: &[HybridPivotMatchSource<'_>],
    ) -> Self {
        let query = query.trim();
        let tokens = hybrid_pivot_candidate_tokens(query, matches);
        let mut suggested_next = Vec::new();

        // A quoted key can look like a constant without naming a declaration.
        let symbol_candidate = |token: &&String| {
            is_shaped_code_identifier(token)
                && (query == *token
                    || matches.iter().take(HYBRID_PIVOT_TOP_MATCHES).any(|row| {
                        row.excerpt.match_indices(token.as_str()).any(|(start, _)| {
                            let before = row.excerpt[..start].chars().next_back();
                            let after = row.excerpt[start + token.len()..].chars().next();
                            let adjacent = |c: char| c.is_ascii_alphanumeric() || c == '_';
                            !before.is_some_and(adjacent)
                                && !after.is_some_and(adjacent)
                                && !(before == after && matches!(before, Some('\'' | '"' | '`')))
                        })
                    }))
        };
        if let Some(primary) = tokens.iter().find(symbol_candidate) {
            suggested_next.push(
                legacy_suggestion("search_symbol")
                    .with_query(primary.clone())
                    .with_reason("exact symbol pivot after hybrid discovery"),
            );
            let text_query = tokens
                .iter()
                .find(|token| *token != primary)
                .unwrap_or(primary);
            // A short query word can identify a file even when it is too weak for text search.
            if text_query == primary
                && query.contains(char::is_whitespace)
                && let Some(pivot) = pivot_path
                && let Some(other) = matches.iter().take(HYBRID_PIVOT_TOP_MATCHES).find(|row| {
                    row.path != pivot
                        && !crate::path_class::is_test_helper_path(row.path)
                        && path_file_stem(row.path).is_some_and(|stem| {
                            !is_reserved_pivot_keyword(stem)
                                && extract_code_like_tokens(query).any(|term| term == stem)
                        })
                })
            {
                suggested_next.push(
                    legacy_suggestion("read_file")
                        .with_path(other.path)
                        .with_reason("inspect another ranked file whose name matches a query term"),
                );
            } else {
                suggested_next.push(
                    legacy_suggestion("search_text")
                        .with_query(text_query.clone())
                        .with_reason("exact text pivot after hybrid discovery"),
                );
            }
        } else if let Some(primary) = tokens.first() {
            suggested_next.push(
                legacy_suggestion("search_text")
                    .with_query(primary.clone())
                    .with_reason("exact text pivot after hybrid discovery"),
            );
        }

        if let Some(path) = pivot_path.filter(|value| !value.trim().is_empty()) {
            suggested_next.push(
                legacy_suggestion("read_file")
                    .with_path(path)
                    .with_reason("inspect best hybrid pivot path after exact confirmation"),
            );
        }

        if suggested_next.is_empty() && !query.is_empty() {
            suggested_next.push(
                legacy_suggestion("search_text")
                    .with_query(query)
                    .with_reason("exact text pivot after hybrid discovery"),
            );
        }

        Self {
            error_code: Some("HYBRID_DISCOVERY_PIVOT".to_owned()),
            message: Some(
                "Hybrid ranked candidates; pivot to exact search_symbol or search_text before proof."
                    .to_owned(),
            ),
            correction_hint: Some(
                "Do not answer from hybrid rank-1 alone; run an exact pivot then read_match/read_file."
                    .to_owned(),
            ),
            related_tools: vec![
                "search_symbol".to_owned(),
                "search_text".to_owned(),
                "read_match".to_owned(),
            ],
            zero_hit_reason: None,
            scope: None,
            index: None,
            ..Self::default()
        }
        .with_next_actions(legacy_actions(suggested_next))
    }

    /// The search found candidates, all excluded by path filters.
    pub fn scoped_miss(query: &str, path_regex: Option<&str>, path_class: Option<&str>) -> Self {
        Self {
            error_code: Some("ZERO_HIT_SCOPE_TOO_TIGHT".to_owned()),
            zero_hit_reason: Some(ZeroHitReason::ScopeExcludedAllCandidates),
            ..Self::scoped_zero(query, path_regex, path_class)
        }
    }

    fn scoped_zero(query: &str, path_regex: Option<&str>, path_class: Option<&str>) -> Self {
        let mut scope_bits = Vec::new();
        if let Some(path_regex) = path_regex.filter(|value| !value.is_empty()) {
            scope_bits.push(format!("path_regex={path_regex:?}"));
        }
        if let Some(path_class) = path_class.filter(|value| !value.is_empty()) {
            scope_bits.push(format!("path_class={path_class}"));
        }
        let scope_desc = if scope_bits.is_empty() {
            "the applied scope".to_owned()
        } else {
            scope_bits.join(" and ")
        };
        let broader_path_regex = path_regex.and_then(broaden_path_regex_hint);
        let mut suggested_next = vec![
            legacy_suggestion("search_text")
                .with_query(query)
                .with_reason("check for matches outside the current scope"),
        ];
        if let Some(path_regex) = broader_path_regex {
            suggested_next.insert(
                0,
                legacy_suggestion("search_text")
                    .with_query(query)
                    .with_path_regex(path_regex)
                    .with_reason("broaden scope after scoped miss"),
            );
        }
        suggested_next.push(
            legacy_suggestion("list_files")
                .with_reason("verify the scoped path set still has files"),
        );
        Self {
            error_code: Some("ZERO_HIT".to_owned()),
            message: Some(format!("No matches under {scope_desc}.")),
            correction_hint: Some(
                "Use list_files to check the selected paths, or retry without path filters."
                    .to_owned(),
            ),
            related_tools: vec![
                "workspace".to_owned(),
                "search_text".to_owned(),
                "list_files".to_owned(),
            ],
            zero_hit_reason: Some(ZeroHitReason::IndexedSearchComplete),
            scope: None,
            index: None,
            ..Self::default()
        }
        .with_next_actions(legacy_actions(suggested_next))
    }

    /// No attached workspace / detached session.
    pub fn detached_session() -> Self {
        let suggested_next = vec![
            legacy_suggestion("workspace")
                .with_reason("attach or adopt a repository for this session"),
        ];
        Self {
            error_code: Some("DETACHED_SESSION".to_owned()),
            message: Some(
                "No repository is attached for this session; Frigg cannot search indexed source."
                    .to_owned(),
            ),
            correction_hint: Some(
                "Call workspace(path=<repo root>) to adopt a repository, then retry the original tool."
                    .to_owned(),
            ),
            related_tools: vec!["workspace".to_owned()],
            zero_hit_reason: Some(ZeroHitReason::NoIndexCoverage),
            scope: None,
            index: None,
            ..Self::default()
        }
        .with_next_actions(legacy_actions(suggested_next))
    }

    /// Tool missing from the live surface/profile.
    pub fn tool_unavailable(tool_name: &str) -> Self {
        let tool_name = tool_name.trim();
        let suggested_next = vec![
            legacy_suggestion("workspace")
                .with_reason("confirm runtime profile and available tools"),
            legacy_suggestion("search_text")
                .with_reason("core exact search remains available on default surfaces"),
        ];
        Self {
            error_code: Some("TOOL_UNAVAILABLE".to_owned()),
            message: Some(format!(
                "Tool {tool_name:?} is unavailable on the current Frigg tool surface."
            )),
            correction_hint: Some(
                "Verify tools/list for the live surface profile; use an available core/extended substitute or shell only when Frigg is the wrong tool."
                    .to_owned(),
            ),
            related_tools: vec!["workspace".to_owned(), "search_text".to_owned()],
            zero_hit_reason: Some(ZeroHitReason::ToolUnavailable),
            scope: None,
            index: None,
            ..Self::default()
        }
        .with_next_actions(legacy_actions(suggested_next))
    }

    /// Empty `go_to_definition({})` without a symbol or location anchor.
    pub fn empty_go_to_definition() -> Self {
        let mut recovery = Self {
            error_code: Some("EMPTY_GO_TO_DEFINITION".to_owned()),
            message: Some(
                "go_to_definition requires a symbol, or a path+line location with optional column."
                    .to_owned(),
            ),
            correction_hint: Some(
                "Pass symbol=<name>, or path+line (and column when known). Prefer symbol over path+line alone on dense lines."
                    .to_owned(),
            ),
            related_tools: vec![
                "go_to_definition".to_owned(),
                "search_symbol".to_owned(),
                "document_symbols".to_owned(),
            ],
            zero_hit_reason: Some(ZeroHitReason::QueryMiss),
            scope: None,
            index: None,
            ..Self::default()
        };
        // `workspace` needs no target, unlike a definition retry.
        recovery.set_next_actions([canonical_next_action(
            "definition-workspace",
            NextActionRole::Diagnose,
            0,
            NextActionTarget::Workspace(WorkspaceParams::default()),
            "inspect the active workspace before supplying an exact symbol or source location",
        )]);
        recovery
    }

    /// A local namesake cannot resolve an external declaration. Suggest a text search
    /// for possible uses only when the result is incomplete.
    pub fn outside_repository(name: &str, is_complete: bool) -> Self {
        let recovery = Self {
            error_code: Some("OUTSIDE_REPOSITORY".to_owned()),
            message: Some(format!(
                "Nothing in the repository declares this `{name}`. It comes from a dependency or the \
                 language, or exists only when the program runs."
            )),
            zero_hit_reason: Some(ZeroHitReason::QueryMiss),
            ..Self::default()
        };
        if is_complete {
            return Self {
                correction_hint: Some(
                    "Do not search the repository for its declaration: a symbol with the same name \
                     is another one."
                        .to_owned(),
                ),
                ..recovery
            };
        }
        Self {
            correction_hint: Some(
                "Frigg can list the uses of a name from outside only if it knows which package \
                 declares it. `search_text` finds where the repository writes this name, also where \
                 it means something else."
                    .to_owned(),
            ),
            related_tools: vec!["search_text".to_owned()],
            ..recovery
        }
        .with_next_actions(legacy_actions([legacy_suggestion("search_text")
            .with_query(name)
            .with_reason("find where the repository writes this name")]))
    }

    /// Falls back to text when neither the location nor symbol outlines resolve a name.
    pub fn unresolved_name(name: &str) -> Self {
        Self {
            error_code: Some("UNRESOLVED_NAME".to_owned()),
            message: Some(format!(
                "Frigg cannot tell what `{name}` means here, and no symbol in the outlines of the \
                 repository fits."
            )),
            correction_hint: Some(
                "`search_text` finds where the repository writes this name.".to_owned(),
            ),
            related_tools: vec!["search_text".to_owned()],
            zero_hit_reason: Some(ZeroHitReason::QueryMiss),
            ..Self::default()
        }
        .with_next_actions(legacy_actions([legacy_suggestion("search_text")
            .with_query(name)
            .with_reason("find where the repository writes this name")]))
    }

    /// When `Self` has no declaration of its own, a component type may still have one.
    pub(crate) fn undeclared_type(own_type: &UndeclaredType) -> Self {
        let mut recovery = Self {
            error_code: Some("UNRESOLVED_NAME".to_owned()),
            message: Some(format!(
                "`Self` stands for the type `{}` here, which has no declaration of its own.",
                own_type.text
            )),
            zero_hit_reason: Some(ZeroHitReason::QueryMiss),
            ..Self::default()
        };
        if let Some((name, question)) = &own_type.part {
            recovery.correction_hint = Some(format!(
                "`go_to_definition` finds the declaration of `{name}`, which is a part of this type."
            ));
            recovery.related_tools = vec!["go_to_definition".to_owned()];
            recovery.set_next_actions([canonical_next_action(
                "part-of-type-definition",
                NextActionRole::ResolveTarget,
                0,
                NextActionTarget::GoToDefinition(question.clone()),
                format!("find the declaration of `{name}`"),
            )]);
        }
        recovery
    }

    /// Retrying a bare name can loop or silently select a different declaration.
    pub fn disambiguation_required(candidates: &[crate::domain::model::SymbolMatch]) -> Self {
        let actions = candidates
            .iter()
            .take(8)
            .enumerate()
            .filter_map(|(i, row)| {
                let column = row.column?;
                Some(canonical_next_action(
                    format!("candidate-{}", i + 1),
                    NextActionRole::ResolveTarget,
                    0,
                    NextActionTarget::GoToDefinition(GoToDefinitionParams {
                        repository_id: Some(row.repository_id.clone()),
                        symbol: Some(row.symbol.clone()),
                        path: Some(row.path.clone()),
                        line: Some(row.line),
                        column: Some(column),
                        ..Default::default()
                    }),
                    format!(
                        "choose the {} at {}:{}:{column}",
                        row.kind, row.path, row.line
                    ),
                ))
            });
        Self {
            error_code: Some("DISAMBIGUATION_REQUIRED".to_owned()),
            message: Some(if candidates.len() == 1 {
                "Frigg found one possible declaration. Confirm it before continuing.".to_owned()
            } else {
                "Multiple declarations match. Choose one before continuing.".to_owned()
            }),
            correction_hint: Some(
                "Use the repository_id, path, line and column of one entry in target_selection.candidates. This is not a missing SCIP index."
                    .to_owned(),
            ),
            related_tools: vec!["go_to_definition".to_owned(), "search_symbol".to_owned()],
            zero_hit_reason: Some(ZeroHitReason::QueryMiss),
            ..Self::default()
        }
        .with_next_actions(actions)
    }

    /// Syntax inspection missing required line/column pair.
    pub fn missing_line_column_pair(tool_name: &str) -> Self {
        let tool_name = tool_name.trim();
        let suggested_next = vec![
            legacy_suggestion(tool_name).with_reason("retry with line and column pair"),
            legacy_suggestion("document_symbols")
                .with_reason("obtain a concrete line/column anchor first"),
        ];
        Self {
            error_code: Some("MISSING_LINE_COLUMN".to_owned()),
            message: Some(format!(
                "{tool_name} requires both line and column (use column=1 if unknown)."
            )),
            correction_hint: Some(
                "Provide line AND column together. When column is unknown, pass column=1 rather than omitting it."
                    .to_owned(),
            ),
            related_tools: vec![
                tool_name.to_owned(),
                "document_symbols".to_owned(),
                "read_file".to_owned(),
            ],
            zero_hit_reason: None,
            scope: None,
            index: None,
            ..Self::default()
        }
        .with_next_actions(legacy_actions(suggested_next))
    }

    /// Describes an expired result binding without guessing the original request.
    pub fn stale_handle(result_handle: Option<&str>, match_id: Option<&str>) -> Self {
        let handle = result_handle.unwrap_or("<missing>");
        let match_id = match_id.unwrap_or("<missing>");
        Self {
            error_code: Some("STALE_HANDLE".to_owned()),
            message: Some(format!(
                "Handle is no longer valid (result_handle={handle:?}, match_id={match_id:?})."
            )),
            correction_hint: Some(
                "Re-run the original search/navigation tool to obtain a fresh result_handle and match_id pair from the same call."
                    .to_owned(),
            ),
            related_tools: vec![
                "search_text".to_owned(),
                "search_symbol".to_owned(),
                "read_match".to_owned(),
            ],
            zero_hit_reason: None,
            scope: None,
            index: None,
            ..Self::default()
        }
    }

    /// Offers a retry only when `read_match` supplied the exact producer request.
    pub fn stale_read_match(
        result_handle: Option<&str>,
        match_id: Option<&str>,
        origin: Option<&NextActionOrigin>,
    ) -> Self {
        let mut recovery = Self::stale_handle(result_handle, match_id);
        if let Some(origin) = origin {
            recovery.set_next_actions([canonical_next_action(
                "retry-origin",
                NextActionRole::Retry,
                0,
                origin.0.as_next_action_target(),
                "re-run the exact producer request to obtain a fresh result_handle and match_id",
            )]);
        }
        recovery
    }

    /// A result handle remains valid, but its bound source revision can no longer be proved.
    pub fn stale_proof_anchor(
        origin_tool: &str,
        result_handle: &str,
        match_id: &str,
        repository_id: &str,
        path: &str,
    ) -> Self {
        let origin_tool = origin_tool.trim();
        let origin_tool = if origin_tool.is_empty() {
            "search_text"
        } else {
            origin_tool
        };
        let path = std::path::Path::new(path);
        let repository_path = if path.is_absolute()
            || path
                .components()
                .any(|component| matches!(component, std::path::Component::ParentDir))
        {
            "<repository-relative path unavailable>".to_owned()
        } else {
            path.display().to_string()
        };
        let mut related_tools = Vec::new();
        for tool in [origin_tool, "read_match", "read_file"] {
            if !related_tools.iter().any(|related| related == tool) {
                related_tools.push(tool.to_owned());
            }
        }
        Self {
            error_code: Some("STALE_PROOF_ANCHOR".to_owned()),
            message: Some(format!(
                "Source proof for {repository_id}:{repository_path} changed or can no longer be verified (result_handle={result_handle:?}, match_id={match_id:?})."
            )),
            correction_hint: Some(format!(
                "Re-run {origin_tool} to obtain a fresh result_handle and match_id pair. read_file can read current live content, but cannot refresh this historical proof."
            )),
            related_tools,
            zero_hit_reason: None,
            scope: None,
            index: None,
            ..Self::default()
        }
    }

    /// Only the original producer request can supply a retry for a stale proof.
    pub fn stale_proof_anchor_with_origin(
        origin_tool: &str,
        result_handle: &str,
        match_id: &str,
        repository_id: &str,
        path: &str,
        origin: Option<&NextActionOrigin>,
    ) -> Self {
        let mut recovery =
            Self::stale_proof_anchor(origin_tool, result_handle, match_id, repository_id, path);
        if let Some(origin) = origin {
            recovery.set_next_actions([canonical_next_action(
                "retry-origin",
                NextActionRole::Retry,
                0,
                origin.0.as_next_action_target(),
                "re-run the exact producer request to refresh its proof handle",
            )]);
        }
        recovery
    }

    /// The match ID does not belong to the supplied result handle.
    pub fn mixed_handle(result_handle: Option<&str>, match_id: Option<&str>) -> Self {
        let handle = result_handle.unwrap_or("<missing>");
        let match_id = match_id.unwrap_or("<missing>");
        Self {
            error_code: Some("MIXED_HANDLE".to_owned()),
            message: Some(format!(
                "match_id {match_id:?} does not belong to result_handle {handle:?}."
            )),
            correction_hint: Some(
                "match_id is valid only with the result_handle from the same tool call. Do not mix handles across searches."
                    .to_owned(),
            ),
            related_tools: vec!["read_match".to_owned(), "search_text".to_owned()],
            zero_hit_reason: None,
            scope: None,
            index: None,
            ..Self::default()
        }
    }

    /// Offers to replay the supplied origin, never the rejected handle and match ID.
    pub fn mixed_read_match(
        result_handle: Option<&str>,
        match_id: Option<&str>,
        origin: Option<&NextActionOrigin>,
    ) -> Self {
        let mut recovery = Self::mixed_handle(result_handle, match_id);
        if let Some(origin) = origin {
            recovery.set_next_actions([canonical_next_action(
                "retry-origin",
                NextActionRole::Retry,
                0,
                origin.0.as_next_action_target(),
                "re-run the exact producer request; do not reuse the mixed handle pair",
            )]);
        }
        recovery
    }
}

fn legacy_role(target: &NextActionTarget) -> NextActionRole {
    match target {
        NextActionTarget::SearchText(_) | NextActionTarget::SearchSymbol(_) => {
            NextActionRole::VerifyExact
        }
        NextActionTarget::ReadFile(_) | NextActionTarget::ListFiles(_) => NextActionRole::Inspect,
        NextActionTarget::FindReferences(_)
        | NextActionTarget::IncomingCalls(_)
        | NextActionTarget::GoToDefinition(_) => NextActionRole::ResolveTarget,
        NextActionTarget::Workspace(_) => NextActionRole::Diagnose,
        _ => NextActionRole::Retry,
    }
}

fn legacy_path_class(value: Option<&str>) -> Option<SearchSymbolPathClass> {
    match value {
        Some("runtime") => Some(SearchSymbolPathClass::Runtime),
        Some("project") => Some(SearchSymbolPathClass::Project),
        Some("support") => Some(SearchSymbolPathClass::Support),
        Some("any") => Some(SearchSymbolPathClass::Any),
        _ => None,
    }
}

fn non_empty(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

/// Omits drafts that cannot supply a supported tool's required arguments.
fn legacy_actions(suggestions: impl IntoIterator<Item = CanonicalActionDraft>) -> Vec<NextAction> {
    suggestions
        .into_iter()
        .enumerate()
        .filter_map(|(index, suggestion)| {
            let target = legacy_target(&suggestion)?;
            Some(NextAction {
                id: NextActionId(format!("recovery-{}", index + 1)),
                role: legacy_role(&target),
                order: index as u16,
                dependencies: Vec::new(),
                target,
                reason: suggestion
                    .reason
                    .unwrap_or_else(|| "follow-up recovery action".to_owned()),
            })
        })
        .collect()
}

fn legacy_target(suggestion: &CanonicalActionDraft) -> Option<NextActionTarget> {
    let repository_id = non_empty(suggestion.repository_id.as_deref());
    match suggestion.tool.as_str() {
        "workspace" => Some(NextActionTarget::Workspace(WorkspaceParams {
            path: non_empty(suggestion.path.as_deref()),
            repository_id,
            ..WorkspaceParams::default()
        })),
        "search_text" => Some(NextActionTarget::SearchText(SearchTextParams {
            query: suggestion.query.as_ref().filter(|q| !q.trim().is_empty())?.clone(),
            pattern_type: match suggestion.pattern_type.as_deref() {
                Some("literal") => Some(SearchPatternType::Literal),
                Some("regex") => Some(SearchPatternType::Regex),
                _ => None,
            },
            repository_id,
            path_regex: non_empty(suggestion.path_regex.as_deref()),
            glob: non_empty(suggestion.glob.as_deref()),
            include_hidden: suggestion.include_hidden,
            ..SearchTextParams::default()
        })),
        "search_symbol" => Some(NextActionTarget::SearchSymbol(SearchSymbolParams {
            query: non_empty(suggestion.symbol.as_deref())
                .or_else(|| non_empty(suggestion.query.as_deref()))?,
            repository_id,
            path_class: legacy_path_class(suggestion.path_class.as_deref()),
            path_regex: non_empty(suggestion.path_regex.as_deref()),
            ..SearchSymbolParams::default()
        })),
        "read_file" => Some(NextActionTarget::ReadFile(ReadFileParams {
            path: non_empty(suggestion.path.as_deref())?,
            repository_id,
            max_bytes: None,
            start_line: None,
            end_line: None,
            line_count: None,
            presentation_mode: None,
            include_context_efficiency: None,
        })),
        "list_files" => Some(NextActionTarget::ListFiles(ListFilesParams {
            repository_id,
            path_regex: non_empty(suggestion.path_regex.as_deref()),
            glob: non_empty(suggestion.glob.as_deref()),
            include_hidden: suggestion.include_hidden,
            path_class: legacy_path_class(suggestion.path_class.as_deref()),
            ..ListFilesParams::default()
        })),
        "find_references" => Some(NextActionTarget::FindReferences(FindReferencesParams {
            symbol: non_empty(suggestion.symbol.as_deref()),
            repository_id,
            ..FindReferencesParams::default()
        })).filter(|target| matches!(target, NextActionTarget::FindReferences(params) if params.symbol.is_some())),
        "incoming_calls" => Some(NextActionTarget::IncomingCalls(IncomingCallsParams {
            symbol: non_empty(suggestion.symbol.as_deref()),
            repository_id,
            ..IncomingCallsParams::default()
        })).filter(|target| matches!(target, NextActionTarget::IncomingCalls(params) if params.symbol.is_some())),
        "go_to_definition" => Some(NextActionTarget::GoToDefinition(GoToDefinitionParams {
            symbol: non_empty(suggestion.symbol.as_deref()),
            repository_id,
            ..GoToDefinitionParams::default()
        })).filter(|target| matches!(target, NextActionTarget::GoToDefinition(params) if params.symbol.is_some())),
        _ => None,
    }
}

/// Keeps just the first directory of an anchored path filter.
fn broaden_path_regex_hint(path_regex: &str) -> Option<String> {
    let trimmed = path_regex.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(stripped) = trimmed.strip_prefix('^')
        && let Some((head, tail)) = stripped.split_once('/')
        && !head.is_empty()
        && head != ".*"
        && !matches!(tail, "" | ".*" | ".*$")
    {
        return Some(format!("^{head}/"));
    }
    None
}

const HYBRID_PIVOT_MAX_TOKENS: usize = 2;
const HYBRID_PIVOT_TOP_MATCHES: usize = 3;

/// Ranks identifiers from the query and top matches. Case variants share the best score;
/// exact matches get a boost without widening the candidate window.
fn hybrid_pivot_candidate_tokens(
    query: &str,
    matches: &[HybridPivotMatchSource<'_>],
) -> Vec<String> {
    let mut best: std::collections::BTreeMap<String, (i32, String)> =
        std::collections::BTreeMap::new();

    let terms: std::collections::BTreeSet<_> = extract_code_like_tokens(query).collect();
    let mut push_token = |raw: &str, boost: i32| {
        let Some(token) = normalize_pivot_token(raw) else {
            return;
        };
        let in_query = terms.contains(token.as_str());
        // A capital at the start of a sentence is not evidence of a symbol.
        if !token.contains('_')
            && !token.bytes().skip(1).any(|b| b.is_ascii_uppercase())
            && token != query
            && !(in_query && is_weak_text_pivot_token(&token))
        {
            return;
        }
        let score = pivot_token_quality(&token) + boost + if in_query { 4 } else { 0 };
        let key = token.to_ascii_lowercase();
        best.entry(key)
            .and_modify(|(existing_score, existing_token)| {
                if score > *existing_score {
                    *existing_score = score;
                    *existing_token = token.clone();
                }
            })
            .or_insert((score, token));
    };

    // A filename is evidence for read_file, not for a token in the source.
    for matched in matches.iter().take(HYBRID_PIVOT_TOP_MATCHES) {
        let row_boost = if matched.prefers_exact { 2 } else { 0 };
        for token in extract_code_like_tokens(matched.excerpt) {
            push_token(token, row_boost + 1);
        }
    }

    if is_shaped_code_identifier(query.trim()) {
        push_token(query.trim(), 4);
    }

    let mut scored: Vec<(i32, String)> = best.into_values().collect();
    scored.sort_by(|left, right| right.0.cmp(&left.0).then_with(|| left.1.cmp(&right.1)));
    scored
        .into_iter()
        .take(HYBRID_PIVOT_MAX_TOKENS)
        .map(|(_, token)| token)
        .collect()
}

fn path_file_stem(path: &str) -> Option<&str> {
    let name = path.rsplit('/').next().unwrap_or(path);
    let stem = match name.rsplit_once('.') {
        Some((stem, _ext)) if !stem.is_empty() => stem,
        _ => name,
    };
    if stem.is_empty() { None } else { Some(stem) }
}

fn normalize_pivot_token(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_matches(|c: char| {
        matches!(
            c,
            '`' | '\'' | '"' | '(' | ')' | '[' | ']' | '{' | '}' | ',' | ';'
        )
    });
    if trimmed.is_empty() {
        return None;
    }
    let candidate = trimmed
        .rsplit("::")
        .next()
        .unwrap_or(trimmed)
        .rsplit('.')
        .next()
        .unwrap_or(trimmed)
        .trim()
        .trim_end_matches(':');
    if is_reserved_pivot_keyword(candidate) {
        return None;
    }
    if !is_shaped_code_identifier(candidate) && !is_weak_text_pivot_token(candidate) {
        return None;
    }
    Some(candidate.to_owned())
}

fn is_reserved_pivot_keyword(token: &str) -> bool {
    matches!(
        token,
        "async"
            | "await"
            | "crate"
            | "else"
            | "enum"
            | "false"
            | "fn"
            | "for"
            | "impl"
            | "let"
            | "loop"
            | "match"
            | "mod"
            | "mut"
            | "pub"
            | "ref"
            | "return"
            | "self"
            | "Self"
            | "struct"
            | "super"
            | "true"
            | "type"
            | "use"
            | "where"
            | "while"
            | "const"
            | "static"
            | "trait"
            | "unsafe"
            | "break"
            | "continue"
            | "if"
            | "in"
            | "as"
    )
}

fn pivot_token_quality(token: &str) -> i32 {
    let mut score = 0;
    if token.contains('_') {
        score += 4;
    }
    let has_lower = token.chars().any(|c| c.is_ascii_lowercase());
    let has_upper = token.chars().any(|c| c.is_ascii_uppercase());
    if has_lower && has_upper {
        score += 4;
    }
    if token.len() >= 10 {
        score += 2;
    } else if token.len() >= 6 {
        score += 1;
    }
    if is_shaped_code_identifier(token) {
        score += 2;
    } else if is_weak_text_pivot_token(token) {
        score += 0;
    }
    score
}

/// Requires mixed case or an underscore to distinguish symbols from prose.
fn is_shaped_code_identifier(raw: &str) -> bool {
    let trimmed = raw.trim();
    if !is_ascii_identifier(trimmed) {
        return false;
    }
    if trimmed.contains('_') {
        return true;
    }
    let has_lower = trimmed.chars().any(|c| c.is_ascii_lowercase());
    let has_upper = trimmed.chars().any(|c| c.is_ascii_uppercase());
    has_lower && has_upper
}

/// Longer plain words can seed text search but not symbol search.
fn is_weak_text_pivot_token(raw: &str) -> bool {
    let trimmed = raw.trim();
    if !is_ascii_identifier(trimmed) || is_shaped_code_identifier(trimmed) {
        return false;
    }
    if is_reserved_pivot_keyword(trimmed) {
        return false;
    }
    trimmed.len() >= 6
}

fn is_ascii_identifier(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.contains(char::is_whitespace) || trimmed.len() > 96 {
        return false;
    }
    let candidate = trimmed.rsplit("::").next().unwrap_or(trimmed);
    if candidate.is_empty() {
        return false;
    }
    let mut chars = candidate.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == '_') {
        return false;
    }
    candidate
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn extract_code_like_tokens(excerpt: &str) -> impl Iterator<Item = &str> {
    excerpt
        .split(|ch: char| !ch.is_ascii_alphanumeric() && !matches!(ch, '_' | ':'))
        .filter(|token| is_ascii_identifier(token) || token.contains("::"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::types::{
        WorkspaceContinuousFreshnessState, WorkspaceContinuousFreshnessSummary,
        WorkspacePostEditSummary, WorkspaceSnapshotFreshnessState, WorkspaceSnapshotSummary,
    };
    use serde_json::json;

    fn assert_recovery_actionable(recovery: &RecoveryFields) {
        assert!(
            recovery
                .message
                .as_ref()
                .is_some_and(|message| !message.trim().is_empty()),
            "message must be non-empty: {recovery:?}"
        );
        assert!(
            recovery
                .correction_hint
                .as_ref()
                .is_some_and(|hint| !hint.trim().is_empty()),
            "correction_hint must be non-empty: {recovery:?}"
        );
        assert!(
            !recovery.related_tools.is_empty(),
            "related_tools must be non-empty: {recovery:?}"
        );
        assert!(
            !recovery.suggested_next.is_empty(),
            "suggested_next must be non-empty: {recovery:?}"
        );
        for next in &recovery.suggested_next {
            assert!(
                !next.tool.trim().is_empty(),
                "suggested_next.tool must be non-empty: {recovery:?}"
            );
        }
        assert_eq!(
            recovery.suggested_next.len(),
            recovery.next_actions.len(),
            "legacy rows must be generated from canonical actions: {recovery:?}"
        );
        for action in &recovery.next_actions {
            assert!(
                !action.id.0.trim().is_empty(),
                "action ids are response-local"
            );
            assert!(
                !action.reason.trim().is_empty(),
                "action reasons are explicit"
            );
            match &action.target {
                NextActionTarget::SearchText(params) => assert!(!params.query.trim().is_empty()),
                NextActionTarget::SearchSymbol(params) => {
                    assert!(!params.query.trim().is_empty())
                }
                NextActionTarget::ReadFile(params) => assert!(!params.path.trim().is_empty()),
                NextActionTarget::FindReferences(params) => assert!(params.symbol.is_some()),
                NextActionTarget::IncomingCalls(params) => assert!(params.symbol.is_some()),
                NextActionTarget::GoToDefinition(params) => assert!(params.symbol.is_some()),
                _ => {}
            }
        }
    }

    fn assert_recovery_descriptive_only(recovery: &RecoveryFields) {
        assert!(
            recovery
                .message
                .as_ref()
                .is_some_and(|message| !message.trim().is_empty()),
            "message must be non-empty: {recovery:?}"
        );
        assert!(
            recovery
                .correction_hint
                .as_ref()
                .is_some_and(|hint| !hint.trim().is_empty()),
            "correction_hint must be non-empty: {recovery:?}"
        );
        assert!(
            recovery.next_actions.is_empty(),
            "unknown inputs must not guess an action"
        );
        assert!(
            recovery.suggested_next.is_empty(),
            "legacy projection follows canonical actions"
        );
    }

    #[test]
    fn recovery_query_looks_like_regex_detects_skill_traps() {
        assert!(RecoveryFields::query_looks_like_regex(r"foo|bar"));
        assert!(RecoveryFields::query_looks_like_regex(r"register.*tool"));
        assert!(RecoveryFields::query_looks_like_regex(r"^src/"));
        assert!(RecoveryFields::query_looks_like_regex(r"end$"));
        assert!(RecoveryFields::query_looks_like_regex(r"[A-Z]+Error"));
        assert!(!RecoveryFields::query_looks_like_regex("catalog_entries"));
        assert!(!RecoveryFields::query_looks_like_regex(""));
        assert!(!RecoveryFields::query_looks_like_regex("plain.text"));
    }

    #[test]
    fn recovery_literal_looks_like_regex_builder_is_actionable() {
        let recovery = RecoveryFields::literal_looks_like_regex(r"foo|bar");
        assert_recovery_actionable(&recovery);
        assert_eq!(
            recovery.error_code.as_deref(),
            Some("QUERY_LOOKS_LIKE_REGEX")
        );
        assert_eq!(
            recovery.zero_hit_reason,
            Some(ZeroHitReason::QueryLooksLikeRegex)
        );
        assert_eq!(
            recovery.suggested_next[0].pattern_type.as_deref(),
            Some("regex")
        );
        assert_eq!(recovery.suggested_next[0].query.as_deref(), Some("foo|bar"));
    }

    #[test]
    fn recovery_for_search_text_zero_hit_wires_regex_trap_only_for_literals() {
        let recovery = RecoveryFields::for_search_text_zero_hit(r"foo|bar", true);
        assert_recovery_actionable(&recovery);
        assert_eq!(
            recovery.error_code.as_deref(),
            Some("QUERY_LOOKS_LIKE_REGEX")
        );

        let explicit_regex = RecoveryFields::for_search_text_zero_hit(r"foo|bar", false);
        assert_recovery_actionable(&explicit_regex);
        assert_ne!(
            explicit_regex.error_code.as_deref(),
            Some("QUERY_LOOKS_LIKE_REGEX"),
            "explicit pattern_type=regex zero should not emit the literal-regex trap"
        );
        assert_eq!(
            explicit_regex.zero_hit_reason,
            Some(ZeroHitReason::IndexedSearchComplete)
        );

        let plain = RecoveryFields::for_search_text_zero_hit("catalog_entries", true);
        assert_recovery_actionable(&plain);
        assert_eq!(
            plain.zero_hit_reason,
            Some(ZeroHitReason::IndexedSearchComplete)
        );
    }

    #[test]
    fn recovery_for_zero_hit_includes_scope_echo_and_actionable_fields() {
        let recovery = RecoveryFields::for_zero_hit(ZeroHitInput {
            tool: "search_text",
            query: Some("catalog_entries"),
            pattern_type_is_literal: Some(true),
            scope: Some(
                ZeroHitScope::default()
                    .with_path_regex("^src/catalog/")
                    .with_glob("**/*.rs")
                    .with_path_class("runtime")
                    .with_repository_id("repo-1"),
            ),
            index: Some(ZeroHitIndex {
                index_state: Some("ready".to_owned()),
                last_index_success_at: None,
                working_tree_dirty: Some(false),
                changed_paths_since_snapshot: Vec::new(),
                stale_warning: None,
                freshness: None,
            }),
            reason_override: None,
        });
        assert_recovery_actionable(&recovery);
        assert_eq!(
            recovery.zero_hit_reason,
            Some(ZeroHitReason::IndexedSearchComplete)
        );
        let scope = recovery.scope.as_ref().expect("scope echo");
        assert_eq!(scope.path_regex.as_deref(), Some("^src/catalog/"));
        assert_eq!(scope.glob.as_deref(), Some("**/*.rs"));
        assert_eq!(scope.path_class.as_deref(), Some("runtime"));
        assert_eq!(scope.repository_id.as_deref(), Some("repo-1"));
        let inspect = recovery
            .suggested_next
            .iter()
            .find(|action| action.tool == "list_files")
            .expect("inspect the original scope");
        assert_eq!(inspect.path_regex, scope.path_regex);
        assert_eq!(inspect.glob, scope.glob);
        assert_eq!(inspect.path_class, scope.path_class);
        assert_eq!(inspect.repository_id, scope.repository_id);
        assert_eq!(
            recovery
                .index
                .as_ref()
                .and_then(|index| index.index_state.as_deref()),
            Some("ready")
        );

        let value = serde_json::to_value(&recovery).expect("serialize zero-hit");
        assert_eq!(value["zero_hit_reason"], "indexed_search_complete");
        assert_eq!(value["scope"]["path_regex"], "^src/catalog/");
        assert_eq!(value["index"]["index_state"], "ready");
        assert!(value["message"].as_str().is_some_and(|m| !m.is_empty()));
        assert!(
            value["correction_hint"]
                .as_str()
                .is_some_and(|m| !m.is_empty())
        );
        assert!(
            value["suggested_next"]
                .as_array()
                .is_some_and(|v| !v.is_empty())
        );
    }

    #[test]
    fn zero_hit_doubts_stale_files_but_not_a_missing_index() {
        let stale_freshness = WorkspaceFreshnessSummary {
            snapshot: WorkspaceSnapshotSummary {
                state: WorkspaceSnapshotFreshnessState::Ready,
                storage_available: Some(true),
            },
            continuous: WorkspaceContinuousFreshnessSummary {
                state: WorkspaceContinuousFreshnessState::ModeOff,
                can_converge_by_waiting: false,
            },
            post_edit: WorkspacePostEditSummary {
                strategy: WorkspacePostEditStrategy::UseLiveDiskForTouchedFiles,
            },
            dirty_scope: WorkspaceDirtyScope::KnownChangedPaths,
            changed_paths_since_snapshot: vec!["src/changed.rs".to_owned()],
            tool_capabilities: Vec::new(),
        };
        let stale = RecoveryFields::for_zero_hit(ZeroHitInput {
            tool: "search_text",
            query: Some("needle"),
            index: Some(ZeroHitIndex {
                freshness: Some(stale_freshness),
                ..ZeroHitIndex::default()
            }),
            ..ZeroHitInput::default()
        });
        assert_eq!(
            stale.zero_hit_reason,
            Some(ZeroHitReason::IndexStalePossible)
        );
        assert!(stale.next_actions.iter().any(|action| matches!(
            action.target,
            NextActionTarget::ReadFile(ref params) if params.path == "src/changed.rs"
        )));

        let not_indexed = RecoveryFields::for_zero_hit(ZeroHitInput {
            tool: "search_text",
            query: Some("needle"),
            index: Some(ZeroHitIndex {
                freshness: Some(WorkspaceFreshnessSummary {
                    post_edit: WorkspacePostEditSummary {
                        strategy: WorkspacePostEditStrategy::RunCliIndex,
                    },
                    ..stale
                        .index
                        .expect("stale response preserves freshness")
                        .freshness
                        .expect("freshness")
                }),
                ..ZeroHitIndex::default()
            }),
            ..ZeroHitInput::default()
        });
        assert_eq!(
            not_indexed.zero_hit_reason,
            Some(ZeroHitReason::IndexedSearchComplete)
        );
    }

    #[test]
    fn recovery_for_zero_hit_nav_and_symbol_are_actionable() {
        for tool in [
            "search_symbol",
            "search_hybrid",
            "find_references",
            "go_to_definition",
        ] {
            let recovery = RecoveryFields::for_zero_hit(ZeroHitInput {
                tool,
                query: Some("MissingSymbol"),
                pattern_type_is_literal: None,
                scope: None,
                index: None,
                reason_override: None,
            });
            assert_recovery_actionable(&recovery);
            if tool == "find_references" {
                assert!(matches!(
                    &recovery.next_actions[0].target,
                    NextActionTarget::SearchText(params) if params.query == "MissingSymbol"
                ));
            }
            assert_eq!(
                recovery.zero_hit_reason,
                Some(ZeroHitReason::IndexedSearchComplete),
                "tool={tool}"
            );
        }
    }

    #[test]
    fn recovery_runtime_zero_name_known_builder_is_actionable() {
        let recovery = RecoveryFields::runtime_zero_name_known("CatalogEntries");
        assert_recovery_actionable(&recovery);
        assert!(recovery.related_tools.contains(&"search_symbol".to_owned()));
    }

    #[test]
    fn recovery_wrong_repo_possible_builder_is_actionable() {
        let recovery = RecoveryFields::wrong_repo_possible(Some("/tmp/repo"));
        assert_recovery_actionable(&recovery);
        assert_eq!(
            recovery.zero_hit_reason,
            Some(ZeroHitReason::WrongRepositoryPossible)
        );
        assert_eq!(
            recovery.suggested_next[0].path.as_deref(),
            Some("/tmp/repo")
        );
    }

    #[test]
    fn recovery_stale_dirty_paths_builder_is_actionable() {
        let recovery =
            RecoveryFields::stale_dirty_paths(&["src/a.rs".to_owned(), "src/b.rs".to_owned()]);
        assert_recovery_actionable(&recovery);
        assert_eq!(
            recovery.zero_hit_reason,
            Some(ZeroHitReason::IndexStalePossible)
        );
        assert!(
            recovery
                .suggested_next
                .iter()
                .any(|next| next.tool == "read_file")
        );
    }

    #[test]
    fn recovery_multi_hypothesis_builder_is_actionable() {
        let recovery = RecoveryFields::multi_hypothesis(&["alpha", "beta"]);
        assert_recovery_actionable(&recovery);
        assert_eq!(recovery.suggested_next.len(), 2);
    }

    #[test]
    fn recovery_impact_after_symbol_builder_is_actionable() {
        let recovery = RecoveryFields::impact_after_symbol("load_config");
        assert_recovery_actionable(&recovery);
        assert!(
            recovery
                .suggested_next
                .iter()
                .any(|next| next.tool == "find_references")
        );
    }

    #[test]
    fn recovery_hybrid_discovery_exact_pivot_builder_is_actionable() {
        let matches = [HybridPivotMatchSource {
            path: "src/catalog.rs",
            excerpt: "pub fn catalog_entries() {}",
            prefers_exact: true,
        }];
        let recovery = RecoveryFields::hybrid_discovery_exact_pivot(
            "where is catalog",
            Some("src/catalog.rs"),
            &matches,
        );
        assert_recovery_actionable(&recovery);
        assert!(
            recovery
                .suggested_next
                .iter()
                .any(|next| next.tool == "search_symbol")
        );
    }

    #[test]
    fn hybrid_quoted_keys_are_text_evidence_not_declarations() {
        let matches = [
            HybridPivotMatchSource {
                path: "config_test.go",
                excerpt: r#"t.Setenv("PROJECT_CONFIG", path)"#,
                prefers_exact: true,
            },
            HybridPivotMatchSource {
                path: "tree.go",
                excerpt: "files []FileInfo",
                prefers_exact: false,
            },
        ];
        let recovery =
            RecoveryFields::hybrid_discovery_exact_pivot("show file permissions", None, &matches);
        assert!(recovery.next_actions.iter().any(|action| matches!(&action.target, NextActionTarget::SearchSymbol(p) if p.query == "FileInfo")));
        assert!(recovery.next_actions.iter().any(|action| matches!(&action.target, NextActionTarget::SearchText(p) if p.query == "PROJECT_CONFIG")));
    }

    #[test]
    fn recovery_hybrid_discovery_exact_pivot_prefers_excerpt_identifier_over_nl_query() {
        let matches = [HybridPivotMatchSource {
            path: "crates/cli/src/mcp/server/content_test.rs",
            excerpt: "pub async fn read_match_impl(",
            prefers_exact: true,
        }];
        let recovery = RecoveryFields::hybrid_discovery_exact_pivot(
            "where can I open nearby code for an earlier hit without retyping the path",
            Some(matches[0].path),
            &matches,
        );
        assert_recovery_actionable(&recovery);
        let symbol = recovery
            .suggested_next
            .iter()
            .find(|next| next.tool == "search_symbol")
            .expect("symbol pivot");
        assert_eq!(symbol.query.as_deref(), Some("read_match_impl"));
        assert_ne!(
            symbol.query.as_deref(),
            Some("where can I open nearby code for an earlier hit without retyping the path")
        );
        let text = recovery
            .suggested_next
            .iter()
            .find(|next| next.tool == "search_text")
            .expect("text pivot");
        assert_eq!(text.query.as_deref(), Some("read_match_impl"));
    }

    #[test]
    fn recovery_hybrid_discovery_exact_pivot_replaces_repeated_probe_with_distinct_file() {
        let matches = [
            HybridPivotMatchSource {
                path: "tools/cache.rs",
                excerpt: "maxCacheBytes",
                prefers_exact: true,
            },
            HybridPivotMatchSource {
                path: "src/cache.rs",
                excerpt: "module storage",
                prefers_exact: false,
            },
            HybridPivotMatchSource {
                path: "api/cache.rs",
                excerpt: "module api",
                prefers_exact: false,
            },
        ];
        let recovery = RecoveryFields::hybrid_discovery_exact_pivot(
            "cache update mode",
            Some(matches[0].path),
            &matches,
        );
        assert_recovery_actionable(&recovery);
        assert_eq!(recovery.next_actions.len(), 3);
        assert!(matches!(
            &recovery.next_actions[0].target,
            NextActionTarget::SearchSymbol(params) if params.query == "maxCacheBytes"
        ));
        assert!(matches!(
            &recovery.next_actions[1].target,
            NextActionTarget::ReadFile(params) if params.path == "src/cache.rs"
        ));
        assert_eq!(
            recovery.suggested_next[2].path.as_deref(),
            Some(matches[0].path)
        );
    }

    #[test]
    fn recovery_hybrid_discovery_exact_pivot_uses_code_shaped_query() {
        let recovery = RecoveryFields::hybrid_discovery_exact_pivot("read_match", None, &[]);
        assert_recovery_actionable(&recovery);
        assert_eq!(
            recovery
                .suggested_next
                .iter()
                .find(|next| next.tool == "search_symbol")
                .and_then(|next| next.query.as_deref()),
            Some("read_match")
        );
    }

    #[test]
    fn recovery_hybrid_discovery_exact_pivot_uses_query_words_instead_of_sentence_starts() {
        let matches = [HybridPivotMatchSource {
            path: "docs/readme.md",
            excerpt: "Line 3 skips prose. The overview describes other examples.",
            prefers_exact: false,
        }];
        let recovery = RecoveryFields::hybrid_discovery_exact_pivot(
            "how does the overview describe things in practice",
            Some("docs/readme.md"),
            &matches,
        );
        assert_recovery_actionable(&recovery);
        let text = recovery
            .suggested_next
            .iter()
            .find(|next| next.tool == "search_text");
        assert_eq!(
            text.and_then(|next| next.query.as_deref()),
            Some("overview")
        );
        assert!(
            recovery
                .suggested_next
                .iter()
                .any(|next| next.tool == "read_file"
                    && next.path.as_deref() == Some("docs/readme.md"))
        );
        assert!(
            recovery
                .suggested_next
                .iter()
                .all(|next| next.tool != "search_symbol"),
            "prose-only fixtures must not emit search_symbol pivots, got {:?}",
            recovery.suggested_next
        );
    }

    #[test]
    fn recovery_hybrid_discovery_exact_pivot_rejects_keywords_as_tokens() {
        let matches = [HybridPivotMatchSource {
            path: "src/a.rs",
            excerpt: "async fn return true;",
            prefers_exact: true,
        }];
        let recovery = RecoveryFields::hybrid_discovery_exact_pivot(
            "where does this return true",
            Some("src/a.rs"),
            &matches,
        );
        assert_recovery_actionable(&recovery);
        for next in &recovery.suggested_next {
            if matches!(next.tool.as_str(), "search_symbol" | "search_text") {
                let q = next.query.as_deref().unwrap_or("");
                assert!(
                    !matches!(q, "async" | "fn" | "return" | "true"),
                    "keyword must not be pivot query, got {q:?}"
                );
            }
        }
    }

    #[test]
    fn recovery_scoped_miss_builder_is_actionable() {
        let recovery =
            RecoveryFields::scoped_miss("catalog_entries", Some("^src/catalog/"), Some("runtime"));
        assert_recovery_actionable(&recovery);
        assert_eq!(
            recovery.error_code.as_deref(),
            Some("ZERO_HIT_SCOPE_TOO_TIGHT")
        );
        assert!(
            recovery
                .suggested_next
                .iter()
                .any(|next| next.path_regex.as_deref() == Some("^src/"))
        );
        for scope in ["^src/", "^src/.*", "^src/.*$"] {
            let retry = RecoveryFields::scoped_miss("catalog_entries", Some(scope), None);
            assert!(
                retry
                    .suggested_next
                    .iter()
                    .all(|next| next.path_regex.is_none())
            );
        }
    }

    #[test]
    fn recovery_detached_session_builder_is_actionable() {
        let recovery = RecoveryFields::detached_session();
        assert_recovery_actionable(&recovery);
        assert_eq!(recovery.suggested_next[0].tool, "workspace");
    }

    #[test]
    fn recovery_tool_unavailable_builder_is_actionable() {
        let recovery = RecoveryFields::tool_unavailable("search_batch");
        assert_recovery_actionable(&recovery);
        assert_eq!(
            recovery.zero_hit_reason,
            Some(ZeroHitReason::ToolUnavailable)
        );
    }

    #[test]
    fn recovery_empty_go_to_definition_omits_unknown_target_action() {
        let recovery = RecoveryFields::empty_go_to_definition();
        assert_recovery_actionable(&recovery);
        assert_eq!(
            recovery.error_code.as_deref(),
            Some("EMPTY_GO_TO_DEFINITION")
        );
        assert!(
            recovery.next_actions.iter().all(|action| {
                matches!(
                    action.target,
                    NextActionTarget::Workspace(WorkspaceParams {
                        path: None,
                        repository_id: None,
                        ..
                    })
                )
            }),
            "unknown definition inputs may diagnose the workspace but must not fabricate a query/path retry"
        );
    }

    #[test]
    fn recovery_without_candidates_does_not_repeat_the_ambiguous_query() {
        let recovery = RecoveryFields::disambiguation_required(&[]);
        assert_recovery_descriptive_only(&recovery);
        assert_eq!(
            recovery.error_code.as_deref(),
            Some("DISAMBIGUATION_REQUIRED")
        );
        assert!(
            recovery
                .correction_hint
                .as_ref()
                .is_some_and(|hint| hint.contains("not a missing SCIP")),
            "disambiguation recovery must not steer toward precise-graph wait"
        );
    }

    #[test]
    fn recovery_missing_line_column_pair_omits_unknown_target_action() {
        let recovery = RecoveryFields::missing_line_column_pair("inspect_syntax_tree");
        assert_recovery_descriptive_only(&recovery);
        assert!(
            recovery
                .message
                .as_ref()
                .is_some_and(|m| m.contains("column"))
        );
    }

    #[test]
    fn recovery_stale_handle_without_origin_is_descriptive_only() {
        let recovery = RecoveryFields::stale_handle(Some("result-000001"), Some("m1"));
        assert_recovery_descriptive_only(&recovery);
        assert_eq!(recovery.error_code.as_deref(), Some("STALE_HANDLE"));
    }

    #[test]
    fn recovery_mixed_handle_without_origin_is_descriptive_only() {
        let recovery = RecoveryFields::mixed_handle(Some("result-000001"), Some("m9"));
        assert_recovery_descriptive_only(&recovery);
        assert_eq!(recovery.error_code.as_deref(), Some("MIXED_HANDLE"));
    }

    #[test]
    fn recovery_stale_proof_anchor_is_descriptive_and_redacted() {
        let recovery = RecoveryFields::stale_proof_anchor(
            "search_text",
            "result-000001",
            "search:m1",
            "repo-001",
            "src/lib.rs",
        );

        assert_eq!(recovery.error_code.as_deref(), Some("STALE_PROOF_ANCHOR"));
        assert!(recovery.suggested_next.is_empty());
        assert_eq!(
            recovery.related_tools,
            vec!["search_text", "read_match", "read_file"]
        );
        let serialized = serde_json::to_string(&recovery).expect("recovery serializes");
        for forbidden in [
            "suggested_next",
            "next_actions",
            "blake3",
            "query",
            "excerpt",
        ] {
            assert!(
                !serialized.contains(forbidden),
                "stale-proof recovery must not expose {forbidden}"
            );
        }

        let absolute = RecoveryFields::stale_proof_anchor(
            "search_text",
            "result-000001",
            "search:m1",
            "repo-001",
            "/private/source.rs",
        );
        assert!(
            !absolute
                .message
                .as_deref()
                .is_some_and(|message| message.contains("/private/source.rs")),
            "recovery must never serialize an absolute path"
        );

        let deduplicated = RecoveryFields::stale_proof_anchor(
            "read_file",
            "result-000001",
            "search:m1",
            "repo-001",
            "src/lib.rs",
        );
        assert_eq!(deduplicated.related_tools, vec!["read_file", "read_match"]);
    }

    #[test]
    fn recovery_fields_serialize_top_level_and_omit_when_empty() {
        let empty = serde_json::to_value(RecoveryFields::default()).expect("serialize empty");
        assert_eq!(empty, json!({}));

        let value = serde_json::to_value(RecoveryFields::literal_looks_like_regex(r"a|b"))
            .expect("serialize recovery");
        assert_eq!(value["error_code"], "QUERY_LOOKS_LIKE_REGEX");
        assert_eq!(value["zero_hit_reason"], "query_looks_like_regex");
        assert!(value["correction_hint"].as_str().is_some());
        assert!(
            value["related_tools"]
                .as_array()
                .is_some_and(|v| !v.is_empty())
        );
        assert!(
            value["suggested_next"]
                .as_array()
                .is_some_and(|v| !v.is_empty())
        );
        assert_eq!(value["suggested_next"][0]["pattern_type"], "regex");
    }

    #[test]
    fn zero_hit_reason_serde_snake_case_is_stable() {
        let value =
            serde_json::to_value(ZeroHitReason::IndexedSearchComplete).expect("serialize enum");
        assert_eq!(value, json!("indexed_search_complete"));
        let parsed: ZeroHitReason =
            serde_json::from_value(json!("wrong_repository_possible")).expect("parse enum");
        assert_eq!(parsed, ZeroHitReason::WrongRepositoryPossible);
    }

    #[test]
    fn compatibility_projection_stays_aligned_after_invalid_filtering_and_cap() {
        let mut recovery = RecoveryFields::default();
        let valid_actions = (0..10).map(|index| {
            canonical_next_action(
                format!("action:{index}"),
                NextActionRole::Retry,
                index,
                NextActionTarget::SearchText(SearchTextParams {
                    query: format!("needle-{index}"),
                    ..SearchTextParams::default()
                }),
                "retry exact search",
            )
        });
        let invalid = NextAction {
            id: NextActionId("invalid".to_owned()),
            role: NextActionRole::Retry,
            order: 0,
            dependencies: Vec::new(),
            target: NextActionTarget::SearchText(SearchTextParams::default()),
            reason: String::new(),
        };
        recovery.set_next_actions(valid_actions.chain([invalid]));

        assert_eq!(
            recovery.next_actions.len(),
            8,
            "canonical action cap applies first"
        );
        assert_eq!(
            recovery.suggested_next,
            recovery
                .next_actions
                .iter()
                .map(NextAction::to_legacy_suggestion)
                .collect::<Vec<_>>(),
            "legacy compatibility rows must exactly project retained canonical actions"
        );
        assert!(
            recovery
                .next_actions
                .iter()
                .all(|action| action.id.0 != "invalid"),
            "invalid canonical actions must not leak into either response channel"
        );
    }
}
