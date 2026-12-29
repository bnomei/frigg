//! Frigg's syntax trees: a parser for Tree-sitter grammars, and Tree-sitter queries.
#![deny(unsafe_code)]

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
