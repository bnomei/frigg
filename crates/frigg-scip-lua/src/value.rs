//! What an expression can be: tables, functions and a few things outside of the repository.

use crate::facts::{ExprId, FunctionId, LocalId, Name, TableId, TypeId};

/// One thing that a variable can hold. The upper four bits say what it is, and most kinds have the
/// number of a file and a number within it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct Val(u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    /// The table that a constructor makes.
    Table(u32, TableId),
    /// What a variable holds when nothing says where it comes from. A parameter always stands for
    /// what the caller gives.
    Local(u32, LocalId),
    /// A new table that a call returns.
    Made(u32, ExprId),
    Function(u32, FunctionId),
    /// A list, a function or a table that an annotation describes.
    Type(u32, TypeId),
    Class(Name),
    /// The table with the global variables that a file sets.
    Globals(u32),
    /// What a global variable holds that the repository does not set, as this file sees it.
    Global(u32, Name),
    /// What a field holds when nothing says where it comes from.
    Nested,
    Text,
    /// A table or function of the standard library.
    Library(u32),
    /// Something from outside of the repository.
    External,
}

const FILE_BITS: u32 = 28;

/// How often a field without a known value can be inside of another one.
const MAX_NESTED: u64 = 4;

impl Val {
    pub(crate) const TEXT: Self = Self(9 << 60);
    pub(crate) const EXTERNAL: Self = Self(11 << 60);

    fn new(kind: u64, file: u32, id: u32) -> Self {
        Self(kind << 60 | u64::from(file) << 32 | u64::from(id))
    }

    pub(crate) fn table(file: u32, id: TableId) -> Self {
        Self::new(0, file, id)
    }

    pub(crate) fn local(file: u32, id: LocalId) -> Self {
        Self::new(1, file, id)
    }

    pub(crate) fn made(file: u32, call: ExprId) -> Self {
        Self::new(2, file, call)
    }

    pub(crate) fn function(file: u32, id: FunctionId) -> Self {
        Self::new(3, file, id)
    }

    pub(crate) fn typed(file: u32, id: TypeId) -> Self {
        Self::new(4, file, id)
    }

    pub(crate) fn class(name: Name) -> Self {
        Self::new(5, 0, name)
    }

    pub(crate) fn globals(file: u32) -> Self {
        Self::new(6, file, 0)
    }

    pub(crate) fn global(file: u32, name: Name) -> Self {
        Self::new(7, file, name)
    }

    pub(crate) fn library(id: u32) -> Self {
        Self::new(10, 0, id)
    }

    /// The value of a field, or `None` if it is too far inside of others.
    pub(crate) fn nested(table: Self, name: Name) -> Option<Self> {
        let depth = match table.kind() {
            Kind::Nested => (table.0 >> 56 & 0xf) + 1,
            _ => 0,
        };
        let mixed = u128::from(table.0 ^ 0xa076_1d64_78bd_642f)
            * u128::from((u64::from(name) + 1).wrapping_mul(0xe703_7ed1_a0b4_28db) | 1);
        let hash = ((mixed >> 64) as u64 ^ mixed as u64) & ((1 << 56) - 1);
        (depth < MAX_NESTED).then_some(Self(8 << 60 | depth << 56 | hash))
    }

    pub(crate) fn kind(self) -> Kind {
        let file = (self.0 >> 32) as u32 & ((1 << FILE_BITS) - 1);
        let id = self.0 as u32;
        match self.0 >> 60 {
            0 => Kind::Table(file, id),
            1 => Kind::Local(file, id),
            2 => Kind::Made(file, id),
            3 => Kind::Function(file, id),
            4 => Kind::Type(file, id),
            5 => Kind::Class(id),
            6 => Kind::Globals(file),
            7 => Kind::Global(file, id),
            8 => Kind::Nested,
            9 => Kind::Text,
            10 => Kind::Library(id),
            _ => Kind::External,
        }
    }

    /// The file that the value comes from, if it is only one.
    pub(crate) fn home(self) -> Option<u32> {
        match self.kind() {
            Kind::Table(file, _)
            | Kind::Local(file, _)
            | Kind::Made(file, _)
            | Kind::Function(file, _)
            | Kind::Type(file, _)
            | Kind::Globals(file) => Some(file),
            _ => None,
        }
    }

    /// Whether it has fields that the repository can set.
    pub(crate) fn has_fields(self) -> bool {
        !matches!(
            self.kind(),
            Kind::Function(..) | Kind::Text | Kind::External
        )
    }
}

impl<const MAX: usize> Default for ValList<MAX> {
    fn default() -> Self {
        Self::NOTHING
    }
}

/// Everything that an expression can be. `nil`, numbers and the like are left out.
pub(crate) type Vals = ValList<4>;

/// The tables where another one finds the fields that it does not have. Here every value counts,
/// so there can be more of them.
pub(crate) type Parents = ValList<12>;

/// Up to `MAX` values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ValList<const MAX: usize> {
    values: [Val; MAX],
    length: u8,
    /// It can also be something that is not in the list.
    pub is_open: bool,
    /// It can also be something else that has the same purpose, as in `given or { .. }`.
    pub has_default: bool,
}

impl<const MAX: usize> ValList<MAX> {
    pub(crate) const NOTHING: Self = Self {
        values: [Val(0); MAX],
        length: 0,
        is_open: false,
        has_default: false,
    };

    pub(crate) const UNKNOWN: Self = Self {
        is_open: true,
        ..Self::NOTHING
    };

    /// Too many values to know any. The length stays larger than the list, so that nothing is added
    /// afterwards.
    const FULL: Self = Self {
        length: MAX as u8 + 1,
        ..Self::UNKNOWN
    };

    /// Whether there can be others, without the values.
    pub(crate) fn emptied<const OTHER: usize>(self) -> ValList<OTHER> {
        match self.is_full() {
            true => ValList::FULL,
            false => ValList {
                is_open: self.is_open,
                has_default: self.has_default,
                ..ValList::NOTHING
            },
        }
    }

    pub(crate) fn one(value: Val) -> Self {
        let mut out = Self::NOTHING;
        out.add(value);
        out
    }

    /// Adds a value. If there are too many, none of them is known.
    pub(crate) fn add(&mut self, value: Val) {
        let length = usize::from(self.length);
        if self.is_full() || self.values[..length].contains(&value) {
            return;
        }
        if length == MAX {
            *self = Self::FULL;
            return;
        }
        // Sorted, so that the same values are the same list.
        let place = self.values[..length].partition_point(|known| *known < value);
        self.values.copy_within(place..length, place + 1);
        self.values[place] = value;
        self.length += 1;
    }

    /// Whether there are too many values to know any.
    pub(crate) fn is_full(&self) -> bool {
        usize::from(self.length) > MAX
    }

    pub(crate) fn join<const OTHER: usize>(&mut self, other: ValList<OTHER>) {
        if other.is_full() {
            *self = Self::FULL;
            return;
        }
        for value in other.list() {
            self.add(*value);
        }
        self.is_open |= other.is_open;
        self.has_default |= other.has_default;
    }

    pub(crate) fn list(&self) -> &[Val] {
        match self.is_full() {
            true => &[],
            false => &self.values[..usize::from(self.length)],
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.list().is_empty()
    }

    /// The value, if it is the only one.
    pub(crate) fn single(&self) -> Option<Val> {
        match self.list() {
            [value] if !self.is_open => Some(*value),
            _ => None,
        }
    }
}
