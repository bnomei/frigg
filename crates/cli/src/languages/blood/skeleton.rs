//! Parses a source for its declarations only.
//!
//! Most of a program is inside functions, and building syntax trees is what takes the time when a
//! project is indexed. Declarations never occur in a body, so bodies are blanked before parsing.
//! Everything else keeps its line and column.

use std::ops::Range;

use frigg_syntax::Tree;

use super::super::registry::{SymbolLanguage, parser_for_language};
use crate::domain::{FriggError, FriggResult};

/// A syntax tree with every declaration of `source`, in which functions and tests are empty.
///
/// A source with syntax errors is parsed whole, because its brackets may not mean what they seem to.
pub(crate) fn parse_blood_declarations(source: &str) -> FriggResult<Tree> {
    let mut parser = parser_for_language(SymbolLanguage::Blood)?;
    let mut parse = |source: &[u8]| {
        parser.parse(source).ok_or_else(|| {
            FriggError::Internal("the Blood parser returned no syntax tree".to_owned())
        })
    };
    if let Some(skeleton) = skeleton(source.as_bytes()) {
        let tree = parse(&skeleton)?;
        if !tree.root_node().has_error() {
            return Ok(tree);
        }
    }
    parse(source.as_bytes())
}

/// `source` with blanks for everything in a function or test but its line breaks, or `None` when
/// brackets or quotes do not pair up.
fn skeleton(source: &[u8]) -> Option<Vec<u8>> {
    let bodies = function_bodies(source)?;
    let mut skeleton = source.to_vec();
    for body in bodies {
        for byte in &mut skeleton[body] {
            *byte = if *byte == b'\n' { b'\n' } else { b' ' };
        }
    }
    Some(skeleton)
}

/// Words that a braced list follows in the head of a function or test.
const LISTS: [&[u8]; 6] = [
    b"needs",
    b"fails",
    b"from",
    b"provide",
    b"requires",
    b"ensures",
];
/// Words that start a declaration other than a function or test.
const DECLARATIONS: [&[u8]; 10] = [
    b"namespace",
    b"struct",
    b"enum",
    b"const",
    b"type",
    b"trait",
    b"impl",
    b"service",
    b"layer",
    b"bundle",
];

/// What is between the braces of each function and test, or `None` when brackets or quotes do not
/// pair up.
fn function_bodies(source: &[u8]) -> Option<Vec<Range<usize>>> {
    let mut bodies = Vec::new();
    let mut scanner = Scanner {
        source,
        at: 0,
        open_strings: 0,
    };
    let mut previous = Token::Other(b';');
    let mut is_in_head = false;
    while let Some(token) = scanner.token()? {
        match (previous, token) {
            (Token::Word(b"fn"), Token::Word(_))
            | (Token::Word(b"test" | b"prop"), Token::Text) => is_in_head = true,
            (_, Token::Word(word)) if is_in_head && DECLARATIONS.contains(&word) => {
                is_in_head = false;
            }
            (_, Token::Close) => is_in_head = false,
            (_, Token::Open(bracket)) if is_in_head => {
                let start = scanner.at;
                scanner.finish_group()?;
                let body = start..scanner.at - 1;
                let is_list = matches!(previous, Token::Word(word) if LISTS.contains(&word));
                if bracket == b'{' && !is_list {
                    let after = Scanner { ..scanner }.token()?;
                    let is_body = match after {
                        Some(Token::Open(next)) => next != b'{',
                        Some(Token::Word(word)) => !LISTS.contains(&word) && word != b"where",
                        _ => true,
                    };
                    if is_body {
                        bodies.push(body);
                        is_in_head = false;
                    }
                }
            }
            _ => {}
        }
        previous = token;
    }
    Some(bodies)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Token<'a> {
    Word(&'a [u8]),
    /// A string or a character.
    Text,
    Open(u8),
    Close,
    Other(u8),
}

struct Scanner<'a> {
    source: &'a [u8],
    at: usize,
    /// How many strings have a `${` that is not closed before the current position.
    open_strings: usize,
}

/// Strings in strings are read recursively. No program needs more levels than this.
const MAX_OPEN_STRINGS: usize = 64;

