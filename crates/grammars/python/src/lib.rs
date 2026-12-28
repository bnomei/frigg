//! The Tree-sitter grammar for Python, in Rust.
//!
//! `frigg-grammar-convert` writes `tables.bin` from the C parser named in `UPSTREAM`.
#![forbid(unsafe_code)]

mod scanner;

use std::sync::LazyLock;

use frigg_syntax_tables::{LanguageFn, LanguageTables};

pub const LANGUAGE: LanguageFn = LanguageFn::from_fn(|| &TABLES);

static TABLES: LazyLock<LanguageTables> =
    LazyLock::new(|| LanguageTables::decode(include_bytes!("tables.bin"), Some(scanner::create)));
