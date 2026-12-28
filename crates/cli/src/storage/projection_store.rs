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

pub(crate) use blocks::ProjectionRow;
pub(super) use blocks::delete_unused_blocks;
pub(crate) use rows::{FileRow, ProjectionRows, RowsInOrder};
