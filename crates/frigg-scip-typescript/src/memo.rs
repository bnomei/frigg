//! Keeps results, also when finding them goes in a circle.
//!
//! The type of a call can need the type of an argument, which needs the type that the call expects
//! there. Whoever needs something that is still being looked at gets a result without it. That is
//! only good as long as the other thing is being looked at: asked again later, the same question can
//! have a better answer.
//!
//! Results also remember whether something was left out because of a limit. Whoever uses such a
//! result, now or later, cannot be certain of what it says.

use std::hash::Hash;

use rustc_hash::FxHashMap;

use crate::checker::Checker;

#[derive(Debug)]
pub(crate) enum Slot<T> {
    /// It is being looked at. The number says how many others were before it.
    Open(u32),
    /// The result came from a circle around it.
    Tried(Tried<T>),
    /// The flag says that something was left out.
    Known(T, bool),
}

#[derive(Debug)]
pub(crate) struct Tried<T> {
    found: T,
    is_cut: bool,
    /// How often it was looked at in different circles.
    count: u8,
    needed: Needed,
    /// Which question the last one of `needed` was.
    serial: u64,
}

/// Which questions something needed while they were being looked at, as their numbers.
#[derive(Clone, Copy, Debug)]
struct Needed {
    first: u32,
    /// Not before the last one, but it can be behind it.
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

    /// Without the question with a number and those behind it.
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

/// After so many circles the last result is kept, so that they cannot multiply the work.
const MAX_TRIES: u8 = 6;

#[derive(Debug)]
pub(crate) struct Circles {
    /// The questions that are being looked at. Each has a number of its own.
    open: Vec<u64>,
    count: u64,
    /// Those of them that something needed since the last question began.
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
    /// The result for a key, which `find` finds the first time. `without` is what it gets when it
    /// needs itself.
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
            Some(Slot::Known(known, is_cut)) => {
                let (known, is_cut) = (known.clone(), *is_cut);
                self.is_cut.set(self.is_cut.get() || is_cut);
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
                let (found, is_cut) = (tried.found.clone(), tried.is_cut);
                if self.circles.open.get(needed.last as usize) == Some(&serial) {
                    self.circles.needed = self.circles.needed.and(needed);
                    self.is_cut.set(self.is_cut.get() || is_cut);
                    return found;
                }
            }
            None => {}
        }
        if count == 0 {
            // Results stay until the end.
            _ = self.types.keep(64);
        }
        memo(self).insert(key, Slot::Open(own));
        self.circles.count += 1;
        self.circles.open.push(self.circles.count);
        let before = std::mem::replace(&mut self.circles.needed, Needed::NOTHING);
        let was_cut = self.is_cut.replace(false);
        let found = find(self);
        self.circles.open.truncate(own as usize);
        let mut needed = self.circles.needed.before(own);
        if count + 1 >= MAX_TRIES && !needed.is_nothing() {
            self.cut();
            needed = Needed::NOTHING;
        }
        let is_cut = self.is_cut.get();
        self.is_cut.set(was_cut || is_cut);
        let slot = match needed.is_nothing() {
            true => Slot::Known(found.clone(), is_cut),
            false => Slot::Tried(Tried {
                found: found.clone(),
                is_cut,
                count: count + 1,
                needed,
                serial: self.circles.open[needed.last as usize],
            }),
        };
        memo(self).insert(key, slot);
        self.circles.needed = before.and(needed);
        found
    }

    /// Does something and says whether it needed something that is still being looked at.
    pub(crate) fn watch_circles<T>(&mut self, inner: impl FnOnce(&mut Self) -> T) -> (T, bool) {
        let before = std::mem::replace(&mut self.circles.needed, Needed::NOTHING);
        let found = inner(self);
        let needed = std::mem::replace(&mut self.circles.needed, before);
        self.circles.needed = before.and(needed);
        (found, !needed.is_nothing())
    }
}
