//! The texts of a stored block in one allocation.
//!
//! Rows stay for as long as a repository is in use, which can be weeks. The allocator gives only whole
//! free pages back to the system, so thousands of small texts of that age would keep much more memory
//! than they take, in the pages between the memory that questions have freed.

use std::borrow::Cow;

use rustc_hash::FxHashMap;

/// Texts by number.
#[derive(Debug, Default, PartialEq, Eq)]
pub(in crate::searcher) struct Texts {
    joined: Box<str>,
    /// Where each text ends in `joined`. It starts where the one before it ends.
    ends: Box<[u32]>,
}

impl Texts {
    pub(in crate::searcher) fn get(&self, number: u32) -> &str {
        let number = number as usize;
        let start = number.checked_sub(1).map_or(0, |last| self.ends[last]);
        &self.joined[start as usize..self.ends[number] as usize]
    }

    pub(super) fn iter(&self) -> impl ExactSizeIterator<Item = &str> {
        (0..self.ends.len() as u32).map(|number| self.get(number))
    }

    pub(super) fn len(&self) -> usize {
        self.ends.len()
    }

    pub(super) fn last(&self) -> Option<&str> {
        let last = self.ends.len().checked_sub(1)?;
        Some(self.get(last as u32))
    }

    /// Finds the number of a text. The texts must be sorted.
    pub(super) fn find(&self, text: &str) -> Option<u32> {
        let mut candidates = 0..self.ends.len() as u32;
        while !candidates.is_empty() {
            let middle = candidates.start + (candidates.end - candidates.start) / 2;
            match self.get(middle).cmp(text) {
                std::cmp::Ordering::Less => candidates.start = middle + 1,
                std::cmp::Ordering::Equal => return Some(middle),
                std::cmp::Ordering::Greater => candidates.end = middle,
            }
        }
        None
    }
}

impl<T: AsRef<str>> FromIterator<T> for Texts {
    fn from_iter<I: IntoIterator<Item = T>>(texts: I) -> Self {
        let mut joined = String::new();
        let ends = texts.into_iter().map(|text| {
            joined.push_str(text.as_ref());
            joined.len() as u32
        });
        let ends = ends.collect();
        Self {
            joined: joined.into_boxed_str(),
            ends,
        }
    }
}

/// Numbers texts in the order of their first appearance.
#[derive(Default)]
pub(super) struct Numbers<'a>(pub(super) FxHashMap<Cow<'a, str>, u32>);

impl<'a> Numbers<'a> {
    pub(super) fn of(&mut self, text: impl Into<Cow<'a, str>>) -> u32 {
        let next = self.0.len() as u32;
        *self.0.entry(text.into()).or_insert(next)
    }

    /// The texts in the order of their numbers.
    pub(super) fn into_texts(self) -> Texts {
        let mut texts = Vec::from_iter(self.0);
        texts.sort_unstable_by_key(|(_, number)| *number);
        texts.into_iter().map(|(text, _)| text).collect()
    }
}
