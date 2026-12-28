//! Tokens of macro calls, and the expansion of `macro_rules!`.
//!
//! The matcher follows the chapter "Macros By Example" of the Rust Reference. It skips over a
//! fragment such as `$e:expr` by its delimiters instead of parsing it, which is enough because the
//! compiler has already accepted the code. Every token keeps its place in the file, so names that a
//! call passes to a macro can be found again in the expansion.

use std::rc::Rc;

use smallvec::SmallVec;

use crate::ast::Span;
use crate::work::Work;

/// Where a piece of text comes from.
#[derive(Debug, Clone)]
pub(crate) enum Origin {
    /// The text starts at this offset in the file. It is negative when something was put in front.
    Offset(i64),
    /// Places of single tokens by their start in the text, sorted.
    Tokens(Box<[(u32, Span)]>),
}

impl Origin {
    /// The place in the file of a token of the text.
    pub(crate) fn span(&self, token: Span) -> Span {
        match self {
            Self::Offset(offset) => Span {
                start: (i64::from(token.start) + offset) as u32,
                end: (i64::from(token.end) + offset) as u32,
            },
            Self::Tokens(places) => places
                .binary_search_by_key(&token.start, |(start, _)| *start)
                .map_or(Span::NONE, |index| places[index].1),
        }
    }
}

/// Text of a macro call or macro definition.
#[derive(Debug, Clone)]
pub(crate) struct Snippet {
    pub text: Box<str>,
    pub origin: Origin,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TokenKind {
    Ident,
    Lifetime,
    Literal,
    Punctuation,
    Open,
    Close,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Token<'a> {
    pub kind: TokenKind,
    pub text: &'a str,
    /// Place in the file, if it has one.
    pub span: Span,
    /// For an opening delimiter, how many tokens there are up to the closing one.
    pub length: u32,
    /// Belongs together with the next token: `>>` can also end two lists of arguments.
    pub is_joint: bool,
}

impl Token<'_> {
    /// A token that is not in the file.
    pub(crate) fn made(text: &'static str, kind: TokenKind) -> Self {
        Self {
            kind,
            text,
            span: Span::NONE,
            length: 0,
            is_joint: false,
        }
    }

    pub(crate) fn is(&self, text: &str) -> bool {
        self.text == text && self.kind != TokenKind::Literal
    }
}

const PUNCTUATION: [&str; 21] = [
    "<<=", "...", "..=", "<<", "+=", "-=", "*=", "/=", "%=", "^=", "&=", "|=", "==", "!=", "<=",
    "&&", "||", "..", "::", "->", "=>",
];

/// Splits a text into tokens. Comments and white space are dropped.
pub(crate) fn tokenize<'a>(text: &'a str, origin: &Origin) -> Vec<Token<'a>> {
    let bytes = text.as_bytes();
    let mut tokens = Vec::<Token<'a>>::new();
    let mut open = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let start = at;
        let rest = &text[at..];
        let Some(first) = rest.chars().next() else {
            break;
        };
        let kind = match first {
            _ if first.is_whitespace() => {
                at += first.len_utf8();
                continue;
            }
            '/' if rest.starts_with("//") => {
                at += rest.find('\n').unwrap_or(rest.len());
                continue;
            }
            '/' if rest.starts_with("/*") => {
                at += block_comment_length(rest);
                continue;
            }
            '(' | '[' | '{' => {
                open.push(tokens.len());
                at += 1;
                TokenKind::Open
            }
            ')' | ']' | '}' => {
                if let Some(opened) = open.pop() {
                    let length = (tokens.len() - opened) as u32;
                    tokens[opened].length = length;
                }
                at += 1;
                TokenKind::Close
            }
            '\'' => {
                let length = char_length(rest);
                at += length.unwrap_or_else(|| 1 + ident_length(&rest[1..]));
                at = at.max(start + 1);
                match length {
                    Some(_) => TokenKind::Literal,
                    None => TokenKind::Lifetime,
                }
            }
            '"' => {
                at += string_length(rest);
                TokenKind::Literal
            }
            '0'..='9' => {
                at += number_length(rest);
                TokenKind::Literal
            }
            _ if is_ident_start(first) => match prefixed_literal_length(rest) {
                Some(length) => {
                    at += length;
                    TokenKind::Literal
                }
                None => {
                    if rest.starts_with("r#") {
                        at += 2;
                    }
                    at += ident_length(&text[at..]);
                    at = at.max(start + 1);
                    TokenKind::Ident
                }
            },
            _ => {
                let long = PUNCTUATION.iter().find(|mark| rest.starts_with(**mark));
                at += long.map_or(0, |mark| mark.len()).max(first.len_utf8());
                TokenKind::Punctuation
            }
        };
        tokens.push(Token {
            kind,
            text: &text[start..at],
            span: origin.span(Span {
                start: start as u32,
                end: at as u32,
            }),
            length: 0,
            is_joint: first == '>' && matches!(bytes.get(at), Some(b'>' | b'=')),
        });
    }
    // Delimiters that are never closed reach to the end.
    for opened in open {
        tokens[opened].length = (tokens.len() - opened - 1) as u32;
    }
    tokens
}

fn is_ident_start(c: char) -> bool {
    c == '_' || c.is_alphabetic()
}

