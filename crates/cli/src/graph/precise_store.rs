//! Compact per-repository SCIP storage. Path and symbol ids preserve lexical order so
//! binary searches and merges can compare ids without reconstructing strings.

use std::collections::HashSet;

use rayon::prelude::*;

use super::precise_graph::is_definition;
use super::string_table::{Interner, StringTable, TableFull};
use super::symbol_table::SymbolTable;
use super::*;

/// Field order defines the sort order within a file. Coordinates remain zero-based until lookup.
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

/// Single-line names with read and definition bits usually fit inline. A set high bit
/// instead indexes `wide` for larger ranges or other roles.
#[derive(Debug, Clone, Copy)]
pub(super) struct PackedOccurrence {
    pub symbol: u32,
    place: u32,
}

pub(super) type WidePlace = [u32; 5];

impl PackedOccurrence {
    const WIDE: u32 = 1 << 31;

    pub(super) fn pack(
        item: StoredOccurrence,
        wide: &mut Vec<WidePlace>,
    ) -> Result<Self, TableFull> {
        let StoredOccurrence {
            start_line,
            start_column,
            end_line,
            end_column,
            symbol,
            roles,
        } = item;
        let length = end_column.wrapping_sub(start_column);
        // From high to low: line (14 bits), column (9), length (6), read and definition (2).
        let place = if start_line == end_line
            && start_line < 1 << 14
            && start_column < 1 << 9
            && length < 1 << 6
            && roles & !9 == 0
        {
            (start_line << 17) | (start_column << 8) | (length << 2) | (roles >> 2) | (roles & 1)
        } else {
            let number = wide.len() as u32;
            if number >= Self::WIDE {
                return Err(TableFull);
            }
            wide.push([start_line, start_column, end_line, end_column, roles]);
            Self::WIDE | number
        };
        Ok(Self { symbol, place })
    }

