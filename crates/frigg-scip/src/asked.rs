//! The questions that the files of a run asked.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use hashbrown::HashTable;

use crate::stored::hash_bytes;
use crate::{Out, Written};

const PARTS: usize = 64;

/// The answer to a question in this run.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Known {
    /// Of the question, in the order in which they were asked.
    pub number: u32,
    /// Stands for the content of the answer and what it costs.
    pub print: u64,
    pub cost: u64,
}

/// A question as bytes.
pub(crate) struct Packed {
    bytes: Vec<u8>,
    hash: u64,
}

/// All questions that were asked in a run.
///
/// A large project has a million. So they are kept as bytes, as the state has them, one after the
/// other. The table that finds them only has their positions.
pub(crate) struct Asked {
    /// Each can be locked for itself.
    parts: Vec<Mutex<Part>>,
    count: AtomicU32,
}

pub(crate) struct Part {
    /// Where an entry is, by the hash of its question.
    places: HashTable<u32>,
    entries: Vec<Entry>,
    /// The questions of all entries in a row.
    questions: Vec<u8>,
}

struct Entry {
    print: u64,
    cost: u64,
    number: u32,
    /// Where its question ends.
    end: u32,
}

impl Packed {
    pub(crate) fn new(question: &impl Written) -> Self {
        let mut out = Out::new(usize::MAX);
        out.bytes.reserve(64);
        question.write(&mut out);
        Self {
            hash: hash_bytes(&out.bytes),
            bytes: out.bytes,
        }
    }
}

impl Asked {
    /// `expected` is how many questions there were the last time.
    pub(crate) fn new(expected: usize) -> Self {
        // Not every part gets the same number.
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
        // The other bits tell the entries of a part apart.
        let part = self.parts[(question.hash >> 32) as usize % PARTS].lock();
        part.unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn get(&self, question: &Packed) -> Option<Known> {
        self.part(question).get(question)
    }

    /// Keeps an answer, or returns the one that is already there.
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

    /// All questions as bytes, without an order.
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
        // Some are longer than others.
        let question = |number: u64| Packed::new(&(number, "x".repeat(number as usize % 40)));
        for number in questions.clone() {
            assert!(asked.get(&question(number)).is_none());
            asked.add(&question(number), number + 1, number + 2);
        }
        for number in questions.clone() {
            let again = asked.add(&question(number), 0, 0);
            let known = (u64::from(again.number), again.print, again.cost);
            assert_eq!(known, (number, number + 1, number + 2));
        }
        let parts = asked.into_parts();
        let all = parts.iter().flat_map(Part::all);
        let all = all.map(|(question, known)| (known.number, question.to_vec()));
        let mut all = all.collect::<Vec<_>>();
        all.sort_unstable();
        let expected = questions.map(|number| (number as u32, question(number).bytes));
        assert_eq!(all, expected.collect::<Vec<_>>());
    }
}
