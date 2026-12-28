//! The external scanner of the PHP grammar, translated from the `scanner.h` named in `UPSTREAM`, and
//! changed so that heredocs and nowdocs end where they do in PHP.
//!
//! It reads the text of strings around variables and escapes, heredocs and nowdocs up to their
//! closing word, and the semicolon that `?>` stands for.

use frigg_syntax_tables::{ExternalScanner, Lexer, SERIALIZATION_BUFFER_SIZE};

const AUTOMATIC_SEMICOLON: u16 = 0;
const ENCAPSED_STRING_CHARS: u16 = 1;
const ENCAPSED_STRING_CHARS_AFTER_VARIABLE: u16 = 2;
const EXECUTION_STRING_CHARS: u16 = 3;
const EXECUTION_STRING_CHARS_AFTER_VARIABLE: u16 = 4;
const ENCAPSED_STRING_CHARS_HEREDOC: u16 = 5;
const ENCAPSED_STRING_CHARS_AFTER_VARIABLE_HEREDOC: u16 = 6;
const EOF_TOKEN: u16 = 7;
const HEREDOC_START: u16 = 8;
const HEREDOC_END: u16 = 9;
const NOWDOC_STRING: u16 = 10;
const NEW_LINE: u16 = 11;
const LAST_NEW_LINE: u16 = 12;
/// Valid only while the parser recovers from an error, when it allows every token.
const SENTINEL_ERROR: u16 = 13;

/// The closing words of the heredocs that are open here, innermost last.
#[derive(Default)]
struct Scanner {
    words: Vec<Vec<i32>>,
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

    /// The number of words, and for each a byte that is always 0, its length and its characters. A
    /// state that does not fit is saved as none at all.
    fn serialize(&mut self, buffer: &mut [u8]) -> usize {
        buffer[0] = self.words.len() as u8;
        let mut size = 1;
        for word in &self.words {
            let end = size + 5 + word.len() * 4;
            if end >= SERIALIZATION_BUFFER_SIZE {
                return 0;
            }
            buffer[size] = 0;
            let numbers = std::iter::once(word.len() as i32).chain(word.iter().copied());
            for (bytes, number) in buffer[size + 1..end]
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(numbers)
            {
                *bytes = number.to_ne_bytes();
            }
            size = end;
        }
        size
    }

    fn deserialize(&mut self, buffer: &[u8]) {
        self.words.clear();
        let Some((count, mut rest)) = buffer.split_first() else {
            return;
        };
        for _ in 0..*count {
            let Some(([_, length @ ..], words)) = rest.split_first_chunk::<5>() else {
                return;
            };
            let length = u32::from_ne_bytes(*length) as usize * 4;
            let Some((word, after)) = words.split_at_checked(length) else {
                return;
            };
            let characters = word.as_chunks::<4>().0.iter();
            self.words
                .push(characters.map(|bytes| i32::from_ne_bytes(*bytes)).collect());
            rest = after;
        }
    }
}

// C's character classes in the "C" locale, which knows only ASCII.

fn is_space(c: i32) -> bool {
    matches!(c, 0x09..=0x0d | 0x20)
}

fn is_line_break(c: i32) -> bool {
    matches!(c, 0x0a | 0x0d)
}

fn is_digit(c: i32) -> bool {
    matches!(c, 0x30..=0x39)
}

fn is_name(c: i32) -> bool {
    is_digit(c) || matches!(c, 0x41..=0x5a | 0x61..=0x7a | 0x5f | 0x80..)
}

/// The character, if it is ASCII. NUL is also the end of the input.
fn ascii(c: i32) -> Option<u8> {
    u8::try_from(c).ok().filter(u8::is_ascii)
}

fn sees(lexer: &Lexer<'_>, byte: u8) -> bool {
    lexer.lookahead() == i32::from(byte)
}

/// PHP indents the closing word of a heredoc with nothing else.
fn is_indentation(c: i32) -> bool {
    matches!(c, 0x09 | 0x20)
}

