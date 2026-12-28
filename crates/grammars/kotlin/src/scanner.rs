//! The external scanner of the Kotlin grammar, translated from the `scanner.c` named in `UPSTREAM`.
//!
//! It ends statements without a semicolon, ends import lists, and reads strings with interpolation
//! and nested block comments. Upstream took its semicolons from tree-sitter-javascript and its
//! strings and comments from tree-sitter-julia.

use frigg_syntax_tables::{ExternalScanner, Lexer, SERIALIZATION_BUFFER_SIZE};

const AUTOMATIC_SEMICOLON: u16 = 0;
const IMPORT_LIST_DELIMITER: u16 = 1;
const SAFE_NAV: u16 = 2;
const MULTILINE_COMMENT: u16 = 3;
const STRING_START: u16 = 4;
const STRING_END: u16 = 5;
const STRING_CONTENT: u16 = 6;

const QUOTE: u8 = b'"';
/// `"""`. A quote is an even number, so the next one stands for three of them.
const TRIPLE_QUOTE: u8 = QUOTE + 1;

/// The delimiters of the strings that are open here, innermost last.
#[derive(Default)]
struct Scanner {
    delimiters: Vec<u8>,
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

    fn serialize(&mut self, buffer: &mut [u8]) -> usize {
        buffer[..self.delimiters.len()].copy_from_slice(&self.delimiters);
        self.delimiters.len()
    }

    fn deserialize(&mut self, buffer: &[u8]) {
        self.delimiters.clear();
        self.delimiters.extend_from_slice(buffer);
    }
}

// C's character classes in the "C" locale, which knows only ASCII.

fn is_space(c: i32) -> bool {
    matches!(c, 0x09..=0x0d | 0x20)
}

fn is_digit(c: i32) -> bool {
    matches!(c, 0x30..=0x39)
}

fn is_alphabetic(c: i32) -> bool {
    matches!(c, 0x41..=0x5a | 0x61..=0x7a)
}

/// The character, if it is ASCII. NUL is also the end of the input.
fn ascii(c: i32) -> Option<u8> {
    u8::try_from(c).ok().filter(u8::is_ascii)
}

fn sees(lexer: &Lexer<'_>, byte: u8) -> bool {
    lexer.lookahead() == i32::from(byte)
}

impl Scanner {
    fn token(&mut self, lexer: &mut Lexer<'_>, valid_symbols: &[bool]) -> Option<u16> {
        let valid = |token: u16| valid_symbols[usize::from(token)];
        if valid(AUTOMATIC_SEMICOLON) {
            if automatic_semicolon(lexer) {
                return Some(AUTOMATIC_SEMICOLON);
            }
            if valid(SAFE_NAV) && sees(lexer, b'?') {
                return safe_navigation(lexer);
            }
            // A string or a comment may still follow.
        }
        if valid(IMPORT_LIST_DELIMITER) {
            return import_list_ends(lexer).then_some(IMPORT_LIST_DELIMITER);
        }
        if valid(STRING_CONTENT)
            && let Some(token) = self.string_content(lexer)
        {
            return Some(token);
        }
        while is_space(lexer.lookahead()) {
            lexer.advance(true);
        }
        if valid(STRING_START) && self.string_start(lexer) {
            return Some(STRING_START);
        }
        if valid(MULTILINE_COMMENT) && block_comment(lexer) {
            return Some(MULTILINE_COMMENT);
        }
        if valid(SAFE_NAV) {
            return safe_navigation(lexer);
        }
        None
    }

    fn string_start(&mut self, lexer: &mut Lexer<'_>) -> bool {
        // C aborts the process when the state does not fit the buffer.
        if !sees(lexer, QUOTE) || self.delimiters.len() >= SERIALIZATION_BUFFER_SIZE {
            return false;
        }
        lexer.advance(false);
        lexer.mark_end();
        for _ in 1..3 {
            if !sees(lexer, QUOTE) {
                self.delimiters.push(QUOTE);
                return true;
            }
            lexer.advance(false);
        }
        lexer.mark_end();
        self.delimiters.push(TRIPLE_QUOTE);
        true
    }

    /// Text up to an interpolation or the end of the string, or that end.
    fn string_content(&mut self, lexer: &mut Lexer<'_>) -> Option<u16> {
        let triple = *self.delimiters.last()? == TRIPLE_QUOTE;
        let mut has_content = false;
        while lexer.lookahead() != 0 {
            if sees(lexer, b'$') {
                if has_content {
                    return Some(STRING_CONTENT);
                }
                lexer.advance(false);
                if is_alphabetic(lexer.lookahead()) || sees(lexer, b'{') {
                    return None;
                }
                lexer.mark_end();
                return Some(STRING_CONTENT);
            }
            if sees(lexer, b'\\') {
                lexer.advance(false);
                if sees(lexer, b'$') {
                    // An escaped dollar sign. It can be the last character of the string.
                    lexer.advance(false);
                    if sees(lexer, QUOTE) {
                        return Some(self.string_end(lexer));
                    }
                }
            } else if sees(lexer, QUOTE) {
                if triple {
                    return Some(self.quotes_in_triple(lexer, has_content));
                }
                if has_content {
                    lexer.mark_end();
                    return Some(STRING_CONTENT);
                }
                return Some(self.string_end(lexer));
            }
            lexer.advance(false);
            has_content = true;
        }
        None
    }

    fn string_end(&mut self, lexer: &mut Lexer<'_>) -> u16 {
        self.delimiters.pop();
        lexer.advance(false);
        lexer.mark_end();
        STRING_END
    }

