//! Interns repeated graph labels and SCIP strings in a shared text buffer with 32-bit offsets.

use std::hash::{BuildHasher, RandomState};
use std::sync::LazyLock;

/// Marks an unused slot, so a table holds fewer than `u32::MAX` strings.
const EMPTY: u32 = u32::MAX;

/// A shared hash seed lets [`Interner::intern_all`] reuse hashes across tables.
static HASHER: LazyLock<RandomState> = LazyLock::new(RandomState::new);

#[derive(Debug, Clone, Copy)]
struct Slot {
    hash: u32,
    /// Number of the string, or [`EMPTY`].
    id: u32,
}

#[derive(Debug, Clone, Default)]
pub(super) struct StringTable {
    text: String,
    /// Start and end of each string in `text`.
    spans: Vec<(u32, u32)>,
}

impl StringTable {
    pub(super) fn len(&self) -> usize {
        self.spans.len()
    }

    pub(super) fn heap_bytes(&self) -> usize {
        self.text.capacity() + self.spans.capacity() * size_of::<(u32, u32)>()
    }

    pub(super) fn get(&self, id: u32) -> &str {
        let (start, end) = self.spans[id as usize];
        &self.text[start as usize..end as usize]
    }

    /// Binary search requires ids assigned in lexical order.
    pub(super) fn find(&self, value: &str) -> Option<u32> {
        self.spans
            .binary_search_by(|(start, end)| self.text[*start as usize..*end as usize].cmp(value))
            .ok()
            .map(|index| index as u32)
    }
}

impl StringTable {
    /// Merges lexically ordered tables and returns old-to-new id maps for `self` and `other`.
    pub(super) fn merge(&mut self, other: &Self) -> Result<[Vec<u32>; 2], TableFull> {
        let mut spans = Vec::with_capacity(self.len() + other.len());
        let mut own_numbers = Vec::with_capacity(self.len());
        let mut other_numbers = Vec::with_capacity(other.len());
        let mut rest = self.spans.as_slice();
        for value in (0..other.len() as u32).map(|id| other.get(id)) {
            let text_of = |span: &(u32, u32)| &self.text[span.0 as usize..span.1 as usize];
            let (smaller, later) =
                rest.split_at(rest.partition_point(|span| text_of(span) < value));
            own_numbers.extend(
                (spans.len()..)
                    .map(|number| number as u32)
                    .take(smaller.len()),
            );
            spans.extend_from_slice(smaller);
            rest = later;
            let number = spans.len() as u32;
            other_numbers.push(number);
            if let Some((known, later)) = rest
                .split_first()
                .filter(|(span, _)| text_of(span) == value)
            {
                own_numbers.push(number);
                spans.push(*known);
                rest = later;
            } else {
                let start = u32::try_from(self.text.len()).map_err(|_| TableFull)?;
                self.text.push_str(value);
                let end = u32::try_from(self.text.len()).map_err(|_| TableFull)?;
                spans.push((start, end));
            }
        }
        own_numbers.extend((spans.len()..).map(|number| number as u32).take(rest.len()));
        spans.extend_from_slice(rest);
        self.spans = spans;
        Ok([own_numbers, other_numbers])
    }
}

/// The table cannot address more text.
#[derive(Debug, Clone, Copy)]
pub(crate) struct TableFull;

/// Collects distinct strings and numbers them in the order they arrive.
#[derive(Debug, Clone)]
pub(crate) struct Interner {
    table: StringTable,
    /// Open-addressing hash table; the length is a power of two.
    slots: Vec<Slot>,
}

impl Default for Interner {
    fn default() -> Self {
        Self::new(StringTable::default())
    }
}

impl Interner {
    pub(super) fn new(table: StringTable) -> Self {
        let mut interner = Self {
            table,
            slots: Vec::new(),
        };
        interner.rebuild_slots();
        interner
    }

    pub(super) fn len(&self) -> usize {
        self.table.len()
    }

    pub(super) fn heap_bytes(&self) -> usize {
        self.table.heap_bytes() + self.slots.capacity() * size_of::<Slot>()
    }

    pub(crate) fn get(&self, id: u32) -> &str {
        self.table.get(id)
    }

    pub(crate) fn find(&self, value: &str) -> Option<u32> {
        let id = self.slots[self.slot_for(value, hash(value))].id;
        (id != EMPTY).then_some(id)
    }