    pub(super) fn unpack(self, wide: &[WidePlace]) -> StoredOccurrence {
        let place = self.place;
        let [start_line, start_column, end_line, end_column, roles] = if place & Self::WIDE == 0 {
            let line = place >> 17;
            let column = (place >> 8) & 511;
            let length = (place >> 2) & 63;
            [
                line,
                column,
                line,
                column + length,
                ((place & 2) << 2) | (place & 1),
            ]
        } else {
            wide[(place ^ Self::WIDE) as usize]
        };
        StoredOccurrence {
            start_line,
            start_column,
            end_line,
            end_column,
            symbol: self.symbol,
            roles,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct StoredRelationship {
    pub from: u32,
    pub to: u32,
    pub kind: PreciseRelationshipKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct SymbolLabels {
    pub display_name: u32,
    pub kind: u32,
}

/// Groups consecutive array positions by owner using exclusive end offsets.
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

    fn owner(&self, position: u32) -> u32 {
        self.ends.partition_point(|end| *end <= position) as u32
    }
}

#[derive(Debug, Clone, Default)]
pub(super) struct PreciseRepository {
    pub paths: StringTable,
    /// Every symbol string, including those that only appear in occurrences or relationships.
    pub symbols: SymbolTable,
    /// Display names and kinds.
    pub labels: StringTable,
    /// By symbol; `None` for symbols without symbol information.
    pub symbol_labels: Vec<Option<SymbolLabels>>,
    /// Sorted by path, then by [`StoredOccurrence`] order.
    pub occurrences: Vec<PackedOccurrence>,
    pub wide: Vec<WidePlace>,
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

/// FNV-1a over ASCII-folded bytes groups case-insensitive candidates.
fn name_hash(name: &str) -> u32 {
    name.bytes().fold(0x811c_9dc5, |hash, byte| {
        (hash ^ u32::from(byte.to_ascii_lowercase())).wrapping_mul(0x0100_0193)
    })
}

pub(super) fn symbol_tail(symbol: &str) -> &str {
    precise_navigation_identifier(symbol).unwrap_or(symbol)
}

impl PreciseRepository {
    pub(super) fn heap_bytes(&self) -> usize {
        self.paths.heap_bytes()
            + self.symbols.heap_bytes()
            + self.labels.heap_bytes()
            + size_of_val(self.symbol_labels.as_slice())
            + size_of_val(self.occurrences.as_slice())
            + size_of_val(self.wide.as_slice())
            + size_of_val(self.occurrences_by_path.ends())
            + size_of_val(self.symbol_index.as_slice())
            + size_of_val(self.symbol_index_by_symbol.ends())
            + size_of_val(self.relationships.as_slice())
            + size_of_val(self.relationships_by_target.as_slice())
            + size_of_val(self.symbols_by_name.as_slice())
    }

    /// Compare labels and outgoing relationships by text because ids are table-local.
    fn describes_alike(&self, symbol: u32, other: &Self) -> bool {
        let name = self.symbols.text(symbol);
        let labels = |data: &Self, symbol: u32| {
            let labels = data.symbol_labels[symbol as usize]?;
            let texts = [labels.display_name, labels.kind];
            Some(texts.map(|label| data.labels.get(label).to_owned()))
        };
        let related = |data: &Self| {
            let related = data.relationships_from(&name).iter();
            let related = related.map(|item| (data.symbols.text(item.to), item.kind));
            related.collect::<Vec<_>>()
        };
        let in_other = other.symbols.find(&name);
        labels(self, symbol) == in_other.and_then(|symbol| labels(other, symbol))
            && related(self) == related(other)
    }

    /// `newer` must contain only new and replacement documents. Omitted `outdated` paths
    /// are deletions. Each document must define every symbol it describes.
    ///
    /// Merges occurrences in place and retains unused strings. `None` requests a reload,
    /// notably when a changed symbol also has definitions in untouched documents whose
    /// contributions cannot be reconstructed from the merged description.
    pub(super) fn with_documents_of(
        mut self,
        newer: &Self,
        outdated: &HashSet<String>,
    ) -> Option<Self> {
        let mut is_outdated = vec![false; self.paths.len()];
        for path in outdated {
            is_outdated[self.paths.find(path)? as usize] = true;
        }
        let mut outdated_symbols = HashSet::new();
        for (path, _) in (0..).zip(&is_outdated).filter(|(_, outdated)| **outdated) {
            let occurrences = self.occurrences[self.occurrences_by_path.range(path)].iter();
            let defined = occurrences.filter(|item| is_definition(item.unpack(&self.wide).roles));
            outdated_symbols.extend(defined.map(|item| item.symbol));
        }
        let described = newer.described_symbols();
        let described = described.map(|(symbol, _)| newer.symbols.text(symbol));
        outdated_symbols.extend(described.filter_map(|symbol| self.symbols.find(&symbol)));
        outdated_symbols.retain(|symbol| !self.describes_alike(*symbol, newer));
        let is_defined_elsewhere = |symbol: &u32| {
            let positions = &self.symbol_index[self.symbol_index_by_symbol.range(*symbol)];
            positions.iter().any(|position| {
                is_definition(self.occurrence(*position).roles)
                    && !is_outdated[self.occurrences_by_path.owner(*position) as usize]
            })
        };
        if outdated_symbols.iter().any(is_defined_elsewhere) {
            return None;
        }

        // Release secondary indexes before allocating the merge tables.
        self.symbol_index = Vec::new();
        self.relationships_by_target = Vec::new();
        self.symbols_by_name = Vec::new();
        let [path_numbers, newer_path_numbers] = self.paths.merge(&newer.paths).ok()?;
        let [symbol_numbers, newer_symbol_numbers] = self.symbols.merge(&newer.symbols).ok()?;
        let mut newer_of_path = vec![None; self.paths.len()];
        for (number, path) in (0..).zip(&newer_path_numbers) {
            newer_of_path[*path as usize] = Some(newer.occurrences_by_path.range(number));
        }

        // Compact retained occurrences in path order before reserving space for replacements.
        let mut wide = Vec::new();
        let mut own_of_path = vec![0..0; self.paths.len()];
        let mut end = 0;
        for (number, path) in (0..).zip(&path_numbers) {
            if is_outdated[number as usize] {
                continue;
            }
            let range = self.occurrences_by_path.range(number);
            for occurrence in &mut self.occurrences[range.clone()] {
                if occurrence.place & PackedOccurrence::WIDE != 0 {
                    *occurrence =
                        PackedOccurrence::pack(occurrence.unpack(&self.wide), &mut wide).ok()?;
                }
                occurrence.symbol = symbol_numbers[occurrence.symbol as usize];
            }
            let start = end;
            end += range.len();
            self.occurrences.copy_within(range, start);
            own_of_path[*path as usize] = start..end;
        }
        // Fill from the end to avoid overwriting retained occurrences still waiting to move.
        self.occurrences.truncate(end);
        self.occurrences.reserve_exact(newer.occurrences.len());
        self.occurrences.extend_from_slice(&newer.occurrences);
        let mut end = self.occurrences.len();
        let mut path_ends = vec![0; self.paths.len()];
        for (path, own) in own_of_path.into_iter().enumerate().rev() {
            path_ends[path] = u32::try_from(end).ok()?;
            if let Some(range) = newer_of_path[path].take() {
                let start = end - range.len();
                let places = self.occurrences[start..end].iter_mut();
                for (place, occurrence) in places.zip(&newer.occurrences[range]) {
                    *place =
                        PackedOccurrence::pack(occurrence.unpack(&newer.wide), &mut wide).ok()?;
                    place.symbol = newer_symbol_numbers[occurrence.symbol as usize];
                }
                end = start;
            } else {
                let start = end - own.len();
                self.occurrences.copy_within(own, start);
                end = start;
            }
        }
        self.wide = wide;
        self.occurrences_by_path = Partition::from_ends(path_ends);

        let mut labels = Interner::new(std::mem::take(&mut self.labels));
        let mut symbol_labels = vec![None; self.symbols.len()];
        for (number, own) in (0..).zip(&self.symbol_labels) {
            if !outdated_symbols.contains(&number) {
                symbol_labels[symbol_numbers[number as usize] as usize] = *own;
            }
        }
        for (symbol, added) in newer_symbol_numbers.iter().zip(&newer.symbol_labels) {
            if let Some(added) = added {
                let mut label = |label| labels.intern(newer.labels.get(label)).ok();
                symbol_labels[*symbol as usize] = Some(SymbolLabels {
                    display_name: label(added.display_name)?,
                    kind: label(added.kind)?,
                });
            }
        }
        self.symbol_labels = symbol_labels;
        self.labels = labels.into_table();

        let renumbered = |item: &StoredRelationship, numbers: &[u32]| StoredRelationship {
            from: numbers[item.from as usize],
            to: numbers[item.to as usize],
            kind: item.kind,
        };
        self.relationships.retain_mut(|item| {
            let is_true = !outdated_symbols.contains(&item.from);
            *item = renumbered(item, &symbol_numbers);
            is_true
        });
        let added = newer.relationships.iter();
        let added = added.map(|item| renumbered(item, &newer_symbol_numbers));
        self.relationships.extend(added);
        self.relationships.sort();
        self.relationships.dedup();
        self.rebuild_indexes();
        Some(self)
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
            .map_init(String::new, |text, (symbol, labels)| {
                let display_name = self.labels.get(labels.display_name);
                text.clear();
                text.extend(self.symbols.parts(symbol));
                let tail = symbol_tail(text);
                [display_name, tail].map(|name| (name_hash(name), symbol))
            })
            .flatten_iter()
            .collect::<Vec<_>>();
        symbols_by_name.par_sort_unstable();
        symbols_by_name.dedup();
        symbols_by_name.shrink_to_fit();
        self.symbols_by_name = symbols_by_name;
    }

    /// Candidates by case-insensitive display name or tail. Verify names after hash lookup.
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

    /// Only file-qualified locals can lack metadata. Their fallback display name is the
    /// document-local id, such as `local 3`.
    pub(super) fn symbol_record(
        &self,
        repository_id: &str,
        symbol: u32,
    ) -> Option<PreciseSymbolRecord> {
        let text = self.symbols.text(symbol);
        let file = local_symbol_file(&text);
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
            display_name: display_name.to_owned(),
            symbol: text,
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

    /// Accepts unresolved sites in the first definition file or files that reference it
    /// through at most one intermediate file. Any definition in a file can establish a link.
    fn nearby_files(&self, symbol: u32) -> impl FnMut(u32) -> bool {
        let in_file = |file| self.occurrences_by_path.range(file);
        let defined_in = move |file| {
            let occurrences = self.occurrences[in_file(file)].iter();
            let defined = occurrences.filter(|place| is_definition(place.unpack(&self.wide).roles));
            defined.map(|place| place.symbol)
        };
        let places_of = |symbol| {
            let positions = &self.symbol_index[self.symbol_index_by_symbol.range(symbol)];
            positions.iter().copied()
        };

        let mut users = vec![false; self.paths.len()];
        if let Some(own) =
            places_of(symbol).find(|&place| is_definition(self.occurrence(place).roles))
        {
            let own = self.occurrences_by_path.owner(own);
            users[own as usize] = true;
            // Repeated definitions share one occurrence list.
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
        move |file| {
            *seen.entry(file).or_insert_with(|| {
                users[file as usize]
                    || self.occurrences[in_file(file)]
                        .iter()
                        .any(|place| is_defined_by_user[place.symbol as usize])
            })
        }
    }

    pub(super) fn guess_candidates_for(
        &self,
        symbol: u32,
        unique: bool,
        marker: Option<u32>,
    ) -> impl FnMut(u32) -> bool {
        let mut nearby = unique.then(|| self.nearby_files(symbol));
        move |position| {
            let file = self.occurrences_by_path.owner(position);
            let places = &self.occurrences[self.occurrences_by_path.range(file)];
            let site = StoredOccurrence {
                symbol,
                roles: 0,
                ..self.occurrence(position)
            };
            let contains = |needle| {
                places
                    .binary_search_by_key(&needle, |place| StoredOccurrence {
                        roles: 0,
                        ..place.unpack(&self.wide)
                    })
                    .is_ok()
            };
            // A hint applies to this open name alone, not its file or even its whole line.
            let hinted = |symbol| {
                contains(StoredOccurrence {
                    symbol,
                    end_line: site.start_line,
                    end_column: site.start_column,
                    ..site
                })
            };
            // A union can resolve to this symbol and still be open for another arm. Keep
            // the marker for coverage, but never guess the same symbol at that exact range.
            (nearby.as_mut().is_some_and(|near| near(file)) || marker.is_some_and(hinted))
                && !contains(site)
        }
    }

    pub(super) fn occurrence(&self, position: u32) -> StoredOccurrence {
        self.occurrences[position as usize].unpack(&self.wide)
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
            self.occurrence(position),
        )
    }

    /// Occurrences in one file, ordered by range and symbol.
    pub(super) fn occurrences_in(&self, path: &str) -> &[PackedOccurrence] {
        self.paths.find(path).map_or(&[], |path| {
            &self.occurrences[self.occurrences_by_path.range(path)]
        })
    }

    pub(super) fn to_record(
        &self,
        repository_id: &str,
        path: &str,
        occurrence: StoredOccurrence,
    ) -> PreciseOccurrenceRecord {
        let one_based = |value: u32| value as usize + 1;
        PreciseOccurrenceRecord {
            repository_id: repository_id.to_owned(),
            path: path.to_owned(),
            symbol: self.symbols.text(occurrence.symbol),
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
            from_symbol: self.symbols.text(relationship.from),
            to_symbol: self.symbols.text(relationship.to),
            kind: relationship.kind,
        }
    }
}
