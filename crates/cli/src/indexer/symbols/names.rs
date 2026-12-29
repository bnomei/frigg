//! Lookup of symbols by name in an ordered list of their positions.
//!
//! The list does not store the names again. In a large repository, maps with names as keys take
//! more memory than the symbols.

use std::cmp::Ordering;

use rayon::prelude::*;

use super::SymbolDefinition;

/// Names that belong to positions of symbols.
pub(crate) trait Names {
    fn name(&self, position: usize) -> &str;
}

impl Names for [SymbolDefinition] {
    fn name(&self, position: usize) -> &str {
        &self[position].name
    }
}

/// Full names, such as `App\Report::send`. Lookups only hold positions that have one.
impl Names for [Option<Box<str>>] {
    fn name(&self, position: usize) -> &str {
        self[position].as_deref().unwrap_or_default()
    }
}

/// Finds positions in a list that is in [`name_order`].
pub(crate) struct NameLookup<'a, N: ?Sized> {
    names: &'a N,
    positions: &'a [usize],
}

pub(crate) type SymbolsByName<'a> = NameLookup<'a, [SymbolDefinition]>;
pub(crate) type SymbolsByFullName<'a> = NameLookup<'a, [Option<Box<str>>]>;

impl<N: ?Sized> Clone for NameLookup<'_, N> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<N: ?Sized> Copy for NameLookup<'_, N> {}

impl<'a, N: Names + ?Sized> NameLookup<'a, N> {
    pub(crate) fn new(names: &'a N, positions: &'a [usize]) -> Self {
        Self { names, positions }
    }

    pub(crate) fn named(self, name: &str) -> impl Iterator<Item = usize> {
        self.ignoring_case(name)
            .filter(move |position| self.names.name(*position) == name)
    }

    pub(crate) fn ignoring_case(self, name: &str) -> impl Iterator<Item = usize> {
        self.from(name)
            .take_while(move |position| self.names.name(*position).eq_ignore_ascii_case(name))
    }

    /// Symbols whose name starts with `prefix`, ignoring case, in the order of the names.
    pub(crate) fn starting_with(self, prefix: &str) -> impl Iterator<Item = usize> {
        self.from(prefix).take_while(move |position| {
            let start = self.names.name(*position).as_bytes().get(..prefix.len());
            start.is_some_and(|start| start.eq_ignore_ascii_case(prefix.as_bytes()))
        })
    }

    fn from(self, name: &str) -> impl Iterator<Item = usize> {
        let start = self
            .positions
            .partition_point(|position| name_order(self.names.name(*position), name).is_lt());
        self.positions[start..].iter().copied()
    }
}

/// Order of names without regard to ASCII case.
pub(crate) fn name_order(left: &str, right: &str) -> Ordering {
    let left = left.bytes().map(|byte| byte.to_ascii_lowercase());
    left.cmp(right.bytes().map(|byte| byte.to_ascii_lowercase()))
}

/// Brings `positions` into the order that [`NameLookup`] needs.
pub(crate) fn order_by_name<N: Names + Sync + ?Sized>(
    names: &N,
    positions: impl Iterator<Item = usize>,
) -> Vec<usize> {
    let mut positions = positions.collect::<Vec<_>>();
    positions.par_sort_by(|left, right| name_order(names.name(*left), names.name(*right)));
    positions
}
