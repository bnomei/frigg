//! Compact storage for the precise SCIP data of one repository.
//!
//! Records refer to paths, symbols, and labels by number. Numbers follow string order, so sorting
//! and comparing numbers gives the order that callers see. Everything is a sorted array: one
//! occurrence takes 24 bytes plus 4 bytes in the symbol index, and lookups are binary searches.

use rayon::prelude::*;

use super::string_table::StringTable;
use super::*;

/// One occurrence. Lines and columns count from zero as in SCIP, and the field order is the order
/// of occurrences within a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct StoredOccurrence {
    pub start_line: u32,
    pub start_column: u32,
    pub end_line: u32,
    pub end_column: u32,
    pub symbol: u32,
    pub roles: u32,
}

impl StoredOccurrence {
    /// A file holds one occurrence per range and symbol.
    pub(super) fn is_same_site(&self, other: &Self) -> bool {
        Self { roles: 0, ..*self } == Self { roles: 0, ..*other }
    }
}

/// One relationship, in the order of the relationship list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct StoredRelationship {
    pub from: u32,
    pub to: u32,
    pub kind: PreciseRelationshipKind,
}

/// Label numbers of a symbol that has symbol information.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct SymbolLabels {
    pub display_name: u32,
    pub kind: u32,
}

/// Symbol information as the document at `path` gives it.
#[derive(Debug, Clone, Copy)]
pub(super) struct SymbolDescription {
    pub path: u32,
    pub symbol: u32,
    pub labels: SymbolLabels,
}

/// Lists of consecutive array positions, one list per number.
#[derive(Debug, Clone, Default)]
pub(super) struct Partition {
    ends: Vec<u32>,
}

impl Partition {
    pub(super) fn from_ends(ends: Vec<u32>) -> Self {
        Self { ends }
    }

    pub(super) fn ends(&self) -> &[u32] {
        &self.ends
    }

    pub(super) fn range(&self, id: u32) -> std::ops::Range<usize> {
        let id = id as usize;
        let start = if id == 0 { 0 } else { self.ends[id - 1] };
        start as usize..self.ends[id] as usize
    }

    /// The list that contains `position`.
    fn owner(&self, position: u32) -> u32 {
        self.ends.partition_point(|end| *end <= position) as u32
    }
}

/// Precise data of one repository, ready to query.
#[derive(Debug, Clone, Default)]
pub(super) struct PreciseRepository {
    pub paths: StringTable,
    /// Every symbol string, including those that only appear in occurrences or relationships.
    pub symbols: StringTable,
    /// Display names and kinds.
    pub labels: StringTable,
    /// By symbol; `None` for symbols without symbol information.
    pub symbol_labels: Vec<Option<SymbolLabels>>,
    /// Local symbols of every document, sorted by path and symbol. `symbol_labels` holds only one
    /// description per number, whichever document it came from.
    pub local_descriptions: Vec<SymbolDescription>,
    /// Sorted by path, then by [`StoredOccurrence`] order.
    pub occurrences: Vec<StoredOccurrence>,
    pub occurrences_by_path: Partition,
    /// Positions in `occurrences`, grouped by symbol and ascending within a symbol.
    pub symbol_index: Vec<u32>,
    pub symbol_index_by_symbol: Partition,
    /// Sorted and distinct.
    pub relationships: Vec<StoredRelationship>,
    /// Positions in `relationships`, sorted by target symbol, then source symbol and kind.
    pub relationships_by_target: Vec<u32>,
    /// Pairs of [`name_hash`] and symbol, sorted. Every symbol with symbol information is listed
    /// under its display name and its [`symbol_tail`].
    pub symbols_by_name: Vec<(u32, u32)>,
}

/// The same for names that differ only in ASCII case (FNV-1a over the lowercase bytes).
fn name_hash(name: &str) -> u32 {
    name.bytes().fold(0x811c_9dc5, |hash, byte| {
        (hash ^ u32::from(byte.to_ascii_lowercase())).wrapping_mul(0x0100_0193)
    })
}

/// The last identifier in the text of a symbol.
pub(super) fn symbol_tail(symbol: &str) -> &str {
    precise_navigation_identifier(symbol).unwrap_or(symbol)
}

impl PreciseRepository {
    /// Rebuilds the indexes from the sorted arrays.
    pub(super) fn rebuild_indexes(&mut self) {
        let mut ends = vec![0u32; self.symbols.len()];
        for occurrence in &self.occurrences {
            ends[occurrence.symbol as usize] += 1;
        }
        let mut total = 0;
        for end in &mut ends {
            let count = *end;
            *end = total;
            total += count;
        }
        // `ends` holds the start of each list here; filling a list moves it to the end.
        self.symbol_index = vec![0; self.occurrences.len()];
        for (position, occurrence) in self.occurrences.iter().enumerate() {
            let next = &mut ends[occurrence.symbol as usize];
            self.symbol_index[*next as usize] = position as u32;
            *next += 1;
        }
        self.symbol_index_by_symbol = Partition::from_ends(ends);

        self.relationships_by_target = (0..self.relationships.len() as u32).collect();
        self.relationships_by_target.sort_unstable_by_key(|index| {
            let relationship = self.relationships[*index as usize];
            (relationship.to, relationship.from, relationship.kind)
        });

        let mut symbols_by_name = self
            .symbol_labels
            .par_iter()
            .enumerate()
            .filter_map(|(symbol, labels)| Some((symbol as u32, (*labels)?)))
            .flat_map_iter(|(symbol, labels)| {
                let display_name = self.labels.get(labels.display_name);
                let tail = symbol_tail(self.symbols.get(symbol));
                [display_name, tail].map(|name| (name_hash(name), symbol))
            })
            .collect::<Vec<_>>();
        symbols_by_name.par_sort_unstable();
        symbols_by_name.dedup();
        symbols_by_name.shrink_to_fit();
        self.symbols_by_name = symbols_by_name;
    }

