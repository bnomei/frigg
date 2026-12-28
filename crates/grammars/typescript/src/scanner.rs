//! The external scanner of the TypeScript and TSX grammars: automatic semicolons, template strings,
//! the `?` of a ternary, HTML comments and JSX text.
//!
//! Translated from the `scanner.h` named in `UPSTREAM`. The translation is Mesquite's
//! (<https://github.com/mesa-hills-research/mesquite>, commit 757dd83, MIT).

use std::ops::Range;

use frigg_syntax_tables::{ExternalScanner, Lexer};

// These indices follow the order of `externals` in the grammar. The scanner ignores the error recovery
// token at index 9.
const AUTOMATIC_SEMICOLON: usize = 0;
const TEMPLATE_CHARS: usize = 1;
const TERNARY_QMARK: usize = 2;
const HTML_COMMENT: usize = 3;
const LOGICAL_OR: usize = 4;
const ESCAPE_SEQUENCE: usize = 5;
const REGEX_PATTERN: usize = 6;
const JSX_TEXT: usize = 7;
const FUNCTION_SIGNATURE_AUTOMATIC_SEMICOLON: usize = 8;
const OPENING_PARENTHESIS: usize = 10;
const JSX_STRING_AMPERSAND: usize = 11;

// Use C's default locale for character classes. In particular, iswspace
// includes vertical tab but excludes non-ASCII whitespace. Both iswalpha and
// iswdigit accept only ASCII.
fn is_space(c: i32) -> bool {
    matches!(c, 0x09..=0x0d | 0x20)
}

fn is_digit(c: i32) -> bool {
    matches!(c, 0x30..=0x39)
}

/// Whether a name can go on with the character. Outside of ASCII this takes too many, but only the end
/// of `in` and `instanceof` depends on it.
fn is_name(c: i32) -> bool {
    matches!(c, 0x24 | 0x30..=0x39 | 0x41..=0x5a | 0x5c | 0x5f | 0x61..=0x7a | 0x80..)
}

fn advance(lexer: &mut Lexer<'_>) {
    lexer.advance(false);
}

fn skip(lexer: &mut Lexer<'_>) {
    lexer.advance(true);
}

fn scan_template_chars(lexer: &mut Lexer<'_>) -> bool {
    lexer.set_result_symbol(TEMPLATE_CHARS as u16);
    let mut has_content = false;
    loop {
        lexer.mark_end();
        match char::from_u32(lexer.lookahead() as u32) {
            Some('`' | '\\') => return has_content,
            Some('\0') if lexer.eof() => return false,
            Some('$') => {
                advance(lexer);
                if lexer.lookahead() == i32::from(b'{') {
                    return has_content;
                }
            }
            _ => advance(lexer),
        }
        has_content = true;
    }
}

fn scan_whitespace_and_comments(lexer: &mut Lexer<'_>, scanned_comment: &mut bool) -> bool {
    loop {
        while is_space(lexer.lookahead()) {
            skip(lexer);
        }

        if lexer.lookahead() == i32::from(b'/') {
            skip(lexer);
            if lexer.lookahead() == i32::from(b'/') {
                skip(lexer);
                while lexer.lookahead() != 0 && lexer.lookahead() != i32::from(b'\n') {
                    skip(lexer);
                }
                // The C scanner only sets this flag for line comments, not block comments.
                *scanned_comment = true;
            } else if lexer.lookahead() == i32::from(b'*') {
                skip(lexer);
                while lexer.lookahead() != 0 {
                    if lexer.lookahead() == i32::from(b'*') {
                        skip(lexer);
                        if lexer.lookahead() == i32::from(b'/') {
                            skip(lexer);
                            break;
                        }
                    } else {
                        skip(lexer);
                    }
                }
            } else {
                return false;
            }
        } else {
            return true;
        }
    }
}

/// The blanks and comments in front of a token that continues the statement before it. The parser asks
/// for a semicolon again after each of the comments, and must not read all that follow each time.
struct Continuation {
    span: Range<usize>,
    /// The answer depends on whether these are allowed.
    allowed: [bool; 3],
}

impl Continuation {
    fn allowed(valid_symbols: &[bool]) -> [bool; 3] {
        [
            LOGICAL_OR,
            OPENING_PARENTHESIS,
            FUNCTION_SIGNATURE_AUTOMATIC_SEMICOLON,
        ]
        .map(|symbol| valid_symbols[symbol])
    }
}

