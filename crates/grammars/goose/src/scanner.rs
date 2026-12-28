//! The external scanner of the Goose grammar, translated from the `scanner.c` named in `UPSTREAM`.
//!
//! It reads block comments, which nest. It also reads `from` right after `return`: a keyword in
//! `return from f`, where a name follows, and else the name of a variable.

use frigg_syntax_tables::{ExternalScanner, Lexer};

const BLOCK_COMMENT: u16 = 0;
const RETURN_FROM: u16 = 1;
const FROM_NAME: u16 = 2;

struct Scanner;

pub(crate) fn create() -> Box<dyn ExternalScanner> {
    Box::new(Scanner)
}

impl ExternalScanner for Scanner {
    fn scan(&mut self, lexer: &mut Lexer<'_>, valid_symbols: &[bool]) -> bool {
        let valid = |token: u16| valid_symbols[usize::from(token)];
        // `from` is a keyword right after `return` only. The grammar's own tokens cover the others.
        if !valid(BLOCK_COMMENT) && !valid(RETURN_FROM) {
            return false;
        }
        while is_space(lexer) || lexer.lookahead() == 0xfeff {
            lexer.advance(true);
        }
        let token = if lexer.lookahead() == i32::from(b'f') {
            if !valid(RETURN_FROM) {
                return false;
            }
            return_from(lexer).filter(|&token| valid(token))
        } else if valid(BLOCK_COMMENT) {
            block_comment(lexer)
        } else {
            None
        };
        if let Some(token) = token {
            lexer.set_result_symbol(token);
        }
        token.is_some()
    }

    fn serialize(&mut self, _buffer: &mut [u8]) -> usize {
        0
    }

    fn deserialize(&mut self, _buffer: &[u8]) {}
}

fn eat(lexer: &mut Lexer<'_>, byte: u8) -> bool {
    let found = lexer.lookahead() == i32::from(byte);
    if found {
        lexer.advance(false);
    }
    found
}

/// The next character when it is ASCII.
fn ascii(lexer: &Lexer<'_>) -> Option<u8> {
    u8::try_from(lexer.lookahead()).ok().filter(u8::is_ascii)
}

fn is_space(lexer: &Lexer<'_>) -> bool {
    matches!(lexer.lookahead(), 0x09..=0x0d | 0x20)
}

fn is_name_start(lexer: &Lexer<'_>) -> bool {
    ascii(lexer).is_some_and(|byte| byte.is_ascii_alphabetic() || byte == b'_')
}

fn is_name_character(lexer: &Lexer<'_>) -> bool {
    is_name_start(lexer) || ascii(lexer).is_some_and(|byte| byte.is_ascii_digit())
}

fn return_from(lexer: &mut Lexer<'_>) -> Option<u16> {
    if !b"from".iter().all(|&byte| eat(lexer, byte)) || is_name_character(lexer) {
        return None;
    }
    lexer.mark_end();
    Some(if name_follows(lexer) {
        RETURN_FROM
    } else {
        FROM_NAME
    })
}

/// Whether an identifier or `::` follows. `as` is a keyword: `return from as i64` converts a
/// variable `from`.
fn name_follows(lexer: &mut Lexer<'_>) -> bool {
    while is_space(lexer) {
        lexer.advance(false);
    }
    if eat(lexer, b':') {
        return lexer.lookahead() == i32::from(b':');
    }
    if !is_name_start(lexer) {
        return false;
    }
    let is_as = eat(lexer, b'a') && eat(lexer, b's') && !is_name_character(lexer);
    // C reads to the end of the name, and the two are compared by where they stop.
    while is_name_character(lexer) {
        lexer.advance(false);
    }
    !is_as
}

/// A comment without an end goes on to the end of the file.
fn block_comment(lexer: &mut Lexer<'_>) -> Option<u16> {
    if !eat(lexer, b'/') || !eat(lexer, b'*') {
        return None;
    }
    let mut depth = 1u32;
    while depth > 0 && !lexer.eof() {
        if eat(lexer, b'*') {
            if eat(lexer, b'/') {
                depth -= 1;
            }
        } else if eat(lexer, b'/') {
            if eat(lexer, b'*') {
                depth += 1;
            }
        } else {
            lexer.advance(false);
        }
    }
    lexer.mark_end();
    Some(BLOCK_COMMENT)
}
