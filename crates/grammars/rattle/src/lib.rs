#![forbid(unsafe_code)]
//! Rattle grammar tables and proof scanner extending Frigg's Rust grammar.
//! The inherited Rust tokens keep their scanner order; `proof_text` comes last.

use std::sync::LazyLock;

use frigg_syntax_tables::{ExternalScanner, LanguageFn, LanguageTables, Lexer};

/// Keeps proof bodies opaque so queries for executable code skip calls inside proofs.
pub const LANGUAGE: LanguageFn = LanguageFn::from_fn(|| &TABLES);

static TABLES: LazyLock<LanguageTables> = LazyLock::new(|| {
    LanguageTables::decode(
        include_bytes!("tables.bin"),
        Some(|| Box::new(Scanner(frigg_grammar_rust::create_scanner()))),
    )
});

struct Scanner(Box<dyn ExternalScanner>);

impl ExternalScanner for Scanner {
    fn serialize(&mut self, buffer: &mut [u8]) -> usize {
        self.0.serialize(buffer)
    }

    fn deserialize(&mut self, buffer: &[u8]) {
        self.0.deserialize(buffer);
    }

    fn scan(&mut self, lexer: &mut Lexer<'_>, valid: &[bool]) -> bool {
        let proof = valid.len() - 1;
        // Rust's last token is the error sentinel. Never consume arbitrary text during recovery.
        if !valid[proof] || valid[proof - 1] {
            return self.0.scan(lexer, valid);
        }
        let start = lexer.position();
        let mut depth = 0usize;
        let mut comments = 0usize;
        while !lexer.eof() {
            let ch = lexer.lookahead();
            if ch == '}' as i32 && depth == 0 && comments == 0 {
                break;
            }
            lexer.advance(false);
            let next = lexer.lookahead();
            if ch == '{' as i32 && next == '-' as i32 {
                comments += 1;
                lexer.advance(false);
            } else if comments != 0 {
                if ch == '-' as i32 && next == '}' as i32 {
                    comments -= 1;
                    lexer.advance(false);
                }
            } else if ch == '-' as i32 && next == '-' as i32 {
                lexer.advance_until(false, |b| b == b'\n');
            } else if ch == '"' as i32 || ch == '«' as i32 {
                let end = if ch == '«' as i32 { '»' } else { '"' };
                while !lexer.eof() {
                    let c = lexer.lookahead();
                    lexer.advance(false);
                    if c == end as i32 {
                        break;
                    }
                    if c == '\\' as i32 {
                        lexer.advance(false);
                    }
                }
            } else if ch == '{' as i32 {
                depth += 1;
            } else if ch == '}' as i32 {
                depth -= 1;
            }
        }
        lexer.mark_end();
        lexer.set_result_symbol(proof as u16);
        lexer.position() > start
    }
}
