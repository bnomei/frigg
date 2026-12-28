//! The external scanner of the Roc grammar, translated from the `scanner.c` named in `UPSTREAM`.
//!
//! It turns line breaks and indentation into tokens. Upstream started from tree-sitter-python, and
//! the string delimiters it kept from there are never used, so they are left out here.

use frigg_syntax_tables::{ExternalScanner, Lexer};

const NEWLINE: u16 = 0;
const END_NEWLINE: u16 = 1;
const INDENT: u16 = 2;
const DEDENT: u16 = 3;

/// The indentation of the blocks around this place, innermost last. The first one is always 0.
struct Scanner {
    indents: Vec<u16>,
}

pub(crate) fn create() -> Box<dyn ExternalScanner> {
    Box::new(Scanner { indents: vec![0] })
}

/// The state starts with two bytes that count the string delimiters. They are always 0, but they
/// tell a state without blocks from no state at all, and the parser compares states.
const UNUSED: usize = 2;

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
        buffer[..UNUSED].fill(0);
        let blocks = buffer[UNUSED..].iter_mut().zip(self.indents.iter().skip(1));
        let mut length = UNUSED;
        for (byte, indent) in blocks {
            // C stores one byte, so deeper indentation wraps around.
            *byte = *indent as u8;
            length += 1;
        }
        length
    }

    fn deserialize(&mut self, buffer: &[u8]) {
        self.indents.truncate(1);
        let blocks = buffer.iter().skip(UNUSED);
        self.indents.extend(blocks.map(|indent| u16::from(*indent)));
    }
}

fn sees(lexer: &Lexer<'_>, byte: u8) -> bool {
    lexer.lookahead() == i32::from(byte)
}

impl Scanner {
    fn token(&mut self, lexer: &mut Lexer<'_>, valid_symbols: &[bool]) -> Option<u16> {
        let valid = |token: u16| valid_symbols[usize::from(token)];
        // C also asks for an `except` token past the end of `valid_symbols`. No state of the grammar
        // makes that matter.
        let comments = valid(INDENT) || valid(DEDENT) || valid(NEWLINE);
        lexer.mark_end();

        let mut line_ended = false;
        let mut indent = 0u32;
        let mut first_comment_indent = None;
        loop {
            if valid(DEDENT) && sees(lexer, b')') {
                lexer.advance(true);
            }
            match u8::try_from(lexer.lookahead()) {
                Ok(b'\n') => {
                    line_ended = true;
                    indent = 0;
                }
                Ok(b' ') => indent += 1,
                Ok(b'\r' | 0x0c) => indent = 0,
                Ok(b'\t') => indent += 8,
                Ok(b'#') if comments => {
                    // A comment behind an expression changes nothing.
                    if !line_ended {
                        return None;
                    }
                    first_comment_indent.get_or_insert(indent);
                    while lexer.lookahead() != 0 && !sees(lexer, b'\n') {
                        lexer.advance(true);
                    }
                    indent = 0;
                }
                Ok(0) if lexer.eof() => {
                    line_ended = true;
                    indent = 0;
                    break;
                }
                _ => break,
            }
            lexer.advance(true);
        }
        if !line_ended {
            return None;
        }

        if let Some(&current) = self.indents.last() {
            let current = u32::from(current);
            if valid(INDENT) && indent > current {
                self.indents.push(indent as u16);
                return Some(INDENT);
            }
            // The block ends after the comments that are indented like it.
            let after_comments = first_comment_indent.is_none_or(|comment| comment < current);
            if (valid(DEDENT) || !valid(NEWLINE)) && indent < current && after_comments {
                self.indents.pop();
                return Some(DEDENT);
            }
            // A deeper line would continue the declaration.
            if valid(END_NEWLINE) && indent <= current {
                return Some(END_NEWLINE);
            }
        }
        // `INDENT` is valid only during error recovery together with this.
        (valid(NEWLINE) && !valid(INDENT)).then_some(NEWLINE)
    }
}
