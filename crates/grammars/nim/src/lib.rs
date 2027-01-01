#![forbid(unsafe_code)]
//! Nim grammar tables and Rust scanner for indentation-based layout.
//! `frigg-grammar-convert` extracts `tables.bin` from the Tree-sitter C parser
//! named in `UPSTREAM`.

mod scanner;

use std::sync::LazyLock;

use frigg_syntax_tables::{LanguageFn, LanguageTables};

/// Shares the Nim tables across parses while each scanner keeps its own layout stack.
pub const LANGUAGE: LanguageFn = LanguageFn::from_fn(|| &TABLES);

static TABLES: LazyLock<LanguageTables> =
    LazyLock::new(|| LanguageTables::decode(include_bytes!("tables.bin"), Some(scanner::create)));
