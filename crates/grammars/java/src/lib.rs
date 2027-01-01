#![forbid(unsafe_code)]
//! Java parse and lexer tables for Frigg's Rust runtime. `frigg-grammar-convert`
//! extracts `tables.bin` from the Tree-sitter C parser named in `UPSTREAM`.

use std::sync::LazyLock;

use frigg_syntax_tables::{LanguageFn, LanguageTables};

/// Loads the Java grammar on first use without an external scanner.
pub const LANGUAGE: LanguageFn = LanguageFn::from_fn(|| &TABLES);

static TABLES: LazyLock<LanguageTables> =
    LazyLock::new(|| LanguageTables::decode(include_bytes!("tables.bin"), None));
