//! Tokenizes Kotlin and recovers possible JVM names from parse gaps and Protobuf schemas.
//! Recovered names can keep a reference open without establishing a declaration or type.

use frigg_scip::Name;
use rustc_hash::FxHashMap;

use crate::ast::{Facts, Gap, Language, MAX_PATH, ProtoType, Span, Word};
use crate::types::PathId;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Token {
    End,
    /// A name or a keyword. Most Kotlin keywords are names in other places.
    Word,
    /// A name in backticks.
    Quoted,
    Number,
    Char,
    /// String without interpolation.
    Text,
    /// Interpolated string followed by names or expressions delimited by code tokens.
    TextStart,
    TextEnd,
    CodeStart,
    CodeEnd,
    /// Punctuation and operators.
    Sign,
    /// Unterminated literal or comment.
    Broken,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Lexeme {
    pub token: Token,
    /// Whether a line break comes before it.
    pub is_first: bool,
    pub start: u32,
    pub end: u32,
}

impl Lexeme {
    pub(crate) fn span(self) -> Span {
        Span {
            start: self.start,
            end: self.end,
        }
    }
}

/// Longer signs come first.
const SIGNS: &[&str] = &[
    "===", "!==", "..<", "==", "!=", "<=", ">=", "&&", "||", "?.", "?:", "::", "..", "->", "++",
    "--", "+=", "-=", "*=", "/=", "%=", "!!",
];

enum Mode {
    /// Code inside of text, with the number of open braces.
    Code(u32),
    Text {
        is_raw: bool,
        /// How many `$` start code.
        dollars: usize,
    },
}

struct Lexer<'s> {
    text: &'s str,
    bytes: &'s [u8],
    at: usize,
    is_first: bool,
    out: Vec<Lexeme>,
    modes: Vec<Mode>,
}

pub(crate) fn is_name_start(char: char) -> bool {
    char == '_' || char.is_alphabetic()
}

pub(crate) fn is_name_part(char: char) -> bool {
    char == '_' || char.is_alphanumeric()
}

/// The length of the name at the start of a text.
pub(crate) fn name_length(text: &str) -> usize {
    match text.chars().next() {
        Some(first) if is_name_start(first) => {
            text.find(|char| !is_name_part(char)).unwrap_or(text.len())
        }
        _ => 0,
    }
}

/// The tokens of a file. The last one is [`Token::End`].
pub(crate) fn lex(text: &str) -> Vec<Lexeme> {
    let mut lexer = Lexer {
        text,
        bytes: text.as_bytes(),
        at: 0,
        is_first: true,
        out: Vec::with_capacity(text.len() / 5),
        modes: Vec::new(),
    };
    // A byte-order mark may precede the shebang.
    let mark = text.len() - text.trim_start_matches('\u{feff}').len();
    lexer.at = match text[mark..].starts_with("#!") {
        true => text.find('\n').unwrap_or(text.len()),
        false => mark,
    };
    while lexer.at < text.len() {
        match lexer.modes.last() {
            Some(Mode::Text { is_raw, dollars }) => lexer.inside_text(*is_raw, *dollars),
            _ => lexer.code(),
        }
    }
    lexer.add(Token::End, text.len());
    lexer.out
}

impl<'s> Lexer<'s> {
    fn add(&mut self, token: Token, start: usize) {
        self.out.push(Lexeme {
            token,
            is_first: std::mem::take(&mut self.is_first),
            start: start as u32,
            end: self.at as u32,
        });
    }

