//! Resolve navigation targets by SCIP identity, even when the outline omits the symbol.
//! Built-in resolvers can suggest references at unresolved names without turning those
//! guesses into indexed occurrences.

use frigg_scip::Guess;

use super::precise_graph::read_text;
use super::*;
use crate::graph::{PreciseRange, is_symbol_of_own_index};
use crate::indexer::SymbolKind;
use crate::languages::{
    Resolver, RustSelf, blood_path_at, blood_path_prefix, is_blood_path, lua_is_called,
    resolver_of_outside_name, resolver_of_symbol, rust_impl_type_of_member, rust_whole_item_macro,
};
use crate::mcp::types::{
    AnonymousCallbackLocation, NextActionRole, NextActionTarget, PRECISE_DATA_HINT, ResultUnit,
    UndeclaredType, canonical_next_action,
};

pub(super) const KOTLIN_DELEGATE_CHECK: &str = "kotlin-delegate-properties";

pub(super) enum GradleInput {
    Catalog { path: &'static str, key: String },
    BuildConfig { script: String },
    ComposeValues { src: String },
    ViewBinding { layout: String, id: Option<String> },
    GeneratedClass,
    GeneratedKey,
}

/// A candidate SCIP definition for a name query.
struct Meaning {
    /// Lexicographic penalties: case mismatch, absent from file, local to another file,
    /// then absent from the requested line. Keep all candidates tied for the minimum.
    misfit: [bool; 4],
    target: crate::graph::PreciseSymbolRecord,
    definition: crate::graph::PreciseOccurrenceRecord,
}

/// SCIP target and optional corpus counterpart. Rust outlines omit fields and locals.
pub(in crate::mcp::server) type PreciseTarget = (
    DirectPreciseNavigationTarget,
    Option<ResolvedNavigationTarget>,
);

/// File definitions can start on a comment and destructured locals can share a
/// property's coordinates. Neither location identifies the symbol on its own.
fn definition_target_id(occurrence: crate::graph::PreciseOccurrenceRecord) -> Option<String> {
    (!occurrence.range.is_name() || crate::graph::is_local_symbol(&occurrence.symbol))
        .then_some(occurrence.symbol)
}

/// Cache source text and line offsets once per path when classifying occurrences.
#[derive(Default)]
pub(in crate::mcp::server) struct OccurrenceSources(BTreeMap<String, Option<OccurrenceSource>>);

impl OccurrenceSources {
    /// Cache failed reads and out-of-repository paths as unavailable.
    fn of(
        &mut self,
        root: &Path,
        occurrence: &crate::graph::PreciseOccurrenceRecord,
    ) -> Option<&mut OccurrenceSource> {
        if !self.0.contains_key(&occurrence.path) {
            let occurrence_path = Path::new(&occurrence.path);
            let absolute_path = if occurrence_path.is_absolute() {
                occurrence_path.to_path_buf()
            } else {
                root.join(occurrence_path)
            };
            let source = FriggMcpServer::navigation_path_within_root(root, &absolute_path)
                .then(|| read_text(root, &absolute_path))
                .flatten()
                .map(|text| {
                    let language = SymbolLanguage::from_path(occurrence_path);
                    OccurrenceSource::new(text, language == Some(SymbolLanguage::Lua))
                });
            self.0.insert(occurrence.path.clone(), source);
        }
        self.0.get_mut(&occurrence.path)?.as_mut()
    }
}

struct OccurrenceSource {
    text: String,
    is_lua: bool,
    line_starts: Vec<usize>,
    /// Call checks by name for the most recently searched line.
    searched: (usize, BTreeMap<String, bool>),
    /// Remaining byte budget for whole-line searches in this file.
    searchable: usize,
}

impl OccurrenceSource {
    /// Bound quadratic work when many distinct names share a long line.
    const SEARCHABLE_BYTES: usize = 1 << 30;

    fn new(text: String, is_lua: bool) -> Self {
        let line_starts = std::iter::once(0)
            .chain(text.match_indices('\n').map(|(index, _)| index + 1))
            .collect();
        Self {
            text,
            is_lua,
            line_starts,
            searched: Default::default(),
            searchable: Self::SEARCHABLE_BYTES,
        }
    }

    /// Match `lines().nth(index)` without rescanning the preceding text.
    fn line(&self, index: usize) -> Option<&str> {
        let start = *self.line_starts.get(index)?;
        let Some(end) = self.line_starts.get(index + 1) else {
            return self.text.get(start..).filter(|line| !line.is_empty());
        };
        let line = &self.text[start..end - 1];
        Some(line.strip_suffix('\r').unwrap_or(line))
    }

    /// Slice a single-line range using one-based byte columns and an exclusive end.
    fn text_at(&self, range: &PreciseRange) -> Option<&str> {
        let columns = range.start_column.checked_sub(1)?..range.end_column.checked_sub(1)?;
        let is_in_line = range.start_line == range.end_line;
        let line = is_in_line
            .then(|| self.line(range.start_line - 1))
            .flatten()?;
        line.get(columns)
    }

    /// Reject ranges that now cover only part of a word after a source edit.
    fn word_at(&self, range: &PreciseRange) -> Option<&str> {
        let word = self.text_at(range)?;
        let line = self.line(range.start_line - 1)?;
        let is_in_word =
            |next: Option<char>| next.is_some_and(|it| it.is_alphanumeric() || it == '_');
        let before = line[..range.start_column - 1].chars().next_back();
        let behind = line[range.end_column - 1..].chars().next();
        (!is_in_word(before) && !is_in_word(behind)).then_some(word)
    }

    fn calls(&self, range: &PreciseRange) -> bool {
        let Some(line) = self.line(range.start_line.saturating_sub(1)) else {
            return false;
        };
        let end = range.end_column.saturating_sub(1);
        if self.is_lua {
            return lua_is_called(line, range.start_column.saturating_sub(1)..end);
        }
        line.get(end..).is_some_and(|suffix| {
            suffix.trim_start().starts_with(['(', ':'])
                && rust_source_suffix_looks_like_call(suffix)
        })
    }

    /// Check the whole line for calls to `name`. `None` signals an exhausted scan budget.
    fn line_calls(&mut self, line_index: usize, name: &str) -> Option<bool> {
        if self.searched.0 != line_index {
            self.searched = (line_index, BTreeMap::new());
        }
        if let Some(calls) = self.searched.1.get(name) {
            return Some(*calls);
        }
        let line = self.line(line_index).unwrap_or_default();
        let searchable = self.searchable.checked_sub(line.len())?;
        let calls = line.match_indices(name).any(|(start, _)| {
            line.get(start + name.len()..)
                .is_some_and(rust_source_suffix_looks_like_call)
        });
        self.searchable = searchable;
        self.searched.1.insert(name.to_owned(), calls);
        Some(calls)
    }
}

/// Per-file interval index for finding symbols that enclose an occurrence.
struct FileSymbols<'a> {
    /// Sorted by start line and column.
    symbols: Vec<&'a SymbolDefinition>,
    /// Each search partition stores its furthest end at its midpoint for subtree pruning.
    last_ends: Vec<(usize, usize)>,
}

impl<'a> FileSymbols<'a> {
    fn new(mut symbols: Vec<&'a SymbolDefinition>) -> Self {
        fn fill(symbols: &[&SymbolDefinition], last_ends: &mut [(usize, usize)]) -> (usize, usize) {
            if symbols.is_empty() {
                return (0, 0);
            }
            let middle = symbols.len() / 2;
            let span = &symbols[middle].span;
            let last = (span.end_line, span.end_column)
                .max(fill(&symbols[..middle], &mut last_ends[..middle]))
                .max(fill(&symbols[middle + 1..], &mut last_ends[middle + 1..]));
            last_ends[middle] = last;
            last
        }
        symbols.sort_by_key(|symbol| (symbol.span.start_line, symbol.span.start_column));
        let mut last_ends = vec![(0, 0); symbols.len()];
        fill(&symbols, &mut last_ends);
        Self { symbols, last_ends }
    }

