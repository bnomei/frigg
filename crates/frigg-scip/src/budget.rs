//! Deterministic work and recursion limits for indexing untrusted source.

use std::cell::Cell;

/// Must fit the indexing worker stack.
pub(crate) const MAX_DEPTH: u32 = 400;

/// Work allowance for a file or project. Charge one step per node, entry or candidate,
/// and one per 16 bytes copied. Step counts keep cutoffs reproducible across runs.
#[derive(Debug)]
pub struct Budget {
    left: Cell<u64>,
    /// Unspendable steps still visible to [`Self::left`].
    reserve: u64,
    is_spent: Cell<bool>,
    depth: Cell<u32>,
}

impl Budget {
    pub(crate) fn new(steps: u64) -> Self {
        Self {
            left: Cell::new(steps),
            reserve: 0,
            is_spent: Cell::new(false),
            depth: Cell::new(0),
        }
    }

    pub(crate) fn for_text(bytes: u64) -> Self {
        Self::new(bytes.saturating_mul(100).saturating_add(2_000_000))
    }

    /// Resolve without shared steps. Include the reserve in `left()` so answer-size
    /// limits match a run with the shared pool until the file exceeds its allowance.
    pub(crate) fn for_text_alone(bytes: u64) -> Self {
        let whole = Self::for_text(bytes);
        let reserve = whole.left().saturating_sub(own_steps(bytes));
        Self { reserve, ..whole }
    }

    /// Charge before doing the work. A failed charge permanently exhausts the budget.
    #[must_use = "without steps the work has to stop"]
    pub fn spend(&self, steps: usize) -> bool {
        self.set(self.left.get().checked_sub(steps as u64));
        !self.is_spent.get()
    }

    /// True after a failed charge or explicit cutoff, not merely at zero remaining steps.
    pub fn is_spent(&self) -> bool {
        self.is_spent.get()
    }

    /// Guard each input-dependent recursive call. At either limit, skip `inner` and
    /// return `None` (unknown, not absent). Depth alone does not exhaust the budget:
    /// the resolver must leave dependent references open. See [`crate::check::nesting`].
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

    /// Answer depth must not depend on the caller's recursion depth.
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

    /// Remaining steps, including any reserve. Only [`Self::spend`] authorizes work.
    pub fn left(&self) -> u64 {
        self.left.get()
    }

    /// Replace the cost since `before` with the normalized answer cost.
    pub(crate) fn charge(&self, before: u64, steps: u64) {
        self.set(before.checked_sub(steps));
    }

    fn set(&self, left: Option<u64>) {
        match left {
            Some(left) if left >= self.reserve && !self.is_spent.get() => self.left.set(left),
            _ => self.exhaust(),
        }
    }
}

/// Steps guaranteed to each file even after the shared pool runs out.
pub(crate) fn own_steps(bytes: u64) -> u64 {
    bytes.saturating_mul(100).saturating_add(10_000)
}

/// Cap repeated work across files, such as many small files querying the same large type.
pub(crate) fn shared_steps(bytes: u64) -> u64 {
    bytes.saturating_mul(20).saturating_add(200_000_000)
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