fn scan_automatic_semicolon(
    lexer: &mut Lexer<'_>,
    valid_symbols: &[bool],
    scanned_comment: &mut bool,
    next_token: &mut usize,
) -> bool {
    lexer.set_result_symbol(AUTOMATIC_SEMICOLON as u16);
    lexer.mark_end();

    loop {
        if lexer.lookahead() == 0 {
            return true;
        }
        if lexer.lookahead() == i32::from(b'}') {
            // Don't insert before a typed object pattern unless a valid binary
            // operator indicates a ternary expression instead.
            loop {
                skip(lexer);
                if !is_space(lexer.lookahead()) {
                    break;
                }
            }
            if lexer.lookahead() == i32::from(b':') {
                return valid_symbols[LOGICAL_OR];
            }
            return true;
        }
        if !is_space(lexer.lookahead()) {
            return false;
        }
        if lexer.lookahead() == i32::from(b'\n') {
            break;
        }
        skip(lexer);
    }

    skip(lexer);
    if !scan_whitespace_and_comments(lexer, scanned_comment) {
        return false;
    }
    *next_token = lexer.position();

    match char::from_u32(lexer.lookahead() as u32) {
        Some('`' | ',' | '.' | ';' | '*' | '%' | '>' | '=' | '?' | '^' | '|' | '&' | '/' | ':') => {
            return false;
        }
        Some('<') => {
            // A comparison, or the type parameters of a method after its name. A type has no
            // arguments on the next line, so the next member of an interface starts here.
            if valid_symbols[LOGICAL_OR] || valid_symbols[OPENING_PARENTHESIS] {
                return false;
            }
        }
        Some('{') => {
            if valid_symbols[FUNCTION_SIGNATURE_AUTOMATIC_SEMICOLON] {
                return false;
            }
        }
        Some('(' | '[') => {
            // These continue expressions, but not types.
            if valid_symbols[LOGICAL_OR] {
                return false;
            }
        }
        Some('+') => {
            skip(lexer);
            return lexer.lookahead() == i32::from(b'+');
        }
        Some('-') => {
            skip(lexer);
            return lexer.lookahead() == i32::from(b'-');
        }
        Some('!') => {
            skip(lexer);
            return lexer.lookahead() != i32::from(b'=');
        }
        // An operator only continues an expression. Elsewhere `in` is the name of a member.
        Some('i') if valid_symbols[LOGICAL_OR] => {
            skip(lexer);
            if lexer.lookahead() != i32::from(b'n') {
                return true;
            }
            skip(lexer);
            if !is_name(lexer.lookahead()) {
                return false;
            }
            for &c in b"stanceof" {
                if lexer.lookahead() != i32::from(c) {
                    return true;
                }
                skip(lexer);
            }
            if !is_name(lexer.lookahead()) {
                return false;
            }
        }
        _ => {}
    }
    true
}

fn scan_ternary_qmark(lexer: &mut Lexer<'_>) -> bool {
    while is_space(lexer.lookahead()) {
        skip(lexer);
    }

    if lexer.lookahead() != i32::from(b'?') {
        return false;
    }
    advance(lexer);

    // Nullish coalescing and optional chaining are not ternary operators.
    if lexer.lookahead() == i32::from(b'?') || lexer.lookahead() == i32::from(b'.') {
        return false;
    }

    lexer.mark_end();
    lexer.set_result_symbol(TERNARY_QMARK as u16);

    // Optional arguments can contain `?:`, including intervening whitespace. `[A?]` is a tuple type.
    while is_space(lexer.lookahead()) {
        advance(lexer);
    }
    match char::from_u32(lexer.lookahead() as u32) {
        Some(':' | ')' | ',' | ']' | '}' | '>') => false,
        Some('.') => {
            advance(lexer);
            is_digit(lexer.lookahead())
        }
        _ => true,
    }
}

fn scan_closing_comment(lexer: &mut Lexer<'_>) -> bool {
    while is_space(lexer.lookahead()) || matches!(lexer.lookahead(), 0x2028 | 0x2029) {
        skip(lexer);
    }

    let delimiter: &[u8] = match char::from_u32(lexer.lookahead() as u32) {
        Some('<') => b"<!--",
        Some('-') => b"-->",
        _ => return false,
    };
    for &c in delimiter {
        if lexer.lookahead() != i32::from(c) {
            return false;
        }
        advance(lexer);
    }

    while !matches!(lexer.lookahead(), 0 | 0x0a | 0x2028 | 0x2029) {
        advance(lexer);
    }
    lexer.set_result_symbol(HTML_COMMENT as u16);
    lexer.mark_end();
    true
}

