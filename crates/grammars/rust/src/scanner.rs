//! The external scanner of the Rust grammar: strings, raw strings, floats and block comments.
//!
//! Translated from the `scanner.c` named in `UPSTREAM`. The translation is Mesquite's
//! (<https://github.com/mesa-hills-research/mesquite>, commit 757dd83, MIT).

use frigg_syntax_tables::{ExternalScanner, Lexer};

// These indices follow the order of TokenType in the C scanner.
const STRING_CONTENT: usize = 0;
const STRING_CLOSE: usize = 1;
const RAW_STRING_LITERAL_START: usize = 2;
const RAW_STRING_LITERAL_CONTENT: usize = 3;
const RAW_STRING_LITERAL_END: usize = 4;
const FLOAT_LITERAL: usize = 5;
const BLOCK_OUTER_DOC_MARKER: usize = 6;
const BLOCK_INNER_DOC_MARKER: usize = 7;
const BLOCK_COMMENT_CONTENT: usize = 8;
const LINE_DOC_CONTENT: usize = 9;
const ERROR_SENTINEL: usize = 10;

/// The number of `#` in the raw string that is open here.
#[derive(Default)]
struct Scanner {
    opening_hash_count: u8,
}

// The C runtime does not call setlocale, so these wctype predicates use the
// default C locale, not Rust's Unicode alphabetic/whitespace classifications.
fn is_digit(c: i32) -> bool {
    matches!(c, 0x30..=0x39)
}

fn is_alpha(c: i32) -> bool {
    matches!(c, 0x41..=0x5a | 0x61..=0x7a)
}

fn is_space(c: i32) -> bool {
    matches!(c, 0x09..=0x0d | 0x20)
}

fn is_num_char(c: i32) -> bool {
    c == i32::from(b'_') || is_digit(c)
}

fn process_string(lexer: &mut Lexer<'_>) -> bool {
    let mut has_content = false;
    loop {
        if lexer.lookahead() == i32::from(b'"') || lexer.lookahead() == i32::from(b'\\') {
            break;
        }
        if lexer.eof() {
            return false;
        }
        has_content = true;
        lexer.advance(false);
    }
    lexer.set_result_symbol(STRING_CONTENT as u16);
    lexer.mark_end();
    has_content
}

impl Scanner {
    fn scan_raw_string_start(&mut self, lexer: &mut Lexer<'_>) -> bool {
        if lexer.lookahead() == i32::from(b'b') || lexer.lookahead() == i32::from(b'c') {
            lexer.advance(false);
        }
        if lexer.lookahead() != i32::from(b'r') {
            return false;
        }
        lexer.advance(false);

        let mut opening_hash_count = 0u8;
        while lexer.lookahead() == i32::from(b'#') {
            lexer.advance(false);
            opening_hash_count = opening_hash_count.wrapping_add(1);
        }

        if lexer.lookahead() != i32::from(b'"') {
            return false;
        }
        lexer.advance(false);
        self.opening_hash_count = opening_hash_count;
        lexer.set_result_symbol(RAW_STRING_LITERAL_START as u16);
        true
    }

    fn scan_raw_string_content(&self, lexer: &mut Lexer<'_>) -> bool {
        loop {
            if lexer.eof() {
                return false;
            }
            if lexer.lookahead() == i32::from(b'"') {
                lexer.mark_end();
                lexer.advance(false);
                let mut hash_count = 0u32;
                while lexer.lookahead() == i32::from(b'#')
                    && hash_count < u32::from(self.opening_hash_count)
                {
                    lexer.advance(false);
                    hash_count += 1;
                }
                if hash_count == u32::from(self.opening_hash_count) {
                    lexer.set_result_symbol(RAW_STRING_LITERAL_CONTENT as u16);
                    return true;
                }
            } else {
                lexer.advance(false);
            }
        }
    }

