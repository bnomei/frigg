#![forbid(unsafe_code)]
//! Go parse and lexer tables for Frigg's Rust runtime. `crates/grammars/update.sh`
//! generates a Tree-sitter C parser from Frigg's `grammar.js` variant of the grammar
//! named in `UPSTREAM`. `frigg-grammar-convert` extracts `tables.bin` from that parser.

use std::sync::LazyLock;

use frigg_syntax_tables::{LanguageFn, LanguageTables};

/// Go grammar with value arguments to `new` and type parameters on methods.
pub const LANGUAGE: LanguageFn = LanguageFn::from_fn(|| &TABLES);

static TABLES: LazyLock<LanguageTables> =
    LazyLock::new(|| LanguageTables::decode(include_bytes!("tables.bin"), None));