    fn rest(&self) -> &'s str {
        self.text.get(self.at..).unwrap_or("")
    }

    fn byte(&self, ahead: usize) -> u8 {
        self.bytes.get(self.at + ahead).copied().unwrap_or(0)
    }

    fn code(&mut self) {
        let start = self.at;
        match self.byte(0) {
            b'\n' => {
                self.at += 1;
                self.is_first = true;
            }
            b' ' | b'\t' | b'\r' | 0x0c => self.at += 1,
            b'/' if self.byte(1) == b'/' => {
                self.at = self.text[start..]
                    .find('\n')
                    .map_or(self.text.len(), |length| start + length);
            }
            b'/' if self.byte(1) == b'*' => self.comment(),
            b'"' => self.text_start(0),
            b'$' => {
                let dollars = self.bytes[start..].iter().take_while(|byte| **byte == b'$');
                let dollars = dollars.count();
                self.at += dollars;
                match self.byte(0) {
                    b'"' => self.text_start(dollars),
                    _ => self.add(Token::Sign, start),
                }
            }
            b'\'' => self.char(),
            b'`' => {
                let rest = &self.text[start + 1..];
                match rest.find(['`', '\n']) {
                    Some(end) if rest.as_bytes()[end] == b'`' => {
                        self.at += end + 2;
                        self.add(Token::Quoted, start);
                    }
                    _ => {
                        self.at += 1;
                        self.add(Token::Sign, start);
                    }
                }
            }
            b'0'..=b'9' => self.number(),
            b'.' if self.byte(1).is_ascii_digit() => self.number(),
            b'{' => {
                if let Some(Mode::Code(open)) = self.modes.last_mut() {
                    *open += 1;
                }
                self.at += 1;
                self.add(Token::Sign, start);
            }
            b'}' => {
                self.at += 1;
                match self.modes.last_mut() {
                    Some(Mode::Code(0)) => {
                        self.modes.pop();
                        self.add(Token::CodeEnd, start);
                    }
                    Some(Mode::Code(open)) => {
                        *open -= 1;
                        self.add(Token::Sign, start);
                    }
                    _ => self.add(Token::Sign, start),
                }
            }
            byte if byte.is_ascii_punctuation() && byte != b'_' => {
                let rest = &self.bytes[start..];
                let sign = SIGNS.iter().find(|sign| rest.starts_with(sign.as_bytes()));
                // `Type?::name`.
                let sign = sign.filter(|_| !rest.starts_with(b"?::"));
                self.at += sign.map_or(1, |sign| sign.len());
                self.add(Token::Sign, start);
            }
            _ => match name_length(self.rest()) {
                0 => {
                    let char = self.rest().chars().next();
                    self.at += char.map_or(1, char::len_utf8);
                    if !char.is_some_and(char::is_whitespace) {
                        self.add(Token::Sign, start);
                    }
                }
                length => {
                    self.at += length;
                    self.add(Token::Word, start);
                }
            },
        }
    }

    /// Comments can contain others.
    fn comment(&mut self) {
        let mut depth = 0u32;
        while self.at < self.bytes.len() {
            match (self.byte(0), self.byte(1)) {
                (b'/', b'*') => {
                    depth += 1;
                    self.at += 2;
                }
                (b'*', b'/') => {
                    depth -= 1;
                    self.at += 2;
                    if depth == 0 {
                        return;
                    }
                }
                (byte, _) => {
                    self.is_first |= byte == b'\n';
                    self.at += 1;
                }
            }
        }
        self.at = self.bytes.len();
        self.add(Token::Broken, self.at);
    }

    fn char(&mut self) {
        let start = self.at;
        self.at += 1;
        while !matches!(self.byte(0), b'\'' | b'\n' | 0) {
            self.at += if self.byte(0) == b'\\' { 2 } else { 1 };
        }
        let is_closed = self.byte(0) == b'\'';
        if is_closed {
            self.at += 1;
        }
        self.at = self.at.min(self.bytes.len());
        while !self.text.is_char_boundary(self.at) {
            self.at += 1;
        }
        self.add(Token::Char, start);
        if !is_closed {
            self.add(Token::Broken, self.at);
        }
    }

    fn number(&mut self) {
        let start = self.at;
        let is_hex = self.byte(0) == b'0' && matches!(self.byte(1), b'x' | b'X');
        loop {
            match self.byte(0) {
                b'e' | b'E' if !is_hex && matches!(self.byte(1), b'+' | b'-') => self.at += 2,
                b'.' if !is_hex && self.byte(1).is_ascii_digit() => self.at += 1,
                byte if byte.is_ascii_alphanumeric() || byte == b'_' => self.at += 1,
                _ => break,
            }
        }
        self.add(Token::Number, start);
    }

    fn text_start(&mut self, dollars: usize) {
        let start = self.at;
        let is_raw = self.rest().starts_with("\"\"\"");
        self.at += if is_raw { 3 } else { 1 };
        let dollars = dollars.max(1);
        self.add(Token::TextStart, start);
        self.modes.push(Mode::Text { is_raw, dollars });
    }

    fn end_text(&mut self, start: usize) {
        self.modes.pop();
        // Collapse non-interpolated strings to a single token.
        match self.out.last_mut() {
            Some(last) if last.token == Token::TextStart => {
                last.token = Token::Text;
                last.end = self.at as u32;
                self.is_first = false;
            }
            _ => self.add(Token::TextEnd, start),
        }
    }

    fn inside_text(&mut self, is_raw: bool, dollars: usize) {
        while self.at < self.bytes.len() {
            let start = self.at;
            match self.byte(0) {
                b'\\' if !is_raw => {
                    self.at = (self.at + 2).min(self.bytes.len());
                }
                b'"' if !is_raw => {
                    self.at += 1;
                    return self.end_text(start);
                }
                b'"' if self.rest().starts_with("\"\"\"") => {
                    // The last three quotes end the text, and those before belong to it.
                    let quotes = self.bytes[start..].iter().take_while(|byte| **byte == b'"');
                    self.at += quotes.count();
                    return self.end_text(start);
                }
                b'\n' if !is_raw => {
                    self.end_text(start);
                    return self.add(Token::Broken, start);
                }
                b'$' => {
                    let found = self.bytes[start..].iter().take_while(|byte| **byte == b'$');
                    let found = found.count();
                    self.at += found;
                    if found < dollars {
                        continue;
                    }
                    if self.byte(0) == b'{' {
                        self.at += 1;
                        self.is_first = false;
                        self.add(Token::CodeStart, start);
                        self.modes.push(Mode::Code(0));
                        return;
                    }
                    let name = self.at;
                    if self.byte(0) == b'`' {
                        let rest = &self.text[name + 1..];
                        if let Some(end) = rest.find(['`', '\n'])
                            && rest.as_bytes()[end] == b'`'
                        {
                            self.at += end + 2;
                            self.is_first = false;
                            self.add(Token::Quoted, name);
                        }
                        continue;
                    }
                    let length = name_length(self.rest());
                    if length > 0 {
                        self.at += length;
                        self.is_first = false;
                        self.add(Token::Word, name);
                    }
                }
                _ => self.at += 1,
            }
        }
        self.end_text(self.bytes.len());
        self.add(Token::Broken, self.bytes.len());
    }
}

