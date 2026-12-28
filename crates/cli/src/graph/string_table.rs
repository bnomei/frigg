//! Distinct strings kept in one allocation and addressed by number.
//!
//! SCIP repeats long symbol strings for every occurrence, and Tree-sitter symbols repeat their path
//! and kind. Storing each string once, without a separate allocation, is what keeps graphs small.

use std::hash::{BuildHasher, RandomState};

/// Marks an unused slot, so a table holds fewer than `u32::MAX` strings.
const EMPTY: u32 = u32::MAX;

/// Read-only strings in one buffer.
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

    pub(super) fn get(&self, id: u32) -> &str {
        let (start, end) = self.spans[id as usize];
        &self.text[start as usize..end as usize]
    }

    /// Looks a string up in a table whose numbers follow string order.
    pub(super) fn find(&self, value: &str) -> Option<u32> {
        self.spans
            .binary_search_by(|(start, end)| self.text[*start as usize..*end as usize].cmp(value))
            .ok()
            .map(|index| index as u32)
    }
}

/// The table cannot address more text.
#[derive(Debug, Clone, Copy)]
pub(super) struct TableFull;

/// Collects distinct strings and numbers them in the order they arrive.
#[derive(Debug, Clone)]
pub(super) struct Interner {
    table: StringTable,
    /// Open-addressing hash table of string numbers; the length is a power of two.
    slots: Vec<u32>,
    hasher: RandomState,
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
            hasher: RandomState::new(),
        };
        interner.rebuild_slots();
        interner
    }

    pub(super) fn len(&self) -> usize {
        self.table.len()
    }

    pub(super) fn heap_bytes(&self) -> usize {
        self.table.text.capacity()
            + self.table.spans.capacity() * size_of::<(u32, u32)>()
            + self.slots.capacity() * size_of::<u32>()
    }

    pub(super) fn get(&self, id: u32) -> &str {
        self.table.get(id)
    }

    /// Returns the number of `value` if it was added before.
    pub(super) fn find(&self, value: &str) -> Option<u32> {
        let id = self.slots[self.slot_for(value)];
        (id != EMPTY).then_some(id)
    }

    /// Returns the number of `value`, adding it when it is new.
    pub(super) fn intern(&mut self, value: &str) -> Result<u32, TableFull> {
        let slot = self.slot_for(value);
        if self.slots[slot] != EMPTY {
            return Ok(self.slots[slot]);
        }
        let start = u32::try_from(self.table.text.len()).map_err(|_| TableFull)?;
        let end = u32::try_from(self.table.text.len() + value.len()).map_err(|_| TableFull)?;
        let id = u32::try_from(self.table.len()).map_err(|_| TableFull)?;
        if id == EMPTY {
            return Err(TableFull);
        }
        self.table.text.push_str(value);
        self.table.spans.push((start, end));
        self.slots[slot] = id;
        if self.table.len() * 4 > self.slots.len() * 3 {
            self.rebuild_slots();
        }
        Ok(id)
    }

    /// Adds the strings of another table and returns their numbers here, in the order of `other`.
    pub(super) fn intern_all(&mut self, other: &Self) -> Result<Vec<u32>, TableFull> {
        (0..other.len() as u32)
            .map(|id| self.intern(other.get(id)))
            .collect()
    }

    /// Forgets every string after the first `len`.
    pub(super) fn truncate(&mut self, len: usize) {
        if len == self.table.len() {
            return;
        }
        self.table.spans.truncate(len);
        let end = self.table.spans.last().map_or(0, |(_, end)| *end as usize);
        self.table.text.truncate(end);
        self.rebuild_slots();
    }

    /// Returns memory reserved for growth.
    pub(super) fn shrink_to_fit(&mut self) {
        self.table.text.shrink_to_fit();
        self.table.spans.shrink_to_fit();
    }

    /// Finishes the table without changing any number.
    pub(super) fn into_table(mut self) -> StringTable {
        self.shrink_to_fit();
        self.table
    }

    /// Finishes the table with numbers in string order, and returns the new number of each old one.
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
    fn slot_for(&self, value: &str) -> usize {
        let mask = self.slots.len() - 1;
        let mut slot = self.hasher.hash_one(value) as usize & mask;
        while self.slots[slot] != EMPTY && self.get(self.slots[slot]) != value {
            slot = (slot + 1) & mask;
        }
        slot
    }

    /// Sizes the slots for twice the current number of strings and enters them again.
    fn rebuild_slots(&mut self) {
        self.slots = vec![EMPTY; (self.table.len() * 2).next_power_of_two().max(16)];
        for id in 0..self.table.len() as u32 {
            let slot = self.slot_for(self.table.get(id));
            self.slots[slot] = id;
        }
    }
}
