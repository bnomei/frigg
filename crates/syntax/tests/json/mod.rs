//! The JSON grammar for the runtime's tests, converted from tree-sitter-json 0.24.8.

use std::sync::LazyLock;

use frigg_syntax::{Language, Parser, Tree};
use frigg_syntax_tables::{LanguageFn, LanguageTables};

static TABLES: LazyLock<LanguageTables> =
    LazyLock::new(|| LanguageTables::decode(include_bytes!("tables.bin"), None));

pub fn language() -> Language {
    LanguageFn::from_fn(|| &TABLES).into()
}

pub fn parse(source: &str) -> Tree {
    Parser::new(language())
        .parse(source)
        .expect("the source is short")
}
