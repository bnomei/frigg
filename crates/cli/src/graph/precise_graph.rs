//! Precise SCIP query surface for symbols, occurrences, and navigation selection.
//!
//! Exposes read-only lookups and navigation candidate selection over ingested SCIP records so MCP
//! tools and graph-channel expansion can prefer precise anchors when they are available.

use super::precise_store::StoredOccurrence;
use super::*;
use crate::languages::{SymbolLanguage, resolver_of_outside_name, resolver_of_symbol};

impl SymbolGraph {
    fn precise_parts(&self, repository_id: &str) -> impl Iterator<Item = &PreciseRepository> {
        let parts = self.precise.get(repository_id).into_iter().flatten();
        parts.map(Arc::as_ref)
    }

    /// The part that knows a symbol.
    fn part_with_symbol(&self, repository_id: &str, symbol: &str) -> Option<&PreciseRepository> {
        self.precise_parts(repository_id)
            .find(|precise| precise.symbols.find(symbol).is_some())
    }

    /// The part that has occurrences in a file.
    fn part_with_file(&self, repository_id: &str, path: &str) -> Option<&PreciseRepository> {
        self.precise_parts(repository_id)
            .find(|precise| !precise.occurrences_in(path).is_empty())
    }

    /// Cardinality of currently loaded precise symbols, occurrences, and relationships.
    pub fn precise_counts(&self) -> PreciseGraphCounts {
        self.precise
            .values()
            .flatten()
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
        let precise = self.part_with_symbol(repository_id, symbol)?;
        precise.symbol_record(repository_id, precise.symbols.find(symbol)?)
    }

