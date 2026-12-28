// Copyright (c) 2023 Leorize <leorize+oss@disroot.org>
//
// SPDX-License-Identifier: MPL-2.0

//! The external scanner of the Nim grammar, translated from the `scanner.c` named in `UPSTREAM`.
//! This file stays under the Mozilla Public License 2.0, like the C file.
//!
//! It turns indentation into layout tokens, and reads comments, quotes in long strings and prefix
//! operators.

use std::ops::ControlFlow;

use frigg_syntax_tables::{ExternalScanner, Lexer};

const BLOCK_COMMENT_CONTENT: u16 = 0;
const BLOCK_DOC_COMMENT_CONTENT: u16 = 1;
const COMMENT_CONTENT: u16 = 2;
const LONG_STRING_QUOTE: u16 = 3;
const LAYOUT_START: u16 = 4;
const LAYOUT_END: u16 = 5;
const LAYOUT_TERMINATOR: u16 = 6;
const LAYOUT_EMPTY: u16 = 7;
const INHIBIT_LAYOUT_END: u16 = 8;
const INHIBIT_KEYWORD_TERMINATION: u16 = 9;
const COMMA: u16 = 10;
const SYNCHRONIZE: u16 = 11;
const SIGIL_OP: u16 = 13;
const UNARY_OP: u16 = 14;
const WANT_EXPORT_MARKER: u16 = 15;
const OF: u16 = 16;

/// An indentation this deep is not one. It is also where counting stops.
const NO_INDENT: u8 = u8::MAX;

/// The indentation of the layouts around this place, innermost last.
#[derive(Default)]
struct Scanner {
    layouts: Vec<u8>,
}

pub(crate) fn create() -> Box<dyn ExternalScanner> {
    Box::new(Scanner::default())
}

impl ExternalScanner for Scanner {
    fn scan(&mut self, lexer: &mut Lexer<'_>, valid_symbols: &[bool]) -> bool {
        lexer.mark_end();
        let mut scan = Scan {
            layouts: &mut self.layouts,
            valid_symbols,
            recovering: valid_symbols.iter().all(|valid| *valid),
            advanced: 0,
            indent: None,
            lexer,
        };
        match scan.rules() {
            ControlFlow::Break(Some(token)) => {
                lexer.set_result_symbol(token);
                true
            }
            _ => false,
        }
    }

    fn serialize(&mut self, buffer: &mut [u8]) -> usize {
        let length = self.layouts.len().min(buffer.len());
        buffer[..length].copy_from_slice(&self.layouts[..length]);
        length
    }

    fn deserialize(&mut self, buffer: &[u8]) {
        self.layouts.clear();
        self.layouts.extend_from_slice(buffer);
    }
}

/// One call of the scanner.
struct Scan<'s, 'a> {
    lexer: &'s mut Lexer<'a>,
    layouts: &'s mut Vec<u8>,
    valid_symbols: &'s [bool],
    /// Every token is valid while the parser recovers from an error.
    recovering: bool,
    /// How many characters were read.
    advanced: u32,
    /// The indentation of this line, until a character of the line is read.
    indent: Option<u8>,
}

fn is_digit(c: i32) -> bool {
    matches!(c, 0x30..=0x39)
}

fn is_identifier(c: i32) -> bool {
    is_digit(c) || matches!(c, 0x41..=0x5a | 0x61..=0x7a | 0x5f)
}

/// Nim also has the operators `×` and `±`, but C only looks for those above U+00FF.
fn is_operator(c: i32) -> bool {
    let operator = |c: char| {
        matches!(
            c,
            '$' | '^'
                | '*'
                | '%'
                | '\\'
                | '/'
                | '+'
                | '-'
                | '~'
                | '|'
                | '&'
                | '.'
                | '='
                | '<'
                | '>'
                | '!'
                | ':'
                | '?'
                | '@'
                | '∙'
                | '∘'
                | '★'
                | '⊗'
                | '⊘'
                | '⊙'
                | '⊛'
                | '⊠'
                | '⊡'
                | '∩'
                | '∧'
                | '⊓'
                | '⊕'
                | '⊖'
                | '⊞'
                | '⊟'
                | '∪'
                | '∨'
                | '⊔'
        )
    };
    u32::try_from(c)
        .ok()
        .and_then(char::from_u32)
        .is_some_and(operator)
}

impl Scan<'_, '_> {
    fn valid(&self, token: u16) -> bool {
        self.valid_symbols[usize::from(token)]
    }

    fn peek(&self) -> i32 {
        self.lexer.lookahead()
    }

    fn sees(&self, byte: u8) -> bool {
        self.peek() == i32::from(byte)
    }

    /// Compares without case, like Nim does after the first letter of a keyword.
    fn sees_letter(&self, letter: u8) -> bool {
        u8::try_from(self.peek()).is_ok_and(|c| c.eq_ignore_ascii_case(&letter))
    }

    fn at_end(&self) -> bool {
        self.peek() == 0 && self.lexer.eof()
    }