    pub(crate) fn intern(&mut self, value: &str) -> Result<u32, TableFull> {
        self.intern_hashed(value, hash(value))
    }

    fn intern_hashed(&mut self, value: &str, hash: u32) -> Result<u32, TableFull> {
        let slot = self.slot_for(value, hash);
        if self.slots[slot].id != EMPTY {
            return Ok(self.slots[slot].id);
        }
        let start = u32::try_from(self.table.text.len()).map_err(|_| TableFull)?;
        let end = u32::try_from(self.table.text.len() + value.len()).map_err(|_| TableFull)?;
        let id = u32::try_from(self.table.len()).map_err(|_| TableFull)?;
        if id == EMPTY {
            return Err(TableFull);
        }
        self.table.text.push_str(value);
        self.table.spans.push((start, end));
        self.slots[slot] = Slot { hash, id };
        if self.table.len() * 4 > self.slots.len() * 3 {
            let slots = std::mem::take(&mut self.slots);
            self.enter(slots.into_iter().filter(|slot| slot.id != EMPTY));
        }
        Ok(id)
    }

    /// Maps each string ID in `other` to its interned ID in this table.
    pub(super) fn intern_all(&mut self, other: &Self) -> Result<Vec<u32>, TableFull> {
        let mut hashes = vec![0; other.len()];
        for slot in other.slots.iter().filter(|slot| slot.id != EMPTY) {
            hashes[slot.id as usize] = slot.hash;
        }
        (0..)
            .zip(hashes)
            .map(|(id, hash)| self.intern_hashed(other.get(id), hash))
            .collect()
    }

    /// Rolls back to a checkpoint within the append-only portion of the table.
    pub(super) fn truncate(&mut self, len: usize) {
        if len == self.table.len() {
            return;
        }
        // Existing spans can be in string order. Only the new ones are in append order.
        let end = self.table.spans[len].0;
        self.table.spans.truncate(len);
        self.table.text.truncate(end as usize);
        self.rebuild_slots();
    }

    pub(crate) fn shrink_to_fit(&mut self) {
        self.table.text.shrink_to_fit();
        self.table.spans.shrink_to_fit();
    }

    /// Preserves all interned IDs.
    pub(super) fn into_table(mut self) -> StringTable {
        self.shrink_to_fit();
        self.table
    }

    /// Assigns IDs in lexical order and returns the mapping from original IDs to ranks.
    pub(super) fn into_sorted_table(self) -> (StringTable, Vec<u32>) {
        let mut table = self.into_table();
        let mut order = (0..table.len() as u32).collect::<Vec<_>>();
        order.sort_unstable_by(|left, right| table.get(*left).cmp(table.get(*right)));
        let mut ranks = vec![0; order.len()];
        for (rank, id) in order.iter().enumerate() {
            ranks[*id as usize] = rank as u32;
        }
        table.spans = order.iter().map(|id| table.spans[*id as usize]).collect();
        (table, ranks)
    }

    /// Finds the slot that holds `value`, or the empty slot where it belongs.
    fn slot_for(&self, value: &str, hash: u32) -> usize {
        let mask = self.slots.len() - 1;
        let mut index = hash as usize & mask;
        loop {
            let slot = self.slots[index];
            if slot.id == EMPTY || slot.hash == hash && self.get(slot.id) == value {
                return index;
            }
            index = (index + 1) & mask;
        }
    }

    fn rebuild_slots(&mut self) {
        let slots = (0..self.table.len() as u32)
            .map(|id| Slot {
                hash: hash(self.table.get(id)),
                id,
            })
            .collect::<Vec<_>>();
        self.enter(slots.into_iter());
    }

    fn enter(&mut self, strings: impl Iterator<Item = Slot>) {
        let count = (self.table.len() * 2).next_power_of_two().max(16);
        let mut slots = vec![Slot { hash: 0, id: EMPTY }; count];
        for string in strings {
            let mut index = string.hash as usize & (count - 1);
            while slots[index].id != EMPTY {
                index = (index + 1) & (count - 1);
            }
            slots[index] = string;
        }
        self.slots = slots;
    }
}

fn hash(value: &str) -> u32 {
    HASHER.hash_one(value) as u32
}
