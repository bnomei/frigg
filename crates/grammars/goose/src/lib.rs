#![forbid(unsafe_code)]
//! Goose grammar tables and Rust scanner for nested comments and `return from`.
//! `frigg-grammar-convert` extracts `tables.bin` from the Tree-sitter C parser
//! named in `UPSTREAM`.

mod scanner;

use std::sync::LazyLock;

use frigg_syntax_tables::{LanguageFn, LanguageTables, Table};

/// Loads the Goose tables with external comment scanning disabled inside strings.
pub const LANGUAGE: LanguageFn = LanguageFn::from_fn(|| &TABLES);

static TABLES: LazyLock<LanguageTables> = LazyLock::new(|| {
    let mut tables = LanguageTables::decode(include_bytes!("tables.bin"), Some(scanner::create));
    // The external scanner runs first. Inside a string, `/*` belongs to the string lexer.
    let mut modes = tables.lex_modes.to_vec();
    for mode in &mut modes {
        let symbol = tables.lexer.run(b"/*", 0, mode.lex_state).symbol;
        if tables.symbol_names.get(usize::from(symbol)) == Some(&"string_content") {
            mode.external_lex_state = 0;
        }
    }
    tables.lex_modes = Table::leak(modes);
    tables
});