    /// All precise symbols registered for a repository, sorted for stable consumers.
    pub fn precise_symbols_for_repository(&self, repository_id: &str) -> Vec<PreciseSymbolRecord> {
        let mut symbols = self
            .precise_parts(repository_id)
            .flat_map(|precise| {
                precise
                    .described_symbols()
                    .filter_map(|(symbol, _)| precise.symbol_record(repository_id, symbol))
            })
            .collect::<Vec<_>>();
        symbols.sort_by(|left, right| left.symbol.cmp(&right.symbol));
        symbols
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

    /// Definition occurrences of a symbol, sorted by path/range.
    pub fn precise_definitions_for_symbol(
        &self,
        repository_id: &str,
        symbol: &str,
    ) -> Vec<PreciseOccurrenceRecord> {
        self.occurrences_of(repository_id, symbol, is_definition)
            .collect()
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
        let precise = self.part_with_symbol(repository_id, symbol);
        precise
            .map(|precise| {
                precise
                    .positions_of(symbol)
                    .iter()
                    .filter(move |position| has_wanted_roles(precise.occurrence(**position).roles))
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
        let Some(precise) = self.part_with_file(repository_id, path) else {
            return Vec::new();
        };
        precise
            .occurrences_in(path)
            .iter()
            .map(|item| precise.to_record(repository_id, path, item.unpack(&precise.wide)))
            .collect()
    }

    /// Where names stand in a line of a file, in bytes from its start.
    pub(crate) fn precise_names_in_line(
        &self,
        repository_id: &str,
        path: &str,
        line: usize,
    ) -> Vec<std::ops::Range<usize>> {
        let precise = self.part_with_file(repository_id, path).into_iter();
        let found = precise.flat_map(|precise| occurrences_at(precise, path, line, None));
        found
            .map(|found| found.start_column as usize..found.end_column as usize)
            .collect()
    }

    /// The definitions that start in a line of a file, sorted by range.
    pub(crate) fn precise_definitions_in_line<'g>(
        &'g self,
        repository_id: &'g str,
        path: &'g str,
        line: usize,
    ) -> impl Iterator<Item = PreciseOccurrenceRecord> + 'g {
        self.precise_definitions_in(repository_id, path, (line, 1)..=(line, usize::MAX))
    }

    /// The definitions whose names start in the given range, in source order.
    pub(crate) fn precise_definitions_in<'g>(
        &'g self,
        repository_id: &'g str,
        path: &'g str,
        positions: std::ops::RangeInclusive<(usize, usize)>,
    ) -> impl Iterator<Item = PreciseOccurrenceRecord> + 'g {
        let precise = self.part_with_file(repository_id, path);
        let (from, to) = positions.into_inner();
        precise.into_iter().flat_map(move |precise| {
            let occurrences = precise.occurrences_in(path);
            let position =
                |it: &StoredOccurrence| (it.start_line as usize + 1, it.start_column as usize + 1);
            let start =
                occurrences.partition_point(|item| position(&item.unpack(&precise.wide)) < from);
            occurrences[start..]
                .iter()
                .map(|item| item.unpack(&precise.wide))
                .take_while(move |it| position(it) <= to)
                .filter(|occurrence| is_definition(occurrence.roles))
                .map(move |occurrence| precise.to_record(repository_id, path, occurrence))
        })
    }

    /// What the name at a place means, or the one right before it.
    ///
    /// Of several names, the one that starts last wins. A name has two meanings if it refers to a field
    /// and to a variable, as `port` in `Server { port }`. The field comes first. Where there is no name,
    /// there is nothing: one nearby says nothing about the place.
    pub(crate) fn precise_symbols_at_location(
        &self,
        repository_id: &str,
        path: &str,
        line: usize,
        column: Option<usize>,
    ) -> Vec<PreciseSymbolRecord> {
        let Some((precise, selected)) = self.occurrence_at(repository_id, path, line, column)
        else {
            return Vec::new();
        };
        let is_local = |symbol| is_local_symbol(precise.symbols.parts(symbol)[0]);
        let other = precise.occurrences_in(path).iter().find(|other| {
            let is_same_place = StoredOccurrence {
                symbol: selected.symbol,
                ..other.unpack(&precise.wide)
            } == selected;
            is_same_place
                && !is_definition(selected.roles)
                && is_selectable(precise, other.symbol)
                && is_local(other.symbol) != is_local(selected.symbol)
        });
        let mut symbols = vec![selected.symbol];
        symbols.extend(other.map(|other| other.symbol));
        symbols.sort_by_key(|symbol| is_local(*symbol));
        let records = symbols.into_iter();
        records
            .filter_map(|symbol| precise.symbol_record(repository_id, symbol))
            .collect()
    }

    fn occurrence_at(
        &self,
        repository_id: &str,
        path: &str,
        line: usize,
        column: Option<usize>,
    ) -> Option<(&PreciseRepository, StoredOccurrence)> {
        let precise = self.part_with_file(repository_id, path)?;
        // Symbol order breaks ties.
        let selected = occurrences_at(precise, path, line, column)
            .filter(|found| is_selectable(precise, found.symbol))
            .min_by_key(|found| (std::cmp::Reverse(found.start_column), found.symbol))?;
        Some((precise, selected))
    }

    /// The names at these columns, if the repository declares nothing that any of them means, as far
    /// as precise data can tell. The columns are in order.
    pub(crate) fn outside_name_at(
        &self,
        repository_id: &str,
        path: &str,
        line: usize,
        columns: &[usize],
    ) -> Option<Vec<PreciseOccurrenceRecord>> {
        let precise = self.part_with_file(repository_id, path)?;
        let is_asked = |found: &StoredOccurrence| {
            let first = columns.partition_point(|column| *column <= found.start_column as usize);
            let next = columns.get(first);
            next.is_some_and(|column| *column <= found.end_column as usize + 1)
        };
        let found = occurrences_at(precise, path, line, None).filter(is_asked);
        let found = found.collect::<Vec<_>>();
        // One place can have two meanings. A field of a Go struct that embeds `net.Conn` is
        // declared there, and refers to a type from outside.
        let mut symbols = found.iter().map(|found| found.symbol).collect::<Vec<_>>();
        symbols.sort_unstable();
        symbols.dedup();
        let is_outside = |symbol: &u32| {
            !is_selectable(precise, *symbol)
                && self.is_outside(repository_id, &precise.symbols.text(*symbol))
        };
        if !symbols.iter().all(is_outside) {
            return None;
        }
        let names = columns.iter().map(|column| {
            let next = found.partition_point(|found| (found.start_column as usize) < *column);
            let name = found[..next].last()?;
            (*column <= name.end_column as usize + 1).then_some(*name)
        });
        let names = names.map(|name| Some(precise.to_record(repository_id, path, name?)));
        names.collect()
    }

    /// The name at a place, if Frigg's own index knows that it does not know what it means.
    pub(crate) fn open_name_at(
        &self,
        repository_id: &str,
        path: &str,
        line: usize,
        column: usize,
    ) -> Option<PreciseOccurrenceRecord> {
        let precise = self.part_with_file(repository_id, path)?;
        let is_open = |found: &StoredOccurrence| {
            let symbol = precise.symbols.parts(found.symbol)[0];
            symbol.starts_with(frigg_scip::OPEN_PREFIX)
        };
        let found = occurrences_at(precise, path, line, Some(column)).find(is_open)?;
        Some(precise.to_record(repository_id, path, found))
    }

    /// Whether a symbol stands for something that nothing in the repository declares. Frigg's own
    /// indexes say so. In those of other tools, it is a symbol of a package that defines nothing.
    /// If its package does define something, only this definition is missing.
    fn is_outside(&self, repository_id: &str, symbol: &str) -> bool {
        if symbol.starts_with(frigg_scip::SYMBOL_PREFIX) {
            return symbol.starts_with(frigg_scip::OUTSIDE_PREFIX);
        }
        let Some(package) = package_of(symbol) else {
            return false;
        };
        let is_defined = |precise: &PreciseRepository, symbol| {
            let positions = precise.symbol_index_by_symbol.range(symbol);
            let mut positions = precise.symbol_index[positions].iter();
            precise.symbol_labels[symbol as usize].is_some()
                || positions.any(|at| is_definition(precise.occurrence(*at).roles))
        };
        !self.precise_parts(repository_id).any(|precise| {
            let mut symbols = precise.symbols.starting_with(package);
            symbols.any(|symbol| is_defined(precise, symbol))
        })
    }

    /// Whether precise data says anything about a file.
    pub(crate) fn has_precise_file(&self, repository_id: &str, path: &str) -> bool {
        self.part_with_file(repository_id, path).is_some()
    }

    /// The languages of all source files with occurrences.
    pub(crate) fn precise_languages(&self, repository_id: &str) -> BTreeSet<SymbolLanguage> {
        self.precise_parts(repository_id)
            .flat_map(|precise| (0..precise.paths.len() as u32).map(|path| precise.paths.get(path)))
            .filter_map(|path| SymbolLanguage::of_names_in(Path::new(path)))
            .collect()
    }

    /// The language of the file that defines a symbol, or that uses one from outside.
    pub(crate) fn language_of_precise_symbol(
        &self,
        repository_id: &str,
        symbol: &str,
    ) -> Option<SymbolLanguage> {
        let place = self
            .precise_definition_occurrence_for_symbol(repository_id, symbol)
            .or_else(|| self.occurrences_of(repository_id, symbol, |_| true).next())?;
        SymbolLanguage::of_names_in(Path::new(&place.path))
    }

    /// Whether a file is in an index that Frigg made itself.
    pub(crate) fn is_file_of_own_index(&self, repository_id: &str, path: &str) -> bool {
        // The first occurrence in the documents of that index is the file itself.
        let precise = self.part_with_file(repository_id, path);
        precise.is_some_and(|precise| {
            let first = precise.occurrences_in(path).first();
            first.is_some_and(|first| is_symbol_of_own_index(&precise.symbols.text(first.symbol)))
        })
    }

    /// Number of places with the name of a symbol that Frigg's own index leaves open. References to
    /// the symbol can be among them. If the symbol is from outside, that is also so where only this
    /// much is known. Other indexes do not tell what they leave out.
    pub(crate) fn open_places_with_name_of(
        &self,
        repository_id: &str,
        target: &PreciseSymbolRecord,
    ) -> Option<usize> {
        let name = &target.display_name;
        let count = |symbol: String| {
            self.occurrences_of(repository_id, &symbol, |_| true)
                .count()
        };
        if let Some(resolver) = resolver_of_outside_name(&target.symbol) {
            return Some(count(resolver.open_symbol(name)) + count(resolver.outside_symbol(name)));
        }
        Some(count(resolver_of_symbol(&target.symbol)?.open_symbol(name)))
    }

    /// The places that [`Self::open_places_with_name_of`] counts, as far as their file has to do with
    /// that of the symbol. None if something else in this index has the same name.
    pub(crate) fn open_places_near(
        &self,
        repository_id: &str,
        target: &PreciseSymbolRecord,
    ) -> Vec<PreciseOccurrenceRecord> {
        let Some(resolver) = resolver_of_symbol(&target.symbol) else {
            return Vec::new();
        };
        let Some(precise) = self.part_with_symbol(repository_id, &target.symbol) else {
            return Vec::new();
        };
        let open = resolver.open_symbol(&target.display_name);
        let open = precise.positions_of(&open);
        let has_same_name = |symbol| {
            precise
                .symbol_record(repository_id, symbol)
                .is_some_and(|other| {
                    other.display_name == target.display_name
                        && other.symbol != target.symbol
                        && !is_local_symbol(&other.symbol)
                })
        };
        let mut same_names = precise.symbols_maybe_named(&target.display_name);
        if open.is_empty() || same_names.any(has_same_name) {
            return Vec::new();
        }
        let mut is_near = precise.files_near(&target.symbol);
        let open = open.iter().filter(|position| is_near(**position));
        open.map(|position| precise.occurrence_record(repository_id, *position))
            .collect()
    }

    /// Outgoing precise relationships from a SCIP symbol (definition/reference/implementation/…).
    pub fn precise_relationships_from_symbol(
        &self,
        repository_id: &str,
        from_symbol: &str,
    ) -> Vec<PreciseRelationshipRecord> {
        let Some(precise) = self.part_with_symbol(repository_id, from_symbol) else {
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
        let Some(precise) = self.part_with_symbol(repository_id, to_symbol) else {
            return Vec::new();
        };
        precise
            .relationships_to(to_symbol)
            .filter(|relationship| kinds.contains(&relationship.kind))
            .map(|relationship| precise.relationship_record(repository_id, relationship))
            .collect()
    }

    /// All precise symbols matching a navigation query, ordered by match quality then symbol id.
    pub fn matching_precise_symbols_for_navigation(
        &self,
        repository_id: &str,
        symbol_query: &str,
        fallback_symbol_name: &str,
    ) -> Vec<PreciseSymbolRecord> {
        let mut ranked = self
            .precise_parts(repository_id)
            .flat_map(|precise| {
                ranked_navigation_symbols(precise, symbol_query, fallback_symbol_name).map(
                    move |(rank, symbol)| (rank, precise.symbols.parts(symbol), symbol, precise),
                )
            })
            .collect::<Vec<_>>();
        // A variable in some file is less likely meant than a symbol that other files can use.
        ranked
            .sort_unstable_by_key(|(rank, parts, _, _)| (*rank, is_local_symbol(parts[0]), *parts));
        ranked
            .into_iter()
            .filter_map(|(_, _, symbol, precise)| precise.symbol_record(repository_id, symbol))
            .collect()
    }
}

