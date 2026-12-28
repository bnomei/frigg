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
    /// What the file has from the first comma that the scanner was asked about. This is no state of
    /// the scanner, because it depends only on the file.
    ahead: Vec<Ahead>,
}

pub(crate) fn create() -> Box<dyn ExternalScanner> {
    Box::new(Scanner {
        indents: vec![0],
        ahead: Vec::new(),
    })
}

/// A place that matters for what a comma separates.
struct Ahead {
    position: usize,
    kind: Kind,
    /// Whether an arrow comes before anything else that decides about a comma right before this.
    before_arrow: bool,
    /// The place where the bracket ends that is open right before this, by number.
    closed_at: usize,
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Comma,
    Colon,
    Arrow,
    Open,
    Close,
    Comment,
    /// The end of a line, and of a comment.
    Line,
    End,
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

/// Reads the rest of the file behind a comma once and says for every place in it what a comma
/// before it separates.
fn read_ahead(comma: usize, lexer: &mut Lexer<'_>) -> Vec<Ahead> {
    let mut ahead = Vec::new();
    let mut add = |position, kind| {
        ahead.push(Ahead {
            position,
            kind,
            before_arrow: false,
            closed_at: 0,
        });
    };
    add(comma, Kind::Comma);
    while !lexer.eof() {
        let position = lexer.position();
        let next = u8::try_from(lexer.lookahead()).unwrap_or(b'x');
        lexer.advance(true);
        match next {
            b',' => add(position, Kind::Comma),
            b':' => add(position, Kind::Colon),
            b'-' | b'=' if sees(lexer, b'>') => add(position, Kind::Arrow),
            b'(' | b'[' | b'{' => add(position, Kind::Open),
            b')' | b']' | b'}' => add(position, Kind::Close),
            b'#' => add(position, Kind::Comment),
            0 | b'\n' => add(position, Kind::Line),
            _ => {}
        }
    }
    add(lexer.position(), Kind::End);

    // From the end, because each place needs to know only what comes behind it.
    let end = ahead.len() - 1;
    ahead[end].closed_at = end;
    let mut line = end;
    for here in (0..end).rev() {
        let next = here + 1;
        let kind = ahead[here].kind;
        let behind = match kind {
            Kind::Comment => line,
            Kind::Open => (ahead[next].closed_at + 1).min(end),
            _ => next,
        };
        ahead[here].before_arrow = match kind {
            Kind::Arrow => true,
            Kind::Colon | Kind::Close => false,
            _ => ahead[behind].before_arrow,
        };
        ahead[here].closed_at = match kind {
            Kind::Close => here,
            _ => ahead[behind].closed_at,
        };
        if kind == Kind::Line {
            line = here;
        }
    }
    ahead
}

impl Scanner {
    /// Whether a comma separates the parameters of a function and not the fields of a record. An
    /// arrow follows those parameters, and a colon the name of the next field.
    ///
    /// Upstream reads on from every comma until it knows, up to the end of the file. A `#` starts a
    /// comment for it even in a string, so what one comma sees can differ from what the next sees.
    fn separates_parameters(&mut self, lexer: &mut Lexer<'_>) -> bool {
        let comma = lexer.position();
        lexer.advance(false);
        lexer.mark_end();
        if self
            .ahead
            .first()
            .is_none_or(|first| comma < first.position)
        {
            self.ahead = read_ahead(comma, lexer);
        }
        // Upstream reads on as if blank space came before the token, so the token has no length.
        lexer.advance(true);
        let place = self.ahead.partition_point(|ahead| ahead.position <= comma);
        self.ahead[place].before_arrow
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
