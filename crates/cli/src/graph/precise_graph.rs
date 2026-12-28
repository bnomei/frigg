//! Precise SCIP query surface for symbols, occurrences, and navigation selection.
//!
//! Exposes read-only lookups and navigation candidate selection over ingested SCIP records so MCP
//! tools and graph-channel expansion can prefer precise anchors when they are available.

use super::*;

impl SymbolGraph {
    /// Cardinality of currently loaded precise symbols, occurrences, and relationships.
    pub fn precise_counts(&self) -> PreciseGraphCounts {
        self.precise
            .values()
            .fold(PreciseGraphCounts::default(), |total, precise| {
                PreciseGraphCounts {
                    symbols: total.symbols + precise.described_symbols().count(),
                    occurrences: total.occurrences + precise.occurrences.len(),
                    relationships: total.relationships + precise.relationships.len(),
                }
            })
    }

    /// Drops all precise SCIP state while leaving the heuristic graph intact.
    pub fn clear_precise_data(&mut self) {
        self.precise.clear();
    }

    /// Looks up one precise symbol by repository and SCIP symbol identifier.
    pub fn precise_symbol(&self, repository_id: &str, symbol: &str) -> Option<PreciseSymbolRecord> {
        let precise = self.precise.get(repository_id)?;
        precise.symbol_record(repository_id, precise.symbols.find(symbol)?)
    }

    /// All precise symbols registered for a repository, sorted for stable consumers.
    pub fn precise_symbols_for_repository(&self, repository_id: &str) -> Vec<PreciseSymbolRecord> {
        let Some(precise) = self.precise.get(repository_id) else {
            return Vec::new();
        };
        precise
            .described_symbols()
            .filter_map(|(symbol, _)| precise.symbol_record(repository_id, symbol))
            .collect()
    }

    /// All precise occurrences of a symbol (definitions and references), sorted by path/range.
    pub fn precise_occurrences_for_symbol(
        &self,
        repository_id: &str,
        symbol: &str,
    ) -> Vec<PreciseOccurrenceRecord> {
        self.occurrences_of(repository_id, symbol, |_| true)
            .collect()
    }

    /// First definition-role occurrence for a symbol, if any SCIP definition site is loaded.
    pub fn precise_definition_occurrence_for_symbol(
        &self,
        repository_id: &str,
        symbol: &str,
    ) -> Option<PreciseOccurrenceRecord> {
        self.occurrences_of(repository_id, symbol, is_definition)
            .next()
    }

    /// Definition occurrences of a navigation target, sorted by path/range.
    ///
    /// A local symbol matches only in a document that gives it the name of the target, and only in
    /// `path` when the document is known.
    pub fn precise_definitions_of_target(
        &self,
        repository_id: &str,
        target: &PreciseSymbolRecord,
        path: Option<&str>,
    ) -> Vec<PreciseOccurrenceRecord> {
        let mut definitions = self
            .occurrences_of(repository_id, &target.symbol, is_definition)
            .collect::<Vec<_>>();
        if is_local_symbol(&target.symbol)
            && let Some(precise) = self.precise.get(repository_id)
            && let Some(symbol) = precise.symbols.find(&target.symbol)
        {
            definitions.retain(|definition| {
                let (name, _) = precise.local_name_and_kind(&definition.path, symbol);
                path.is_none_or(|path| path == definition.path) && name == target.display_name
            });
        }
        definitions
    }

    /// Non-definition occurrences for a symbol (references and other non-definition roles).
    pub fn precise_references_for_symbol(
        &self,
        repository_id: &str,
        symbol: &str,
    ) -> Vec<PreciseOccurrenceRecord> {
        self.occurrences_of(repository_id, symbol, |roles| !is_definition(roles))
            .collect()
    }