/// Whether an index that Frigg made itself declares a symbol.
pub(crate) fn is_symbol_of_own_index(symbol: &str) -> bool {
    resolver_of_symbol(symbol).is_some()
}

/// Whether a symbol stands for places that an index that Frigg made itself leaves open.
pub(crate) fn is_open_in_own_index(symbol: &str) -> bool {
    symbol.starts_with(frigg_scip::OPEN_PREFIX)
}

/// The start of a symbol up to the name of its package. The version is left out, because two uses
/// can have different ones.
fn package_of(symbol: &str) -> Option<&str> {
    let mut spaces = 0;
    let mut bytes = symbol.bytes().enumerate().peekable();
    while let Some((at, byte)) = bytes.next() {
        // Two spaces are one in a name.
        if byte == b' ' && bytes.next_if(|(_, next)| *next == b' ').is_none() {
            spaces += 1;
            if spaces == 3 {
                return Some(&symbol[..=at]);
            }
        }
    }
    None
}

/// The occurrences of names at a place, or right before it.
fn occurrences_at<'g>(
    precise: &'g PreciseRepository,
    path: &str,
    line: usize,
    column: Option<usize>,
) -> impl Iterator<Item = StoredOccurrence> + use<'g> {
    let is_there = move |occurrence: &StoredOccurrence| {
        let [start, end] = [occurrence.start_column, occurrence.end_column];
        let columns = start as usize + 1..=end as usize + 1;
        // Names are in one line. A module can have its whole file as its definition, or an empty range
        // at the start of it.
        occurrence.start_line == occurrence.end_line
            && start < end
            && occurrence.start_line as usize + 1 == line
            && column.is_none_or(|column| columns.contains(&column))
    };
    precise
        .occurrences_in(path)
        .iter()
        .map(|item| item.unpack(&precise.wide))
        .filter(is_there)
}

/// Whether a symbol says what a name means. That of an open place does not.
fn is_selectable(precise: &PreciseRepository, symbol: u32) -> bool {
    precise.symbol_labels[symbol as usize].is_some()
        || is_local_symbol(precise.symbols.parts(symbol)[0])
}

pub(super) fn is_definition(roles: u32) -> bool {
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
            &precise.symbols.text(symbol),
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