    /// Visit all enclosing symbols in start order, including overlapping spans.
    fn around(
        &self,
        range: &crate::graph::PreciseRange,
        visit: &mut impl FnMut(&'a SymbolDefinition),
    ) {
        fn search<'a>(
            symbols: &[&'a SymbolDefinition],
            last_ends: &[(usize, usize)],
            range: &crate::graph::PreciseRange,
            visit: &mut impl FnMut(&'a SymbolDefinition),
        ) {
            let middle = symbols.len() / 2;
            if symbols.is_empty() || last_ends[middle] < (range.end_line, range.end_column) {
                return;
            }
            search(&symbols[..middle], &last_ends[..middle], range, visit);
            let span = &symbols[middle].span;
            if (span.start_line, span.start_column) <= (range.start_line, range.start_column) {
                if FriggMcpServer::source_span_contains_precise_range(span, range) {
                    visit(symbols[middle]);
                }
                search(
                    &symbols[middle + 1..],
                    &last_ends[middle + 1..],
                    range,
                    visit,
                );
            }
        }
        search(&self.symbols, &self.last_ends, range, visit);
    }
}

type SymbolsOfFiles<'a> = BTreeMap<String, FileSymbols<'a>>;

impl FriggMcpServer {
    fn precise_symbol_matches_php_helper_kind(
        precise_symbol: &crate::graph::PreciseSymbolRecord,
        helper_kind: NavigationPhpHelperKind,
    ) -> bool {
        let symbol = precise_symbol.symbol.as_str();
        match helper_kind {
            NavigationPhpHelperKind::Translation => {
                symbol.starts_with("trans/") || symbol.contains(" trans/")
            }
            NavigationPhpHelperKind::Route => {
                symbol.starts_with("route/")
                    || symbol.contains(" route/")
                    || symbol.contains(" routes/")
            }
            NavigationPhpHelperKind::Config => {
                symbol.starts_with("config/") || symbol.contains(" config/")
            }
            NavigationPhpHelperKind::Env => symbol.starts_with("env/") || symbol.contains(" env/"),
        }
    }

    #[allow(clippy::type_complexity)]
    pub(in crate::mcp::server) fn try_precise_definition_fast_path(
        corpus: &RepositorySymbolCorpus,
        precise_graph: CachedPreciseGraph,
        targets: Vec<crate::graph::PreciseSymbolRecord>,
        include_follow_up_structural: bool,
        (path, line, column): (&str, usize, Option<usize>),
        freshness_basis: &Value,
    ) -> Option<(Json<GoToDefinitionResponse>, String, String, String)> {
        let graph = precise_graph.graph;
        let mut precise_matches = Vec::new();
        let mut selected = None;
        for precise_target in targets {
            let mut definitions =
                graph.precise_definitions_for_symbol(&corpus.repository_id, &precise_target.symbol);
            // Equivalent fields in Nim `when` branches share references. A use
            // sees both declarations, but each declaration selects itself.
            let nim_field =
                precise_target.kind == "field" && SymbolLanguage::Nim.matches_path(Path::new(path));
            if nim_field
                && definitions.len() > 1
                && let Some(index) = definitions
                    .iter()
                    .position(|site| site.path == path && site.contains_location(line, column))
            {
                definitions.swap(0, index);
                definitions.truncate(1);
            }
            // Goose can extend one namespace across files. References use the
            // first definition's outline ID for the entire namespace.
            let namespace = (precise_target.kind == "namespace"
                && SymbolLanguage::Goose.matches_path(Path::new(path))
                && graph.is_file_of_own_index(&corpus.repository_id, path))
            .then(|| Self::corpus_symbol_of(corpus, &graph, &precise_target, definitions.first()?))
            .flatten();
            let mut locations = Vec::with_capacity(definitions.len());
            for occurrence in definitions {
                let mut location = NavigationLocation {
                    match_id: None,
                    target_ref: None,
                    stable_symbol_id: None,
                    symbol: if precise_target.display_name.is_empty() {
                        precise_target.symbol.clone()
                    } else {
                        precise_target.display_name.clone()
                    },
                    repository_id: corpus.repository_id.clone(),
                    path: Self::canonicalize_navigation_path(&corpus.root, &occurrence.path),
                    line: occurrence.range.start_line,
                    column: occurrence.range.start_column,
                    kind: Self::display_symbol_kind(&precise_target.kind),
                    container: None,
                    signature: None,
                    precision: Some(
                        Self::precise_match_precision(precise_graph.coverage_mode).to_owned(),
                    ),
                    follow_up_structural: Vec::new(),
                };
                if let Some(namespace) = namespace {
                    location.stable_symbol_id = Some(namespace.stable_id.to_string());
                } else if (nim_field
                    || (matches!(
                        SymbolLanguage::from_path(Path::new(&occurrence.path)),
                        Some(SymbolLanguage::Rust | SymbolLanguage::Rattle)
                    ) && !crate::graph::is_local_symbol(&occurrence.symbol)
                        && graph.is_file_of_own_index(&corpus.repository_id, &occurrence.path))
                    || Self::function_needs_outline_span(
                        &graph,
                        &corpus.repository_id,
                        &occurrence.path,
                        &precise_target.kind,
                    ))
                    && let Some(symbol) =
                        Self::corpus_symbol_of(corpus, &graph, &precise_target, &occurrence)
                    && (!nim_field || symbol.kind == SymbolKind::Field)
                    && (!matches!(
                        symbol.language,
                        SymbolLanguage::Rust | SymbolLanguage::Rattle
                    ) || Self::source_span_contains_precise_range(
                        &symbol.span,
                        &occurrence.range,
                    ))
                {
                    location.stable_symbol_id = Some(symbol.stable_id.to_string());
                    (location.container, location.signature) =
                        Self::symbol_context_for_stable_id(corpus, symbol.stable_id);
                } else {
                    location.stable_symbol_id = definition_target_id(occurrence);
                }
                locations.push(location);
            }
            Self::sort_navigation_locations(&mut locations);
            if !locations.is_empty() {
                precise_matches.append(&mut locations);
                selected.get_or_insert(precise_target);
            }
        }
        let precise_target = selected?;
        if include_follow_up_structural {
            Self::populate_navigation_location_follow_up_structural(
                &corpus.root,
                &mut precise_matches,
            );
        }

        let precision = Self::precise_resolution_precision(precise_graph.coverage_mode).to_owned();
        let metadata = json!({
            "precision": precision,
            "heuristic": false,
            "target_precise_symbol": precise_target.symbol.clone(),
            "resolution_source": "location_precise_cache",
            "precise": Self::precise_note_with_count(
                precise_graph.coverage_mode,
                &precise_graph.ingest_stats,
                "definition_count",
                precise_matches.len(),
            )
        });
        let metadata = Self::metadata_with_freshness_basis(metadata, freshness_basis);
        let (metadata, note) = Self::metadata_note_pair(metadata);
        Some((
            Json(GoToDefinitionResponse {
                completeness: FriggMcpServer::navigation_completeness(
                    ResultUnit::Definition,
                    precise_matches.len(),
                    Some(precise_matches.len()),
                    Self::navigation_mode_from_precision_label(Some(&precision)),
                    false,
                    None,
                ),
                matches: precise_matches,
                result_handle: None,
                handle_scope: None,
                handle_expires: None,
                mode: Self::navigation_mode_from_precision_label(Some(&precision)),
                target_selection: None,
                metadata,
                note,
                location_warning: None,
                ambiguous_location: None,
                recovery: RecoveryFields::default(),
            }),
            corpus.repository_id.clone(),
            precise_target.symbol,
            precision,
        ))
    }

    fn blade_component_column(before: &str, after: &str, column: usize) -> Option<usize> {
        let tag = if let Some(tag) = after.strip_prefix('<') {
            tag.strip_prefix('/').unwrap_or(tag)
        } else if before.ends_with('<') {
            after.strip_prefix('/').unwrap_or(after)
        } else if before.ends_with("</") {
            after
        } else {
            return None;
        };
        let prefix = ["x-", "x:", "livewire:"]
            .into_iter()
            .find(|p| tag.starts_with(p))?;
        column.checked_add(after.len() - tag.len() + prefix.len())
    }

    // The graph accepts a cursor just past a name, including the `}` of `${s}`.
    // Operators and argument delimiters belong to neither adjacent name.
    fn blood_separator_at(text: &str, column: usize) -> Option<&str> {
        let (before, rest) = text.split_at_checked(column.checked_sub(1)?)?;
        if rest.starts_with("..") {
            return Some("..");
        }
        // Unbraced interpolation ends at the first non-identifier byte. The
        // suffix of `$temp°C` is literal, while `$temp$unit` starts another name.
        let identifier = |c: char| c.is_ascii_alphanumeric() || c == '_';
        if !rest.starts_with(identifier) && !rest.starts_with('$') {
            let prefix = before.trim_end_matches(identifier);
            if prefix.len() < before.len() && prefix.ends_with('$') {
                return rest.chars().next().map(|c| &rest[..c.len_utf8()]);
            }
        }
        rest.get(..1)
            .filter(|token| "+-*/%<>=!&|^~?()[],:;".contains(*token))
    }

    /// Preserve both meanings of shorthand such as `Server { port }`, field before variable.
    pub(in crate::mcp::server) fn precise_symbols_at(
        graph: &SymbolGraph,
        corpus: &RepositorySymbolCorpus,
        path: &str,
        line: usize,
        column: Option<usize>,
    ) -> Vec<crate::graph::PreciseSymbolRecord> {
        let repository_id = &corpus.repository_id;
        let column = if let Some(cursor) = column
            && let Some(language @ (SymbolLanguage::Java | SymbolLanguage::Kotlin)) =
                SymbolLanguage::from_path(Path::new(path))
            && let Ok(text) =
                Self::read_source_line_for_navigation(&corpus.root, &corpus.root.join(path), line)
            && let Some((start, _)) = Self::member_name_at(&text, cursor, language)
        {
            Some(start)
        } else {
            column
        };
        let mut found = graph.precise_symbols_at_location(repository_id, path, line, column);
        if let Some(cursor) = column
            && is_blood_path(Path::new(path))
            && (found.is_empty()
                || graph
                    .precise_names_in_line(repository_id, path, line)
                    .any(|span| span.end + 1 == cursor))
            && let Ok(text) =
                Self::read_source_line_for_navigation(&corpus.root, &corpus.root.join(path), line)
        {
            if Self::blood_separator_at(&text, cursor).is_some() {
                return Vec::new();
            }
            // Direct cursors on `$name` and `${name}` use the same binding as text hits.
            if text.as_bytes().get(cursor.saturating_sub(1)) == Some(&b'$')
                && let Some((start, _)) = Self::member_name_at(&text, cursor, SymbolLanguage::Blood)
            {
                found = graph.precise_symbols_at_location(repository_id, path, line, Some(start));
            }
        }
        // PHP callable strings exclude quotes from the indexed method span. A route
        // name with the same spelling must never trigger a repository-wide lookup.
        if found.is_empty()
            && let Some(column) = column
            && SymbolLanguage::from_path(Path::new(path)) == Some(SymbolLanguage::Php)
            && graph.is_file_of_own_index(repository_id, path)
            && let Ok(text) =
                Self::read_source_line_for_navigation(&corpus.root, &corpus.root.join(path), line)
            && let Some(after) = text.get(column.saturating_sub(1)..)
            && let Some(quote @ ('\'' | '"')) = after.chars().next()
            && let Some((name, _)) = after[1..].split_once(quote)
            && !name.is_empty()
        {
            found = graph.precise_symbols_at_location(repository_id, path, line, Some(column + 1));
            found.retain(|target| {
                matches!(target.kind.as_str(), "method" | "static_method")
                    && target.display_name.eq_ignore_ascii_case(name)
            });
        }
        // Blade indexes names without their directive or component prefix. A text
        // match may start at the prefix of either an opening or a closing tag.
        if found.is_empty()
            && path.ends_with(".blade.php")
            && let Some(column) = column
            && let Ok(text) =
                Self::read_source_line_for_navigation(&corpus.root, &corpus.root.join(path), line)
            && let Some((before, after)) = text.split_at_checked(column.saturating_sub(1))
        {
            if after.starts_with('@') {
                found =
                    graph.precise_symbols_at_location(repository_id, path, line, Some(column + 1));
                found.retain(|target| target.symbol.ends_with('!'));
            } else if let Some(start) = Self::blade_component_column(before, after, column) {
                found = graph.precise_symbols_at_location(repository_id, path, line, Some(start));
            }
        }
        let names = found.iter().map(Self::precise_symbol_label);
        let names = names.collect::<Vec<_>>();
        if found.is_empty() || Self::is_name_there(graph, corpus, (path, line, column), &names) {
            found
        } else {
            Vec::new()
        }
    }

    /// Screen external SCIP hits only when a column is known. Aliases and `Self` can differ
    /// from the indexed name, so accept a token mismatch if all checkable definitions in the
    /// file still match their ranges. Built-in indexes already passed freshness checks.
    fn is_name_there(
        graph: &SymbolGraph,
        corpus: &RepositorySymbolCorpus,
        (path, line, column): (&str, usize, Option<usize>),
        names: &[String],
    ) -> bool {
        let repository_id = &corpus.repository_id;
        let is_settled = graph.is_file_of_own_index(repository_id, path);
        let Some(column) = column.filter(|_| !is_settled) else {
            return true;
        };
        let Some(source) = read_text(&corpus.root, &corpus.root.join(path)) else {
            return false;
        };
        let name = byte_offset_for_line_column(&source, line, column)
            .and_then(|offset| Self::identifier_token_around_offset(&source, offset));
        if name.is_some_and(|name| names.contains(&name)) {
            return true;
        }

        let source = OccurrenceSource::new(source, false);
        let is_in_place = |definition: &crate::graph::PreciseOccurrenceRecord| {
            let range = &definition.range;
            let symbol = graph.precise_symbol(repository_id, &definition.symbol);
            // scip-go uses the directory name even for a package declared as `main`.
            let symbol = symbol.filter(|symbol| !symbol.symbol.ends_with('/'));
            let name = symbol.map(|symbol| Self::precise_symbol_label(&symbol));
            // Only identifier-like labels can be checked against source text.
            let is_name = |name: &String| name.chars().all(|c| c == '_' || c.is_alphanumeric());
            let Some(name) = name.filter(is_name).filter(|_| range.is_name()) else {
                return true;
            };
            source.text_at(range).is_some_and(|text| {
                // scip-typescript appends numbers to object keys: `retries0` for `retries`.
                let number = name.strip_prefix(text.trim_matches(['"', '\'', '$']));
                text.contains(&name)
                    || number.is_some_and(|it| it.bytes().all(|byte| byte.is_ascii_digit()))
            })
        };
        let occurrences = graph.precise_occurrences_for_file(repository_id, path);
        let mut definitions = occurrences.iter().filter(|found| found.is_definition());
        definitions.all(is_in_place)
    }

    /// Rank SCIP matches for a corpus target, reusing the graph that selected it when available.
    /// A heuristic guess retains coverage metadata but has no precise matches.
    pub(in crate::mcp::server) fn precise_symbols_for_target(
        &self,
        loaded: Option<CachedPreciseGraph>,
        target: &ResolvedSymbolTarget,
        symbol_query: &str,
        (path, line, column): (Option<&str>, Option<usize>, Option<usize>),
        resolution_source: &str,
    ) -> Result<(CachedPreciseGraph, Vec<crate::graph::PreciseSymbolRecord>), ErrorData> {
        let ResolvedSymbolTarget {
            candidate, corpus, ..
        } = target;
        let data = match loaded {
            Some(data) => data,
            None => {
                self.precise_graph_for_corpus(corpus, self.find_references_resource_budgets())?
            }
        };
        let path = path.map(|path| Self::requested_location_path_for_corpus(corpus, path));
        let own_name = &candidate.symbol.name;
        let is_in_other_case = resolution_source == "symbol"
            && own_name != symbol_query
            && own_name.eq_ignore_ascii_case(symbol_query);
        let own_path = Self::relative_display_path(&corpus.root, &candidate.symbol.path);
        let is_guess = target.precise_symbol.is_none()
            && (is_in_other_case
                || path.as_deref().is_some_and(|path| {
                    Self::is_guess_at_place(
                        &data.graph,
                        corpus,
                        &candidate.symbol,
                        (path, line, column),
                        resolution_source,
                    )
                }));
        if is_guess {
            let path = path.as_ref().unwrap_or(&own_path);
            return Ok((Self::precise_graph_for_file(data, path), Vec::new()));
        }
        // A namesake in an unindexed language prevents a claim of full coverage.
        let is_unknown = |path: &String| {
            let of_file = Self::precise_graph_for_file(data.clone(), path);
            of_file.coverage_mode == PreciseCoverageMode::None
        };
        let has_unknown_namesake = target.namesakes.iter().any(is_unknown);
        let mut data = Self::precise_graph_for_file(data, &own_path);
        if has_unknown_namesake && data.coverage_mode == PreciseCoverageMode::Full {
            data.coverage_mode = PreciseCoverageMode::Partial;
        }
        let symbols = match &target.precise_symbol {
            Some(symbol) => vec![symbol.clone()],
            None => Self::matching_precise_symbols_for_resolved_target(
                &data.graph,
                corpus,
                symbol_query,
                &candidate.symbol,
            ),
        };
        Ok((data, symbols))
    }

    /// A TypeScript function outline can start at `async` or `function`. Use the
    /// indexed name for display without treating the cursor as a precise reference.
    pub(super) fn fallback_definition_column(
        graph: &SymbolGraph,
        corpus: &RepositorySymbolCorpus,
        symbol: &SymbolDefinition,
        resolution_source: &str,
    ) -> usize {
        let start = symbol.span.start_column;
        if resolution_source != "location_enclosing_symbol"
            || symbol.language != SymbolLanguage::TypeScript
            || symbol.kind != SymbolKind::Function
        {
            return start;
        }
        let id = &corpus.repository_id;
        let file = Self::relative_display_path(&corpus.root, &symbol.path);
        let mut names = graph
            .precise_definitions_in_line(id, &file, symbol.line)
            .filter_map(|site| {
                let target = graph.precise_symbol(id, &site.symbol)?;
                let outline = Self::annotated_outline(corpus, graph, &target, &site)?;
                (outline.stable_id == symbol.stable_id).then_some(site.range.start_column)
            });
        match (names.next(), names.next()) {
            (Some(column), None) => column,
            _ => start,
        }
    }

    /// A matching token or enclosing symbol alone cannot establish cursor identity.
    /// A line-only query can select the target directly. In built-in indexes a cursor
    /// before the name on its declaration line can also select it.
    fn is_guess_at_place(
        graph: &SymbolGraph,
        corpus: &RepositorySymbolCorpus,
        target: &SymbolDefinition,
        (path, line, column): (&str, Option<usize>, Option<usize>),
        resolution_source: &str,
    ) -> bool {
        let repository_id = &corpus.repository_id;
        let is_token = resolution_source.starts_with("location_token");
        let language = SymbolLanguage::of_names_in(Path::new(path));
        // An unrecognized file language does not constrain an explicit name query.
        if (is_token || language.is_some()) && language != SymbolLanguage::of_names_in(&target.path)
        {
            return true;
        }
        let (Some(line), Some(column)) = (line, column) else {
            return false;
        };
        if resolution_source != "location_enclosing_symbol" {
            return is_token;
        }
        if !graph.is_file_of_own_index(repository_id, path) {
            return true;
        }
        let occurrences = graph.precise_occurrences_for_file(repository_id, path);
        !occurrences.iter().any(|occurrence| {
            occurrence.is_definition()
                && occurrence.range.start_line == line
                && occurrence.range.start_column >= column
                && graph
                    .precise_symbol(repository_id, &occurrence.symbol)
                    .is_some_and(|symbol| Self::precise_symbol_label(&symbol) == target.name)
        })
    }

    /// Return the graph even if it cannot resolve the cursor, for use by fallback resolution.
    pub(in crate::mcp::server) fn precise_target_at(
        &self,
        corpora: &[Arc<RepositorySymbolCorpus>],
        path: &str,
        line: usize,
        column: usize,
    ) -> (Option<CachedPreciseGraph>, Option<PreciseTarget>) {
        let [corpus] = corpora else {
            return (None, None);
        };
        let budgets = self.find_references_resource_budgets();
        let precise_graph = self.precise_graph_for_corpus(corpus, budgets).ok();
        let target = precise_graph.as_ref().and_then(|precise_graph| {
            Self::target_in_precise_index(corpus, precise_graph, path, line, column)
        });
        (precise_graph, target)
    }

    pub(super) fn generated_name_input(root: &Path, path: impl AsRef<Path>) -> Option<String> {
        use std::io::Read;

        const LIMIT: usize = crate::settings::DEFAULT_MAX_FILE_BYTES;
        let file = root.join(path);
        if !Self::navigation_path_within_root(root, &file) || !file.is_file() {
            return None;
        }
        let mut text = String::new();
        let mut reader = workspace_file::open(root, &file)
            .ok()?
            .take(LIMIT as u64 + 1);
        (reader.read_to_string(&mut text).ok()? <= LIMIT).then_some(text)
    }

    /// A Gradle input is local evidence for a generated name, not a JVM definition.
    pub(super) fn gradle_accessor_source(
        root: &Path,
        path: &str,
        source: &str,
        (line, column): (usize, usize),
        name: &str,
        index: Option<(&SymbolGraph, &RepositorySymbolCorpus)>,
    ) -> Option<GradleInput> {
        if !path.ends_with(".gradle.kts") && !path.ends_with(".kt") {
            return None;
        }
        // A Kotlin field can have a following call. Gradle catalog aliases can span dots.
        let offset = byte_offset_for_line_column(source, line, column)?;
        let boundary = |c: char| !c.is_alphanumeric() && !matches!(c, '.' | '_' | '$');
        let kotlin = path.ends_with(".kt");
        // A copied `.field` hit starts on the separator, before the selected name.
        let offset = offset + usize::from(kotlin && source.as_bytes().get(offset) == Some(&b'.'));
        let end = offset
            + source
                .get(offset..)?
                .split(|c| boundary(c) || (kotlin && c == '.'))
                .next()?
                .len();
        let chain = source[..end].rsplit(boundary).next()?;
        if chain.rsplit('.').next()? != name || !(end - name.len()..end).contains(&offset) {
            return None;
        }
        if kotlin {
            let receiver = chain.rsplit_once('.').map_or("", |(receiver, _)| receiver);
            let binding = (name.ends_with("Binding")
                && (chain == name || receiver.ends_with(".databinding")))
                || ["binding.", "binding!!.", "binding?."]
                    .iter()
                    .any(|prefix| source[..end - name.len()].ends_with(prefix));
            if !binding
                && !matches!(
                    receiver,
                    "BuildConfig" | "Res.string" | "Res.plurals" | "Res.array"
                )
            {
                return kotlin_generated_input(index?.1, path, source, offset, receiver, name);
            }
            // Only the module owning src/<set>/{java,kotlin} can corroborate this import.
            let path = Path::new(path);
            let src = path.ancestors().find(|dir| dir.ends_with("src"))?;
            let mut parts = path.strip_prefix(src).ok()?.iter();
            let set = parts.next()?;
            let language = parts.next()?.to_str()?;
            if !matches!(language, "java" | "kotlin") {
                return None;
            }
            if binding {
                if set != "main"
                    || source.len() > crate::settings::DEFAULT_MAX_FILE_BYTES
                    || !source.contains(".databinding.")
                {
                    return None;
                }
                return Self::view_binding_source(root, src, path, source, offset, name, index);
            }
            let script = src.with_file_name("build.gradle.kts");
            let script = Self::relative_display_path(root, &script);
            let build = Self::generated_name_input(root, &script)?;
            return if receiver == "BuildConfig" {
                frigg_scip_jvm::has_build_config_field(source, offset, name, &build)
                    .then_some(GradleInput::BuildConfig { script })
            } else {
                frigg_scip_jvm::has_compose_resource_import(source, offset, name, &build).then(
                    || GradleInput::ComposeValues {
                        src: Self::relative_display_path(root, src),
                    },
                )
            };
        }
        let chain = chain.strip_prefix("libs.")?;
        if chain.len() > 255
            || chain.split('.').any(|part| {
                part.is_empty() || !part.bytes().all(|byte| byte.is_ascii_alphanumeric())
            })
        {
            return None;
        }
        let (section, alias) = match chain.split_once('.') {
            Some(("plugins", alias)) => ("[plugins]", alias),
            Some(("versions", alias)) => ("[versions]", alias),
            Some(("bundles", alias)) => ("[bundles]", alias),
            _ => ("[libraries]", chain),
        };

        const CATALOG: &str = "gradle/libs.versions.toml";
        let catalog = Self::generated_name_input(root, CATALOG)?;
        // Only accept simple assignments. A line in a multiline string can look like a key.
        let mut in_section = false;
        for row in catalog.lines() {
            let row = row.split('#').next()?.trim();
            if row.contains("\"\"\"") || row.contains("'''") {
                return None;
            }
            if row.starts_with('[') {
                in_section = row == section;
            } else if in_section && let Some((key, value)) = row.split_once('=') {
                let key = key.trim();
                if key.len() == alias.len()
                    && key.split(['-', '_']).eq(alias.split('.'))
                    && value.trim_start().starts_with(['{', '[', '\'', '"'])
                {
                    return Some(GradleInput::Catalog {
                        path: CATALOG,
                        key: key.to_owned(),
                    });
                }
            }
        }
        None
    }

    /// Only consult the owning module's script and the one default layout implied by the import.
    fn view_binding_source(
        root: &Path,
        src: &Path,
        path: &Path,
        source: &str,
        offset: usize,
        name: &str,
        index: Option<(&SymbolGraph, &RepositorySymbolCorpus)>,
    ) -> Option<GradleInput> {
        let groovy = src.with_file_name("build.gradle");
        let kotlin = src.with_file_name("build.gradle.kts");
        let script = match (
            root.join(&groovy).try_exists().ok()?,
            root.join(&kotlin).try_exists().ok()?,
        ) {
            (true, false) => groovy,
            (false, true) => kotlin,
            _ => return None,
        };
        // Don't follow module-local symlinks to a different module's script or layout.
        let canonical = root.canonicalize().ok()?;
        let input = |file: &Path| {
            let expected = canonical.join(file.strip_prefix(root).unwrap_or(file));
            if expected.canonicalize().ok()? != expected {
                return None;
            }
            Self::generated_name_input(root, file)
        };
        let build = input(&script)?;
        let namespace = frigg_scip_jvm::view_binding_namespace(&build)?;
        let mut parser = crate::languages::parser_for_path(SymbolLanguage::Kotlin, path).ok()?;
        let tree = parser.parse(source)?;
        // Follow only a unique binding field in the already parsed file, never a namesake.
        let field_definition = |site: PreciseRange| {
            let (graph, corpus) = index?;
            let id = &corpus.repository_id;
            let path = path.to_str()?;
            if !graph.is_file_of_own_index(id, path) {
                return None;
            }
            let symbols = graph.precise_symbols_at_location(
                id,
                path,
                site.start_line,
                Some(site.start_column),
            );
            let [field] = &symbols[..] else { return None };
            let definitions = graph.precise_definitions_for_symbol(id, &field.symbol);
            let [definition] = &definitions[..] else {
                return None;
            };
            (definition.path == path).then_some(definition.range)
        };
        let class = kotlin_view_binding(
            tree.root_node(),
            source,
            offset,
            name,
            namespace,
            field_definition,
        )?;
        let stem = class.strip_suffix("Binding")?;
        if !stem.starts_with(|c: char| c.is_ascii_uppercase())
            || [stem, name]
                .iter()
                .any(|s| s.len() > 255 || !s.bytes().all(|b| b.is_ascii_alphanumeric()))
        {
            return None;
        }
        let layout = src.join(format!(
            "main/res/layout/{}.xml",
            Self::camel_to_snake_case(stem)
        ));
        let xml = input(&layout)?;
        let id = (name != class).then(|| Self::camel_to_snake_case(name));
        layout_has_binding(&xml, id.as_deref()).then(|| GradleInput::ViewBinding {
            layout: Self::relative_display_path(root, &layout),
            id,
        })
    }

    /// A resolver can rule out a written declaration without identifying a unique symbol.
    /// Reference lookup requires one shared identity, not a diagnostic marker.
    pub(in crate::mcp::server) fn outside_target_at(
        corpora: &[Arc<RepositorySymbolCorpus>],
        precise_graph: Option<&CachedPreciseGraph>,
        (path, line, columns): (&str, usize, &[usize]),
    ) -> Option<ResolvedNavigationTarget> {
        let ([corpus], Some(precise_graph)) = (corpora, precise_graph) else {
            return None;
        };
        let (graph, repository_id) = (&precise_graph.graph, &corpus.repository_id);
        let path = Self::requested_location_path_for_corpus(corpus, path);
        let names = graph.outside_name_at(repository_id, &path, line, columns)?;
        let found = names.last()?;
        let source =
            OccurrenceSource::new(read_text(&corpus.root, &corpus.root.join(&path))?, false);
        if is_blood_path(Path::new(&path))
            && let Some(text) = source.line(line.checked_sub(1)?)
            && columns
                .iter()
                .any(|&col| Self::blood_separator_at(text, col).is_some())
        {
            return None;
        }
        let name = source.word_at(&found.range)?;
        let of_file = Self::precise_graph_for_file(precise_graph.clone(), &path);
        let is_full = matches!(of_file.coverage_mode, PreciseCoverageMode::Full);
        // In Goose, distinct trailing blocks can each bind `it`. The marker is not a target.
        if found.symbol == frigg_scip::IMPLICIT_BLOCK_PARAMETER {
            return Some(ResolvedNavigationTarget {
                symbol_query: name.to_owned(),
                selection: NavigationTargetSelection::ImplicitParameter { is_sure: is_full },
                resolution_source: "location_precise",
                precise_graph: Some(precise_graph.clone()),
            });
        }
        if let [column] = columns
            && (Self::gradle_accessor_source(
                &corpus.root,
                &path,
                &source.text,
                (line, *column),
                name,
                Some((graph, corpus)),
            )
            .is_some()
                || path.ends_with(".kt")
                    && Self::kotlin_map_spelling(corpus, &source.text, (line, *column), name)
                        .is_some())
        {
            return Some(ResolvedNavigationTarget {
                symbol_query: name.to_owned(),
                selection: NavigationTargetSelection::Unresolved(None),
                resolution_source: "location_precise",
                precise_graph: Some(precise_graph.clone()),
            });
        }
        let resolver = resolver_of_outside_name(&found.symbol);
        let is_sure = match resolver {
            Some(resolver) => resolver.is_sure_of_outside(name),
            None => {
                let own_name = crate::graph::precise_navigation_identifier(&found.symbol);
                let names = [own_name.unwrap_or_default().to_owned()];
                let place = (path.as_str(), line, columns.last().copied());
                if !Self::is_name_there(graph, corpus, place, &names)
                    || Self::is_declared_beside_index(corpus, graph, name, &path)
                {
                    return None;
                }
                true
            }
        };
        let is_nameless = |resolver: &dyn Resolver| resolver.outside_symbol(name) == found.symbol;
        let is_one_thing = names.iter().all(|other| other.symbol == found.symbol)
            && !resolver.is_some_and(is_nameless);
        let uses = is_one_thing.then(|| DirectPreciseNavigationTarget {
            repository_id: repository_id.clone(),
            root: corpus.root.clone(),
            precise_target: crate::graph::PreciseSymbolRecord {
                repository_id: repository_id.clone(),
                symbol: found.symbol.clone(),
                display_name: name.to_owned(),
                kind: "unknown".to_owned(),
            },
            coverage_mode: match of_file.coverage_mode {
                PreciseCoverageMode::Full if !is_sure => PreciseCoverageMode::Partial,
                coverage => coverage,
            },
            ingest_stats: of_file.ingest_stats,
            graph: Arc::clone(graph),
            source_files_discovered: corpus.source_paths.len(),
        });
        Some(ResolvedNavigationTarget {
            symbol_query: name.to_owned(),
            selection: NavigationTargetSelection::Outside {
                is_sure: is_sure && is_full,
                uses: uses.map(Box::new),
            },
            resolution_source: "location_precise",
            precise_graph: Some(precise_graph.clone()),
        })
    }

    /// Blood indexes the item in `motor.png.encode`, not its namespace qualifiers. Use
    /// the linked item's own namespace declaration, never an unrelated `png` or a caller.
    fn blood_qualifier_at(
        corpus: &Arc<RepositorySymbolCorpus>,
        graph: &SymbolGraph,
        (path, line, column): (&str, usize, usize),
    ) -> Option<ResolvedNavigationTarget> {
        let id = &corpus.repository_id;
        let path = Self::requested_location_path_for_corpus(corpus, path);
        if !graph.is_file_of_own_index(id, &path) {
            return None;
        }
        let text =
            Self::read_source_line_for_navigation(&corpus.root, &corpus.root.join(&path), line)
                .ok()?;
        let mut offset = column.checked_sub(1)?;
        if text.as_bytes().get(offset) == Some(&b'.') {
            offset = offset.checked_sub(1)?;
        }
        let written = blood_path_at(&text, offset)?;
        let rest = blood_path_prefix(text.get(offset..)?).split("..").next()?;
        let (_, suffix) = rest.split_once('.')?;
        if suffix.is_empty() {
            return None;
        }

        let declaration = || {
            if graph.open_name_at(id, &path, line, column).is_some() {
                return None;
            }
            let end = offset + rest.len();
            let targets = graph.precise_symbols_at_location(id, &path, line, Some(end));
            let [target] = targets.as_slice() else {
                return None;
            };
            let definition = graph.precise_definition_occurrence_for_symbol(id, &target.symbol)?;
            let item = Self::corpus_symbol_of(corpus, graph, target, &definition)?;
            let index = corpus.symbol_index(item.stable_id)?;
            let name = corpus.canonical_symbol_names[index].as_deref()?;
            let owner = &corpus.symbols[corpus.container_symbol_index_by_index[index]?];
            (owner.kind == SymbolKind::Module
                && owner.name == written
                && name.strip_prefix(written)?.strip_prefix('.')? == suffix)
                .then(|| {
                    Self::selection_of_only(
                        corpus,
                        Self::symbol_candidate(corpus, owner.clone(), 0),
                    )
                })
        };
        Some(ResolvedNavigationTarget {
            symbol_query: written.to_owned(),
            selection: declaration().unwrap_or(NavigationTargetSelection::Unresolved(None)),
            resolution_source: "location_token_blood",
            precise_graph: None,
        })
    }

    /// An unresolved occurrence cannot identify a namesake or its enclosing function.
    /// Rust `Self` needs separate type resolution.
    pub(in crate::mcp::server) fn unless_open(
        resolved: Result<ResolvedNavigationTarget, ErrorData>,
        corpora: &[Arc<RepositorySymbolCorpus>],
        precise_graph: Option<&CachedPreciseGraph>,
        (path, line, column): (&str, usize, usize),
    ) -> Result<ResolvedNavigationTarget, ErrorData> {
        let [corpus] = corpora else {
            return resolved;
        };
        if is_blood_path(Path::new(path))
            && let Some(index) = precise_graph
            && let Some(target) =
                Self::blood_qualifier_at(corpus, &index.graph, (path, line, column))
        {
            return Ok(target);
        }
        let is_about_word = match resolved.as_ref().map(|it| it.resolution_source) {
            Ok("location_token" | "location_token_blood" | "location_token_rust") => true,
            Ok("location_enclosing_symbol") | Err(_) => false,
            Ok(_) => return resolved,
        };
        let mut possible_field = None;
        let mut open_name = || {
            let path = Self::requested_location_path_for_corpus(corpus, path);
            let graph = &precise_graph?.graph;
            let file = corpus.root.join(&path);
            if let Some(found) = graph.open_name_at(&corpus.repository_id, &path, line, column) {
                let source = OccurrenceSource::new(read_text(&corpus.root, &file)?, false);
                if is_blood_path(&file)
                    && let Some(separator) =
                        Self::blood_separator_at(source.line(line.checked_sub(1)?)?, column)
                {
                    return Some(separator.to_owned());
                }
                let name = source.word_at(&found.range)?;
                // An unknown receiver cannot establish a binding, even for a unique field.
                if SymbolLanguage::Python.matches_path(&file)
                    && let Some(site) =
                        graph.python_field_hint(&found, name, source.line(line - 1)?)
                    && let Some(index) = Self::unique_coordinate_symbol_index(
                        corpus,
                        &path,
                        site.range.start_line,
                        Some(site.range.start_column),
                    )
                    && let field = &corpus.symbols[index]
                    && field.kind == SymbolKind::Field
                    && field.name == name
                {
                    possible_field = Some(Self::symbol_candidate(corpus, field.clone(), 0));
                }
                return Some(name.to_owned());
            }
            if resolved
                .as_ref()
                .is_ok_and(|it| it.resolution_source == "location_token_rust")
            {
                return None;
            }
            // A word in a comment, literal or embedded code is not the enclosing declaration.
            let language = SymbolLanguage::from_path(&file)?;
            // Keep the scoped spelling, including an asset extension or effect suffix.
            if language == SymbolLanguage::Roc
                && resolved.as_ref().is_ok_and(|target| {
                    matches!(target.selection, NavigationTargetSelection::Unresolved(_))
                })
            {
                return None;
            }
            if language == SymbolLanguage::Kotlin {
                let text = Self::read_source_line_for_navigation(&corpus.root, &file, line).ok()?;
                let offset = byte_offset_for_line_column(&text, 1, column)?;
                let identifier = |ch: char| ch == '_' || ch.is_alphanumeric();
                let suffix = text.get(offset..)?;
                // Package segments have no declaration span. A class or imported member
                // with a precise link already resolved before this fallback.
                let rest = suffix.trim_start_matches(identifier);
                let prefix = text[..offset].trim_end_matches(identifier);
                let name = &text[prefix.len()..text.len() - rest.len()];
                let directive = prefix.split_whitespace().next();
                if suffix.starts_with(identifier)
                    && (matches!(name, "it" | "field")
                        || directive == Some("package")
                        || directive == Some("import") && rest.trim_start().starts_with('.'))
                {
                    return Some(name.to_owned());
                }
            }
            if language == SymbolLanguage::Rust && resolved.is_err() {
                // A comment outside any symbol has no navigation anchor to correct.
                return None;
            }
            if !matches!(
                language,
                SymbolLanguage::Nim
                    | SymbolLanguage::Blade
                    | SymbolLanguage::Kotlin
                    | SymbolLanguage::Php
                    | SymbolLanguage::Python
                    | SymbolLanguage::Roc
                    | SymbolLanguage::Rust
                    | SymbolLanguage::Rattle
                    | SymbolLanguage::Blood
                    | SymbolLanguage::TypeScript
            ) {
                return None;
            }
            let source = read_text(&corpus.root, &file)?;
            let offset = byte_offset_for_line_column(&source, line, column)?;
            // Legacy Roc recovery can extend a pattern across unrelated declarations.
            if language == SymbolLanguage::Roc
                && let Ok(target) = &resolved
                && target.resolution_source == "location_enclosing_symbol"
                && let NavigationTargetSelection::Resolved(item) = &target.selection
                && source
                    .get(offset..)?
                    .starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
                && let Some(name) = Self::identifier_token_around_offset(&source, offset)
                && name != item.candidate.symbol.name
            {
                return Some(name);
            }
            if language == SymbolLanguage::Blade {
                let (before, after) = source.split_at_checked(offset)?;
                if let Some(start) = Self::blade_component_column(before, after, column)
                    && let Some(found) =
                        graph.open_name_at(&corpus.repository_id, &path, line, start)
                {
                    return OccurrenceSource::new(source, false)
                        .word_at(&found.range)
                        .map(str::to_owned);
                }
                let node = frigg_blade_syntax::parse(&source)
                    .nodes
                    .into_iter()
                    .find(|node| {
                        node.range.contains(&offset)
                            && matches!(
                                node.kind,
                                "raw_text"
                                    | "attribute_name"
                                    | "attribute_value"
                                    | "parameter"
                                    | "php_only"
                            )
                    })?;
                if matches!(node.kind, "parameter" | "php_only") {
                    // A quoted @props key or section name can have its own outline span.
                    // The enclosing function or whole-file module cannot name the literal.
                    if let Ok(target) = &resolved
                        && let NavigationTargetSelection::Resolved(item) = &target.selection
                        && let symbol = &item.candidate.symbol
                        && symbol.path.as_ref() == file.as_path()
                        && !matches!(symbol.kind, SymbolKind::Module | SymbolKind::Function)
                        && (symbol.span.start_byte..symbol.span.end_byte).contains(&offset)
                    {
                        return None;
                    }
                    // Directive arguments and echoes contain PHP, not just text. Only literal
                    // fragments are data; an interpolated variable can still name a symbol.
                    const PREFIX: &str = "<?php ";
                    let php = format!("{PREFIX}{};", &source[node.range.clone()]);
                    let at = PREFIX.len() + (offset - node.range.start);
                    let mut parser =
                        crate::languages::parser_for_path(SymbolLanguage::Php, &file).ok()?;
                    let tree = parser.parse(&php)?;
                    tree.root_node().descendants().find(|part| {
                        matches!(part.kind(), "string" | "string_content")
                            && part.byte_range().contains(&at)
                    })?;
                }
            } else {
                if language == SymbolLanguage::Rust {
                    let before = source.get(..=offset)?;
                    if !before.rsplit('\n').next()?.contains("//")
                        && !before.contains("/*")
                        && !before.contains('"')
                    {
                        return None;
                    }
                }
                let mut parser = crate::languages::parser_for_path(language, &file).ok()?;
                let tree = parser.parse(&source)?;
                let fragment = tree.root_node().descendants().find(|node| {
                    if !node.byte_range().contains(&offset) {
                        return false;
                    }
                    if language == SymbolLanguage::TypeScript && !node.is_named() {
                        return matches!(
                            (node.kind(), node.parent().map(|parent| parent.kind())),
                            ("case", Some("switch_case"))
                                | ("default", Some("switch_default"))
                                | ("break", Some("break_statement"))
                                | ("continue", Some("continue_statement"))
                        );
                    }
                    // A damaged legacy call can lose its argument nodes entirely.
                    // Preserve the word under the cursor, never a nearby argument.
                    if language == SymbolLanguage::Roc && resolved.is_err() && node.is_error() {
                        return source.as_bytes()[offset].is_ascii_alphanumeric()
                            || source.as_bytes()[offset] == b'_';
                    }
                    if language == SymbolLanguage::Roc
                        && matches!(node.kind(), "string" | "multiline_string")
                    {
                        // Roc has no content nodes for the literal text between interpolations.
                        return !node.named_children().any(|part| {
                            part.kind() == "interpolation_char"
                                && part.byte_range().contains(&offset)
                        });
                    }
                    if language == SymbolLanguage::Python && node.kind() == "format_specifier" {
                        // In `{value:{width}.1f}`, `width` is code and `.1f` is not.
                        return !node.named_children().any(|part| {
                            part.kind() == "format_expression"
                                && part.byte_range().contains(&offset)
                        });
                    }
                    // An unlinked compiler directive has no declaration. Its arguments
                    // can still reference symbols and must be checked independently.
                    if language == SymbolLanguage::Blood && node.kind() == "attribute" {
                        return !source.as_bytes()[node.start_byte()..offset].contains(&b'(');
                    }
                    // A discard is a path in the syntax tree, but never binds a name.
                    if language == SymbolLanguage::Blood && node.kind() == "path" {
                        return &source[node.byte_range()] == "_";
                    }
                    // Unlinked punctuation and keywords do not name the enclosing function.
                    if language == SymbolLanguage::Blood && !node.is_named() {
                        return node.kind().starts_with(|c: char| c.is_ascii_punctuation())
                            || matches!(node.kind(), "move" | "mut" | "view")
                            || node.parent().is_some_and(|parent| {
                                node.kind().starts_with(|c: char| c.is_ascii_alphabetic())
                                    && (parent.kind().ends_with("_expr")
                                        || parent.kind().ends_with("_clause")
                                        || parent.kind().ends_with("_statement"))
                            });
                    }
                    // Interpolated strings also contain code. Only match the literal fragments.
                    matches!(
                        (language, node.kind()),
                        (
                            SymbolLanguage::Nim,
                            "long_string_literal"
                                | "raw_string_literal"
                                | "interpreted_string_literal"
                        ) | (SymbolLanguage::Php, "string" | "string_content")
                            | (
                                SymbolLanguage::Kotlin,
                                "string_content"
                                    | "line_comment"
                                    | "multiline_comment"
                                    | "label"
                                    | "return@"
                                    | "break@"
                                    | "continue@"
                            )
                            | (
                                SymbolLanguage::Python,
                                "string_start"
                                    | "string_content"
                                    | "type_conversion"
                                    | "comment"
                                    | "integer"
                                    | "float"
                                    | "true"
                                    | "false"
                                    | "none"
                            )
                            | (
                                SymbolLanguage::TypeScript,
                                "string" | "string_fragment" | "comment"
                            )
                            | (
                                SymbolLanguage::Rust | SymbolLanguage::Rattle,
                                "line_comment"
                                    | "block_comment"
                                    | "string_literal"
                                    | "raw_string_literal"
                            )
                            // A named clause is not its function or a same-named parameter.
                            | (SymbolLanguage::Rattle, "contract_clause" | "proof_block")
                            | (
                                SymbolLanguage::Blood,
                                "line_comment"
                                    | "doc_comment"
                                    | "implicit_variant"
                                    | "scalar_type"
                                    | "number"
                                    | "boolean"
                                    | "char"
                                    | "escape_sequence"
                                    | "string_dollar"
                                    | "string_dollar_raw"
                                    | "string_content"
                                    | "raw_string"
                                    | "block_string"
                                    | "bytes_string"
                                    | "c_string"
                            )
                    )
                })?;
                if language == SymbolLanguage::Blood {
                    // A quoted search can borrow the first literal after the opening delimiter.
                    // Never step out of an escape, past the closing quote or into interpolation.
                    let quoted = fragment.kind() == "\"";
                    let fragment = if quoted
                        && let Some(first) = fragment.parent()?.named_children().next()
                        && first.start_byte() == offset + 1
                        && !first.kind().starts_with("interpolation_")
                    {
                        first
                    } else {
                        fragment
                    };
                    let literal = &source[fragment.byte_range()];
                    if !fragment.is_named() && !quoted
                        || matches!(
                            fragment.kind(),
                            "number"
                                | "boolean"
                                | "char"
                                | "escape_sequence"
                                | "string_dollar"
                                | "string_dollar_raw"
                        )
                    {
                        return Some(literal.to_owned());
                    }
                    // Skip leading punctuation in `--version`, but never cross into `$value`.
                    return Self::identifier_token_around_offset(
                        literal,
                        offset.saturating_sub(fragment.start_byte()),
                    )
                    .or_else(|| {
                        // Don't scan through an escape like `\n` for an identifier.
                        // Punctuation before an interpolation can select its body.
                        let parent = fragment.parent()?;
                        (quoted
                            || fragment.kind() == "string_content"
                                && parent.kind() == "string"
                                && (fragment.end_byte() + 1 == parent.end_byte()
                                    || source.as_bytes().get(fragment.end_byte()) == Some(&b'\\')
                                    || parent.named_children().any(|part| {
                                        part.end_byte() == fragment.start_byte()
                                            && part.kind() == "interpolation_name"
                                    })))
                        .then(|| literal.to_owned())
                    });
                }
            }
            Self::identifier_token_around_offset(&source, offset)
        };
        let mut self_type = None;
        let name = if is_about_word {
            open_name()
        } else {
            match Self::rust_self_at_place(corpora, (path, line, column), None) {
                Some(own_type) => {
                    let found = Self::undeclared_type(own_type, corpus, precise_graph, path);
                    self_type = found.map(Box::new);
                    Some("Self".to_owned())
                }
                None => open_name(),
            }
        };
        match name {
            Some(symbol_query) => Ok(ResolvedNavigationTarget {
                symbol_query,
                selection: match possible_field {
                    Some(field) => NavigationTargetSelection::DisambiguationRequired(
                        DisambiguationRequiredSymbolTarget {
                            candidates: vec![field],
                            candidate_count: 1,
                            selected_rank_candidate_count: 1,
                        },
                    ),
                    None => NavigationTargetSelection::Unresolved(self_type),
                },
                resolution_source: "location_token",
                precise_graph: None,
            }),
            None => resolved,
        }
    }

    /// Describe an undeclared Rust `Self` type and link its first resolvable component.
    fn undeclared_type(
        own_type: RustSelf,
        corpus: &Arc<RepositorySymbolCorpus>,
        precise_graph: Option<&CachedPreciseGraph>,
        path: &str,
    ) -> Option<UndeclaredType> {
        let RustSelf::Undeclared {
            text,
            parts,
            expansion,
        } = own_type
        else {
            return None;
        };
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        if let Some(expansion) = expansion {
            let index = precise_graph?;
            let same_type = |symbol: &str| rust_impl_type_of_member(symbol) == Some(&text);
            if !Self::macro_definitions_match(corpus, index, path, expansion.member, same_type) {
                return None;
            }
            // Unknown macro arguments can look like items. Verify the macro rule itself.
            let mut sources = OccurrenceSources::default();
            let path = Self::requested_location_path_for_corpus(corpus, path);
            let id = &corpus.repository_id;
            let graph = &index.graph;
            for (line, column, called) in expansion.calls {
                let symbols = graph.precise_symbols_at_location(id, &path, line, Some(column));
                let [found] = &symbols[..] else { return None };
                let definitions = graph.precise_definitions_for_symbol(id, &found.symbol);
                let [def] = &definitions[..] else { return None };
                let source = sources.of(&corpus.root, def)?;
                let range = &def.range;
                let name = rust_whole_item_macro(
                    Path::new(&def.path),
                    &source.text,
                    range.start_line,
                    range.start_column,
                )?;
                // An external index can predate a change to either end of the call. An alias
                // is indistinguishable from an edit in that case.
                if !graph.is_file_of_own_index(id, &path) {
                    let indexed = crate::graph::precise_navigation_identifier(&found.symbol)?;
                    if called != name || indexed.strip_suffix('!')? != name {
                        return None;
                    }
                }
            }
        }
        let part = parts.into_iter().find_map(|(line, column)| {
            let found = Self::target_in_precise_index(corpus, precise_graph?, path, line, column);
            // Block type parameters have no outline entry to link to.
            let declared = found?.1?;
            let question = GoToDefinitionParams {
                repository_id: Some(corpus.repository_id.clone()),
                path: Some(Self::requested_location_path_for_corpus(corpus, path)),
                line: Some(line),
                column: Some(column),
                ..GoToDefinitionParams::default()
            };
            Some((Self::bounded_text(&declared.symbol_query), question))
        });
        Some(UndeclaredType {
            text: Self::bounded_text(&text),
            part,
        })
    }

    /// Check same-language declarations outside SCIP coverage before treating a name as external.
    fn is_declared_beside_index(
        corpus: &RepositorySymbolCorpus,
        graph: &SymbolGraph,
        name: &str,
        path: &str,
    ) -> bool {
        let language = SymbolLanguage::of_names_in(Path::new(path));
        corpus.symbols.iter().any(|symbol| {
            let is_known = || {
                let path = Self::relative_display_path(&corpus.root, &symbol.path);
                graph.has_precise_file(&corpus.repository_id, &path)
            };
            symbol.name == name
                && SymbolLanguage::of_names_in(&symbol.path) == language
                && !is_known()
        })
    }

    /// A shared reference must not send follow-ups to an arbitrary declaration.
    /// Shorthand fields and local bindings have distinct roles and stay selectable.
    pub(in crate::mcp::server) fn shared_reference_choices(
        corpus: &RepositorySymbolCorpus,
        graph: &SymbolGraph,
        symbols: &[crate::graph::PreciseSymbolRecord],
        cursor: (&str, usize, Option<usize>),
    ) -> Option<ResolvedNavigationTarget> {
        let first = symbols.first()?;
        let possible_member = graph.possible_goose_member_at(first, cursor);
        if !possible_member
            && (symbols.len() < 2
                || !matches!(first.kind.as_str(), "property" | "function" | "method"))
        {
            return None;
        }
        let peers = symbols
            .iter()
            .filter(|s| s.kind == first.kind && s.display_name == first.display_name);
        let name = Self::precise_symbol_label(first);
        let candidates = peers.filter_map(|symbol| {
            let definition = graph
                .precise_definition_occurrence_for_symbol(&corpus.repository_id, &symbol.symbol)?;
            Self::corpus_symbol_of(corpus, graph, symbol, &definition)
                .map(|item| {
                    let mut item = item.clone();
                    // The outline can start before the name and include another overload's call.
                    item.line = definition.range.start_line;
                    item.span.start_column = definition.range.start_column;
                    Self::symbol_candidate(corpus, item, 0)
                })
                .or_else(|| Self::candidate_outside_corpus(corpus, symbol, &definition, &name))
        });
        let mut candidates = candidates.collect::<Vec<_>>();
        let count = candidates.len();
        if count == 0 || (count == 1 && !possible_member) {
            return None;
        }
        candidates.truncate(Self::MAX_LISTED_CANDIDATES);
        Some(ResolvedNavigationTarget {
            symbol_query: name,
            selection: NavigationTargetSelection::DisambiguationRequired(
                DisambiguationRequiredSymbolTarget {
                    candidates,
                    candidate_count: count,
                    selected_rank_candidate_count: count,
                },
            ),
            resolution_source: "location_precise",
            precise_graph: None,
        })
    }

    fn target_in_precise_index(
        corpus: &Arc<RepositorySymbolCorpus>,
        precise_graph: &CachedPreciseGraph,
        raw_path: &str,
        line: usize,
        column: usize,
    ) -> Option<PreciseTarget> {
        let path = Self::requested_location_path_for_corpus(corpus, raw_path);
        let graph = Arc::clone(&precise_graph.graph);
        let symbols = Self::precise_symbols_at(&graph, corpus, &path, line, Some(column));
        let repository_id = &corpus.repository_id;
        let choices =
            Self::shared_reference_choices(corpus, &graph, &symbols, (&path, line, Some(column)));
        let (precise_target, definition) = symbols.into_iter().find_map(|symbol| {
            // Nim shares a SCIP identity between a forward declaration and its body.
            // A cursor on either declaration must keep that site's own outline span.
            if SymbolLanguage::Nim.matches_path(Path::new(&path))
                && let Some(site) = graph
                    .precise_definitions_in_line(repository_id, &path, line)
                    .find(|site| {
                        site.symbol == symbol.symbol && site.contains_location(line, Some(column))
                    })
            {
                return Some((symbol, site));
            }
            let definition =
                graph.precise_definition_occurrence_for_symbol(repository_id, &symbol.symbol)?;
            Some((symbol, definition))
        })?;
        let symbol = Self::corpus_symbol_of(corpus, &graph, &precise_target, &definition);
        let resolved = choices.or_else(|| {
            symbol.map(|symbol| {
                let candidate = Self::symbol_candidate(corpus, symbol.clone(), 0);
                let precise_graph = Some(precise_graph.clone());
                Self::resolved_target_of_index(corpus, candidate, &precise_target, precise_graph)
            })
        });
        let of_file = Self::precise_graph_for_file(precise_graph.clone(), &path);
        let direct = DirectPreciseNavigationTarget {
            repository_id: repository_id.clone(),
            root: corpus.root.clone(),
            precise_target,
            coverage_mode: of_file.coverage_mode,
            ingest_stats: of_file.ingest_stats,
            graph,
            source_files_discovered: corpus.source_paths.len(),
        };
        Some((direct, resolved))
    }

    fn is_own_jvm_file(graph: &SymbolGraph, repository_id: &str, path: &str) -> bool {
        matches!(
            SymbolLanguage::from_path(Path::new(path)),
            Some(SymbolLanguage::Java | SymbolLanguage::Kotlin)
        ) && graph.is_file_of_own_index(repository_id, path)
    }

    /// The JVM resolver infers a delegated property's type without recording the
    /// implicit operator calls. Only the use list is partial, not the explicit rows.
    pub(super) fn kotlin_delegate_recovery(
        graph: &SymbolGraph,
        root: &Path,
        target: Option<&crate::graph::PreciseSymbolRecord>,
        coverage: &mut PreciseCoverageMode,
        tool: &'static str,
        empty: bool,
    ) -> Option<RecoveryFields> {
        let target = target?;
        let name = target.display_name.as_str();
        if !matches!(name, "getValue" | "setValue" | "provideDelegate")
            || !matches!(target.kind.as_str(), "method" | "function")
            || *coverage == PreciseCoverageMode::None
            || resolver_of_symbol(&target.symbol)?.name() != "jvm"
        {
            return None;
        }
        let id = &target.repository_id;
        let site = graph.precise_definition_occurrence_for_symbol(id, &target.symbol)?;
        let path = Path::new(&site.path);
        if !SymbolLanguage::Kotlin.matches_path(path) || !graph.is_file_of_own_index(id, &site.path)
        {
            return None;
        }
        let source = Self::generated_name_input(root, path)?;
        let mut parser = crate::languages::parser_for_path(SymbolLanguage::Kotlin, path).ok()?;
        let tree = parser.parse(&source)?;
        let owner = kotlin_delegate_owner(tree.root_node(), &source, site.range, name)?;
        *coverage = PreciseCoverageMode::Partial;
        let mut recovery = if empty {
            RecoveryFields::query_miss(tool, Some(name))
        } else {
            RecoveryFields::default()
        };
        recovery.correction_hint = Some(format!(
            "The Kotlin index can miss implicit `{name}` calls. Check properties delegated with `by {owner}` and follow references to each property."
        ));
        recovery.next_actions.push(canonical_next_action(
            KOTLIN_DELEGATE_CHECK,
            NextActionRole::VerifyExact,
            0,
            NextActionTarget::SearchText(SearchTextParams {
                query: format!("by {owner}"),
                repository_id: Some(id.clone()),
                pattern_type: Some(SearchPatternType::Literal),
                path_regex: Some(r"\.kts?$".to_owned()),
                case_sensitive: Some(true),
                ..Default::default()
            }),
            "check for Kotlin delegated properties; a declaration alone does not prove an operator call",
        ));
        Some(recovery)
    }

    /// A modifier or a type annotation can precede the name in the outline.
    /// Match the indexed name to the same enclosing span in both directions.
    fn function_needs_outline_span(
        graph: &SymbolGraph,
        repository_id: &str,
        path: &str,
        kind: &str,
    ) -> bool {
        if matches!(kind, "getter" | "setter") {
            return SymbolLanguage::TypeScript.matches_path(Path::new(path))
                && graph.is_file_of_own_index(repository_id, path);
        }
        matches!(kind, "function" | "method" | "static_method")
            && matches!(
                (SymbolLanguage::from_path(Path::new(path)), kind),
                (Some(SymbolLanguage::Goose), "function") | (Some(SymbolLanguage::Roc), _)
            )
            && graph.is_file_of_own_index(repository_id, path)
    }

    /// Match the nearest preceding declaration by span, name, and kind to exclude shadowing locals.
    pub(super) fn annotated_outline<'c>(
        corpus: &'c RepositorySymbolCorpus,
        graph: &SymbolGraph,
        target: &crate::graph::PreciseSymbolRecord,
        definition: &crate::graph::PreciseOccurrenceRecord,
    ) -> Option<&'c SymbolDefinition> {
        let range = &definition.range;
        let symbols = corpus.symbols_by_relative_path.get(&definition.path)?;
        let end = symbols.partition_point(|position| {
            let symbol = &corpus.symbols[*position];
            (symbol.line, symbol.span.start_column) <= (range.start_line, range.start_column)
        });
        let symbol = &corpus.symbols[*symbols[..end].last()?];
        let fits = symbol.kind.as_str() == target.kind
            || (symbol.language == SymbolLanguage::Roc
                && symbol.kind == SymbolKind::Function
                && matches!(target.kind.as_str(), "method" | "static_method"))
            || matches!(
                (symbol.kind, target.kind.as_str()),
                (
                    SymbolKind::Method,
                    "static_method" | "constructor" | "getter" | "setter"
                ) | (SymbolKind::Class, "interface")
                    | (SymbolKind::PhpTrait, "trait")
                    | (SymbolKind::PhpEnum, "enum")
                    | (
                        SymbolKind::Property | SymbolKind::Constant,
                        "field" | "static_variable"
                    )
                    | (SymbolKind::EnumCase, "enum_member")
            );
        if !fits
            || symbol.name != target.display_name
            || !Self::source_span_contains_precise_range(&symbol.span, range)
        {
            return None;
        }
        // Kotlin outlines omit local functions. Only the first function in this span can
        // match the outline, even if a local function shares its name.
        if symbol.language == SymbolLanguage::Kotlin && symbol.kind == SymbolKind::Function {
            let start = (symbol.line, symbol.span.start_column);
            let name = (range.start_line, range.start_column);
            let id = &corpus.repository_id;
            let mut definitions = graph.precise_definitions_in(id, &definition.path, start..=name);
            let first = definitions.find(|other| {
                other.symbol == target.symbol
                    || graph
                        .precise_symbol(id, &other.symbol)
                        .is_some_and(|other| other.kind == "function")
            })?;
            if first.symbol != target.symbol {
                return None;
            }
        }
        Some(symbol)
    }

