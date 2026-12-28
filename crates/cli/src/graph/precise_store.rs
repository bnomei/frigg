//! Compact storage for the precise SCIP data of one repository.
//!
//! Records refer to paths, symbols, and labels by number. Numbers follow string order, so sorting
//! and comparing numbers gives the order that callers see. Everything is a sorted array: one
//! occurrence takes 24 bytes plus 4 bytes in the symbol index, and lookups are binary searches.

use rayon::prelude::*;

use super::precise_graph::is_definition;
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
    pub(super) fn heap_bytes(&self) -> usize {
        [&self.paths, &self.symbols, &self.labels]
            .map(StringTable::heap_bytes)
            .iter()
            .sum::<usize>()
            + size_of_val(self.symbol_labels.as_slice())
            + size_of_val(self.occurrences.as_slice())
            + size_of_val(self.occurrences_by_path.ends())
            + size_of_val(self.symbol_index.as_slice())
            + size_of_val(self.symbol_index_by_symbol.ends())
            + size_of_val(self.relationships.as_slice())
            + size_of_val(self.relationships_by_target.as_slice())
            + size_of_val(self.symbols_by_name.as_slice())
    }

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

    /// The symbol, or `None` without symbol information. Local symbols do not need any, and one
    /// without a name is called `local 3`, as in its file.
    pub(super) fn symbol_record(
        &self,
        repository_id: &str,
        symbol: u32,
    ) -> Option<PreciseSymbolRecord> {
        let text = self.symbols.get(symbol);
        let file = local_symbol_file(text);
        let (mut display_name, kind) = match self.symbol_labels[symbol as usize] {
            Some(labels) => (
                self.labels.get(labels.display_name),
                self.labels.get(labels.kind),
            ),
            None if file.is_some() => ("", "unknown"),
            None => return None,
        };
        if let Some(file) = file
            && display_name.is_empty()
        {
            display_name = &text["local :".len() + file.len()..];
        }
        Some(PreciseSymbolRecord {
            repository_id: repository_id.to_owned(),
            symbol: text.to_owned(),
            display_name: display_name.to_owned(),
            kind: kind.to_owned(),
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

    /// Tells whether the file of an occurrence is that of a symbol, or uses it directly or over one
    /// other file. A file uses another one if it refers to something that is defined there.
    pub(super) fn files_near(&self, symbol: &str) -> impl FnMut(u32) -> bool {
        let in_file = |file| self.occurrences_by_path.range(file);
        let defined_in = move |file| {
            let occurrences = self.occurrences[in_file(file)].iter();
            let defined = occurrences.filter(|place| is_definition(place.roles));
            defined.map(|place| place.symbol)
        };
        let places_of = |symbol| {
            let positions = &self.symbol_index[self.symbol_index_by_symbol.range(symbol)];
            positions.iter().copied()
        };

        let mut users = vec![false; self.paths.len()];
        let own = self.positions_of(symbol).iter();
        let mut own = own.filter(|place| is_definition(self.occurrences[**place as usize].roles));
        if let Some(own) = own.next() {
            let own = self.occurrences_by_path.owner(*own);
            users[own as usize] = true;
            // A symbol can have many definitions in one file, and all of them have the same places.
            let mut defined = defined_in(own).collect::<Vec<_>>();
            defined.sort_unstable();
            defined.dedup();
            for place in defined.into_iter().flat_map(places_of) {
                users[self.occurrences_by_path.owner(place) as usize] = true;
            }
        }
        let mut is_defined_by_user = vec![false; self.symbols.len()];
        for file in (0..users.len() as u32).filter(|file| users[*file as usize]) {
            for symbol in defined_in(file) {
                is_defined_by_user[symbol as usize] = true;
            }
        }
        let mut seen = BTreeMap::new();
        move |position| {
            let file = self.occurrences_by_path.owner(position);
            *seen.entry(file).or_insert_with(|| {
                let mut places = self.occurrences[in_file(file)].iter();
                users[file as usize]
                    || places.any(|place| is_defined_by_user[place.symbol as usize])
            })
        }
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