fn ident_length(text: &str) -> usize {
    text.find(|c: char| c != '_' && !c.is_alphanumeric())
        .unwrap_or(text.len())
}

fn block_comment_length(text: &str) -> usize {
    let mut depth = 0;
    let mut at = 0;
    while at < text.len() {
        let rest = &text.as_bytes()[at..];
        if rest.starts_with(b"/*") {
            depth += 1;
            at += 2;
        } else if rest.starts_with(b"*/") {
            depth -= 1;
            at += 2;
            if depth == 0 {
                return at;
            }
        } else {
            at += 1;
        }
    }
    text.len()
}

/// Length of a character literal, or `None` for a lifetime.
fn char_length(text: &str) -> Option<usize> {
    let mut chars = text.char_indices().skip(1);
    let (_, first) = chars.next()?;
    if first == '\\' {
        chars.next();
        return chars.find(|(_, c)| *c == '\'').map(|(at, _)| at + 1);
    }
    let (at, second) = chars.next()?;
    (second == '\'').then_some(at + 1)
}

fn string_length(text: &str) -> usize {
    let mut is_escaped = false;
    for (at, c) in text.char_indices().skip(1) {
        match c {
            _ if is_escaped => is_escaped = false,
            '\\' => is_escaped = true,
            '"' => return at + 1,
            _ => {}
        }
    }
    text.len()
}

/// Length of `b".."`, `c".."`, `b'.'` and raw strings.
fn prefixed_literal_length(text: &str) -> Option<usize> {
    let letters = text.find(|c| !matches!(c, 'b' | 'c' | 'r'))?;
    let (prefix, rest) = text.split_at(letters);
    if prefix.is_empty() || prefix.len() > 2 {
        return None;
    }
    if rest.starts_with('\'') && prefix == "b" {
        return char_length(rest).map(|length| letters + length);
    }
    if !prefix.ends_with('r') {
        return rest.starts_with('"').then(|| letters + string_length(rest));
    }
    let hashes = rest.len() - rest.trim_start_matches('#').len();
    if !rest[hashes..].starts_with('"') {
        return None;
    }
    let end = format!("\"{}", "#".repeat(hashes));
    let body = letters + hashes + 1;
    Some(
        text[body..]
            .find(&end)
            .map_or(text.len(), |at| body + at + end.len()),
    )
}

fn number_length(text: &str) -> usize {
    let mut length = ident_length(text);
    let rest = &text[length..];
    // `1.0` is one number, but `1..2` and `1.max(2)` are not.
    if let Some(fraction) = rest.strip_prefix('.')
        && !fraction.starts_with(|c: char| c == '.' || is_ident_start(c))
    {
        length += 1 + ident_length(fraction);
    }
    let is_exponent = text[..length].ends_with(['e', 'E']) && !text.starts_with("0x");
    if is_exponent && text[length..].starts_with(['+', '-']) {
        length += 1 + ident_length(&text[length + 1..]);
    }
    length
}

/// Text that a parser can read, and where its tokens come from.
pub(crate) fn write_tokens(tokens: &[Token<'_>], prefix: &str, suffix: &str) -> Snippet {
    let mut text = String::from(prefix);
    let mut places = Vec::new();
    for token in tokens {
        if token.kind != TokenKind::Punctuation && !token.span.is_none() {
            places.push((text.len() as u32, token.span));
        }
        text.push_str(token.text);
        // The grammar reads `$name` and `macro_rules!` as one token.
        if !token.is_joint && !matches!(token.text, "$" | "macro_rules") {
            text.push(' ');
        }
    }
    text.push_str(suffix);
    Snippet {
        text: text.into(),
        origin: Origin::Tokens(places.into()),
    }
}

/// Splits tokens at a separator that is outside of delimiters.
pub(crate) fn split_tokens<'s, 'a>(
    tokens: &'s [Token<'a>],
    separator: &str,
) -> Vec<&'s [Token<'a>]> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut at = 0;
    while at < tokens.len() {
        if tokens[at].is(separator) {
            parts.push(&tokens[start..at]);
            start = at + 1;
        }
        at = after(tokens, at);
    }
    if start < tokens.len() {
        parts.push(&tokens[start..]);
    }
    parts
}