    fn corpus_symbol_of<'c>(
        corpus: &'c RepositorySymbolCorpus,
        graph: &SymbolGraph,
        precise_target: &crate::graph::PreciseSymbolRecord,
        definition: &crate::graph::PreciseOccurrenceRecord,
    ) -> Option<&'c SymbolDefinition> {
        // An implicit file module and a namespace written on line one can share
        // a name. Only the written declaration belongs to the outline.
        if precise_target.kind == "module" && !definition.range.is_name() {
            return None;
        }
        if Self::is_own_jvm_file(graph, &corpus.repository_id, &definition.path)
            || Self::function_needs_outline_span(
                graph,
                &corpus.repository_id,
                &definition.path,
                &precise_target.kind,
            )
        {
            return Self::annotated_outline(corpus, graph, precise_target, definition);
        }
        if SymbolLanguage::from_path(Path::new(&definition.path)) == Some(SymbolLanguage::Php)
            && graph.is_file_of_own_index(&corpus.repository_id, &definition.path)
            && let Some(outline) =
                Self::annotated_outline(corpus, graph, precise_target, definition)
        {
            return Some(outline);
        }
        let name = Self::precise_symbol_label(precise_target);
        let line = definition.range.start_line;
        let symbols = corpus.symbols_by_relative_path.get(&definition.path)?;
        let line_of = |position: &usize| corpus.symbols[*position].line;
        let start = symbols.partition_point(|position| line_of(position) < line);
        let end = symbols.partition_point(|position| line_of(position) <= line);
        let in_line = symbols[start..end].iter().rev();
        let symbol = in_line
            .map(|position| &corpus.symbols[*position])
            .find(|symbol| symbol.name == name)?;
        // Roc outlines start at the whole pattern. Its opening delimiter cannot
        // be used to navigate back to the first binding in a tuple or record.
        if symbol.language == SymbolLanguage::Roc
            && precise_target.kind == "variable"
            && symbol.span.start_column != definition.range.start_column
        {
            return None;
        }
        // A parameter can share its function's name and line, but occurs later.
        let is_first_in_line = || {
            let repository_id = &corpus.repository_id;
            graph
                .precise_definitions_in_line(repository_id, &definition.path, line)
                .find(|other| {
                    other.range.is_name()
                        && graph
                            .precise_symbol(repository_id, &other.symbol)
                            .is_some_and(|other| Self::precise_symbol_label(&other) == name)
                })
                .is_none_or(|first| first.range.start_column >= definition.range.start_column)
        };
        is_first_in_line().then_some(symbol)
    }

    /// With a file hint, consider occurrences in that file and definitions in its language.
    /// Without a file hint, consider all languages.
    fn meanings_of_name(
        corpus: &RepositorySymbolCorpus,
        graph: &SymbolGraph,
        name: &str,
        (file, line): (Option<&str>, Option<usize>),
    ) -> Vec<Meaning> {
        let id = &corpus.repository_id;
        let source = file.and_then(|file| read_text(&corpus.root, &corpus.root.join(file)));
        let source = source.map(|text| OccurrenceSource::new(text, false));
        let mut targets = graph
            .matching_precise_symbols_for_navigation(id, name, name)
            .into_iter()
            .map(|target| (target.symbol.clone(), target))
            .collect::<BTreeMap<_, _>>();
        // Retain each symbol's best spelling and line match across its occurrences.
        let mut in_file = BTreeMap::new();
        let places = file.map(|file| graph.precise_occurrences_for_file(id, file));
        for place in places.unwrap_or_default() {
            let range = &place.range;
            let text = source.as_ref().and_then(|source| source.text_at(range));
            // Source text can identify locals whose SCIP records omit display names.
            let is_called_so = text == Some(name);
            if is_called_so && !targets.contains_key(&place.symbol) {
                let target = graph.precise_symbol(id, &place.symbol);
                targets.extend(target.map(|target| (place.symbol.clone(), target)));
            }
            let misfit = [!is_called_so, Some(range.start_line) != line];
            let least = in_file.entry(place.symbol).or_insert(misfit);
            *least = misfit.min(*least);
        }

        let language = file.map(|file| SymbolLanguage::of_names_in(Path::new(file)));
        let needs_occurrence = file.is_some_and(Self::unsupported_navigation_source);
        let meanings = targets.into_values().filter_map(|target| {
            let is_here = in_file.get(&target.symbol);
            let [is_called_otherwise, is_off_line] = is_here.unwrap_or(&[true; 2]);
            // An explicit name without a cursor can still have a real SCIP link. Require
            // the spelling in this file and, when supplied, on this line.
            if needs_occurrence && (*is_called_otherwise || line.is_some() && *is_off_line) {
                return None;
            }
            let is_exact = !is_called_otherwise
                || target.symbol == name
                || target.display_name == name
                || target.display_name.is_empty() && Self::precise_symbol_label(&target) == name;
            let definition = graph.precise_definition_occurrence_for_symbol(id, &target.symbol)?;
            let own_language = SymbolLanguage::of_names_in(Path::new(&definition.path));
            let is_in_language = language.is_none_or(|language| own_language == language);
            let is_variable = crate::graph::is_local_symbol(&target.symbol);
            (is_here.is_some() || is_in_language).then(|| Meaning {
                misfit: [
                    !is_exact,
                    is_here.is_none(),
                    is_here.is_none() && is_variable,
                    *is_off_line,
                ],
                target,
                definition,
            })
        });
        meanings.collect()
    }

    /// Refine an outline selection with SCIP and line evidence. Return `None` if neither
    /// improves the selection. Ties require disambiguation; case-only matches stay heuristic.
    /// Without a file, prefer exact outline matches and avoid selecting a local by name alone.
    pub(in crate::mcp::server) fn resolve_name_beside_file(
        &self,
        corpora: &[Arc<RepositorySymbolCorpus>],
        name: &str,
        place: (Option<&str>, Option<usize>),
        outlined: Option<&NavigationTargetSelection>,
    ) -> Option<ResolvedNavigationTarget> {
        let (file, line) = place;
        let language = match file {
            Some(file) => Some(SymbolLanguage::of_names_in(Path::new(file))?),
            None => None,
        };
        let mut candidates = match outlined {
            Some(NavigationTargetSelection::Resolved(target)) => vec![&target.candidate],
            Some(NavigationTargetSelection::DisambiguationRequired(target)) => {
                target.candidates.iter().collect()
            }
            _ => Vec::new(),
        };
        let is_in_other_case = |candidate: &&SymbolCandidate| {
            let own_name = &candidate.symbol.name;
            own_name != name && own_name.eq_ignore_ascii_case(name)
        };
        if file.is_none() && !candidates.iter().all(is_in_other_case) {
            return None;
        }
        let budgets = self.find_references_resource_budgets();
        let mut in_index = BTreeSet::new();
        let loaded = corpora.iter().filter_map(|corpus| {
            let precise_graph = self.precise_graph_for_corpus(corpus, budgets).ok()?;
            let meanings = Self::meanings_of_name(corpus, &precise_graph.graph, name, place);
            // Count a JVM declaration once, at its name, before comparing with the requested line.
            let id = &corpus.repository_id;
            if !candidates.is_empty()
                && matches!(
                    language,
                    Some(SymbolLanguage::Java | SymbolLanguage::Kotlin)
                )
            {
                for meaning in &meanings {
                    if Self::is_own_jvm_file(&precise_graph.graph, id, &meaning.definition.path)
                        && let Some(symbol) = Self::annotated_outline(
                            corpus,
                            &precise_graph.graph,
                            &meaning.target,
                            &meaning.definition,
                        )
                    {
                        in_index.insert((id, symbol.stable_id));
                    }
                }
            }
            Some((corpus, precise_graph, meanings))
        });
        let mut loaded = loaded.collect::<Vec<_>>();
        candidates.retain(|candidate| {
            let symbol = &candidate.symbol;
            symbol.name.eq_ignore_ascii_case(name)
                && (language.is_none() || SymbolLanguage::of_names_in(&symbol.path) == language)
                && !in_index.contains(&(&candidate.repository_id, symbol.stable_id))
        });
        let path_of = |candidate: &SymbolCandidate| {
            Self::relative_display_path(&candidate.root, &candidate.symbol.path)
        };
        let misfit_of = |candidate: &SymbolCandidate| {
            let is_here = Some(path_of(candidate).as_str()) == file;
            let is_in_line = is_here && Some(candidate.symbol.line) == line;
            [candidate.symbol.name != name, !is_here, false, !is_in_line]
        };
        let least = (loaded.iter().flat_map(|(.., meanings)| meanings))
            .map(|meaning| meaning.misfit)
            .chain(candidates.iter().map(|candidate| misfit_of(candidate)))
            .min()?;
        let [is_in_other_case, _, is_variable_elsewhere, is_off_line] = least;
        if file.is_none() && !is_in_other_case && is_variable_elsewhere {
            return None;
        }
        for (.., meanings) in &mut loaded {
            meanings.retain(|meaning| meaning.misfit == least);
        }
        candidates.retain(|candidate| misfit_of(candidate) == least);

        // Deduplicate outlines against every SCIP definition, including overloads.
        let mut defined = BTreeSet::new();
        for (corpus, precise_graph, meanings) in &loaded {
            let id = &corpus.repository_id;
            for Meaning { target, .. } in meanings {
                let places =
                    (precise_graph.graph).precise_definitions_for_symbol(id, &target.symbol);
                defined.extend(
                    places
                        .into_iter()
                        .map(|it| (id, it.path, it.range.start_line)),
                );
            }
        }
        // External indexes can retain a declaration's pre-edit line number.
        let is_moved = |candidate: &SymbolCandidate| {
            let (id, path) = (&candidate.repository_id, path_of(candidate));
            loaded.iter().any(|(corpus, precise_graph, meanings)| {
                corpus.repository_id == *id
                    && !precise_graph.graph.is_file_of_own_index(id, &path)
                    && meanings.iter().any(|it| {
                        it.definition.path == path
                            && !crate::graph::is_local_symbol(&it.target.symbol)
                    })
            })
        };
        let is_only_one = candidates.len() == 1;
        let settled = match outlined {
            Some(NavigationTargetSelection::Resolved(target)) if is_only_one => Some(target),
            _ => None,
        };
        candidates.retain(|candidate| {
            let place = (
                &candidate.repository_id,
                path_of(candidate),
                candidate.symbol.line,
            );
            !defined.contains(&place) && !(is_only_one && is_moved(candidate))
        });

        let known = loaded
            .iter()
            .map(|(.., meanings)| meanings.len())
            .sum::<usize>();
        let count = known + candidates.len();
        if known == 0 {
            let candidate = match candidates[..] {
                [candidate] if !is_off_line => candidate,
                _ => return None,
            };
            let mut corpora = corpora.iter();
            let corpus = corpora.find(|corpus| corpus.repository_id == candidate.repository_id)?;
            return Some(ResolvedNavigationTarget {
                symbol_query: name.to_owned(),
                selection: Self::selection_of_only(corpus, candidate.clone()),
                resolution_source: "symbol",
                precise_graph: None,
            });
        }
        let mut candidates = candidates.into_iter().cloned().collect::<Vec<_>>();
        for (corpus, precise_graph, meanings) in loaded {
            for Meaning {
                target, definition, ..
            } in meanings
            {
                // Keep the outline's current position and the index's symbol identity.
                if let (1, Some(settled), false) = (count, settled, is_in_other_case) {
                    let settled = ResolvedSymbolTarget {
                        precise_symbol: Some(target),
                        ..ResolvedSymbolTarget::clone(settled)
                    };
                    return Some(ResolvedNavigationTarget {
                        symbol_query: name.to_owned(),
                        selection: NavigationTargetSelection::Resolved(Box::new(settled)),
                        resolution_source: "symbol",
                        precise_graph: Some(precise_graph),
                    });
                }
                let symbol =
                    Self::corpus_symbol_of(corpus, &precise_graph.graph, &target, &definition);
                let mut candidate = match symbol {
                    Some(symbol) => Self::symbol_candidate(corpus, symbol.clone(), 0),
                    None => {
                        let own_name =
                            is_in_other_case.then(|| Self::precise_symbol_label(&target));
                        let name = own_name.as_deref().unwrap_or(name);
                        Self::candidate_outside_corpus(corpus, &target, &definition, name)?
                    }
                };
                if count == 1 && is_in_other_case {
                    return Some(ResolvedNavigationTarget {
                        symbol_query: name.to_owned(),
                        selection: Self::selection_of_only(corpus, candidate),
                        resolution_source: "symbol",
                        precise_graph: Some(precise_graph),
                    });
                }
                if count == 1 {
                    let precise_graph = Some(precise_graph);
                    return Some(ResolvedNavigationTarget {
                        resolution_source: match file {
                            Some(_) => "symbol",
                            None => "symbol_precise_direct",
                        },
                        ..Self::resolved_target_of_index(corpus, candidate, &target, precise_graph)
                    });
                }
                // A disambiguation retry must land on the name, not the start of its outline.
                candidate.symbol.line = definition.range.start_line;
                candidate.symbol.span.start_column = definition.range.start_column;
                candidates.push(candidate);
            }
        }
        candidates.sort_by(|left, right| {
            let place = |it: &SymbolCandidate| (it.symbol.line, it.symbol.span.start_column);
            (left.repository_id.cmp(&right.repository_id))
                .then_with(|| left.symbol.path.cmp(&right.symbol.path))
                .then_with(|| place(left).cmp(&place(right)))
        });
        candidates.truncate(Self::MAX_LISTED_CANDIDATES);
        let target = DisambiguationRequiredSymbolTarget {
            candidates,
            candidate_count: count,
            selected_rank_candidate_count: count,
        };
        Some(ResolvedNavigationTarget {
            symbol_query: name.to_owned(),
            selection: NavigationTargetSelection::DisambiguationRequired(target),
            resolution_source: "symbol",
            precise_graph: None,
        })
    }

    pub(in crate::mcp::server) fn resolved_target_by_precise_id(
        corpus: &Arc<RepositorySymbolCorpus>,
        precise_target: &crate::graph::PreciseSymbolRecord,
        precise_graph: &CachedPreciseGraph,
    ) -> Option<ResolvedNavigationTarget> {
        let definition = Self::precise_definition_occurrence_for_symbol(
            &precise_graph.graph,
            &corpus.repository_id,
            &precise_target.symbol,
        )?;
        let name = Self::precise_symbol_label(precise_target);
        let graph = &precise_graph.graph;
        let ts_function = precise_target.kind == "function"
            && SymbolLanguage::from_path(Path::new(&definition.path))
                == Some(SymbolLanguage::TypeScript)
            && graph.is_file_of_own_index(&corpus.repository_id, &definition.path);
        let outline = |site: &crate::graph::PreciseOccurrenceRecord| {
            let symbol = Self::corpus_symbol_of(corpus, graph, precise_target, site)?;
            // TypeScript outlines start at `async` or `function`, SCIP at the name.
            (symbol.span.start_column == site.range.start_column
                || Self::function_needs_outline_span(
                    graph,
                    &corpus.repository_id,
                    &site.path,
                    &precise_target.kind,
                )
                || ts_function
                    && symbol.kind == SymbolKind::Function
                    && Self::source_span_contains_precise_range(&symbol.span, &site.range))
            .then_some(symbol)
        };
        let candidate = outline(&definition)
            .or_else(|| {
                // Overload signatures and their body share an identity. Only the body
                // has a function outline that can own outgoing calls.
                if !ts_function {
                    return None;
                }
                let sites = graph
                    .precise_definitions_for_symbol(&corpus.repository_id, &precise_target.symbol);
                let mut bodies = sites
                    .iter()
                    .skip(1)
                    .filter(|site| site.path == definition.path)
                    .filter_map(outline);
                let body = bodies.next()?;
                bodies.next().is_none().then_some(body)
            })
            .map(|symbol| Self::symbol_candidate(corpus, symbol.clone(), 0))
            .or_else(|| {
                Self::candidate_outside_corpus(corpus, precise_target, &definition, &name)
            })?;
        Some(Self::resolved_target_of_index(
            corpus,
            candidate,
            precise_target,
            Some(precise_graph.clone()),
        ))
    }

    /// Adapt a SCIP-only symbol to a corpus candidate for recognized languages. Expose the
    /// SCIP identifier, not the synthetic stable ID.
    fn candidate_outside_corpus(
        corpus: &RepositorySymbolCorpus,
        precise_target: &crate::graph::PreciseSymbolRecord,
        definition: &crate::graph::PreciseOccurrenceRecord,
        name: &str,
    ) -> Option<SymbolCandidate> {
        let kind = SymbolKind::ALL
            .into_iter()
            .find(|kind| kind.as_str() == precise_target.kind);
        let symbol = SymbolDefinition {
            stable_id: blake3::hash(precise_target.symbol.as_bytes()).into(),
            language: SymbolLanguage::of_names_in(Path::new(&definition.path))?,
            kind: kind.unwrap_or(SymbolKind::Property),
            name: name.to_owned(),
            path: corpus.root.join(&definition.path).into(),
            line: definition.range.start_line,
            span: SourceSpan {
                start_byte: 0,
                end_byte: 0,
                start_line: definition.range.start_line,
                start_column: definition.range.start_column,
                end_line: definition.range.end_line,
                end_column: definition.range.end_column,
            },
        };
        let kind = Self::display_symbol_kind(&precise_target.kind);
        let candidate = Self::symbol_candidate(corpus, symbol, 0);
        Some(SymbolCandidate {
            id: precise_target.symbol.clone(),
            kind: kind.unwrap_or(candidate.kind),
            ..candidate
        })
    }

    fn resolved_target_of_index(
        corpus: &Arc<RepositorySymbolCorpus>,
        candidate: SymbolCandidate,
        precise_target: &crate::graph::PreciseSymbolRecord,
        precise_graph: Option<CachedPreciseGraph>,
    ) -> ResolvedNavigationTarget {
        ResolvedNavigationTarget {
            symbol_query: candidate.symbol.name.clone(),
            selection: NavigationTargetSelection::Resolved(Box::new(ResolvedSymbolTarget {
                candidate,
                corpus: Arc::clone(corpus),
                candidate_count: 1,
                selected_rank_candidate_count: 1,
                namesakes: Vec::new(),
                precise_symbol: Some(precise_target.clone()),
            })),
            resolution_source: "location_precise",
            precise_graph,
        }
    }

    pub(in crate::mcp::server) fn canonicalize_navigation_path(
        root: &Path,
        raw_path: &str,
    ) -> String {
        let normalized_path = raw_path.replace('\\', "/");
        let path = PathBuf::from(normalized_path);
        let absolute_path = if path.is_absolute() {
            path
        } else {
            root.join(path)
        };
        Self::relative_display_path(root, &absolute_path)
    }

    pub(in crate::mcp::server) fn precise_definition_occurrence_for_symbol(
        graph: &SymbolGraph,
        repository_id: &str,
        symbol: &str,
    ) -> Option<crate::graph::PreciseOccurrenceRecord> {
        graph.precise_definition_occurrence_for_symbol(repository_id, symbol)
    }

    fn precise_navigation_candidate_anchor_rank(
        graph: &SymbolGraph,
        repository_id: &str,
        root: &Path,
        target_symbol: &SymbolDefinition,
        precise_target: &crate::graph::PreciseSymbolRecord,
    ) -> (u8, String, usize, usize) {
        let Some(definition) = Self::precise_definition_occurrence_for_symbol(
            graph,
            repository_id,
            &precise_target.symbol,
        ) else {
            return (4, String::new(), usize::MAX, usize::MAX);
        };

        let target_path = Self::relative_display_path(root, &target_symbol.path);
        let definition_path = Self::canonicalize_navigation_path(root, &definition.path);
        let rank = if definition_path == target_path
            && definition.range.start_line == target_symbol.line
            && definition.range.start_column == target_symbol.span.start_column
        {
            0
        } else if definition_path == target_path
            && definition.range.start_line == target_symbol.line
        {
            1
        } else if definition_path == target_path {
            2
        } else {
            3
        };

        (
            rank,
            definition_path,
            definition.range.start_line,
            definition.range.start_column,
        )
    }

    fn matching_precise_symbols_for_resolved_target(
        graph: &SymbolGraph,
        corpus: &RepositorySymbolCorpus,
        symbol_query: &str,
        target_symbol: &SymbolDefinition,
    ) -> Vec<crate::graph::PreciseSymbolRecord> {
        let repository_id = &corpus.repository_id;
        let language = SymbolLanguage::of_names_in(&target_symbol.path);
        let file = Self::relative_display_path(&corpus.root, &target_symbol.path);
        // The built-in Blood index has no namespace identities. An issued outline target
        // must not pick up a same-named SCIP symbol, even on the same line.
        if target_symbol.language == SymbolLanguage::Blood
            && target_symbol.kind == SymbolKind::Module
            && graph.is_file_of_own_index(repository_id, &file)
        {
            return Vec::new();
        }
        // A Goose module outline is a written namespace. The implicit file module
        // can have the same name and start at the same column as the keyword.
        if target_symbol.language == SymbolLanguage::Goose
            && target_symbol.kind == SymbolKind::Module
            && graph.is_file_of_own_index(repository_id, &file)
        {
            return graph
                .precise_definitions_in_line(repository_id, &file, target_symbol.line)
                .filter(|entry| {
                    Self::source_span_contains_precise_range(&target_symbol.span, &entry.range)
                })
                .filter_map(|entry| graph.precise_symbol(repository_id, &entry.symbol))
                .filter(|symbol| {
                    symbol.kind == "namespace" && symbol.display_name == target_symbol.name
                })
                .collect();
        }
        // A contextually typed object method can reference the interface member
        // at its name, without declaring a second symbol for the implementation.
        if target_symbol.language == SymbolLanguage::TypeScript
            && target_symbol.kind == SymbolKind::Method
            && graph.is_file_of_own_index(repository_id, &file)
        {
            let at_name = graph.precise_symbols_at_location(
                repository_id,
                &file,
                target_symbol.line,
                Some(target_symbol.span.start_column),
            );
            if let [method] = at_name.as_slice()
                && method.display_name == target_symbol.name
                && method.kind == "method"
            {
                return at_name;
            }
            // An accessor's outline starts at `get` or `set`. Its name is the first
            // definition inside that span, not necessarily the first one on the line.
            let span = &target_symbol.span;
            let range = (span.start_line, span.start_column)..=(span.end_line, span.end_column);
            if let Some(site) = graph
                .precise_definitions_in(repository_id, &file, range)
                .next()
                && let Some(accessor) = graph.precise_symbol(repository_id, &site.symbol)
                && matches!(accessor.kind.as_str(), "getter" | "setter")
                && Self::annotated_outline(corpus, graph, &accessor, &site)
                    .is_some_and(|owner| owner.stable_id == target_symbol.stable_id)
            {
                return vec![accessor];
            }
        }
        // The dotted view name and zero-width component alias denote the same template.
        // Component tags inside the view have nonempty spans and name other targets.
        if target_symbol.language == SymbolLanguage::Blade
            && (target_symbol.kind == SymbolKind::Module
                || (target_symbol.kind == SymbolKind::Component
                    && target_symbol.span.start_byte == target_symbol.span.end_byte))
            && let Some(template) = graph
                .precise_definitions_in_line(repository_id, &file, 1)
                .filter_map(|entry| graph.precise_symbol(repository_id, &entry.symbol))
                .find(|symbol| symbol.kind == "file")
        {
            return vec![template];
        }
        // Nim outlines keep the backticks and start at the routine keyword. The built-in
        // index binds the text inside the quotes. Never substitute a namesake overload.
        if target_symbol.language == SymbolLanguage::Nim
            && matches!(
                target_symbol.kind,
                SymbolKind::Function | SymbolKind::Method
            )
            && let Some(name) = target_symbol
                .name
                .strip_prefix('`')
                .and_then(|name| name.strip_suffix('`'))
            && graph.is_file_of_own_index(repository_id, &file)
        {
            let mut routines = graph
                .precise_definitions_in_line(repository_id, &file, target_symbol.line)
                .filter(|entry| {
                    Self::source_span_contains_precise_range(&target_symbol.span, &entry.range)
                })
                .filter_map(|entry| graph.precise_symbol(repository_id, &entry.symbol))
                .filter(|symbol| {
                    symbol.display_name == name
                        && (symbol.kind == target_symbol.kind.as_str()
                            || target_symbol.kind == SymbolKind::Function && symbol.kind == "macro")
                });
            return match (routines.next(), routines.next()) {
                (Some(symbol), None) => vec![symbol],
                _ => Vec::new(),
            };
        }
        let name = match (language, target_symbol.kind) {
            (Some(SymbolLanguage::Php), SymbolKind::Property) => {
                target_symbol.name.trim_start_matches('$')
            }
            _ => &target_symbol.name,
        };
        let mut named =
            graph.matching_precise_symbols_for_navigation(repository_id, symbol_query, name);
        if Self::is_own_jvm_file(graph, repository_id, &file)
            || Self::function_needs_outline_span(
                graph,
                repository_id,
                &file,
                target_symbol.kind.as_str(),
            )
            || target_symbol.language == SymbolLanguage::Php
                && matches!(
                    target_symbol.kind,
                    SymbolKind::Class
                        | SymbolKind::Interface
                        | SymbolKind::PhpTrait
                        | SymbolKind::PhpEnum
                        | SymbolKind::Function
                        | SymbolKind::Method
                        | SymbolKind::EnumCase
                )
                && graph.is_file_of_own_index(repository_id, &file)
        {
            // A search result selects one declaration, not every overload with the same name.
            named.retain(|target| {
                graph
                    .precise_definition_occurrence_for_symbol(repository_id, &target.symbol)
                    .filter(|definition| definition.path == file)
                    .and_then(|definition| {
                        Self::annotated_outline(corpus, graph, target, &definition)
                    })
                    .is_some_and(|symbol| symbol.stable_id == target_symbol.stable_id)
            });
            if named.len() > 1 {
                named.clear();
            }
            return named;
        }
        let is_file_known = graph.has_precise_file(repository_id, &file);
        // One SCIP identity can have several declarations, including an overload's
        // implementation. Check the selected line before ranking by the first one.
        let declared_here: BTreeMap<_, _> = graph
            .precise_definitions_in_line(repository_id, &file, target_symbol.line)
            .map(|definition| (definition.symbol, definition.range.start_column))
            .collect();
        // For `const f = ...; return { f }` an issued arrow target must not
        // fall through to the same-line property's calls when the arrow has none.
        if target_symbol.language == SymbolLanguage::TypeScript
            && target_symbol.kind == SymbolKind::Function
            && graph.is_file_of_own_index(repository_id, &file)
            && let Some(function) = named.iter().find(|target| {
                target.kind == "function"
                    && target.display_name == target_symbol.name
                    && declared_here.get(&target.symbol) == Some(&target_symbol.span.start_column)
            })
        {
            return vec![function.clone()];
        }
        let mut candidates = named
            .into_iter()
            .map(|candidate| {
                let rank = if let Some(&column) = declared_here.get(&candidate.symbol) {
                    let rank = u8::from(column != target_symbol.span.start_column);
                    (rank, file.clone(), target_symbol.line, column)
                } else {
                    Self::precise_navigation_candidate_anchor_rank(
                        graph,
                        repository_id,
                        &corpus.root,
                        target_symbol,
                        &candidate,
                    )
                };
                (rank, candidate)
            })
            // Locals and built-in definitions must match the target file and line. Allow
            // other external matches only in the same language and for an indexed target file.
            .filter(|((rank, ..), candidate)| {
                let symbol = &candidate.symbol;
                *rank <= 1
                    || is_file_known
                        && !(crate::graph::is_local_symbol(symbol)
                            || is_symbol_of_own_index(symbol))
                        && graph.language_of_precise_symbol(repository_id, symbol) == language
            })
            .collect::<Vec<_>>();
        // Prefer file and line matches over namesakes defined elsewhere.
        if candidates.iter().any(|((rank, ..), _)| *rank <= 1) {
            candidates.retain(|((rank, ..), _)| *rank <= 1);
        }
        candidates.sort_by(|(left_rank, left), (right_rank, right)| {
            left_rank
                .cmp(right_rank)
                .then_with(|| left.symbol.cmp(&right.symbol))
        });
        candidates
            .into_iter()
            .map(|(_, candidate)| candidate)
            .collect()
    }

    /// Select a SCIP target directly, restricting matches to the file's language when known.
    pub(in crate::mcp::server) fn select_direct_precise_navigation_target(
        &self,
        corpora: &[Arc<RepositorySymbolCorpus>],
        symbol_query: &str,
        file: Option<&str>,
        resource_budgets: FindReferencesResourceBudgets,
    ) -> Result<Option<DirectPreciseNavigationTarget>, ErrorData> {
        let language = file.and_then(|file| SymbolLanguage::of_names_in(Path::new(file)));
        let mut best_rank = None;
        let mut best_target: Option<DirectPreciseNavigationTarget> = None;
        let mut is_data_awaited = false;
        for corpus in corpora {
            let cached_precise_graph =
                self.precise_graph_for_corpus(corpus.as_ref(), resource_budgets)?;
            is_data_awaited |= !cached_precise_graph.ingest_stats.being_written.is_empty();
            let graph = cached_precise_graph.graph;
            for (symbol_rank, precise_target) in graph
                .matching_precise_symbols_for_navigation(
                    &corpus.repository_id,
                    symbol_query,
                    symbol_query,
                )
                .into_iter()
                .enumerate()
            {
                let symbol = &precise_target.symbol;
                let name = Self::precise_symbol_label(&precise_target);
                let is_in_other_case =
                    name != symbol_query && name.eq_ignore_ascii_case(symbol_query);
                if is_in_other_case
                    || language.is_some()
                        && graph.language_of_precise_symbol(&corpus.repository_id, symbol)
                            != language
                {
                    continue;
                }
                let definition =
                    graph.precise_definition_occurrence_for_symbol(&corpus.repository_id, symbol);
                let candidate_rank = (
                    symbol_rank,
                    usize::from(definition.is_none()),
                    definition
                        .as_ref()
                        .map(|occurrence| occurrence.path.clone())
                        .unwrap_or_default(),
                    definition
                        .as_ref()
                        .map(|occurrence| occurrence.range.start_line)
                        .unwrap_or(usize::MAX),
                    definition
                        .as_ref()
                        .map(|occurrence| occurrence.range.start_column)
                        .unwrap_or(usize::MAX),
                    corpus.repository_id.clone(),
                    precise_target.symbol.clone(),
                );
                let candidate_target = DirectPreciseNavigationTarget {
                    repository_id: corpus.repository_id.clone(),
                    root: corpus.root.clone(),
                    precise_target,
                    coverage_mode: cached_precise_graph.coverage_mode,
                    ingest_stats: cached_precise_graph.ingest_stats.clone(),
                    graph: Arc::clone(&graph),
                    source_files_discovered: corpus.source_paths.len(),
                };
                if best_rank
                    .as_ref()
                    .is_none_or(|current_best| candidate_rank < *current_best)
                {
                    best_rank = Some(candidate_rank);
                    best_target = Some(candidate_target);
                }
            }
        }

        // Pending SCIP data may contain symbols absent from every outline.
        if best_target.is_none() && is_data_awaited {
            return Err(Self::resource_not_found(
                "symbol not found, but Frigg is still writing the precise navigation data",
                Some(json!({
                    "symbol": symbol_query,
                    "retryable": true,
                    "correction_hint": PRECISE_DATA_HINT,
                })),
            ));
        }
        Ok(best_target)
    }

    pub(in crate::mcp::server) fn select_direct_precise_navigation_target_for_php_helper(
        &self,
        corpora: &[Arc<RepositorySymbolCorpus>],
        symbol_query: &str,
        helper_kind: NavigationPhpHelperKind,
        resource_budgets: FindReferencesResourceBudgets,
    ) -> Result<Option<DirectPreciseNavigationTarget>, ErrorData> {
        let mut best_rank: Option<(usize, usize, String, usize, usize, String, String)> = None;
        let mut best_target: Option<DirectPreciseNavigationTarget> = None;
        for corpus in corpora {
            let cached_precise_graph =
                self.precise_graph_for_corpus(corpus.as_ref(), resource_budgets)?;
            let graph = cached_precise_graph.graph;
            for (symbol_rank, precise_target) in graph
                .matching_precise_symbols_for_navigation(
                    &corpus.repository_id,
                    symbol_query,
                    symbol_query,
                )
                .into_iter()
                .filter(|precise_symbol| {
                    Self::precise_symbol_matches_php_helper_kind(precise_symbol, helper_kind)
                })
                .enumerate()
            {
                let definition = graph.precise_definition_occurrence_for_symbol(
                    &corpus.repository_id,
                    &precise_target.symbol,
                );
                let candidate_rank = (
                    symbol_rank,
                    usize::from(definition.is_none()),
                    definition
                        .as_ref()
                        .map(|occurrence| occurrence.path.clone())
                        .unwrap_or_default(),
                    definition
                        .as_ref()
                        .map(|occurrence| occurrence.range.start_line)
                        .unwrap_or(usize::MAX),
                    definition
                        .as_ref()
                        .map(|occurrence| occurrence.range.start_column)
                        .unwrap_or(usize::MAX),
                    corpus.repository_id.clone(),
                    precise_target.symbol.clone(),
                );
                let candidate_target = DirectPreciseNavigationTarget {
                    repository_id: corpus.repository_id.clone(),
                    root: corpus.root.clone(),
                    precise_target,
                    coverage_mode: cached_precise_graph.coverage_mode,
                    ingest_stats: cached_precise_graph.ingest_stats.clone(),
                    graph: Arc::clone(&graph),
                    source_files_discovered: corpus.source_paths.len(),
                };
                if best_rank
                    .as_ref()
                    .is_none_or(|current_best| candidate_rank < *current_best)
                {
                    best_rank = Some(candidate_rank);
                    best_target = Some(candidate_target);
                }
            }
        }

        Ok(best_target)
    }

    /// Name-only queries can match locals with the same display name across files.
    pub(in crate::mcp::server) fn symbols_of_direct_precise_target(
        target: &DirectPreciseNavigationTarget,
        symbol_query: &str,
    ) -> Vec<crate::graph::PreciseSymbolRecord> {
        if !crate::graph::is_local_symbol(&target.precise_target.symbol) {
            return vec![target.precise_target.clone()];
        }
        let mut symbols = target.graph.matching_precise_symbols_for_navigation(
            &target.repository_id,
            symbol_query,
            symbol_query,
        );
        symbols.retain(|symbol| {
            crate::graph::is_local_symbol(&symbol.symbol)
                && symbol.display_name == target.precise_target.display_name
        });
        symbols
    }

    pub(in crate::mcp::server) fn direct_precise_definition_matches_for_target(
        target: &DirectPreciseNavigationTarget,
        symbol_fallback: &str,
    ) -> Vec<NavigationLocation> {
        let name = &target.precise_target.display_name;
        let mut matches = Self::symbols_of_direct_precise_target(target, symbol_fallback)
            .iter()
            .flat_map(|symbol| {
                target
                    .graph
                    .precise_definitions_for_symbol(&target.repository_id, &symbol.symbol)
                    .into_iter()
                    .map(move |occurrence| (symbol, occurrence))
            })
            .map(|(symbol, occurrence)| NavigationLocation {
                match_id: None,
                target_ref: None,
                symbol: if name.is_empty() {
                    symbol_fallback.to_owned()
                } else {
                    name.clone()
                },
                repository_id: target.repository_id.clone(),
                path: Self::canonicalize_navigation_path(&target.root, &occurrence.path),
                line: occurrence.range.start_line,
                column: occurrence.range.start_column,
                stable_symbol_id: definition_target_id(occurrence),
                kind: Self::display_symbol_kind(&symbol.kind),
                container: None,
                signature: None,
                precision: Some(Self::precise_match_precision(target.coverage_mode).to_owned()),
                follow_up_structural: Vec::new(),
            })
            .collect::<Vec<_>>();
        Self::sort_navigation_locations(&mut matches);
        matches
    }

    fn precise_relationships_to_symbol_by_kind(
        graph: &SymbolGraph,
        repository_id: &str,
        to_symbol: &str,
        kinds: &[PreciseRelationshipKind],
    ) -> Vec<crate::graph::PreciseRelationshipRecord> {
        graph.precise_relationships_to_symbol_by_kinds(repository_id, to_symbol, kinds)
    }

    pub(in crate::mcp::server) fn sort_navigation_locations(matches: &mut [NavigationLocation]) {
        matches.sort_by(|left, right| {
            left.repository_id
                .cmp(&right.repository_id)
                .then(left.path.cmp(&right.path))
                .then(left.line.cmp(&right.line))
                .then(left.column.cmp(&right.column))
                .then(left.symbol.cmp(&right.symbol))
                .then(left.kind.cmp(&right.kind))
                .then(left.precision.cmp(&right.precision))
        });
    }

    pub(in crate::mcp::server) fn sort_implementation_matches(matches: &mut [ImplementationMatch]) {
        matches.sort_by(|left, right| {
            left.repository_id
                .cmp(&right.repository_id)
                .then(left.path.cmp(&right.path))
                .then(left.line.cmp(&right.line))
                .then(left.column.cmp(&right.column))
                .then(left.symbol.cmp(&right.symbol))
                .then(left.kind.cmp(&right.kind))
                .then(left.relation.cmp(&right.relation))
                .then(left.precision.cmp(&right.precision))
                .then(left.fallback_reason.cmp(&right.fallback_reason))
        });
    }

    pub(in crate::mcp::server) fn precise_implementation_matches_for_symbol(
        graph: &SymbolGraph,
        repository_id: &str,
        root: &Path,
        coverage_mode: PreciseCoverageMode,
        precise_target: &crate::graph::PreciseSymbolRecord,
    ) -> Vec<ImplementationMatch> {
        let precision = Self::precise_match_precision(coverage_mode).to_owned();
        let mut matches = Self::precise_relationships_to_symbol_by_kind(
            graph,
            repository_id,
            &precise_target.symbol,
            &[
                PreciseRelationshipKind::Implementation,
                PreciseRelationshipKind::TypeDefinition,
            ],
        )
        .into_iter()
        .filter_map(|relationship| {
            let implementation_symbol =
                graph.precise_symbol(repository_id, &relationship.from_symbol)?;
            let kind = Self::display_symbol_kind(&implementation_symbol.kind);
            // Variables also have type-definition edges, but only instances represent impls.
            if relationship.kind == PreciseRelationshipKind::TypeDefinition
                && kind.as_deref() != Some(ScipSymbolKind::Instance.name())
            {
                return None;
            }
            let definition = Self::precise_definition_occurrence_for_symbol(
                graph,
                repository_id,
                &relationship.from_symbol,
            )?;
            Some(ImplementationMatch {
                match_id: None,
                target_ref: None,
                stable_symbol_id: None,
                symbol: if implementation_symbol.display_name.is_empty() {
                    implementation_symbol.symbol
                } else {
                    implementation_symbol.display_name
                },
                kind,
                repository_id: repository_id.to_owned(),
                path: Self::canonicalize_navigation_path(root, &definition.path),
                line: definition.range.start_line,
                column: definition.range.start_column,
                relation: Some(relationship.kind.as_str().to_owned()),
                container: None,
                signature: None,
                precision: Some(precision.clone()),
                fallback_reason: None,
                follow_up_structural: Vec::new(),
            })
        })
        .collect::<Vec<_>>();
        Self::sort_implementation_matches(&mut matches);
        matches
    }

    pub(in crate::mcp::server) fn precise_implementation_matches_from_occurrences(
        graph: &SymbolGraph,
        target_corpus: &RepositorySymbolCorpus,
        root: &Path,
        target_symbol_name: &str,
        coverage_mode: PreciseCoverageMode,
        precise_target: &crate::graph::PreciseSymbolRecord,
    ) -> Vec<ImplementationMatch> {
        let precision = Self::precise_match_precision(coverage_mode).to_owned();
        let target_name = if precise_target.display_name.is_empty() {
            target_symbol_name
        } else {
            precise_target.display_name.as_str()
        };

        let repository_id = &target_corpus.repository_id;
        let symbol_named = |name: &str, path: &str| {
            let language = SymbolLanguage::of_names_in(Path::new(path));
            let named = graph.matching_precise_symbols_for_navigation(repository_id, name, name);
            named.into_iter().find(|symbol| {
                graph.language_of_precise_symbol(repository_id, &symbol.symbol) == language
            })
        };
        let mut symbols_of_files = SymbolsOfFiles::new();
        let mut matches = graph
            .precise_references_for_symbol(&target_corpus.repository_id, &precise_target.symbol)
            .into_iter()
            .filter_map(|occurrence| {
                let enclosing_symbol = Self::precise_enclosing_symbol_for_occurrence(
                    target_corpus,
                    root,
                    &occurrence,
                    &mut symbols_of_files,
                )?;
                if enclosing_symbol.kind.as_str() != "impl" {
                    return None;
                }

                let (implemented_trait, implementing_type) =
                    parse_rust_impl_signature(enclosing_symbol.name.as_str())?;
                let (symbol, kind, path, line, column, relation) =
                    if let Some(implemented_trait) = implemented_trait {
                        if implemented_trait.eq_ignore_ascii_case(target_name) {
                            let implementing_symbol =
                                symbol_named(implementing_type, &occurrence.path)?;
                            let definition = Self::precise_definition_occurrence_for_symbol(
                                graph,
                                &target_corpus.repository_id,
                                &implementing_symbol.symbol,
                            )?;
                            (
                                if implementing_symbol.display_name.is_empty() {
                                    implementing_symbol.symbol
                                } else {
                                    implementing_symbol.display_name
                                },
                                Self::display_symbol_kind(&implementing_symbol.kind),
                                Self::canonicalize_navigation_path(root, &definition.path),
                                definition.range.start_line,
                                definition.range.start_column,
                                Some("implementation".to_owned()),
                            )
                        } else if implementing_type.eq_ignore_ascii_case(target_name) {
                            (
                                enclosing_symbol.name.clone(),
                                Self::display_symbol_kind(enclosing_symbol.kind.as_str()),
                                Self::relative_display_path(root, &enclosing_symbol.path),
                                enclosing_symbol.line,
                                enclosing_symbol.span.start_column,
                                Some("type_definition".to_owned()),
                            )
                        } else {
                            return None;
                        }
                    } else if implementing_type.eq_ignore_ascii_case(target_name) {
                        (
                            enclosing_symbol.name.clone(),
                            Self::display_symbol_kind(enclosing_symbol.kind.as_str()),
                            Self::relative_display_path(root, &enclosing_symbol.path),
                            enclosing_symbol.line,
                            enclosing_symbol.span.start_column,
                            Some("type_definition".to_owned()),
                        )
                    } else {
                        return None;
                    };

                let (container, signature) =
                    Self::symbol_context_for_stable_id(target_corpus, enclosing_symbol.stable_id);
                Some(ImplementationMatch {
                    match_id: None,
                    target_ref: None,
                    stable_symbol_id: Some(enclosing_symbol.stable_id.to_string()),
                    symbol,
                    kind,
                    repository_id: target_corpus.repository_id.clone(),
                    path,
                    line,
                    column,
                    relation,
                    container,
                    signature,
                    precision: Some(precision.clone()),
                    fallback_reason: None,
                    follow_up_structural: Vec::new(),
                })
            })
            .collect::<Vec<_>>();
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
}

