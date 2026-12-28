//! How much a repository can make a run do.
//!
//! The code decides how much there is to do, and a few lines can ask for more than any machine can
//! do or keep. So everything that can grow faster than the text is counted, for the project as a
//! whole and for each file. Without work left, what is not known yet stays open.
//!
//! These steps are smaller than those of a [`Budget`], and running out of them leaves open only what
//! comes after.

use std::cell::Cell;

use frigg_scip::Budget;

/// How many steps can be done for everything that the files share. A fifth of the budget, which grows
/// with the declarations, comes on top. The projects that this was tried with need two fifths of it
/// at most.
const MIN_SHARED_WORK: u64 = 100_000_000;
const MAX_SHARED_WORK: u64 = 1_000_000_000;
/// How many steps can be done for a small file, and how many every byte of it adds. The files that
/// this was tried with need half of it at most.
const MIN_WORK: usize = 20_000_000;
const WORK_PER_BYTE: usize = 200;
/// From twice as many files on, the steps for a small one become fewer, so that all of them together
/// have a limit too.
const MANY_FILES: usize = 1024;

/// How many steps can be done for a small file in a project with this many.
pub(crate) fn min_work(files: usize) -> usize {
    let halvings = (files / MANY_FILES).checked_ilog2().unwrap_or(0);
    MIN_WORK.checked_shr(halvings).unwrap_or(0)
}

/// Steps that can still be done. One takes a few nanoseconds.
#[derive(Debug)]
pub(crate) struct Work(Cell<usize>);

impl Work {
    pub(crate) fn new(steps: usize) -> Self {
        Self(Cell::new(steps))
    }

    /// For everything that the files share. The budget has a hundred steps for every byte of what
    /// they declare.
    pub(crate) fn for_project(budget: &Budget) -> Self {
        let steps = (MIN_SHARED_WORK + budget.left() / 5).min(MAX_SHARED_WORK);
        Self::new(steps as usize)
    }

    pub(crate) fn for_file(files: usize, bytes: usize) -> Self {
        Self::new(min_work(files) + WORK_PER_BYTE * bytes)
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