    fn scan_raw_string_end(&self, lexer: &mut Lexer<'_>) -> bool {
        lexer.advance(false);
        for _ in 0..self.opening_hash_count {
            lexer.advance(false);
        }
        lexer.set_result_symbol(RAW_STRING_LITERAL_END as u16);
        true
    }
}

fn process_float_literal(lexer: &mut Lexer<'_>) -> bool {
    lexer.set_result_symbol(FLOAT_LITERAL as u16);
    lexer.advance(false);
    while is_num_char(lexer.lookahead()) {
        lexer.advance(false);
    }

    let mut has_fraction = false;
    let mut has_exponent = false;
    if lexer.lookahead() == i32::from(b'.') {
        has_fraction = true;
        lexer.advance(false);
        if is_alpha(lexer.lookahead()) {
            // `1.max(2)` is a method call, not a floating-point literal.
            return false;
        }
        if lexer.lookahead() == i32::from(b'.') {
            return false;
        }
        while is_num_char(lexer.lookahead()) {
            lexer.advance(false);
        }
    }

    lexer.mark_end();
    if lexer.lookahead() == i32::from(b'e') || lexer.lookahead() == i32::from(b'E') {
        has_exponent = true;
        lexer.advance(false);
        if lexer.lookahead() == i32::from(b'+') || lexer.lookahead() == i32::from(b'-') {
            lexer.advance(false);
        }
        if !is_num_char(lexer.lookahead()) {
            return true;
        }
        lexer.advance(false);
        while is_num_char(lexer.lookahead()) {
            lexer.advance(false);
        }
        lexer.mark_end();
    }

    if !has_exponent && !has_fraction {
        return false;
    }
    if lexer.lookahead() != i32::from(b'u')
        && lexer.lookahead() != i32::from(b'i')
        && lexer.lookahead() != i32::from(b'f')
    {
        return true;
    }
    lexer.advance(false);
    if !is_digit(lexer.lookahead()) {
        return true;
    }
    while is_digit(lexer.lookahead()) {
        lexer.advance(false);
    }
    lexer.mark_end();
    true
}

fn process_line_doc_content(lexer: &mut Lexer<'_>) -> bool {
    lexer.set_result_symbol(LINE_DOC_CONTENT as u16);
    loop {
        if lexer.eof() {
            return true;
        }
        if lexer.lookahead() == i32::from(b'\n') {
            // Keep the newline for Markdown injections.
            lexer.advance(false);
            return true;
        }
        lexer.advance(false);
    }
}

#[derive(Clone, Copy)]
enum BlockCommentState {
    LeftForwardSlash,
    LeftAsterisk,
    Continuing,
}

