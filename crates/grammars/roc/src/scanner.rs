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
const TYPE_ARG_SPACE: u16 = 12;
const MORE_TYPE_ARG_SPACE: u16 = 13;
const TYPE_PARAM_SPACE: u16 = 14;
const BLOCK_LINE: u16 = 15;
const BLOCK_START: u16 = 16;
const WHEN_IF: u16 = 17;
const RECORD_UPDATE: u16 = 18;

struct Scanner {
    /// Indent stack, outermost zero first.
    indents: Vec<u16>,
    /// Source-only lookahead from the earliest scanned comma, excluded from serialized state.
    ahead: Vec<Ahead>,
    legacy_header: Option<bool>,
}

pub(crate) fn create() -> Box<dyn ExternalScanner> {
    Box::new(Scanner {
        indents: vec![0],
        ahead: Vec::new(),
        legacy_header: None,
    })
}

/// A token that affects comma classification in a record type.
struct Ahead {
    position: usize,
    kind: Kind,
    /// An arrow precedes any colon or closing bracket at this nesting level.
    before_arrow: bool,
    /// Index of the enclosing closing bracket or end of input.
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

/// Keep the two zero delimiter-count bytes: the parser distinguishes a saved state
/// with no blocks from an empty buffer.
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

fn spaces(lexer: &mut Lexer<'_>) -> usize {
    let start = lexer.position();
    while sees(lexer, b' ') || sees(lexer, b'\t') {
        lexer.advance(false);
    }
    lexer.position() - start
}

fn type_name<'a>(lexer: &mut Lexer<'a>) -> &'a [u8] {
    let start = lexer.position();
    while char::from_u32(lexer.lookahead() as u32).is_some_and(|c| c.is_alphanumeric() || c == '_')
    {
        lexer.advance(false);
    }
    lexer.read_from(start)
}

/// In older Roc, `Result a err` and `Foo a err : ...` both take spaces.
/// A line break starts the first argument only if it increases indentation;
/// later arguments may align with the first, but never start at column zero.
fn type_space(lexer: &mut Lexer<'_>, token: u16) -> bool {
    let start = lexer.position();
    let width = spaces(lexer);
    if sees(lexer, b'\r') {
        lexer.advance(false);
    }
    if token != TYPE_PARAM_SPACE && sees(lexer, b'\n') {
        let line = lexer.read_from(0)[..start]
            .rsplit(|&b| b == b'\n')
            .next()
            .unwrap_or_default();
        let previous = line
            .iter()
            .take_while(|b| matches!(b, b' ' | b'\t'))
            .count();
        lexer.advance(false);
        let indent = spaces(lexer);
        if indent == 0 || indent < previous || (indent == previous && token == TYPE_ARG_SPACE) {
            return false;
        }
    } else if width == 0 {
        return false;
    }
    lexer.mark_end();
    if token == TYPE_PARAM_SPACE {
        // Do not commit to a type declaration on an ordinary tag expression.
        while char::from_u32(lexer.lookahead() as u32).is_some_and(|c| c.is_lowercase() || c == '_')
        {
            type_name(lexer);
            spaces(lexer);
            if sees(lexer, b':') {
                return true;
            }
        }
        return false;
    }
    if matches!(
        u8::try_from(lexer.lookahead()),
        Ok(b'(' | b'[' | b'{' | b'*')
    ) {
        return true;
    }
    if matches!(type_name(lexer), b"" | b"where" | b"implements") || sees(lexer, b'!') {
        return false;
    }
    spaces(lexer);
    if sees(lexer, b'=') {
        lexer.advance(false);
        return sees(lexer, b'>');
    }
    !sees(lexer, b':')
}