/// Contextual Kotlin words that can also be identifiers.
const KOTLIN_WORDS: &[&str] = &[
    "by",
    "catch",
    "constructor",
    "context",
    "delegate",
    "dynamic",
    "field",
    "file",
    "finally",
    "get",
    "import",
    "init",
    "out",
    "param",
    "property",
    "receiver",
    "set",
    "setparam",
    "where",
];

/// Java keywords and contextual words.
const JAVA_WORDS: &[&str] = &[
    "_",
    "abstract",
    "assert",
    "boolean",
    "break",
    "byte",
    "case",
    "catch",
    "char",
    "class",
    "const",
    "continue",
    "default",
    "do",
    "double",
    "else",
    "enum",
    "extends",
    "false",
    "final",
    "finally",
    "float",
    "for",
    "goto",
    "if",
    "implements",
    "import",
    "instanceof",
    "int",
    "interface",
    "long",
    "native",
    "new",
    "non",
    "null",
    "package",
    "permits",
    "private",
    "protected",
    "public",
    "record",
    "return",
    "sealed",
    "short",
    "static",
    "strictfp",
    "super",
    "switch",
    "synchronized",
    "this",
    "throw",
    "throws",
    "transient",
    "true",
    "try",
    "var",
    "void",
    "volatile",
    "when",
    "while",
    "yield",
];

/// Everything in a Kotlin file that can be a name.
pub(crate) fn kotlin_words(text: &str) -> Vec<Span> {
    let mut words = Vec::new();
    let mut is_jump = false;
    for lexeme in lex(text) {
        let word = &text[lexeme.start as usize..lexeme.end as usize];
        match lexeme.token {
            Token::Quoted => words.push(lexeme.span()),
            Token::Word => {
                // `break@label`.
                let is_label =
                    std::mem::replace(&mut is_jump, matches!(word, "break" | "continue"));
                let is_name = !crate::kotlin::is_reserved(word) && !KOTLIN_WORDS.contains(&word);
                if is_name && !is_label {
                    words.push(lexeme.span());
                }
            }
            _ => is_jump &= word == "@" && !lexeme.is_first,
        }
    }
    words
}

/// Check brace balance outside comments and literals.
pub(crate) fn has_whole_blocks(text: &str, tokens: &[Lexeme]) -> bool {
    let mut open = 0usize;
    tokens.iter().all(|lexeme| {
        match (lexeme.token, text.as_bytes().get(lexeme.start as usize)) {
            (Token::Sign, Some(b'{')) => open += 1,
            (Token::Sign, Some(b'}')) if open == 0 => return false,
            (Token::Sign, Some(b'}')) => open -= 1,
            _ => {}
        }
        true
    }) && open == 0
}

