//! The Tree-sitter grammars for TypeScript and TSX, in Rust.
//!
//! `grammar.js` is Frigg's own version of the grammar named in `UPSTREAM`. `crates/grammars/update.sh`
//! generates two C parsers from it, from which `frigg-grammar-convert` writes each `tables.bin`.
#![forbid(unsafe_code)]

mod scanner;

use std::sync::LazyLock;

use frigg_syntax_tables::{LanguageFn, LanguageTables};

pub const LANGUAGE_TYPESCRIPT: LanguageFn = LanguageFn::from_fn(|| &TYPESCRIPT);
pub const LANGUAGE_TSX: LanguageFn = LanguageFn::from_fn(|| &TSX);

static TYPESCRIPT: LazyLock<LanguageTables> = LazyLock::new(|| {
    LanguageTables::decode(
        include_bytes!("typescript/tables.bin"),
        Some(scanner::create),
    )
});

static TSX: LazyLock<LanguageTables> = LazyLock::new(|| {
    LanguageTables::decode(include_bytes!("tsx/tables.bin"), Some(scanner::create))
});