    /// Occurrences of a symbol whose roles pass the filter, sorted by path/range.
    fn occurrences_of<'g>(
        &'g self,
        repository_id: &'g str,
        symbol: &str,
        has_wanted_roles: fn(u32) -> bool,
    ) -> impl Iterator<Item = PreciseOccurrenceRecord> + use<'g> {
        let precise = self.precise.get(repository_id);
        precise
            .map(|precise| {
                precise
                    .positions_of(symbol)
                    .iter()
                    .filter(move |position| {
                        has_wanted_roles(precise.occurrences[**position as usize].roles)
                    })
                    .map(move |position| precise.occurrence_record(repository_id, *position))
            })
            .into_iter()
            .flatten()
    }

    /// Precise occurrences in one repository-relative file, sorted by range.
    pub fn precise_occurrences_for_file(
        &self,
        repository_id: &str,
        path: &str,
    ) -> Vec<PreciseOccurrenceRecord> {
        let Some(precise) = self.precise.get(repository_id) else {
            return Vec::new();
        };
        precise
            .occurrences_in(path)
            .iter()
            .map(|occurrence| precise.to_record(repository_id, path, occurrence))
            .collect()
    }

    /// Picks the best precise symbol under a caret using containment, then nearest range start.
    ///
    /// Prefers occurrences that fully contain `(line, column)`, then smallest line/column distance
    /// among starts at or before the caret. Returns `None` when the file has no usable occurrences.
    /// A local symbol gets the name and kind that this file gives it, if any.
    pub fn select_precise_symbol_for_location(
        &self,
        repository_id: &str,
        path: &str,
        line: usize,
        column: Option<usize>,
    ) -> Option<PreciseSymbolRecord> {
        let precise = self.precise.get(repository_id)?;
        precise
            .occurrences_in(path)
            .iter()
            .filter(|occurrence| {
                precise.symbol_labels[occurrence.symbol as usize].is_some()
                    || is_local_symbol(precise.symbols.get(occurrence.symbol))
            })
            .filter_map(|occurrence| {
                let one_based = |value: u32| value as usize + 1;
                let start_line = one_based(occurrence.start_line);
                let start_column = one_based(occurrence.start_column);
                let end_line = one_based(occurrence.end_line);
                let starts_after = |value| start_line == line && start_column > value;
                if start_line > line || column.is_some_and(starts_after) {
                    return None;
                }
                let is_past_end = line > end_line
                    || (line == end_line
                        && column.is_some_and(|value| value > one_based(occurrence.end_column)));
                let line_distance = line - start_line;
                let column_distance = match column {
                    Some(value) if line_distance == 0 => value - start_column,
                    _ => 0,
                };
                // Containing ranges first, then the nearest start; symbol order breaks ties.
                Some((
                    is_past_end,
                    line_distance,
                    column_distance,
                    std::cmp::Reverse(start_column),
                    occurrence.symbol,
                ))
            })
            .min()
            .and_then(|(.., symbol)| {
                let text = precise.symbols.get(symbol);
                if !is_local_symbol(text) {
                    return precise.symbol_record(repository_id, symbol);
                }
                let (name, kind) = precise.local_name_and_kind(path, symbol);
                Some(PreciseSymbolRecord {
                    repository_id: repository_id.to_owned(),
                    symbol: text.to_owned(),
                    display_name: name.to_owned(),
                    kind: kind.to_owned(),
                })
            })
    }

    /// Outgoing precise relationships from a SCIP symbol (definition/reference/implementation/…).
    pub fn precise_relationships_from_symbol(
        &self,
        repository_id: &str,
        from_symbol: &str,
    ) -> Vec<PreciseRelationshipRecord> {
        let Some(precise) = self.precise.get(repository_id) else {
            return Vec::new();
        };
        precise
            .relationships_from(from_symbol)
            .iter()
            .map(|relationship| precise.relationship_record(repository_id, relationship))
            .collect()
    }

    /// Incoming precise relationships filtered to the requested kinds (e.g. implementations only).
    pub fn precise_relationships_to_symbol_by_kinds(
        &self,
        repository_id: &str,
        to_symbol: &str,
        kinds: &[PreciseRelationshipKind],
    ) -> Vec<PreciseRelationshipRecord> {
        let Some(precise) = self.precise.get(repository_id) else {
            return Vec::new();
        };
        precise
            .relationships_to(to_symbol)
            .filter(|relationship| kinds.contains(&relationship.kind))
            .map(|relationship| precise.relationship_record(repository_id, relationship))
            .collect()
    }

    /// Best-ranked precise symbol matching a navigation query (exact SCIP id, then display name).
    pub fn select_precise_symbol_for_navigation(
        &self,
        repository_id: &str,
        symbol_query: &str,
        fallback_symbol_name: &str,
    ) -> Option<PreciseSymbolRecord> {
        let precise = self.precise.get(repository_id)?;
        let (_, symbol) =
            ranked_navigation_symbols(precise, symbol_query, fallback_symbol_name).min()?;
        precise.symbol_record(repository_id, symbol)
    }

    /// All precise symbols matching a navigation query, ordered by match quality then symbol id.
    pub fn matching_precise_symbols_for_navigation(
        &self,
        repository_id: &str,
        symbol_query: &str,
        fallback_symbol_name: &str,
    ) -> Vec<PreciseSymbolRecord> {
        let Some(precise) = self.precise.get(repository_id) else {
            return Vec::new();
        };
        let mut ranked = ranked_navigation_symbols(precise, symbol_query, fallback_symbol_name)
            .collect::<Vec<_>>();
        ranked.sort_unstable();
        ranked
            .into_iter()
            .filter_map(|(_, symbol)| precise.symbol_record(repository_id, symbol))
            .collect()
    }
}

