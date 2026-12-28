//! Retrieval projection persistence.
//!
//! `bundle` replaces and checks the projections of a snapshot, `blocks` stores and loads their rows.

#[path = "projection_store/blocks.rs"]
mod blocks;
#[path = "projection_store/bundle.rs"]
mod bundle;
#[path = "projection_store/common.rs"]
mod common;

pub(super) use blocks::delete_unused_blocks;
