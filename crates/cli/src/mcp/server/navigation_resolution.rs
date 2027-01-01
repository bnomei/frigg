//! Resolve issued targets, names, and cursor locations against symbol corpora, source, and SCIP.

use super::*;
use crate::indexer::{StoredSourceFacts, SymbolKind};
use crate::languages::{
    BloodNameMatch, RustSelf, blood_namespace_at, blood_path_at, blood_path_prefix,
    blood_receiver_type, blood_symbols_named, goose_symbols_at, is_blood_manifest_path,
    is_member_of_rust_type, rust_name_after_keyword, rust_self_at, scoped_symbols_named,
};
use crate::mcp::server::precise_graph::read_text;
use crate::mcp::server::session_result_cache::SessionResultHandleLookup;
use crate::mcp::server_cache::ResultHandleMatchAnchor;
use crate::mcp::types::{INDEX_HINT, TargetRef};
use crate::storage::StorageSession;
use std::io::{BufRead, BufReader};
use std::ops::RangeInclusive;
use std::path::Component;

impl FriggMcpServer {
    /// Cap disambiguation rows without truncating the reported candidate count.
    pub(super) const MAX_LISTED_CANDIDATES: usize = 10_000;

    /// Omit oversized context because many symbols can repeat the same container name.
    const MAX_SYMBOL_CONTEXT_BYTES: usize = 4096;

    /// Issued targets exclude direct identity fields and never fall back to name ranking.
    /// A top-level repository ID may only assert equality with the target's repository.
    #[allow(clippy::too_many_arguments)]
    pub(in crate::mcp::server) fn resolve_navigation_request(
        &self,
        corpora: &[Arc<RepositorySymbolCorpus>],
        target: Option<&TargetRef>,
        symbol: Option<&str>,
        path: Option<&str>,
        line: Option<usize>,
        column: Option<usize>,
        repository_id_hint: Option<&str>,
    ) -> Result<ResolvedNavigationTarget, ErrorData> {
        if let Some(target) = target {
            Self::validate_navigation_target_inputs(Some(target), symbol, path, line, column)?;
            let mut resolved = match repository_id_hint {
                Some(repository_id) => self.resolve_target_ref_with_repository_assertion(
                    corpora,
                    target,
                    Some(repository_id),
                ),
                None => self.resolve_target_ref(corpora, target),
            }?;
            // A Python overload has its own outline ID but points at the shared body.
            if let NavigationTargetSelection::Resolved(issued) = &resolved.selection
                && resolved.precise_graph.is_none()
                && issued.precise_symbol.is_none()
                && let (corpus, symbol) = (&issued.corpus, &issued.candidate.symbol)
                && symbol.language == SymbolLanguage::Python
                && matches!(symbol.kind, SymbolKind::Function | SymbolKind::Method)
                && let path = Self::relative_display_path(&corpus.root, &symbol.path)
                && corpus
                    .symbols_by_relative_path
                    .get(&path)
                    .is_some_and(|file| {
                        file.iter().any(|&i| {
                            let other = &corpus.symbols[i];
                            other.line != symbol.line
                                && other.kind == symbol.kind
                                && other.name == symbol.name
                        })
                    })
                && let Some(name) =
                    Self::columns_of_name(&corpus.root, &symbol.path, symbol.line, &symbol.name)
                        .into_iter()
                        .next()
            {
                let (index, found) = self.precise_target_at(
                    std::slice::from_ref(corpus),
                    &path,
                    symbol.line,
                    *name.start(),
                );
                resolved.precise_graph = index;
                if let Some((direct, Some(declared))) = found
                    && direct
                        .graph
                        .is_file_of_own_index(&corpus.repository_id, &path)
                    && direct.precise_target.display_name == symbol.name
                    && matches!(
                        direct.precise_target.kind.as_str(),
                        "function" | "method" | "static_method" | "constructor"
                    )
                {
                    resolved.selection = declared.selection;
                }
            }
            return Ok(resolved);
        }
        let (symbol, line, column) =
            self.symbol_or_place(corpora, symbol, (path, line, column), repository_id_hint);
        let mut precise_graph = None;
        if let (None, Some(path), Some(line), Some(column)) = (symbol, path, line, column) {
            let (loaded, resolved) = self.resolve_precise_location(corpora, path, line, column);
            if let Some(resolved) = resolved {
                return Ok(resolved);
            }
            precise_graph = loaded;
        }
        if let (Some(name), Some(path), Some(line)) = (symbol, path, line)
            && let Some(outside) =
                self.outside_target_in_line(corpora, name, (path, line), repository_id_hint)
        {
            return Ok(outside);
        }
        let resolved = Self::resolve_navigation_target(
            corpora,
            symbol,
            path,
            line,
            column,
            repository_id_hint,
        );
        let resolved = match (symbol, path, line, column) {
            (None, Some(path), Some(line), Some(column)) => {
                let place = (path, line, column);
                Self::unless_open(resolved, corpora, precise_graph.as_ref(), place)
            }
            _ => resolved,
        };
        let file = Self::file_beside_symbol(corpora, path, repository_id_hint);
        if let Some(name) = symbol.map(str::trim).filter(|name| !name.is_empty()) {
            let outlined = resolved.as_ref().ok().map(|resolved| &resolved.selection);
            let place = (file.as_deref(), line);
            let target = self.resolve_name_beside_file(corpora, name, place, outlined);
            if let Some(target) = target {
                return Ok(target);
            }
        }
        Ok(ResolvedNavigationTarget {
            precise_graph,
            ..resolved?
        })
    }

    fn resolve_precise_location(
        &self,
        corpora: &[Arc<RepositorySymbolCorpus>],
        path: &str,
        line: usize,
        column: usize,
    ) -> (Option<CachedPreciseGraph>, Option<ResolvedNavigationTarget>) {
        let (loaded, found) = self.precise_target_at(corpora, path, line, column);
        let resolved = found.and_then(|(direct, resolved)| {
            resolved.or_else(|| {
                Self::resolved_target_by_precise_id(
                    &corpora[0],
                    &direct.precise_target,
                    loaded.as_ref()?,
                )
            })
        });
        let place = (path, line, &[column][..]);
        let resolved =
            resolved.or_else(|| Self::outside_target_at(corpora, loaded.as_ref(), place));
        (loaded, resolved)
    }

    pub(in crate::mcp::server) fn validate_navigation_target_inputs(
        target: Option<&TargetRef>,
        symbol: Option<&str>,
        path: Option<&str>,
        line: Option<usize>,
        column: Option<usize>,
    ) -> Result<(), ErrorData> {
        if target.is_some()
            && (symbol.is_some() || path.is_some() || line.is_some() || column.is_some())
        {
            return Err(Self::target_invalid_params(
                "CONFLICTING_TARGET_INPUT",
                "target cannot be combined with symbol, path, line, or column",
                "Remove the direct symbol/location fields and send the issued target unchanged.",
            ));
        }
        Ok(())
    }

    /// Determine the target repository before collecting corpora or freshness data.
    /// Omitting a repository assertion must not select the session default.
    pub(in crate::mcp::server) fn navigation_target_repository_hint(
        &self,
        target: Option<&TargetRef>,
        repository_id_assertion: Option<&str>,
    ) -> Result<Option<String>, ErrorData> {
        let Some(target) = target else {
            return Ok(repository_id_assertion.map(str::to_owned));
        };
        let repository_id = match target {
            TargetRef::StableSymbol { repository_id, .. } => repository_id.clone(),
            TargetRef::ResultMatch {
                result_handle,
                match_id,
                target_scope,
            } => {
                if target_scope != &self.session_state.display_session_id() {
                    return Err(Self::target_invalid_params(
                        "TARGET_SCOPE_MISMATCH",
                        "result target belongs to a different session",
                        "Run the search again and use a target from its answer.",
                    ));
                }
                match self.session_result_handle_lookup(result_handle, match_id) {
                    SessionResultHandleLookup::Found(anchor) => anchor.repository_id.clone(),
                    SessionResultHandleLookup::StaleHandle => {
                        return Err(Self::target_not_found(
                            "STALE_HANDLE",
                            "result target is stale",
                            "Issue a fresh search or navigation request.",
                        ));
                    }
                    SessionResultHandleLookup::MixedHandle { .. } => {
                        return Err(Self::target_not_found(
                            "MIXED_HANDLE",
                            "result target does not belong to this handle",
                            "Use the target with its original result handle.",
                        ));
                    }
                    SessionResultHandleLookup::TargetScopeMismatch => unreachable!(),
                }
            }
        };
        if repository_id_assertion.is_some_and(|asserted| asserted != repository_id) {
            return Err(Self::target_invalid_params(
                "TARGET_REPOSITORY_MISMATCH",
                "repository assertion does not match the target",
                "Remove the repository assertion or use the target's original repository.",
            ));
        }
        if self
            .attached_workspaces_for_repository(Some(&repository_id))
            .is_err()
        {
            return Err(Self::target_not_found(
                "REPOSITORY_NOT_FOUND",
                "target repository is not available",
                "Attach the target repository and issue a fresh result.",
            ));
        }
        Ok(Some(repository_id))
    }

    fn target_error_detail(error_code: &'static str, correction_hint: &'static str) -> Value {
        serde_json::json!({
            "error_code": error_code,
            "correction_hint": correction_hint,
            "related_tools": ["search_symbol", "search_text"],
            "next_actions": [],
            "suggested_next": [],
        })
    }

    pub(in crate::mcp::server) fn target_invalid_params(
        error_code: &'static str,
        message: &'static str,
        correction_hint: &'static str,
    ) -> ErrorData {
        Self::invalid_params(
            message,
            Some(Self::target_error_detail(error_code, correction_hint)),
        )
    }

    pub(in crate::mcp::server) fn target_not_found(
        error_code: &'static str,
        message: &'static str,
        correction_hint: &'static str,
    ) -> ErrorData {
        Self::resource_not_found(
            message,
            Some(Self::target_error_detail(error_code, correction_hint)),
        )
    }

    /// Result matches require a fresh anchor and the current session's exact scope,
    /// even for `server` targets. Stable symbols require the original corpus snapshot
    /// and resolve by ID, never by name.
    pub(in crate::mcp::server) fn resolve_target_ref(
        &self,
        corpora: &[Arc<RepositorySymbolCorpus>],
        target: &TargetRef,
    ) -> Result<ResolvedNavigationTarget, ErrorData> {
        self.resolve_target_ref_with_repository_assertion(corpora, target, None)
    }

    /// Rust outlines omit fields and locals. The syntax and precise definition must
    /// agree on the entire name before a keyword hit can select it.
    fn rust_declaration_for_match(
        corpus: &Arc<RepositorySymbolCorpus>,
        index: &CachedPreciseGraph,
        anchor: &ResultHandleMatchAnchor,
        snapshot: &FileContentSnapshot,
    ) -> Option<ResolvedNavigationTarget> {
        let (line, column) = (anchor.line, anchor.column?);
        let path = Path::new(&anchor.path);
        if !matches!(
            SymbolLanguage::from_path(path),
            Some(SymbolLanguage::Rust | SymbolLanguage::Rattle)
        ) {
            return None;
        }
        let kind = match snapshot
            .line_text(line)?
            .get(column.checked_sub(1)?..)?
            .get(..3)?
        {
            "pub" => "field",
            "let" => "variable",
            _ => return None,
        };
        // Avoid parsing the file for ordinary `pub fn`, `pub struct`, etc.
        let id = &corpus.repository_id;
        let positions = (line, column)..=(line, usize::MAX);
        let mut definitions = index
            .graph
            .precise_definitions_in(id, &anchor.path, positions);
        let definition = definitions.next()?;
        let range = &definition.range;
        let symbol = index.graph.precise_symbol(id, &definition.symbol)?;
        if Self::display_symbol_kind(&symbol.kind).as_deref() != Some(kind)
            || !range.is_name()
            || definitions
                .next()
                .is_some_and(|other| other.range.start_column == range.start_column)
        {
            return None;
        }
        let source = snapshot.read_file_content();
        let (start, name) = rust_name_after_keyword(path, &source, line, column)?;
        if range.start_column != start
            || range.end_column != start + name.len()
            || Self::precise_symbol_label(&symbol) != name.strip_prefix("r#").unwrap_or(name)
        {
            return None;
        }
        Self::resolved_target_by_precise_id(corpus, &symbol, index)
    }

