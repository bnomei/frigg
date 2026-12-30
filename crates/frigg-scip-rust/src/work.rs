//! Rust-specific step limits. Project work scales with the remaining SCIP budget
//! without drawing from it. File work scales with file count and source bytes.

use std::cell::Cell;

use frigg_scip::Budget;

const MIN_SHARED_WORK: u64 = 100_000_000;
const MAX_SHARED_WORK: u64 = 1_000_000_000;
const MIN_WORK: usize = 20_000_000;
const WORK_PER_BYTE: usize = 200;
/// Halve the per-file base for each doubling beyond this many files.
const MANY_FILES: usize = 1024;

/// File count affects the allowance and must participate in cache invalidation.
pub(crate) fn min_work(files: usize) -> usize {
    let halvings = (files / MANY_FILES).checked_ilog2().unwrap_or(0);
    MIN_WORK.checked_shr(halvings).unwrap_or(0)
}

#[derive(Debug)]
pub(crate) struct Work(Cell<usize>);

impl Work {
    pub(crate) fn new(steps: usize) -> Self {
        Self(Cell::new(steps))
    }

    pub(crate) fn for_project(budget: &Budget) -> Self {
        let steps = (MIN_SHARED_WORK + budget.left() / 5).min(MAX_SHARED_WORK);
        Self::new(steps as usize)
    }

    pub(crate) fn for_file(files: usize, bytes: usize) -> Self {
        Self::new(min_work(files) + WORK_PER_BYTE * bytes)
    }

    /// Unlike `Budget::spend`, an exact charge to zero also stops work.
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
