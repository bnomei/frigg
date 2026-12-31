//! Source-mapped tokenization and bounded `macro_rules!` expansion.
//! The matcher follows “Macros By Example” in the Rust Reference but approximates
//! fragment boundaries from tokens and delimiters rather than parsing each fragment.

use std::rc::Rc;

use smallvec::SmallVec;

use crate::ast::Span;
use crate::work::Work;

/// Maps parsed token offsets back to source spans.
#[derive(Debug, Clone)]
pub(crate) enum Origin {
    /// Signed byte adjustment; negative for a synthetic prefix.
    Offset(i64),
    /// Original spans sorted by token start in the expansion.
    Tokens(Box<[(u32, Span)]>),
}

impl Origin {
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

/// Reparseable macro text with source provenance.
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
    /// `Span::NONE` for synthetic tokens.
    pub span: Span,
    /// Token distance from an opening delimiter to its close.
    pub length: u32,
    /// Preserve joint punctuation: `>>` may also close two generic argument lists.
    pub is_joint: bool,
}

impl Token<'_> {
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

/// Discard comments and whitespace, retaining group boundaries and joint punctuation.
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
            // Keep the `=` in `>=` separate from following punctuation.
            '=' if tokens.last().is_some_and(|last| last.is_joint) => {
                at += 1;
                TokenKind::Punctuation
            }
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
    // Treat unmatched groups as extending to end of input.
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
    // Distinguish decimals from ranges and method calls: `1.0`, `1..2`, `1.max(2)`.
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

/// Reconstruct parseable text with a token-to-source map, excluding synthetic wrappers.
pub(crate) fn write_tokens(tokens: &[Token<'_>], prefix: &str, suffix: &str) -> Snippet {
    let mut text = String::from(prefix);
    let mut places = Vec::new();
    for token in tokens {
        if token.kind != TokenKind::Punctuation && !token.span.is_none() {
            places.push((text.len() as u32, token.span));
        }
        text.push_str(token.text);
        // Preserve grammar tokens `$name` and `macro_rules!` across reconstruction.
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

/// Split only at top-level separators.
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

/// Index of the first match outside delimited groups.
pub(crate) fn position(tokens: &[Token<'_>], wanted: &str) -> Option<usize> {
    let at = until(tokens, |token| token.is(wanted));
    (at < tokens.len()).then_some(at)
}

/// Byte ranges of implicit format captures, including dynamic width and precision.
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
                    let Some((offset, head)) = before.last() else {
                        continue;
                    };
                    let mut first = name_end + offset;
                    if head == '0' && literal[first + 1..dollar].starts_with(is_ident_start) {
                        // Only `[[fill]align][sign][#]0` can prefix a width name.
                        // A precision or a numeric count never loses a leading digit.
                        let flags = &literal[name_end + 1..first];
                        let flags = flags.strip_suffix('#').unwrap_or(flags);
                        let flags = flags.strip_suffix(['+', '-']).unwrap_or(flags);
                        let aligned = flags
                            .strip_suffix(['<', '^', '>'])
                            .is_some_and(|fill| fill.chars().nth(1).is_none());
                        if flags.is_empty() || aligned {
                            first += 1;
                        }
                    }
                    add(first, dollar);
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
        names: Vec<&'a str>,
        separator: Option<Token<'a>>,
        operator: &'a str,
    },
}

/// A captured fragment or the bindings from each round of a repetition.
#[derive(Debug, Clone)]
enum Binding<'t, 'a> {
    Tokens(&'a str, &'t [Token<'a>]),
    Repeated(Rc<[Bindings<'t, 'a>]>),
}

type Bindings<'t, 'a> = SmallVec<[(&'a str, Binding<'t, 'a>); 2]>;

impl<'t, 'a> Binding<'t, 'a> {
    /// Collect just this metavariable, even when several share a repetition.
    fn fragments(&self, name: &str, parts: &mut Vec<&'t [Token<'a>]>) {
        match self {
            Self::Tokens(_, tokens) => parts.push(tokens),
            Self::Repeated(rounds) => {
                for round in rounds.iter() {
                    if let Some((_, binding)) = round.iter().find(|(key, _)| *key == name) {
                        binding.fragments(name, parts);
                    }
                }
            }
        }
    }
}

/// Per-expansion limit shared by matching, lookahead and transcription.
struct Fuel {
    left: usize,
    depth: usize,
}

/// Work charged per token when reparsing an expansion.
pub(crate) const PARSE_COST: usize = 16;

const MAX_FUEL: usize = 1_000_000;
const MAX_TOKENS: usize = 200_000;
pub(crate) const MAX_NESTING: usize = 200;
/// Repetition lookahead can recurse independently of delimiter nesting.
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

/// The defining crate determines `$crate` and fragment edition rules.
#[derive(Clone, Copy)]
pub(crate) struct MacroCrate<'a> {
    pub name: &'a str,
    pub edition: u16,
    pub is_rattle: bool,
}

pub(crate) enum Expansion<'a> {
    Tokens(Vec<Token<'a>>),
    /// Rattle's compiler consumes the matched template and arguments directly.
    Format(Vec<&'a [Token<'a>]>),
}

/// Expand the first matching rule. Both input slices exclude their outer delimiters.
/// Charge matching and reparsing to `work`.
pub(crate) fn expand<'a>(
    rules: &[Token<'a>],
    arguments: &'a [Token<'a>],
    macro_crate: MacroCrate<'a>,
    work: &Work,
) -> Option<Expansion<'a>> {
    // Four matching fuel units cost one shared work step.
    let limit = MAX_FUEL.min(work.left().saturating_mul(4));
    let mut fuel = Fuel {
        left: limit,
        depth: 0,
    };
    let expanded = expand_within(rules, arguments, macro_crate, &mut fuel);
    let parsed = match &expanded {
        Some(Expansion::Tokens(tokens)) => tokens.len() * PARSE_COST,
        // Format arguments are charged separately when parsed as expressions.
        _ => 0,
    };
    work.spend((limit - fuel.left) / 4 + parsed);
    expanded
}

fn expand_within<'a>(
    rules: &[Token<'a>],
    arguments: &'a [Token<'a>],
    macro_crate: MacroCrate<'a>,
    fuel: &mut Fuel,
) -> Option<Expansion<'a>> {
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
        let matchers = read_matchers(inside(&rules[at..pattern_end]), macro_crate.edition, fuel)?;
        let mut bindings = Bindings::default();
        let matched = match_all(&matchers, arguments, &mut bindings, fuel);
        if matched == Some(arguments.len()) {
            let body = inside(&rules[body_start..body_end]);
            // Only a directive in the selected rule counts, never substituted call tokens.
            if macro_crate.is_rattle
                && let [builtin, hash, operation, ..] = body
                && builtin.is("builtin")
                && hash.is("#")
                && matches!(
                    operation.text,
                    "format_args"
                        | "format_args_nl"
                        | "format_value"
                        | "print"
                        | "print_nl"
                        | "check_format"
                )
            {
                let mut parts = Vec::new();
                let (name, template) = bindings.first()?;
                template.fragments(name, &mut parts);
                if parts.len() != 1 {
                    return None;
                }
                if let Some((name, values)) = bindings.get(1) {
                    values.fragments(name, &mut parts);
                }
                return Some(Expansion::Format(parts));
            }
            let mut out = Vec::new();
            let scope = Scope {
                own: vec![&bindings],
                outer: None,
            };
            transcribe(body, &scope, macro_crate.name, &mut out, fuel)?;
            return Some(Expansion::Tokens(with_lengths(out)));
        }
        // Exhaustion is not a mismatch: trying later rules could select a wrong expansion.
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