    /// A search can start on a tag, match arm, interpolation, `new` or a separator. Adjust only the lookup,
    /// keeping the original match coordinates for `read_match`.
    pub(super) fn member_name_at(
        text: &str,
        column: usize,
        language: SymbolLanguage,
    ) -> Option<(usize, &str)> {
        let (before, after) = text.split_at_checked(column.checked_sub(1)?)?;
        let jvm = matches!(language, SymbolLanguage::Java | SymbolLanguage::Kotlin);
        let start = |c: char| c.is_alphabetic() || c == '_' || (jvm && c == '$');
        let identifier = |c: char| start(c) || c.is_numeric();
        let name = if language == SymbolLanguage::TypeScript {
            let tag = after.strip_prefix('<')?;
            tag.strip_prefix('/').unwrap_or(tag)
        } else if language == SymbolLanguage::Blood
            && (after.starts_with(char::is_whitespace)
                || after.starts_with("=>")
                || after.starts_with('$'))
        {
            let rest = after.trim_start();
            let rest = rest.strip_prefix("=>").unwrap_or(rest).trim_start();
            match rest.strip_prefix('$') {
                // The second byte of `$$name` is part of a literal dollar.
                Some(_)
                    if after.starts_with('$')
                        && before.bytes().rev().take_while(|&b| b == b'$').count() % 2 == 1 =>
                {
                    return None;
                }
                Some(body) => body.strip_prefix('{').map_or(body, str::trim_start),
                None => rest,
            }
        } else if !jvm {
            if before.ends_with('.') {
                return None;
            }
            after.strip_prefix('.')?.trim_start()
        } else if let Some(name) = after
            .strip_prefix("::")
            .or_else(|| after.strip_prefix("?."))
        {
            name
        } else if language == SymbolLanguage::Kotlin
            && !before.ends_with(identifier)
            && let Some(rest) = after
                .strip_prefix("val")
                .or_else(|| after.strip_prefix("var"))
            && rest.starts_with(char::is_whitespace)
        {
            // The first identifier in `val Type.property` is a receiver, not a binding.
            let binding = rest.trim_start();
            let end = binding.find(|c| !identifier(c)).unwrap_or(binding.len());
            if binding[end..].trim_start().starts_with(['.', '<', '?']) {
                return None;
            }
            binding
        } else if language == SymbolLanguage::Java
            && !before.ends_with(identifier)
            && let Some(rest) = after.strip_prefix("new")
            && rest.starts_with(char::is_whitespace)
        {
            let ty = rest.trim_start();
            let end = ty.find(|c| c != '.' && !identifier(c))?;
            if !ty[end..].trim_start().starts_with(['(', '<']) {
                return None;
            }
            &ty[ty[..end].rfind('.').map_or(0, |dot| dot + 1)..]
        } else if !before.ends_with('.') {
            after.strip_prefix('.')?
        } else {
            return None;
        };
        let column = column + (after.len() - name.len());
        let name = if matches!(language, SymbolLanguage::Rust | SymbolLanguage::Rattle) {
            name.strip_prefix("r#").unwrap_or(name)
        } else {
            name
        };
        if !name.starts_with(start) {
            return None;
        }
        Some((column, name.split(|c| !identifier(c)).next()?))
    }

    fn resolve_target_ref_with_repository_assertion(
        &self,
        corpora: &[Arc<RepositorySymbolCorpus>],
        target: &TargetRef,
        repository_id_assertion: Option<&str>,
    ) -> Result<ResolvedNavigationTarget, ErrorData> {
        match target {
            TargetRef::ResultMatch {
                result_handle,
                match_id,
                target_scope,
            } => {
                if target_scope != &self.session_state.display_session_id() {
                    return Err(Self::target_invalid_params(
                        "TARGET_SCOPE_MISMATCH",
                        "result target belongs to a different session",
                        "Run the search again and use a target from its answer.",
                    ));
                }
                let anchor = match self.session_result_handle_lookup(result_handle, match_id) {
                    SessionResultHandleLookup::Found(anchor) => anchor,
                    SessionResultHandleLookup::StaleHandle => {
                        return Err(Self::target_not_found(
                            "STALE_HANDLE",
                            "result target is stale",
                            "Issue a fresh search or navigation request.",
                        ));
                    }
                    SessionResultHandleLookup::MixedHandle { .. } => {
                        return Err(Self::target_not_found(
                            "MIXED_HANDLE",
                            "result target does not belong to this handle",
                            "Use the target with its original result handle.",
                        ));
                    }
                    SessionResultHandleLookup::TargetScopeMismatch => unreachable!(),
                };
                if repository_id_assertion.is_some_and(|asserted| asserted != anchor.repository_id)
                {
                    return Err(Self::target_invalid_params(
                        "TARGET_REPOSITORY_MISMATCH",
                        "repository assertion does not match the result target",
                        "Remove the repository assertion or use the target's original repository.",
                    ));
                }
                let snapshot =
                    self.verify_result_target_anchor_freshness(result_handle, match_id, &anchor)?;
                let corpus = corpora
                    .iter()
                    .find(|c| c.repository_id == anchor.repository_id)
                    .ok_or_else(|| {
                        Self::target_not_found(
                            "REPOSITORY_NOT_FOUND",
                            "target repository is not available",
                            "Attach the target repository and issue a fresh result.",
                        )
                    })?;
                let lookup = anchor.column.and_then(|column| {
                    if anchor.stable_symbol_id.is_some() {
                        return None;
                    }
                    let language @ (SymbolLanguage::Blood
                    | SymbolLanguage::Java
                    | SymbolLanguage::Kotlin
                    | SymbolLanguage::TypeScript
                    | SymbolLanguage::Rattle
                    | SymbolLanguage::Rust) = SymbolLanguage::from_path(Path::new(&anchor.path))?
                    else {
                        return None;
                    };
                    if language == SymbolLanguage::TypeScript
                        && !crate::languages::is_tsx_path(Path::new(&anchor.path))
                    {
                        return None;
                    }
                    let text = snapshot.line_text(anchor.line)?;
                    if language == SymbolLanguage::Kotlin
                        && let Some(operator) = Self::kotlin_equality_at(text, column)
                    {
                        return Some(operator);
                    }
                    let (start, name) = Self::member_name_at(text, column, language)?;
                    // `=>` and `=> value` start at the same byte. Only the latter
                    // selects the arm's expression, even for a variable-width regex.
                    if language == SymbolLanguage::Blood
                        && text[column - 1..].trim_start().starts_with("=>")
                        && start - column >= anchor.matched_bytes
                    {
                        return None;
                    }
                    Some((start, name))
                });
                // A result may name a SCIP-only symbol or point at a use inside another
                // declaration. Never replace an issued identity with a nearby name.
                let mut precise_graph = None;
                let resolved = match anchor.stable_symbol_id.as_deref() {
                    Some(id) if StableSymbolId::parse(id).is_none() => {
                        let graph = self.precise_graph_for_corpus(
                            corpus,
                            self.find_references_resource_budgets(),
                        )?;
                        graph
                            .graph
                            .precise_symbol(&corpus.repository_id, id)
                            .and_then(|symbol| {
                                Self::resolved_target_by_precise_id(corpus, &symbol, &graph)
                            })
                    }
                    Some(_) => None,
                    None => anchor.column.and_then(|column| {
                        let (loaded, resolved) = self.resolve_precise_location(
                            std::slice::from_ref(corpus),
                            &anchor.path,
                            anchor.line,
                            lookup.map_or(column, |(probe, _)| probe),
                        );
                        precise_graph = loaded;
                        resolved.or_else(|| {
                            Self::rust_declaration_for_match(
                                corpus,
                                precise_graph.as_ref()?,
                                &anchor,
                                &snapshot,
                            )
                        })
                    }),
                };
                if let Some(resolved) = resolved {
                    return Ok(ResolvedNavigationTarget {
                        resolution_source: "result_match",
                        ..resolved
                    });
                }
                // Without an outline or a precise link, retain the spelling for text
                // recovery. A same-named symbol in another file is not a binding.
                let unlinked_name = || {
                    if anchor.stable_symbol_id.is_some()
                        || supported_language_for_path(
                            Path::new(&anchor.path),
                            LanguageCapability::SymbolCorpus,
                        )
                        .is_some()
                    {
                        return None;
                    }
                    let text = snapshot.line_text(anchor.line)?;
                    let offset = anchor.column?.checked_sub(1)?;
                    Self::identifier_token_around_offset(text, offset)
                };
                if let Some(name) = lookup
                    .map(|(_, name)| name.to_owned())
                    .or_else(unlinked_name)
                {
                    return Ok(ResolvedNavigationTarget {
                        symbol_query: name,
                        selection: NavigationTargetSelection::Unresolved(None),
                        resolution_source: "result_match",
                        precise_graph,
                    });
                }
                if anchor.stable_symbol_id.is_none()
                    && (is_blood_manifest_path(Path::new(&anchor.path))
                        || matches!(
                            SymbolLanguage::from_path(Path::new(&anchor.path)),
                            Some(SymbolLanguage::Goose | SymbolLanguage::Roc)
                        ))
                    && let Some(column) = anchor.column
                    && let Some(hint) = Self::navigation_symbol_query_token_from_location(
                        std::slice::from_ref(corpus),
                        None,
                        &anchor.path,
                        anchor.line,
                        column,
                    )
                    && let Some(selection) = hint.scoped_selection
                {
                    return Ok(ResolvedNavigationTarget {
                        symbol_query: hint.symbol_query,
                        selection,
                        resolution_source: hint.resolution_source,
                        precise_graph,
                    });
                }
                let outlined = Self::anchor_symbol_index(corpus, &anchor)
                    .ok_or_else(|| {
                        if anchor.stable_symbol_id.is_some() {
                            Self::target_not_found(
                                "TARGET_NOT_FOUND",
                                "target symbol was not found",
                                "Issue a fresh symbol-bearing result.",
                            )
                        } else {
                            Self::target_invalid_params(
                                "TARGET_ANCHOR_INSUFFICIENT",
                                "target anchor cannot be resolved exactly",
                                "Issue a fresh result with an exact symbol target.",
                            )
                        }
                    })
                    .map(|index| ResolvedNavigationTarget {
                        symbol_query: corpus.symbols[index].name.clone(),
                        selection: Self::selection_of_only(
                            corpus,
                            Self::symbol_candidate(corpus, corpus.symbols[index].clone(), 0),
                        ),
                        resolution_source: "location_enclosing_symbol",
                        precise_graph: None,
                    });
                let outlined = match (&anchor.stable_symbol_id, anchor.column) {
                    (None, Some(column)) => Self::unless_open(
                        outlined,
                        std::slice::from_ref(corpus),
                        precise_graph.as_ref(),
                        (&anchor.path, anchor.line, column),
                    ),
                    _ => outlined,
                };
                Ok(ResolvedNavigationTarget {
                    resolution_source: "result_match",
                    precise_graph,
                    ..outlined?
                })
            }
            TargetRef::StableSymbol {
                repository_id,
                stable_symbol_id,
                snapshot_token,
            } => {
                if repository_id_assertion.is_some_and(|asserted| asserted != repository_id) {
                    return Err(Self::target_invalid_params(
                        "TARGET_REPOSITORY_MISMATCH",
                        "repository assertion does not match the stable-symbol target",
                        "Remove the repository assertion or use the target's embedded repository.",
                    ));
                }
                let corpus = corpora
                    .iter()
                    .find(|c| &c.repository_id == repository_id)
                    .ok_or_else(|| {
                        Self::target_not_found(
                            "REPOSITORY_NOT_FOUND",
                            "target repository is not available",
                            "Attach the target repository and issue a fresh symbol result.",
                        )
                    })?;
                if &corpus.root_signature != snapshot_token {
                    return Err(Self::target_not_found(
                        "STALE_TARGET_SNAPSHOT",
                        "target snapshot is stale",
                        "Issue a fresh symbol result from the current repository snapshot.",
                    ));
                }
                let index = StableSymbolId::parse(stable_symbol_id)
                    .and_then(|id| corpus.symbol_index(id))
                    .ok_or_else(|| {
                        Self::target_not_found(
                            "TARGET_NOT_FOUND",
                            "target symbol was not found",
                            "Issue a fresh symbol result.",
                        )
                    })?;
                Ok(ResolvedNavigationTarget {
                    symbol_query: corpus.symbols[index].name.clone(),
                    selection: NavigationTargetSelection::Resolved(Box::new(
                        ResolvedSymbolTarget {
                            candidate: Self::symbol_candidate(
                                corpus,
                                corpus.symbols[index].clone(),
                                0,
                            ),
                            corpus: Arc::clone(corpus),
                            candidate_count: 1,
                            selected_rank_candidate_count: 1,
                            namesakes: Vec::new(),
                            precise_symbol: None,
                        },
                    )),
                    resolution_source: "stable_symbol",
                    precise_graph: None,
                })
            }
        }
    }

    /// Check whether a result match still identifies a symbol. Without a loaded corpus,
    /// consult the file's stored or live facts instead of building the whole corpus.
    pub(super) fn target_names_symbol(
        &self,
        corpora: &[Arc<RepositorySymbolCorpus>],
        databases: &mut BTreeMap<String, Option<StorageSession>>,
        target: &TargetRef,
    ) -> bool {
        let TargetRef::ResultMatch {
            result_handle,
            match_id,
            ..
        } = target
        else {
            return false;
        };
        let SessionResultHandleLookup::Found(anchor) = self.session_result_target_lookup(target)
        else {
            return false;
        };
        match corpora
            .iter()
            .find(|corpus| corpus.repository_id == anchor.repository_id)
        {
            Some(corpus) => {
                Self::anchor_symbol_index(corpus, &anchor).is_some()
                    && self
                        .verify_result_target_anchor_freshness(result_handle, match_id, &anchor)
                        .is_ok()
            }
            None => self.anchor_file_has_symbol(databases, &anchor),
        }
    }

