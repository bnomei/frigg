//! A limit for work and memory.

use std::cell::Cell;

/// How deep [`Budget::deeper`] goes. The threads of a run have a stack that is large enough for it.
pub(crate) const MAX_DEPTH: u32 = 400;

/// How much can still be done for a file, or for the project.
///
/// The text of a repository decides how much work it makes, and a small one can ask for more than
/// any machine has. So everything that looks at or keeps something counts it here: one step for
/// every node, entry or candidate, and one for every 16 bytes that are copied.
///
/// Counts are the same in every run, which time or memory in use are not.
#[derive(Debug)]
pub struct Budget {
    left: Cell<u64>,
    is_spent: Cell<bool>,
    depth: Cell<u32>,
}

impl Budget {
    pub(crate) fn new(steps: u64) -> Self {
        Self {
            left: Cell::new(steps),
            is_spent: Cell::new(false),
            depth: Cell::new(0),
        }
    }

    /// Enough for a file with this many bytes. Files of real projects need a third of it at most.
    pub(crate) fn for_text(bytes: u64) -> Self {
        Self::new(bytes.saturating_mul(100).saturating_add(2_000_000))
    }

    /// Counts steps, best before doing them. False says to stop: nothing is left.
    #[must_use = "without steps the work has to stop"]
    pub fn spend(&self, steps: usize) -> bool {
        match self.left.get().checked_sub(steps as u64) {
            Some(left) if !self.is_spent.get() => self.left.set(left),
            _ => self.exhaust(),
        }
        !self.is_spent.get()
    }

    /// Whether more was asked for than there was. What was found out since can be incomplete.
    pub fn is_spent(&self) -> bool {
        self.is_spent.get()
    }

    /// Does something one level deeper. Every function that calls itself has to go through this,
    /// because the code decides how often it does.
    ///
    /// Returns `None` without doing anything when it is too deep or the budget is spent. That means
    /// "not known" and never "nothing there": leave every name open that depends on it. Being too
    /// deep does not spend the budget, so [`Writer`](crate::Writer) still links what the language
    /// says. [`check::nesting`](crate::check::nesting) finds names that are wrong because of it.
    pub fn deeper<T>(&self, inner: impl FnOnce() -> T) -> Option<T> {
        let depth = self.depth.get();
        if depth == MAX_DEPTH || !self.spend(1) {
            return None;
        }
        self.depth.set(depth + 1);
        let result = inner();
        self.depth.set(depth);
        Some(result)
    }

    /// Does something as deep as if nothing was around it, so that the result is always the same.
    pub(crate) fn at_the_top<T>(&self, inner: impl FnOnce() -> T) -> T {
        let depth = self.depth.replace(0);
        let result = inner();
        self.depth.set(depth);
        result
    }

    pub(crate) fn exhaust(&self) {
        self.left.set(0);
        self.is_spent.set(true);
    }

    /// How many steps are left.
    pub fn left(&self) -> u64 {
        self.left.get()
    }

    /// Makes everything since `before` cost exactly this much.
    pub(crate) fn charge(&self, before: u64, steps: u64) {
        match before.checked_sub(steps) {
            Some(left) if !self.is_spent.get() => self.left.set(left),
            _ => self.exhaust(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_budget_ends_and_stays_at_its_end() {
        let budget = Budget::new(10);
        assert!(budget.spend(10));
        assert!(!budget.is_spent());
        assert!(!budget.spend(1));
        assert!(!budget.spend(0));
        assert!(budget.is_spent());
    }

    #[test]
    fn recursion_ends_and_does_not_depend_on_what_is_around_it() {
        fn depth(budget: &Budget) -> u32 {
            budget.deeper(|| depth(budget) + 1).unwrap_or(0)
        }
        let budget = Budget::new(10_000);
        assert_eq!(depth(&budget), MAX_DEPTH);
        let inside = budget.deeper(|| (depth(&budget), budget.at_the_top(|| depth(&budget))));
        assert_eq!(inside, Some((MAX_DEPTH - 1, MAX_DEPTH)));
        assert!(!budget.is_spent());
        assert_eq!(depth(&Budget::new(5)), 5);
    }
}
