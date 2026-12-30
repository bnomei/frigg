//! In-memory projection blocks with indexed and sequential path lookup.

use std::collections::HashMap;
use std::hash::BuildHasher;
use std::ops::Index;
use std::sync::{Arc, OnceLock};

use rustc_hash::{FxBuildHasher, FxHashMap};

/// Preserves storage order and block boundaries so snapshots can share decoded rows.
#[derive(Debug, Clone)]
pub(crate) struct ProjectionRows<T> {
    blocks: Vec<Arc<RowBlock<T>>>,
    /// Position of the first row of each block.
    starts: Vec<usize>,
    /// Lazy path-hash index for random lookups. A hash match still requires a path check.
    places: OnceLock<FxHashMap<u64, (u32, u32)>>,
}

#[derive(Debug)]
pub(super) struct RowBlock<T> {
    /// Content hash, or all zeros for rows built in memory.
    pub(super) hash: [u8; 32],
    /// Count before decoding or filtering, used to verify the family head.
    pub(super) stored_rows: usize,
    pub(super) rows: Vec<T>,
}

pub(crate) trait FileRow {
    fn path(&self) -> &str;
}

impl<T> ProjectionRows<T> {
    pub(super) fn from_blocks(blocks: Vec<Arc<RowBlock<T>>>) -> Self {
        let starts = blocks
            .iter()
            .scan(0, |next, block| {
                let start = *next;
                *next += block.rows.len();
                Some(start)
            })
            .collect();
        Self {
            blocks,
            starts,
            places: OnceLock::new(),
        }
    }

    pub(super) fn blocks_by_hash(&self) -> HashMap<[u8; 32], &Arc<RowBlock<T>>> {
        self.blocks
            .iter()
            .map(|block| (block.hash, block))
            .collect()
    }

    pub(super) fn stored_rows(&self) -> usize {
        self.blocks.iter().map(|block| block.stored_rows).sum()
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = &T> + Clone {
        self.blocks.iter().flat_map(|block| &block.rows)
    }

    /// `before` must hold for a prefix of the rows, including across block boundaries.
    pub(crate) fn first_not(&self, before: impl Fn(&T) -> bool) -> Option<&T> {
        let block = self
            .blocks
            .partition_point(|block| block.rows.last().is_some_and(&before));
        let rows = &self.blocks.get(block)?.rows;
        rows.get(rows.partition_point(before))
    }

    #[cfg(test)]
    pub(crate) fn is_empty(&self) -> bool {
        self.iter().next().is_none()
    }
}

impl<T: FileRow> ProjectionRows<T> {
    /// Finds the row of a file. The rows must be sorted by path.
    pub(crate) fn of_file(&self, path: &str) -> Option<&T> {
        let (block, row) = self.place_of_file(path)?;
        Some(&self.blocks[block].rows[row])
    }

    fn place_of_file(&self, path: &str) -> Option<(usize, usize)> {
        let places = self.places.get_or_init(|| {
            let blocks = self.blocks.iter().zip(0..);
            let places = blocks.flat_map(|(block, number)| {
                let rows = block.rows.iter().zip(0..);
                rows.map(move |(row, place)| (FxBuildHasher.hash_one(row.path()), (number, place)))
            });
            places.collect()
        });
        let (block, row) = *places.get(&FxBuildHasher.hash_one(path))?;
        let (block, row) = (block as usize, row as usize);
        if self.blocks[block].rows[row].path() == path {
            return Some((block, row));
        }
        // Resolve hash collisions by searching the sorted paths.
        let block = self
            .blocks
            .partition_point(|block| block.rows.last().is_some_and(|row| row.path() < path));
        let rows = &self.blocks.get(block)?.rows;
        let row = rows.binary_search_by(|row| row.path().cmp(path)).ok()?;
        Some((block, row))
    }
}

/// Sequential lookups skip the hash index. Out-of-order requests reposition the cursor.
pub(crate) struct RowsInOrder<'a, T> {
    rows: &'a ProjectionRows<T>,
    block: usize,
    row: usize,
}

impl<'a, T: FileRow> RowsInOrder<'a, T> {
    pub(crate) fn new(rows: &'a ProjectionRows<T>) -> Self {
        Self {
            rows,
            block: 0,
            row: 0,
        }
    }

    pub(crate) fn get(&mut self, path: &str) -> Option<&'a T> {
        let blocks = &self.rows.blocks;
        if blocks.get(self.block).map(|block| block.rows.len()) == Some(self.row) {
            (self.block, self.row) = (self.block + 1, 0);
        }
        let next = blocks
            .get(self.block)
            .and_then(|block| block.rows.get(self.row));
        if next.is_none_or(|row| row.path() != path) {
            (self.block, self.row) = self.rows.place_of_file(path)?;
        }
        let row = &blocks[self.block].rows[self.row];
        self.row += 1;
        Some(row)
    }
}

impl<T> From<Vec<T>> for ProjectionRows<T> {
    fn from(rows: Vec<T>) -> Self {
        Self::from_blocks(vec![Arc::new(RowBlock {
            hash: [0; 32],
            stored_rows: 0,
            rows,
        })])
    }
}

impl<T> Default for ProjectionRows<T> {
    fn default() -> Self {
        Self::from_blocks(Vec::new())
    }
}

impl<T> Index<usize> for ProjectionRows<T> {
    type Output = T;

    fn index(&self, position: usize) -> &T {
        let block = self.starts.partition_point(|start| *start <= position) - 1;
        &self.blocks[block].rows[position - self.starts[block]]
    }
}