/// Occurrences arrive in path order. Keep only the current file's call or pattern sites, not its AST.
#[derive(Default)]
pub(in crate::mcp::server) struct CallSources {
    files: OccurrenceSources,
    parsed_path: String,
    callees: BTreeSet<PreciseRange>,
    uncertain_applications: BTreeSet<PreciseRange>,
    anonymous_callbacks: BTreeMap<PreciseRange, AnonymousCallbackLocation>,
    non_call_ends: BTreeSet<(usize, usize)>,
    kotlin_path: String,
    kotlin_locals: Vec<LocalCaller>,
}

struct LocalCaller {
    span: SourceSpan,
    name: String,
    site: crate::graph::PreciseOccurrenceRecord,
    stable_id: StableSymbolId,
    parent: Option<usize>,
}

impl CallSources {
    /// Match local bodies to exact SCIP definitions. A method in an object declared
    /// inside the local function still owns its own calls.
    fn local_caller(
        &mut self,
        graph: &SymbolGraph,
        root: &Path,
        occurrence: &crate::graph::PreciseOccurrenceRecord,
        outline: Option<&SymbolDefinition>,
    ) -> Option<&LocalCaller> {
        if self.kotlin_path != occurrence.path {
            self.kotlin_path.clone_from(&occurrence.path);
            self.kotlin_locals.clear();
            let id = &occurrence.repository_id;
            let path = Path::new(&occurrence.path);
            if !SymbolLanguage::Kotlin.matches_path(path)
                || !graph.is_file_of_own_index(id, &occurrence.path)
                || !graph.has_function_definition(id, &occurrence.path)
            {
                return None;
            }
            let source = self.files.of(root, occurrence)?;
            if source.text.len() > crate::settings::DEFAULT_MAX_FILE_BYTES {
                return None;
            }
            let mut parser =
                crate::languages::parser_for_path(SymbolLanguage::Kotlin, path).ok()?;
            let tree = parser.parse(&source.text)?;
            for node in tree.root_node().descendants() {
                let Some(name) = crate::languages::kotlin_local_function_name(node) else {
                    continue;
                };
                let range = call_name_range(name);
                let at = (range.start_line, range.start_column);
                let mut sites = graph
                    .precise_definitions_in(id, &occurrence.path, at..=at)
                    .filter(|site| site.range == range);
                if let (Some(site), None) = (sites.next(), sites.next())
                    && let Some(function) = graph.precise_symbol(id, &site.symbol)
                    && function.kind == "function"
                {
                    let mut parent = self.kotlin_locals.len().checked_sub(1);
                    while let Some(i) = parent {
                        let previous = &self.kotlin_locals[i];
                        if previous.span.end_byte > node.start_byte() {
                            break;
                        }
                        parent = previous.parent;
                    }
                    self.kotlin_locals.push(LocalCaller {
                        span: crate::indexer::source_span(node),
                        name: function.display_name,
                        stable_id: blake3::hash(site.symbol.as_bytes()).into(),
                        site,
                        parent,
                    });
                }
            }
        }
        // Declarations are in preorder. Skip earlier siblings even in generated files.
        let range = &occurrence.range;
        let end = self.kotlin_locals.partition_point(|local| {
            (local.span.start_line, local.span.start_column)
                <= (range.start_line, range.start_column)
        });
        let mut local = &self.kotlin_locals[end.checked_sub(1)?];
        while !FriggMcpServer::source_span_contains_precise_range(&local.span, range) {
            local = &self.kotlin_locals[local.parent?];
        }
        outline
            .is_none_or(|symbol| symbol.span.start_byte < local.span.start_byte)
            .then_some(local)
    }

