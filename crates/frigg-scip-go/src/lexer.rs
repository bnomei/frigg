//! The tokens of a Go file.

/// What a token is. Everything that ends a statement at the end of a line is [`Tok::Newline`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum Tok {
    End,
    /// Text that no token starts with, or a text without an end.
    Bad,
    Newline,
    Semicolon,
    Ident,
    Int,
    Float,
    Imaginary,
    Char,
    Text,

    Break,
    Case,
    Chan,
    Const,
    Continue,
    Default,
    Defer,
    Else,
    Fallthrough,
    For,
    Func,
    Go,
    Goto,
    If,
    Import,
    Interface,
    Map,
    Package,
    Range,
    Return,
    Select,
    Struct,
    Switch,
    Type,
    Var,

    OpenParen,
    CloseParen,
    OpenBracket,
    CloseBracket,
    OpenBrace,
    CloseBrace,
    Comma,
    Dot,
    Ellipsis,
    Colon,
    Define,
    Assign,
    /// `+=` and the like.
    AssignOp,
    /// `++` and `--`.
    Step,
    Arrow,
    Star,
    Ampersand,
    Tilde,
    Not,
    Plus,
    Minus,
    Caret,
    Pipe,
    /// `/`, `%` and `&^`.
    Times,
    /// `<<` and `>>`.
    Shift,
    /// `==`, `<` and the like.
    Compare,
    And,
    Or,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Token {
    pub kind: Tok,
    pub start: u32,
    /// Where the text ends. For an opening bracket, the number of the token that ends what it
    /// opens: usually the closing bracket, and otherwise the token that made clear that there is
    /// none.
    pub end: u32,
}

fn keyword(word: &str) -> Tok {
    match word {
        "break" => Tok::Break,
        "case" => Tok::Case,
        "chan" => Tok::Chan,
        "const" => Tok::Const,
        "continue" => Tok::Continue,
        "default" => Tok::Default,
        "defer" => Tok::Defer,
        "else" => Tok::Else,
        "fallthrough" => Tok::Fallthrough,
        "for" => Tok::For,
        "func" => Tok::Func,
        "go" => Tok::Go,
        "goto" => Tok::Goto,
        "if" => Tok::If,
        "import" => Tok::Import,
        "interface" => Tok::Interface,
        "map" => Tok::Map,
        "package" => Tok::Package,
        "range" => Tok::Range,
        "return" => Tok::Return,
        "select" => Tok::Select,
        "struct" => Tok::Struct,
        "switch" => Tok::Switch,
        "type" => Tok::Type,
        "var" => Tok::Var,
        _ => Tok::Ident,
    }
}

struct Lexer<'t> {
    text: &'t str,
    bytes: &'t [u8],
    at: usize,
    tokens: Vec<Token>,
    /// Brackets that are still open.
    open: Vec<Open>,
    /// For each kind of bracket, how many are open up to the last one of that kind.
    last: [u32; 3],
    /// Whether a closing bracket has no other one.
    is_broken: bool,
    /// Where brackets start that have no closing one.
    lonely: Vec<u32>,
    /// What [`Lexer::lonely`] was after going through the text before, if there was a mistake. Then
    /// these brackets end with their line, and keywords at the start of a line show where
    /// declarations are.
    mistakes: Option<Vec<u32>>,
}

struct Open {
    /// The number of the token.
    token: u32,
    kind: Tok,
    /// The value in [`Lexer::last`] before it.
    before: u32,
    /// Whether it ends with its line, because the closing one is missing.
    is_lonely: bool,
}

/// The place of a bracket in [`Lexer::last`].
fn place(opening: Tok) -> usize {
    match opening {
        Tok::OpenParen => 0,
        Tok::OpenBracket => 1,
        _ => 2,
    }
}

/// Splits a file into tokens. The last one is [`Tok::End`]. Returns `None` for a file that is larger
/// than any place in it can tell.
pub(crate) fn tokens(text: &str) -> Option<Vec<Token>> {
    if text.len() >= u32::MAX as usize {
        return None;
    }
    let read = |mistakes| {
        let mut lexer = Lexer {
            text,
            bytes: text.as_bytes(),
            at: if text.starts_with('\u{feff}') { 3 } else { 0 },
            tokens: Vec::with_capacity(text.len() / 5),
            open: Vec::new(),
            last: [0; 3],
            is_broken: false,
            lonely: Vec::new(),
            mistakes,
        };
        lexer.run();
        lexer
    };
    let mut lexer = read(None);
    if lexer.is_broken || !lexer.lonely.is_empty() {
        lexer.lonely.sort_unstable();
        lexer = read(Some(lexer.lonely));
    }
    Some(lexer.tokens)
}

