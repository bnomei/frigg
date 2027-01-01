#![forbid(unsafe_code)]
//! Lua grammar tables and Rust scanner for quoted strings, long strings and comments.
//! `frigg-grammar-convert` extracts `tables.bin` from the Tree-sitter C parser
//! named in `UPSTREAM`.

mod scanner;

use std::sync::LazyLock;

use frigg_syntax_tables::{LanguageFn, LanguageTables, Table};

/// Adjusts Lua's lexer modes on first use so unescaped newlines stop quoted text.
pub const LANGUAGE: LanguageFn = LanguageFn::from_fn(|| &TABLES);

static TABLES: LazyLock<LanguageTables> = LazyLock::new(|| {
    let mut tables = LanguageTables::decode(include_bytes!("tables.bin"), Some(scanner::create));
    // The generated lexer lets quoted text cross raw newlines. Give the scanner just
    // those two text tokens, retaining the grammar's quote and escape tokens.
    let quoted = [
        "_doublequote_string_content_token1",
        "_singlequote_string_content_token1",
    ]
    .map(|name| {
        tables
            .symbol_names
            .iter()
            .position(|&n| n == name)
            .expect("Lua string content") as u16
    });
    let scanner = tables.external_scanner.as_mut().expect("Lua scanner");
    let old_width = scanner.symbol_map.len();
    let first_mode = scanner.states.len() / old_width;
    scanner.symbol_map.extend(quoted);
    let width = scanner.symbol_map.len();
    tables.external_token_count = width as u32;
    scanner.states = scanner
        .states
        .chunks_exact(old_width)
        .flat_map(|row| row.iter().copied().chain([false; 2]))
        .collect();
    for token in old_width..width {
        scanner.states.extend((0..width).map(|i| i == token));
    }

    // Identify text modes by what the internal lexer would read, not state numbers.
    // A long comment must never start inside a quoted string or a line comment.
    let mut modes = tables.lex_modes.to_vec();
    for mode in &mut modes {
        let symbol = tables.lexer.run(b"--[[", 0, mode.lex_state).symbol;
        if let Some(i) = quoted.iter().position(|&text| text == symbol) {
            mode.lex_state = 0;
            mode.external_lex_state = (first_mode + i) as u16;
        } else if tables.symbol_names.get(usize::from(symbol)) == Some(&"comment_content") {
            mode.external_lex_state = 0;
        }
    }
    tables.lex_modes = Table::leak(modes);
    tables
});