    fn enclosing_anonymous_callback(
        &self,
        occurrence: &crate::graph::PreciseOccurrenceRecord,
    ) -> Option<AnonymousCallbackLocation> {
        // Some languages accept calls without parsing, leaving another file's sites cached.
        if self.parsed_path != occurrence.path {
            return None;
        }
        self.anonymous_callbacks.get(&occurrence.range).copied()
    }

    fn calls(
        &mut self,
        graph: &SymbolGraph,
        root: &Path,
        occurrence: &crate::graph::PreciseOccurrenceRecord,
        target: Option<&crate::graph::PreciseSymbolRecord>,
    ) -> bool {
        let path = Path::new(&occurrence.path);
        let language = SymbolLanguage::from_path(path);
        // Go's T(x) is a conversion when T names a type. Variables, parameters and fields
        // can still be callable.
        if language == Some(SymbolLanguage::Go)
            && let Some(target) = target
            && matches!(
                target.kind.as_str(),
                "type_parameter" | "type_alias" | "type" | "class" | "struct" | "interface"
            )
        {
            return false;
        }
        let Some(source) = self.files.of(root, occurrence) else {
            return false;
        };
        let range = &occurrence.range;
        // Overload signatures and property accessors are references to the primary
        // definition. Exclude only the name after `def`, not calls on the same line.
        if language == Some(SymbolLanguage::Python)
            && source
                .line(range.start_line.saturating_sub(1))
                .and_then(|line| line.get(..range.start_column.saturating_sub(1)))
                .and_then(|before| before.split_whitespace().next_back())
                == Some("def")
        {
            return false;
        }
        // Implicit calls use punctuation so the adjacent type or callable value keeps its link.
        let implicit_call = match language {
            Some(SymbolLanguage::Rust) => {
                source.text_at(range) == Some("!")
                    && target.is_some_and(|method| {
                        method.symbol == occurrence.symbol
                            && method.kind == "method"
                            && method.display_name == "write_fmt"
                    })
            }
            Some(SymbolLanguage::Roc) => {
                let written = source.text_at(range);
                matches!(
                    written,
                    Some(
                        "." | "\"" | "${" | "(" | "==" | "!=" | "<" | "<=" | ">" | ">=" | "+" | "-"
                    )
                ) || target.is_some_and(|callee| {
                    // Only a proven legacy application links `f!` to `f`, not `f!`.
                    callee.symbol == occurrence.symbol
                        && written.and_then(|name| name.strip_suffix('!'))
                            == Some(callee.display_name.as_str())
                })
            }
            Some(SymbolLanguage::Kotlin) => target.is_some_and(|method| {
                // The JVM index resolves the overload at the operator itself. A
                // reference to the same method by name (e.g. store::get) isn't a call.
                method.symbol == occurrence.symbol
                    && matches!(
                        method.kind.as_str(),
                        "method" | "function" | "static_method"
                    )
                    && matches!(
                        (source.text_at(range), method.display_name.as_str()),
                        (Some("(" | "{"), "invoke")
                            | (Some("["), "get" | "set")
                            | (Some("in" | "!in"), "contains")
                            | (Some("<" | "<=" | ">" | ">="), "compareTo")
                            | (Some("!"), "not")
                            | (Some("++"), "inc")
                            | (Some("--"), "dec")
                            | (Some("+"), "plus" | "unaryPlus")
                            | (Some("-"), "minus" | "unaryMinus")
                            | (Some("*"), "times")
                            | (Some("/"), "div")
                            | (Some("%"), "rem")
                            | (Some(".."), "rangeTo")
                            | (Some("..<"), "rangeUntil")
                            | (Some("+="), "plusAssign" | "plus")
                            | (Some("-="), "minusAssign" | "minus")
                            | (Some("*="), "timesAssign" | "times")
                            | (Some("/="), "divAssign" | "div")
                            | (Some("%="), "remAssign" | "rem")
                    )
            }),
            Some(SymbolLanguage::Nim) => {
                // With no target we're counting unresolved calls, not adding edges.
                source.text_at(range) == Some("[")
                    && target.is_none_or(|operator| {
                        operator.symbol == occurrence.symbol
                            && matches!(operator.display_name.as_str(), "[]" | "[]=")
                    })
            }
            _ => false,
        };
        if implicit_call && graph.is_file_of_own_index(&occurrence.repository_id, &occurrence.path)
        {
            return true;
        }
        let looks_called = source.calls(range);
        let lua_indirect = source.is_lua
            && !looks_called
            && source.text.len() <= crate::settings::DEFAULT_MAX_FILE_BYTES
            && source
                .line(range.end_line.saturating_sub(1))
                .and_then(|line| line.get(range.end_column.saturating_sub(1)..))
                .is_some_and(|suffix| {
                    let rest = suffix.trim_start();
                    rest.is_empty()
                        || rest.starts_with(')')
                        || rest.starts_with("--")
                        || rest.starts_with("or")
                });
        // Kotlin permits a trailing lambda in place of a parenthesized argument list.
        let kotlin_lambda = language == Some(SymbolLanguage::Kotlin)
            && !looks_called
            && source.text.len() <= crate::settings::DEFAULT_MAX_FILE_BYTES
            && source
                .line(range.end_line.saturating_sub(1))
                .and_then(|line| line.get(range.end_column.saturating_sub(1)..))
                .is_some_and(|suffix| suffix.trim_start().starts_with(['{', '/', '@', '<']));
        // Java `new T()` and Kotlin `T()` also reference the class. Keep only the
        // constructor edge, including for `T<A>()` and `T { ... }` on the AST path.
        // An implicit constructor has only the class reference.
        if (looks_called || kotlin_lambda)
            && matches!(
                language,
                Some(SymbolLanguage::Java | SymbolLanguage::Kotlin)
            )
            && let Some(target) = target
            && target.kind == "class"
            && is_symbol_of_own_index(&target.symbol)
            && graph
                .precise_reference_kinds_at(&occurrence.repository_id, &occurrence.path, *range)
                .any(|kind| kind == "constructor")
        {
            return false;
        }
        // Check the callee in the tree: `[` can index a collection in Go, and
        // `<` can start a comparison instead of type arguments in Goose.
        let instantiation = matches!(language, Some(SymbolLanguage::Go | SymbolLanguage::Goose))
            && !looks_called
            && target.is_some_and(|target| {
                matches!(target.kind.as_str(), "function" | "method")
                    && target.symbol == occurrence.symbol
            })
            && source.text.len() <= crate::settings::DEFAULT_MAX_FILE_BYTES
            && source
                .line(range.end_line.saturating_sub(1))
                .and_then(|line| line.get(range.end_column.saturating_sub(1)..))
                .is_some_and(|suffix| {
                    let open = if language == Some(SymbolLanguage::Go) {
                        '['
                    } else {
                        '<'
                    };
                    suffix.trim_start().starts_with([open, '/'])
                });
        // Nim's `x.T` converts like `T(x)`. A qualified type or routine still needs
        // a value receiver or explicit arguments; a field read is never a call.
        let nim_callee_candidate = language == Some(SymbolLanguage::Nim)
            && target.is_some_and(|target| {
                target.symbol == occurrence.symbol
                    && matches!(
                        target.kind.as_str(),
                        "function"
                            | "method"
                            | "macro"
                            | "type_alias"
                            | "enum"
                            | "struct"
                            | "class"
                            | "type_parameter"
                    )
            })
            && !looks_called
            && graph.is_file_of_own_index(&occurrence.repository_id, &occurrence.path);
        // A legacy application has no opening punctuation. The syntax tree also
        // distinguishes a builder from `x <-1` and `(f)(x)` from `g(f)(x)`.
        let roc_indirect = language == Some(SymbolLanguage::Roc)
            && source.text.len() <= crate::settings::DEFAULT_MAX_FILE_BYTES
            && source
                .line(range.end_line.saturating_sub(1))
                .and_then(|line| line.get(range.end_column.saturating_sub(1)..))
                .is_some_and(|suffix| {
                    suffix.starts_with("<-")
                        || suffix.is_empty()
                        || suffix.starts_with([' ', '\t', '#', '\\', ')', ',', ']', '}', '|'])
                });
        // `Variant(x)` can construct, destructure or apply a Roc type.
        let possible_constructor = matches!(
            language,
            Some(
                SymbolLanguage::Rust
                    | SymbolLanguage::Rattle
                    | SymbolLanguage::Roc
                    | SymbolLanguage::Blood
            )
        ) && looks_called
            && source.text.len() <= crate::settings::DEFAULT_MAX_FILE_BYTES
            && target.is_none_or(|target| {
                matches!(
                    target.kind.as_str(),
                    "struct" | "enum_member" | "constructor" | "unknown"
                ) || (language == Some(SymbolLanguage::Roc)
                    && matches!(target.kind.as_str(), "enum" | "type_alias"))
            });
        if let Some(language) = language
            && (language == SymbolLanguage::TypeScript
                || kotlin_lambda
                || lua_indirect
                || instantiation
                || nim_callee_candidate
                || roc_indirect
                || possible_constructor)
        {
            if self.parsed_path != occurrence.path {
                self.parsed_path.clone_from(&occurrence.path);
                self.callees.clear();
                self.uncertain_applications.clear();
                self.anonymous_callbacks.clear();
                self.non_call_ends.clear();
                if let Ok(mut parser) = crate::languages::parser_for_path(language, path)
                    && let Some(tree) = parser.parse(&source.text)
                {
                    // Call classification must see the same application heads as the resolver.
                    let legacy = language == SymbolLanguage::Roc
                        && crate::languages::legacy_roc_header(tree.root_node(), &source.text);
                    let recovered = if legacy {
                        frigg_scip_roc::recover_legacy_tree(&tree, &source.text)
                    } else {
                        None
                    };
                    let root = recovered.as_ref().unwrap_or(&tree).root_node();
                    let nodes = root.descendants();
                    if language == SymbolLanguage::Blood {
                        // Blood parses destructuring as calls. In preorder, the pattern
                        // ends before the arm guard, result or binding initializer.
                        let mut pattern_end = 0;
                        for node in nodes {
                            if node.field_name() == Some("pattern") {
                                pattern_end = node.end_byte();
                            } else if node.kind() == "is"
                                && let Some(test) =
                                    node.parent().filter(|n| n.kind() == "binary_expr")
                            {
                                pattern_end = test.end_byte();
                            }
                            if node.start_byte() < pattern_end
                                && matches!(node.kind(), "call_expr" | "generic_call_expr")
                                && let Some(name) = node.child_by_field_name("function")
                            {
                                let end = name.end_position();
                                self.non_call_ends.insert((end.row + 1, end.column + 1));
                            }
                        }
                    } else if possible_constructor || roc_indirect {
                        // Both checks share parsed_path, regardless of which site comes first.
                        if legacy {
                            collect_legacy_roc_calls(
                                root,
                                &source.text,
                                &mut self.callees,
                                &mut self.uncertain_applications,
                                &mut self.non_call_ends,
                            );
                            for span in frigg_scip_roc::legacy_local_calls(root, &source.text) {
                                let line = source.line_starts.partition_point(|&s| s <= span.start);
                                let base = source.line_starts[line - 1];
                                self.callees.insert(PreciseRange {
                                    start_line: line,
                                    start_column: span.start - base + 1,
                                    end_line: line,
                                    end_column: span.end - base + 1,
                                });
                            }
                        }
                        // Only whole-file retries masked tuple backpass bindings.
                        if recovered.is_some() && tree.root_node().is_error() {
                            for (colon, span) in
                                frigg_scip_roc::legacy_record_callees(root, &source.text)
                            {
                                self.callees.insert(roc_callee_range(colon, span));
                            }
                        }
                        for node in nodes {
                            if let Some(end) = non_call_name_end(node) {
                                self.non_call_ends.insert(end);
                            } else if language == SymbolLanguage::Roc {
                                if node.kind() == "bin_op_expr" {
                                    self.callees.extend(
                                        frigg_scip_roc::legacy_pipe_callees(node, &source.text)
                                            .map(call_name_range),
                                    );
                                } else if let Some(name) = roc_indirect_callee(node) {
                                    self.callees.insert(call_name_range(name));
                                }
                            }
                        }
                    } else if lua_indirect {
                        collect_lua_callees(nodes, &mut self.callees);
                    } else if kotlin_lambda {
                        self.callees.extend(nodes.filter_map(|call| {
                            if call.kind() != "call_expression" {
                                return None;
                            }
                            let callee = call.named_children().next()?;
                            let name = match callee.kind() {
                                "simple_identifier" => callee,
                                "navigation_expression" => {
                                    callee.named_children().last()?.named_children().last()?
                                }
                                _ => return None,
                            };
                            Some(call_name_range(name))
                        }));
                    } else if instantiation && language == SymbolLanguage::Goose {
                        self.callees.extend(nodes.filter_map(|call| {
                            if call.kind() != "call_expression" {
                                return None;
                            }
                            call.child_by_field_name("type_arguments")?;
                            let function = call.child_by_field_name("function")?;
                            let name = match function.kind() {
                                "identifier" => function,
                                "scoped_identifier" => function.child_by_field_name("name")?,
                                "field_expression" => function.child_by_field_name("field")?,
                                _ => return None,
                            };
                            Some(call_name_range(name))
                        }));
                    } else if instantiation {
                        self.callees
                            .extend(nodes.filter_map(go_instantiated_callee));
                    } else if nim_callee_candidate {
                        self.callees.extend(nodes.filter_map(|node| {
                            nim_callee(
                                node,
                                &source.text,
                                graph,
                                &occurrence.repository_id,
                                &occurrence.path,
                            )
                        }));
                    } else {
                        collect_typescript_calls(
                            nodes,
                            &source.text,
                            &mut self.callees,
                            &mut self.anonymous_callbacks,
                        );
                    }
                }
            }
            // The ordinary suffix check accepts spaces before parentheses. In
            // `pass f (arg)` those parentheses need not belong to `f`.
            if possible_constructor || roc_indirect && looks_called {
                return !self
                    .non_call_ends
                    .contains(&(range.end_line, range.end_column))
                    && (possible_constructor || !self.uncertain_applications.contains(range));
            }
            return self.callees.contains(range);
        }
        // Another mention on the same line may be a call even when this one isn't.
        // Keep the legacy name lookup only for external indexes without a usable word range.
        if let Some(target) = target
            && !source.is_lua
            && !crate::graph::is_local_symbol(&target.symbol)
            && !is_symbol_of_own_index(&target.symbol)
            && source.word_at(range).is_none()
        {
            let name = FriggMcpServer::precise_symbol_label(target);
            return source
                .line_calls(range.start_line.saturating_sub(1), &name)
                .unwrap_or(looks_called);
        }
        looks_called
    }
}