fn is_definition(roles: u32) -> bool {
    roles & SCIP_SYMBOL_ROLE_DEFINITION != 0
}

/// Match rank and number of every symbol that matches a navigation query.
fn ranked_navigation_symbols(
    precise: &PreciseRepository,
    symbol_query: &str,
    fallback_symbol_name: &str,
) -> impl Iterator<Item = (u8, u32)> {
    let mut symbols = precise
        .symbols_maybe_named(symbol_query)
        .chain(precise.symbols_maybe_named(fallback_symbol_name))
        .chain(precise.symbols.find(symbol_query))
        .collect::<Vec<_>>();
    symbols.sort_unstable();
    symbols.dedup();
    symbols.into_iter().filter_map(move |symbol| {
        let labels = precise.symbol_labels[symbol as usize]?;
        let rank = precise_navigation_symbol_rank(
            precise.symbols.get(symbol),
            precise.labels.get(labels.display_name),
            symbol_query,
            fallback_symbol_name,
        )?;
        Some((rank, symbol))
    })
}

/// Lower rank is a better navigation match; `None` when neither query nor fallback applies.
fn precise_navigation_symbol_rank(
    symbol: &str,
    display_name: &str,
    symbol_query: &str,
    fallback_symbol_name: &str,
) -> Option<u8> {
    let symbol_tail = symbol_tail(symbol);
    if symbol == symbol_query {
        return Some(0);
    }
    if display_name == symbol_query {
        return Some(1);
    }
    if symbol_tail == symbol_query {
        return Some(2);
    }
    if display_name.eq_ignore_ascii_case(symbol_query) {
        return Some(3);
    }
    if symbol_tail.eq_ignore_ascii_case(symbol_query) {
        return Some(4);
    }
    if display_name == fallback_symbol_name {
        return Some(5);
    }
    if symbol_tail == fallback_symbol_name {
        return Some(6);
    }
    if display_name.eq_ignore_ascii_case(fallback_symbol_name) {
        return Some(7);
    }
    if symbol_tail.eq_ignore_ascii_case(fallback_symbol_name) {
        return Some(8);
    }

    None
}
