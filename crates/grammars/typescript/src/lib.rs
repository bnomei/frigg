#![forbid(unsafe_code)]
//! TypeScript and TSX use separate grammar tables and the same Rust scanner implementation.
//! `crates/grammars/update.sh` generates both Tree-sitter C parsers from Frigg's
//! `grammar.js` variant of the grammar in `UPSTREAM`. `frigg-grammar-convert`
//! writes one `tables.bin` per dialect.

mod scanner;

use std::sync::LazyLock;

use frigg_syntax_tables::{LanguageFn, LanguageTables};

/// TypeScript with angle-bracket type assertions, as in `<T>value`.
pub const LANGUAGE_TYPESCRIPT: LanguageFn = LanguageFn::from_fn(|| &TYPESCRIPT);
/// TypeScript with JSX elements in place of angle-bracket type assertions.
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