fn process_block_comment(lexer: &mut Lexer<'_>, valid_symbols: &[bool]) -> bool {
    // C casts lookahead to char here and throughout comment processing. Keep
    // only the low byte, even for non-ASCII code points.
    let mut first = lexer.lookahead() as u8;
    if valid_symbols[BLOCK_INNER_DOC_MARKER] && first == b'!' {
        lexer.set_result_symbol(BLOCK_INNER_DOC_MARKER as u16);
        lexer.advance(false);
        return true;
    }
    if valid_symbols[BLOCK_OUTER_DOC_MARKER] && first == b'*' {
        lexer.advance(false);
        lexer.mark_end();
        if lexer.lookahead() == i32::from(b'/') {
            // An empty block comment, not a doc marker.
            return false;
        }
        if lexer.lookahead() != i32::from(b'*') {
            lexer.set_result_symbol(BLOCK_OUTER_DOC_MARKER as u16);
            return true;
        }
    } else {
        // All branches must consume exactly the saved first character.
        lexer.advance(false);
    }

    if valid_symbols[BLOCK_COMMENT_CONTENT] {
        let mut nesting_depth = 1u32;
        let mut state = match first {
            b'*' => {
                if lexer.lookahead() == i32::from(b'/') {
                    // Empty content, e.g. the end of `/*!*/`.
                    return false;
                }
                BlockCommentState::LeftAsterisk
            }
            b'/' => BlockCommentState::LeftForwardSlash,
            _ => BlockCommentState::Continuing,
        };

        // Like C, accept an unterminated comment for syntax highlighting.
        while !lexer.eof() && nesting_depth != 0 {
            first = lexer.lookahead() as u8;
            match state {
                BlockCommentState::LeftForwardSlash => {
                    if first == b'*' {
                        nesting_depth = nesting_depth.wrapping_add(1);
                    }
                    state = BlockCommentState::Continuing;
                }
                BlockCommentState::LeftAsterisk => {
                    if first == b'*' {
                        lexer.mark_end();
                        state = BlockCommentState::LeftAsterisk;
                    } else {
                        if first == b'/' {
                            nesting_depth = nesting_depth.wrapping_sub(1);
                        }
                        state = BlockCommentState::Continuing;
                    }
                }
                BlockCommentState::Continuing => {
                    lexer.mark_end();
                    match first {
                        b'/' => state = BlockCommentState::LeftForwardSlash,
                        b'*' => state = BlockCommentState::LeftAsterisk,
                        _ => {}
                    }
                }
            }
            lexer.advance(false);
            if first == b'/' && nesting_depth != 0 {
                lexer.mark_end();
            }
        }
        lexer.set_result_symbol(BLOCK_COMMENT_CONTENT as u16);
        return true;
    }
    false
}

impl ExternalScanner for Scanner {
    fn scan(&mut self, lexer: &mut Lexer<'_>, valid_symbols: &[bool]) -> bool {
        // The sentinel detects error recovery, when all tokens are valid.
        if valid_symbols[ERROR_SENTINEL] {
            return false;
        }
        if valid_symbols[BLOCK_COMMENT_CONTENT]
            || valid_symbols[BLOCK_INNER_DOC_MARKER]
            || valid_symbols[BLOCK_OUTER_DOC_MARKER]
        {
            return process_block_comment(lexer, valid_symbols);
        }
        if valid_symbols[STRING_CONTENT] && !valid_symbols[FLOAT_LITERAL] && process_string(lexer) {
            return true;
        }
        // Empty content before a quote falls through to STRING_CLOSE.
        if valid_symbols[STRING_CLOSE] && lexer.lookahead() == i32::from(b'"') {
            lexer.advance(false);
            lexer.set_result_symbol(STRING_CLOSE as u16);
            lexer.mark_end();
            return true;
        }
        if valid_symbols[LINE_DOC_CONTENT] {
            return process_line_doc_content(lexer);
        }
        while is_space(lexer.lookahead()) {
            lexer.advance(true);
        }
        if valid_symbols[RAW_STRING_LITERAL_START]
            && (lexer.lookahead() == i32::from(b'r')
                || lexer.lookahead() == i32::from(b'b')
                || lexer.lookahead() == i32::from(b'c'))
        {
            return self.scan_raw_string_start(lexer);
        }
        if valid_symbols[RAW_STRING_LITERAL_CONTENT] {
            return self.scan_raw_string_content(lexer);
        }
        if valid_symbols[RAW_STRING_LITERAL_END] && lexer.lookahead() == i32::from(b'"') {
            return self.scan_raw_string_end(lexer);
        }
        if valid_symbols[FLOAT_LITERAL] && is_digit(lexer.lookahead()) {
            return process_float_literal(lexer);
        }
        false
    }

    fn serialize(&mut self, buffer: &mut [u8]) -> usize {
        buffer[0] = self.opening_hash_count;
        1
    }

    fn deserialize(&mut self, buffer: &[u8]) {
        self.opening_hash_count = if buffer.len() == 1 { buffer[0] } else { 0 };
    }
}

/// For grammars that extend Rust's external token list in order, including Rattle.
pub fn create() -> Box<dyn ExternalScanner> {
    Box::new(Scanner::default())
}