/// Protoc's lower camel case preserves internal capitals and starts a word after a digit.
fn proto_field<'s>(statement: &[&'s str]) -> Option<(Name, &'s str)> {
    let (name, tag) = match statement {
        ["option" | "reserved" | "extensions", ..] => return None,
        [_, name, "=", tag, ..]
        | ["optional" | "required" | "repeated", _, name, "=", tag, ..]
        | ["map", "<", _, ",", _, ">", name, "=", tag, ..] => (*name, *tag),
        _ => return None,
    };
    if tag.parse::<u32>().ok()? == 0 || name_length(name) != name.len() {
        return None;
    }
    let mut field = String::with_capacity(name.len());
    let mut upper = false;
    for (index, ch) in name.chars().enumerate() {
        if ch != '_' {
            field.push(match (upper, index) {
                (true, _) => ch.to_ascii_uppercase(),
                (false, 0) => ch.to_ascii_lowercase(),
                _ => ch,
            });
        }
        upper = ch == '_' || ch.is_ascii_digit();
    }
    Some((Name::of(&field), name))
}

/// Only top-level messages and enums with separate Java files contribute package names.
pub(crate) fn proto_types(text: &str) -> Facts {
    read_proto(text, |_, _| {})
}

fn read_proto<'s>(text: &'s str, mut on_map: impl FnMut(Name, &'s str)) -> Facts {
    let mut package = None;
    let mut multiple = false;
    let mut types = Vec::new();
    let mut current = None;
    let mut statement = Vec::new();
    let mut depth = 0usize;
    for token in lex(text) {
        if matches!(token.token, Token::Broken | Token::TextStart) {
            return Facts::default();
        }
        let word = &text[token.start as usize..token.end as usize];
        if !matches!(word, ";" | "{" | "}") {
            // Through the numeric tag in `map<K, V> field = 1`; ignore trailing field options.
            if statement.len() < 9 {
                statement.push(word);
            }
            continue;
        }
        match (depth, word, &*statement) {
            (0, ";", ["option", "java_package", "=", value]) => {
                package = value.strip_prefix('"').and_then(|v| v.strip_suffix('"'));
            }
            (0, ";", ["option", "java_multiple_files", "=", value]) => multiple = *value == "true",
            (0, "{", ["message", name]) => {
                current = Some(ProtoType::Message {
                    name: Name::of(name),
                    kotlin: Name::of(&format!("{name}Kt")),
                    fields: Vec::new(),
                });
            }
            (0, "{", ["enum", name]) => {
                current = Some(ProtoType::Enum {
                    name: Name::of(name),
                    values: Vec::new(),
                });
            }
            (1, ";", words) => match (&mut current, words) {
                (Some(ProtoType::Message { fields, .. }), _) => {
                    if let Some((field, spelling)) = proto_field(words) {
                        fields.push(field);
                        if matches!(words, ["map", "<", ..]) {
                            on_map(field, spelling);
                        }
                    }
                }
                (
                    Some(ProtoType::Enum { values, .. }),
                    [name, "=", "-", number, ..] | [name, "=", number, ..],
                ) if number.parse::<u32>().is_ok() => {
                    values.push(Name::of(name));
                }
                _ => {}
            },
            (1, "}", _) => {
                types.extend(current.take().filter(
                    |ty| !matches!(ty, ProtoType::Enum { values, .. } if values.is_empty()),
                ));
            }
            (0, "}", _) => return Facts::default(),
            _ => {}
        }
        statement.clear();
        match word {
            "{" => depth += 1,
            "}" => depth -= 1,
            _ => {}
        }
    }
    let Some(package) = package.filter(|_| multiple && depth == 0) else {
        return Facts::default();
    };
    Facts {
        package: package
            .split('.')
            .take(MAX_PATH + 1)
            .map(|part| Word::new(part, Span::NONE))
            .collect(),
        proto_types: types,
        ..Facts::default()
    }
}

/// Original spellings of same-package map properties. These suggest searches, not links.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ProtoMaps(FxHashMap<PathId, Option<Box<str>>>);

impl ProtoMaps {
    /// Collect map fields from top-level messages with `java_package` and
    /// `java_multiple_files = true`. Conflicting spellings in the same Java package
    /// disqualify the property even when they come from different schemas.
    pub fn add_schema(&mut self, text: &str) {
        let mut maps = Vec::new();
        let facts = read_proto(text, |field, spelling| maps.push((field, spelling)));
        if facts.proto_types.is_empty() {
            return;
        }
        let package: Vec<_> = facts.package.iter().map(|word| word.name).collect();
        for (field, spelling) in maps {
            // Different messages can generate the same property from different spellings.
            let entry = self.0.entry(PathId::at(&package, field));
            let saved = entry.or_insert_with(|| Some(spelling.into()));
            if saved.as_deref() != Some(spelling) {
                *saved = None;
            }
        }
    }