fn blank_lines(lexer: &mut Lexer<'_>) {
    while is_indentation(lexer.lookahead()) || is_line_break(lexer.lookahead()) {
        lexer.advance(false);
    }
}

/// Reads the indentation of a line, and returns whether there was any.
fn indentation(lexer: &mut Lexer<'_>) -> bool {
    let mut found = false;
    while is_indentation(lexer.lookahead()) {
        lexer.advance(false);
        found = true;
    }
    found
}

/// Reads blank space and line comments, and fails at a `/` that starts none.
fn space_and_comments(lexer: &mut Lexer<'_>) -> bool {
    loop {
        while is_space(lexer.lookahead()) {
            lexer.advance(false);
        }
        if !sees(lexer, b'/') {
            return true;
        }
        lexer.advance(false);
        if !sees(lexer, b'/') {
            return false;
        }
        while lexer.lookahead() != 0 && !sees(lexer, b'\n') {
            lexer.advance(false);
        }
    }
}

/// The `escape_sequence` rule of the grammar, after the backslash. The grammar itself deals with a
/// `\u` that is no escape, as in `"\u{$a}"`.
fn is_escape(lexer: &mut Lexer<'_>) -> bool {
    match ascii(lexer.lookahead()) {
        Some(b'n' | b'r' | b't' | b'v' | b'e' | b'f' | b'\\' | b'$' | b'"' | b'u') => true,
        Some(b'x') => {
            lexer.advance(false);
            ascii(lexer.lookahead()).is_some_and(|c| c.is_ascii_hexdigit())
        }
        Some(c) => matches!(c, b'0'..=b'7'),
        None => false,
    }
}

impl Scanner {
    fn token(&mut self, lexer: &mut Lexer<'_>, valid_symbols: &[bool]) -> Option<u16> {
        let valid = |token: u16| valid_symbols[usize::from(token)];
        if valid(SENTINEL_ERROR) {
            return None;
        }
        lexer.mark_end();
        if (valid(NEW_LINE) || valid(LAST_NEW_LINE)) && is_line_break(lexer.lookahead()) {
            return self.line_break(lexer, valid(NOWDOC_STRING));
        }
        for (token, after_variable, kind) in [
            (ENCAPSED_STRING_CHARS_AFTER_VARIABLE, true, Kind::String),
            (ENCAPSED_STRING_CHARS, false, Kind::String),
            (EXECUTION_STRING_CHARS_AFTER_VARIABLE, true, Kind::Command),
            (EXECUTION_STRING_CHARS, false, Kind::Command),
            (
                ENCAPSED_STRING_CHARS_AFTER_VARIABLE_HEREDOC,
                true,
                Kind::Heredoc,
            ),
            (ENCAPSED_STRING_CHARS_HEREDOC, false, Kind::Heredoc),
        ] {
            if valid(token) {
                return string_text(lexer, after_variable, kind).then_some(token);
            }
        }
        if valid(NOWDOC_STRING) {
            blank_lines(lexer);
            return nowdoc_text(lexer).then_some(NOWDOC_STRING);
        }
        if valid(HEREDOC_END) {
            return self.heredoc_end(lexer).then_some(HEREDOC_END);
        }

        if !space_and_comments(lexer) {
            return None;
        }
        if valid(EOF_TOKEN) && lexer.eof() {
            return Some(EOF_TOKEN);
        }
        if valid(HEREDOC_START) {
            let mut word = Vec::new();
            while is_name(lexer.lookahead()) {
                word.push(lexer.lookahead());
                lexer.advance(false);
            }
            if word.is_empty() {
                return None;
            }
            lexer.mark_end();
            self.words.push(word);
            return Some(HEREDOC_START);
        }
        if valid(AUTOMATIC_SEMICOLON) && sees(lexer, b'?') {
            lexer.advance(false);
            return sees(lexer, b'>').then_some(AUTOMATIC_SEMICOLON);
        }
        None
    }

