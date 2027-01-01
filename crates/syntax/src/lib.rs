#![deny(unsafe_code)]
//! Frigg's Rust runtime for whole-file parsing and Tree-sitter queries.
//!
//! A grammar crate supplies the tables and any external scanner. Convert a
//! grammar constant such as `LANGUAGE` into a [`Language`] for both [`Parser`] and [`Query`].
//! A [`Tree`] owns its nodes but not the source bytes used by text predicates.

mod arena;
mod language;
mod lines;
mod moves;
mod parser;
mod query;
mod share;
mod stack;
mod tree;

pub use language::Language;
pub use lines::Point;
pub use parser::Parser;
pub use query::{Capture, Captures, Matches, Query, QueryError};
pub use tree::{Children, KindTable, Node, Tree};
