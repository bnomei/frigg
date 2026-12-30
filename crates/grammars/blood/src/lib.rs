//! The Tree-sitter grammar for Blood, in Rust.
//!
//! `crates/grammars/update.sh` generates the C parser named in `UPSTREAM` from Frigg's
//! local `grammar.js`. `frigg-grammar-convert` writes `tables.bin`, not `scanner.rs`.
#![forbid(unsafe_code)]

mod scanner;

use std::sync::LazyLock;

use frigg_syntax_tables::{LanguageFn, LanguageTables};

pub const LANGUAGE: LanguageFn = LanguageFn::from_fn(|| &TABLES);

static TABLES: LazyLock<LanguageTables> =
    LazyLock::new(|| LanguageTables::decode(include_bytes!("tables.bin"), Some(scanner::create)));
