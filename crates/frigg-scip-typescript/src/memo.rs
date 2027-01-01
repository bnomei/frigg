//! Memoization for recursive type queries. A call may depend on an argument whose
//! contextual type depends on the call. Results computed with an open dependency
//! remain provisional; cache hits propagate the original [`Doubt`].

use std::hash::Hash;

use rustc_hash::FxHashMap;

use crate::checker::{Checker, Doubt};

#[derive(Debug)]
pub(crate) enum Slot<T> {
    /// Stack depth of the active query.
    Open(u32),
    /// Provisional result that depends on an open ancestor.
    Tried(Tried<T>),
    Known(T, Doubt),
}

#[derive(Debug)]
pub(crate) struct Tried<T> {
    found: T,
    doubt: Doubt,
    /// Attempts across distinct recursion cycles.
    count: u8,
    needed: Needed,
    /// Identity of the frame at `needed.last`; depth alone can be reused.
    serial: u64,
}

/// Inclusive range of stack depths covering dependencies on open queries.
#[derive(Clone, Copy, Debug)]
struct Needed {
    first: u32,
    /// Conservative upper bound after truncating the range on return.
    last: u32,
}

impl Needed {
    const NOTHING: Self = Self {
        first: u32::MAX,
        last: 0,
    };

    fn is_nothing(self) -> bool {
        self.first == u32::MAX
    }

    fn and(self, other: Self) -> Self {
        Self {
            first: self.first.min(other.first),
            last: self.last.max(other.last),
        }
    }

    /// Keep only dependencies still open after popping frame `number`.
    fn before(self, number: u32) -> Self {
        match self.first < number {
            true => Self {
                last: self.last.min(number - 1),
                ..self
            },
            false => Self::NOTHING,
        }
    }
}

pub(crate) type Memo<K, T> = FxHashMap<K, Slot<T>>;

/// Bound retries across cycles. Keep the final result with [`Doubt::Cut`].
const MAX_TRIES: u8 = 6;

#[derive(Debug)]
pub(crate) struct Circles {
    /// Unique query serials in stack order.
    open: Vec<u64>,
    count: u64,
    /// Open dependencies encountered by the current query.
    needed: Needed,
}

impl Default for Circles {
    fn default() -> Self {
        Self {
            open: Vec::new(),
            count: 0,
            needed: Needed::NOTHING,
        }
    }
}

impl<'v, 'p> Checker<'v, 'p> {
    /// Memoize `find`, returning `without` on recursive access to the same key.
    /// Retry provisional results once the dependency's stack frame has changed.
    pub(crate) fn once<K: Copy + Eq + Hash, T: Clone>(
        &mut self,
        memo: fn(&mut Self) -> &mut Memo<K, T>,
        key: K,
        without: T,
        find: impl FnOnce(&mut Self) -> T,
    ) -> T {
        let own = self.circles.open.len() as u32;
        let mut count = 0;
        match memo(self).get(&key) {
            Some(Slot::Known(known, doubt)) => {
                let (known, doubt) = (known.clone(), *doubt);
                self.add_doubt(doubt);
                return known;
            }
            Some(Slot::Open(number)) => {
                let needed = Needed {
                    first: *number,
                    last: *number,
                };
                self.circles.needed = self.circles.needed.and(needed);
                return without;
            }
            Some(Slot::Tried(tried)) => {
                count = tried.count;
                let (needed, serial) = (tried.needed, tried.serial);
                let (found, doubt) = (tried.found.clone(), tried.doubt);
                if self.circles.open.get(needed.last as usize) == Some(&serial) {
                    self.circles.needed = self.circles.needed.and(needed);
                    self.add_doubt(doubt);
                    return found;
                }
            }
            None => {}
        }
        if count == 0 {
            // Charge retained storage once per key, not per retry.
            _ = self.types.keep(64);
        }
        memo(self).insert(key, Slot::Open(own));
        self.circles.count += 1;
        self.circles.open.push(self.circles.count);
        let before = std::mem::replace(&mut self.circles.needed, Needed::NOTHING);
        // Cache only this query's uncertainty. A cutoff in the caller must not
        // make an unrelated use of the same key inconclusive.
        let before_doubt = self.doubt.take();
        let found = find(self);
        self.circles.open.truncate(own as usize);
        let mut needed = self.circles.needed.before(own);
        if count + 1 >= MAX_TRIES && !needed.is_nothing() {
            self.cut();
            needed = Needed::NOTHING;
        }
        let doubt = self.doubt.get();
        self.add_doubt(before_doubt);
        let slot = match needed.is_nothing() {
            true => Slot::Known(found.clone(), doubt),
            false => Slot::Tried(Tried {
                found: found.clone(),
                doubt,
                count: count + 1,
                needed,
                serial: self.circles.open[needed.last as usize],
            }),
        };
        memo(self).insert(key, slot);
        self.circles.needed = before.and(needed);
        found
    }

    /// Report whether `inner` depended on a query still on the stack.
    pub(crate) fn watch_circles<T>(&mut self, inner: impl FnOnce(&mut Self) -> T) -> (T, bool) {
        let before = std::mem::replace(&mut self.circles.needed, Needed::NOTHING);
        let found = inner(self);
        let needed = std::mem::replace(&mut self.circles.needed, before);
        self.circles.needed = before.and(needed);
        (found, !needed.is_nothing())
    }
}