/// In `(condition and f or g)(x)` both `f` and `g` can be called. The left operand
/// of `and` only becomes the result when it is false or nil, neither callable.
fn collect_lua_callees<'a>(
    nodes: impl Iterator<Item = frigg_syntax::Node<'a>>,
    callees: &mut BTreeSet<PreciseRange>,
) {
    let mut stack = Vec::new();
    for call in nodes.filter(|node| node.kind() == "function_call") {
        let Some(name) = call.child_by_field_name("name") else {
            continue;
        };
        if name.kind() != "parenthesized_expression" || name.has_error() {
            continue;
        }
        stack.push(name);
        while let Some(expr) = stack.pop() {
            match expr.kind() {
                "parenthesized_expression" => {
                    stack.extend(expr.named_children().find(|node| !node.is_extra()));
                }
                "binary_expression" => {
                    let op = expr.child_by_field_name("operator").map(|op| op.kind());
                    if op == Some("or") {
                        stack.extend(expr.child_by_field_name("left"));
                    }
                    if matches!(op, Some("or" | "and")) {
                        stack.extend(expr.child_by_field_name("right"));
                    }
                }
                "dot_index_expression" => stack.extend(expr.child_by_field_name("field")),
                "identifier" => {
                    callees.insert(call_name_range(expr));
                }
                _ => {}
            }
        }
    }
}

/// Only suggest a generator for a direct import in or just below a project package.
fn kotlin_generated_input(
    corpus: &RepositorySymbolCorpus,
    path: &str,
    source: &str,
    offset: usize,
    receiver: &str,
    name: &str,
) -> Option<GradleInput> {
    let class = if name.starts_with("Generated") {
        name
    } else {
        receiver
    };
    if !class
        .strip_prefix("Generated")?
        .starts_with(|c: char| c.is_ascii_uppercase())
        || class.contains('.')
        || source.len() > crate::settings::DEFAULT_MAX_FILE_BYTES
    {
        return None;
    }
    let input = if class == name {
        GradleInput::GeneratedClass
    } else if name.starts_with(|c: char| c.is_ascii_uppercase())
        && name
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
    {
        GradleInput::GeneratedKey
    } else {
        return None;
    };
    let local = |package: &str| {
        corpus.symbols_by_name().named(package).any(|i| {
            let item = &corpus.symbols[i];
            item.language == SymbolLanguage::Kotlin && item.kind == SymbolKind::Module
        })
    };
    let mut parser =
        crate::languages::parser_for_path(SymbolLanguage::Kotlin, Path::new(path)).ok()?;
    let tree = parser.parse(source)?;
    let mut package = None;
    for node in tree
        .root_node()
        .descendants()
        .take_while(|n| n.start_byte() <= offset)
    {
        if node.kind() == "import_header" {
            let mut parts = node.named_children();
            let import = &source[parts.next()?.byte_range()];
            if let Some((prefix, imported)) = import.rsplit_once('.')
                && imported == class
            {
                if parts.next().is_some() || package.is_some() {
                    return None;
                }
                package = Some(prefix);
            }
        } else if matches!(node.kind(), "simple_identifier" | "type_identifier")
            && node.byte_range().contains(&offset)
            && &source[node.byte_range()] == name
        {
            let package = package?;
            if class == name && !receiver.is_empty() && receiver != package {
                return None;
            }
            return (local(package)
                || package
                    .rsplit_once('.')
                    .is_some_and(|(parent, _)| local(parent)))
            .then_some(input);
        }
    }
    None
}

/// An imported type alone says nothing about `binding` in another class. For inherited
/// receivers require the binding to be the enclosing superclass's sole type argument.
fn kotlin_view_binding<'s>(
    root: frigg_syntax::Node<'_>,
    source: &'s str,
    offset: usize,
    name: &str,
    namespace: &str,
    field_definition: impl FnOnce(PreciseRange) -> Option<PreciseRange>,
) -> Option<&'s str> {
    if root.has_error() {
        return None;
    }
    let text = |n: frigg_syntax::Node<'_>| &source[n.byte_range()];
    let site = root.descendants().find(|n| {
        matches!(n.kind(), "simple_identifier" | "type_identifier")
            && n.byte_range().contains(&offset)
            && text(*n) == name
    })?;
    let parent = site.parent()?;
    let mut field_type = None;
    let class = match parent.kind() {
        "identifier"
            if parent.parent()?.kind() == "import_header"
                && parent.named_children().last()? == site =>
        {
            text(site)
        }
        "user_type" if text(parent) == name => text(site),
        "navigation_expression"
            if parent.parent()?.kind() == "call_expression"
                && parent.named_children().next()? == site
                && matches!(text(parent.named_children().last()?), ".inflate" | ".bind") =>
        {
            text(site)
        }
        "navigation_suffix" if name.starts_with(|c: char| c.is_ascii_lowercase()) => {
            let access = parent.parent()?;
            // Assignment chains are flat, reads are nested. Check the entire prefix in both.
            let receiver = &source[access.start_byte()..parent.start_byte()];
            if access.parent()?.kind() == "call_expression" {
                return None;
            }
            if receiver.ends_with(".binding") {
                let binding = access.descendants().find(|n| {
                    n.kind() == "simple_identifier"
                        && n.end_byte() == parent.start_byte()
                        && text(*n) == "binding"
                })?;
                let range = field_definition(call_name_range(binding))?;
                let field = root
                    .descendants()
                    .find(|n| {
                        n.kind() == "simple_identifier"
                            && text(*n) == "binding"
                            && call_name_range(*n) == range
                    })?
                    .parent()?;
                match field.kind() {
                    "class_parameter"
                        if field
                            .named_children()
                            .any(|n| n.kind() == "binding_pattern_kind") => {}
                    "variable_declaration"
                        if field.parent()?.kind() == "property_declaration"
                            && field.parent()?.parent()?.kind() == "class_body" => {}
                    _ => return None,
                }
                let ty = field.named_children().find(|n| n.kind() == "user_type")?;
                field_type = Some(ty.start_byte());
                text(ty)
            } else if matches!(receiver, "binding" | "binding!!") {
                let owner = std::iter::successors(Some(access), |n| n.parent())
                    .find(|n| n.kind() == "class_body")?
                    .parent()?;
                if owner.kind() != "class_declaration" {
                    return None;
                }
                let base = owner
                    .named_children()
                    .find(|n| n.kind() == "delegation_specifier")?
                    .named_children()
                    .find(|n| n.kind() == "constructor_invocation")?
                    .named_children()
                    .find(|n| n.kind() == "user_type")?;
                text(base)
                    .split_once('<')?
                    .1
                    .strip_suffix('>')?
                    .trim_end_matches('?')
            } else {
                return None;
            }
        }
        _ => return None,
    };
    // A local `binding` can shadow an inherited receiver, but not `holder.binding`.
    let inherited = name != class && field_type.is_none();
    let type_site = field_type.unwrap_or(offset);
    let expected = format!("{namespace}.databinding.{class}");
    let mut imported = false;
    for node in root.descendants() {
        if node.kind() == "import_header" {
            let mut parts = node.named_children();
            let path = text(parts.next()?);
            let imported_name = path.rsplit('.').next()?;
            if inherited && imported_name == "binding" {
                return None;
            }
            if imported_name == class {
                if imported || path != expected || parts.next().is_some() {
                    return None;
                }
                imported = true;
            }
        }
        if !matches!(node.kind(), "simple_identifier" | "type_identifier") {
            continue;
        }
        let ident = text(node).trim_matches('`');
        if ident != class && (!inherited || ident != "binding") {
            continue;
        }
        // A local, parameter, import alias or member can hide either the class or the receiver.
        let declaration = node.parent()?;
        let kind = declaration.kind();
        if (kind.ends_with("_declaration")
            || kind.ends_with("parameter")
            || matches!(kind, "type_alias" | "import_alias" | "catch_block"))
            && std::iter::successors(declaration.parent(), |n| n.parent())
                .find(|n| {
                    matches!(
                        n.kind(),
                        "function_declaration"
                            | "lambda_literal"
                            | "statements"
                            | "class_body"
                            | "class_declaration"
                    )
                })
                .is_none_or(|scope| scope.byte_range().contains(&type_site))
        {
            return None;
        }
    }
    imported.then_some(class)
}

/// Inspect literal attributes on start tags, not commented views or references in other values.
fn layout_has_binding(mut xml: &str, id: Option<&str>) -> bool {
    use std::sync::LazyLock;

    static ATTRIBUTE: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r#"([\w:.-]+)\s*=\s*(?:"([^"]*)"|'([^']*)')"#).expect("XML attribute")
    });
    let mut found = false;
    while let Some((_, tag)) = xml.split_once('<') {
        if let Some(comment) = tag.strip_prefix("!--") {
            let Some((_, rest)) = comment.split_once("-->") else {
                return false;
            };
            xml = rest;
            continue;
        }
        let Some((tag, rest)) = tag.split_once('>') else {
            return false;
        };
        xml = rest;
        if tag.starts_with('/') || tag.starts_with("?xml ") {
            continue;
        }
        if !tag.starts_with(|c: char| c.is_ascii_alphabetic()) || tag.contains('<') {
            return false;
        }
        found |= id.is_none();
        for attr in ATTRIBUTE.captures_iter(tag) {
            let (_, [key, value]) = attr.extract();
            if key == "tools:viewBindingIgnore" && value == "true" {
                return false;
            }
            if key == "android:id"
                && let Some(id) = id
            {
                found |= value
                    .strip_prefix("@+id/")
                    .or_else(|| value.strip_prefix("@id/"))
                    == Some(id);
            }
        }
    }
    found
}

/// Inspect only the selected overload. Overrides of Kotlin's standard delegates
/// inherit `operator`, but a same-named ordinary method is not a delegate.
fn kotlin_delegate_owner<'s>(
    root: frigg_syntax::Node<'_>,
    source: &'s str,
    range: PreciseRange,
    name: &str,
) -> Option<&'s str> {
    let text = |node: frigg_syntax::Node<'_>| &source[node.byte_range()];
    let ident = root.descendants().find(|node| {
        node.kind() == "simple_identifier" && text(*node) == name && call_name_range(*node) == range
    })?;
    let method = ident
        .parent()
        .filter(|node| node.kind() == "function_declaration")?;
    let child = |kind| method.named_children().find(|node| node.kind() == kind);
    let modifiers = child("modifiers")?;
    let has = |word| modifiers.named_children().any(|node| text(node) == word);
    let params = child("function_value_parameters")?;
    let mut params = params
        .named_children()
        .filter(|node| node.kind() == "parameter");
    let property = params.nth(1)?;
    if params.count() != usize::from(name == "setValue") {
        return None;
    }
    let type_name = |node: frigg_syntax::Node<'_>| {
        node.named_children()
            .find(|part| part.kind() == "user_type")?
            .named_children()
            .filter(|part| part.kind() == "type_identifier")
            .last()
            .map(text)
    };
    if let Some(receiver) = method.child_by_field_name("receiver") {
        return has("operator").then(|| type_name(receiver)).flatten();
    }
    let class = method
        .parent()
        .filter(|node| node.kind() == "class_body")?
        .parent()?;
    if !has("operator") {
        let inherits = class.named_children().any(|node| {
            node.kind() == "delegation_specifier"
                && matches!(
                    (name, type_name(node)),
                    ("getValue" | "setValue", Some("ReadWriteProperty"))
                        | ("getValue", Some("ReadOnlyProperty"))
                        | ("provideDelegate", Some("PropertyDelegateProvider"))
                )
        });
        if !has("override") || !inherits || type_name(property) != Some("KProperty") {
            return None;
        }
    }
    class
        .named_children()
        .find(|node| node.kind() == "type_identifier")
        .map(text)
}

/// The parser retained only a delimiter on the same line as the recovered name.
fn roc_callee_range(anchor: frigg_syntax::Node<'_>, span: std::ops::Range<usize>) -> PreciseRange {
    let mut range = call_name_range(anchor);
    range.start_column = range.start_column + span.start - anchor.start_byte();
    range.end_column = range.start_column + span.len();
    range
}