impl<'a> Scanner<'a> {
    /// The next token, or `Some(None)` at the end. `None` when a quote or bracket is not closed, or
    /// when strings are nested too deep.
    fn token(&mut self) -> Option<Option<Token<'a>>> {
        self.skip_blanks();
        let start = self.at;
        let Some(first) = self.peek() else {
            return Some(None);
        };
        self.at += 1;
        Some(Some(match first {
            b'"' => {
                self.finish_string()?;
                Token::Text
            }
            b'\'' => {
                self.finish_quote(b'\'')?;
                Token::Text
            }
            b'(' | b'[' | b'{' => Token::Open(first),
            b')' | b']' | b'}' => Token::Close,
            _ if is_word_byte(first) => {
                self.at += self.count(is_word_byte);
                match &self.source[start..self.at] {
                    b"r" if self.starts_raw_string() => {
                        self.finish_raw_string()?;
                        Token::Text
                    }
                    b"b" | b"c" if self.peek() == Some(b'"') => {
                        self.at += 1;
                        self.finish_quote(b'"')?;
                        Token::Text
                    }
                    b"r" if self.peek() == Some(b'#') => {
                        self.at += 1;
                        self.at += self.count(is_word_byte);
                        Token::Word(&self.source[start..self.at])
                    }
                    word => Token::Word(word),
                }
            }
            _ => Token::Other(first),
        }))
    }

    fn peek(&self) -> Option<u8> {
        self.source.get(self.at).copied()
    }

    /// How many of the next bytes are wanted in a row.
    fn count(&self, is_wanted: impl Fn(u8) -> bool) -> usize {
        let rest = self.source[self.at..].iter();
        rest.take_while(|byte| is_wanted(**byte)).count()
    }

    fn skip_blanks(&mut self) {
        loop {
            self.at += self.count(|byte| byte.is_ascii_whitespace());
            if !self.source[self.at..].starts_with(b"//") {
                return;
            }
            self.skip_line();
        }
    }

    /// Moves to the end of the line.
    fn skip_line(&mut self) {
        let rest = &self.source[self.at..];
        self.at += memchr::memchr(b'\n', rest).unwrap_or(rest.len());
    }

    /// Moves behind the bracket that closes the one before the current position.
    ///
    /// Most of a file is read here, so this looks for marks in 64 bytes at a time, and does not read
    /// the tokens between them.
    fn finish_group(&mut self) -> Option<()> {
        let mut depth = 1;
        // The end of the last name such as `r#b`. Its letters do not belong to a quote after it.
        let mut name_end = self.at;
        let mut block = self.at & !63;
        let mut marks = marks_in(&self.source[block..]);
        while depth > 0 {
            if self.at - block >= 64 {
                block = self.at & !63;
                marks = marks_in(self.source.get(block..)?);
            }
            let ahead = marks >> (self.at - block);
            if ahead == 0 {
                self.at = block + 64;
                continue;
            }
            self.at += ahead.trailing_zeros() as usize;
            let mark = self.source[self.at];
            if mark == b'/' && self.source[self.at..].starts_with(b"//") {
                self.skip_line();
                continue;
            }
            let letter = match mark {
                b'"' | b'#' => self.letter_after(name_end),
                _ => None,
            };
            if letter == Some(b'r') && self.starts_raw_string() {
                self.finish_raw_string()?;
                continue;
            }
            self.at += 1;
            match (mark, letter) {
                (b'(' | b'[' | b'{', _) => depth += 1,
                (b')' | b']' | b'}', _) => depth -= 1,
                (b'"', Some(b'b' | b'c')) | (b'\'', _) => self.finish_quote(mark)?,
                (b'"', _) => self.finish_string()?,
                (b'#', Some(b'r')) => {
                    self.at += self.count(is_word_byte);
                    name_end = self.at;
                }
                _ => {}
            }
        }
        Some(())
    }

    /// The word that ends at the current position, if it is one letter and starts at `start` or
    /// later.
    fn letter_after(&self, start: usize) -> Option<u8> {
        match self.source[start..self.at] {
            [.., before, _] if is_word_byte(before) => None,
            [.., letter] => Some(letter),
            [] => None,
        }
    }

    /// Moves behind a string whose first quote is before the current position. Only strings with
    /// single quotes have `${ .. }`, which can hold other strings.
    fn finish_string(&mut self) -> Option<()> {
        if self.source[self.at..].starts_with(b"\"\"") {
            self.at += 2;
            return self.skip_to(b"\"\"\"");
        }
        loop {
            self.at += memchr::memchr3(b'"', b'\\', b'$', &self.source[self.at..])?;
            let stop = self.source[self.at];
            self.at += 1;
            match stop {
                b'"' => return Some(()),
                b'\\' => self.skip_escaped()?,
                _ if self.peek() == Some(b'$') => self.at += 1,
                _ if self.peek() == Some(b'{') => {
                    if self.open_strings == MAX_OPEN_STRINGS {
                        return None;
                    }
                    self.at += 1;
                    self.open_strings += 1;
                    self.finish_group()?;
                    self.open_strings -= 1;
                }
                _ => {}
            }
        }
    }

    /// Moves behind `quote`, which is on the same line and not after a backslash.
    fn finish_quote(&mut self, quote: u8) -> Option<()> {
        loop {
            self.at += self.count(|byte| byte != quote && !matches!(byte, b'\\' | b'\n'));
            let stop = self.peek()?;
            self.at += 1;
            match stop {
                b'\\' => self.skip_escaped()?,
                b'\n' => return None,
                _ => return Some(()),
            }
        }
    }

    /// Moves behind the byte after a backslash, which is on the same line.
    fn skip_escaped(&mut self) -> Option<()> {
        self.peek().filter(|byte| *byte != b'\n')?;
        self.at += 1;
        Some(())
    }

    /// Whether `"` or `#"` follows, and not a name such as `r#type`.
    fn starts_raw_string(&self) -> bool {
        self.source.get(self.at + self.count(|byte| byte == b'#')) == Some(&b'"')
    }

    fn finish_raw_string(&mut self) -> Option<()> {
        let hashes = self.count(|byte| byte == b'#');
        let end = [b"\"".as_slice(), &self.source[self.at..self.at + hashes]].concat();
        self.at += hashes + 1;
        self.skip_to(&end)
    }

    fn skip_to(&mut self, end: &[u8]) -> Option<()> {
        self.at += memchr::memmem::find(self.source.get(self.at..)?, end)? + end.len();
        Some(())
    }
}

