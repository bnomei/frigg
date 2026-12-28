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
    if let Some(bodies) = function_bodies(source.as_bytes()) {
        let mut skeleton = source.as_bytes().to_vec();
        for body in bodies {
            let inside = skeleton[body].iter_mut();
            inside
                .filter(|byte| **byte != b'\n')
                .for_each(|byte| *byte = b' ');
        }
        let tree = parse(&skeleton)?;
        if !tree.root_node().has_error() {
            return Ok(tree);
        }
    }
    parse(source.as_bytes())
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
            (_, Token::Word(word)) if DECLARATIONS.contains(&word) => is_in_head = false,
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
            self.at += self.count(|byte| byte != b'\n');
        }
    }

    /// Moves behind the bracket that closes the one before the current position.
    fn finish_group(&mut self) -> Option<()> {
        let mut depth = 1;
        while depth > 0 {
            match self.token()?? {
                Token::Open(_) => depth += 1,
                Token::Close => depth -= 1,
                _ => {}
            }
        }
        Some(())
    }

    /// Moves behind a string whose first quote is before the current position. Only strings with
    /// single quotes have `${ .. }`, which can hold other strings.
    fn finish_string(&mut self) -> Option<()> {
        if self.source[self.at..].starts_with(b"\"\"") {
            self.at += 2;
            return self.skip_to(b"\"\"\"");
        }
        loop {
            self.at += self.count(|byte| !matches!(byte, b'"' | b'\\' | b'$'));
            let stop = self.peek()?;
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

fn is_word_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_bodies_are_left_out() {
        let source = r##"namespace shop
fn listed() -> u8 needs { Clock } fails { Bad } { let x = "}" }
fn checked(n: u8 = { 1 }) -> u8 requires n > 0 ensures { r => r > 0 } { '}' }
fn declared() -> fn(u8) -> u8
struct Kept { price: u8 }
trait Priced { fn total(p: Self) -> u8; fn half(p: Self) -> u8 { p.price } }
test "a { b" provide { Fixed } { check("${ "}" } \" {") // }
}
fn raw() { r#"}"# """ } " """ b"}" }
fn r#type() = match 1 { _ => 2 }
"##;
        let bodies = function_bodies(source.as_bytes()).expect("all brackets are closed");
        let bodies = bodies.into_iter().map(|body| source[body].trim());
        assert_eq!(
            bodies.collect::<Vec<_>>(),
            [
                r#"let x = "}""#,
                "'}'",
                "p.price",
                r#"check("${ "}" } \" {") // }"#,
                r##"r#"}"# """ } " """ b"}""##,
                "_ => 2",
            ]
        );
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