/// Recovery splits `pattern -> Pages.render { post, }` just before the argument.
/// Require an expression head: in `pass Pages.render data` the same adjacency
/// does not establish that `render` is called. An arrow alone supplies no argument.
fn collect_legacy_roc_calls(
    root: frigg_syntax::Node<'_>,
    source: &str,
    callees: &mut BTreeSet<PreciseRange>,
    uncertain: &mut BTreeSet<PreciseRange>,
    non_call_ends: &mut BTreeSet<(usize, usize)>,
) {
    let record_argument = |node: frigg_syntax::Node<'_>| {
        node.kind() == "record_expr"
            && source[node.byte_range()].starts_with('{')
            && source[node.byte_range()].ends_with('}')
    };
    // Bound reparsing across nested, overlapping conditional arms to one file pass.
    let mut remaining = source.len() + root.descendants().len();
    // A broken record update flattens the next functions into a block. Within
    // that block, `when f x`, `-> f { ... }` and `(f x y)` still have a head.
    for block in root.descendants().filter(|node| {
        matches!(
            node.kind(),
            "match_branch" | "bin_op_expr" | "variable_expr" | "record_expr" | "interpolation_char"
        ) || matches!(
            node.kind(),
            "body_expression" | "match_expr" | "if_expr" | "operator_as_function_expr"
        ) && node.has_error()
            || node.is_error()
                && node
                    .parent()
                    .is_some_and(|p| p.kind() == "parenthesized_expr")
    }) {
        if block.kind() == "interpolation_char" {
            // Legacy `$(f x y)` has one expression per term. Only the head is
            // applied, even when `x` precedes parentheses in `$(f x (y))`.
            let mut terms = block.named_children().filter(|n| !n.is_extra()).peekable();
            if !block.has_error()
                && source[block.byte_range()].starts_with("$(")
                && let Some(head) = terms.next()
                && head.kind() == "variable_expr"
                && terms
                    .peek()
                    .is_some_and(|arg| head.end_byte() < arg.start_byte())
                && let Some(name) = head.named_children().find(|n| n.kind() == "identifier")
            {
                callees.insert(call_name_range(name));
                for arg in terms.filter(|n| n.kind() == "variable_expr") {
                    let end = arg.end_position();
                    non_call_ends.insert((end.row + 1, end.column + 1));
                }
            }
            continue;
        }
        if block.kind() == "record_expr" {
            if block.has_error() {
                callees.extend(
                    frigg_scip_roc::legacy_field_callees(block, source).map(call_name_range),
                );
            } else if let Some(head) = frigg_scip_roc::legacy_record_argument(block, source) {
                callees.insert(roc_callee_range(block, head));
            }
            continue;
        }
        if block.kind() == "operator_as_function_expr" {
            if let Some(names) = frigg_scip_roc::legacy_list_callees(block, None, source) {
                callees.extend(names.into_iter().map(call_name_range));
            }
            continue;
        }
        if block.kind() == "if_expr" {
            let mut spend = |n| {
                let available = remaining >= n;
                remaining = remaining.saturating_sub(n);
                available
            };
            if let Some((open, span)) =
                frigg_scip_roc::legacy_nested_callee(source, block, &mut spend)
            {
                callees.insert(roc_callee_range(open, span));
            } else if let Some((error, args)) =
                frigg_scip_roc::legacy_tuple_arguments(source, block, spend)
            {
                let start = error.start_position();
                let base = error.start_byte() - start.column;
                non_call_ends.extend(
                    args.into_iter()
                        .map(|(_, end)| (start.row + 1, end as usize - base + 1)),
                );
            }
            continue;
        }
        if block.kind() == "variable_expr" {
            if let Some(name) = frigg_scip_roc::legacy_grouped_callee(block, source) {
                callees.insert(call_name_range(name));
                continue;
            }
            let start = block.start_byte();
            let prefix = &source[start - block.start_position().column..start];
            // Recovery can leave just the callee in an arm or guard, with its
            // argument in a sibling error or in the slot for `then`.
            let backpass = crate::languages::legacy_roc_backpass(prefix);
            let branch = prefix.trim_end().ends_with("->")
                && block
                    .parent()
                    .and_then(|body| body.parent())
                    .is_some_and(|arm| {
                        arm.kind() == "match_branch"
                            && arm
                                .child_by_field_name("expr")
                                .is_some_and(|expr| expr.byte_range() == block.byte_range())
                    });
            // Recovery can split at `f` in `pattern if condition -> f x`
            // or `if g y == f x then`, leaving the argument outside the node.
            let guarded = block.parent().is_some_and(|expr| {
                if expr.kind() != "bin_op_expr"
                    || expr.has_error()
                    || expr.end_byte() != block.end_byte()
                {
                    return false;
                }
                let before = source[expr.start_byte()..start].trim_end();
                match expr.field_name() {
                    Some("guard") => before.ends_with("->"),
                    Some("then") => before.ends_with("==") || before.ends_with("!="),
                    _ => false,
                }
            });
            let conditional = block.field_name() == Some("guard")
                && block.parent().is_some_and(|node| node.kind() == "if_expr")
                || prefix.trim().is_empty()
                    && block
                        .parent()
                        .is_some_and(|node| matches!(node.kind(), "then" | "else"));
            // The first local can be split at `=` even when its pattern is a single name.
            let initializer = prefix.trim_end().strip_suffix('=').is_some_and(|left| {
                let pattern = left.trim();
                pattern.starts_with('(') && pattern.ends_with(')')
                    || left.starts_with([' ', '\t'])
                        && pattern.starts_with(char::is_lowercase)
                        && pattern
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
            });
            if !(backpass || branch || guarded || conditional || initializer) || block.has_error() {
                continue;
            }
            let Some(name) = block.named_children().find(|n| n.kind() == "identifier") else {
                continue;
            };
            let tail = &source[block.end_byte()..];
            let arg = tail.trim_start_matches([' ', '\t']);
            if tail.len() > arg.len()
                && (arg.starts_with(char::is_alphanumeric)
                    || arg.starts_with(['"', '(', '{', '[', '\\', '@']))
                && !matches!(
                    arg.split_whitespace().next(),
                    Some("is" | "then" | "else" | "and" | "or")
                )
            {
                callees.insert(call_name_range(name));
            } else if backpass {
                uncertain.insert(call_name_range(name));
            }
            continue;
        }
        if block.kind() == "match_branch" {
            if let Some(name) = frigg_scip_roc::legacy_branch_callee(block, source)
                .or_else(|| frigg_scip_roc::legacy_callback_callee(block, source))
            {
                callees.insert(call_name_range(name));
            }
            continue;
        }
        if block.is_error()
            && let Some(name) = frigg_scip_roc::legacy_parenthesized_callee(block, source)
        {
            callees.insert(call_name_range(name));
            continue;
        }
        if block.kind() == "bin_op_expr" {
            if !block.has_error() {
                continue;
            }
            if let Some(name) = frigg_scip_roc::legacy_callback_callee(block, source) {
                callees.insert(call_name_range(name));
            }
        }
        let mut parts = block.named_children().peekable();
        // `when Mod.f x is` and `v = Mod.f x (\y -> ...)` can leave the
        // arguments in one error node. Only the expression head is a callee.
        if matches!(block.kind(), "match_expr" | "bin_op_expr") {
            parts.next_if(|node| node.kind() == "match");
            let (Some(value), Some(args)) = (parts.next(), parts.next()) else {
                continue;
            };
            if value.kind() != "variable_expr"
                || value.has_error()
                || !value.named_children().any(|n| n.kind() == "module")
            {
                continue;
            }
            let Some(name) = value.named_children().find(|n| n.kind() == "identifier") else {
                continue;
            };
            // In `content: Pages.render { ... }` recovery inserts a missing
            // operator between the field's value and its record argument.
            let argument = if args.kind() == "operator"
                && args.byte_range().is_empty()
                && let Some(record) = parts.next().filter(|node| record_argument(*node))
                && block.parent().is_some_and(|body| {
                    body.kind() == "expr_body"
                        && body.start_byte() == value.start_byte()
                        && body
                            .parent()
                            .is_some_and(|field| field.kind() == "record_field_expr")
                }) {
                record
            } else if args.is_error()
                && let Some(first) = source[args.byte_range()].split_whitespace().next()
                && first.starts_with(char::is_lowercase)
                && !matches!(first, "is" | "then" | "else")
                && first
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_')
                && match block.kind() {
                    "match_expr" => source[block.start_byte()..value.start_byte()].trim() == "when",
                    _ => {
                        block
                            .parent()
                            .is_some_and(|body| body.kind() == "expr_body")
                            && source[..value.start_byte()].split_whitespace().next_back()
                                == Some("=")
                    }
                }
            {
                args
            } else {
                continue;
            };
            if value.end_byte() < argument.start_byte()
                && source[value.end_byte()..argument.start_byte()]
                    .bytes()
                    .all(|b| matches!(b, b' ' | b'\t'))
            {
                callees.insert(call_name_range(name));
            }
            continue;
        }
        let mut previous = None;
        while let Some(part) = parts.next() {
            let preceding = previous.replace(part);
            // In `Err e -> next = Queue.add q x` the arrow can take `next`,
            // leaving a lone `=`. Later bindings keep their initializer but
            // still leave the arguments as siblings of the declaration.
            let initializer = if part.kind() == "value_declaration" && !part.has_error() {
                part.child_by_field_name("body")
                    .and_then(|body| body.named_children().next())
            } else if part.is_error() && &source[part.byte_range()] == "=" {
                parts.next_if(|rhs| rhs.kind() == "variable_expr")
            } else {
                None
            };
            let expr = initializer.unwrap_or(part);
            let value = if expr.kind() == "bin_op_expr" {
                let Some(last) = expr.named_children().last() else {
                    continue;
                };
                last
            } else {
                expr
            };
            if value.kind() != "variable_expr" || value.has_error() {
                continue;
            }
            let qualified = value.named_children().any(|n| n.kind() == "module");
            if initializer.is_some() && !qualified {
                continue;
            }
            let Some(name) = value.named_children().find(|n| n.kind() == "identifier") else {
                continue;
            };
            let before = source[..value.start_byte()].trim_end();
            // A pipe already supplies the first argument.
            if qualified
                && expr.kind() == "bin_op_expr"
                && !expr.has_error()
                && before.ends_with("|>")
            {
                callees.insert(call_name_range(name));
                continue;
            }
            let argument = if block.is_error() && before.ends_with('(') {
                // In `(f x y)` the error can span `f x` with only `f` as a child.
                let tail = &source[value.end_byte()..block.end_byte()];
                let arg = tail.trim_start_matches([' ', '\t']);
                if tail.len() == arg.len()
                    || !arg.starts_with(char::is_lowercase)
                    || !arg.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                {
                    continue;
                }
                arg
            } else {
                let Some(arg) = parts.peek() else { continue };
                let gap = &source[value.end_byte()..arg.start_byte()];
                // A flattened block can end in `f x y` after a local binding.
                // Its argument siblings cannot start another application.
                let result = block.kind() == "body_expression"
                    && part == value
                    && value.start_position().column > 0
                    && preceding.is_some_and(|binding| {
                        binding.kind() == "value_declaration"
                            && binding.start_position().column == value.start_position().column
                            && binding.end_position().row < value.start_position().row
                            && source[binding.end_byte()..value.start_byte()]
                                .trim()
                                .is_empty()
                    });
                if gap.is_empty()
                    || !gap.bytes().all(|b| matches!(b, b' ' | b'\t'))
                    || !matches!(arg.kind(), "variable_expr" | "body_expression")
                    || !(initializer == Some(value)
                        || result
                        || before.ends_with("->")
                        || before.split_whitespace().next_back() == Some("when"))
                {
                    continue;
                }
                &source[arg.byte_range()]
            };
            if !matches!(argument, "is" | "then" | "else") {
                callees.insert(call_name_range(name));
            }
        }
    }
    callees.extend(frigg_scip_roc::legacy_predicate_callees(root, source).map(call_name_range));
    let mut parts = root
        .named_children()
        .skip_while(|part| part.kind() != "value_declaration")
        .peekable();
    while let Some(part) = parts.next() {
        let body = part.child_by_field_name("body").unwrap_or(part);
        if body.kind() != "expr_body" {
            continue;
        }
        let Some(mut value) = body.named_children().next() else {
            continue;
        };
        if value.kind() == "bin_op_expr" {
            let Some(last) = value.named_children().last() else {
                continue;
            };
            value = last;
        }
        if value.kind() != "variable_expr" || value.has_error() {
            continue;
        }
        let Some(name) = value.named_children().find(|n| n.kind() == "identifier") else {
            continue;
        };
        let before = source[..value.start_byte()].trim_end();
        if before.ends_with("|>") {
            callees.insert(call_name_range(name));
            continue;
        }
        if let Some(&arg) = parts.peek()
            && arg.has_error()
            && source[arg.byte_range()].starts_with('[')
            && let Some(names) = frigg_scip_roc::legacy_list_callees(arg, Some(part), source)
        {
            callees.extend(names.into_iter().map(call_name_range));
            continue;
        }
        let Some(arg) = parts.peek().filter(|arg| arg.kind() == "expr_body") else {
            continue;
        };
        let space = &source[value.end_byte()..arg.start_byte()];
        if space.is_empty()
            || !space.trim().is_empty()
            || matches!(
                &source[value.byte_range()],
                "when" | "if" | "is" | "then" | "else"
            )
            || matches!(&source[arg.byte_range()], "is" | "then" | "else")
        {
            continue;
        }
        // In `finish (build x y)`, the recovered inner call also proves that
        // the expression at the start of the line has an argument. After
        // `then`, a closed group suffices even if its inner call was lost.
        let head = arg.named_children().next();
        let nested = head.is_some_and(|node| {
            node.kind() == "parenthesized_expr"
                && (node.named_children().next().is_some_and(|error| {
                    frigg_scip_roc::legacy_parenthesized_callee(error, source).is_some()
                }) || before.split_whitespace().next_back() == Some("then")
                    && node.start_position().row == node.end_position().row
                    && source[node.byte_range()].ends_with(')'))
        });
        if space.contains('\n') {
            // In `result = parse` the argument must be indented relative to
            // the binding, not the position of `parse` after the equals sign.
            let line =
                &source[value.start_byte() - value.start_position().column..value.start_byte()];
            let prefix = line.trim_start_matches([' ', '\t']);
            let binding = prefix.trim_end().strip_suffix('=').map(str::trim_end);
            if binding.is_some_and(|name| {
                name.starts_with(char::is_lowercase)
                    && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            }) && arg.start_position().column > line.len() - prefix.len()
                && arg.start_position().row == value.end_position().row + 1
                && !arg.has_error()
                && head.is_some_and(|node| {
                    node.kind() == "const" && node.byte_range() == arg.byte_range()
                })
            {
                callees.insert(call_name_range(name));
            } else if arg.start_position().column > value.start_position().column {
                uncertain.insert(call_name_range(name));
            }
        } else if (!arg.has_error()
            || nested
            || head.is_some_and(|head| {
                record_argument(head)
                    || head.kind() == "bin_op_expr"
                        && head.named_children().next().is_some_and(record_argument)
            }))
            && (before.ends_with("->")
                || part.kind() == "value_declaration" && value.parent() == Some(body)
                // The last expression of a legacy lambda can become two file
                // siblings. Only the line head in `f x`, never `f` in `pass f x`.
                || part == body
                    && body.byte_range() == value.byte_range()
                    && value.start_position().column > 0
                    && source[value.start_byte() - value.start_position().column..value.start_byte()]
                        .trim().is_empty()
                    && (nested || head.is_some_and(|node| {
                        // In `f x` followed by `|> g`, the parser can put `x`
                        // in the pipeline and leave `f` in its own expression.
                        let mut parts = node.named_children();
                        node.kind() == "variable_expr"
                            || node.kind() == "bin_op_expr"
                                && parts.next().is_some_and(|arg| arg.kind() == "variable_expr")
                                && parts.next().is_some_and(|op| &source[op.byte_range()] == "|>")
                    })))
        {
            callees.insert(call_name_range(name));
        } else {
            uncertain.insert(call_name_range(name));
        }
    }
}

fn roc_indirect_callee(node: frigg_syntax::Node<'_>) -> Option<frigg_syntax::Node<'_>> {
    let mut callee = match node.kind() {
        "record_expr" => node.child_by_field_name("builder")?,
        "function_call_pnc_expr" => {
            let caller = node.child_by_field_name("caller")?;
            if caller.kind() != "parenthesized_expr" || caller.has_error() {
                return None;
            }
            caller
        }
        _ => return None,
    };
    while matches!(callee.kind(), "parenthesized_expr" | "expr_body") {
        callee = callee.named_children().find(|part| !part.is_extra())?;
    }
    if !matches!(callee.kind(), "field_access_expr" | "variable_expr") {
        return None;
    }
    callee
        .named_children()
        .find(|part| part.kind() == "identifier")
}

/// Match the end of the name, before pattern arguments or type parameters.
fn non_call_name_end(node: frigg_syntax::Node<'_>) -> Option<(usize, usize)> {
    let name = match node.kind() {
        "tuple_struct_pattern" => {
            let path = node.child_by_field_name("type")?;
            path.child_by_field_name("type").unwrap_or(path)
        }
        "tag_pattern" => node.named_children().find(|child| child.kind() == "tag")?,
        // Legacy Roc can recover `result: Ok (f (x, y))` as a broken type.
        "apply_type" if !node.has_error() => node
            .named_children()
            .find(|child| child.kind() == "concrete_type")?,
        _ => return None,
    };
    let end = name.end_position();
    Some((end.row + 1, end.column + 1))
}

/// Go can parse `f[T]()` as a call on an index and `f[T](x)` as a conversion.
/// Take only the invoked name; the resolved symbol disambiguates both forms.
fn go_instantiated_callee(call: frigg_syntax::Node<'_>) -> Option<PreciseRange> {
    // The grammar can join `f[T]` and a parenthesized expression on the next line
    // as a conversion, but Go inserts a semicolon after the closing bracket.
    let split_conversion = |node: frigg_syntax::Node<'_>| {
        let ty = node.child_by_field_name("type")?;
        let open = node.children().find(|child| child.kind() == "(")?;
        Some(ty.end_position().row != open.start_position().row)
    };
    let mut callee = match call.kind() {
        "call_expression" => call.child_by_field_name("function")?,
        "type_conversion_expression" if !split_conversion(call)? => {
            call.child_by_field_name("type")?
        }
        _ => return None,
    };
    loop {
        callee = match callee.kind() {
            "parenthesized_expression" | "parenthesized_type" => {
                callee.named_children().find(|node| !node.is_extra())?
            }
            "type_conversion_expression" if split_conversion(callee)? => {
                callee.child_by_field_name("operand")?
            }
            _ => break,
        };
    }
    let function = match callee.kind() {
        "index_expression" => callee.child_by_field_name("operand")?,
        "generic_type" | "type_instantiation_expression" => callee.child_by_field_name("type")?,
        _ if call.child_by_field_name("type_arguments").is_some() => callee,
        _ => return None,
    };
    let name = match function.kind() {
        "identifier" | "type_identifier" => function,
        "selector_expression" => function.child_by_field_name("field")?,
        "qualified_type" => function.child_by_field_name("name")?,
        _ => return None,
    };
    Some(call_name_range(name))
}

/// Match the callee in `f x`, `alias.f[T](x)`, `x.f` or an operator expression.
fn nim_callee(
    node: frigg_syntax::Node<'_>,
    source: &str,
    graph: &SymbolGraph,
    repository_id: &str,
    path: &str,
) -> Option<PreciseRange> {
    if matches!(node.kind(), "infix_expression" | "prefix_expression") && !node.has_error() {
        return node.child_by_field_name("operator").map(call_name_range);
    }
    if node.kind() == "dot_generic_call" && !node.has_error() {
        return node.child_by_field_name("function").map(call_name_range);
    }
    if node.kind() == "call" && !node.has_error() {
        let function = node.child_by_field_name("function")?;
        let arguments = node
            .named_children()
            .find(|part| part.kind() == "argument_list")?;
        // Ordinary `f(x)` takes the fast path. Do not mistake `n-1` or
        // `f[T]-1` for a call just because the grammar supplies arguments.
        let bracketed = function.kind() == "bracket_expression"
            && function.child_by_field_name("right").is_some();
        if arguments.start_byte() == function.end_byte()
            && (!bracketed || source.get(arguments.byte_range())?.starts_with('-'))
        {
            return None;
        }
        // Peel only the invoked bracket, never a result index or a bare `f[T]`.
        // The resolved target kind excludes containers such as `handlers[i]()`.
        let function = if bracketed {
            function.child_by_field_name("left")?
        } else {
            function
        };
        let name = match function.kind() {
            "dot_expression" => function.child_by_field_name("right")?,
            _ => function,
        };
        return matches!(name.kind(), "identifier" | "accent_quoted")
            .then(|| call_name_range(name));
    }
    if node.kind() != "dot_expression" || node.has_error() {
        return None;
    }
    let left = node.child_by_field_name("left")?;
    let right = node.child_by_field_name("right")?;
    if !matches!(right.kind(), "identifier" | "accent_quoted") {
        return None;
    }
    // Only a simple name can denote a module. Require a known binding so that
    // `alias.f` as a function value never becomes `f(alias)`.
    if matches!(left.kind(), "identifier" | "accent_quoted") {
        let range = call_name_range(left);
        let mut kinds = graph.precise_reference_kinds_at(repository_id, path, range);
        match kinds.next() {
            Some("module" | "unknown") => return None,
            Some(_) if kinds.next().is_none() => {}
            // An implicit result has no declaration, but its type can resolve a routine.
            None if frigg_scip::Language::open_name(
                &frigg_scip_nim::Nim,
                source.get(left.byte_range())?,
            ) == "result"
                && graph
                    .open_name_at(repository_id, path, range.start_line, range.start_column)
                    .is_some() => {}
            _ => return None,
        }
    }
    Some(call_name_range(right))
}

/// Track function boundaries in preorder. A named function masks any outer callback;
/// a nested anonymous callback supplies its own location, not the outer one's.
fn collect_typescript_calls<'tree>(
    nodes: impl Iterator<Item = frigg_syntax::Node<'tree>>,
    source: &str,
    callees: &mut BTreeSet<PreciseRange>,
    callbacks: &mut BTreeMap<PreciseRange, AnonymousCallbackLocation>,
) {
    let mut scopes = Vec::new();
    for (index, node) in nodes.enumerate() {
        while scopes.pop_if(|(end, _)| *end == index).is_some() {}
        match node.kind() {
            "arrow_function"
            | "function_expression"
            | "generator_function"
            | "function_declaration"
            | "generator_function_declaration"
            | "method_definition" => {
                let callback = crate::languages::typescript_is_anonymous_callback(source, node)
                    .then(|| {
                        let start = node.start_position();
                        AnonymousCallbackLocation {
                            line: start.row + 1,
                            column: start.column + 1,
                        }
                    });
                scopes.push((index + node.descendants().len(), callback));
            }
            _ => {
                if let Some(range) = typescript_callee(node) {
                    callees.insert(range);
                    if let Some((_, Some(callback))) = scopes.last() {
                        callbacks.insert(range, *callback);
                    }
                }
            }
        }
    }
}

/// A method declaration also has a name followed by `(`. Only the function or constructor
/// of an invocation is a callee, not the receiver, type arguments or argument expressions.
fn typescript_callee(call: frigg_syntax::Node<'_>) -> Option<PreciseRange> {
    let mut callee = match call.kind() {
        "call_expression" => call.child_by_field_name("function")?,
        "new_expression" => call.child_by_field_name("constructor")?,
        _ => return None,
    };
    loop {
        let mut parts = callee.named_children().filter(|node| !node.is_extra());
        callee = match callee.kind() {
            "parenthesized_expression"
            | "non_null_expression"
            | "instantiation_expression"
            | "as_expression"
            | "satisfies_expression" => parts.next()?,
            "type_assertion" | "sequence_expression" => parts.last()?,
            "member_expression" => callee.child_by_field_name("property")?,
            "subscript_expression" => {
                // For obj["name"]() the indexer links the text inside the quotes, not
                // the object or a variable used as a computed key in obj[key]().
                callee = callee.child_by_field_name("index")?;
                if callee.kind() != "string" || callee.end_byte() < callee.start_byte() + 2 {
                    return None;
                }
                break;
            }
            "identifier" | "property_identifier" | "private_property_identifier" | "super" => break,
            _ => return None,
        };
    }
    Some(call_name_range(callee))
}

fn call_name_range(node: frigg_syntax::Node<'_>) -> PreciseRange {
    let quoted = usize::from(matches!(node.kind(), "string" | "accent_quoted"));
    let (start, end) = (node.start_position(), node.end_position());
    PreciseRange {
        start_line: start.row + 1,
        start_column: start.column + 1 + quoted,
        end_line: end.row + 1,
        end_column: end.column + 1 - quoted,
    }
}