impl Lexer<'_> {
    fn byte(&self, offset: usize) -> u8 {
        self.bytes.get(self.at + offset).copied().unwrap_or(0)
    }

    fn push(&mut self, kind: Tok, start: usize) {
        self.tokens.push(Token {
            kind,
            start: start as u32,
            end: self.at as u32,
        });
    }

    /// Whether a line break after the last token ends a statement.
    fn can_end(&self) -> bool {
        self.tokens.last().is_some_and(|last| {
            matches!(
                last.kind,
                Tok::Bad
                    | Tok::Ident
                    | Tok::Int
                    | Tok::Float
                    | Tok::Imaginary
                    | Tok::Char
                    | Tok::Text
                    | Tok::Break
                    | Tok::Continue
                    | Tok::Fallthrough
                    | Tok::Return
                    | Tok::Step
                    | Tok::CloseParen
                    | Tok::CloseBracket
                    | Tok::CloseBrace
            )
        })
    }

    fn newline(&mut self, at: usize) {
        let is_lonely = |open: &Open| open.is_lonely;
        if self.open.last().is_some_and(is_lonely) {
            let end = self.tokens.len() as u32;
            self.push(Tok::Newline, at);
            while self.open.last().is_some_and(is_lonely) {
                self.close_last(end, false);
            }
        } else if self.can_end() {
            self.push(Tok::Newline, at);
        }
    }

    fn run(&mut self) {
        while let Some(byte) = self.bytes.get(self.at).copied() {
            let start = self.at;
            match byte {
                b' ' | b'\t' | b'\r' => self.at += 1,
                b'\n' => {
                    self.newline(start);
                    self.at += 1;
                }
                b'/' if self.byte(1) == b'/' => {
                    self.at = self.find(b'\n');
                }
                b'/' if self.byte(1) == b'*' => {
                    let rest = &self.bytes[start + 2..];
                    let end = rest.windows(2).position(|two| two == b"*/");
                    self.at = end.map_or(self.bytes.len(), |end| start + 2 + end + 2);
                    // A comment over several lines counts as a line break.
                    if self.bytes[start..self.at].contains(&b'\n') {
                        self.newline(start);
                    }
                }
                b'a'..=b'z' | b'A'..=b'Z' | b'_' | 0x80.. => self.word(),
                b'0'..=b'9' => self.number(),
                b'.' if self.byte(1).is_ascii_digit() => self.number(),
                b'"' | b'\'' => self.quoted(byte),
                b'`' => {
                    self.at += 1;
                    let end = self.find(b'`');
                    self.at = (end + 1).min(self.bytes.len());
                    let kind = if end < self.bytes.len() {
                        Tok::Text
                    } else {
                        Tok::Bad
                    };
                    self.push(kind, start);
                }
                _ => self.punctuation(byte),
            }
        }
        self.at = self.bytes.len();
        self.newline(self.at);
        let end = self.tokens.len() as u32;
        self.close_all(end);
        self.push(Tok::End, self.at);
    }

    /// Where a byte is next, or the end of the file.
    fn find(&self, byte: u8) -> usize {
        let rest = &self.bytes[self.at..];
        let found = rest.iter().position(|other| *other == byte);
        found.map_or(self.bytes.len(), |found| self.at + found)
    }

    fn word(&mut self) {
        let start = self.at;
        let mut is_word = true;
        while let Some(byte) = self.bytes.get(self.at) {
            if byte.is_ascii_alphanumeric() || *byte == b'_' {
                self.at += 1;
            } else if *byte >= 0x80 {
                let next = self.text[self.at..].chars().next().unwrap_or(' ');
                if !next.is_alphanumeric() {
                    is_word = self.at > start;
                    if !is_word {
                        self.at += next.len_utf8();
                    }
                    break;
                }
                self.at += next.len_utf8();
            } else {
                break;
            }
        }
        if !is_word {
            return self.push(Tok::Bad, start);
        }
        let kind = match self.at - start {
            2..=11 => keyword(&self.text[start..self.at]),
            _ => Tok::Ident,
        };
        if matches!(
            kind,
            Tok::Const | Tok::Func | Tok::Import | Tok::Type | Tok::Var
        ) {
            let is_first = start == 0 || self.bytes[start - 1] == b'\n';
            let last = self.tokens.last().map(|last| last.kind);
            let is_after_line = matches!(last, None | Some(Tok::Newline | Tok::Semicolon));
            let is_after_all = is_after_line && self.open.is_empty();
            let is_next = is_first
                && !is_after_all
                && match kind {
                    _ if self.mistakes.is_some() => true,
                    Tok::Func => self.is_next_declaration(),
                    _ => self.open.is_empty(),
                };
            if is_next {
                let end = self.tokens.len() as u32;
                self.push(Tok::Newline, start);
                self.close_all(end);
            }
            // The rest of a function that ended too early declares nothing for others.
            if self.mistakes.is_some() && !is_first && is_after_all {
                return self.push(Tok::Bad, start);
            }
        }
        self.push(kind, start);
    }

    /// Whether `func` starts a declaration of the file. Then the one before it is not finished, and
    /// all brackets that are still open miss their end. Formatted code has nothing else with `func`
    /// at the start of a line.
    fn is_next_declaration(&self) -> bool {
        let end = self.find(b'\n');
        let mut line = self.text[self.at..end].trim_start();
        if line.starts_with('(') {
            let Some((_, rest)) = line.split_once(')') else {
                return false;
            };
            line = rest.trim_start();
        }
        let name = line.trim_start_matches(|next: char| next.is_alphanumeric() || next == '_');
        name.len() < line.len() && name.starts_with(['(', '['])
    }

    fn number(&mut self) {
        let start = self.at;
        let is_hex = self.byte(0) == b'0' && matches!(self.byte(1), b'x' | b'X');
        let mut is_float = false;
        while let Some(byte) = self.bytes.get(self.at) {
            match byte {
                b'.' => is_float = true,
                b'e' | b'E' if !is_hex => is_float = true,
                b'p' | b'P' if is_hex => is_float = true,
                b'+' | b'-' => {
                    let before = self.bytes[self.at - 1];
                    let is_exponent = match is_hex {
                        true => matches!(before, b'p' | b'P'),
                        false => matches!(before, b'e' | b'E'),
                    };
                    if !is_exponent || self.at == start {
                        break;
                    }
                }
                byte if byte.is_ascii_alphanumeric() || *byte == b'_' => {}
                _ => break,
            }
            self.at += 1;
        }
        let is_imaginary = self.bytes[self.at - 1] == b'i';
        let kind = match (is_imaginary, is_float) {
            (true, _) => Tok::Imaginary,
            (_, true) => Tok::Float,
            _ => Tok::Int,
        };
        self.push(kind, start);
    }

    fn quoted(&mut self, quote: u8) {
        let start = self.at;
        self.at += 1;
        let mut kind = Tok::Bad;
        while let Some(byte) = self.bytes.get(self.at) {
            match byte {
                b'\n' => break,
                b'\\' if self.byte(1) != b'\n' => self.at += 1,
                byte if *byte == quote => {
                    self.at += 1;
                    kind = if quote == b'"' { Tok::Text } else { Tok::Char };
                    break;
                }
                _ => {}
            }
            self.at += 1;
        }
        self.at = self.at.min(self.bytes.len());
        while !self.text.is_char_boundary(self.at) {
            self.at += 1;
        }
        self.push(kind, start);
    }

    fn punctuation(&mut self, byte: u8) {
        let start = self.at;
        let (one, two) = (self.byte(1), self.byte(2));
        let (length, kind) = match (byte, one, two) {
            (b'(', ..) => return self.opening(Tok::OpenParen),
            (b'[', ..) => return self.opening(Tok::OpenBracket),
            (b'{', ..) => return self.opening(Tok::OpenBrace),
            (b')', ..) => return self.closing(Tok::OpenParen, Tok::CloseParen),
            (b']', ..) => return self.closing(Tok::OpenBracket, Tok::CloseBracket),
            (b'}', ..) => return self.closing(Tok::OpenBrace, Tok::CloseBrace),
            (b';', ..) => (1, Tok::Semicolon),
            (b',', ..) => (1, Tok::Comma),
            (b'.', b'.', b'.') => (3, Tok::Ellipsis),
            (b'.', ..) => (1, Tok::Dot),
            (b':', b'=', _) => (2, Tok::Define),
            (b':', ..) => (1, Tok::Colon),
            (b'=', b'=', _) => (2, Tok::Compare),
            (b'=', ..) => (1, Tok::Assign),
            (b'+', b'+', _) | (b'-', b'-', _) => (2, Tok::Step),
            (b'<', b'<', b'=') | (b'>', b'>', b'=') | (b'&', b'^', b'=') => (3, Tok::AssignOp),
            (b'<', b'<', _) | (b'>', b'>', _) => (2, Tok::Shift),
            (b'<', b'-', _) => (2, Tok::Arrow),
            (b'<' | b'>' | b'!', b'=', _) => (2, Tok::Compare),
            (b'<' | b'>', ..) => (1, Tok::Compare),
            (b'!', ..) => (1, Tok::Not),
            (b'~', ..) => (1, Tok::Tilde),
            (b'&', b'&', _) => (2, Tok::And),
            (b'|', b'|', _) => (2, Tok::Or),
            (b'&', b'^', _) => (2, Tok::Times),
            (b'+' | b'-' | b'*' | b'/' | b'%' | b'&' | b'|' | b'^', b'=', _) => (2, Tok::AssignOp),
            (b'+', ..) => (1, Tok::Plus),
            (b'-', ..) => (1, Tok::Minus),
            (b'*', ..) => (1, Tok::Star),
            (b'/' | b'%', ..) => (1, Tok::Times),
            (b'&', ..) => (1, Tok::Ampersand),
            (b'|', ..) => (1, Tok::Pipe),
            (b'^', ..) => (1, Tok::Caret),
            _ => (1, Tok::Bad),
        };
        self.at += length;
        self.push(kind, start);
    }

    fn opening(&mut self, kind: Tok) {
        let start = self.at;
        self.at += 1;
        let before = self.last[place(kind)];
        // Statements in braces have several lines, and so do declarations after `const (`.
        let last = self.tokens.last().map(|last| last.kind);
        let is_group = matches!(last, Some(Tok::Const | Tok::Import | Tok::Type | Tok::Var));
        let lonely = self
            .mistakes
            .as_ref()
            .filter(|_| kind != Tok::OpenBrace && !is_group);
        self.open.push(Open {
            token: self.tokens.len() as u32,
            kind,
            before,
            is_lonely: lonely.is_some_and(|all| all.binary_search(&(start as u32)).is_ok()),
        });
        self.last[place(kind)] = self.open.len() as u32;
        self.push(kind, start);
    }

    fn closing(&mut self, opening: Tok, kind: Tok) {
        let number = self.tokens.len() as u32;
        let last = self.last[place(opening)];
        // A block does not end before its own bracket does.
        let is_found = last > 0 && last >= self.last[place(Tok::OpenBrace)];
        while is_found && self.open.len() as u32 > last {
            self.close_last(number, false);
        }
        match is_found {
            true => self.close_last(number, true),
            false => self.is_broken = true,
        }
        let start = self.at;
        self.at += 1;
        self.push(if is_found { kind } else { Tok::Bad }, start);
    }

    /// Closes the last bracket at a token, which is another one for it or not.
    fn close_last(&mut self, end: u32, is_closed: bool) {
        let Some(open) = self.open.pop() else { return };
        self.last[place(open.kind)] = open.before;
        let token = &mut self.tokens[open.token as usize];
        token.end = end;
        if !is_closed {
            self.lonely.push(token.start);
        }
    }

    fn close_all(&mut self, end: u32) {
        while !self.open.is_empty() {
            self.close_last(end, false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(text: &str) -> Vec<Tok> {
        let tokens = tokens(text).expect("the text is short");
        tokens.iter().map(|token| token.kind).collect()
    }

    #[test]
    fn a_line_ends_a_statement_only_after_some_tokens() {
        let found = kinds("a /* 1\n2 */ + // b\n0x1p-2 +\n1.5e+3i\n");
        let expected = [
            Tok::Ident,
            Tok::Newline,
            Tok::Plus,
            Tok::Float,
            Tok::Plus,
            Tok::Imaginary,
            Tok::Newline,
            Tok::End,
        ];
        assert_eq!(found, expected);
    }

    #[test]
    fn brackets_without_an_end_stop_at_the_next_declaration() {
        let found = tokens("func a() { b(c[1 }\nfunc d() { if x {\nfunc (e *E) f() { }\n");
        let found = found.expect("the text is short");
        let ends = |kind: Tok| {
            let open = found.iter().filter(move |token| token.kind == kind);
            open.map(|token| found[token.end as usize].kind)
                .collect::<Vec<_>>()
        };
        assert_eq!(ends(Tok::OpenBracket), [Tok::CloseBrace]);
        let braces = [Tok::CloseBrace, Tok::Newline, Tok::Newline, Tok::CloseBrace];
        assert_eq!(ends(Tok::OpenBrace), braces);
    }

    #[test]
    fn text_that_does_not_end_stops_at_the_end_of_its_line() {
        assert_eq!(
            kinds("\"a\\\"b\n'\\''\n`c\nd"),
            [
                Tok::Bad,
                Tok::Newline,
                Tok::Char,
                Tok::Newline,
                Tok::Bad,
                Tok::Newline,
                Tok::End
            ]
        );
    }
}