    fn advance(&mut self, skip: bool) {
        if !self.at_end() {
            self.advanced += 1;
            self.indent = None;
        }
        self.lexer.advance(skip);
    }

    /// Tries a rule. The scan ends with its token, or without one if the rule read something before it
    /// failed.
    fn attempt(&mut self, rule: impl FnOnce(&mut Self) -> Option<u16>) -> ControlFlow<Option<u16>> {
        let before = self.advanced;
        let token = rule(self);
        if token.is_some() || self.advanced != before {
            return ControlFlow::Break(token);
        }
        ControlFlow::Continue(())
    }

    fn rules(&mut self) -> ControlFlow<Option<u16>> {
        self.attempt(Self::first_layout)?;
        self.attempt(Self::comment_content)?;
        self.attempt(Self::long_string_quote)?;
        let after_space = self.skip_spaces(false);
        self.attempt(Self::layout)?;
        self.attempt(|scan| scan.operator(after_space))?;
        self.attempt(Self::inline_layout)
    }

    /// Skips spaces and line breaks, and returns whether there were any. Updates the indentation
    /// after a line break, at the end, and when asked to.
    fn skip_spaces(&mut self, update: bool) -> bool {
        let mut update = update;
        let mut indent = 0u8;
        let mut found = false;
        loop {
            if self.sees(b' ') {
                indent = indent.saturating_add(1);
            } else if self.sees(b'\n') || self.sees(b'\r') {
                update = true;
                indent = 0;
            } else {
                break;
            }
            found = true;
            self.advance(true);
        }
        if self.at_end() {
            update = true;
            indent = 0;
        }
        if update {
            self.indent = Some(indent);
        }
        found
    }

    /// One or two quotes in a long string, or three when a fourth follows.
    fn long_string_quote(&mut self) -> Option<u16> {
        if !self.sees(b'"') || !self.valid(LONG_STRING_QUOTE) {
            return None;
        }
        self.advance(false);
        self.lexer.mark_end();
        let mut count = 1;
        while count < 3 && self.sees(b'"') {
            self.advance(false);
            count += 1;
        }
        if count < 3 {
            self.lexer.mark_end();
        } else if !self.sees(b'"') {
            return None;
        }
        Some(LONG_STRING_QUOTE)
    }

    fn in_comment(&self) -> bool {
        self.valid(BLOCK_COMMENT_CONTENT)
            || self.valid(BLOCK_DOC_COMMENT_CONTENT)
            || self.valid(COMMENT_CONTENT)
    }

    fn comment_content(&mut self) -> Option<u16> {
        if !self.in_comment() || self.recovering {
            return None;
        }
        if self.valid(COMMENT_CONTENT) {
            while !self.at_end() && !self.sees(b'\n') && !self.sees(b'\r') {
                self.advance(false);
            }
            self.lexer.mark_end();
            return Some(COMMENT_CONTENT);
        }

        let mut depth = 0u32;
        while !self.at_end() {
            if self.sees(b'#') {
                self.advance(false);
                depth += u32::from(self.sees(b'['));
            }
            self.lexer.mark_end();
            if !self.sees(b']') {
                self.advance(false);
                continue;
            }
            self.advance(false);
            if !self.sees(b'#') {
                continue;
            }
            if depth > 0 {
                depth -= 1;
            } else if self.valid(BLOCK_DOC_COMMENT_CONTENT) {
                self.advance(false);
                if self.sees(b'#') {
                    return Some(BLOCK_DOC_COMMENT_CONTENT);
                }
            } else {
                return Some(BLOCK_COMMENT_CONTENT);
            }
        }
        None
    }

    /// Opens the layout of the file at its first token.
    fn first_layout(&mut self) -> Option<u16> {
        if !self.layouts.is_empty() || self.recovering || self.in_comment() {
            return None;
        }
        self.skip_spaces(true);
        if self.sees(b'#') {
            return None;
        }
        let indent = self.indent.filter(|indent| *indent != NO_INDENT)?;
        self.layouts.push(indent);
        Some(SYNCHRONIZE)
    }

    /// Reads `letters` without case, each after an optional underscore, and then the end of the word.
    /// The character here is read first.
    fn rest_of_keyword(&mut self, letters: &str) -> bool {
        for letter in letters.bytes() {
            self.advance(false);
            self.skip_underscore();
            if !self.sees_letter(letter) {
                return false;
            }
        }
        self.advance(false);
        !is_identifier(self.peek())
    }

    fn skip_underscore(&mut self) {
        if self.sees(b'_') {
            self.advance(false);
        }
    }

    /// `else`, `elif`, `except`, `finally` and, if asked for, `do`, which continue a statement.
    fn continuing_keyword(&mut self, with_do: bool) -> bool {
        if self.sees(b'e') {
            self.advance(false);
            self.skip_underscore();
            if self.sees_letter(b'l') {
                self.advance(false);
                self.skip_underscore();
                return if self.sees_letter(b's') {
                    self.rest_of_keyword("e")
                } else if self.sees_letter(b'i') {
                    self.rest_of_keyword("f")
                } else {
                    false
                };
            }
            if self.sees_letter(b'x') {
                return self.rest_of_keyword("cept");
            }
            // C goes on here with the letter after the `e`.
        }
        if self.sees(b'f') {
            return self.rest_of_keyword("inally");
        }
        with_do && self.sees(b'd') && self.rest_of_keyword("o")
    }

