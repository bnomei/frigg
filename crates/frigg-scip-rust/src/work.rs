//! How much a repository can make a run do.
//!
//! The code decides how much there is to do, and a few lines can ask for more than any machine can
//! do or keep. So everything that can grow faster than the text is counted, for the project as a
//! whole and for each file. Without work left, what is not known yet stays open.

use std::cell::Cell;

/// Steps that can still be done. One takes a few nanoseconds.
#[derive(Debug)]
pub(crate) struct Work(Cell<usize>);

impl Work {
    pub(crate) fn new(steps: usize) -> Self {
        Self(Cell::new(steps))
    }

    /// Counts steps that were done or will be done. Returns false if there is nothing left.
    pub(crate) fn spend(&self, steps: usize) -> bool {
        self.0.set(self.left().saturating_sub(steps));
        !self.is_spent()
    }

    pub(crate) fn left(&self) -> usize {
        self.0.get()
    }

    pub(crate) fn is_spent(&self) -> bool {
        self.left() == 0
    }
}