/// One bit for each of the first 64 bytes, which is set for brackets, quotes, `/` and `#`.
fn marks_in(source: &[u8]) -> u64 {
    let mut padded = [0; 64];
    let block = source.first_chunk().unwrap_or_else(|| {
        padded[..source.len()].copy_from_slice(source);
        &padded
    });
    // Without branches, so that the compiler can compare many bytes at once.
    let is_mark = block.map(|byte| {
        let bracket = (byte | 1 == b')') | (byte | 0x20 == b'{') | (byte | 0x20 == b'}');
        u8::from(bracket | (byte | 1 == b'#') | (byte | 8 == b'/'))
    });
    let (words, _) = is_mark.as_chunks::<8>();
    words.iter().rev().fold(0, |bits, word| {
        // The product has the lowest bit of each byte in its highest byte.
        bits << 8 | u64::from_le_bytes(*word).wrapping_mul(0x0102_0408_1020_4080) >> 56
    })
}

fn is_word_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_bodies_are_left_out() {
        let source = r###"namespace shop
fn listed() -> u8 needs { Clock } fails { Bad } { let x = "}" }
fn checked(n: u8 = { 1 }) -> u8 requires n > 0 ensures { r => r > 0 } { '}' }
fn declared() -> fn(u8) -> u8
struct Kept { price: u8 }
trait Priced { fn total(p: Self) -> u8; fn half(p: Self) -> u8 { p.price } }
test "a { b" provide { Fixed } { check("${ "}" } \" {") // }
}
fn raw() { r#"}"# """ } " """ b"${" r"\" r##"}"#"## }
fn r#type() = match 1 { _ => 2 }
fn names() { r#b"${ "}" }" r#r"\"}" bar"\"}" 1 / 2 }
"###;
        // The scanner looks at blocks of 64 bytes, so each token should be at the end of one once.
        for shift in 0..64 {
            let source = " ".repeat(shift) + source;
            let bodies = function_bodies(source.as_bytes()).expect("all brackets are closed");
            let bodies = bodies.into_iter().map(|body| source[body].trim());
            assert_eq!(
                bodies.collect::<Vec<_>>(),
                [
                    r#"let x = "}""#,
                    "'}'",
                    "p.price",
                    r#"check("${ "}" } \" {") // }"#,
                    r###"r#"}"# """ } " """ b"${" r"\" r##"}"#"##"###,
                    "_ => 2",
                    r##"r#b"${ "}" }" r#r"\"}" bar"\"}" 1 / 2"##,
                ]
            );
        }
    }

    #[test]
    fn a_source_with_errors_is_parsed_whole() {
        for source in [
            "fn a() { \"",
            "fn a() { \"\\",
            "fn a() { '\\",
            "fn a() { b\"\\",
            "fn a() { ( }",
            "fn a() { 1 }\nfn ) { 2 }",
        ] {
            let tree = parse_blood_declarations(source).expect("the parser should run");
            let whole = parser_for_language(SymbolLanguage::Blood)
                .expect("the grammar should load")
                .parse(source)
                .expect("the parser should run");
            let nodes = |tree: &Tree| -> Vec<_> {
                let nodes = tree.root_node().descendants();
                nodes
                    .map(|node| (node.kind(), node.field_name(), node.byte_range()))
                    .collect()
            };
            assert_eq!(nodes(&tree), nodes(&whole), "{source}");
        }
    }

    #[test]
    fn strings_in_strings_do_not_use_up_the_stack() {
        let depth = 100_000;
        let (open, close) = ("\"${".repeat(depth), "}\"".repeat(depth));
        let source = format!("fn a() {{ {open}1{close} }}\nfn b() {{ }}\n");
        assert_eq!(function_bodies(source.as_bytes()), None);
        let tree = parse_blood_declarations(&source).expect("the parser should run");
        assert_eq!(tree.root_node().named_children().count(), 2);
    }
}