/// Where a token is that is outside of delimiters.
pub(crate) fn position(tokens: &[Token<'_>], wanted: &str) -> Option<usize> {
    let at = until(tokens, |token| token.is(wanted));
    (at < tokens.len()).then_some(at)
}

/// Names that a string literal takes from around it when it is used as a format string, as places
/// in the literal.
pub(crate) fn captured_names(literal: &str) -> Vec<(usize, usize)> {
    let bytes = literal.as_bytes();
    let is_raw = literal.starts_with('r');
    let mut names = Vec::new();
    let mut add = |start: usize, end: usize| {
        let name = &literal[start..end];
        if name.starts_with(is_ident_start) && ident_length(name) == name.len() && name != "_" {
            names.push((start, end));
        }
    };
    let mut at = 0;
    while at < bytes.len() {
        match bytes[at] {
            b'\\' if !is_raw => {
                // `\u{7b}` has braces of its own.
                let is_unicode = literal[at..].starts_with("\\u{");
                let length = is_unicode.then(|| literal[at..].find('}')).flatten();
                at += length.unwrap_or(1) + 1;
            }
            b'{' if bytes.get(at + 1) == Some(&b'{') => at += 2,
            b'{' => {
                let start = at + 1;
                let Some(length) = literal[start..].find('}') else {
                    break;
                };
                let end = start + length;
                let name_end = literal[start..end]
                    .find(':')
                    .map_or(end, |colon| start + colon);
                add(start, literal[..name_end].trim_end().len().max(start));
                // `{:width$.precision$}`.
                for (dollar, _) in literal[name_end..end].match_indices('$') {
                    let dollar = name_end + dollar;
                    let before = literal[name_end..dollar].char_indices().rev();
                    let before = before.take_while(|(_, c)| *c == '_' || c.is_alphanumeric());
                    if let Some((first, _)) = before.last() {
                        add(name_end + first, dollar);
                    }
                }
                at = end + 1;
            }
            _ => at += 1,
        }
    }
    names
}

/// The position after the token or delimited group at `at`.
fn after(tokens: &[Token<'_>], at: usize) -> usize {
    (at + tokens[at].length as usize + 1).min(tokens.len())
}

/// The tokens inside the delimiters around `tokens`.
pub(crate) fn inside<'s, 'a>(tokens: &'s [Token<'a>]) -> &'s [Token<'a>] {
    match tokens.first() {
        Some(first) if first.kind == TokenKind::Open => {
            &tokens[1..(first.length as usize).clamp(1, tokens.len())]
        }
        _ => tokens,
    }
}

#[derive(Debug)]
enum Matcher<'a> {
    Token(Token<'a>),
    Group(Token<'a>, Vec<Matcher<'a>>),
    Fragment(&'a str, &'a str),
    Repeat {
        body: Vec<Matcher<'a>>,
        /// Variables in the body.
        names: Vec<&'a str>,
        separator: Option<Token<'a>>,
        operator: &'a str,
    },
}