    /// The `of` of a case statement.
    fn case_of(&mut self) -> Option<u16> {
        if !self.sees(b'o') || !self.valid(OF) {
            return None;
        }
        self.advance(false);
        if !self.sees_letter(b'f') {
            return None;
        }
        self.advance(false);
        if is_identifier(self.peek()) {
            return None;
        }
        self.lexer.mark_end();
        Some(OF)
    }

    /// Compares the indentation of a new line with the layout around it.
    fn layout(&mut self) -> Option<u16> {
        if self.sees(b'#') {
            return None;
        }
        let current = *self.layouts.last()?;
        let indent = self.indent.filter(|indent| *indent != NO_INDENT)?;

        if self.valid(LAYOUT_START) && indent > current {
            self.layouts.push(indent);
            return Some(LAYOUT_START);
        }
        if self.valid(LAYOUT_EMPTY) && !self.recovering && indent <= current {
            return Some(LAYOUT_EMPTY);
        }
        if self.valid(LAYOUT_TERMINATOR) && indent <= current {
            if indent == current {
                let before = self.advanced;
                if self.valid(INHIBIT_KEYWORD_TERMINATION) && self.continuing_keyword(true) {
                    return None;
                }
                if self.advanced == before
                    && let Some(token) = self.case_of()
                {
                    return Some(token);
                }
            }
            return Some(LAYOUT_TERMINATOR);
        }

        // At the end of the input every layout ends, which helps error recovery.
        let inhibited = self.valid(INHIBIT_LAYOUT_END) || self.valid(LONG_STRING_QUOTE);
        if (!inhibited || self.recovering || self.at_end())
            && (indent < current || self.at_end())
            && self.layouts.len() > 1
        {
            self.layouts.pop();
            return Some(LAYOUT_END);
        }
        self.case_of()
    }

    /// Ends a layout inside a line, before a closing bracket, a comma or a continuing keyword.
    fn inline_layout(&mut self) -> Option<u16> {
        if self.layouts.is_empty() || self.indent.is_some() {
            return None;
        }
        let ends = match u8::try_from(self.peek()) {
            Ok(b',') => !self.valid(COMMA),
            Ok(b')' | b']' | b'}') => true,
            Ok(b'.') => {
                self.advance(false);
                self.sees(b'}')
            }
            _ => !self.valid(INHIBIT_KEYWORD_TERMINATION) && self.continuing_keyword(false),
        };
        if !ends {
            return None;
        }
        if self.valid(LAYOUT_TERMINATOR) {
            return Some(LAYOUT_TERMINATOR);
        }
        if self.valid(LAYOUT_END) && self.layouts.len() > 1 {
            self.layouts.pop();
            return Some(LAYOUT_END);
        }
        None
    }

    /// A prefix operator: one after a space and with none behind it.
    fn operator(&mut self, after_space: bool) -> Option<u16> {
        if !self.valid(UNARY_OP) && !self.valid(SIGIL_OP) {
            return None;
        }
        let at_dot = self.sees(b'.');
        let sigil = self.sees(b'@');
        if !(after_space && self.is_prefix_operator()) {
            // `.}` closes a pragma.
            return if at_dot { self.inline_layout() } else { None };
        }
        let token = if sigil { SIGIL_OP } else { UNARY_OP };
        if !self.valid(token) {
            return None;
        }
        self.lexer.mark_end();
        Some(token)
    }

    fn is_prefix_operator(&mut self) -> bool {
        let first = self.peek();
        if !is_operator(first) {
            return false;
        }
        // Whether the operator is still only its first character, which can make it a token of the
        // grammar and no operator.
        let mut alone = true;
        match u8::try_from(first) {
            Ok(b'.' | b'=' | b'-') => self.advance(false),
            Ok(b':') => {
                self.advance(false);
                if self.sees(b':') {
                    self.advance(false);
                }
            }
            Ok(b'*') => {
                self.advance(false);
                // `*:` is an export marker and a colon.
                if self.sees(b':') {
                    return !self.valid(WANT_EXPORT_MARKER) && self.starts_operand();
                }
            }
            _ => alone = false,
        }
        while is_operator(self.peek()) {
            alone = false;
            self.advance(false);
        }
        if alone {
            let is_token = match u8::try_from(first) {
                Ok(b'-') => is_digit(self.peek()),
                Ok(b'*') => self.valid(WANT_EXPORT_MARKER),
                _ => true,
            };
            if is_token {
                return false;
            }
        }
        self.starts_operand()
    }

    fn starts_operand(&self) -> bool {
        !self.sees(b' ') && !self.sees(b'\n') && !self.sees(b'\r')
    }
}