/// Classify all remaining commas in one scan to avoid repeatedly lexing long parameter lists.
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

    // Work backwards so nested brackets and comments can jump to known endpoints.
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
    /// An arrow indicates function parameters; a colon indicates a record field.
    /// Classify each comma separately because upstream treats `#` inside strings as a comment.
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
        if !valid(INDENT) {
            if valid(WHEN_IF) {
                // A parenthesized guard has a clear end. Leave ungrouped
                // applications such as `if f x -> ...` to legacy recovery.
                while sees(lexer, b' ') || sees(lexer, b'\t') {
                    lexer.advance(true);
                }
                if !word(lexer, b"if") {
                    return None;
                }
                lexer.mark_end();
                spaces(lexer);
                if sees(lexer, b'!') {
                    lexer.advance(false);
                    spaces(lexer);
                }
                return sees(lexer, b'(').then_some(WHEN_IF);
            }
            for token in [TYPE_ARG_SPACE, MORE_TYPE_ARG_SPACE, TYPE_PARAM_SPACE] {
                if valid(token) {
                    return type_space(lexer, token).then_some(token);
                }
            }
        }
        let has_word =
            valid(TIGHT_BINARY_MINUS) || valid(ELSE_IF_START) || valid(RECORD_FUNCTION_PARAM_COMMA);
        // After `then`, a block can start even if the word could also be an identifier.
        let layout = comments || valid(END_NEWLINE) || valid(BLOCK_LINE) || valid(BLOCK_START);
        if has_word && !layout && !valid(RECORD_UPDATE) {
            return None;
        }

        let mut line_ended = false;
        let mut indent = 0u32;
        let mut first_comment_indent = None;
        loop {
            if valid(INDENT) && valid(DEDENT) && sees(lexer, b')') {
                lexer.advance(true);
            }
            match u8::try_from(lexer.lookahead()) {
                // The last branch can end immediately before a call or collection delimiter.
                Ok(b',' | b')' | b']' | b'}') if valid(DEDENT) && !valid(INDENT) => {
                    line_ended = true;
                    indent = 0;
                    break;
                }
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
        if valid(RECORD_UPDATE) && !valid(INDENT) && sees(lexer, b'&') {
            // The old application grammar uses whitespace between arguments.
            // Let its recovery keep the arguments on both sides of an update.
            let legacy = self.legacy_header.get_or_insert_with(|| {
                let mut head = lexer.read_from(0).trim_ascii_start();
                while head.starts_with(b"#") {
                    let Some(end) = head.iter().position(|&b| b == b'\n') else {
                        return false;
                    };
                    head = head[end..].trim_ascii_start();
                }
                head.strip_prefix(b"interface")
                    .is_some_and(|rest| rest.first().is_some_and(u8::is_ascii_whitespace))
                    || head
                        .strip_prefix(b"app")
                        .is_some_and(|rest| rest.trim_ascii_start().starts_with(b"\""))
            });
            lexer.advance(false);
            if *legacy || sees(lexer, b'&') {
                return None;
            }
            lexer.mark_end();
            return Some(RECORD_UPDATE);
        }
        if !line_ended {
            return None;
        }
        if !valid(INDENT) && indent > 0 {
            if valid(BLOCK_START) {
                let start = lexer.position();
                if sees(lexer, b'{') {
                    // In `{ outer: { inner }, rest } = ...` only the outer brace
                    // can be followed by the assignment that starts a block.
                    let mut depth = 1usize;
                    let mut quoted = false;
                    lexer.advance(false);
                    while depth > 0 {
                        lexer.advance_until(false, |b| {
                            matches!(b, b'{' | b'}' | b'\n' | b'#' | b'"' | b'\\')
                        });
                        match u8::try_from(lexer.lookahead()) {
                            Ok(b'"') => quoted = !quoted,
                            Ok(b'\\') if quoted => lexer.advance(false),
                            Ok(b'{' | b'}' | b'#') if quoted => {}
                            Ok(b'{') => depth += 1,
                            Ok(b'}') => depth -= 1,
                            _ => return None,
                        }
                        lexer.advance(false);
                    }
                } else if type_name(lexer).is_empty() {
                    return None;
                } else if sees(lexer, b'(') || sees(lexer, b'.') || sees(lexer, b'?') {
                    // `check(x)?` starts a block only if another statement follows
                    // at the same indent. It can also be the entire return value.
                    lexer.advance_until(false, |b| matches!(b, b'\n' | b'#'));
                    if !lexer.read_from(start).trim_ascii_end().ends_with(b"?") {
                        return None;
                    }
                    while sees(lexer, b'\n') {
                        lexer.advance(false);
                        let width = spaces(lexer);
                        if sees(lexer, b'\r') {
                            lexer.advance(false);
                        }
                        if !sees(lexer, b'\n') {
                            return (width == indent as usize
                                && !sees(lexer, b'|')
                                && !lexer.eof())
                            .then_some(BLOCK_START);
                        }
                    }
                    return None;
                }
                spaces(lexer);
                // The first local can start with its type annotation.
                if sees(lexer, b':') {
                    lexer.advance(false);
                    return (!sees(lexer, b':') && !sees(lexer, b'=')).then_some(BLOCK_START);
                }
                if !sees(lexer, b'=') {
                    return None;
                }
                lexer.advance(false);
                return (!sees(lexer, b'=') && !sees(lexer, b'>')).then_some(BLOCK_START);
            }
            if valid(BLOCK_LINE) && !sees(lexer, b'|') {
                return Some(BLOCK_LINE);
            }
        }

        if let Some(&current) = self.indents.last() {
            let current = u32::from(current);
            if valid(INDENT) && indent > current {
                self.indents.push(indent as u16);
                return Some(INDENT);
            }
            // A deeper line continues the branch, e.g. a pipeline after a call.
            if valid(DEDENT) && indent > current {
                return None;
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