/// What a macro variable stands for.
#[derive(Debug, Clone)]
enum Binding<'t, 'a> {
    Tokens(&'a str, &'t [Token<'a>]),
    Repeated(Rc<[Bindings<'t, 'a>]>),
}

type Bindings<'t, 'a> = SmallVec<[(&'a str, Binding<'t, 'a>); 2]>;

/// Limits the work for one expansion, because the code decides how much there is.
struct Fuel {
    left: usize,
    /// How many calls of [`match_all`] are inside of each other.
    depth: usize,
}

/// What it costs to parse a token, compared with one step of anything else that work is counted for.
pub(crate) const PARSE_COST: usize = 16;

const MAX_FUEL: usize = 1_000_000;
const MAX_TOKENS: usize = 200_000;
/// How deep delimiters can be nested.
pub(crate) const MAX_NESTING: usize = 200;
/// How deep a match can look ahead from within another one. Nobody writes that many repetitions in
/// a row.
const MAX_MATCHES: usize = 500;

impl Fuel {
    fn burn(&mut self, amount: usize) -> Option<()> {
        let left = self.left.checked_sub(amount);
        self.left = left.unwrap_or(0);
        left.map(|_| ())
    }
}

pub(crate) fn nesting(tokens: &[Token<'_>]) -> usize {
    let (mut depth, mut deepest) = (0usize, 0);
    for token in tokens {
        match token.kind {
            TokenKind::Open => depth += 1,
            TokenKind::Close => depth = depth.saturating_sub(1),
            _ => {}
        }
        deepest = deepest.max(depth);
    }
    deepest
}

/// Expands a call with the first rule that matches. `rules` is everything between the outer
/// delimiters of the definition, and `arguments` everything between those of the call.
/// `macro_crate` replaces `$crate`. `work` is what can still be spent, on this and on parsing the
/// result.
pub(crate) fn expand<'a>(
    rules: &[Token<'a>],
    arguments: &[Token<'a>],
    macro_crate: &'a str,
    work: &Work,
) -> Option<Vec<Token<'a>>> {
    // Looking at a token is much faster than other steps.
    let limit = MAX_FUEL.min(work.left().saturating_mul(4));
    let mut fuel = Fuel {
        left: limit,
        depth: 0,
    };
    let expanded = expand_within(rules, arguments, macro_crate, &mut fuel);
    let parsed = expanded
        .as_ref()
        .map_or(0, |tokens| tokens.len() * PARSE_COST);
    work.spend((limit - fuel.left) / 4 + parsed);
    expanded
}

fn expand_within<'a>(
    rules: &[Token<'a>],
    arguments: &[Token<'a>],
    macro_crate: &'a str,
    fuel: &mut Fuel,
) -> Option<Vec<Token<'a>>> {
    fuel.burn(rules.len() + arguments.len())?;
    if nesting(rules).max(nesting(arguments)) > MAX_NESTING {
        return None;
    }
    let mut at = 0;
    while at < rules.len() {
        let pattern_end = after(rules, at);
        let body_start = pattern_end + 1;
        if !rules.get(pattern_end)?.is("=>") || body_start >= rules.len() {
            return None;
        }
        let body_end = after(rules, body_start);
        let matchers = read_matchers(inside(&rules[at..pattern_end]));
        let mut bindings = Bindings::default();
        let matched = match_all(&matchers, arguments, &mut bindings, fuel);
        if matched == Some(arguments.len()) {
            let mut out = Vec::new();
            let body = inside(&rules[body_start..body_end]);
            let scope = Scope {
                own: vec![&bindings],
                outer: None,
            };
            transcribe(body, &scope, macro_crate, &mut out, fuel)?;
            return Some(with_lengths(out));
        }
        // Another rule must not be taken because this one was too much work.
        if fuel.left == 0 {
            return None;
        }
        at = body_end;
        if rules.get(at).is_some_and(|token| token.is(";")) {
            at += 1;
        }
    }
    None
}

/// Lengths of groups change when variables are replaced.
fn with_lengths(mut tokens: Vec<Token<'_>>) -> Vec<Token<'_>> {
    let mut open = Vec::new();
    for at in 0..tokens.len() {
        match tokens[at].kind {
            TokenKind::Open => open.push(at),
            TokenKind::Close => {
                if let Some(opened) = open.pop() {
                    tokens[opened].length = (at - opened) as u32;
                }
            }
            _ => {}
        }
    }
    tokens
}

/// Reads `$( .. ) separator? operator` whose group starts at `at`. Returns the separator, the
/// operator and the position after it.
fn repetition<'a>(tokens: &[Token<'a>], at: usize) -> Option<(Option<Token<'a>>, &'a str, usize)> {
    let end = after(tokens, at);
    let is_operator = |token: &Token<'_>| matches!(token.text, "*" | "+" | "?");
    let next = tokens.get(end)?;
    match tokens.get(end + 1) {
        Some(operator) if is_operator(operator) && !(is_operator(next) && next.text != "?") => {
            Some((Some(*next), operator.text, end + 2))
        }
        _ if is_operator(next) => Some((None, next.text, end + 1)),
        _ => None,
    }
}

fn read_matchers<'a>(tokens: &[Token<'a>]) -> Vec<Matcher<'a>> {
    let mut matchers = Vec::new();
    let mut at = 0;
    while at < tokens.len() {
        let token = tokens[at];
        let next = tokens.get(at + 1);
        if token.is("$")
            && let Some(next) = next
        {
            if next.is("(")
                && let Some((separator, operator, end)) = repetition(tokens, at + 1)
            {
                let body = read_matchers(inside(&tokens[at + 1..]));
                matchers.push(Matcher::Repeat {
                    names: names_in(&body),
                    body,
                    separator,
                    operator,
                });
                at = end;
                continue;
            }
            if let (Some(colon), Some(fragment)) = (tokens.get(at + 2), tokens.get(at + 3))
                && colon.is(":")
                && next.kind == TokenKind::Ident
            {
                matchers.push(Matcher::Fragment(next.text, fragment.text));
                at += 4;
                continue;
            }
        }
        if token.kind == TokenKind::Open {
            matchers.push(Matcher::Group(token, read_matchers(inside(&tokens[at..]))));
        } else {
            matchers.push(Matcher::Token(token));
        }
        at = after(tokens, at);
    }
    matchers
}

/// Matches from the start of `tokens` and returns how many were used.
fn match_all<'t, 'a>(
    matchers: &[Matcher<'a>],
    tokens: &'t [Token<'a>],
    bindings: &mut Bindings<'t, 'a>,
    fuel: &mut Fuel,
) -> Option<usize> {
    if fuel.depth == MAX_MATCHES {
        fuel.left = 0;
        return None;
    }
    fuel.depth += 1;
    let matched = match_each(matchers, tokens, bindings, fuel);
    fuel.depth -= 1;
    matched
}

fn match_each<'t, 'a>(
    matchers: &[Matcher<'a>],
    tokens: &'t [Token<'a>],
    bindings: &mut Bindings<'t, 'a>,
    fuel: &mut Fuel,
) -> Option<usize> {
    let mut at = 0;
    for (index, matcher) in matchers.iter().enumerate() {
        fuel.burn(1)?;
        match matcher {
            Matcher::Token(expected) => {
                if tokens.get(at)?.text != expected.text {
                    return None;
                }
                at += 1;
            }
            Matcher::Group(open, body) => {
                let token = tokens.get(at)?;
                if token.kind != TokenKind::Open || token.text != open.text {
                    return None;
                }
                let content = inside(&tokens[at..]);
                if match_all(body, content, bindings, fuel)? != content.len() {
                    return None;
                }
                at = after(tokens, at);
            }
            Matcher::Fragment(name, fragment) => {
                let Some(length) = fragment_length(fragment, &tokens[at..]) else {
                    // Looking for the end of an item can go through everything.
                    if matches!(*fragment, "item" | "stmt") {
                        fuel.burn(tokens.len() - at)?;
                    }
                    return None;
                };
                fuel.burn(length)?;
                let bound = Binding::Tokens(fragment, &tokens[at..at + length]);
                bindings.push((name, bound));
                at += length;
            }
            Matcher::Repeat {
                body,
                names,
                separator,
                operator,
            } => {
                let rest = &matchers[index + 1..];
                let mut rounds = Vec::new();
                loop {
                    let mut start = at;
                    if at >= tokens.len() || *operator == "?" && rounds.len() == 1 {
                        break;
                    }
                    if let Some(separator) = separator
                        && !rounds.is_empty()
                    {
                        if tokens[at].text != separator.text {
                            break;
                        }
                        start += 1;
                    }
                    // A token that has to come next ends the repetition.
                    if let Some(Matcher::Token(next)) = rest.first()
                        && next.text == tokens.get(start).map_or("", |token| token.text)
                        && !matches!(body.first(), Some(Matcher::Token(first)) if first.text == next.text)
                        && match_all(rest, &tokens[start..], &mut Bindings::default(), fuel)
                            == Some(tokens.len() - start)
                    {
                        break;
                    }
                    let mut round = Bindings::default();
                    match match_all(body, &tokens[start..], &mut round, fuel) {
                        Some(length) if length > 0 => {
                            at = start + length;
                            rounds.push(round);
                        }
                        _ => break,
                    }
                }
                fuel.burn(names.len())?;
                if fuel.left == 0 || rounds.is_empty() && *operator == "+" {
                    return None;
                }
                let rounds = Rc::<[_]>::from(rounds);
                let names = names.iter();
                bindings.extend(names.map(|name| (*name, Binding::Repeated(rounds.clone()))));
            }
        }
    }
    Some(at)
}

fn names_in<'a>(matchers: &[Matcher<'a>]) -> Vec<&'a str> {
    let mut found = Vec::new();
    for matcher in matchers {
        match matcher {
            Matcher::Fragment(name, _) => found.push(*name),
            Matcher::Group(_, body) => found.extend(names_in(body)),
            Matcher::Repeat { names, .. } => found.extend(names),
            Matcher::Token(_) => {}
        }
    }
    found
}

