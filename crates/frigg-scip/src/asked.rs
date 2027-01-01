//! Run-local question interning and answer fingerprints for incremental resolution.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use hashbrown::HashTable;

use crate::stored::hash_bytes;
use crate::{Out, Written};

const PARTS: usize = 64;

#[derive(Debug, Clone, Copy)]
pub(crate) struct Known {
    /// Assigned on insertion, remapped to sorted order before persistence.
    pub number: u32,
    /// Fingerprint of the answer and rounded work.
    pub print: u64,
    /// Rounded work plus a charge for encoded size, paid once per resolving file.
    pub cost: u64,
}

#[derive(Default)]
pub(crate) struct Packed {
    bytes: Vec<u8>,
    hash: u64,
}

/// Each independently locked shard stores questions in state format to avoid
/// per-question allocations. Hash matches still require byte equality.
pub(crate) struct Asked {
    parts: Vec<Mutex<Part>>,
    count: AtomicU32,
}

pub(crate) struct Part {
    /// Indices into `entries`, hashed by question bytes.
    places: HashTable<u32>,
    entries: Vec<Entry>,
    questions: Vec<u8>,
}

struct Entry {
    print: u64,
    cost: u64,
    number: u32,
    /// Exclusive byte offset in `Part::questions`.
    end: u32,
}

impl Packed {
    pub(crate) fn pack(&mut self, question: &impl Written) {
        let mut out = Out::new(usize::MAX);
        out.bytes = std::mem::take(&mut self.bytes);
        out.bytes.clear();
        out.bytes.reserve(64);
        question.write(&mut out);
        self.hash = hash_bytes(&out.bytes);
        self.bytes = out.bytes;
    }
}

impl Asked {
    pub(crate) fn new(expected: usize) -> Self {
        // Allow for uneven shard occupancy.
        let count = expected / PARTS + expected / PARTS / 8;
        let part = || {
            Mutex::new(Part {
                places: HashTable::with_capacity(count),
                entries: Vec::with_capacity(count),
                questions: Vec::new(),
            })
        };
        Self {
            parts: std::iter::repeat_with(part).take(PARTS).collect(),
            count: AtomicU32::new(0),
        }
    }

    fn part(&self, question: &Packed) -> MutexGuard<'_, Part> {
        // Leave the low hash bits available for buckets within the shard.
        let part = self.parts[(question.hash >> 32) as usize % PARTS].lock();
        part.unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn get(&self, question: &Packed) -> Option<Known> {
        self.part(question).get(question)
    }

    /// Concurrent inserts of the same question share the first entry.
    pub(crate) fn add(&self, question: &Packed, print: u64, cost: u64) -> Known {
        let mut part = self.part(question);
        part.get(question).unwrap_or_else(|| {
            let known = Known {
                number: self.count.fetch_add(1, Ordering::Relaxed),
                print,
                cost,
            };
            part.add(question, known);
            known
        })
    }

    pub(crate) fn into_parts(self) -> Vec<Part> {
        let parts = self.parts.into_iter();
        let parts = parts.map(|part| part.into_inner().unwrap_or_else(PoisonError::into_inner));
        parts.collect()
    }
}

impl Part {
    fn get(&self, question: &Packed) -> Option<Known> {
        let is_same = |place: &u32| self.entry(*place as usize).0 == question.bytes;
        let place = self.places.find(question.hash, is_same)?;
        Some(self.entry(*place as usize).1)
    }

    fn add(&mut self, question: &Packed, known: Known) {
        let place = self.entries.len() as u32;
        self.questions.extend_from_slice(&question.bytes);
        self.entries.push(Entry {
            print: known.print,
            cost: known.cost,
            number: known.number,
            end: self.questions.len() as u32,
        });
        let mut places = std::mem::take(&mut self.places);
        places.insert_unique(question.hash, place, |place| {
            hash_bytes(self.entry(*place as usize).0)
        });
        self.places = places;
    }

    fn entry(&self, place: usize) -> (&[u8], Known) {
        let start = place
            .checked_sub(1)
            .map_or(0, |last| self.entries[last].end);
        let entry = &self.entries[place];
        let known = Known {
            number: entry.number,
            print: entry.print,
            cost: entry.cost,
        };
        (&self.questions[start as usize..entry.end as usize], known)
    }

    /// Insertion order depends on worker scheduling.
    pub(crate) fn all(&self) -> impl ExactSizeIterator<Item = (&[u8], Known)> {
        (0..self.entries.len()).map(|place| self.entry(place))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_question_is_kept_once() {
        let asked = Asked::new(0);
        let questions = 0..20_000u64;
        let question = |number: u64| (number, "x".repeat(number as usize % 40));
        let mut packed = Packed::default();
        for number in questions.clone() {
            packed.pack(&question(number));
            assert!(asked.get(&packed).is_none());
            asked.add(&packed, number + 1, number + 2);
        }
        for number in questions.clone() {
            packed.pack(&question(number));
            let again = asked.add(&packed, 0, 0);
            let known = (u64::from(again.number), again.print, again.cost);
            assert_eq!(known, (number, number + 1, number + 2));
        }
        let parts = asked.into_parts();
        let all = parts.iter().flat_map(Part::all);
        let all = all.map(|(question, known)| (known.number, question.to_vec()));
        let mut all = all.collect::<Vec<_>>();
        all.sort_unstable();
        let expected = questions.map(|number| {
            let mut out = Out::new(usize::MAX);
            question(number).write(&mut out);
            (number as u32, out.bytes)
        });
        assert_eq!(all, expected.collect::<Vec<_>>());
    }
}