    /// Every symbol whose display name or tail equals `name` apart from ASCII case. A few others
    /// can be among them, because only hashes are compared.
    pub(super) fn symbols_maybe_named(&self, name: &str) -> impl Iterator<Item = u32> {
        let hash = name_hash(name);
        let start = self
            .symbols_by_name
            .partition_point(|(other, _)| *other < hash);
        self.symbols_by_name[start..]
            .iter()
            .take_while(move |(other, _)| *other == hash)
            .map(|(_, symbol)| *symbol)
    }

    pub(super) fn symbol_record(
        &self,
        repository_id: &str,
        symbol: u32,
    ) -> Option<PreciseSymbolRecord> {
        let labels = self.symbol_labels[symbol as usize]?;
        Some(PreciseSymbolRecord {
            repository_id: repository_id.to_owned(),
            symbol: self.symbols.get(symbol).to_owned(),
            display_name: self.labels.get(labels.display_name).to_owned(),
            kind: self.labels.get(labels.kind).to_owned(),
        })
    }

    /// Display name and kind that the document at `path` gives one of its local symbols.
    pub(super) fn local_name_and_kind(&self, path: &str, symbol: u32) -> (&str, &str) {
        let descriptions = &self.local_descriptions;
        self.paths
            .find(path)
            .and_then(|path| {
                descriptions
                    .binary_search_by_key(&(path, symbol), |item| (item.path, item.symbol))
                    .ok()
            })
            .map_or(("", "unknown"), |index| {
                let labels = descriptions[index].labels;
                (
                    self.labels.get(labels.display_name),
                    self.labels.get(labels.kind),
                )
            })
    }

    /// Numbers and display names of the symbols that have symbol information, in symbol order.
    pub(super) fn described_symbols(&self) -> impl Iterator<Item = (u32, &str)> {
        self.symbol_labels
            .iter()
            .enumerate()
            .filter_map(|(symbol, labels)| {
                Some((symbol as u32, self.labels.get((*labels)?.display_name)))
            })
    }

    /// Positions of the occurrences of a symbol, ordered by path and range.
    pub(super) fn positions_of(&self, symbol: &str) -> &[u32] {
        self.symbols.find(symbol).map_or(&[], |symbol| {
            &self.symbol_index[self.symbol_index_by_symbol.range(symbol)]
        })
    }

    pub(super) fn occurrence_record(
        &self,
        repository_id: &str,
        position: u32,
    ) -> PreciseOccurrenceRecord {
        let path = self.occurrences_by_path.owner(position);
        self.to_record(
            repository_id,
            self.paths.get(path),
            &self.occurrences[position as usize],
        )
    }

    /// Occurrences in one file, ordered by range and symbol.
    pub(super) fn occurrences_in(&self, path: &str) -> &[StoredOccurrence] {
        self.paths.find(path).map_or(&[], |path| {
            &self.occurrences[self.occurrences_by_path.range(path)]
        })
    }

    pub(super) fn to_record(
        &self,
        repository_id: &str,
        path: &str,
        occurrence: &StoredOccurrence,
    ) -> PreciseOccurrenceRecord {
        let one_based = |value: u32| value as usize + 1;
        PreciseOccurrenceRecord {
            repository_id: repository_id.to_owned(),
            path: path.to_owned(),
            symbol: self.symbols.get(occurrence.symbol).to_owned(),
            range: PreciseRange {
                start_line: one_based(occurrence.start_line),
                start_column: one_based(occurrence.start_column),
                end_line: one_based(occurrence.end_line),
                end_column: one_based(occurrence.end_column),
            },
            symbol_roles: occurrence.roles,
        }
    }

    /// Relationships that start at a symbol, ordered by target and kind.
    pub(super) fn relationships_from(&self, symbol: &str) -> &[StoredRelationship] {
        let Some(from) = self.symbols.find(symbol) else {
            return &[];
        };
        let start = self.relationships.partition_point(|item| item.from < from);
        let length = self.relationships[start..].partition_point(|item| item.from == from);
        &self.relationships[start..start + length]
    }

    /// Relationships that point at a symbol, ordered by source and kind.
    pub(super) fn relationships_to(
        &self,
        symbol: &str,
    ) -> impl Iterator<Item = &StoredRelationship> {
        let positions = self.symbols.find(symbol).map_or(&[][..], |to| {
            let target = |index: &u32| self.relationships[*index as usize].to;
            let rest = &self.relationships_by_target;
            let start = rest.partition_point(|index| target(index) < to);
            let length = rest[start..].partition_point(|index| target(index) == to);
            &rest[start..start + length]
        });
        positions
            .iter()
            .map(|index| &self.relationships[*index as usize])
    }

    pub(super) fn relationship_record(
        &self,
        repository_id: &str,
        relationship: &StoredRelationship,
    ) -> PreciseRelationshipRecord {
        PreciseRelationshipRecord {
            repository_id: repository_id.to_owned(),
            from_symbol: self.symbols.get(relationship.from).to_owned(),
            to_symbol: self.symbols.get(relationship.to).to_owned(),
            kind: relationship.kind,
        }
    }
}