    /// Recover the schema spelling for a qualified Kotlin property such as `msg.userIdsMap`.
    /// Byte `offset` must fall inside `name`, not a call, comment or string literal.
    /// The package must match, but the receiver's type is not checked.
    pub fn spelling_at(&self, source: &str, offset: usize, name: &str) -> Option<&str> {
        let field = name.strip_suffix("Map")?;
        let tokens = lex(source);
        let at = tokens.partition_point(|token| token.end as usize <= offset);
        let token = tokens.get(at)?;
        let word = |t: &Lexeme| &source[t.start as usize..t.end as usize];
        if token.start as usize > offset
            || token.token != Token::Word
            || word(token) != name
            || !matches!(word(tokens.get(at.checked_sub(1)?)?), "." | "?.")
            || matches!(word(tokens.get(at + 1)?), "(" | "{" | "<")
        {
            return None;
        }
        let package: Vec<_> = package(source, &tokens)?
            .iter()
            .map(|word| word.name)
            .collect();
        self.0
            .get(&PathId::at(&package, Name::of(field)))?
            .as_deref()
    }
}

/// Recover a package path, or `None` if uncertain. Kotlin comment nesting can hide
/// a Java package declaration when a comment contains another opening delimiter.
fn package(text: &str, tokens: &[Lexeme]) -> Option<Vec<Word>> {
    let word = |lexeme: &Lexeme| match lexeme.token {
        Token::Word | Token::Quoted => text.get(lexeme.start as usize..lexeme.end as usize),
        _ => None,
    };
    let is_known = |word: &str| {
        crate::kotlin::is_reserved(word)
            || KOTLIN_WORDS.contains(&word)
            || JAVA_WORDS.binary_search(&word).is_ok()
    };
    // Detect a partially written package declaration.
    let is_like_package = |index: usize| {
        let (mut words, mut dots, mut ends) = (0, 0, 0);
        let rest = tokens[index + 1..].iter();
        let line = rest.take_while(|lexeme| !lexeme.is_first && lexeme.token != Token::End);
        let mut line = tokens[index..=index].iter().chain(line);
        let has_more = line.any(|lexeme| {
            match (word(lexeme), text.as_bytes().get(lexeme.start as usize)) {
                (Some(_), _) => words += 1,
                (None, Some(b'.')) => dots += 1,
                (None, Some(b';')) => ends += 1,
                _ => return true,
            }
            false
        });
        !has_more && (dots > 0 || words == 2 || words == 1 && ends == 1)
    };
    let mut start = None;
    // Skip leading annotation arguments before looking for a package.
    let mut depth = 0u32;
    let mut is_odd = false;
    for (index, lexeme) in tokens.iter().enumerate() {
        match (word(lexeme), text.as_bytes().get(lexeme.start as usize)) {
            (Some(word), _) if lexeme.is_first && depth == 0 => match word {
                "package" => {
                    start = Some(index);
                    break;
                }
                // Without a package, a file starts with an import or a declaration.
                word if is_known(word) => break,
                _ => is_odd |= word.starts_with("pack") || is_like_package(index),
            },
            (None, Some(b'(')) => depth += 1,
            (None, Some(b')')) => depth = depth.saturating_sub(1),
            (None, Some(b'{')) if depth == 0 => break,
            _ => {}
        }
    }
    let Some(mut start) = start else {
        return (!is_odd).then(Vec::new);
    };
    // Keep template placeholders like `package ${name};` distinct from ordinary packages.
    let line = text.get(tokens[start].end as usize..)?.lines().next()?;
    let line = line.trim_start();
    let name = line.split(|char: char| char.is_whitespace() || matches!(char, ';' | '/'));
    let name = name.take(1).flat_map(str::chars).take(100);
    let name = name.collect::<String>();
    if name.contains(|char| !(is_name_part(char) || matches!(char, '.' | '`' | '$'))) {
        return Some(vec![Word::new(&name, Span::NONE)]);
    }
    let mut names = Vec::new();
    loop {
        start += 1;
        names.push(Word::new(
            word(tokens.get(start)?)?.trim_matches('`'),
            Span::NONE,
        ));
        start += 1;
        let next = tokens.get(start)?;
        // In Scala, the next line can go on with `package more`.
        let is_next = || next.is_first && word(next) == Some("package");
        let is_dot = !next.is_first && text.as_bytes().get(next.start as usize) == Some(&b'.');
        if !is_dot && !is_next() {
            break;
        }
    }
    (names.len() <= MAX_PATH).then_some(names)
}

