//! The external scanner of the Lua grammar, translated from the `scanner.c` named in `UPSTREAM`.
//!
//! It reads long comments, `--[==[ ... ]==]`, and long strings, `[==[ ... ]==]`, whose brackets must
//! have the same number of `=`.

use std::ops::RangeInclusive;

use frigg_syntax_tables::{ExternalScanner, Lexer};

const BLOCK_COMMENT_START: u16 = 0;
const BLOCK_COMMENT_CONTENT: u16 = 1;
const BLOCK_COMMENT_END: u16 = 2;
const BLOCK_STRING_START: u16 = 3;
const BLOCK_STRING_CONTENT: u16 = 4;
const BLOCK_STRING_END: u16 = 5;

/// The number of `=` in the brackets of the comment or string that is open here.
#[derive(Default)]
struct Scanner {
    level: u8,
    /// Where no closing brackets follow, for each number of `=` that was looked for. While the parser
    /// recovers from an error, it asks for the content of a comment at every token. This is no state
    /// of the scanner, because it depends only on the file.
    unclosed: Vec<(u8, RangeInclusive<usize>)>,
}

pub(crate) fn create() -> Box<dyn ExternalScanner> {
    Box::new(Scanner::default())
}

impl ExternalScanner for Scanner {
    fn scan(&mut self, lexer: &mut Lexer<'_>, valid_symbols: &[bool]) -> bool {
        match self.token(lexer, valid_symbols) {
            Some(token) => {
                lexer.set_result_symbol(token);
                true
            }
            None => false,
        }
    }

    /// The first byte is an ending character in C, which is always 0.
    fn serialize(&mut self, buffer: &mut [u8]) -> usize {
        buffer[..2].copy_from_slice(&[0, self.level]);
        2
    }

    /// Without a saved state C keeps the one it has.
    fn deserialize(&mut self, buffer: &[u8]) {
        if let [_, level] = buffer {
            self.level = *level;
        }
    }
}

fn eat(lexer: &mut Lexer<'_>, byte: u8) -> bool {
    let found = lexer.lookahead() == i32::from(byte);
    if found {
        lexer.advance(false);
    }
    found
}

/// `[==[` or `]==]`, and the number of `=` in it. What was read stays read when it is neither.
fn brackets(lexer: &mut Lexer<'_>, bracket: u8, level: Option<u8>) -> Option<u8> {
    if !eat(lexer, bracket) {
        return None;
    }
    let mut count = 0u8;
    while eat(lexer, b'=') {
        count = count.wrapping_add(1);
    }
    (level.is_none_or(|level| level == count) && eat(lexer, bracket)).then_some(count)
}

impl Scanner {
    /// The rules go on from where the one before them stopped, as in C. No rule finds anything after
    /// content without an end, because that is read up to the end of the file or a NUL.
    fn token(&mut self, lexer: &mut Lexer<'_>, valid_symbols: &[bool]) -> Option<u16> {
        let valid = |token: u16| valid_symbols[usize::from(token)];
        if valid(BLOCK_STRING_END) && self.end(lexer) {
            return Some(BLOCK_STRING_END);
        }
        if valid(BLOCK_STRING_CONTENT) {
            return self.content(lexer).then_some(BLOCK_STRING_CONTENT);
        }
        if valid(BLOCK_COMMENT_END) && self.end(lexer) {
            return Some(BLOCK_COMMENT_END);
        }
        if valid(BLOCK_COMMENT_CONTENT) {
            return self.content(lexer).then_some(BLOCK_COMMENT_CONTENT);
        }

        while matches!(lexer.lookahead(), 0x09..=0x0d | 0x20) {
            lexer.advance(true);
        }
        if valid(BLOCK_STRING_START) && self.start(lexer) {
            return Some(BLOCK_STRING_START);
        }
        if valid(BLOCK_COMMENT_START) && eat(lexer, b'-') && eat(lexer, b'-') {
            lexer.mark_end();
            if self.start(lexer) {
                lexer.mark_end();
                return Some(BLOCK_COMMENT_START);
            }
        }
        None
    }

    fn start(&mut self, lexer: &mut Lexer<'_>) -> bool {
        let level = brackets(lexer, b'[', None);
        self.level = level.unwrap_or(self.level);
        level.is_some()
    }

    fn end(&mut self, lexer: &mut Lexer<'_>) -> bool {
        let ended = brackets(lexer, b']', Some(self.level)).is_some();
        if ended {
            self.level = 0;
        }
        ended
    }

    /// Everything up to the closing brackets. They are read but not part of the token.
    fn content(&mut self, lexer: &mut Lexer<'_>) -> bool {
        let start = lexer.position();
        let mut unclosed = self.unclosed.iter();
        if unclosed.any(|(level, places)| *level == self.level && places.contains(&start)) {
            return false;
        }
        while lexer.lookahead() != 0 {
            if lexer.lookahead() != i32::from(b']') {
                lexer.advance(false);
                continue;
            }
            lexer.mark_end();
            if brackets(lexer, b']', Some(self.level)).is_some() {
                return true;
            }
        }
        self.unclosed.retain(|(level, _)| *level != self.level);
        self.unclosed.push((self.level, start..=lexer.position()));
        false
    }
}
