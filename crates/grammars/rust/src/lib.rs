//! The Tree-sitter grammar for Rust, in Rust.
//!
//! `grammar.js` is Frigg's own version of the grammar named in `UPSTREAM`. `crates/grammars/update.sh`
//! generates a C parser from it, from which `frigg-grammar-convert` writes `tables.bin`.
#![forbid(unsafe_code)]

mod scanner;

use std::sync::LazyLock;

use frigg_syntax_tables::{LanguageFn, LanguageTables};
pub use scanner::create as create_scanner;

pub const LANGUAGE: LanguageFn = LanguageFn::from_fn(|| &TABLES);

static TABLES: LazyLock<LanguageTables> =
    LazyLock::new(|| LanguageTables::decode(include_bytes!("tables.bin"), Some(scanner::create)));