/// Candidate names visible to other files, excluding Kotlin script declarations.
pub(crate) fn names(path: &str, text: &str) -> Vec<Name> {
    let mut names = Vec::new();
    let is_scala = path.ends_with(".scala");
    let has_accessors = !is_scala || text.contains("BeanProperty");
    // A lost accessor can shadow a Kotlin property, and a lost property a Java method.
    let mut add = |word: &str| {
        names.push(Name::of(word));
        if !has_accessors {
            return;
        }
        let properties = (0..2).filter_map(|values| crate::java::property_name(word, values));
        names.extend(properties.map(|name| Name::of(&name)));
        names.extend(crate::kotlin::accessor_names(word));
    };
    let is_java = path.ends_with(".java");
    // An unmatched delimiter can hide declarations inside a comment or literal.
    let mut is_hidden = text.contains("\"\"\"");
    if is_java {
        is_hidden |= !is_java_closed(text);
        for word in all_java_names(text) {
            add(&text[word.start as usize..word.end as usize]);
        }
    } else if path.ends_with(".kt") {
        for lexeme in lex(text) {
            is_hidden |= lexeme.token == Token::Broken && lexeme.end as usize == text.len();
            // A string literal in `@JvmName` can supply the only spelling Java sees.
            if matches!(lexeme.token, Token::Word | Token::Quoted | Token::Text) {
                let word = text.get(lexeme.start as usize..lexeme.end as usize);
                add(word.unwrap_or("").trim_matches(['`', '"']));
            }
        }
        let name = path.rsplit('/').next().unwrap_or(path);
        add(&crate::kotlin::file_class(name));
    }
    if is_scala {
        scala_names(text).for_each(&mut add);
        is_hidden = false;
    } else if path.ends_with(".groovy") {
        groovy_names(text).for_each(&mut add);
        // A script is a class, too.
        let name = path.rsplit('/').next().unwrap_or(path);
        add(name.trim_end_matches(".groovy"));
        is_hidden = false;
    }
    if is_hidden && !path.ends_with(".kts") {
        let is_part = |char: char| is_name_part(char) || is_java && char == '$';
        let words = text.split(|char| !is_part(char));
        words.filter(|word| !word.is_empty()).for_each(add);
    }
    names.sort_unstable();
    names.dedup();
    names
}

/// Scala or Groovy words paired with the preceding separator and remaining source.
fn words_between(text: &str) -> impl Iterator<Item = (&str, &str, &str)> {
    let is_part = |char: char| is_name_part(char) || char == '$';
    let mut rest = text;
    std::iter::from_fn(move || {
        let (between, word) = rest.split_at(rest.find(is_part)?);
        let end = word.find(|char| !is_part(char)).unwrap_or(word.len());
        let (word, behind) = word.split_at(end);
        rest = behind;
        Some((between, word, behind))
    })
}

fn is_only(between: &str, signs: &[char]) -> bool {
    let mut between = between.chars().filter(|char| !char.is_whitespace());
    between.all(|char| signs.contains(&char))
}

/// Approximate Scala declarations from keywords and type ascriptions. Comments can also match.
fn scala_names(text: &str) -> impl Iterator<Item = &str> {
    // The cases of an `enum` have nothing in front of them.
    let has_enum = text.contains("enum ");
    let mut is_declared = false;
    let mut is_value = false;
    words_between(text).filter_map(move |(between, word, behind)| {
        // `val a, b = 1` and `val (a, b) = c` declare two.
        let is_next = is_declared && is_only(between, &['`', '('])
            || is_value && is_only(between, &['`', ',', ')']);
        let behind = behind.trim_start_matches('`').trim_start();
        let has_type = behind.starts_with(':') && !behind.starts_with("::");
        is_value = matches!(word, "val" | "var") || is_value && is_next;
        is_declared = is_value
            || matches!(
                word,
                "class" | "object" | "trait" | "def" | "type" | "given"
            );
        (is_next || has_type || has_enum).then_some(word)
    })
}