    fn anchor_file_has_symbol(
        &self,
        databases: &mut BTreeMap<String, Option<StorageSession>>,
        anchor: &ResultHandleMatchAnchor,
    ) -> bool {
        self.attached_workspaces_for_repository(Some(&anchor.repository_id))
            .is_ok_and(|workspaces| {
                workspaces.iter().any(|workspace| {
                    let path = workspace.root.join(&anchor.path);
                    let database = databases
                        .entry(workspace.repository_id.clone())
                        .or_insert_with(|| StoredSourceFacts::open(&workspace.root));
                    let symbols = Self::current_file_facts(
                        database.as_ref(),
                        workspace,
                        &path,
                        Some(&anchor.revision.blake3),
                    )
                    .map_or_else(Vec::new, |facts| facts.symbols);
                    let named = match (&anchor.stable_symbol_id, anchor.column) {
                        (Some(id), _) => StableSymbolId::parse(id)
                            .is_some_and(|id| symbols.iter().any(|symbol| symbol.stable_id == id)),
                        (None, Some(column)) => {
                            let symbols = symbols.iter().enumerate();
                            Self::unique_symbol_at(symbols, anchor.line, column).is_some()
                        }
                        (None, None) => false,
                    };
                    // Text search can return Git-ignored configuration files absent from the index.
                    named && ManifestBuilder::default().lists_file(&workspace.root, &path)
                })
            })
    }

    fn anchor_symbol_index(
        corpus: &RepositorySymbolCorpus,
        anchor: &ResultHandleMatchAnchor,
    ) -> Option<usize> {
        match anchor.stable_symbol_id.as_deref() {
            Some(id) => corpus.symbol_index(StableSymbolId::parse(id)?),
            None => Self::unique_coordinate_symbol_index(
                corpus,
                &anchor.path,
                anchor.line,
                anchor.column,
            ),
        }
    }

    /// Require a column to select an outline by coordinates. Containment excludes
    /// the end column, even when an editor cursor there could still match a name.
    pub(super) fn unique_coordinate_symbol_index(
        corpus: &RepositorySymbolCorpus,
        path: &str,
        line: usize,
        column: Option<usize>,
    ) -> Option<usize> {
        let key = Self::normalize_relative_input_path(path);
        let indexes = corpus.symbols_by_relative_path.get(&key)?;
        let symbols = indexes.iter().map(|i| (*i, &corpus.symbols[*i]));
        Self::unique_symbol_at(symbols, line, column?)
    }

    /// Prefer a unique exact start, then the smallest enclosing span. Reject ties at either step.
    fn unique_symbol_at<'a>(
        symbols: impl Iterator<Item = (usize, &'a SymbolDefinition)> + Clone,
        line: usize,
        column: usize,
    ) -> Option<usize> {
        let mut exact = symbols.clone().filter(|(_, symbol)| {
            symbol.span.start_line == line && symbol.span.start_column == column
        });
        if let Some((index, _)) = exact.next() {
            return exact.next().is_none().then_some(index);
        }
        let mut containing = symbols
            .filter(|(_, s)| {
                let start_ok = (s.span.start_line < line)
                    || (s.span.start_line == line && s.span.start_column <= column);
                let end_ok = s.span.end_line > line
                    || (s.span.end_line == line && column < s.span.end_column);
                start_ok && end_ok
            })
            .map(|(index, s)| (s.span.end_byte.saturating_sub(s.span.start_byte), index))
            .collect::<Vec<_>>();
        containing.sort_unstable();
        let (first_size, first) = *containing.first()?;
        let tied = containing
            .get(1)
            .is_some_and(|(size, _)| *size == first_size);
        (!tied).then_some(first)
    }