    fn heredoc_end(&mut self, lexer: &mut Lexer<'_>) -> bool {
        let Some(word) = self.words.last() else {
            return false;
        };
        while is_indentation(lexer.lookahead()) || is_line_break(lexer.lookahead()) {
            lexer.advance(true);
        }
        let mut length = 0;
        let mut same = true;
        while is_name(lexer.lookahead()) {
            same &= word.get(length) == Some(&lexer.lookahead());
            length += 1;
            lexer.advance(false);
        }
        if !same || length != word.len() {
            return false;
        }
        lexer.mark_end();
        self.words.pop();
        true
    }

    /// A line break in a heredoc or nowdoc. The last one also stands for the blank lines after it.
    ///
    /// PHP ends the text at the first line that starts with the closing word, whatever follows,
    /// unless a longer name starts with it.
    fn line_break(&self, lexer: &mut Lexer<'_>, in_nowdoc: bool) -> Option<u16> {
        while is_line_break(lexer.lookahead()) {
            lexer.advance(false);
        }
        lexer.mark_end();
        blank_lines(lexer);
        let word = self.words.last()?;
        let is_last = word.iter().all(|c| {
            let same = lexer.lookahead() == *c;
            if same {
                lexer.advance(false);
            }
            same
        });
        if is_last && !is_name(lexer.lookahead()) {
            Some(LAST_NEW_LINE)
        } else if in_nowdoc {
            // Here a line break is a part of the text.
            nowdoc_text(lexer).then_some(NOWDOC_STRING)
        } else {
            Some(NEW_LINE)
        }
    }
}

/// The rest of a line of a nowdoc.
fn nowdoc_text(lexer: &mut Lexer<'_>) -> bool {
    while !is_line_break(lexer.lookahead()) {
        if lexer.eof() {
            return false;
        }
        lexer.advance(false);
    }
    lexer.mark_end();
    true
}

/// Text up to the next variable, escape or end of the string, and in a heredoc up to the line break.
fn string_text(lexer: &mut Lexer<'_>, mut after_variable: bool, kind: Kind) -> bool {
    let mut has_text = kind == Kind::Heredoc && indentation(lexer);
    loop {
        // The text ends before the character here, unless the arm goes on.
        let c = ascii(lexer.lookahead());
        let may_end = matches!(
            c,
            Some(b'"' | b'`' | b'\n' | b'\r' | b'\\' | b'$' | b'-' | b'[' | b'{')
        );
        if may_end {
            lexer.mark_end();
        }
        match c {
            Some(b'"') if kind == Kind::String => return has_text,
            Some(b'`') if kind == Kind::Command => return has_text,
            Some(b'\n' | b'\r') if kind == Kind::Heredoc => return has_text,
            Some(b'\\') => {
                lexer.advance(false);
                let next = ascii(lexer.lookahead());
                if next == Some(b'{') || (kind == Kind::Heredoc && next == Some(b'\\')) {
                    lexer.advance(false);
                } else if (kind == Kind::Command && next == Some(b'`')) || is_escape(lexer) {
                    return has_text;
                }
            }
            Some(b'$') => {
                lexer.advance(false);
                let next = lexer.lookahead();
                if (is_name(next) && !is_digit(next)) || sees(lexer, b'{') {
                    return has_text;
                }
            }
            Some(b'-') if after_variable => {
                lexer.advance(false);
                if sees(lexer, b'>') {
                    lexer.advance(false);
                    if is_name(lexer.lookahead()) {
                        return has_text;
                    }
                }
            }
            Some(b'[') if after_variable => return has_text,
            Some(b'{') => {
                lexer.advance(false);
                if sees(lexer, b'$') {
                    return has_text;
                }
            }
            Some(0) if lexer.eof() => return false,
            _ => lexer.advance(false),
        }
        after_variable = false;
        has_text = true;
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// `"..."`
    String,
    /// `` `...` ``
    Command,
    /// `<<<WORD ... WORD`
    Heredoc,
}