/// Approximate Groovy declarations from types and keywords such as `def`. Expressions
/// like `println name` may also match.
fn groovy_names(text: &str) -> impl Iterator<Item = &str> {
    // From the first `enum Name {` on.
    let mut is_in_enum = false;
    let mut last = "";
    let mut is_declared = false;
    let mut is_comment = false;
    words_between(text).filter_map(move |(between, word, behind)| {
        let before = std::mem::replace(&mut last, word);
        let is_new_line = between.contains('\n');
        let start = between.rsplit('\n').next().unwrap_or(between);
        if is_new_line {
            is_comment = ["//", "/*", "*"]
                .iter()
                .any(|sign| start.trim_start().starts_with(sign));
        }
        is_comment &= !start.contains("*/");
        let is_modifier = matches!(
            before,
            "def"
                | "var"
                | "public"
                | "protected"
                | "private"
                | "static"
                | "final"
                | "abstract"
                | "synchronized"
                | "transient"
                | "volatile"
        );
        let is_class = matches!(before, "class" | "interface" | "trait" | "enum" | "record");
        let has_no_name = matches!(
            before,
            "" | "as"
                | "assert"
                | "case"
                | "else"
                | "extends"
                | "implements"
                | "import"
                | "in"
                | "instanceof"
                | "new"
                | "package"
                | "return"
                | "super"
                | "throw"
                | "throws"
        );
        let has_type = match between.trim() {
            "" => is_modifier || !has_no_name && !is_new_line,
            // `Map<String, ?> name`, `int[] name`
            signs => signs.ends_with(['>', ']']) && is_only(signs, &['<', '>', '[', ']', '?', ',']),
        };
        // A following identifier suggests a type; a quote may indicate a string fragment.
        let next = behind.trim_start_matches([' ', '\t']).chars().next();
        let is_type = next.is_some_and(|next| is_name_part(next) || "<[.\"'`$".contains(next));
        // Constants have no type in front of them.
        let is_constant = is_in_enum && between.contains(['{', ',', '\n']);
        let is_next = is_declared && between.trim() == ",";
        let is_class = is_class && between.trim().is_empty();
        is_declared = is_class || !is_type && (has_type || is_next || is_constant);
        if is_class && before == "enum" {
            let behind = behind.trim_start();
            is_in_enum |= behind.starts_with('{') || behind.starts_with("implements");
        }
        (is_declared && !is_comment).then_some(word)
    })
}

pub(crate) fn gap(path: &str, text: &str) -> Facts {
    let text = match path.ends_with(".java") && text.contains("\\u") {
        true => &without_escapes(text),
        false => text,
    };
    let package = package(text, &lex(text));
    let gap = Gap {
        has_package: package.is_some(),
        names: names(path, text),
    };
    Facts {
        language: match path.ends_with(".java") {
            true => Language::Java,
            false => Language::Kotlin,
        },
        package: package.unwrap_or_default(),
        gap: Some(gap),
        ..Facts::default()
    }
}

/// Decode Java Unicode escapes before tokenization: `\u0061` can occur in an identifier.
fn without_escapes(text: &str) -> String {
    let units: Vec<u16> = text.encode_utf16().collect();
    let mut plain = Vec::with_capacity(units.len());
    let mut at = 0;
    while let Some(&unit) = units.get(at) {
        plain.push(unit);
        at += 1;
        if unit != u16::from(b'\\') {
            continue;
        }
        let marks = units[at..]
            .iter()
            .take_while(|&&unit| unit == u16::from(b'u'));
        let start = at + marks.count();
        let digits = units.get(start..start + 4).filter(|_| start > at);
        let value = digits.and_then(|digits| {
            digits.iter().try_fold(0, |value, &digit| {
                let digit = char::from_u32(u32::from(digit))?.to_digit(16)?;
                Some(value * 16 + digit as u16)
            })
        });
        if let Some(value) = value {
            plain.pop();
            plain.push(value);
            at = start + 4;
        } else if units.get(at) == Some(&unit) {
            // An escaped backslash cannot start a Unicode escape.
            plain.push(unit);
            at += 1;
        }
    }
    String::from_utf16_lossy(&plain)
}

/// Escapes confined to string contents need not invalidate declaration lookup.
pub(crate) fn has_java_escapes(text: &str) -> bool {
    fn words(text: &str) -> impl Iterator<Item = &str> {
        let spans = all_java_names(text).into_iter();
        spans.map(|span| &text[span.start as usize..span.end as usize])
    }
    text.contains("\\u") && !words(text).eq(words(&without_escapes(text)))
}

/// Candidate Java identifiers, excluding keywords and jump labels.
pub(crate) fn java_words(text: &str) -> Vec<Span> {
    let mut words = Vec::new();
    all_java_parts(text, |span, part| {
        if part == JavaPart::Name
            && JAVA_WORDS
                .binary_search(&&text[span.start as usize..span.end as usize])
                .is_err()
        {
            words.push(span);
        }
    });
    words
}