/// Substitution invalidates the original delimiter distances.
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

/// Parse `$( ... ) separator? operator` from the opening delimiter through the operator.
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

fn read_matchers<'a>(
    tokens: &[Token<'a>],
    edition: u16,
    fuel: &mut Fuel,
) -> Option<Vec<Matcher<'a>>> {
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
                let body = read_matchers(inside(&tokens[at + 1..]), edition, fuel)?;
                let names = names_in(&body);
                fuel.burn(names.len())?;
                matchers.push(Matcher::Repeat {
                    names,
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
                let fragment = match fragment.text {
                    "expr" if edition < 2024 => "expr_2021",
                    "pat" if edition < 2021 => "pat_param",
                    fragment => fragment,
                };
                matchers.push(Matcher::Fragment(next.text, fragment));
                at += 4;
                continue;
            }
        }
        if token.kind == TokenKind::Open {
            let body = read_matchers(inside(&tokens[at..]), edition, fuel)?;
            matchers.push(Matcher::Group(token, body));
        } else {
            matchers.push(Matcher::Token(token));
        }
        at = after(tokens, at);
    }
    Some(matchers)
}

/// Match a prefix, returning the consumed token count. Lookahead shares the depth limit.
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
                // A standalone `>` cannot match the start of `>>`.
                let token = tokens.get(at)?;
                if (token.text, token.is_joint) != (expected.text, expected.is_joint) {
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
                let length = fragment_length(fragment, &tokens[at..], fuel)?;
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
                    // Reserve a required following literal for the rest of the matcher.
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

/// `vis` can match an empty prefix.
fn visibility_length(tokens: &[Token<'_>]) -> usize {
    match tokens {
        [first, open, ..]
            if first.is("pub") && open.is("(") && is_restriction(inside(&tokens[1..])) =>
        {
            after(tokens, 1)
        }
        [first, ..] if first.is("pub") => 1,
        _ => 0,
    }
}

fn fragment_length(fragment: &str, tokens: &[Token<'_>], fuel: &mut Fuel) -> Option<usize> {
    if fragment == "vis" {
        return Some(visibility_length(tokens));
    }
    let is_ident = |token: &Token<'_>| token.kind == TokenKind::Ident && token.text != "_";
    let first = tokens.first()?;
    let length = match fragment {
        "ident" => usize::from(is_ident(first)),
        "lifetime" => usize::from(first.kind == TokenKind::Lifetime),
        "tt" if first.is_joint => {
            // A `tt` fragment consumes joint `>>`, `>=` and `>>=` as single operators.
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
            if is_literal(tokens.get(sign)?) {
                sign + 1
            } else {
                0
            }
        }
        "ty" => type_length(tokens, true, fuel)?,
        "path" => {
            let path = path_length(tokens, PathStyle::Type, fuel);
            // Function traits may continue past the path: `Fn(u8) -> u8`.
            match tokens.get(path) {
                Some(arrow) if path > 0 && arrow.is("->") && tokens[path - 1].is(")") => {
                    path + 1 + type_length(&tokens[path + 1..], false, fuel)?
                }
                _ => path,
            }
        }
        "expr" => expression_length(tokens, ExpressionStyle::Any, fuel)?,
        "expr_2021" => expression_length(tokens, ExpressionStyle::Before2024, fuel)?,
        "stmt" => statement_length(tokens, fuel)?,
        "pat" => pattern_length(tokens, true, fuel)?,
        "pat_param" => pattern_length(tokens, false, fuel)?,
        // `unsafe(no_mangle)`.
        "meta" if first.is("unsafe") && tokens.get(1).is_some_and(|open| open.is("(")) => {
            after(tokens, 1)
        }
        "meta" => match path_length(tokens, PathStyle::Plain, fuel) {
            0 => 0,
            path => match tokens.get(path) {
                Some(next) if next.kind == TokenKind::Open => after(tokens, path),
                Some(next) if next.is("=") => {
                    path + 1 + expression_length(&tokens[path + 1..], ExpressionStyle::Any, fuel)?
                }
                _ => path,
            },
        },
        "item" => {
            let start = attributes_length(tokens, fuel)?;
            start + item_length(&tokens[start..], fuel)?
        }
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

/// Skip balanced generic arguments starting at `<`.
fn after_angles(tokens: &[Token<'_>], mut at: usize, fuel: &mut Fuel) -> usize {
    let mut depth = 0i32;
    while at < tokens.len() {
        // The caller checks fuel after this scan.
        let _ = fuel.burn(1);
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

#[derive(Clone, Copy, PartialEq)]
enum PathStyle {
    /// Attribute paths have no generic arguments.
    Plain,
    /// `Vec<u8>` and `Fn(u8)`.
    Type,
    /// Require `::<...>` because bare `<` can start a comparison.
    Value,
}

fn path_length(tokens: &[Token<'_>], style: PathStyle, fuel: &mut Fuel) -> usize {
    let is = |at: usize, text: &str| tokens.get(at).is_some_and(|token| token.is(text));
    let is_name = |at: usize| tokens.get(at).is_some_and(is_path_name);
    let mut at = usize::from(is(0, "::"));
    if !is_name(at) {
        return 0;
    }
    loop {
        at += 1;
        let has_colons = is(at, "::");
        let arguments = at + usize::from(has_colons);
        if style == PathStyle::Type && is(arguments, "(") {
            at = after(tokens, arguments);
        } else if (is(arguments, "<") || is(arguments, "<<"))
            && (style == PathStyle::Type || style == PathStyle::Value && has_colons)
        {
            at = after_angles(tokens, arguments, fuel);
        }
        if !is(at, "::") || !is_name(at + 1) {
            return at;
        }
        at += 1;
    }
}

fn is_path_name(token: &Token<'_>) -> bool {
    token.kind == TokenKind::Ident && token.text != "_" && !is_keyword(token.text)
}

/// Includes the associated path in `<A as B>::C` if present.
fn qualified_length(tokens: &[Token<'_>], style: PathStyle, fuel: &mut Fuel) -> usize {
    let end = after_angles(tokens, 0, fuel);
    end + path_length(&tokens[end..], style, fuel)
}

/// Disable bounds where `+` belongs to the enclosing expression.
fn type_length(tokens: &[Token<'_>], has_bounds: bool, fuel: &mut Fuel) -> Option<usize> {
    let (mut at, mut end) = (0, 0);
    while let Some((length, has_result)) = type_part(&tokens[at..], fuel) {
        end = at + length;
        match tokens.get(end) {
            Some(next) if has_result && next.is("->") || has_bounds && next.is("+") => at = end + 1,
            _ => break,
        }
    }
    Some(end)
}

/// Return the part length and whether a result type may follow.
fn type_part(tokens: &[Token<'_>], fuel: &mut Fuel) -> Option<(usize, bool)> {
    let mut at = 0;
    while let Some(token) = tokens.get(at) {
        fuel.burn(1)?;
        let next = tokens.get(at + 1);
        match token.text {
            "&" | "&&" | "*" | "dyn" | "impl" | "unsafe" | "extern" | "?" => at += 1,
            "~" if next.is_some_and(|next| next.is("const")) => at += 1,
            "mut" | "const" if at > 0 => at += 1,
            "for" => {
                let end = after_angles(tokens, at + 1, fuel);
                fuel.burn(end - at)?;
                at = end;
            }
            "!" | "_" => return Some((at + 1, false)),
            "fn" => {
                let has_arguments = next.is_some_and(|next| next.is("("));
                let end = if has_arguments {
                    after(tokens, at + 1)
                } else {
                    at + 1
                };
                return Some((end, has_arguments));
            }
            "(" | "[" => return Some((after(tokens, at), false)),
            "<" | "<<" => {
                return Some((
                    at + qualified_length(&tokens[at..], PathStyle::Type, fuel),
                    false,
                ));
            }
            // `impl A + use<'a>`.
            "use" if next.is_some_and(|next| next.is("<")) => {
                return Some((after_angles(tokens, at + 1, fuel), false));
            }
            "try" => return None,
            // Lifetime prefixes and bounds, e.g. `&'a u8` and `A + 'a`.
            _ if token.kind == TokenKind::Lifetime => {
                at += 1;
                if at == 1 {
                    return Some((at, false));
                }
            }
            _ if token.kind == TokenKind::Literal && at > 0 && tokens[at - 1].is("extern") => {
                at += 1;
            }
            _ => {
                let path = path_length(&tokens[at..], PathStyle::Type, fuel);
                if path == 0 {
                    return None;
                }
                at += path;
                let is_open = |token: &Token<'_>| token.kind == TokenKind::Open;
                if tokens.get(at).is_some_and(|token| token.is("!"))
                    && tokens.get(at + 1).is_some_and(is_open)
                {
                    return Some((after(tokens, at + 1), false));
                }
                return Some((at, tokens[at - 1].is(")")));
            }
        }
    }
    (at > 0).then_some((at, false))
}

/// Only `pat` in Rust 2021 and later accepts top-level alternatives.
fn pattern_length(tokens: &[Token<'_>], has_alternatives: bool, fuel: &mut Fuel) -> Option<usize> {
    let starts_with_or = has_alternatives && tokens.first().is_some_and(|first| first.is("|"));
    let (mut at, mut end) = (usize::from(starts_with_or), 0);
    while let Some(length) = pattern_part(&tokens[at..], fuel) {
        end = at + length;
        match tokens.get(end) {
            Some(next) if next.is("@") || has_alternatives && next.is("|") => at = end + 1,
            _ => break,
        }
    }
    Some(end)
}

/// Stop before binding (`@`) or alternative (`|`) operators.
fn pattern_part(tokens: &[Token<'_>], fuel: &mut Fuel) -> Option<usize> {
    let is_prefix = |token: &&Token<'_>| matches!(token.text, "&" | "&&" | "ref" | "mut");
    let mut at = tokens.iter().take_while(is_prefix).count();
    fuel.burn(at)?;
    let first = tokens.get(at)?;
    if first.is("(") || first.is("[") {
        return Some(after(tokens, at));
    }
    if first.is("_") {
        return Some(at + 1);
    }
    let is_range = |token: &Token<'_>| matches!(token.text, ".." | "..=" | "...");
    let bound = range_bound_length(&tokens[at..], fuel);
    at += bound;
    match tokens.get(at) {
        Some(range) if is_range(range) => {
            return Some(at + 1 + range_bound_length(&tokens[at + 1..], fuel));
        }
        _ if bound == 0 => return None,
        _ => {}
    }
    let is_path = first.is("::") || first.is("<") || is_path_name(first);
    let is_open = |at: usize| {
        tokens
            .get(at)
            .is_some_and(|token| token.kind == TokenKind::Open)
    };
    match tokens.get(at) {
        Some(next) if is_path && (next.is("(") || next.is("{")) => at = after(tokens, at),
        Some(next) if is_path && next.is("!") && is_open(at + 1) => at = after(tokens, at + 1),
        _ => {}
    }
    Some(at)
}

fn range_bound_length(tokens: &[Token<'_>], fuel: &mut Fuel) -> usize {
    let sign = usize::from(tokens.first().is_some_and(|first| first.is("-")));
    match tokens.get(sign) {
        Some(literal) if is_literal(literal) => sign + 1,
        Some(open) if sign == 0 && (open.is("<") || open.is("<<")) => {
            qualified_length(tokens, PathStyle::Value, fuel)
        }
        _ if sign == 0 => path_length(tokens, PathStyle::Value, fuel),
        _ => 0,
    }
}

fn is_literal(token: &Token<'_>) -> bool {
    token.kind == TokenKind::Literal || matches!(token.text, "true" | "false")
}

pub(crate) fn is_keyword(name: &str) -> bool {
    matches!(
        name,
        "as" | "async"
            | "await"
            | "break"
            | "const"
            | "continue"
            | "dyn"
            | "else"
            | "enum"
            | "extern"
            | "false"
            | "fn"
            | "for"
            | "if"
            | "impl"
            | "in"
            | "let"
            | "loop"
            | "match"
            | "mod"
            | "move"
            | "mut"
            | "pub"
            | "ref"
            | "return"
            | "static"
            | "struct"
            | "trait"
            | "true"
            | "type"
            | "unsafe"
            | "use"
            | "where"
            | "while"
    )
}

/// Fragment context controls acceptable starts and statement boundaries.
#[derive(Clone, Copy, PartialEq)]
enum ExpressionStyle {
    Any,
    /// Exclude top-level `_` and `const { ... }` expressions.
    Before2024,
    /// A leading block-like expression can end the statement unless `.` or `?` follows.
    Statement,
}

fn expression_length(
    tokens: &[Token<'_>],
    style: ExpressionStyle,
    fuel: &mut Fuel,
) -> Option<usize> {
    let is_2024 = style != ExpressionStyle::Before2024;
    let is = |at: usize, text: &str| tokens.get(at).is_some_and(|token| token.is(text));
    let is_open = |at: usize| {
        tokens
            .get(at)
            .is_some_and(|token| token.kind == TokenKind::Open)
    };
    let mut at = 0;
    // Last complete expression boundary before speculative operators.
    let mut end = 0;
    let mut needs_operand = true;
    // Pending control-flow bodies; their braces do not start struct literals.
    let mut waiting = 0;
    // A standalone braced expression can terminate a statement without `;`.
    let mut ends_with_braces = style == ExpressionStyle::Statement
        && match tokens.first()?.text {
            "{" | "if" | "while" | "match" | "loop" => true,
            "unsafe" | "const" => is(1, "{"),
            "for" => !is(1, "<"),
            _ => tokens[0].kind == TokenKind::Lifetime && is(1, ":"),
        };
    while let Some(token) = tokens.get(at) {
        fuel.burn(1)?;
        if !needs_operand {
            if ends_with_braces && waiting == 0 {
                match token.text {
                    "else" => {}
                    "." | "?" => ends_with_braces = false,
                    _ => break,
                }
            }
            match token.text {
                _ if token.kind == TokenKind::Literal => break,
                "." => at += 2,
                "?" => at += 1,
                "(" | "[" => at = after(tokens, at),
                "{" if waiting > 0 => {
                    waiting -= 1;
                    at = after(tokens, at);
                }
                "::" if is(at + 1, "<") || is(at + 1, "<<") => {
                    at = after_angles(tokens, at + 1, fuel)
                }
                "as" => match type_length(&tokens[at + 1..], false, fuel)? {
                    0 => break,
                    length => at += 1 + length,
                },
                ".." | "..=" | "..." => {
                    at += 1;
                    needs_operand = true;
                }
                "else" | "+" | "-" | "*" | "/" | "%" | "^" | "&" | "|" | "&&" | "||" | "<<"
                | "==" | "!=" | "<" | "<=" | "=" | "+=" | "-=" | "*=" | "/=" | "%=" | "^="
                | "&=" | "|=" | "<<=" => {
                    at += 1;
                    needs_operand = true;
                    continue;
                }
                // Reassemble joint `>` punctuation in operator position.
                ">" => {
                    while tokens.get(at).is_some_and(|token| token.is_joint) {
                        at += 1;
                    }
                    at += 1;
                    needs_operand = true;
                    continue;
                }
                _ => break,
            }
            end = at;
            continue;
        }
        needs_operand = false;
        match token.text {
            _ if is_literal(token) => at += 1,
            "!" | "-" | "*" | "&" | "&&" => {
                at += 1;
                // `&mut x` and `&raw const x`.
                if is(at, "raw") && (is(at + 1, "const") || is(at + 1, "mut")) {
                    at += 2;
                } else if is(at, "mut") {
                    at += 1;
                }
                needs_operand = true;
                continue;
            }
            // These tokens can terminate an expression without a following operand.
            ".." | "..=" | "..." | "return" | "break" | "continue" | "yield" => {
                at += 1;
                needs_operand = true;
            }
            _ if token.kind == TokenKind::Lifetime => {
                at += 1;
                needs_operand = true;
                if is(at, ":") {
                    at += 1;
                    continue;
                }
            }
            "|" | "||" => {
                at += 1;
                if token.is("|") {
                    let parameters = until(&tokens[at..], |token| token.is("|"));
                    fuel.burn(parameters)?;
                    at += parameters + 1;
                }
                if is(at, "->") {
                    at += 1 + type_length(&tokens[at + 1..], false, fuel)?;
                }
                needs_operand = true;
                continue;
            }
            "#" if is_open(at + 1) => {
                at = after(tokens, at + 1);
                needs_operand = true;
                continue;
            }
            "if" | "while" | "match" | "loop" | "unsafe" | "async" | "move" | "static" => {
                waiting += usize::from(matches!(token.text, "if" | "while" | "match"));
                at += 1;
                needs_operand = true;
                continue;
            }
            "const" if at > 0 || is_2024 => {
                at += 1;
                needs_operand = true;
                continue;
            }
            "for" if is(at + 1, "<") => {
                let end = after_angles(tokens, at + 1, fuel);
                fuel.burn(end - at)?;
                at = end;
                needs_operand = true;
                continue;
            }
            "for" => {
                at += 1 + pattern_length(&tokens[at + 1..], true, fuel)?;
                if !is(at, "in") {
                    break;
                }
                waiting += 1;
                at += 1;
                needs_operand = true;
                continue;
            }
            "let" if at > 0 => {
                at += 1 + pattern_length(&tokens[at + 1..], true, fuel)?;
                if !is(at, "=") {
                    break;
                }
                at += 1;
                needs_operand = true;
                continue;
            }
            "_" if at > 0 || is_2024 => at += 1,
            "(" | "[" | "{" => at = after(tokens, at),
            "<" | "<<" => at += qualified_length(&tokens[at..], PathStyle::Value, fuel),
            _ => {
                let path = path_length(&tokens[at..], PathStyle::Value, fuel);
                if path == 0 {
                    break;
                }
                let is_first = at == 0;
                at += path;
                if is(at, "!") && is_open(at + 1) {
                    ends_with_braces |=
                        is_first && style == ExpressionStyle::Statement && is(at + 1, "{");
                    at = after(tokens, at + 1);
                } else if is(at, "{") && waiting == 0 {
                    at = after(tokens, at);
                }
            }
        }
        end = at;
    }
    Some(end.min(tokens.len()))
}

fn attributes_length(tokens: &[Token<'_>], fuel: &mut Fuel) -> Option<usize> {
    let mut at = 0;
    while tokens.get(at)?.is("#") {
        fuel.burn(1)?;
        tokens.get(at + 1)?;
        at = after(tokens, at + 1);
    }
    Some(at)
}

/// A `stmt` fragment excludes the trailing `;` of a `let` or expression statement.
fn statement_length(tokens: &[Token<'_>], fuel: &mut Fuel) -> Option<usize> {
    let start = attributes_length(tokens, fuel)?;
    let tokens = &tokens[start..];
    let is = |at: usize, text: &str| tokens.get(at).is_some_and(|token| token.is(text));
    if is(0, ";") {
        return Some(start + 1);
    }
    if is(0, "let") {
        let mut at = 1 + pattern_length(&tokens[1..], true, fuel)?;
        if is(at, ":") {
            at += 1 + type_length(&tokens[at + 1..], true, fuel)?;
        }
        if is(at, "=") {
            at += 1 + expression_length(&tokens[at + 1..], ExpressionStyle::Any, fuel)?;
        }
        return Some(start + at);
    }
    // Contextual `default` and `safe` may be expression identifiers here.
    let item = match is(0, "default") || is(0, "safe") {
        true => None,
        false => declaration_length(tokens, fuel),
    };
    let length = match item {
        Some(item) => item,
        None => expression_length(tokens, ExpressionStyle::Statement, fuel)?,
    };
    Some(start + length)
}

fn item_length(tokens: &[Token<'_>], fuel: &mut Fuel) -> Option<usize> {
    if let Some(length) = declaration_length(tokens, fuel) {
        return Some(length);
    }
    // `name! { .. }` and `name!(..);`.
    let path = path_length(tokens, PathStyle::Plain, fuel);
    fuel.burn(path)?;
    let open = tokens.get(path + 1)?;
    if path == 0 || !tokens[path].is("!") || open.kind != TokenKind::Open {
        return None;
    }
    let end = after(tokens, path + 1);
    match open.is("{") {
        true => Some(end),
        false => tokens.get(end)?.is(";").then_some(end + 1),
    }
}

fn declaration_length(tokens: &[Token<'_>], fuel: &mut Fuel) -> Option<usize> {
    let mut at = visibility_length(tokens);
    let is = |at: usize, text: &str| tokens.get(at).is_some_and(|token| token.is(text));
    let is_name = |at: usize| tokens.get(at).is_some_and(|token| is_path_name(token));
    // `const unsafe extern "C" fn`.
    let is_qualifier = |token: &Token<'_>| match token.text {
        "const" | "unsafe" | "async" | "extern" | "default" | "auto" | "safe" => true,
        _ => token.kind == TokenKind::Literal,
    };
    let qualifiers = tokens[at..].iter().take_while(|token| is_qualifier(token));
    let qualifiers = qualifiers.count();
    fuel.burn(qualifiers)?;
    at += qualifiers;
    let after_extern = tokens[..at]
        .iter()
        .rfind(|token| token.kind != TokenKind::Literal)
        .is_some_and(|last| last.is("extern"));
    let is_const = at > 0 && is(at - 1, "const");
    let ends_with_braces = match tokens.get(at)?.text {
        "fn" | "struct" | "enum" | "impl" | "trait" | "mod" => true,
        "union" | "macro" if is_name(at + 1) => true,
        "macro_rules" if is(at + 1, "!") && is_name(at + 2) => true,
        "{" if after_extern => true,
        "crate" if after_extern => false,
        "type" | "use" => false,
        // Exclude `static` closures.
        "static" if is_name(at + 1) || is(at + 1, "mut") => false,
        _ if is_const && (is_name(at) || is(at, "_") || is(at, "mut")) => false,
        _ => return None,
    };
    while at < tokens.len() {
        fuel.burn(1)?;
        let token = &tokens[at];
        at = match token.text {
            // Braces inside const arguments such as `Matrix<{ N }>` do not end the item.
            "<" if ends_with_braces => after_angles(tokens, at, fuel),
            _ => after(tokens, at),
        };
        if token.is(";") || ends_with_braces && token.is("{") {
            return Some(at);
        }
    }
    None
}

/// Parenthesize substituted expressions when token splicing could change precedence.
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

/// Captures visible at one repetition depth, including enclosing bindings.
struct Scope<'s, 't, 'a> {
    own: Vec<&'s Bindings<'t, 'a>>,
    outer: Option<&'s Scope<'s, 't, 'a>>,
}

impl<'s, 't, 'a> Scope<'s, 't, 'a> {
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

    /// Repeated variables in the same transcription must have identical iteration counts.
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
            // Binding lookup scans the scope linearly.
            fuel.burn(scope.len() / 16)?;
            if let Some(bound) = scope.get(next.text) {
                let Binding::Tokens(fragment, tokens) = bound else {
                    return None;
                };
                // Charge copied bytes as well as tokens to bound repeated long literals.
                fuel.burn(tokens.iter().map(|token| token.text.len() / 8).sum())?;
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
                // Never join punctuation across a substitution boundary, even adjacent `>`s.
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

/// Macro-definition tokens have no source location at the call site.
fn without_place(token: Token<'_>) -> Token<'_> {
    Token {
        span: Span::NONE,
        ..token
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn macro_crate(edition: u16) -> MacroCrate<'static> {
        MacroCrate {
            name: "$crate",
            edition,
            is_rattle: false,
        }
    }

    fn expanded(edition: u16, rules: &str, call: &str) -> String {
        let origin = Origin::Offset(0);
        let rules = tokenize(rules, &origin);
        let call = tokenize(call, &origin);
        match expand(&rules, &call, macro_crate(edition), &Work::new(MAX_FUEL)) {
            Some(Expansion::Tokens(tokens)) => {
                let texts = tokens.iter().map(|token| token.text);
                texts.collect::<Vec<_>>().join(" ")
            }
            Some(Expansion::Format(_)) => unreachable!(),
            None => "no rule".to_owned(),
        }
    }

    #[test]
    fn zero_padding_only_precedes_a_width_capture() {
        let literal = r##"r#"{n0:é^+#0width0$.p0$} {:0>0w$} {:x0$} {{:0escaped$}}"#"##;
        let names = captured_names(literal)
            .into_iter()
            .map(|(start, end)| &literal[start..end])
            .collect::<Vec<_>>();
        assert_eq!(names, ["n0", "width0", "p0", "w", "x0"]);
        let no_names =
            r#""\u{ab} {{:0w$}} {:08} {:0$} {:01$} {:.0p$} {:00w$} {:10w$} {:##0w$} {:bad>0w$}""#;
        assert!(captured_names(no_names).is_empty());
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
            // Rust transcribes the tokens even if they would be a Rattle directive.
            (
                "($s:expr) => { builtin # format_args }",
                "\"{x}\"",
                "builtin # format_args",
            ),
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
            assert_eq!(expanded(2021, rules, call), expected, "{rules} for {call}");
        }
    }

    /// Expected rule numbers come from `rustc 1.101`.
    #[test]
    fn a_call_takes_the_same_rule_as_in_rustc() {
        for (edition, pattern, call, rule) in [
            (2021, "$n:ident < $m:ident < $t:ty > >", "Foo<Bar<u8>>", 2),
            (2021, "$n:ident < $m:ident < $t:ty > >", "Foo<Bar<u8> >", 1),
            (2021, "$n:ident < $t:ty >", "Foo<Vec<u8>>", 1),
            (2021, "$n:ident < $t:ty > = $e:expr", "Foo<u8>= 1", 2),
            (2021, "$n:ident < $t:ty > = $e:expr", "Foo<u8> = 1", 1),
            (2021, "$e:expr", "x y", 2),
            (2021, "$e:expr", "x: u8", 2),
            (2021, "$e:expr", "x if y", 2),
            (2021, "$e:expr", "{ x } y", 2),
            (2021, "$e:expr", "x as u8 + 1", 1),
            (2021, "$e:expr", "&raw const x", 1),
            (2021, "$e:expr", "|x: u8| -> u8 { x }", 1),
            (2021, "$e:expr", "a >>= b", 1),
            (2021, "$e:expr", "x { a: 1 }.b", 1),
            (2021, "$e:expr", "a.b::<u8>().await?", 1),
            (
                2021,
                "$e:expr",
                "if let Some(x) | None = y { 1 } else { 2 }",
                1,
            ),
            (
                2021,
                "$e:expr",
                "if a { b } else if c { d } else { e }.f()",
                1,
            ),
            (2021, "$e:expr", "for (a, b) in c {}", 1),
            (2021, "$e:expr", "match a { _ => 1 } + 2", 1),
            (2021, "$e:expr", "return x + 1", 1),
            (2021, "$p:path", "&x", 2),
            (2021, "$p:path", "x!(y)", 2),
            (2021, "$p:path", "<A as B>::C", 2),
            (2021, "$p:path", "x<u8>", 1),
            (2021, "$p:path", "Fn(u8) -> u8", 1),
            (2021, "$t:ty", "mut x", 2),
            (2021, "$t:ty", "x -> y", 2),
            (2021, "$t:ty", "(a) (b)", 2),
            (2021, "$t:ty", "dyn A + 'a", 1),
            (2021, "$t:ty", "Fn(u8) -> fn() -> u8", 1),
            (2021, "$t:ty", "<A as B<u8>>::C<u8>", 1),
            (2021, "$m:meta", "x!(y)", 2),
            (2021, "$m:meta", "x<u8>", 2),
            (2021, "$m:meta", "a::b(c)", 1),
            (2021, "$m:meta", "x = \"y\"", 1),
            (2021, "$m:meta", "unsafe(no_mangle)", 1),
            (2021, "$($s:stmt;)*", "f(1); a!(); crate::f(2);", 1),
            (2021, "$($s:stmt;)*", "let x: A<u8> = 1; struct A;;", 1),
            (2021, "$($s:stmt)*", "if a {} struct A; f(1); a! {}", 1),
            (2021, "$s:stmt, $e:expr", "let x = 1, 2", 1),
            (2021, "$s:stmt, $e:expr", "let Some(x) = y else { z }, 2", 1),
            (2021, "$s:stmt", "f(1);", 2),
            (2021, "$s:stmt", "match a { _ => 1 }.b()", 1),
            (2021, "$s:stmt", "match a { _ => 1 } - 1", 2),
            (2021, "$s:stmt", "a! {} + 1", 2),
            (2021, "$s:stmt", "#[a] 'l: loop {}", 1),
            (2021, "$s:stmt", "default fn f() {}", 2),
            (2021, "$i:item", "default fn f() {}", 1),
            (2021, "$i:item", "a::b!();", 1),
            (2021, "$i:item", "impl A<{ 1 }> for B {}", 1),
            (2021, "$i:item", "struct A<const N: usize = { 1 }>;", 1),
            (2021, "$i:item", "unsafe extern \"C\" { fn f(); }", 1),
            (2021, "$i:item", "const _: () = { 1; };", 1),
            (2021, "$p:pat", "x.y", 2),
            (2021, "$p:pat", "x + y", 2),
            (2021, "$p:pat", "'a", 2),
            (2021, "$p:pat", "a | b", 1),
            (2021, "$p:pat", "x @ Some(_)", 1),
            (2021, "$p:pat", "ref mut x", 1),
            (2021, "$p:pat", "1..", 1),
            (2021, "$p:pat", "&A | &B", 1),
            (2021, "$p:pat_param", "a | b", 2),
            (2021, "$p:pat_param", "S { .. }", 1),
            (2018, "$p:pat", "a | b", 2),
            (2021, "$e:expr", "_", 2),
            (2024, "$e:expr", "_", 1),
            (2021, "$e:expr", "const { x }", 2),
            (2024, "$e:expr", "const { x }", 1),
        ] {
            let rules = format!("({pattern}) => {{ 1 }}; ($($t:tt)*) => {{ 2 }}");
            let taken = expanded(edition, &rules, call);
            assert_eq!(taken, rule.to_string(), "{pattern} for {call} in {edition}");
        }
    }

    #[test]
    fn a_call_that_is_no_code_ends_too() {
        let fragments = [
            "ident",
            "lifetime",
            "tt",
            "block",
            "literal",
            "ty",
            "path",
            "expr",
            "stmt",
            "pat",
            "pat_param",
            "meta",
            "item",
            "vis",
        ];
        let words = "a :: < << > -> => = ! & | - .. , ; : # ? _ 1 'a () {} #[a] as const dyn else \
                     extern fn for if impl let match mut pub static struct unsafe use where";
        let words = words.split_whitespace().collect::<Vec<_>>();
        for fragment in fragments {
            let rules = format!("($x:{fragment} $($t:tt)*) => {{ 1 }}; ($($t:tt)*) => {{ 2 }}");
            for first in &words {
                for second in words.iter().chain([&""]) {
                    let taken = expanded(2021, &rules, &format!("{first} {second}"));
                    assert!(matches!(&*taken, "1" | "2"), "{fragment}: {first} {second}");
                }
            }
        }
    }

    #[test]
    fn an_expansion_ends_when_it_is_too_much_work() {
        let is_expanded = |rules: &str, call: &str| {
            let origin = Origin::Offset(0);
            let (rules, call) = (tokenize(rules, &origin), tokenize(call, &origin));
            expand(&rules, &call, macro_crate(2021), &Work::new(100_000)).is_some()
        };
        // Repeated failed lookahead can rescan the remaining input.
        let tries = |fragment| format!("($($($x:{fragment})? $t:tt)*) => {{}}");
        for (fragment, token) in [
            ("item", "struct "),
            ("item", "unsafe "),
            ("item", "#[a] "),
            ("stmt", "use "),
            ("expr", "|| -> a < "),
        ] {
            let rules = tries(fragment);
            assert!(is_expanded(&rules, &token.repeat(20)), "{fragment}");
            assert!(!is_expanded(&rules, &token.repeat(2000)), "{fragment}");
        }
        // Repetition amplifies byte length even with few input tokens.
        let rules = format!("($a:tt) => {{ [{}] }}", "$a,".repeat(100));
        assert!(is_expanded(&rules, "\"text\""));
        assert!(!is_expanded(
            &rules,
            &format!("\"{}\"", "a".repeat(100_000))
        ));
        // Nested repetitions revisit the same large binding set.
        let names = (0..5000).map(|name| format!("$a{name}:ident"));
        let names = names.collect::<Vec<_>>().join(" ");
        let nested = |depth| {
            let (open, close) = ("$(".repeat(depth), ")*".repeat(depth));
            format!("({open} {names} {close}) => {{}}; () => {{}}")
        };
        assert!(is_expanded(&nested(2), ""));
        assert!(!is_expanded(&nested(150), ""));
    }

    #[test]
    fn arguments_keep_their_place_and_the_body_has_none() {
        let rules = tokenize("($f:ident) => { helper($f) }", &Origin::Offset(0));
        let call = tokenize("name", &Origin::Offset(100));
        let tokens = expand(&rules, &call, macro_crate(2021), &Work::new(MAX_FUEL));
        let Expansion::Tokens(tokens) = tokens.expect("the rule should match") else {
            unreachable!()
        };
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
