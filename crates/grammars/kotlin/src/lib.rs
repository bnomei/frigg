#![forbid(unsafe_code)]
//! Kotlin grammar tables and external scanner for Frigg's Rust runtime.
//! `crates/grammars/update.sh` runs Tree-sitter on Frigg's `grammar.js` variant
//! of the grammar in `UPSTREAM`. `frigg-grammar-convert` extracts `tables.bin`
//! from the generated C parser.

mod scanner;

use std::sync::LazyLock;

use frigg_syntax_tables::{LanguageFn, LanguageTables};

/// Pairs the Kotlin tables with a scanner for automatic semicolons and string interpolation.
pub const LANGUAGE: LanguageFn = LanguageFn::from_fn(|| &TABLES);

static TABLES: LazyLock<LanguageTables> =
    LazyLock::new(|| LanguageTables::decode(include_bytes!("tables.bin"), Some(scanner::create)));
