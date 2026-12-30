//! Compact Lua value identities and bounded candidate sets for fixed-point evaluation.

use crate::facts::{ExprId, FunctionId, LocalId, Name, TableId, TypeId};

/// Packed identity: four kind bits, normally followed by a file ID and a file-local ID.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct Val(u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Table(u32, TableId),
    /// Symbolic local, replaced by the caller's value for a parameter.
    Local(u32, LocalId),
    /// Fresh table identified by its call site.
    Made(u32, ExprId),
    Function(u32, FunctionId),
    /// A list, a function or a table that an annotation describes.
    Type(u32, TypeId),
    Class(Name),
    /// Per-file table of global assignments.
    Globals(u32),
    /// File-local identity for a global without a project assignment.
    Global(u32, Name),
    /// Synthetic identity for a field of unknown origin.
    Nested,
    Text,
    /// A table or function of the standard library.
    Library(u32),
    External,
}

const FILE_BITS: u32 = 28;

/// Maximum depth of synthetic field identities.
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

    /// Hashes the table and field name into a synthetic identity with explicit depth.
    /// Returns `None` at the nesting limit.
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

    /// Origin file, if encoded directly in the value.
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

/// Candidate expression values, excluding fieldless scalars such as numbers and `nil`.
pub(crate) type Vals = ValList<4>;

/// Field lookup can traverse more parent tables than an expression can retain as values.
pub(crate) type Parents = ValList<12>;

/// Sorted set of at most `MAX` distinct candidates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ValList<const MAX: usize> {
    values: [Val; MAX],
    length: u8,
    /// Unlisted alternatives remain possible.
    pub is_open: bool,
    /// A fallback value also describes the expected shape, as in `given or { .. }`.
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

    /// Overflow discards all candidates. A sentinel length prevents later additions
    /// from turning an incomplete subset into an apparently definitive result.
    const FULL: Self = Self {
        length: MAX as u8 + 1,
        ..Self::UNKNOWN
    };

    /// Preserves uncertainty and overflow while discarding concrete candidates.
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

    pub(crate) fn add(&mut self, value: Val) {
        let length = usize::from(self.length);
        if self.is_full() || self.values[..length].contains(&value) {
            return;
        }
        if length == MAX {
            *self = Self::FULL;
            return;
        }
        // Canonical order makes equality independent of insertion order.
        let place = self.values[..length].partition_point(|known| *known < value);
        self.values.copy_within(place..length, place + 1);
        self.values[place] = value;
        self.length += 1;
    }

    /// True after overflow, not merely when the last slot is occupied.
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

    /// A single listed value is not definitive if unlisted alternatives remain possible.
    pub(crate) fn single(&self) -> Option<Val> {
        match self.list() {
            [value] if !self.is_open => Some(*value),
            _ => None,
        }
    }
}