    fn php_helper_prefixes() -> &'static [(&'static str, NavigationPhpHelperKind)] {
        &[
            ("__(", NavigationPhpHelperKind::Translation),
            ("trans(", NavigationPhpHelperKind::Translation),
            ("@lang(", NavigationPhpHelperKind::Translation),
            ("route(", NavigationPhpHelperKind::Route),
            ("to_route(", NavigationPhpHelperKind::Route),
            ("config(", NavigationPhpHelperKind::Config),
            ("env(", NavigationPhpHelperKind::Env),
            ("Lang::get(", NavigationPhpHelperKind::Translation),
            ("->route(", NavigationPhpHelperKind::Route),
            ("routeIs(", NavigationPhpHelperKind::Route),
            ("->routeIs(", NavigationPhpHelperKind::Route),
        ]
    }

    pub(in crate::mcp::server) fn relative_display_path(root: &Path, path: &Path) -> String {
        match path.strip_prefix(root) {
            Ok(relative_path) => {
                Self::normalize_relative_input_path(&relative_path.to_string_lossy())
            }
            Err(_) if path.is_relative() => {
                Self::normalize_relative_input_path(&path.to_string_lossy())
            }
            Err(_) => path
                .to_string_lossy()
                .replace('\\', "/")
                .trim_start_matches("./")
                .to_owned(),
        }
    }

    fn is_inline_rust_test(corpus: &RepositorySymbolCorpus, index: usize) -> bool {
        corpus
            .rust_symbol_context_by_index
            .get(index)
            .and_then(Option::as_ref)
            .is_some_and(crate::languages::RustSymbolContext::is_test_context)
    }

    /// A non-test outline is a search lead, not a second SCIP edge. Cursor rows may lack an ID.
    pub(super) fn rust_runtime_namesake(
        corpora: &[Arc<RepositorySymbolCorpus>],
        row: &NavigationLocation,
        precise_symbol: &str,
    ) -> Option<usize> {
        if crate::languages::resolver_of_symbol(precise_symbol)?.name() != "rust"
            || Self::navigation_path_class(&row.path) != "runtime"
        {
            return None;
        }
        let corpus = corpora
            .iter()
            .find(|c| c.repository_id == row.repository_id)?;
        let file = corpus.symbols_by_relative_path.get(&row.path)?;
        let start = file.partition_point(|&i| corpus.symbols[i].line < row.line);
        let in_line = file[start..]
            .iter()
            .map(|&i| (i, &corpus.symbols[i]))
            .take_while(|(_, symbol)| {
                symbol.line == row.line && symbol.span.start_column <= row.column
            });
        let index = Self::unique_symbol_at(in_line, row.line, row.column)?;
        let selected = &corpus.symbols[index];
        if selected.language != SymbolLanguage::Rust
            || selected.name != row.symbol
            || !corpus.rust_symbol_context_by_index[index]?.inside_cfg_test
        {
            return None;
        }

        // A test module can add an impl for the enclosing module's type. Compare the
        // whole header (including any trait), not just the member or type's short name.
        let parent = |i: usize| corpus.container_symbol_index_by_index[i];
        let owner = |i| {
            let Some(body) = parent(i).filter(|&p| corpus.symbols[p].kind == SymbolKind::Impl)
            else {
                return Some((parent(i), None));
            };
            let header = &corpus.symbols[body].name;
            let mut scope = parent(body);
            if let Some(module) = scope
                && corpus.symbols[module].kind == SymbolKind::Module
                && Self::is_inline_rust_test(corpus, module)
            {
                // A type declared inside the test module can shadow the outer type.
                let (_, ty) = parse_rust_impl_signature(header)?;
                if corpus
                    .symbols_by_name()
                    .named(ty)
                    .any(|j| parent(j) == scope)
                {
                    return None;
                }
                scope = parent(module);
            }
            Some((scope, Some(header)))
        };
        let selected_owner = owner(index)?;
        file.iter().copied().find_map(|i| {
            let other = &corpus.symbols[i];
            (other.name == selected.name
                && other.kind == selected.kind
                && !Self::is_inline_rust_test(corpus, i)
                && owner(i) == Some(selected_owner))
            .then_some(other.line)
        })
    }

    pub(in crate::mcp::server) fn symbol_candidate(
        corpus: &RepositorySymbolCorpus,
        symbol: SymbolDefinition,
        rank: u8,
    ) -> SymbolCandidate {
        let relative_path = Self::relative_display_path(&corpus.root, &symbol.path);
        let path_class = if matches!(
            symbol.language,
            SymbolLanguage::Rust | SymbolLanguage::Rattle
        ) && corpus
            .symbol_index(symbol.stable_id)
            .is_some_and(|i| Self::is_inline_rust_test(corpus, i))
        {
            "support"
        } else {
            Self::navigation_path_class(&relative_path)
        };
        SymbolCandidate {
            rank,
            path_class,
            repository_id: corpus.repository_id.clone(),
            root: corpus.root.clone(),
            id: symbol.stable_id.to_string(),
            kind: symbol.kind.as_str().to_owned(),
            symbol,
        }
    }

    pub(in crate::mcp::server) fn source_span_strictly_contains(
        parent: &SourceSpan,
        child: &SourceSpan,
    ) -> bool {
        let starts_before = parent.start_line < child.start_line
            || (parent.start_line == child.start_line && parent.start_column <= child.start_column);
        let ends_after = parent.end_line > child.end_line
            || (parent.end_line == child.end_line && parent.end_column >= child.end_column);
        starts_before
            && ends_after
            && (parent.start_line != child.start_line
                || parent.start_column != child.start_column
                || parent.end_line != child.end_line
                || parent.end_column != child.end_column)
    }

    pub(in crate::mcp::server) fn symbol_context_for_index(
        corpus: &RepositorySymbolCorpus,
        symbol_index: usize,
    ) -> (Option<String>, Option<String>) {
        let fits = |name: &&str| name.len() <= Self::MAX_SYMBOL_CONTEXT_BYTES;
        let container = corpus
            .container_symbol_index_by_index
            .get(symbol_index)
            .and_then(|container_index| corpus.symbols.get((*container_index)?))
            .map(|symbol| symbol.name.as_str())
            .filter(fits)
            .map(str::to_owned);
        let name = corpus
            .canonical_symbol_names
            .get(symbol_index)
            .and_then(|name| name.as_deref());
        let signature = if let Some(suffix) = corpus.goose_signature_suffixes.get(&symbol_index) {
            // Nested Goose functions have a local name but no project-wide name.
            let name = name.unwrap_or(&corpus.symbols[symbol_index].name);
            (name.len() + suffix.len() <= Self::MAX_SYMBOL_CONTEXT_BYTES)
                .then(|| format!("{name}{suffix}"))
        } else {
            name.filter(fits).map(str::to_owned)
        };
        (container, signature)
    }

    pub(in crate::mcp::server) fn symbol_context_for_stable_id(
        corpus: &RepositorySymbolCorpus,
        stable_id: StableSymbolId,
    ) -> (Option<String>, Option<String>) {
        corpus
            .symbol_index(stable_id)
            .map(|symbol_index| Self::symbol_context_for_index(corpus, symbol_index))
            .unwrap_or((None, None))
    }

    pub(in crate::mcp::server) fn build_ranked_symbol_match<'a>(
        files: &mut RankedFiles,
        corpus: &'a RepositorySymbolCorpus,
        symbol_index: usize,
        rank: u8,
        path_class_filter: Option<SearchSymbolPathClass>,
        path_regex: Option<&regex::Regex>,
    ) -> Option<RankedSymbolMatch<'a>> {
        let symbol = &corpus.symbols[symbol_index];
        let (path, file_class) = files.get_or_read(&symbol.path, || {
            let path = Self::relative_display_path(&corpus.root, &symbol.path);
            let path_class = Self::navigation_path_class(&path);
            (path.into(), path_class)
        });
        // Inline tests share a file with production code. Scope them per symbol, not per file.
        let inline_test = Self::is_inline_rust_test(corpus, symbol_index);
        let path_class = if inline_test { "support" } else { file_class };
        if let Some(path_class_filter) = path_class_filter
            && path_class_filter.is_concrete_filter()
            && path_class != path_class_filter.as_str()
        {
            return None;
        }
        if let Some(path_regex) = path_regex
            && !path_regex.is_match(&path)
        {
            return None;
        }
        Some(RankedSymbolMatch {
            rank,
            path_class_rank: Self::navigation_path_class_rank(file_class),
            context_rank: u8::from(inline_test),
            corpus,
            symbol_index,
            path,
            path_class,
        })
    }

    pub(super) fn symbol_excerpt(kind: &str, name: &str) -> String {
        if kind == "impl" && name.starts_with("impl ") {
            name.to_owned()
        } else {
            format!("{kind} {name}")
        }
    }

    /// Omit unknown columns. Substituting column 1 could select the wrong symbol on a shared line.
    pub(in crate::mcp::server) fn symbol_match(ranked: RankedSymbolMatch<'_>) -> SymbolMatch {
        let corpus = ranked.corpus;
        let symbol = &corpus.symbols[ranked.symbol_index];
        let (container, signature) = Self::symbol_context_for_index(corpus, ranked.symbol_index);
        SymbolMatch {
            match_id: None,
            target_ref: None,
            stable_symbol_id: Some(symbol.stable_id.to_string()),
            repository_id: corpus.repository_id.clone(),
            symbol: symbol.name.clone(),
            kind: symbol.kind.as_str().to_owned(),
            path: ranked.path.to_string(),
            line: symbol.line,
            column: (symbol.span.start_column > 0).then_some(symbol.span.start_column),
            excerpt: Some(
                signature
                    .clone()
                    .unwrap_or_else(|| Self::symbol_excerpt(symbol.kind.as_str(), &symbol.name)),
            ),
            path_class: Some(ranked.path_class.to_owned()),
            container,
            signature,
        }
    }

    fn qualified_symbol_matches(
        corpus: &RepositorySymbolCorpus,
        query: &str,
    ) -> impl Iterator<Item = (usize, BloodNameMatch)> {
        let nim_members = query
            .split_once('.')
            .into_iter()
            .flat_map(move |(owner, leaf)| {
                corpus
                    .symbols_by_name()
                    .starting_with(leaf)
                    .filter_map(move |i| {
                        let member = &corpus.symbols[i];
                        if member.language != SymbolLanguage::Nim
                            || !matches!(member.kind, SymbolKind::EnumCase | SymbolKind::Field)
                        {
                            return None;
                        }
                        let name = &corpus.symbols[corpus.container_symbol_index_by_index[i]?].name;
                        if !name.eq_ignore_ascii_case(owner) {
                            return None;
                        }
                        let rank = if member.name.len() != leaf.len() {
                            BloodNameMatch::Prefix
                        } else if name == owner && member.name == leaf {
                            BloodNameMatch::Whole
                        } else {
                            BloodNameMatch::IgnoringCase
                        };
                        Some((i, rank))
                    })
            });
        blood_symbols_named(
            query,
            &corpus.symbols,
            corpus.symbols_by_name(),
            &corpus.canonical_symbol_names,
        )
        .into_iter()
        .chain(scoped_symbols_named(
            query,
            &corpus.symbols,
            corpus.symbols_by_name(),
            &corpus.canonical_symbol_names,
        ))
        .chain(nim_members)
    }

    pub(in crate::mcp::server) fn ranked_full_name_matches<'a>(
        files: &mut RankedFiles,
        corpus: &'a RepositorySymbolCorpus,
        query: &str,
        path_class_filter: Option<SearchSymbolPathClass>,
        path_regex: Option<&regex::Regex>,
    ) -> Vec<RankedSymbolMatch<'a>> {
        Self::qualified_symbol_matches(corpus, query)
            .filter_map(|(symbol_index, name_match)| {
                Self::build_ranked_symbol_match(
                    files,
                    corpus,
                    symbol_index,
                    name_match as u8,
                    path_class_filter,
                    path_regex,
                )
            })
            .collect()
    }

    pub(in crate::mcp::server) fn sort_ranked_symbol_matches(
        ranked_matches: &mut [RankedSymbolMatch<'_>],
    ) {
        ranked_matches.sort_by(|left, right| {
            left.rank
                .cmp(&right.rank)
                .then(left.path_class_rank.cmp(&right.path_class_rank))
                .then(left.context_rank.cmp(&right.context_rank))
                .then_with(|| left.row_key().cmp(&right.row_key()))
        });
    }

    pub(in crate::mcp::server) fn dedup_ranked_symbol_matches(
        ranked_matches: &mut Vec<RankedSymbolMatch<'_>>,
    ) {
        ranked_matches.dedup_by(|left, right| left.row_key() == right.row_key());
    }

    /// Prose can mention names from any language. In source without outline support,
    /// a language family (e.g. JavaScript and TypeScript) is not evidence of a binding.
    pub(super) fn unsupported_navigation_source(path: &str) -> bool {
        let path = Path::new(path);
        supported_language_for_path(path, LanguageCapability::SymbolCorpus).is_none()
            && !matches!(
                crate::languages::semantic_chunk_language_for_path(path),
                Some("text" | "markdown")
            )
    }

    /// Prefer the requested file's language. With `require_disambiguation`, report tied
    /// top candidates instead of selecting the first.
    fn resolve_navigation_symbol_target(
        corpora: &[Arc<RepositorySymbolCorpus>],
        symbol_query: &str,
        repository_id_hint: Option<&str>,
        location_relative_path: Option<&str>,
        rust_hint: Option<&crate::languages::RustNavigationQueryHint>,
        require_disambiguation: bool,
        path_class_filter: Option<SearchSymbolPathClass>,
    ) -> Result<NavigationTargetSelection, ErrorData> {
        // Precise cursor links were tried before this fallback. Keep the spelling for
        // recovery, but never turn an unsupported source token into a global name query.
        if location_relative_path.is_some_and(Self::unsupported_navigation_source)
            && StableSymbolId::parse(symbol_query).is_none()
        {
            return Ok(NavigationTargetSelection::Unresolved(None));
        }
        let mut files = RankedFiles::default();
        let mut ranked = Vec::new();
        // One exact match per repository and language suffices to check cross-language coverage.
        let mut namesakes = BTreeMap::new();
        let query_looks_canonical = symbol_query.contains('\\')
            || symbol_query.contains("::")
            || symbol_query.contains('$');
        for corpus in corpora {
            let mut add = |symbol_index: usize, rank: u8| {
                let symbol = &corpus.symbols[symbol_index];
                if location_relative_path.is_none() && symbol.name == symbol_query {
                    let language = SymbolLanguage::of_names_in(&symbol.path);
                    namesakes
                        .entry((corpus.repository_id.as_str(), language))
                        .or_insert(symbol);
                }
                ranked.extend(Self::build_ranked_symbol_match(
                    &mut files,
                    corpus,
                    symbol_index,
                    rank,
                    path_class_filter,
                    None,
                ));
            };
            if let Some(id) = StableSymbolId::parse(symbol_query)
                && let Some(symbol_index) = corpus.symbol_index(id)
            {
                add(symbol_index, 0);
            }
            for (symbol_index, name_match) in Self::qualified_symbol_matches(corpus, symbol_query) {
                if name_match < BloodNameMatch::Prefix {
                    add(symbol_index, 1 + name_match as u8);
                }
            }
            if query_looks_canonical {
                for position in corpus
                    .symbols_by_canonical_name()
                    .ignoring_case(symbol_query)
                {
                    let name = corpus.canonical_symbol_names[position].as_deref();
                    add(position, if name == Some(symbol_query) { 1 } else { 2 });
                }
            }
            let name_rank_offset = if query_looks_canonical { 3 } else { 1 };
            for position in corpus.symbols_by_name().ignoring_case(symbol_query) {
                let symbol = &corpus.symbols[position];
                if let Some(rank @ 1..=2) = navigation_symbol_target_rank(symbol, symbol_query) {
                    add(position, name_rank_offset + rank - 1);
                }
            }
        }

        let language =
            location_relative_path.and_then(|path| SymbolLanguage::of_names_in(Path::new(path)));
        let fit = |candidate: &RankedSymbolMatch<'_>| {
            let is_other_language = language.is_some()
                && SymbolLanguage::of_names_in(&candidate.symbol().path) != language;
            // A file hint breaks ties between otherwise equal name matches.
            let is_elsewhere = require_disambiguation
                && location_relative_path.is_some_and(|location| *candidate.path != *location);
            (is_other_language, candidate.rank, is_elsewhere)
        };
        let mut ranked = ranked
            .into_iter()
            .map(|candidate| {
                let context = Self::navigation_symbol_context_ranks(
                    &candidate,
                    location_relative_path,
                    rust_hint,
                );
                (fit(&candidate), context, candidate)
            })
            .collect::<Vec<_>>();
        ranked.sort_by(
            |(left_fit, left_context, left), (right_fit, right_context, right)| {
                let (left_symbol, right_symbol) = (left.symbol(), right.symbol());
                let same_file = Arc::ptr_eq(&left_symbol.path, &right_symbol.path);
                left_fit
                    .cmp(right_fit)
                    .then(left_context.cmp(right_context))
                    .then(left.path_class_rank.cmp(&right.path_class_rank))
                    .then_with(|| left.corpus.repository_id.cmp(&right.corpus.repository_id))
                    .then_with(|| match same_file {
                        true => std::cmp::Ordering::Equal,
                        false => left_symbol.path.cmp(&right_symbol.path),
                    })
                    .then(left_symbol.line.cmp(&right_symbol.line))
                    .then_with(|| left_symbol.stable_id.cmp(&right_symbol.stable_id))
            },
        );
        // Context and path class order the choices for display, but cannot break
        // a tie in language, name rank and file affinity for an explicit query.
        let selected_rank_candidate_count = ranked
            .iter()
            .take_while(|candidate| candidate.0 == ranked[0].0)
            .count();
        let candidates = ranked
            .into_iter()
            .map(|(_, _, candidate)| candidate)
            .collect::<Vec<_>>();
        let candidate_count = candidates.len();
        let candidate = candidates.first().ok_or_else(|| {
            Self::symbol_not_found(
                corpora,
                "symbol not found",
                json!({
                    "symbol": symbol_query,
                    "repository_id": repository_id_hint,
                }),
            )
        })?;
        let corpus = corpora
            .iter()
            .find(|corpus| corpus.repository_id == candidate.corpus.repository_id)
            .cloned()
            .ok_or_else(|| {
                Self::internal(
                    "target symbol repository was not present in corpus set",
                    Some(json!({
                        "repository_id": candidate.corpus.repository_id.clone(),
                        "symbol_id": candidate.symbol().stable_id,
                    })),
                )
            })?;
        let multi_repo_same_rank = repository_id_hint.is_none()
            && require_disambiguation
            && selected_rank_candidate_count > 1
            && {
                let mut repos = candidates
                    .iter()
                    .take(selected_rank_candidate_count)
                    .map(|candidate| candidate.corpus.repository_id.as_str());
                let first = repos.next();
                first.is_some_and(|first_repo| repos.any(|repo| repo != first_repo))
            };
        let copy = |listed: &RankedSymbolMatch<'_>| {
            Self::symbol_candidate(listed.corpus, listed.symbol().clone(), listed.rank)
        };
        if (require_disambiguation && selected_rank_candidate_count > 1) || multi_repo_same_rank {
            let same_rank_candidates = candidates
                .iter()
                .take(selected_rank_candidate_count.min(Self::MAX_LISTED_CANDIDATES))
                .map(copy)
                .collect::<Vec<_>>();
            return Ok(NavigationTargetSelection::DisambiguationRequired(
                DisambiguationRequiredSymbolTarget {
                    candidates: same_rank_candidates,
                    candidate_count,
                    selected_rank_candidate_count,
                },
            ));
        }

        let own = SymbolLanguage::of_names_in(&candidate.symbol().path);
        let is_other = |repository_id: &str, language| {
            repository_id == candidate.corpus.repository_id && language != own
        };
        let namesakes = namesakes
            .into_iter()
            .filter(|((repository_id, language), _)| is_other(repository_id, *language))
            .map(|(_, symbol)| Self::relative_display_path(&corpus.root, &symbol.path))
            .collect();
        Ok(NavigationTargetSelection::Resolved(Box::new(
            ResolvedSymbolTarget {
                candidate: copy(candidate),
                corpus,
                candidate_count,
                selected_rank_candidate_count,
                namesakes,
                precise_symbol: None,
            },
        )))
    }

    pub(in crate::mcp::server) fn navigation_path_class(relative_path: &str) -> &'static str {
        repository_path_class(relative_path)
    }

    pub(in crate::mcp::server) fn navigation_path_class_rank(path_class: &str) -> u8 {
        repository_path_class_rank(path_class)
    }

    fn collapse_consecutive_slashes(path: &str) -> String {
        let mut collapsed = String::with_capacity(path.len());
        let mut previous_was_slash = false;
        for ch in path.chars() {
            if ch == '/' {
                if !previous_was_slash {
                    collapsed.push(ch);
                    previous_was_slash = true;
                }
            } else {
                collapsed.push(ch);
                previous_was_slash = false;
            }
        }
        collapsed
    }

    fn normalize_relative_input_path(raw_path: &str) -> String {
        if !raw_path.contains('\\')
            && raw_path
                .split('/')
                .all(|part| !matches!(part, "" | "." | ".."))
        {
            return raw_path.to_owned();
        }
        let normalized = Self::collapse_consecutive_slashes(&raw_path.replace('\\', "/"));
        let path = Path::new(&normalized);
        if path.is_absolute() {
            return Self::collapse_consecutive_slashes(normalized.trim_start_matches("./"));
        }

        let mut components = Vec::<String>::new();
        for component in path.components() {
            match component {
                Component::CurDir => {}
                Component::Normal(part) => {
                    let part = part.to_string_lossy();
                    if !part.is_empty() {
                        components.push(part.into_owned());
                    }
                }
                Component::ParentDir => {
                    if components.last().is_some_and(|part| part != "..") {
                        components.pop();
                    } else {
                        components.push("..".to_owned());
                    }
                }
                Component::RootDir | Component::Prefix(_) => {
                    return Self::collapse_consecutive_slashes(normalized.trim_start_matches("./"));
                }
            }
        }

        if components.is_empty() {
            Self::collapse_consecutive_slashes(normalized.trim_start_matches("./"))
        } else {
            components.join("/")
        }
    }

    /// Check an existing path against the repository root after resolving symlinks.
    /// Pass the joined path, not a repository-relative display name.
    pub(in crate::mcp::server) fn navigation_path_within_root(
        root: &Path,
        candidate: &Path,
    ) -> bool {
        let Ok(root_canonical) = root.canonicalize() else {
            return false;
        };
        let Ok(candidate_canonical) = candidate.canonicalize() else {
            return false;
        };
        candidate_canonical.starts_with(&root_canonical)
    }

    pub(in crate::mcp::server) fn requested_location_path_for_corpus(
        corpus: &RepositorySymbolCorpus,
        raw_path: &str,
    ) -> String {
        let path = Self::canonicalize_navigation_path(&corpus.root, raw_path);
        // The crawler skips symlinks. Resolve an editor's alias only on an outline miss,
        // never for each occurrence returned by a query.
        if !corpus.symbols_by_relative_path.contains_key(&path)
            && let Ok(file) = corpus.root.join(&path).canonicalize()
            && let Ok(root) = corpus.root.canonicalize()
            && file.starts_with(&root)
        {
            return Self::relative_display_path(&root, &file);
        }
        path
    }

    fn navigation_symbol_context_ranks(
        candidate: &RankedSymbolMatch<'_>,
        location_relative_path: Option<&str>,
        rust_hint: Option<&crate::languages::RustNavigationQueryHint>,
    ) -> (u8, u8, u8, u8, u8) {
        let symbol = candidate.symbol();
        let relative_path = &*candidate.path;
        let same_file_rank = match rust_hint {
            Some(hint) if hint.prefer_same_file => {
                if location_relative_path == Some(relative_path) {
                    0
                } else {
                    1
                }
            }
            Some(_) => 1,
            None => {
                if location_relative_path == Some(relative_path) {
                    0
                } else {
                    1
                }
            }
        };
        let method_rank = rust_hint.map_or(0, |hint| {
            if hint.prefer_method && symbol.kind != crate::indexer::SymbolKind::Method {
                1
            } else {
                0
            }
        });
        let module_rank = rust_hint.map_or(0, |hint| {
            Self::rust_navigation_module_affinity_rank(&hint.module_path_segments, relative_path)
        });
        let impl_rank = rust_hint.map_or(0, |hint| {
            if hint.enclosing_impl_type.is_none() {
                return 0;
            }
            let context = rust_enclosing_symbol_context(symbol, &candidate.corpus.symbols);
            if context
                .impl_type
                .as_deref()
                .zip(hint.enclosing_impl_type.as_deref())
                .is_some_and(|(left, right)| left.eq_ignore_ascii_case(right))
            {
                0
            } else {
                1
            }
        });
        let trait_rank = rust_hint.map_or(0, |hint| {
            if hint.enclosing_trait.is_none() {
                return 0;
            }
            let context = rust_enclosing_symbol_context(symbol, &candidate.corpus.symbols);
            let target_trait = hint.enclosing_trait.as_deref().unwrap_or_default();
            if context
                .trait_name
                .as_deref()
                .is_some_and(|value| value.eq_ignore_ascii_case(target_trait))
                || context
                    .impl_trait
                    .as_deref()
                    .is_some_and(|value| value.eq_ignore_ascii_case(target_trait))
            {
                0
            } else {
                1
            }
        });

        (
            same_file_rank,
            method_rank,
            module_rank,
            impl_rank,
            trait_rank,
        )
    }

    fn rust_navigation_module_affinity_rank(hint_segments: &[String], relative_path: &str) -> u8 {
        if hint_segments.is_empty() {
            return 0;
        }
        let candidate_segments = rust_relative_path_module_segments(relative_path);
        if candidate_segments.is_empty() {
            return 3;
        }
        if candidate_segments == hint_segments {
            return 0;
        }
        if candidate_segments.starts_with(hint_segments)
            || candidate_segments.ends_with(hint_segments)
        {
            return 0;
        }
        if hint_segments
            .iter()
            .all(|segment| candidate_segments.contains(segment))
        {
            return 1;
        }
        if hint_segments
            .iter()
            .any(|segment| candidate_segments.contains(segment))
        {
            return 2;
        }
        3
    }

    /// Pair each matching file with its repository root, excluding paths outside that root.
    fn navigation_location_files<'a>(
        corpora: &'a [Arc<RepositorySymbolCorpus>],
        raw_path: &str,
        repository_id_hint: Option<&str>,
    ) -> Vec<(&'a Path, PathBuf)> {
        corpora
            .iter()
            .filter(|corpus| {
                repository_id_hint.is_none_or(|hint| {
                    corpus.repository_id == hint || corpus.runtime_repository_id == hint
                })
            })
            .filter_map(|corpus| {
                let requested_path = Self::requested_location_path_for_corpus(corpus, raw_path);
                let absolute_path = corpus.root.join(&requested_path);
                (Self::navigation_path_within_root(&corpus.root, &absolute_path)
                    && absolute_path.is_file())
                .then_some((corpus.root.as_path(), absolute_path))
            })
            .collect()
    }

    /// Only an existing file can supply a language hint for a symbol query.
    pub(in crate::mcp::server) fn file_beside_symbol(
        corpora: &[Arc<RepositorySymbolCorpus>],
        path: Option<&str>,
        repository_id_hint: Option<&str>,
    ) -> Option<String> {
        let path = path?;
        corpora.iter().find_map(|corpus| {
            let corpora = std::slice::from_ref(corpus);
            let files = Self::navigation_location_files(corpora, path, repository_id_hint);
            (!files.is_empty()).then(|| Self::requested_location_path_for_corpus(corpus, path))
        })
    }

    /// Drop the name when the cursor identifies its occurrence, so all tools resolve by location.
    /// Redirect Rust `Self` to the enclosing type or trait name when known.
    pub(in crate::mcp::server) fn symbol_or_place<'a>(
        &self,
        corpora: &[Arc<RepositorySymbolCorpus>],
        symbol: Option<&'a str>,
        (path, line, column): (Option<&str>, Option<usize>, Option<usize>),
        repository_id_hint: Option<&str>,
    ) -> (Option<&'a str>, Option<usize>, Option<usize>) {
        let (Some(file), Some(at_line)) = (path, line) else {
            return (symbol, line, column);
        };
        let columns = symbol.map(|name| {
            Self::columns_beside_symbol(corpora, name, (file, at_line), repository_id_hint)
        });
        let columns = columns.unwrap_or_default();
        let (symbol, column) = match (symbol, column, columns.first()) {
            (Some("Self"), None, Some(first)) => (None, Some(*first.start())),
            (Some(_), Some(column), _) if columns.iter().any(|name| name.contains(&column)) => {
                (None, Some(column))
            }
            _ => (symbol, column),
        };
        if let (None, Some(cursor)) = (symbol, column)
            && SymbolLanguage::from_path(Path::new(file)) == Some(SymbolLanguage::Kotlin)
        {
            let files = Self::navigation_location_files(corpora, file, repository_id_hint);
            if let [(root, path)] = &files[..]
                && let Ok(text) = Self::read_source_line_for_navigation(root, path, at_line)
                && let Some((probe, _)) = Self::kotlin_equality_at(&text, cursor)
            {
                return (None, line, Some(probe));
            }
            return (None, line, column);
        }
        let own_type = column.filter(|_| symbol.is_none()).and_then(|column| {
            Self::rust_self_at_place(corpora, (file, at_line, column), repository_id_hint)
        });
        match own_type {
            Some(RustSelf::Named { line, column }) => (symbol, Some(line), Some(column)),
            Some(RustSelf::InMacro {
                line,
                column,
                name,
                member,
            }) if self.is_made_by_macro(corpora, file, (&name, (line, column)), member) => {
                (symbol, Some(line), Some(column))
            }
            _ => (symbol, line, column),
        }
    }

    /// Trust `Self` inside a macro only if the expansion defines the type or trait at the
    /// block head, or assigns the member to the named type.
    fn is_made_by_macro(
        &self,
        corpora: &[Arc<RepositorySymbolCorpus>],
        path: &str,
        (name, head): (&str, (usize, usize)),
        member: (usize, usize),
    ) -> bool {
        let [corpus] = corpora else {
            return false;
        };
        let budgets = self.find_references_resource_budgets();
        let Ok(precise_graph) = self.precise_graph_for_corpus(corpus, budgets) else {
            return false;
        };
        Self::macro_definitions_match(corpus, &precise_graph, path, member, |symbol| {
            if member == head {
                symbol.ends_with('#')
            } else {
                is_member_of_rust_type(symbol, name)
            }
        })
    }

    /// Require at least one definition and agreement across all expansions. A macro can
    /// omit an item or emit it more than once with different types.
    pub(in crate::mcp::server) fn macro_definitions_match(
        corpus: &RepositorySymbolCorpus,
        precise_graph: &CachedPreciseGraph,
        path: &str,
        (line, column): (usize, usize),
        matches: impl Fn(&str) -> bool,
    ) -> bool {
        let path = Self::requested_location_path_for_corpus(corpus, path);
        let mut made = precise_graph
            .graph
            .precise_definitions_in_line(&corpus.repository_id, &path, line)
            .filter(|made| made.range.start_column == column)
            .peekable();
        made.peek().is_some() && made.all(|made| matches(&made.symbol))
    }

    /// Resolve Rust `Self` only when the path identifies exactly one source file.
    pub(in crate::mcp::server) fn rust_self_at_place(
        corpora: &[Arc<RepositorySymbolCorpus>],
        (path, line, column): (&str, usize, usize),
        repository_id_hint: Option<&str>,
    ) -> Option<RustSelf> {
        let files = Self::navigation_location_files(corpora, path, repository_id_hint);
        let [(root, file)] = &files[..] else {
            return None;
        };
        if !matches!(
            SymbolLanguage::of_names_in(file),
            Some(SymbolLanguage::Rust | SymbolLanguage::Rattle)
        ) {
            return None;
        }
        rust_self_at(file, &read_text(root, file)?, line, column)
    }

    /// A line can identify a symbol without spelling its name, as with a file-level module.
    pub(in crate::mcp::server) fn is_name_off_line(
        &self,
        corpora: &[Arc<RepositorySymbolCorpus>],
        name: &str,
        (path, line): (&str, usize),
        repository_id_hint: Option<&str>,
    ) -> bool {
        let columns = Self::columns_beside_symbol(corpora, name, (path, line), repository_id_hint);
        if !columns.is_empty() {
            return false;
        }
        let named = self.resolve_navigation_request(
            corpora,
            None,
            Some(name),
            Some(path),
            Some(line),
            None,
            repository_id_hint,
        );
        let Ok(NavigationTargetSelection::Resolved(target)) = named.map(|named| named.selection)
        else {
            return true;
        };
        let SymbolCandidate { root, symbol, .. } = &target.candidate;
        let own_file = Self::relative_display_path(root, &symbol.path);
        symbol.name != name.trim()
            || symbol.line != line
            || Self::file_beside_symbol(corpora, Some(path), repository_id_hint) != Some(own_file)
    }

    /// Treat a name as external only if every occurrence on the line is external.
    fn outside_target_in_line(
        &self,
        corpora: &[Arc<RepositorySymbolCorpus>],
        name: &str,
        (path, line): (&str, usize),
        repository_id_hint: Option<&str>,
    ) -> Option<ResolvedNavigationTarget> {
        let columns = Self::columns_beside_symbol(corpora, name, (path, line), repository_id_hint);
        let columns = columns.iter().map(|name| *name.start());
        let columns = columns.collect::<Vec<_>>();
        let ([corpus], [_, ..]) = (corpora, &columns[..]) else {
            return None;
        };
        let budgets = self.find_references_resource_budgets();
        let precise_graph = self.precise_graph_for_corpus(corpus, budgets).ok()?;
        Self::outside_target_at(corpora, Some(&precise_graph), (path, line, &columns))
    }

    fn columns_beside_symbol(
        corpora: &[Arc<RepositorySymbolCorpus>],
        name: &str,
        (path, line): (&str, usize),
        repository_id_hint: Option<&str>,
    ) -> Vec<RangeInclusive<usize>> {
        let files = Self::navigation_location_files(corpora, path, repository_id_hint);
        let columns = files
            .first()
            .map(|(root, file)| Self::columns_of_name(root, file, line, name.trim()));
        columns.unwrap_or_default()
    }

    /// Count distinct names for line disambiguation. Prefer indexed ranges to avoid counting
    /// keywords and comments as names.
    pub(in crate::mcp::server) fn count_names_in_line(
        &self,
        corpora: &[Arc<RepositorySymbolCorpus>],
        path: &str,
        line: usize,
        repository_id_hint: Option<&str>,
    ) -> usize {
        let files = Self::navigation_location_files(corpora, path, repository_id_hint);
        let text = files
            .first()
            .and_then(|(root, file)| Self::read_source_line_for_navigation(root, file, line).ok())
            .unwrap_or_default();
        let known = match corpora {
            [corpus] => {
                let budgets = self.find_references_resource_budgets();
                let path = Self::requested_location_path_for_corpus(corpus, path);
                let precise = self.precise_graph_for_corpus(corpus, budgets).ok();
                precise.map_or_else(Vec::new, |precise| {
                    let graph = &precise.graph;
                    graph
                        .precise_names_in_line(&corpus.repository_id, &path, line)
                        .collect()
                })
            }
            _ => Vec::new(),
        };
        let is_in_word = |letter: char| letter.is_alphanumeric() || letter == '_';
        let words = text.split(|letter| !is_in_word(letter));
        let words = words.filter(|word| word.starts_with(|first: char| !first.is_numeric()));
        let names = match known.is_empty() {
            true => words.collect::<BTreeSet<_>>(),
            false => known.into_iter().filter_map(|at| text.get(at)).collect(),
        };
        names.len()
    }

    /// Include the cursor position immediately after each whole name, as editors do.
    fn columns_of_name(
        root: &Path,
        file: &Path,
        line: usize,
        name: &str,
    ) -> Vec<RangeInclusive<usize>> {
        let Ok(source) = Self::read_source_line_for_navigation(root, file, line) else {
            return Vec::new();
        };
        if name.is_empty() {
            return Vec::new();
        }
        let is_in_name = |letter: char| letter.is_alphanumeric() || letter == '_';
        let found = source.match_indices(name).filter_map(|(start, _)| {
            let end = start + name.len();
            let is_part =
                source[..start].ends_with(is_in_name) || source[end..].starts_with(is_in_name);
            (!is_part).then_some(start + 1..=end + 1)
        });
        found.collect()
    }

    /// Match the declaration's name, not a later use on the same line.
    fn symbol_with_name_at(
        corpora: &[Arc<RepositorySymbolCorpus>],
        name: &str,
        (path, line, column): (&str, usize, usize),
    ) -> Option<NavigationTargetSelection> {
        let [corpus] = corpora else {
            return None;
        };
        let symbols = corpus.symbols_by_relative_path.get(path)?.iter();
        let mut symbols = symbols.map(|index| &corpus.symbols[*index]);
        let symbol = symbols.find(|symbol| symbol.line == line && symbol.name == name)?;
        let columns = Self::columns_of_name(&corpus.root, &corpus.root.join(path), line, name);
        let mut columns = columns.iter();
        let own = columns.find(|columns| *columns.start() >= symbol.span.start_column)?;
        own.contains(&column).then(|| {
            let candidate = Self::symbol_candidate(corpus, symbol.clone(), 0);
            Self::selection_of_only(corpus, candidate)
        })
    }

    /// A unique corpus selection does not imply a precise index match.
    pub(in crate::mcp::server) fn selection_of_only(
        corpus: &Arc<RepositorySymbolCorpus>,
        candidate: SymbolCandidate,
    ) -> NavigationTargetSelection {
        NavigationTargetSelection::Resolved(Box::new(ResolvedSymbolTarget {
            candidate,
            corpus: Arc::clone(corpus),
            candidate_count: 1,
            selected_rank_candidate_count: 1,
            namesakes: Vec::new(),
            precise_symbol: None,
        }))
    }

    pub(in crate::mcp::server) fn validate_navigation_location_line_bounds(
        corpora: &[Arc<RepositorySymbolCorpus>],
        raw_path: &str,
        line: usize,
        repository_id_hint: Option<&str>,
    ) -> Result<(), ErrorData> {
        if line == 0 {
            return Ok(());
        }

        let matching_paths = Self::navigation_location_files(corpora, raw_path, repository_id_hint);
        if matching_paths.is_empty() {
            return Ok(());
        }

        let mut first_bounds_error = None;
        for (root, absolute_path) in &matching_paths {
            let snapshot = FileContentSnapshot::from_path(root, absolute_path).map_err(|err| {
                Self::map_lossy_line_slice_error(absolute_path, LossyLineSliceError::Io(err))
            })?;
            match snapshot.read_line_slice_lossy(line, Some(line), usize::MAX) {
                Ok(_) => return Ok(()),
                Err(error) => {
                    first_bounds_error.get_or_insert_with(|| {
                        Self::map_lossy_line_slice_error(absolute_path, error)
                    });
                }
            }
        }

        if let Some(error) = first_bounds_error {
            return Err(error);
        }

        Ok(())
    }

    fn resolve_navigation_symbol_query_from_location(
        corpora: &[Arc<RepositorySymbolCorpus>],
        raw_path: &str,
        line: usize,
        column: Option<usize>,
        repository_id_hint: Option<&str>,
    ) -> Result<String, ErrorData> {
        if line == 0 {
            return Err(Self::invalid_params(
                "line must be greater than zero",
                Some(json!({
                    "line": line,
                })),
            ));
        }
        if column == Some(0) {
            return Err(Self::invalid_params(
                "column must be greater than zero when provided",
                Some(json!({
                    "column": column,
                })),
            ));
        }

        let mut files = BTreeMap::new();
        for corpus in corpora {
            let requested_path = Self::requested_location_path_for_corpus(corpus, raw_path);
            let Some(symbol_indices) = corpus.symbols_by_relative_path.get(&requested_path) else {
                continue;
            };
            let end = symbol_indices.partition_point(|&index| {
                let symbol = &corpus.symbols[index];
                (symbol.line, symbol.span.start_column) <= (line, column.unwrap_or(usize::MAX))
            });
            if end > 0 {
                files.insert(
                    corpus.repository_id.as_str(),
                    (corpus, &symbol_indices[..end]),
                );
            }
        }

        if repository_id_hint.is_none() && files.len() > 1 {
            return Err(Self::invalid_params(
                "location path is ambiguous across adopted repositories; pass repository_id",
                Some(json!({
                    "path": raw_path,
                    "line": line,
                    "column": column,
                    "repository_ids": files.keys().collect::<Vec<_>>(),
                })),
            ));
        }

        files
            .into_values()
            .next()
            .and_then(|(corpus, indices)| {
                let symbols = indices.iter().map(|&i| (i, &corpus.symbols[i]));
                // Match copied text targets: a finished sibling never owns the cursor.
                // Only a line-only hint can use the nearest preceding declaration.
                let index = match column {
                    Some(column) => Self::unique_symbol_at(symbols, line, column)?,
                    None => {
                        symbols
                            .max_by_key(|(_, symbol)| {
                                (
                                    symbol.line,
                                    symbol.span.start_column,
                                    std::cmp::Reverse(symbol.stable_id),
                                )
                            })?
                            .0
                    }
                };
                Some(corpus.symbols[index].stable_id.to_string())
            })
            .ok_or_else(|| {
                Self::symbol_not_found(
                    corpora,
                    "symbol not found at location",
                    json!({
                        "path": raw_path,
                        "line": line,
                        "column": column,
                        "repository_id": repository_id_hint,
                    }),
                )
            })
    }

    /// A miss is retryable while any searched corpus is incomplete.
    fn symbol_not_found(
        corpora: &[Arc<RepositorySymbolCorpus>],
        message: &str,
        mut data: Value,
    ) -> ErrorData {
        if !corpora.iter().any(|corpus| corpus.is_incomplete) {
            return Self::resource_not_found(message, Some(data));
        }
        data["retryable"] = json!(true);
        data["correction_hint"] = json!(INDEX_HINT);
        Self::resource_not_found(
            format!("{message}, but Frigg is still writing the index of this repository"),
            Some(data),
        )
    }

    /// Prefer the longest operator covering the cursor. Probe its last byte because SCIP
    /// cursor lookup also accepts the position just after the left operand in `a==b`.
    fn kotlin_equality_at(text: &str, column: usize) -> Option<(usize, &str)> {
        let offset = column.checked_sub(1)?;
        if !matches!(text.as_bytes().get(offset), Some(b'!' | b'=')) {
            return None;
        }
        [3, 2].into_iter().find_map(|width| {
            (offset.saturating_sub(width - 1)..=offset).find_map(|start| {
                let op = text.get(start..start + width)?;
                matches!(op, "===" | "!==" | "==" | "!=").then_some((start + width, op))
            })
        })
    }

    /// In `import "file" as name : Type`, only the alias and type can name symbols.
    pub(super) fn roc_import_at(line: &str, offset: usize) -> Option<&str> {
        let rest = line.trim_start().strip_prefix("import")?.trim_start();
        let start = line.len() - rest.len();
        let (path, suffix) = rest.strip_prefix('"')?.split_once('"')?;
        (!path.is_empty()
            && (start..=start + path.len() + 1).contains(&offset)
            && suffix.split_whitespace().next() == Some("as"))
        .then_some(path)
    }

    /// Require a repository hint when the same path exists in multiple repositories.
    /// A language resolver's scoped selection takes precedence over the token spelling.
    pub(in crate::mcp::server) fn navigation_symbol_query_token_from_location(
        corpora: &[Arc<RepositorySymbolCorpus>],
        repository_id_hint: Option<&str>,
        raw_path: &str,
        line: usize,
        column: usize,
    ) -> Option<NavigationLocationTokenHint> {
        if repository_id_hint.is_none()
            && corpora
                .iter()
                .filter(|corpus| {
                    let requested_path = Self::requested_location_path_for_corpus(corpus, raw_path);
                    let absolute_path = corpus.root.join(&requested_path);
                    Self::navigation_path_within_root(&corpus.root, &absolute_path)
                        && absolute_path.is_file()
                })
                .take(2)
                .count()
                > 1
        {
            return None;
        }

        for corpus in corpora {
            if let Some(repository_id_hint) = repository_id_hint
                && corpus.repository_id != repository_id_hint
                && corpus.runtime_repository_id != repository_id_hint
            {
                continue;
            }
            let requested_path = Self::requested_location_path_for_corpus(corpus, raw_path);
            let absolute_path = corpus.root.join(&requested_path);
            if !Self::navigation_path_within_root(&corpus.root, &absolute_path) {
                continue;
            }
            let language =
                supported_language_for_path(&absolute_path, LanguageCapability::StructuralSearch);
            if matches!(
                language,
                Some(SymbolLanguage::Rust | SymbolLanguage::Rattle)
            ) {
                let Ok(source) = workspace_file::read_to_string(&corpus.root, &absolute_path)
                else {
                    continue;
                };
                if let Some(rust_hint) =
                    rust_navigation_query_hint_from_source(&absolute_path, &source, line, column)
                    && !rust_hint.symbol_query.is_empty()
                {
                    return Some(NavigationLocationTokenHint {
                        symbol_query: rust_hint.symbol_query.clone(),
                        relative_path: requested_path,
                        resolution_source: "location_token_rust",
                        helper_kind: None,
                        rust_hint: Some(rust_hint),
                        scoped_selection: None,
                    });
                }
                let Some(offset) = byte_offset_for_line_column(&source, line, column) else {
                    continue;
                };
                let Some(token) = Self::identifier_token_around_offset(&source, offset) else {
                    continue;
                };
                if !token.is_empty() {
                    return Some(NavigationLocationTokenHint {
                        symbol_query: token,
                        relative_path: requested_path,
                        resolution_source: "location_token",
                        helper_kind: None,
                        rust_hint: None,
                        // A word outside Rattle program tokens can be embedded proof text.
                        scoped_selection: (language == Some(SymbolLanguage::Rattle))
                            .then_some(NavigationTargetSelection::Unresolved(None)),
                    });
                }
                continue;
            }

            let Ok(line_source) =
                Self::read_source_line_for_navigation(&corpus.root, &absolute_path, line)
            else {
                continue;
            };
            let Some(offset) = byte_offset_for_line_column(&line_source, 1, column) else {
                continue;
            };
            // Without a precise link, data and equality operators must not select nearby names.
            let data = if is_blood_manifest_path(&absolute_path) {
                Self::identifier_token_around_offset(&line_source, offset)
            } else if language == Some(SymbolLanguage::Roc) {
                Self::roc_import_at(&line_source, offset)
                    .or_else(|| {
                        // Recovery can omit `write!` in `File.write! arg`. Neither `write`
                        // nor the enclosing lambda is a binding for that qualified call.
                        let (left, right) = line_source.split_at_checked(offset)?;
                        let ident = |c: char| c == '_' || c.is_alphanumeric();
                        let before = left.trim_end_matches(ident);
                        let after = right.trim_start_matches(ident);
                        if !before.ends_with('.')
                            || !after.starts_with('!')
                            || after.starts_with("!=")
                        {
                            return None;
                        }
                        let end = line_source.len() - after.len();
                        (end > before.len()).then(|| &line_source[before.len()..=end])
                    })
                    .map(str::to_owned)
            } else if language == Some(SymbolLanguage::Kotlin) {
                Self::kotlin_equality_at(&line_source, column).map(|(_, op)| op.to_owned())
            } else {
                None
            };
            if let Some(name) = data {
                return Some(NavigationLocationTokenHint {
                    symbol_query: name,
                    relative_path: requested_path,
                    resolution_source: "location_token",
                    helper_kind: None,
                    rust_hint: None,
                    scoped_selection: Some(NavigationTargetSelection::Unresolved(None)),
                });
            }
            // Resolved Roc hooks already have an exact SCIP span. Otherwise scanning
            // ahead can select the right operand or a word inside a string.
            if language == Some(SymbolLanguage::Roc)
                && let Some(operator) = (offset.saturating_sub(1)..=offset)
                    .filter_map(|start| line_source.get(start..start + 2))
                    .find(|op| matches!(*op, "==" | "!=" | "<=" | ">="))
                    .or_else(|| {
                        let (left, right) = line_source.split_at_checked(offset)?;
                        let token = right.get(..1)?;
                        match token {
                            "<" if !left.ends_with("..") && !right[1..].starts_with(['-', '|']) => {
                                Some(token)
                            }
                            ">" if !left.ends_with(['-', '=', '|']) => Some(token),
                            "-" if !left.ends_with('<') && !right.starts_with("->") => Some(token),
                            "+" | "\"" => Some(token),
                            _ => None,
                        }
                    })
            {
                return Some(NavigationLocationTokenHint {
                    symbol_query: operator.to_owned(),
                    relative_path: requested_path,
                    resolution_source: "location_token",
                    helper_kind: None,
                    rust_hint: None,
                    scoped_selection: Some(NavigationTargetSelection::Unresolved(None)),
                });
            }
            if matches!(language, Some(SymbolLanguage::Php | SymbolLanguage::Blade))
                && let Some((token, helper_kind)) =
                    Self::php_helper_string_token_around_offset(&line_source, offset)
            {
                return Some(NavigationLocationTokenHint {
                    symbol_query: token,
                    relative_path: requested_path,
                    resolution_source: "location_token_php_helper",
                    helper_kind: Some(helper_kind),
                    rust_hint: None,
                    scoped_selection: None,
                });
            }
            if language == Some(SymbolLanguage::Blood)
                && let Ok(source) = workspace_file::read_to_string(&corpus.root, &absolute_path)
                && let Some(offset) = byte_offset_for_line_column(&source, line, column)
                && let Some(name) =
                    Self::blood_name_at(corpus, &requested_path, line, &source, offset)
            {
                return Some(NavigationLocationTokenHint {
                    symbol_query: name,
                    relative_path: requested_path,
                    resolution_source: "location_token_blood",
                    helper_kind: None,
                    rust_hint: None,
                    scoped_selection: None,
                });
            }
            if language == Some(SymbolLanguage::Goose) {
                let source = workspace_file::read_to_string(&corpus.root, &absolute_path).ok()?;
                let offset = byte_offset_for_line_column(&source, line, column)?;
                let named = goose_symbols_at(
                    corpus.goose_symbols(),
                    &absolute_path,
                    &source,
                    offset,
                    |path| corpus.source_within_root(path),
                );
                let around = || {
                    let file_symbols = corpus.symbols_by_relative_path.get(&requested_path)?;
                    let span = |index: &usize| &corpus.symbols[*index].span;
                    file_symbols
                        .iter()
                        .copied()
                        .filter(|index| {
                            (span(index).start_byte..span(index).end_byte).contains(&offset)
                        })
                        .max_by_key(|index| span(index).start_byte)
                };
                // Ranking the spelling again would reintroduce incompatible overloads.
                let candidate = |&index: &usize| {
                    Self::symbol_candidate(corpus, corpus.symbols[index].clone(), 0)
                };
                let choices = named
                    .as_ref()
                    .map(|hits| (hits.indices.as_slice(), &hits.overload_names));
                let (symbol_query, scoped_selection) = match choices {
                    Err(kind) => (
                        Self::identifier_token_around_offset(&source, offset)
                            .unwrap_or_else(|| (*kind).to_owned()),
                        Some(NavigationTargetSelection::Unresolved(None)),
                    ),
                    Ok(([], _)) => (corpus.symbols[around()?].stable_id.to_string(), None),
                    Ok(([only], _)) => (
                        corpus.symbols[*only].name.clone(),
                        Some(Self::selection_of_only(corpus, candidate(only))),
                    ),
                    Ok((indices @ [first, ..], names)) => (
                        corpus.symbols[*first].name.clone(),
                        Some(NavigationTargetSelection::DisambiguationRequired(
                            DisambiguationRequiredSymbolTarget {
                                candidates: indices
                                    .iter()
                                    .take(Self::MAX_LISTED_CANDIDATES)
                                    .map(|index| {
                                        let mut candidate = candidate(index);
                                        if let Some(name) = names.get(index) {
                                            candidate.symbol.line = name.row + 1;
                                            candidate.symbol.span.start_column = name.column + 1;
                                        }
                                        candidate
                                    })
                                    .collect(),
                                candidate_count: indices.len(),
                                selected_rank_candidate_count: indices.len(),
                            },
                        )),
                    ),
                };
                return Some(NavigationLocationTokenHint {
                    symbol_query,
                    relative_path: requested_path,
                    resolution_source: if scoped_selection.is_some() {
                        "location_token_goose"
                    } else {
                        "location_enclosing_symbol"
                    },
                    helper_kind: None,
                    rust_hint: None,
                    scoped_selection,
                });
            }
            // A punctuation cursor before a Blood interpolation belongs to the
            // enclosing expression. The `$` itself has its own precise lookup.
            let mut text = line_source.as_str();
            if language == Some(SymbolLanguage::Blood)
                && let Some(next) = text.get(offset..)?.find('$')
                && next > 0
            {
                text = &text[..offset + next];
            }
            let Some(token) = Self::identifier_token_around_offset(text, offset) else {
                continue;
            };
            if !token.is_empty() {
                return Some(NavigationLocationTokenHint {
                    symbol_query: token,
                    relative_path: requested_path,
                    resolution_source: "location_token",
                    helper_kind: None,
                    rust_hint: None,
                    scoped_selection: None,
                });
            }
        }
        None
    }

    /// Resolve a dotted Blood path to its qualified declaration name.
    fn blood_name_at(
        corpus: &RepositorySymbolCorpus,
        relative_path: &str,
        line: usize,
        source: &str,
        offset: usize,
    ) -> Option<String> {
        let line_start = source[..offset]
            .rfind('\n')
            .map_or(0, |newline| newline + 1);
        let line_source = source[line_start..].lines().next()?;
        let written = blood_path_at(line_source, offset - line_start)?;
        let file_symbols = corpus.symbols_by_relative_path.get(relative_path)?;
        let namespace = blood_namespace_at(
            file_symbols.iter().map(|index| &corpus.symbols[*index]),
            line,
        );
        // Follow compiler lookup order: current namespace, literal path, then `std` prelude.
        let declared_name = |written: &str| {
            [
                format!("{namespace}.{written}"),
                written.to_owned(),
                format!("std.{written}"),
            ]
            .into_iter()
            .find(|name| {
                blood_symbols_named(
                    name,
                    &corpus.symbols,
                    corpus.symbols_by_name(),
                    &corpus.canonical_symbol_names,
                )
                .iter()
                .any(|(_, name_match)| *name_match == BloodNameMatch::Whole)
            })
        };
        declared_name(written).or_else(|| {
            // For `cart.total`, try `total` on the declared receiver type.
            let (_, method) = written.rsplit_once('.')?;
            let method_start = line_start + line_source[..offset - line_start].rfind('.')? + 1;
            let owner = blood_path_prefix(blood_receiver_type(&source[..method_start])?);
            declared_name(&format!("{owner}.{method}"))
        })
    }

    pub(super) fn read_source_line_for_navigation(
        root: &Path,
        path: &Path,
        line: usize,
    ) -> std::io::Result<String> {
        if line == 0 {
            return Ok(String::new());
        }
        let file = workspace_file::open(root, path)?;
        let mut reader = BufReader::new(file);
        let mut buffer = String::new();
        for current_line in 1..=line {
            buffer.clear();
            let bytes_read = reader.read_line(&mut buffer)?;
            if bytes_read == 0 {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::UnexpectedEof,
                    "line out of range",
                ));
            }
            if current_line == line {
                while buffer.ends_with('\n') || buffer.ends_with('\r') {
                    buffer.pop();
                }
                return Ok(buffer);
            }
        }
        Ok(String::new())
    }

    pub(in crate::mcp::server) fn php_helper_string_token_around_offset(
        source: &str,
        offset: usize,
    ) -> Option<(String, NavigationPhpHelperKind)> {
        let bytes = source.as_bytes();
        if bytes.is_empty() {
            return None;
        }
        let mut offset = offset.min(bytes.len().saturating_sub(1));
        while offset > 0 && !source.is_char_boundary(offset) {
            offset -= 1;
        }
        let line_start = source[..offset]
            .rfind('\n')
            .map(|index| index + 1)
            .unwrap_or(0);
        let line_end = source[offset..]
            .find('\n')
            .map(|delta| offset + delta)
            .unwrap_or(source.len());
        if let Some((quote_start, quote_end)) =
            Self::enclosing_simple_quoted_span_in_line(source, line_start, line_end, offset)
            && let Some(helper_match) =
                Self::php_helper_token_for_quote_span(source, line_start, quote_start, quote_end)
        {
            return Some(helper_match);
        }

        Self::php_helper_token_for_helper_call_span(source, line_start, line_end, offset)
    }

    fn php_helper_token_for_quote_span(
        source: &str,
        line_start: usize,
        quote_start: usize,
        quote_end: usize,
    ) -> Option<(String, NavigationPhpHelperKind)> {
        let literal = source[quote_start + 1..quote_end].trim();
        if literal.is_empty() || literal.contains('\n') || literal.contains('\r') {
            return None;
        }

        let prefix = source[line_start..quote_start].trim_end();
        Self::php_helper_prefixes()
            .iter()
            .find_map(|(suffix, kind)| {
                prefix
                    .ends_with(suffix)
                    .then(|| (literal.to_owned(), *kind))
            })
    }

    fn php_helper_token_for_helper_call_span(
        source: &str,
        line_start: usize,
        line_end: usize,
        offset: usize,
    ) -> Option<(String, NavigationPhpHelperKind)> {
        let line = &source[line_start..line_end];
        let bytes = source.as_bytes();
        let mut best_match: Option<(usize, usize, String, NavigationPhpHelperKind)> = None;

        for (suffix, _kind) in Self::php_helper_prefixes() {
            for (match_offset, _) in line.match_indices(suffix) {
                let helper_start = line_start + match_offset;
                let search_start = helper_start + suffix.len();
                let Some((quote_start, quote_end)) =
                    Self::first_simple_quoted_span_in_line(source, search_start, line_end)
                else {
                    continue;
                };
                let Some((literal, helper_kind)) = Self::php_helper_token_for_quote_span(
                    source,
                    helper_start,
                    quote_start,
                    quote_end,
                ) else {
                    continue;
                };
                let mut helper_end = quote_end.saturating_add(1);
                while helper_end < line_end && bytes[helper_end].is_ascii_whitespace() {
                    helper_end += 1;
                }
                if helper_end < line_end && bytes[helper_end] == b')' {
                    helper_end += 1;
                }
                if offset < helper_start || offset >= helper_end {
                    continue;
                }

                let candidate = (
                    helper_end - helper_start,
                    helper_start,
                    literal,
                    helper_kind,
                );
                if best_match
                    .as_ref()
                    .is_none_or(|current| (candidate.0, candidate.1) < (current.0, current.1))
                {
                    best_match = Some(candidate);
                }
            }
        }

        best_match.map(|(_, _, literal, kind)| (literal, kind))
    }

    pub(super) fn first_simple_quoted_span_in_line(
        source: &str,
        search_start: usize,
        line_end: usize,
    ) -> Option<(usize, usize)> {
        let bytes = source.as_bytes();
        let mut start = search_start;
        while start < line_end {
            let quote = bytes[start];
            if (quote == b'\'' || quote == b'"') && !Self::is_escaped_byte(bytes, start) {
                let mut end = start + 1;
                while end < line_end {
                    if bytes[end] == quote && !Self::is_escaped_byte(bytes, end) {
                        return Some((start, end));
                    }
                    end += 1;
                }
                return None;
            }
            start += 1;
        }
        None
    }

    fn enclosing_simple_quoted_span_in_line(
        source: &str,
        line_start: usize,
        line_end: usize,
        offset: usize,
    ) -> Option<(usize, usize)> {
        let bytes = source.as_bytes();
        let mut best_span: Option<(usize, usize)> = None;
        for start in line_start..line_end {
            let quote = bytes[start];
            if quote != b'\'' && quote != b'"' {
                continue;
            }
            if Self::is_escaped_byte(bytes, start) {
                continue;
            }

            let mut end = start + 1;
            while end < line_end {
                if bytes[end] == quote && !Self::is_escaped_byte(bytes, end) {
                    if offset > start
                        && offset < end
                        && best_span.as_ref().is_none_or(|(best_start, best_end)| {
                            end.saturating_sub(start) < best_end.saturating_sub(*best_start)
                        })
                    {
                        best_span = Some((start, end));
                    }
                    break;
                }
                end += 1;
            }
        }
        best_span
    }

    fn is_escaped_byte(bytes: &[u8], index: usize) -> bool {
        if index == 0 {
            return false;
        }
        let mut backslash_count = 0usize;
        let mut probe = index;
        while probe > 0 {
            probe -= 1;
            if bytes[probe] != b'\\' {
                break;
            }
            backslash_count += 1;
        }
        backslash_count % 2 == 1
    }

    pub(in crate::mcp::server) fn identifier_token_around_offset(
        source: &str,
        offset: usize,
    ) -> Option<String> {
        fn is_identifier_byte(byte: u8) -> bool {
            byte.is_ascii_alphanumeric() || byte == b'_'
        }

        let bytes = source.as_bytes();
        if bytes.is_empty() {
            return None;
        }
        let mut index = offset.min(bytes.len().saturating_sub(1));
        if !is_identifier_byte(bytes[index]) {
            if index > 0 && is_identifier_byte(bytes[index - 1]) {
                index -= 1;
            } else {
                let mut probe = index;
                while probe < bytes.len()
                    && !is_identifier_byte(bytes[probe])
                    && bytes[probe] != b'\n'
                {
                    probe += 1;
                }
                if probe >= bytes.len() || !is_identifier_byte(bytes[probe]) {
                    return None;
                }
                index = probe;
            }
        }

        let mut start = index;
        while start > 0 && is_identifier_byte(bytes[start - 1]) {
            start -= 1;
        }
        let mut end = index + 1;
        while end < bytes.len() && is_identifier_byte(bytes[end]) {
            end += 1;
        }
        (start < end).then(|| source[start..end].to_owned())
    }

    /// Resolve against the supplied corpora without loading SCIP. An explicit name
    /// takes precedence over coordinates and requires disambiguation on a tie.
    pub(in crate::mcp::server) fn resolve_navigation_target(
        corpora: &[Arc<RepositorySymbolCorpus>],
        symbol: Option<&str>,
        path: Option<&str>,
        line: Option<usize>,
        column: Option<usize>,
        repository_id_hint: Option<&str>,
    ) -> Result<ResolvedNavigationTarget, ErrorData> {
        if let Some(symbol) = symbol {
            let query = symbol.trim();
            if query.is_empty() {
                return Err(Self::invalid_params("symbol must not be empty", None));
            }
            let file = Self::file_beside_symbol(corpora, path, repository_id_hint);
            let target = Self::resolve_navigation_symbol_target(
                corpora,
                query,
                repository_id_hint,
                file.as_deref(),
                None,
                true,
                None,
            )?;
            return Ok(ResolvedNavigationTarget {
                symbol_query: query.to_owned(),
                selection: target,
                resolution_source: "symbol",
                precise_graph: None,
            });
        }

        let raw_path = path.ok_or_else(|| {
            Self::invalid_params("either `symbol` or (`path` + `line`) is required", None)
        })?;
        if raw_path.trim().is_empty() {
            return Err(Self::invalid_params(
                "path must not be empty when provided",
                None,
            ));
        }
        let line = line
            .ok_or_else(|| Self::invalid_params("line is required when resolving by path", None))?;
        let location_hint = column.and_then(|column| {
            Self::navigation_symbol_query_token_from_location(
                corpora,
                repository_id_hint,
                raw_path,
                line,
                column,
            )
        });
        Self::resolve_navigation_target_from_location_hint(
            corpora,
            raw_path,
            line,
            column,
            repository_id_hint,
            location_hint,
        )
    }

    /// Apply the same path-class filter as `search_symbol` so selection cannot hide its target.
    pub(in crate::mcp::server) fn resolve_navigation_symbol_request_with_path_class(
        corpora: &[Arc<RepositorySymbolCorpus>],
        symbol: &str,
        path_class: SearchSymbolPathClass,
        repository_id_hint: Option<&str>,
    ) -> Result<ResolvedNavigationTarget, ErrorData> {
        let query = symbol.trim();
        if query.is_empty() {
            return Err(Self::invalid_params("symbol must not be empty", None));
        }
        let target = Self::resolve_navigation_symbol_target(
            corpora,
            query,
            repository_id_hint,
            None,
            None,
            true,
            Some(path_class),
        )?;
        Ok(ResolvedNavigationTarget {
            symbol_query: query.to_owned(),
            selection: target,
            resolution_source: "symbol",
            precise_graph: None,
        })
    }

    pub(in crate::mcp::server) fn resolve_navigation_target_from_location_hint(
        corpora: &[Arc<RepositorySymbolCorpus>],
        raw_path: &str,
        line: usize,
        column: Option<usize>,
        repository_id_hint: Option<&str>,
        location_hint: Option<NavigationLocationTokenHint>,
    ) -> Result<ResolvedNavigationTarget, ErrorData> {
        Self::validate_navigation_location_line_bounds(
            corpora,
            raw_path,
            line,
            repository_id_hint,
        )?;
        if let Some(location_hint) = location_hint
            && let Ok(target) = location_hint
                .scoped_selection
                .or_else(|| {
                    let place = (location_hint.relative_path.as_str(), line, column?);
                    Self::symbol_with_name_at(corpora, &location_hint.symbol_query, place)
                })
                .map_or_else(
                    || {
                        Self::resolve_navigation_symbol_target(
                            corpora,
                            &location_hint.symbol_query,
                            repository_id_hint,
                            Some(location_hint.relative_path.as_str()),
                            location_hint.rust_hint.as_ref(),
                            false,
                            None,
                        )
                    },
                    Ok,
                )
        {
            return Ok(ResolvedNavigationTarget {
                symbol_query: location_hint.symbol_query,
                selection: target,
                resolution_source: location_hint.resolution_source,
                precise_graph: None,
            });
        }
        let symbol_query = Self::resolve_navigation_symbol_query_from_location(
            corpora,
            raw_path,
            line,
            column,
            repository_id_hint,
        )?;
        let target = Self::resolve_navigation_symbol_target(
            corpora,
            &symbol_query,
            repository_id_hint,
            None,
            None,
            false,
            None,
        )?;
        Ok(ResolvedNavigationTarget {
            symbol_query,
            selection: target,
            resolution_source: "location_enclosing_symbol",
            precise_graph: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{FriggMcpServer, NavigationPhpHelperKind, RepositorySymbolCorpus};
    use crate::indexer::{SourceSpan, SymbolDefinition, SymbolKind, byte_offset_for_line_column};
    use crate::languages::SymbolLanguage;
    use std::collections::BTreeMap;
    use std::fs;
    use std::path::{Path, PathBuf};

    fn coordinate_corpus(spans: &[(usize, usize, usize, usize)]) -> RepositorySymbolCorpus {
        let symbols = spans
            .iter()
            .enumerate()
            .map(
                |(index, (start_line, start_column, end_line, end_column))| SymbolDefinition {
                    stable_id: blake3::Hash::from_bytes([index as u8; 32]).into(),
                    language: SymbolLanguage::Rust,
                    kind: SymbolKind::Function,
                    name: format!("symbol_{index}"),
                    path: Path::new("src/lib.rs").into(),
                    line: *start_line,
                    span: SourceSpan {
                        start_byte: start_line.saturating_mul(1_000) + start_column,
                        end_byte: end_line.saturating_mul(1_000) + end_column,
                        start_line: *start_line,
                        start_column: *start_column,
                        end_line: *end_line,
                        end_column: *end_column,
                    },
                },
            )
            .collect::<Vec<_>>();
        RepositorySymbolCorpus {
            repository_id: "repo".to_owned(),
            runtime_repository_id: "repo".to_owned(),
            root: PathBuf::from("/repo"),
            root_signature: "snapshot".to_owned(),
            source_paths: vec![PathBuf::from("src/lib.rs")],
            container_symbol_index_by_index: vec![None; symbols.len()],
            canonical_symbol_names: vec![None; symbols.len()],
            symbols_by_relative_path: BTreeMap::from([(
                "src/lib.rs".to_owned(),
                (0..symbols.len()).collect(),
            )]),
            positions_by_stable_id: (0..symbols.len()).collect(),
            rust_symbol_context_by_index: vec![None; symbols.len()],
            symbols,
            ..RepositorySymbolCorpus::default()
        }
    }

    #[test]
    fn coordinate_target_prefers_exact_start_and_rejects_missing_or_tied_anchors() {
        let exact = coordinate_corpus(&[(1, 1, 20, 1), (5, 8, 5, 14)]);
        assert_eq!(
            FriggMcpServer::unique_coordinate_symbol_index(&exact, "src/lib.rs", 5, Some(8),),
            Some(1),
            "an exact symbol start must win over an enclosing symbol"
        );
        assert_eq!(
            FriggMcpServer::unique_coordinate_symbol_index(&exact, "src/lib.rs", 5, Some(10),),
            Some(1),
            "the unique smallest enclosing symbol must be selected"
        );
        assert_eq!(
            FriggMcpServer::unique_coordinate_symbol_index(&exact, "src/lib.rs", 5, Some(14),),
            Some(0),
            "a symbol's exclusive end column must not count as containment"
        );
        assert_eq!(
            FriggMcpServer::unique_coordinate_symbol_index(&exact, "src/lib.rs", 5, None),
            None,
            "a coordinate target without a column is insufficient"
        );

        let tied = coordinate_corpus(&[(5, 2, 5, 12), (5, 4, 5, 14)]);
        assert_eq!(
            FriggMcpServer::unique_coordinate_symbol_index(&tied, "src/lib.rs", 5, Some(8),),
            None,
            "equal-smallest enclosing candidates must not select the first row"
        );

        let same_start = coordinate_corpus(&[(5, 2, 5, 12), (5, 2, 5, 14)]);
        assert_eq!(
            FriggMcpServer::unique_coordinate_symbol_index(&same_start, "src/lib.rs", 5, Some(2),),
            None,
            "two symbols with the same start must not select the smaller one"
        );
    }

    #[test]
    fn navigation_relative_input_path_collapses_double_slash_segments() {
        assert_eq!(
            FriggMcpServer::normalize_relative_input_path("src//lib.rs"),
            "src/lib.rs"
        );
        assert_eq!(
            FriggMcpServer::normalize_relative_input_path("src///lib.rs"),
            "src/lib.rs"
        );
        assert_eq!(
            FriggMcpServer::normalize_relative_input_path("./src//lib.rs"),
            "src/lib.rs"
        );
        assert_eq!(
            FriggMcpServer::normalize_relative_input_path("crates//cli//src//lib.rs"),
            "crates/cli/src/lib.rs"
        );
    }

    #[test]
    fn navigation_relative_input_path_collapses_internal_parent_segments() {
        assert_eq!(
            FriggMcpServer::normalize_relative_input_path(
                r".\crates\cli\src\..\src\navigation_resolution.rs"
            ),
            "crates/cli/src/navigation_resolution.rs"
        );
        assert_eq!(
            FriggMcpServer::normalize_relative_input_path(
                "./crates/cli/src/../src/navigation_resolution.rs"
            ),
            "crates/cli/src/navigation_resolution.rs"
        );
        assert_eq!(
            FriggMcpServer::normalize_relative_input_path("../frigg/src/lib.rs"),
            "../frigg/src/lib.rs"
        );
    }

    #[test]
    fn relative_display_path_collapses_internal_parent_segments_under_root() {
        let root = Path::new("/workspace/frigg");
        let path = root.join("crates/cli/src/../src/navigation_resolution.rs");

        assert_eq!(
            FriggMcpServer::relative_display_path(root, &path),
            "crates/cli/src/navigation_resolution.rs"
        );
    }

    #[test]
    fn php_helper_string_token_extracts_laravel_translation_literal() {
        let source = "{{ __('Settings') }}\n";
        let offset = byte_offset_for_line_column(source, 1, 10).expect("offset should resolve");
        assert_eq!(
            FriggMcpServer::php_helper_string_token_around_offset(source, offset),
            Some(("Settings".to_owned(), NavigationPhpHelperKind::Translation))
        );
    }

    #[test]
    fn php_helper_string_token_extracts_blade_attribute_route_literal() {
        let source = r#"<x-nav-link href="{{ route('dashboard') }}">Dashboard</x-nav-link>"#;
        let offset = byte_offset_for_line_column(source, 1, 31).expect("offset should resolve");
        assert_eq!(
            FriggMcpServer::php_helper_string_token_around_offset(source, offset),
            Some(("dashboard".to_owned(), NavigationPhpHelperKind::Route))
        );
    }

    #[test]
    fn php_helper_string_token_extracts_route_literal_from_helper_prefix_offset() {
        let source = r#"<x-nav-link href="{{ route('dashboard') }}">Dashboard</x-nav-link>"#;
        let route_column = source.find("route(").expect("helper should exist") + 3;
        let offset =
            byte_offset_for_line_column(source, 1, route_column).expect("offset should resolve");
        assert_eq!(
            FriggMcpServer::php_helper_string_token_around_offset(source, offset),
            Some(("dashboard".to_owned(), NavigationPhpHelperKind::Route))
        );
    }

    #[test]
    fn php_helper_string_token_does_not_panic_on_multibyte_line() {
        let source = "echo café";
        let offset = byte_offset_for_line_column(source, 1, 999).expect("offset should resolve");
        assert_eq!(
            FriggMcpServer::php_helper_string_token_around_offset(source, offset),
            None
        );
    }

    #[test]
    fn php_helper_string_token_handles_column_inside_multibyte_char() {
        let source = "é route('x')";
        for column in 1..=source.chars().count() {
            let offset =
                byte_offset_for_line_column(source, 1, column).expect("offset should resolve");
            let _ = FriggMcpServer::php_helper_string_token_around_offset(source, offset);
        }
    }

    #[cfg(unix)]
    #[test]
    fn navigation_path_within_root_rejects_symlink_escape() {
        use std::time::{SystemTime, UNIX_EPOCH};

        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let workspace_root = std::env::temp_dir().join(format!(
            "frigg-nav-path-symlink-{nonce}-{}",
            std::process::id()
        ));
        let repo_root = workspace_root.join("repo");
        let src_root = repo_root.join("src");
        fs::create_dir_all(&src_root).expect("src root");
        let outside = workspace_root.join("outside_secret.rs");
        let inside = src_root.join("safe.rs");
        let leak = src_root.join("leak.rs");
        fs::write(&outside, "fn secret() {}\n").expect("outside");
        fs::write(&inside, "fn safe() {}\n").expect("inside");
        std::os::unix::fs::symlink(&outside, &leak).expect("symlink");

        assert!(FriggMcpServer::navigation_path_within_root(
            &repo_root, &inside
        ));
        assert!(!FriggMcpServer::navigation_path_within_root(
            &repo_root, &leak
        ));

        let _ = fs::remove_dir_all(workspace_root);
    }
}
