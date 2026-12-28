//! The external scanner of the Roc grammar, translated from the `scanner.c` named in `UPSTREAM`.
//!
//! It turns line breaks and indentation into tokens. Upstream started from tree-sitter-python, and
//! the string delimiters it kept from there are never used, so they are left out here.

use frigg_syntax_tables::{ExternalScanner, Lexer};

const NEWLINE: u16 = 0;
const END_NEWLINE: u16 = 1;
const INDENT: u16 = 2;
const DEDENT: u16 = 3;
const EXCEPT: u16 = 8;
const ELSE_IF_START: u16 = 9;
const RECORD_FUNCTION_PARAM_COMMA: u16 = 10;
const TIGHT_BINARY_MINUS: u16 = 11;

struct Scanner {
    /// The indentation of the blocks around this place, innermost last. The first one is always 0.
    indents: Vec<u16>,
    /// The commas that the scanner last read about, by position, and whether each one separates
    /// parameters. This is no state of the scanner, because it depends only on the file.
    commas: Vec<(usize, bool)>,
}

pub(crate) fn create() -> Box<dyn ExternalScanner> {
    Box::new(Scanner {
        indents: vec![0],
        commas: Vec::new(),
    })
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

/// Moves over a word, if it is here and nothing continues it.
fn word(lexer: &mut Lexer<'_>, word: &[u8]) -> bool {
    for byte in word {
        if !sees(lexer, *byte) {
            return false;
        }
        lexer.advance(false);
    }
    let next = u8::try_from(lexer.lookahead());
    !next.is_ok_and(|next| next.is_ascii_alphanumeric() || next == b'_')
}

/// `else if`, which can have line breaks between the words.
fn else_if(lexer: &mut Lexer<'_>) -> bool {
    if !word(lexer, b"else") {
        return false;
    }
    let mut is_separated = false;
    while matches!(
        u8::try_from(lexer.lookahead()),
        Ok(b' ' | b'\t' | b'\r' | b'\n')
    ) {
        is_separated = true;
        lexer.advance(true);
    }
    if !is_separated || !word(lexer, b"if") {
        return false;
    }
    lexer.mark_end();
    true
}

impl Scanner {
    /// Whether a comma separates the parameters of a function and not the fields of a record. An
    /// arrow follows those parameters, and a colon the name of the next field.
    fn separates_parameters(&mut self, lexer: &mut Lexer<'_>) -> bool {
        let comma = lexer.position();
        lexer.advance(false);
        lexer.mark_end();
        let known = self.commas.binary_search_by_key(&comma, |known| known.0);
        let known = known.unwrap_or_else(|_| {
            self.read_about(comma, lexer);
            0
        });
        // Upstream reads on as if blank space came before the token, so the token has no length.
        lexer.advance(true);
        self.commas[known].1
    }

    /// Reads on until it is known what a comma separates, up to the end of the file. That says it
    /// for the commas on the way as well. Upstream reads the same text again for each of them.
    fn read_about(&mut self, comma: usize, lexer: &mut Lexer<'_>) {
        self.commas.clear();
        self.commas.push((comma, false));
        // The commas inside each open bracket that nothing has decided yet.
        let mut undecided = vec![vec![0]];
        let mut is_comment = false;
        // Its own comma is the first one, so the end of a bracket that was open before says enough.
        while undecided.first().is_some_and(|first| !first.is_empty())
            && let Some(here) = undecided.last_mut()
            && !lexer.eof()
        {
            let next = u8::try_from(lexer.lookahead()).unwrap_or(b'x');
            match next {
                _ if is_comment => is_comment = !matches!(next, 0 | b'\n'),
                b'#' => is_comment = true,
                b',' => {
                    here.push(self.commas.len());
                    self.commas.push((lexer.position(), false));
                }
                b':' => here.clear(),
                b'(' | b'[' | b'{' => undecided.push(Vec::new()),
                b')' | b']' | b'}' => drop(undecided.pop()),
                b'-' | b'=' => {
                    lexer.advance(true);
                    if sees(lexer, b'>') {
                        for comma in here.drain(..) {
                            self.commas[comma].1 = true;
                        }
                    }
                    continue;
                }
                _ => {}
            }
            lexer.advance(true);
        }
    }

    fn token(&mut self, lexer: &mut Lexer<'_>, valid_symbols: &[bool]) -> Option<u16> {
        let valid = |token: u16| valid_symbols[usize::from(token)];
        let comments = valid(INDENT) || valid(DEDENT) || valid(NEWLINE) || valid(EXCEPT);
        lexer.mark_end();

        if valid(ELSE_IF_START) && sees(lexer, b'e') {
            return else_if(lexer).then_some(ELSE_IF_START);
        }
        if valid(RECORD_FUNCTION_PARAM_COMMA) && sees(lexer, b',') {
            return self
                .separates_parameters(lexer)
                .then_some(RECORD_FUNCTION_PARAM_COMMA);
        }
        // `value-1` is a subtraction, although `-1` is a number elsewhere. `INDENT` is valid here
        // only during error recovery.
        if valid(TIGHT_BINARY_MINUS) && !valid(INDENT) && sees(lexer, b'-') {
            lexer.advance(false);
            let is_digit = u8::try_from(lexer.lookahead()).is_ok_and(|next| next.is_ascii_digit());
            if is_digit {
                lexer.mark_end();
            }
            return is_digit.then_some(TIGHT_BINARY_MINUS);
        }
        let has_word =
            valid(TIGHT_BINARY_MINUS) || valid(ELSE_IF_START) || valid(RECORD_FUNCTION_PARAM_COMMA);
        if has_word && !comments && !valid(END_NEWLINE) {
            return None;
        }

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