    /// One or two quotes are content. Three or more end the string, and all of them belong to its end.
    fn quotes_in_triple(&mut self, lexer: &mut Lexer<'_>, has_content: bool) -> u16 {
        lexer.mark_end();
        for _ in 1..3 {
            lexer.advance(false);
            if !sees(lexer, QUOTE) {
                lexer.mark_end();
                return STRING_CONTENT;
            }
        }
        if has_content {
            // The content ends before the quotes, and the next scan reads them.
            return STRING_CONTENT;
        }
        lexer.mark_end();
        while sees(lexer, QUOTE) {
            lexer.advance(false);
            lexer.mark_end();
        }
        self.delimiters.pop();
        STRING_END
    }
}

fn block_comment(lexer: &mut Lexer<'_>) -> bool {
    for byte in *b"/*" {
        if !sees(lexer, byte) {
            return false;
        }
        lexer.advance(false);
    }
    let mut after_star = false;
    let mut depth = 1u32;
    loop {
        match ascii(lexer.lookahead()) {
            Some(0) => return false,
            Some(b'*') => {
                lexer.advance(false);
                after_star = true;
            }
            Some(b'/') => {
                lexer.advance(false);
                if after_star {
                    after_star = false;
                    depth -= 1;
                    if depth == 0 {
                        lexer.mark_end();
                        return true;
                    }
                } else if sees(lexer, b'*') {
                    depth += 1;
                    lexer.advance(false);
                }
            }
            _ => {
                lexer.advance(false);
                after_star = false;
            }
        }
    }
}

/// Skips blank space, and fails at a `/`, which may start a comment.
fn skip_space(lexer: &mut Lexer<'_>) -> bool {
    while is_space(lexer.lookahead()) {
        lexer.advance(true);
    }
    !sees(lexer, b'/')
}

/// Skips the character here and then `rest`, as far as it matches.
fn skip_word(lexer: &mut Lexer<'_>, rest: &str) -> bool {
    lexer.advance(true);
    for byte in rest.bytes() {
        if !sees(lexer, byte) {
            return false;
        }
        lexer.advance(true);
    }
    true
}

fn semicolon(lexer: &mut Lexer<'_>) -> bool {
    lexer.advance(false);
    lexer.mark_end();
    true
}

fn automatic_semicolon(lexer: &mut Lexer<'_>) -> bool {
    lexer.mark_end();
    let mut same_line = true;
    while same_line {
        let c = lexer.lookahead();
        if c == 0 && lexer.eof() {
            return true;
        }
        if sees(lexer, b';') {
            return semicolon(lexer);
        }
        if !is_space(c) {
            break;
        }
        lexer.advance(true);
        if c == i32::from(b'\r') && sees(lexer, b'\n') {
            lexer.advance(true);
        }
        same_line = c != i32::from(b'\n') && c != i32::from(b'\r');
    }
    if !skip_space(lexer) {
        return false;
    }

    let next = ascii(lexer.lookahead());
    if same_line {
        return match next {
            Some(b'e') => !skip_word(lexer, "lse"),
            Some(b'i') => skip_word(lexer, "mport"),
            Some(b';') => semicolon(lexer),
            _ => false,
        };
    }
    match next {
        Some(
            b',' | b'.' | b':' | b'*' | b'%' | b'>' | b'<' | b'=' | b'{' | b'[' | b'(' | b'?'
            | b'|' | b'&',
        ) => false,
        // A new statement starts with `++`, `--`, `+1` or `-1`, but not with a binary operator.
        Some(sign @ (b'+' | b'-')) => {
            lexer.advance(true);
            sees(lexer, sign) || is_digit(lexer.lookahead())
        }
        Some(b'!') => {
            lexer.advance(true);
            !sees(lexer, b'=')
        }
        Some(b'e') => !skip_word(lexer, "lse"),
        // Not before `in` and `instanceof`, but before names and imports.
        Some(b'i') => {
            lexer.advance(true);
            if !sees(lexer, b'n') {
                return true;
            }
            lexer.advance(true);
            is_alphabetic(lexer.lookahead()) && !skip_word(lexer, "stanceof")
        }
        Some(b';') => semicolon(lexer),
        _ => true,
    }
}

/// `?.`, also with blank space before or inside it.
fn safe_navigation(lexer: &mut Lexer<'_>) -> Option<u16> {
    lexer.mark_end();
    for byte in *b"?." {
        if !skip_space(lexer) || !sees(lexer, byte) {
            return None;
        }
        lexer.advance(false);
    }
    lexer.mark_end();
    Some(SAFE_NAV)
}

fn is_blank(c: i32) -> bool {
    matches!(c, 0x20 | 0x09 | 0x0b)
}

/// Reads one line break, `\n`, `\r` or `\r\n`, after optional blank space.
fn line_break(lexer: &mut Lexer<'_>) -> bool {
    let mut after_return = false;
    loop {
        let c = lexer.lookahead();
        if is_blank(c) {
            lexer.advance(false);
        } else if c == i32::from(b'\n') {
            lexer.advance(false);
            return true;
        } else if c == i32::from(b'\r') && !after_return {
            after_return = true;
            lexer.advance(false);
        } else {
            return after_return;
        }
    }
}

/// Whether the imports end here: with the input, with an empty line, or because the next line is
/// something else.
fn import_list_ends(lexer: &mut Lexer<'_>) -> bool {
    lexer.mark_end();
    if lexer.eof() {
        return true;
    }
    if !line_break(lexer) {
        return false;
    }
    if line_break(lexer) {
        lexer.mark_end();
        return true;
    }
    !sees(lexer, b'i') || !skip_word(lexer, "mport")
}
