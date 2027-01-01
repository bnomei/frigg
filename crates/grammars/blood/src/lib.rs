#![forbid(unsafe_code)]
//! Blood grammar tables and external scanner for Frigg's Rust parser.
//! `crates/grammars/update.sh` runs Tree-sitter on Frigg's local `grammar.js` to
//! generate the C parser named in `UPSTREAM`. `frigg-grammar-convert` writes
//! `tables.bin`, not `scanner.rs`.

mod scanner;

use std::sync::LazyLock;

use frigg_syntax_tables::{LanguageFn, LanguageTables};

/// Uses Blood's scanner to distinguish expression continuations from new statements.
pub const LANGUAGE: LanguageFn = LanguageFn::from_fn(|| &TABLES);

static TABLES: LazyLock<LanguageTables> =
    LazyLock::new(|| LanguageTables::decode(include_bytes!("tables.bin"), Some(scanner::create)));
