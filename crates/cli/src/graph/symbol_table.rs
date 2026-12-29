//! A symbol can repeat its file path thousands of times, as in `local src/main.rs:local 7`.
//! Keep two string numbers instead. Both the path and the rest can be shared across symbols.

use rustc_hash::FxHashMap;

use super::is_local_symbol;
use super::string_table::{Interner, StringTable, TableFull};

/// Split after the *first* separator, keeping it in the prefix. If a symbol starts with a
/// complete prefix, it splits there too. So pairs sort exactly as the original strings do,
/// even if a path contains separators or is the start of another path.
fn split(symbol: &str) -> [&str; 2] {
    let separator = if is_local_symbol(symbol) { ":" } else { "`/" };
    let suffix = symbol.split_once(separator).map_or("", |(_, rest)| rest);
    [&symbol[..symbol.len() - suffix.len()], suffix]
}

#[derive(Debug, Clone, Default)]
pub(super) struct SymbolTable {
    parts: StringTable,
    keys: Vec<[u32; 2]>,
}

impl SymbolTable {
    pub(super) fn len(&self) -> usize {
        self.keys.len()
    }

    pub(super) fn heap_bytes(&self) -> usize {
        self.parts.heap_bytes() + self.keys.capacity() * size_of::<[u32; 2]>()
    }

    pub(super) fn parts(&self, id: u32) -> [&str; 2] {
        self.keys[id as usize].map(|part| self.parts.get(part))
    }

    pub(super) fn text(&self, id: u32) -> String {
        self.parts(id).concat()
    }

    pub(super) fn find(&self, value: &str) -> Option<u32> {
        let [prefix, suffix] = split(value);
        let key = [self.parts.find(prefix)?, self.parts.find(suffix)?];
        self.keys.binary_search(&key).ok().map(|id| id as u32)
    }

    pub(super) fn starting_with<'t>(&'t self, start: &'t str) -> impl Iterator<Item = u32> + 't {
        let pair = split(start);
        let first = self
            .keys
            .partition_point(|key| key.map(|part| self.parts.get(part)) < pair);
        (first as u32..self.len() as u32).take_while(move |id| {
            let [prefix, suffix] = self.parts(*id);
            prefix.starts_with(start)
                || start
                    .strip_prefix(prefix)
                    .is_some_and(|rest| suffix.starts_with(rest))
        })
    }

    /// As in `StringTable::merge`, the old and new numbers both follow string order. So once the
    /// parts have their new numbers, the two lists of pairs can be merged without sorting again.
    pub(super) fn merge(&mut self, other: &Self) -> Result<[Vec<u32>; 2], TableFull> {
        let [own, added] = self.parts.merge(&other.parts)?;
        let mut keys = Vec::with_capacity(self.len() + other.len());
        let mut left = Vec::with_capacity(self.len());
        let mut right = Vec::with_capacity(other.len());
        let mut rest = self
            .keys
            .iter()
            .map(|pair| pair.map(|id| own[id as usize]))
            .peekable();
        for pair in &other.keys {
            let pair = pair.map(|id| added[id as usize]);
            while let Some(key) = rest.next_if(|key| *key < pair) {
                left.push(keys.len() as u32);
                keys.push(key);
            }
            if rest.next_if_eq(&pair).is_some() {
                left.push(keys.len() as u32);
            }
            right.push(keys.len() as u32);
            keys.push(pair);
        }
        for key in rest {
            left.push(keys.len() as u32);
            keys.push(key);
        }
        u32::try_from(keys.len()).map_err(|_| TableFull)?;
        self.keys = keys;
        Ok([left, right])
    }
}

/// Split in the parallel part of loading, so the serial part gets the pieces already hashed.
pub(super) struct DocumentSymbols {
    parts: Interner,
    keys: Vec<[u32; 2]>,
}

impl DocumentSymbols {
    pub(super) fn new(symbols: Interner) -> Result<Self, TableFull> {
        let mut parts = Interner::default();
        let mut keys = Vec::with_capacity(symbols.len());
        for id in 0..symbols.len() as u32 {
            let [prefix, suffix] = split(symbols.get(id));
            keys.push([parts.intern(prefix)?, parts.intern(suffix)?]);
        }
        Ok(Self { parts, keys })
    }
}

/// While loading, use the order of arrival, just as `Interner` does.
pub(super) struct SymbolInterner {
    parts: Interner,
    numbers: FxHashMap<[u32; 2], u32>,
}

impl SymbolInterner {
    pub(super) fn new(table: SymbolTable) -> Self {
        Self {
            parts: Interner::new(table.parts),
            numbers: table.keys.into_iter().zip(0..).collect(),
        }
    }

    pub(super) fn len(&self) -> usize {
        self.numbers.len()
    }

    pub(super) fn checkpoint(&self) -> (usize, usize) {
        (self.len(), self.parts.len())
    }

    pub(super) fn truncate(&mut self, (symbols, parts): (usize, usize)) {
        self.numbers.retain(|_, id| (*id as usize) < symbols);
        self.parts.truncate(parts);
    }

    pub(super) fn intern_all(&mut self, other: &DocumentSymbols) -> Result<Vec<u32>, TableFull> {
        let parts = self.parts.intern_all(&other.parts)?;
        other
            .keys
            .iter()
            .map(|ids| {
                let key = ids.map(|id| parts[id as usize]);
                let next = self.len() as u32;
                if next == u32::MAX {
                    return self.numbers.get(&key).copied().ok_or(TableFull);
                }
                Ok(*self.numbers.entry(key).or_insert(next))
            })
            .collect()
    }

    pub(super) fn into_sorted_table(self) -> (SymbolTable, Vec<u32>) {
        let (parts, ranks) = self.parts.into_sorted_table();
        let mut order = self
            .numbers
            .into_iter()
            .map(|(pair, number)| (pair.map(|id| ranks[id as usize]), number))
            .collect::<Vec<_>>();
        order.sort_unstable();
        let mut ranks = vec![0; order.len()];
        let keys = order
            .into_iter()
            .enumerate()
            .map(|(rank, (key, number))| {
                ranks[number as usize] = rank as u32;
                key
            })
            .collect();
        (SymbolTable { parts, keys }, ranks)
    }
}