/// Whether an HTML character reference such as `&amp;` or `&#38;` is here, as the grammar's
/// `html_character_reference` defines it. Passes the `&` and what follows of it.
fn scan_character_reference(lexer: &mut Lexer<'_>) -> bool {
    fn pass(lexer: &mut Lexer<'_>, longest: usize, accepts: fn(&u8) -> bool) -> bool {
        let start = lexer.position();
        while lexer.position() - start < longest
            && u8::try_from(lexer.lookahead()).is_ok_and(|byte| accepts(&byte))
        {
            advance(lexer);
        }
        lexer.position() > start && lexer.lookahead() == i32::from(b';')
    }
    advance(lexer);
    if lexer.lookahead() != i32::from(b'#') {
        return pass(lexer, 30, u8::is_ascii_alphabetic);
    }
    advance(lexer);
    if matches!(lexer.lookahead(), 0x58 | 0x78) {
        advance(lexer);
        return pass(lexer, 6, u8::is_ascii_hexdigit);
    }
    pass(lexer, 5, u8::is_ascii_digit)
}

fn scan_jsx_text(lexer: &mut Lexer<'_>) -> bool {
    lexer.set_result_symbol(JSX_TEXT as u16);
    // Newlines and whitespace immediately following them do not count as text.
    let mut saw_text = false;
    let mut at_newline = false;
    while !matches!(
        char::from_u32(lexer.lookahead() as u32),
        Some('\0' | '<' | '>' | '{' | '}')
    ) {
        if lexer.lookahead() == i32::from(b'&') {
            // A character reference is a token of its own. Any other `&` is text.
            lexer.mark_end();
            if scan_character_reference(lexer) {
                return saw_text;
            }
            saw_text = true;
            at_newline = false;
            continue;
        }
        let is_wspace = is_space(lexer.lookahead());
        if lexer.lookahead() == i32::from(b'\n') {
            at_newline = true;
        } else {
            at_newline &= is_wspace;
            if !at_newline {
                saw_text = true;
            }
        }
        advance(lexer);
    }
    lexer.mark_end();
    saw_text
}

/// The scanner has no state that a token depends on.
struct Scanner {
    /// What the scanner read last after a statement. A scanner reads only one file.
    continuation: Option<Continuation>,
}

impl ExternalScanner for Scanner {
    fn scan(&mut self, lexer: &mut Lexer<'_>, valid_symbols: &[bool]) -> bool {
        if valid_symbols[TEMPLATE_CHARS] {
            if valid_symbols[AUTOMATIC_SEMICOLON] {
                return false;
            }
            return scan_template_chars(lexer);
        }

        if valid_symbols[JSX_TEXT] && scan_jsx_text(lexer) {
            return true;
        }

        if valid_symbols[AUTOMATIC_SEMICOLON]
            || valid_symbols[FUNCTION_SIGNATURE_AUTOMATIC_SEMICOLON]
        {
            let start = lexer.position();
            let allowed = Continuation::allowed(valid_symbols);
            if let Some(known) = &self.continuation
                && known.allowed == allowed
                && known.span.contains(&start)
            {
                return false;
            }
            let mut scanned_comment = false;
            let mut next_token = start;
            let result = scan_automatic_semicolon(
                lexer,
                valid_symbols,
                &mut scanned_comment,
                &mut next_token,
            );
            // In front of a `?` the answer also depends on the comments that are left.
            if !result && next_token > start && lexer.lookahead() != i32::from(b'?') {
                self.continuation = Some(Continuation {
                    span: start..next_token,
                    allowed,
                });
            }
            if !result
                && !scanned_comment
                && valid_symbols[TERNARY_QMARK]
                && lexer.lookahead() == i32::from(b'?')
            {
                return scan_ternary_qmark(lexer);
            }
            return result;
        }
        if valid_symbols[TERNARY_QMARK] {
            return scan_ternary_qmark(lexer);
        }
        if valid_symbols[HTML_COMMENT]
            && !valid_symbols[LOGICAL_OR]
            && !valid_symbols[ESCAPE_SEQUENCE]
            && !valid_symbols[REGEX_PATTERN]
            && !valid_symbols[JSX_STRING_AMPERSAND]
        {
            return scan_closing_comment(lexer);
        }
        false
    }

    fn serialize(&mut self, _buffer: &mut [u8]) -> usize {
        0
    }

    fn deserialize(&mut self, _buffer: &[u8]) {}
}

pub(crate) fn create() -> Box<dyn ExternalScanner> {
    Box::new(Scanner { continuation: None })
}
