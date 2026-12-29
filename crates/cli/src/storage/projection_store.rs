//! Retrieval projection persistence.
//!
//! `bundle` replaces and checks the projections of a snapshot, `blocks` stores and loads their rows,
//! `rows` holds loaded rows.

#[path = "projection_store/blocks.rs"]
mod blocks;
#[path = "projection_store/bundle.rs"]
mod bundle;
#[path = "projection_store/common.rs"]
mod common;
#[path = "projection_store/rows.rs"]
mod rows;

pub(super) use blocks::{
    Block, FILES_OF_SNAPSHOT, delete_unused_blocks, encode_blocks, hash_of_list, load_listed_rows,
    store_blocks,
};
pub(crate) use blocks::{ProjectionRow, Text, rows_of_block};
pub(crate) use bundle::ProjectionBase;
pub(crate) use rows::{FileRow, ProjectionRows, RowsInOrder};
