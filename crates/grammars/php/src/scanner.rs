//! The external scanner of the PHP grammar, translated from the `scanner.h` named in `UPSTREAM`.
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
/// Valid only while the parser recovers from an error, when it allows every token.
const SENTINEL_ERROR: u16 = 11;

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

    /// C 0.24.2 never closes a heredoc here. Words beyond the saved ones stay open and are empty, and
    /// that shows in the trees of files with errors.
    fn deserialize(&mut self, buffer: &[u8]) {
        for word in &mut self.words {
            word.clear();
        }
        let Some((count, mut rest)) = buffer.split_first() else {
            return;
        };
        for index in 0..usize::from(*count) {
            let Some(([_, length @ ..], words)) = rest.split_first_chunk::<5>() else {
                return;
            };
            let length = u32::from_ne_bytes(*length) as usize * 4;
            let Some((word, after)) = words.split_at_checked(length) else {
                return;
            };
            if index == self.words.len() {
                self.words.push(Vec::new());
            }
            let characters = word.as_chunks::<4>().0.iter();
            self.words[index].extend(characters.map(|bytes| i32::from_ne_bytes(*bytes)));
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

/// How far a closing word was found at the start of a line.
struct Closing {
    /// It is all there, and no longer name starts with it. PHP then ends the heredoc whatever follows,
    /// but C 0.24.2 only before `;`, `,`, `)` or a line break.
    found: bool,
    /// Something was read.
    advanced: bool,
}

fn closing_word(lexer: &mut Lexer<'_>, word: &[i32]) -> Closing {
    let mut advanced = false;
    for c in word {
        if lexer.lookahead() != *c {
            return Closing {
                found: false,
                advanced,
            };
        }
        lexer.advance(false);
        advanced = true;
    }
    Closing {
        found: !word.is_empty() && !is_name(lexer.lookahead()),
        advanced,
    }
}

impl Scanner {
    fn token(&mut self, lexer: &mut Lexer<'_>, valid_symbols: &[bool]) -> Option<u16> {
        let valid = |token: u16| valid_symbols[usize::from(token)];
        if valid(SENTINEL_ERROR) {
            return None;
        }
        lexer.mark_end();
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
                // The grammar allows the end of a heredoc after a variable or an escape, but not after
                // a line break in the text. So a line starts here if the end is not valid.
                let line_start = !valid(HEREDOC_END);
                return self
                    .string_text(lexer, after_variable, line_start, kind)
                    .then_some(token);
            }
        }
        if valid(NOWDOC_STRING) {
            return self.nowdoc_text(lexer).then_some(NOWDOC_STRING);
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

    /// One line of a nowdoc.
    fn nowdoc_text(&self, lexer: &mut Lexer<'_>) -> bool {
        let Some(word) = self.words.last() else {
            return false;
        };
        let mut has_text = false;
        while is_indentation(lexer.lookahead()) || is_line_break(lexer.lookahead()) {
            lexer.advance(false);
            has_text = true;
        }
        let closing = closing_word(lexer, word);
        if closing.found {
            return false;
        }
        has_text |= closing.advanced;
        loop {
            let c = lexer.lookahead();
            if is_line_break(c) {
                lexer.mark_end();
                return has_text;
            }
            if c == 0 && lexer.eof() {
                return false;
            }
            lexer.advance(false);
            has_text = true;
        }
    }

    /// Text up to the next variable, escape or end of the string.
    fn string_text(
        &self,
        lexer: &mut Lexer<'_>,
        mut after_variable: bool,
        line_start: bool,
        kind: Kind,
    ) -> bool {
        let mut has_text = false;
        if kind == Kind::Heredoc
            && let Some(word) = self.words.last()
        {
            has_text = indentation(lexer);
            let closing = closing_word(lexer, word);
            if closing.found && line_start {
                return false;
            }
            has_text |= closing.advanced;
        }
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
