#![forbid(unsafe_code)]
//! Python grammar tables and Rust scanner for indentation and string delimiters.
//! `frigg-grammar-convert` extracts `tables.bin` from the Tree-sitter C parser
//! named in `UPSTREAM`.

mod scanner;

use std::sync::LazyLock;

use frigg_syntax_tables::{LanguageFn, LanguageTables};

/// Loads the Python tables once; each parse starts with a fresh scanner.
pub const LANGUAGE: LanguageFn = LanguageFn::from_fn(|| &TABLES);

static TABLES: LazyLock<LanguageTables> =
    LazyLock::new(|| LanguageTables::decode(include_bytes!("tables.bin"), Some(scanner::create)));
