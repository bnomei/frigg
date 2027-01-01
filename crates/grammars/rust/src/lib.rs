#![forbid(unsafe_code)]
//! Rust grammar tables and external scanner. Rattle reuses the scanner with its own tables.
//! `crates/grammars/update.sh` runs Tree-sitter on Frigg's `grammar.js` variant
//! of the grammar in `UPSTREAM`. `frigg-grammar-convert` extracts `tables.bin`
//! from the generated C parser.

mod scanner;

use std::sync::LazyLock;

use frigg_syntax_tables::{LanguageFn, LanguageTables};
pub use scanner::create as create_scanner;

/// Pairs Rust's grammar tables with [`create_scanner`] for strings, floats and comments.
pub const LANGUAGE: LanguageFn = LanguageFn::from_fn(|| &TABLES);

static TABLES: LazyLock<LanguageTables> =
    LazyLock::new(|| LanguageTables::decode(include_bytes!("tables.bin"), Some(scanner::create)));