/// How many tokens a fragment takes, or `None` if it does not match.
fn fragment_length(fragment: &str, tokens: &[Token<'_>]) -> Option<usize> {
    let is_ident = |token: &Token<'_>| token.kind == TokenKind::Ident && token.text != "_";
    if fragment == "vis" {
        let first = tokens.first();
        return Some(match first {
            Some(first) if first.is("pub") => match tokens.get(1) {
                Some(open) if open.is("(") && is_restriction(inside(&tokens[1..])) => {
                    after(tokens, 1)
                }
                _ => 1,
            },
            _ => 0,
        });
    }
    let first = tokens.first()?;
    let length = match fragment {
        "ident" => usize::from(is_ident(first)),
        "lifetime" => usize::from(first.kind == TokenKind::Lifetime),
        "tt" if first.is_joint => {
            // `>>`, `>=` and `>>=` are one token here.
            let is_shift = tokens.get(1).is_some_and(|next| next.is(">"));
            let ends_with_equals = tokens.get(2).is_some_and(|last| last.is("="));
            2 + usize::from(is_shift && tokens[1].is_joint && ends_with_equals)
        }
        "tt" => after(tokens, 0),
        "block" => {
            if first.is("{") {
                after(tokens, 0)
            } else {
                0
            }
        }
        "literal" => {
            let sign = usize::from(first.is("-"));
            let literal = tokens.get(sign)?;
            let is_literal =
                literal.kind == TokenKind::Literal || matches!(literal.text, "true" | "false");
            if is_literal { sign + 1 } else { 0 }
        }
        "ty" | "path" => type_length(tokens),
        "expr" | "expr_2021" => expression_length(tokens),
        "stmt" => {
            if first.is("let") {
                until(tokens, |token| token.is(";"))
            } else {
                item_length(tokens).unwrap_or_else(|| expression_length(tokens))
            }
        }
        "pat" => until(tokens, |token| {
            matches!(token.text, "=>" | "=" | "," | "if" | "in" | ";")
        }),
        "pat_param" => until(tokens, |token| {
            matches!(token.text, "=>" | "=" | "," | "if" | "in" | "|" | ";")
        }),
        "meta" => {
            let path = type_length(tokens);
            match tokens.get(path) {
                Some(next) if next.kind == TokenKind::Open => after(tokens, path),
                Some(next) if next.is("=") => path + 1 + expression_length(tokens.get(path + 1..)?),
                _ => path,
            }
        }
        "item" => item_length(tokens)?,
        _ => 0,
    };
    (length > 0).then_some(length)
}

fn is_restriction(tokens: &[Token<'_>]) -> bool {
    matches!(tokens, [first, ..] if matches!(first.text, "crate" | "self" | "super" | "in"))
}

fn until(tokens: &[Token<'_>], is_end: impl Fn(&Token<'_>) -> bool) -> usize {
    let mut at = 0;
    while at < tokens.len() && !is_end(&tokens[at]) {
        at = after(tokens, at);
    }
    at
}

/// The position after `<..>` that starts at `at`.
fn after_angles(tokens: &[Token<'_>], mut at: usize) -> usize {
    let mut depth = 0i32;
    while at < tokens.len() {
        match tokens[at].text {
            "<" => depth += 1,
            "<<" => depth += 2,
            ">" => depth -= 1,
            ";" => return at,
            _ => {}
        }
        at = after(tokens, at);
        if depth <= 0 {
            break;
        }
    }
    at
}

fn type_length(tokens: &[Token<'_>]) -> usize {
    let Some(mut at) = type_start(tokens) else {
        return 0;
    };
    // Types follow `->` and `+`, so this goes on until neither comes next.
    while let Some(token) = tokens.get(at) {
        match token.text {
            "<" | "<<" => at = after_angles(tokens, at),
            "::" => {
                at += 1;
                if tokens
                    .get(at)
                    .is_some_and(|token| token.kind == TokenKind::Ident)
                {
                    at += 1;
                }
            }
            "(" => at = after(tokens, at),
            "!" if tokens
                .get(at + 1)
                .is_some_and(|token| token.kind == TokenKind::Open) =>
            {
                at = after(tokens, at + 1);
            }
            "->" | "+" => {
                let Some(next) = type_start(&tokens[at + 1..]) else {
                    break;
                };
                at += 1 + next;
            }
            _ => break,
        }
    }
    at
}

/// The length of the first part of a type, up to its first name or group.
fn type_start(tokens: &[Token<'_>]) -> Option<usize> {
    let mut at = 0;
    while let Some(token) = tokens.get(at) {
        match token.text {
            "&" | "&&" | "*" | "mut" | "const" | "dyn" | "impl" | "unsafe" | "extern" | "?" => {
                at += 1
            }
            "for" => at = after_angles(tokens, at + 1),
            "!" | "fn" => return Some(at + 1),
            _ if token.kind == TokenKind::Lifetime => at += 1,
            // `extern "C" fn()`.
            _ if token.kind == TokenKind::Literal && at > 0 && tokens[at - 1].is("extern") => {
                at += 1
            }
            "(" | "[" => return Some(after(tokens, at)),
            "<" | "::" => return Some(at),
            _ if token.kind == TokenKind::Ident && !is_keyword(token.text) => return Some(at + 1),
            _ => return None,
        }
    }
    (at > 0).then_some(at)
}

/// Keywords that cannot be the first name of a type.
fn is_keyword(name: &str) -> bool {
    matches!(
        name,
        "as" | "async"
            | "await"
            | "break"
            | "continue"
            | "else"
            | "enum"
            | "false"
            | "if"
            | "in"
            | "let"
            | "loop"
            | "match"
            | "mod"
            | "move"
            | "pub"
            | "ref"
            | "return"
            | "static"
            | "struct"
            | "trait"
            | "true"
            | "type"
            | "use"
            | "where"
            | "while"
    )
}

fn expression_length(tokens: &[Token<'_>]) -> usize {
    let mut at = 0;
    // Whether an operand has to come next. There `|` starts a closure and `<` a path.
    let mut needs_operand = true;
    while let Some(token) = tokens.get(at) {
        match token.text {
            "," | ";" | "=>" if token.kind == TokenKind::Punctuation => break,
            "|" if needs_operand => {
                at += 1;
                at += until(&tokens[at..], |token| token.is("|")) + 1;
                continue;
            }
            "<" if needs_operand => {
                at = after_angles(tokens, at);
                continue;
            }
            "::" if tokens.get(at + 1).is_some_and(|next| next.is("<")) => {
                at = after_angles(tokens, at + 1);
                needs_operand = false;
                continue;
            }
            "as" if token.kind == TokenKind::Ident && !needs_operand => {
                at += 1 + type_length(&tokens[at + 1..]);
                continue;
            }
            "struct" | "enum" | "fn" | "impl" | "trait" | "mod" | "use" | "type" | "let"
            | "pub"
                if token.kind == TokenKind::Ident && at == 0 =>
            {
                return 0;
            }
            _ => {}
        }
        needs_operand = match token.kind {
            TokenKind::Punctuation => !token.is("?"),
            TokenKind::Ident => matches!(
                token.text,
                "return" | "break" | "in" | "if" | "match" | "while" | "move" | "async" | "else"
            ),
            _ => false,
        };
        at = after(tokens, at);
    }
    at.min(tokens.len())
}

fn item_length(tokens: &[Token<'_>]) -> Option<usize> {
    let mut at = 0;
    while tokens.get(at)?.is("#") {
        at = after(tokens, at + 1);
    }
    at += fragment_length("vis", &tokens[at..])?;
    let mut ends_with_braces = true;
    let mut is_item = false;
    for token in &tokens[at..] {
        match token.text {
            "unsafe" | "async" | "extern" | "default" => {}
            "const" => {
                // `const fn` and `const NAME`.
                let next = tokens
                    .iter()
                    .skip_while(|other| !other.is("const"))
                    .nth(1)?;
                if !matches!(next.text, "fn" | "unsafe" | "async" | "extern") {
                    ends_with_braces = false;
                    is_item = true;
                    break;
                }
            }
            "static" | "type" | "use" => {
                ends_with_braces = false;
                is_item = true;
                break;
            }
            "fn" | "struct" | "enum" | "union" | "impl" | "trait" | "mod" | "macro_rules" => {
                is_item = true;
                break;
            }
            "crate" => {
                ends_with_braces = false;
                is_item = true;
                break;
            }
            "{" => {
                is_item = true;
                break;
            }
            _ if token.kind == TokenKind::Literal => {}
            _ => break,
        }
    }
    // `name! { .. }` is an item too.
    let is_path = |token: &&Token<'_>| token.kind == TokenKind::Ident || token.is("::");
    let path = tokens[at..].iter().take_while(is_path).count();
    let is_call = !is_item && path > 0 && tokens.get(at + path).is_some_and(|token| token.is("!"));
    if !is_item && !is_call {
        return None;
    }
    while at < tokens.len() {
        let token = &tokens[at];
        at = after(tokens, at);
        if token.is(";") || ends_with_braces && token.is("{") {
            return Some(at);
        }
    }
    None
}

/// Whether tokens have to be put in delimiters to stay together.
fn needs_grouping(tokens: &[Token<'_>]) -> bool {
    let mut at = 0;
    while tokens.len() > 1 && at < tokens.len() {
        let token = &tokens[at];
        let is_loose = match token.kind {
            TokenKind::Punctuation => !matches!(token.text, "::" | "." | "?"),
            TokenKind::Ident => matches!(token.text, "as" | "move" | "return" | "break"),
            _ => false,
        };
        if is_loose {
            return true;
        }
        at = after(tokens, at);
    }
    false
}

/// Variables that can be used in a part of a macro body.
struct Scope<'s, 't, 'a> {
    own: Vec<&'s Bindings<'t, 'a>>,
    outer: Option<&'s Scope<'s, 't, 'a>>,
}

impl<'s, 't, 'a> Scope<'s, 't, 'a> {
    /// How many variables there are.
    fn len(&self) -> usize {
        let own = self.own.iter().map(|bindings| bindings.len());
        own.sum::<usize>() + self.outer.map_or(0, Self::len)
    }

    fn get(&self, name: &str) -> Option<&'s Binding<'t, 'a>> {
        let mut scope = Some(self);
        while let Some(at) = scope {
            let mut bindings = at.own.iter().flat_map(|bindings| bindings.iter());
            if let Some((_, bound)) = bindings.find(|(other, _)| *other == name) {
                return Some(bound);
            }
            scope = at.outer;
        }
        None
    }

    /// The rounds of a repetition, which are those of the repeated variables that it uses.
    fn rounds(&self, body: &[Token<'a>]) -> Option<Vec<&'s Rc<[Bindings<'t, 'a>]>>> {
        let mut found = Vec::<&Rc<[Bindings<'t, 'a>]>>::new();
        for pair in body.windows(2) {
            if pair[0].is("$")
                && let Some(Binding::Repeated(rounds)) = self.get(pair[1].text)
                && !found.iter().any(|other| Rc::ptr_eq(other, rounds))
            {
                found.push(rounds);
            }
        }
        let count = found.first()?.len();
        found
            .iter()
            .all(|rounds| rounds.len() == count)
            .then_some(found)
    }
}

fn transcribe<'t, 'a>(
    body: &[Token<'a>],
    scope: &Scope<'_, 't, 'a>,
    macro_crate: &'a str,
    out: &mut Vec<Token<'a>>,
    fuel: &mut Fuel,
) -> Option<()> {
    let mut at = 0;
    while at < body.len() {
        fuel.burn(1)?;
        if out.len() > MAX_TOKENS {
            return None;
        }
        let token = body[at];
        let next = body.get(at + 1);
        if token.is("$")
            && let Some(next) = next
        {
            if next.is("crate") {
                out.push(Token {
                    text: macro_crate,
                    span: Span::NONE,
                    ..*next
                });
                at += 2;
                continue;
            }
            if next.is("(")
                && let Some((separator, _, end)) = repetition(body, at + 1)
            {
                let inner = inside(&body[at + 1..]);
                fuel.burn(inner.len())?;
                let rounds = scope.rounds(inner)?;
                for number in 0..rounds[0].len() {
                    if let Some(separator) = separator
                        && number > 0
                    {
                        out.push(without_place(separator));
                    }
                    let round = Scope {
                        own: rounds.iter().map(|rounds| &rounds[number]).collect(),
                        outer: Some(scope),
                    };
                    transcribe(inner, &round, macro_crate, out, fuel)?;
                }
                at = end;
                continue;
            }
            // This is much faster than other steps.
            fuel.burn(scope.len() / 16)?;
            if let Some(bound) = scope.get(next.text) {
                let Binding::Tokens(fragment, tokens) = bound else {
                    return None;
                };
                let is_qualifier = body.get(at + 2).is_some_and(|token| token.is("::"));
                match *fragment {
                    "expr" | "expr_2021" if needs_grouping(tokens) => {
                        out.push(Token::made("(", TokenKind::Open));
                        out.extend(*tokens);
                        out.push(Token::made(")", TokenKind::Close));
                    }
                    "ty" if is_qualifier && tokens.len() > 1 => {
                        out.push(Token::made("<", TokenKind::Punctuation));
                        out.extend(*tokens);
                        out.push(Token::made(">", TokenKind::Punctuation));
                    }
                    _ => out.extend(*tokens),
                }
                // What follows is another token, even after the `>` of `Vec<u8>` in `<Vec<u8>>`.
                if let Some(last) = out.last_mut() {
                    last.is_joint = false;
                }
                at += 2;
                continue;
            }
        }
        out.push(without_place(token));
        at += 1;
    }
    Some(())
}

/// Names in the definition of a macro are not names of the call.
fn without_place(token: Token<'_>) -> Token<'_> {
    Token {
        span: Span::NONE,
        ..token
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn expanded(rules: &str, call: &str) -> String {
        let origin = Origin::Offset(0);
        let rules = tokenize(rules, &origin);
        let call = tokenize(call, &origin);
        match expand(&rules, &call, "$crate", &Work::new(MAX_FUEL)) {
            Some(tokens) => {
                let texts = tokens.iter().map(|token| token.text);
                texts.collect::<Vec<_>>().join(" ")
            }
            None => "no rule".to_owned(),
        }
    }

    #[test]
    fn tokens_are_split_like_the_reference_says() {
        let text = "a.0..=b'x' 1.5e-3 1..2 1.max r#type 'a: 'b' \"\\\"q\" br#\"\"x\"# /* a /* b */ */ x<<=y // end";
        let tokens = tokenize(text, &Origin::Offset(10));
        let texts = tokens.iter().map(|token| token.text).collect::<Vec<_>>();
        assert_eq!(
            texts,
            [
                "a",
                ".",
                "0",
                "..=",
                "b'x'",
                "1.5e-3",
                "1",
                "..",
                "2",
                "1",
                ".",
                "max",
                "r#type",
                "'a",
                ":",
                "'b'",
                "\"\\\"q\"",
                "br#\"\"x\"#",
                "x",
                "<<=",
                "y"
            ]
        );
        assert_eq!(tokens[0].span, Span { start: 10, end: 11 });
    }

    #[test]
    fn rules_expand() {
        for (rules, call, expected) in [
            (
                "($a:expr, $b:expr) => { $a + $b }",
                "x * 2, f(1, 2)",
                "( x * 2 ) + f ( 1 , 2 )",
            ),
            (
                "($($x:ident),* $(,)?) => { [$($x()),*] }",
                "a, b,",
                "[ a ( ) , b ( ) ]",
            ),
            (
                "($($k:expr => $v:expr),+) => { $(m.insert($k, $v);)+ }",
                "1 => a::<B, C>(), 2 => |x, y| x",
                "m . insert ( 1 , ( a :: < B , C > ( ) ) ) ; m . insert ( 2 , ( | x , y | x ) ) ;",
            ),
            ("(a) => { 1 }; ($t:tt) => { 2 };", "(b c)", "2"),
            (
                "($($i:item)*) => { $(#[cfg(x)] $i)* }",
                "pub(crate) fn f() -> u8 { 1 } const A: [u8; 2] = { [1, 2] }; use a::{b, c};",
                "# [ cfg ( x ) ] pub ( crate ) fn f ( ) -> u8 { 1 } # [ cfg ( x ) ] const A : [ u8 ; 2 ] = { [ 1 , 2 ] } ; # [ cfg ( x ) ] use a :: { b , c } ;",
            ),
            (
                "($t:ty, $v:vis $n:ident) => { $v fn $n() { <$t>::new(); $t::new(); $crate::go() } }",
                "Vec<Option<u8>>, pub name",
                "pub fn name ( ) { < Vec < Option < u8 > > > :: new ( ) ; < Vec < Option < u8 > > > :: new ( ) ; $crate :: go ( ) }",
            ),
            (
                "($($n:ident: [$($t:ty),*]);*) => { $($n<$($t),*>;)* }",
                "a: [u8, &'a str]; b: []",
                "a < u8 , & 'a str > ; b < > ;",
            ),
            (
                "($($t:ty),*) => { $($t;)* }",
                "fn(&u8) -> <A as B>::C, dyn D + 'static",
                "fn ( & u8 ) -> < A as B > :: C ; dyn D + 'static ;",
            ),
            ("($n:ident) => { 1 }", "a b", "no rule"),
            ("($t:ty) => { 1 }; ($e:expr) => { 2 }", "3", "2"),
            ("($t:ty) => { 1 }; ($e:expr) => { 2 }", "true", "2"),
            (
                "($t:ty) => { 1 }; ($e:expr) => { 2 }",
                "extern \"C\" fn()",
                "1",
            ),
            (
                "($a:tt $b:tt) => { 2 }; ($a:tt $b:tt $c:tt) => { 3 }",
                "a >> b",
                "3",
            ),
            (
                "($a:tt $b:tt) => { 2 }; ($a:tt $b:tt $c:tt) => { 3 }",
                ">>= >=",
                "2",
            ),
            (
                "($a:tt) => { 1 }; ($($a:tt)*) => { $($a)* }",
                ">>>",
                "> > >",
            ),
        ] {
            assert_eq!(expanded(rules, call), expected, "{rules} for {call}");
        }
    }

    #[test]
    fn arguments_keep_their_place_and_the_body_has_none() {
        let rules = tokenize("($f:ident) => { helper($f) }", &Origin::Offset(0));
        let call = tokenize("name", &Origin::Offset(100));
        let tokens = expand(&rules, &call, "", &Work::new(MAX_FUEL));
        let tokens = tokens.expect("the rule should match");
        let snippet = write_tokens(&tokens, "fn f() { ", "}");
        let at = |name| {
            let start = snippet.text.find(name).expect("the name should be there") as u32;
            let end = start + 4;
            snippet.origin.span(Span { start, end })
        };
        assert_eq!(
            at("name"),
            Span {
                start: 100,
                end: 104
            }
        );
        assert!(at("helper").is_none());
    }
}
