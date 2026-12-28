//! Splits a generated `parser.c` into tokens.
//!
//! Tree-sitter writes these files, so only the C that its generator emits is covered. Anything else
//! is an error with a line number, never a guess.

use crate::Result;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Token<'a> {
    Ident(&'a str),
    /// An integer or a character constant.
    Number(i64),
    String(String),
    Punct(&'static str),
    /// `#define NAME <number>`. Other preprocessor lines are skipped.
    Define(&'a str, i64),
}

/// Longest first, so that `<=` is not read as `<`.
const PUNCTUATION: &[&str] = &[
    "==", "!=", "<=", ">=", "&&", "||", "->", "{", "}", "[", "]", "(", ")", "=", ",", ";", ".",
    "-", "!", "<", ">", "*", "&", ":", "?",
];

pub(crate) struct Tokens<'a> {
    source: &'a str,
    at: usize,
    line: usize,
    next: Option<Token<'a>>,
}

impl<'a> Tokens<'a> {
    pub(crate) fn new(source: &'a str) -> Result<Self> {
        let mut tokens = Self {
            source,
            at: 0,
            line: 1,
            next: None,
        };
        tokens.next = tokens.read()?;
        Ok(tokens)
    }

    /// An error message that names the current line.
    pub(crate) fn error<T>(&self, message: impl std::fmt::Display) -> Result<T> {
        Err(format!("line {}: {message}", self.line))
    }

    pub(crate) fn peek(&self) -> Option<&Token<'a>> {
        self.next.as_ref()
    }

    pub(crate) fn next(&mut self) -> Result<Option<Token<'a>>> {
        let following = self.read()?;
        Ok(std::mem::replace(&mut self.next, following))
    }

    pub(crate) fn is(&self, punct: &str) -> bool {
        matches!(self.peek(), Some(Token::Punct(found)) if *found == punct)
    }

    pub(crate) fn eat(&mut self, punct: &str) -> Result<bool> {
        let found = self.is(punct);
        if found {
            self.next()?;
        }
        Ok(found)
    }

    pub(crate) fn expect(&mut self, punct: &str) -> Result<()> {
        if self.eat(punct)? {
            return Ok(());
        }
        self.error(format!("expected `{punct}`, found {:?}", self.peek()))
    }

    pub(crate) fn ident(&mut self) -> Result<&'a str> {
        match self.next()? {
            Some(Token::Ident(name)) => Ok(name),
            other => self.error(format!("expected a name, found {other:?}")),
        }
    }

    pub(crate) fn expect_ident(&mut self, expected: &str) -> Result<()> {
        let name = self.ident()?;
        if name == expected {
            return Ok(());
        }
        self.error(format!("expected `{expected}`, found `{name}`"))
    }

    fn read(&mut self) -> Result<Option<Token<'a>>> {
        loop {
            self.skip_blank();
            let rest = &self.source[self.at..];
            let Some(first) = rest.chars().next() else {
                return Ok(None);
            };
            if first == '#' {
                if let Some(define) = self.directive()? {
                    return Ok(Some(define));
                }
                continue;
            }
            return self.token(rest, first).map(Some);
        }
    }

    fn skip_blank(&mut self) {
        let bytes = self.source.as_bytes();
        loop {
            match bytes.get(self.at) {
                Some(b'\n') => {
                    self.line += 1;
                    self.at += 1;
                }
                Some(b' ' | b'\t' | b'\r') => self.at += 1,
                Some(b'/') if self.source[self.at..].starts_with("/*") => {
                    let comment = &self.source[self.at..];
                    let end = comment.find("*/").map_or(comment.len(), |end| end + 2);
                    self.line += comment[..end].matches('\n').count();
                    self.at += end;
                }
                _ => return,
            }
        }
    }

    fn directive(&mut self) -> Result<Option<Token<'a>>> {
        let rest = &self.source[self.at..];
        let line = rest.lines().next().unwrap_or(rest);
        if line.ends_with('\\') {
            return self.error("a preprocessor line that continues on the next one");
        }
        self.at += line.len();
        let mut words = line.split_whitespace();
        if words.next() != Some("#define") {
            return Ok(None);
        }
        let name = words.next();
        let value = words.next().and_then(|value| value.parse().ok());
        Ok(name
            .zip(value)
            .map(|(name, value)| Token::Define(name, value)))
    }

    fn token(&mut self, rest: &'a str, first: char) -> Result<Token<'a>> {
        if first.is_ascii_alphabetic() || first == '_' {
            let end = rest
                .find(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .unwrap_or(rest.len());
            self.at += end;
            return Ok(Token::Ident(&rest[..end]));
        }
        if first.is_ascii_digit() {
            let end = rest
                .find(|c: char| !c.is_ascii_alphanumeric())
                .unwrap_or(rest.len());
            self.at += end;
            let digits = &rest[..end];
            let value = match digits.strip_prefix("0x") {
                Some(hex) => i64::from_str_radix(hex, 16),
                None if first == '0' => i64::from_str_radix(digits, 8),
                None => digits.parse(),
            };
            return value
                .map(Token::Number)
                .or_else(|_| self.error(format!("not a number: `{digits}`")));
        }
        if first == '"' {
            let mut text = String::new();
            self.at += 1;
            while !self.source[self.at..].starts_with('"') {
                text.push(self.character()?);
            }
            self.at += 1;
            // C reads a string up to its first NUL. Go names its NUL token "\0", so the name is empty.
            text.truncate(text.find('\0').unwrap_or(text.len()));
            return Ok(Token::String(text));
        }
        if first == '\'' {
            self.at += 1;
            let value = self.character()?;
            if !self.source[self.at..].starts_with('\'') {
                return self.error("a character constant with more than one character");
            }
            self.at += 1;
            return Ok(Token::Number(i64::from(u32::from(value))));
        }
        match PUNCTUATION.iter().find(|punct| rest.starts_with(**punct)) {
            Some(punct) => {
                self.at += punct.len();
                Ok(Token::Punct(punct))
            }
            None => self.error(format!("unexpected character {first:?}")),
        }
    }

    /// One character of a string or character constant.
    fn character(&mut self) -> Result<char> {
        let mut chars = self.source[self.at..].chars();
        let first = chars.next().filter(|c| *c != '\n');
        let Some(first) = first else {
            return self.error("a constant without an end");
        };
        self.at += first.len_utf8();
        if first != '\\' {
            return Ok(first);
        }
        let Some(escape) = chars.next() else {
            return self.error("a constant without an end");
        };
        self.at += escape.len_utf8();
        match escape {
            '\\' | '"' | '\'' | '?' => Ok(escape),
            'n' => Ok('\n'),
            'r' => Ok('\r'),
            't' => Ok('\t'),
            'v' => Ok('\u{b}'),
            'f' => Ok('\u{c}'),
            'a' => Ok('\u{7}'),
            'b' => Ok('\u{8}'),
            '0' if !self.source[self.at..].starts_with(|c: char| c.is_ascii_digit()) => Ok('\0'),
            _ => self.error(format!("escape `\\{escape}`")),
        }
    }
}