/// Java identifiers, keywords and labels in source order.
pub(crate) fn all_java_names(text: &str) -> Vec<Span> {
    let mut words = Vec::new();
    all_java_parts(text, |span, part| {
        if matches!(part, JavaPart::Name | JavaPart::Label) {
            words.push(span);
        }
    });
    words
}

/// The numbers of a Java file, or its strings and characters.
pub(crate) fn java_literals(text: &str, wanted: JavaPart) -> Vec<Span> {
    let mut literals = Vec::new();
    all_java_parts(text, |span, part| {
        if part == wanted {
            literals.push(span);
        }
    });
    literals
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum JavaPart {
    /// Also a word of the language.
    Name,
    /// Behind `break` or `continue`.
    Label,
    Number,
    Text,
    Open,
    Close,
}

/// Count top-level Java blocks, returning `None` for unbalanced braces. Check the source
/// directly because parser recovery can discard braces after an unterminated literal.
pub(crate) fn count_java_blocks(text: &str) -> Option<usize> {
    let mut open = 0usize;
    let mut count = 0;
    let mut is_whole = true;
    all_java_parts(text, |_, part| match part {
        JavaPart::Open => open += 1,
        JavaPart::Close if open == 0 => is_whole = false,
        JavaPart::Close => {
            open -= 1;
            count += usize::from(open == 0);
        }
        _ => {}
    });
    (is_whole && open == 0).then_some(count)
}

/// Whether all comments and text blocks in a Java file have an end.
pub(crate) fn is_java_closed(text: &str) -> bool {
    all_java_parts(text, |_, _| ())
}

/// Scan Java tokens, returning false for an unterminated comment or text block.
fn all_java_parts(text: &str, mut found: impl FnMut(Span, JavaPart)) -> bool {
    let bytes = text.as_bytes();
    let mut is_closed = true;
    let mut at = 0;
    // `break label` and `continue label`.
    let mut is_label = false;
    let span = |start: usize, end: usize| Span {
        start: start as u32,
        end: end as u32,
    };
    while at < bytes.len() {
        let rest = &text[at..];
        if rest.starts_with("//") {
            at = rest.find('\n').map_or(text.len(), |length| at + length);
        } else if let Some(comment) = rest.strip_prefix("/*") {
            let length = comment.find("*/");
            is_closed &= length.is_some();
            at = length.map_or(text.len(), |length| at + length + 4);
        } else if matches!(bytes[at], b'"' | b'\'') {
            let end = end_of_text(text, at);
            is_closed &= end.is_some();
            let end = end.unwrap_or(text.len());
            found(span(at, end), JavaPart::Text);
            at = end;
        } else if bytes[at].is_ascii_digit() {
            // `0x1F`, `1e5` and `10L` are no names.
            let is_part = |char: char| char.is_alphanumeric() || char == '_';
            let length = rest.find(|char| !is_part(char)).unwrap_or(rest.len());
            found(span(at, at + length), JavaPart::Number);
            at += length;
        } else {
            let is_part = |char: char| char.is_alphanumeric() || matches!(char, '_' | '$');
            let length = rest.find(|char| !is_part(char)).unwrap_or(rest.len());
            if length == 0 {
                is_label &= bytes[at].is_ascii_whitespace();
                match bytes[at] {
                    b'{' => found(span(at, at + 1), JavaPart::Open),
                    b'}' => found(span(at, at + 1), JavaPart::Close),
                    _ => {}
                }
                at += rest.chars().next().map_or(1, char::len_utf8);
                continue;
            }
            let word = &rest[..length];
            let is_named = std::mem::replace(&mut is_label, matches!(word, "break" | "continue"));
            let part = match is_named {
                true => JavaPart::Label,
                false => JavaPart::Name,
            };
            found(span(at, at + length), part);
            at += length;
        }
    }
    is_closed
}

/// Recover ordinary string and character literals at the line boundary. Only an
/// unterminated text block returns `None`.
fn end_of_text(text: &str, start: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let is_block = text[start..].starts_with("\"\"\"");
    let end = match is_block {
        true => "\"\"\"",
        false => &text[start..=start],
    };
    let mut at = start + end.len();
    while at < bytes.len() {
        if bytes[at] == b'\\' {
            at += 2;
        } else if text.as_bytes()[at..].starts_with(end.as_bytes()) {
            return Some(at + end.len());
        } else if bytes[at] == b'\n' && !is_block {
            return Some(at);
        } else {
            at += 1;
        }
    }
    (!is_block).then_some(text.len())
}