impl FriggMcpServer {
    fn precise_enclosing_symbol_for_occurrence<'a>(
        target_corpus: &'a RepositorySymbolCorpus,
        root: &Path,
        occurrence: &crate::graph::PreciseOccurrenceRecord,
        symbols_of_files: &mut SymbolsOfFiles<'a>,
    ) -> Option<&'a SymbolDefinition> {
        if !symbols_of_files.contains_key(&occurrence.path) {
            let symbols = target_corpus
                .symbols_by_relative_path
                .get(&Self::canonicalize_navigation_path(root, &occurrence.path))
                .into_iter()
                .flatten()
                .map(|index| &target_corpus.symbols[*index])
                .collect();
            symbols_of_files.insert(occurrence.path.clone(), FileSymbols::new(symbols));
        }
        let size = |symbol: &'a SymbolDefinition| {
            let span = &symbol.span;
            let lines = span.end_line.saturating_sub(span.start_line);
            let columns = if lines == 0 {
                span.end_column.saturating_sub(span.start_column)
            } else {
                usize::MAX
            };
            (
                lines,
                columns,
                span.start_line,
                span.start_column,
                &symbol.stable_id,
            )
        };
        let mut smallest: Option<&SymbolDefinition> = None;
        symbols_of_files[&occurrence.path].around(&occurrence.range, &mut |symbol| {
            if smallest.is_none_or(|smallest| size(symbol) < size(smallest)) {
                smallest = Some(symbol);
            }
        });
        smallest
    }

    /// The flag reports possible applications of this target omitted from the edges.
    pub(in crate::mcp::server) fn precise_incoming_matches_from_occurrences(
        graph: &SymbolGraph,
        target_corpus: &RepositorySymbolCorpus,
        root: &Path,
        target_symbol_name: &str,
        precision: &str,
        precise_target: &crate::graph::PreciseSymbolRecord,
        occurrences: Vec<crate::graph::PreciseOccurrenceRecord>,
    ) -> (Vec<CallHierarchyMatch>, bool) {
        let mut sources = CallSources::default();
        let mut uncertain = false;
        let possible = graph.possible_goose_references(Some(precise_target));
        let mut symbols_of_files = SymbolsOfFiles::new();
        let mut matches = occurrences
            .into_iter()
            .filter_map(|occurrence| {
                if !sources.calls(graph, root, &occurrence, Some(precise_target)) {
                    uncertain |= sources.parsed_path == occurrence.path
                        && sources.uncertain_applications.contains(&occurrence.range);
                    return None;
                }
                let enclosing_symbol = Self::precise_enclosing_symbol_for_occurrence(
                    target_corpus,
                    root,
                    &occurrence,
                    &mut symbols_of_files,
                );
                let local = sources.local_caller(graph, root, &occurrence, enclosing_symbol);
                let (call_path, call_line, call_column, call_end_line, call_end_column) =
                    Self::precise_call_site_fields(root, &occurrence);
                let (source_symbol, path, line, column) = match (local, enclosing_symbol) {
                    (Some(local), _) => (
                        local.name.clone(),
                        local.site.path.clone(),
                        local.site.range.start_line,
                        local.site.range.start_column,
                    ),
                    (_, Some(symbol)) => {
                        let path = Self::relative_display_path(root, &symbol.path);
                        let id = &target_corpus.repository_id;
                        let start = (symbol.line, symbol.span.start_column);
                        let end = (symbol.span.end_line, symbol.span.end_column);
                        // An annotation can start a JVM outline on a different line.
                        // Only use the indexed name if it maps back to this caller.
                        let (line, column) =
                            if matches!(symbol.kind, SymbolKind::Function | SymbolKind::Method)
                                && Self::is_own_jvm_file(graph, id, &path)
                                && let Some(site) = graph
                                    .precise_definitions_in(id, &path, start..=end)
                                    .find(|site| site.range.is_name())
                                && let Some(target) = graph.precise_symbol(id, &site.symbol)
                                && Self::annotated_outline(target_corpus, graph, &target, &site)
                                    .is_some_and(|outline| outline.stable_id == symbol.stable_id)
                            {
                                (site.range.start_line, site.range.start_column)
                            } else {
                                start
                            };
                        (symbol.name.clone(), path, line, column)
                    }
                    // No declaration contains this call, so its file is the caller.
                    (None, None) => {
                        let path = Self::canonicalize_navigation_path(root, &occurrence.path);
                        let file = path.rsplit('/').next().unwrap_or(&path).to_owned();
                        let range = &occurrence.range;
                        (file, path, range.start_line, range.start_column)
                    }
                };
                let source_id = enclosing_symbol
                    .filter(|_| local.is_none())
                    .map(|symbol| symbol.stable_id);
                let (source_container, source_signature) = source_id
                    .map(|id| Self::symbol_context_for_stable_id(target_corpus, id))
                    .unwrap_or_default();
                Some(CallHierarchyMatch {
                    match_id: None,
                    target_ref: None,
                    source_stable_symbol_id: local
                        .map(|local| local.site.symbol.clone())
                        .or_else(|| source_id.map(|id| id.to_string())),
                    target_stable_symbol_id: None,
                    source_symbol,
                    target_symbol: if precise_target.display_name.is_empty() {
                        target_symbol_name.to_owned()
                    } else {
                        precise_target.display_name.clone()
                    },
                    repository_id: target_corpus.repository_id.clone(),
                    path,
                    line,
                    column,
                    relation: "calls".to_owned(),
                    source_container,
                    target_container: None,
                    source_signature,
                    target_signature: None,
                    precision: Some(
                        if possible(&occurrence) {
                            "heuristic"
                        } else {
                            precision
                        }
                        .to_owned(),
                    ),
                    call_path,
                    call_line,
                    call_column,
                    call_end_line,
                    call_end_column,
                    enclosing_anonymous_callback: sources.enclosing_anonymous_callback(&occurrence),
                    follow_up_structural: Vec::new(),
                })
            })
            .collect::<Vec<_>>();
        Self::sort_call_hierarchy_matches(&mut matches);
        matches.dedup_by(|left, right| {
            left.repository_id == right.repository_id
                && left.path == right.path
                && left.line == right.line
                && left.column == right.column
                && left.source_symbol == right.source_symbol
                && left.target_symbol == right.target_symbol
                && left.relation == right.relation
                && left.precision == right.precision
                && left.call_path == right.call_path
                && left.call_line == right.call_line
                && left.call_column == right.call_column
                && left.call_end_line == right.call_end_line
                && left.call_end_column == right.call_end_column
        });
        (matches, uncertain)
    }

    pub(in crate::mcp::server) fn precise_symbol_label(
        precise_symbol: &crate::graph::PreciseSymbolRecord,
    ) -> String {
        // Punctuation in `:=` or `[Symbol.dispose]` belongs to the name, not the SCIP path.
        let display = &precise_symbol.display_name;
        if !display.is_empty() && display.as_bytes().iter().all(u8::is_ascii_punctuation)
            || crate::languages::typescript_is_well_known_symbol(display)
                && matches!(
                    precise_symbol.kind.as_str(),
                    "method" | "static_method" | "getter" | "setter"
                )
        {
            return display.clone();
        }
        crate::graph::precise_navigation_identifier(display)
            .or_else(|| crate::graph::precise_navigation_identifier(&precise_symbol.symbol))
            .unwrap_or(&precise_symbol.symbol)
            .to_owned()
    }

    /// Limit guesses to unresolved occurrences the built-in resolver accepts in context.
    pub(in crate::mcp::server) fn guessed_references(
        graph: &SymbolGraph,
        repository_id: &str,
        root: &Path,
        target: &crate::graph::PreciseSymbolRecord,
        include_implicit_calls: bool,
    ) -> Vec<crate::graph::PreciseOccurrenceRecord> {
        let Some(resolver) = resolver_of_symbol(&target.symbol) else {
            return Vec::new();
        };
        // A call through a table does not spell its metamethod's name.
        if !include_implicit_calls && resolver.name() == "lua" && target.display_name == "__call" {
            return Vec::new();
        }
        let mut sources = OccurrenceSources::default();
        // Common library names need a resolver hint at the exact call site.
        let require_hint = resolver.name() == "jvm"
            && target.kind == "function"
            && frigg_scip_jvm::is_library_name(&target.display_name);
        let mut places = graph.open_places_near(repository_id, target, require_hint);
        // An unknown Kotlin receiver may supply a method with the same name as a
        // scalar property. Only filter guesses, never resolved `invoke` calls.
        let scalar = !places.is_empty()
            && resolver.name() == "jvm"
            && target.kind == "property"
            && graph
                .precise_definition_occurrence_for_symbol(repository_id, &target.symbol)
                .filter(|site| SymbolLanguage::Kotlin.matches_path(Path::new(&site.path)))
                .and_then(|site| {
                    let line = sources.of(root, &site)?.line(site.range.end_line - 1)?;
                    let ty = line
                        .get(site.range.end_column - 1..)?
                        .trim_start()
                        .strip_prefix(':')?;
                    Some(
                        ty.split(['=', ',', ')', ';'])
                            .next()?
                            .trim()
                            .trim_end_matches('?'),
                    )
                })
                .is_some_and(|ty| {
                    matches!(
                        ty.strip_prefix("kotlin.").unwrap_or(ty),
                        "Boolean"
                            | "Byte"
                            | "Short"
                            | "Int"
                            | "Long"
                            | "Float"
                            | "Double"
                            | "Char"
                            | "String"
                    )
                });
        places.retain(|place| {
            let PreciseRange {
                start_line,
                start_column,
                end_line,
                end_column,
            } = place.range;
            let line = sources.of(root, place).filter(|_| start_line == end_line);
            let line = line.and_then(|source| source.line(start_line.saturating_sub(1)));
            let (start, end) = (start_column.saturating_sub(1), end_column.saturating_sub(1));
            let parts = line.and_then(|line| {
                let (before, rest) = line.split_at_checked(start)?;
                let (written, after) = rest.split_at_checked(end.checked_sub(start)?)?;
                Some((before, written, after))
            });
            parts.is_some_and(|(before, written, after)| {
                if scalar && after.trim_start().starts_with(['(', '{']) {
                    return false;
                }
                require_hint
                    || resolver.can_guess(&Guess {
                        symbol: &target.symbol,
                        name: &target.display_name,
                        before,
                        written,
                        after,
                    })
            })
        });
        places
    }

    /// Only one method definition can own the body shared by a TypeScript overload set.
    pub(super) fn typescript_overload_body<'a>(
        graph: &SymbolGraph,
        corpus: &'a RepositorySymbolCorpus,
        selected: &SymbolDefinition,
        target: &crate::graph::PreciseSymbolRecord,
    ) -> Option<&'a SymbolDefinition> {
        let path = Self::relative_display_path(&corpus.root, &selected.path);
        if !graph.is_file_of_own_index(&corpus.repository_id, &path) {
            return None;
        }
        let mut sites = graph.precise_definitions_for_symbol(&corpus.repository_id, &target.symbol);
        sites.retain(|site| site.path == path);
        if sites.len() < 2
            || !sites
                .iter()
                .any(|site| Self::source_span_contains_precise_range(&selected.span, &site.range))
        {
            return None;
        }
        let text = read_text(&corpus.root, &selected.path)?;
        let mut parser =
            crate::languages::parser_for_path(SymbolLanguage::TypeScript, &selected.path).ok()?;
        let tree = parser.parse(&text)?;
        let mut bodies = tree
            .root_node()
            .descendants()
            .filter(|node| node.kind() == "method_definition")
            .filter_map(|node| node.child_by_field_name("name"))
            .filter_map(|name| {
                let range = call_name_range(name);
                sites.binary_search_by_key(&range, |site| site.range).ok()
            });
        let index = bodies.next()?;
        if bodies.next().is_some() {
            return None;
        }
        Self::annotated_outline(corpus, graph, target, &sites[index])
    }

    /// Count unresolved calls omitted from outgoing edges. `None` means the file lacks
    /// built-in coverage, not that every call resolved.
    pub(in crate::mcp::server) fn open_calls_in_symbol(
        graph: &SymbolGraph,
        corpus: &RepositorySymbolCorpus,
        root: &Path,
        symbol: &SymbolDefinition,
        occurrence_cache: &mut BTreeMap<String, Vec<crate::graph::PreciseOccurrenceRecord>>,
        sources: &mut CallSources,
    ) -> Option<usize> {
        let path = Self::canonicalize_navigation_path(root, &symbol.path.to_string_lossy());
        if !graph.is_file_of_own_index(&corpus.repository_id, &path) {
            return None;
        }
        let occurrences = occurrence_cache
            .entry(path.clone())
            .or_insert_with(|| graph.precise_occurrences_for_file(&corpus.repository_id, &path));
        let mut symbols_of_files = SymbolsOfFiles::new();
        let open_calls = occurrences.iter().filter(|occurrence| {
            let range = &occurrence.range;
            if !crate::graph::is_open_in_own_index(&occurrence.symbol)
                || !(symbol.language == SymbolLanguage::Kotlin
                    && symbol.kind == SymbolKind::Function
                    || Self::source_span_contains_precise_range(&symbol.span, range))
            {
                return false;
            }
            let outline = Self::precise_enclosing_symbol_for_occurrence(
                corpus,
                root,
                occurrence,
                &mut symbols_of_files,
            );
            let owner = sources
                .local_caller(graph, root, occurrence, outline)
                .map(|local| local.stable_id)
                .or_else(|| outline.map(|symbol| symbol.stable_id));
            owner == Some(symbol.stable_id) && sources.calls(graph, root, occurrence, None)
        });
        Some(open_calls.count())
    }

    #[allow(clippy::too_many_arguments)]
    pub(in crate::mcp::server) fn precise_outgoing_matches_from_occurrences(
        graph: &SymbolGraph,
        target_corpus: &RepositorySymbolCorpus,
        root: &Path,
        source: &SymbolDefinition,
        coverage_mode: PreciseCoverageMode,
        precise_target: Option<&crate::graph::PreciseSymbolRecord>,
        occurrence_cache: &mut BTreeMap<String, Vec<crate::graph::PreciseOccurrenceRecord>>,
        sources: &mut CallSources,
    ) -> Vec<CallHierarchyMatch> {
        let precision = Self::precise_match_precision(coverage_mode);
        let id = &target_corpus.repository_id;
        let source_path = if let Some(target) = precise_target {
            let Some(definition) =
                graph.precise_definition_occurrence_for_symbol(id, &target.symbol)
            else {
                return Vec::new();
            };
            Self::canonicalize_navigation_path(root, &definition.path)
        } else {
            let path = Self::relative_display_path(root, &source.path);
            if !graph.is_file_of_own_index(id, &path) {
                return Vec::new();
            }
            path
        };
        let source_name = precise_target
            .map(|target| &target.display_name)
            .filter(|name| !name.is_empty())
            .unwrap_or(&source.name);
        let typescript = source.language == SymbolLanguage::TypeScript
            && graph.is_file_of_own_index(id, &source_path);
        let file_occurrences = occurrence_cache
            .entry(source_path.clone())
            .or_insert_with(|| {
                graph.precise_occurrences_for_file(&target_corpus.repository_id, &source_path)
            });
        let mut symbols_of_files = SymbolsOfFiles::new();
        let mut matches = file_occurrences
            .iter()
            .enumerate()
            .filter(|(_, occurrence)| !occurrence.is_definition())
            .filter_map(|(index, occurrence)| {
                let enclosing_symbol = Self::precise_enclosing_symbol_for_occurrence(
                    target_corpus,
                    root,
                    occurrence,
                    &mut symbols_of_files,
                );
                let local = sources.local_caller(graph, root, occurrence, enclosing_symbol);
                let owner = local
                    .map(|local| local.stable_id)
                    .or_else(|| enclosing_symbol.map(|symbol| symbol.stable_id));
                if owner != Some(source.stable_id) {
                    return None;
                }
                let local_id = local.and(precise_target);

                let mut callee_symbol =
                    graph.precise_symbol(&target_corpus.repository_id, &occurrence.symbol)?;
                if !sources.calls(graph, root, occurrence, Some(&callee_symbol)) {
                    return None;
                }
                // The marker has no declaration of its own. Redirect this edge,
                // leaving incoming calls to the lexical binding intact.
                if source.language == SymbolLanguage::Lua
                    && matches!(callee_symbol.kind.as_str(), "variable" | "object")
                    && graph.is_file_of_own_index(id, &occurrence.path)
                    && let Some(method) = graph.lua_dispatch_at(occurrence)
                {
                    callee_symbol = method;
                }
                // Destructuring keeps the local reference, but only the callback
                // gets an outgoing edge. An inline arrow has just the property key.
                let shorthand = typescript && {
                    let mut property = false;
                    let mut function = false;
                    for kind in
                        graph.precise_reference_kinds_at(id, &occurrence.path, occurrence.range)
                    {
                        property |= kind == "property";
                        function |= kind == "function";
                    }
                    if property
                        && crate::graph::is_local_symbol(&callee_symbol.symbol)
                        && matches!(callee_symbol.kind.as_str(), "constant" | "variable")
                    {
                        return None;
                    }
                    property && function
                };
                if shorthand && matches!(callee_symbol.kind.as_str(), "property" | "constant") {
                    return None;
                }
                let callee_definition = Self::precise_definition_occurrence_for_symbol(
                    graph,
                    &target_corpus.repository_id,
                    &callee_symbol.symbol,
                )?;
                // A selected row identifies the callee even if the call site alone
                // would still require confirmation of a single possible target.
                let possible = source.language == SymbolLanguage::Goose && {
                    let marker = frigg_scip::open_candidate_symbol("goose", &occurrence.symbol);
                    let mut at = occurrence.range;
                    at.end_line = at.start_line;
                    at.end_column = at.start_column;
                    file_occurrences
                        .binary_search_by(|entry| (entry.range, &entry.symbol).cmp(&(at, &marker)))
                        .is_ok()
                };
                let shared_call = source.language == SymbolLanguage::Goose
                    && (index > 0 && file_occurrences[index - 1].range == occurrence.range
                        || file_occurrences
                            .get(index + 1)
                            .is_some_and(|next| next.range == occurrence.range));
                let target_stable_symbol_id = (shorthand
                    || shared_call
                    || possible
                    || callee_symbol.kind == "constructor"
                        && matches!(
                            source.language,
                            SymbolLanguage::Java | SymbolLanguage::Kotlin
                        )
                        && is_symbol_of_own_index(&callee_symbol.symbol))
                .then(|| {
                    Self::corpus_symbol_of(target_corpus, graph, &callee_symbol, &callee_definition)
                        .map(|symbol| symbol.stable_id.to_string())
                        .unwrap_or_else(|| callee_symbol.symbol.clone())
                });
                let (source_container, source_signature) =
                    Self::symbol_context_for_stable_id(target_corpus, source.stable_id);
                let (call_path, call_line, call_column, call_end_line, call_end_column) =
                    Self::precise_call_site_fields(root, occurrence);
                Some(CallHierarchyMatch {
                    match_id: None,
                    target_ref: None,
                    source_stable_symbol_id: Some(local_id.map_or_else(
                        || source.stable_id.to_string(),
                        |target| target.symbol.clone(),
                    )),
                    target_stable_symbol_id,
                    source_symbol: source_name.clone(),
                    target_symbol: Self::precise_symbol_label(&callee_symbol),
                    repository_id: target_corpus.repository_id.clone(),
                    path: Self::canonicalize_navigation_path(root, &callee_definition.path),
                    line: callee_definition.range.start_line,
                    column: callee_definition.range.start_column,
                    relation: "calls".to_owned(),
                    source_container,
                    target_container: None,
                    source_signature,
                    target_signature: None,
                    precision: Some(if possible { "heuristic" } else { precision }.to_owned()),
                    call_path,
                    call_line,
                    call_column,
                    call_end_line,
                    call_end_column,
                    enclosing_anonymous_callback: sources.enclosing_anonymous_callback(occurrence),
                    follow_up_structural: Vec::new(),
                })
            })
            .collect::<Vec<_>>();
        Self::sort_call_hierarchy_matches(&mut matches);
        matches.dedup_by(|left, right| {
            left.repository_id == right.repository_id
                && left.path == right.path
                && left.line == right.line
                && left.column == right.column
                && left.source_symbol == right.source_symbol
                && left.target_symbol == right.target_symbol
                && left.relation == right.relation
                && left.precision == right.precision
                && left.call_path == right.call_path
                && left.call_line == right.call_line
                && left.call_column == right.call_column
                && left.call_end_line == right.call_end_line
                && left.call_end_column == right.call_end_column
        });
        matches
    }

    fn position_leq(
        left_line: usize,
        left_column: usize,
        right_line: usize,
        right_column: usize,
    ) -> bool {
        (left_line, left_column) <= (right_line, right_column)
    }

    fn source_span_contains_precise_range(
        span: &SourceSpan,
        range: &crate::graph::PreciseRange,
    ) -> bool {
        Self::position_leq(
            span.start_line,
            span.start_column,
            range.start_line,
            range.start_column,
        ) && Self::position_leq(
            range.end_line,
            range.end_column,
            span.end_line,
            span.end_column,
        )
    }

    pub(in crate::mcp::server) fn precise_kind_numeric_value(kind: &str) -> Option<i32> {
        kind.strip_prefix("kind_")
            .unwrap_or(kind)
            .parse::<i32>()
            .ok()
    }

    pub(in crate::mcp::server) fn display_symbol_kind(kind: &str) -> Option<String> {
        let normalized = kind.trim();
        if normalized.is_empty() {
            return None;
        }

        if let Some(value) = Self::precise_kind_numeric_value(normalized)
            && let Some(kind) = ScipSymbolKind::from_number(value)
        {
            return Some(kind.name().to_owned());
        }

        Some(Self::camel_to_snake_case(normalized))
    }

    pub(super) fn camel_to_snake_case(raw: &str) -> String {
        let mut output = String::with_capacity(raw.len());
        let mut previous_was_separator = false;
        let mut previous_was_lower_or_digit = false;

        for character in raw.chars() {
            if matches!(character, '_' | '-' | ' ' | '\t') {
                if !output.ends_with('_') && !output.is_empty() {
                    output.push('_');
                }
                previous_was_separator = true;
                previous_was_lower_or_digit = false;
                continue;
            }

            if character.is_ascii_uppercase()
                && !output.is_empty()
                && !previous_was_separator
                && previous_was_lower_or_digit
            {
                output.push('_');
            }

            output.push(character.to_ascii_lowercase());
            previous_was_separator = false;
            previous_was_lower_or_digit =
                character.is_ascii_lowercase() || character.is_ascii_digit();
        }

        output
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::PreciseRange;
    use crate::indexer::SymbolKind;

    fn symbol(start: usize, end: usize) -> SymbolDefinition {
        SymbolDefinition {
            stable_id: blake3::hash(format!("{start}-{end}").as_bytes()).into(),
            language: SymbolLanguage::Rust,
            kind: SymbolKind::Function,
            name: "f".to_owned(),
            path: Path::new("a.rs").into(),
            line: 1,
            span: SourceSpan {
                start_byte: start,
                end_byte: end,
                start_line: 1,
                start_column: start,
                end_line: 1,
                end_column: end,
            },
        }
    }

    #[test]
    fn symbols_around_an_occurrence_are_all_that_contain_it() {
        let spans = (1..5)
            .flat_map(|start| (start..5).map(move |end| (start, end)))
            .collect::<Vec<_>>();
        let symbols = spans
            .iter()
            .map(|&(start, end)| symbol(start, end))
            .collect::<Vec<_>>();
        // Enumerate every subset, including overlapping spans.
        for chosen in 0..1usize << symbols.len() {
            let chosen = (0..symbols.len())
                .filter(|index| chosen >> index & 1 == 1)
                .map(|index| &symbols[index])
                .collect::<Vec<_>>();
            let file = FileSymbols::new(chosen.clone());
            for &(start, end) in &spans {
                let range = PreciseRange {
                    start_line: 1,
                    start_column: start,
                    end_line: 1,
                    end_column: end,
                };
                let mut found = Vec::new();
                file.around(&range, &mut |symbol| found.push(&symbol.stable_id));
                let expected = chosen
                    .iter()
                    .filter(|symbol| {
                        symbol.span.start_column <= start && symbol.span.end_column >= end
                    })
                    .map(|symbol| &symbol.stable_id)
                    .collect::<Vec<_>>();
                assert_eq!(found, expected);
            }
        }
    }

    #[test]
    fn lines_of_a_source_are_those_of_the_standard_library() {
        for text in ["", "\n", "a", "a\n", "a\r\nb\r", "\n\nä\n b"] {
            let source = OccurrenceSource::new(text.to_owned(), false);
            for index in 0..6 {
                assert_eq!(
                    source.line(index),
                    text.lines().nth(index),
                    "{text:?} {index}"
                );
            }
        }
    }
}
