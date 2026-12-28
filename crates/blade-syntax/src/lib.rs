//! Syntax tree for Blade templates, for structural search and syntax inspection.
//!
//! [`parse`] always returns a tree. A lexer splits the template into markup, echo, PHP and directive
//! tokens; directives are then paired with their ends; a builder nests elements and blocks. An
//! element or block that is not closed ends with its parent, so one mistake stays local.
//!
//! The rules follow the Laravel Blade documentation (directives and their ends, echoes, `@`
//! escapes) and the HTML standard (tags, void elements, optional end tags, raw text, comments).
//! Node names and positions follow what structural search has always returned for Blade.

use std::cell::Cell;
use std::collections::HashMap;
use std::ops::Range;

/// After this many argument lists without an end, later ones may only be [`SHORT_ARGUMENTS`] long.
/// Without it, a file of `@if(@if(@if(` would be read to its end once per directive.
const MAX_UNCLOSED_ARGUMENTS: usize = 64;
const SHORT_ARGUMENTS: usize = 512;

/// Every node type a tree can have, so a query can name an unknown one instead of finding nothing.
pub const NAMED_KINDS: &[&str] = &[
    "ERROR",
    "attribute",
    "attribute_name",
    "attribute_value",
    "comment",
    "conditional",
    "conditional_keyword",
    "directive",
    "directive_end",
    "directive_start",
    "doctype",
    "document",
    "element",
    "end_tag",
    "entity",
    "erroneous_end_tag",
    "erroneous_end_tag_name",
    "fragment",
    "keyword",
    "livewire",
    "loop",
    "once",
    "parameter",
    "php_end_tag",
    "php_only",
    "php_statement",
    "php_tag",
    "quoted_attribute_value",
    "raw_text",
    "script_element",
    "section",
    "self_closing_tag",
    "stack",
    "start_tag",
    "style_element",
    "switch",
    "tag_name",
    "text",
    "verbatim",
];

/// Every token without a node type of its own.
pub const ANONYMOUS_KINDS: &[&str] = &[
    "!!}", "\"", "'", "(", ")", ",", "/>", "<", "<!", "</", "=", ">", "doctype", "{!!", "{{", "}}",
];

/// Elements that never have content.
const VOID_ELEMENTS: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "source", "track",
    "wbr",
];

/// Start tags that end an open `<p>`.
const ENDS_PARAGRAPH: &[&str] = &[
    "address",
    "article",
    "aside",
    "blockquote",
    "details",
    "dialog",
    "div",
    "dl",
    "fieldset",
    "figcaption",
    "figure",
    "footer",
    "form",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "header",
    "hgroup",
    "hr",
    "main",
    "menu",
    "nav",
    "ol",
    "p",
    "pre",
    "search",
    "section",
    "table",
    "ul",
];

/// Directives that need no arguments and stand alone.
const KEYWORDS: &[&str] = &[
    "csrf",
    "livewireScripts",
    "livewireStyles",
    "parent",
    "viteReactRefresh",
];

/// Block directives that may appear without arguments.
const ARGUMENTLESS_BLOCKS: &[&str] = &[
    "assets",
    "auth",
    "guest",
    "once",
    "production",
    "script",
    "verbatim",
];

/// Directives that also mean something without arguments, inside a loop or a switch.
const ARGUMENTLESS_INLINE: &[&str] = &["break", "continue", "default", "empty"];

/// Endings of `@section` other than `@endsection`.
const SECTION_ENDS: &[&str] = &["stop", "show", "append", "overwrite"];

/// Directives, in lower case, that Laravel compiles to a PHP `if`, so `@endif` can close `@isset`.
const COMPILED_TO_IF: &[&str] = &[
    "auth",
    "can",
    "canany",
    "cannot",
    "empty",
    "env",
    "guest",
    "hassection",
    "if",
    "isset",
    "production",
    "sectionmissing",
    "unless",
];

/// Node of a block directive. A directive that is not listed here opens a `conditional`.
fn block_kind(name: &str) -> &'static str {
    match name {
        "for" | "foreach" | "forelse" | "while" => "loop",
        "switch" => "switch",
        "section" => "section",
        "once" => "once",
        "verbatim" => "verbatim",
        "fragment" => "fragment",
        "push" | "pushIf" | "pushOnce" | "prepend" | "prependOnce" => "stack",
        "assets" | "persist" | "script" | "teleport" | "volt" => "livewire",
        _ => "conditional",
    }
}

/// Block directives from the documentation. Others count as blocks when their end follows.
fn is_known_block(name: &str) -> bool {
    block_kind(name) != "conditional"
        || matches!(
            name,
            "auth"
                | "can"
                | "canany"
                | "cannot"
                | "component"
                | "empty"
                | "env"
                | "error"
                | "guest"
                | "hasSection"
                | "if"
                | "isset"
                | "production"
                | "sectionMissing"
                | "session"
                | "slot"
                | "unless"
        )
}

/// Whether a directive is one of Laravel or Livewire. `name` is as written, without `@`.
pub fn is_known(name: &str) -> bool {
    is_known_block(name)
        || is_end(name)
        || name.starts_with("else")
        || KEYWORDS.contains(&name)
        || ARGUMENTLESS_INLINE.contains(&name)
        || matches!(
            name,
            "aware"
                | "case"
                | "checked"
                | "class"
                | "disabled"
                | "each"
                | "extends"
                | "include"
                | "includeFirst"
                | "includeIf"
                | "includeUnless"
                | "includeWhen"
                | "inject"
                | "js"
                | "json"
                | "lang"
                | "livewire"
                | "method"
                | "php"
                | "props"
                | "readonly"
                | "required"
                | "selected"
                | "stack"
                | "style"
                | "use"
                | "vite"
                | "yield"
        )
}

fn is_end(name: &str) -> bool {
    name.starts_with("end") || SECTION_ENDS.contains(&name)
}

/// Directives, in lower case, that an end can close.
fn starts_of(end: &str) -> Vec<String> {
    if SECTION_ENDS.contains(&end) {
        return vec!["section".to_owned()];
    }
    let mut starts = vec![end.strip_prefix("end").unwrap_or(end).to_ascii_lowercase()];
    if starts[0] == "if" {
        starts.extend(["hassection".to_owned(), "sectionmissing".to_owned()]);
    }
    starts
}

/// One node. Children follow their parent in [`Tree::nodes`], and `next` is the index after the
/// last descendant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
    pub kind: &'static str,
    pub named: bool,
    pub range: Range<usize>,
    pub parent: Option<usize>,
    pub next: usize,
}

/// A parsed template. Node 0 is the `document`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tree {
    pub nodes: Vec<Node>,
}

impl Tree {
    pub fn children(&self, node: usize) -> impl Iterator<Item = usize> + '_ {
        let end = self.nodes[node].next;
        let mut child = node + 1;
        std::iter::from_fn(move || {
            let current = child;
            (current < end).then(|| {
                child = self.nodes[current].next;
                current
            })
        })
    }
}

/// Parses a template. Broken syntax becomes `ERROR` nodes around the smallest part it affects.
pub fn parse(source: &str) -> Tree {
    let mut lexer = Lexer {
        source,
        bytes: source.as_bytes(),
        at: 0,
        tokens: Vec::new(),
        scope: 0,
        scopes: 1,
        absent: Vec::new(),
        unclosed_arguments: Cell::new(0),
        in_component: false,
    };
    lexer.content();
    let mut tokens = lexer.tokens;
    pair_directives(source, &mut tokens);
    Builder::new(source).build(&tokens)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    Content,
    Tag,
    Quoted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pairing {
    Alone,
    Start,
    End,
}

#[derive(Debug, Clone)]
struct Directive {
    name: Range<usize>,
    /// Range of the parentheses, both included.
    arguments: Option<Range<usize>>,
    place: Place,
    scope: usize,
    pairing: Pairing,
}

#[derive(Debug, Clone)]
enum Token {
    /// Opens a node that a later [`Token::Close`] ends.
    Open(&'static str, usize),
    Close,
    Leaf(&'static str, Range<usize>),
    Sign(&'static str, Range<usize>),
    /// Plain characters. The builder names them after where they stand.
    Text(Range<usize>),
    Php {
        open: (&'static str, bool, Range<usize>),
        code: Range<usize>,
        close: Option<(&'static str, bool, Range<usize>)>,
    },
    Directive(Directive),
    /// `kind` is `start_tag`, `self_closing_tag`, or `ERROR` when the tag never ends.
    Tag {
        kind: &'static str,
        name: Range<usize>,
    },
    TagEnd,
    EndTag {
        name: Range<usize>,
        end: usize,
    },
}

struct Lexer<'a> {
    source: &'a str,
    bytes: &'a [u8],
    at: usize,
    tokens: Vec<Token>,
    /// Directives pair up only within one scope: the content, one tag, or one quoted value.
    scope: usize,
    scopes: usize,
    /// Closing marks that do not occur in the rest of the template.
    absent: Vec<&'static str>,
    unclosed_arguments: Cell<usize>,
    /// Inside a component that stands between the attributes of another tag.
    in_component: bool,
}

/// Reads a character reference such as `&nbsp;` or `&#10;`.
fn entity(bytes: &[u8], start: usize) -> Option<Range<usize>> {
    if bytes[start] != b'&' {
        return None;
    }
    let name = start + 1 + usize::from(bytes[start + 1..].starts_with(b"#"));
    let length = bytes[name..]
        .iter()
        .take_while(|byte| byte.is_ascii_alphanumeric())
        .count();
    let end = name + length;
    (length > 0).then(|| start..end + usize::from(bytes[end..].starts_with(b";")))
}

fn is_name_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

impl Lexer<'_> {
    fn starts(&self, at: usize, prefix: &str) -> bool {
        self.bytes[at..].starts_with(prefix.as_bytes())
    }

    fn byte(&self, at: usize) -> u8 {
        self.bytes.get(at).copied().unwrap_or(0)
    }

    /// Finds the next closing mark. A missing one stays missing as the lexer moves forward.
    fn find(&mut self, from: usize, mark: &'static str) -> Option<usize> {
        if self.absent.contains(&mark) {
            return None;
        }
        let found = self.source.get(from..).and_then(|rest| rest.find(mark));
        if found.is_none() {
            self.absent.push(mark);
        }
        found.map(|found| from + found)
    }

    fn skip_space(&mut self) {
        while self.byte(self.at).is_ascii_whitespace() {
            self.at += 1;
        }
    }

    fn in_new_scope(&mut self, lex: impl FnOnce(&mut Self)) {
        let outer = std::mem::replace(&mut self.scope, self.scopes);
        self.scopes += 1;
        lex(self);
        self.scope = outer;
    }

    fn content(&mut self) {
        loop {
            self.skip_space();
            if self.at == self.bytes.len() {
                return;
            }
            if self.comment_or_php(Place::Content) || self.markup() {
                continue;
            }
            if let Some(entity) = entity(self.bytes, self.at) {
                self.tokens.push(Token::Leaf("entity", entity.clone()));
                self.at = entity.end;
                continue;
            }
            if let Some(directive) = self.directive(Place::Content) {
                self.push_directive(directive);
                continue;
            }
            let start = self.at;
            self.at += 1;
            while self.at < self.bytes.len() && !self.text_stops() {
                self.at += 1;
            }
            self.push_text(start);
        }
    }

    fn text_stops(&self) -> bool {
        match self.byte(self.at) {
            b'<' => self.is_markup(),
            b'{' => {
                (self.starts(self.at, "{{") || self.starts(self.at, "{!!"))
                    && self.byte(self.at - 1) != b'@'
            }
            b'@' => self.directive(Place::Content).is_some(),
            _ => false,
        }
    }

    fn push_text(&mut self, start: usize) {
        let text = self.source[start..self.at].trim_ascii_end();
        if !text.is_empty() {
            self.tokens.push(Token::Text(start..start + text.len()));
        }
    }

    fn is_markup(&self) -> bool {
        let next = self.byte(self.at + 1);
        next.is_ascii_alphabetic()
            || next == b'!'
            || next == b'?'
            || (next == b'/' && self.byte(self.at + 2).is_ascii_alphabetic())
    }

    /// Comments, echoes and PHP blocks, which mean the same in content, tags and quoted values.
    fn comment_or_php(&mut self, place: Place) -> bool {
        let start = self.at;
        if self.starts(start, "{{--") {
            self.at = self
                .find(start + 4, "--}}")
                .map_or(self.bytes.len(), |end| end + 4);
            self.tokens.push(Token::Leaf("comment", start..self.at));
            return true;
        }
        for (open, close) in [("{!!", "!!}"), ("{{", "}}")] {
            if !self.starts(start, open) {
                continue;
            }
            let code = start + open.len();
            let Some(end) = self.find(code, close) else {
                self.at = code;
                self.tokens.push(Token::Open("ERROR", start));
                self.tokens.push(Token::Sign(open, start..code));
                self.tokens.push(Token::Close);
                return true;
            };
            self.at = end + close.len();
            self.push_php(
                place,
                Token::Php {
                    open: (open, false, start..code),
                    code: code..end,
                    close: Some((close, false, end..self.at)),
                },
            );
            return true;
        }
        if self.starts(start, "<?") {
            let code = ["<?php", "<?="]
                .iter()
                .find(|tag| self.starts(start, tag))
                .map_or(start + 2, |tag| start + tag.len());
            let end = self.find(code, "?>");
            self.at = end.map_or(self.bytes.len(), |end| end + 2);
            self.push_php(
                place,
                Token::Php {
                    open: ("php_tag", true, start..code),
                    code: code..end.unwrap_or(self.at),
                    close: end.map(|end| ("php_end_tag", true, end..end + 2)),
                },
            );
            return true;
        }
        false
    }

    /// In a tag, an echo stands where an attribute would.
    fn push_php(&mut self, place: Place, php: Token) {
        let start = match &php {
            Token::Php { open, .. } => open.2.start,
            _ => self.at,
        };
        if place == Place::Tag {
            self.tokens.push(Token::Open("attribute", start));
            self.tokens.push(php);
            self.tokens.push(Token::Close);
        } else {
            self.tokens.push(php);
        }
    }

    /// Reads a directive at `self.at`. `None` means the `@` is ordinary text.
    fn directive(&self, place: Place) -> Option<Directive> {
        let start = self.at;
        if self.byte(start) != b'@' || !self.byte(start + 1).is_ascii_alphabetic() {
            return None;
        }
        let before = if start == 0 { 0 } else { self.byte(start - 1) };
        if before == b'@' {
            return None;
        }
        let mut end = start + 1;
        while is_name_byte(self.byte(end))
            || (self.starts(end, "::") && self.byte(end + 2).is_ascii_alphabetic())
        {
            end += if self.byte(end) == b':' { 2 } else { 1 };
        }
        let name = &self.source[start + 1..end];
        let known = is_known(name);
        if is_name_byte(before) && !known {
            return None;
        }
        let mut open = end;
        while known && matches!(self.byte(open), b' ' | b'\t') {
            open += 1;
        }
        let arguments = self.arguments(open);
        let stands_alone = is_end(name)
            || name.starts_with("else")
            || KEYWORDS.contains(&name)
            || ARGUMENTLESS_BLOCKS.contains(&name)
            || ARGUMENTLESS_INLINE.contains(&name)
            || name == "php";
        if place == Place::Tag
            && arguments.is_none()
            && (!stands_alone || matches!(self.byte(end), b'=' | b'.' | b':' | b'-'))
        {
            return None;
        }
        if place != Place::Tag && arguments.is_none() && known && !stands_alone {
            return None;
        }
        Some(Directive {
            name: start..end,
            arguments,
            place,
            scope: self.scope,
            pairing: Pairing::Alone,
        })
    }

    /// Finds the closing parenthesis, skipping PHP strings and nested parentheses.
    fn arguments(&self, open: usize) -> Option<Range<usize>> {
        if self.byte(open) != b'(' {
            return None;
        }
        let unclosed = self.unclosed_arguments.get();
        let end = if unclosed < MAX_UNCLOSED_ARGUMENTS {
            self.bytes.len()
        } else {
            self.bytes.len().min(open + SHORT_ARGUMENTS)
        };
        let mut depth = 0;
        let mut at = open;
        let mut units = PhpUnits::default();
        while at < end {
            match self.bytes[at] {
                b'(' => depth += 1,
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(open..at + 1);
                    }
                }
                _ => {}
            }
            at = units.after(&self.bytes[..end], at);
        }
        self.unclosed_arguments.set(unclosed + 1);
        None
    }

    fn push_directive(&mut self, directive: Directive) {
        let name = directive.name.clone();
        if &self.source[name.clone()] == "@php"
            && directive.arguments.is_none()
            && let Some(end) = self.find(name.end, "@endphp")
        {
            self.at = end + "@endphp".len();
            self.push_php(
                directive.place,
                Token::Php {
                    open: ("directive_start", true, name.clone()),
                    code: name.end..end,
                    close: Some(("directive_end", true, end..self.at)),
                },
            );
            return;
        }
        self.at = directive
            .arguments
            .as_ref()
            .map_or(name.end, |arguments| arguments.end);
        self.tokens.push(Token::Directive(directive));
    }

    fn markup(&mut self) -> bool {
        let start = self.at;
        if self.byte(start) != b'<' || !self.is_markup() {
            return false;
        }
        if self.starts(start, "<!--") {
            self.at = self
                .find(start + 4, "-->")
                .map_or(self.bytes.len(), |end| end + 3);
            self.tokens.push(Token::Leaf("comment", start..self.at));
        } else if self.byte(start + 1) == b'!' {
            self.declaration();
        } else if self.byte(start + 1) == b'/' {
            let name = self.tag_name(start + 2);
            self.at = name.end;
            let end = self
                .find(name.end, ">")
                .map_or(self.bytes.len(), |end| end + 1);
            self.at = end;
            self.tokens.push(Token::EndTag { name, end });
        } else {
            self.in_new_scope(Self::tag);
        }
        true
    }

    fn declaration(&mut self) {
        let start = self.at;
        self.at = self
            .find(start, ">")
            .map_or(self.bytes.len(), |end| end + 1);
        let word = start + 2..(start + 9).min(self.bytes.len());
        if !self.bytes[word.clone()].eq_ignore_ascii_case(b"doctype")
            || self.byte(self.at - 1) != b'>'
        {
            self.tokens.push(Token::Leaf("comment", start..self.at));
            return;
        }
        self.tokens.push(Token::Open("doctype", start));
        self.tokens.push(Token::Sign("<!", start..start + 2));
        self.tokens.push(Token::Sign("doctype", word));
        self.tokens.push(Token::Sign(">", self.at - 1..self.at));
        self.tokens.push(Token::Close);
    }

    fn tag_name(&self, start: usize) -> Range<usize> {
        let mut end = start;
        while end < self.bytes.len()
            && !self.bytes[end].is_ascii_whitespace()
            && !matches!(self.bytes[end], b'/' | b'>')
            && !self.starts(end, "{{")
            && !self.starts(end, "{!!")
        {
            end += 1;
        }
        start..end
    }

    fn tag(&mut self) {
        let start = self.at;
        let name = self.tag_name(start + 1);
        let tag = self.tokens.len();
        self.tokens.push(Token::Tag {
            kind: "start_tag",
            name: name.clone(),
        });
        self.at = name.end;
        let mut may_hold_component = !self.in_component;
        let kind = loop {
            self.skip_space();
            if self.at == self.bytes.len() {
                break "ERROR";
            }
            if self.byte(self.at) == b'>' {
                self.at += 1;
                self.tokens.push(Token::Sign(">", self.at - 1..self.at));
                break "start_tag";
            }
            if self.starts(self.at, "/>") {
                self.at += 2;
                self.tokens.push(Token::Sign("/>", self.at - 2..self.at));
                break "self_closing_tag";
            }
            if may_hold_component && self.starts(self.at, "<x-") {
                may_hold_component = self.component_in_tag();
                if may_hold_component {
                    continue;
                }
            }
            if self.byte(self.at) == b'/' {
                self.at += 1;
            } else if self.comment_or_php(Place::Tag) {
            } else if let Some(directive) = self.directive(Place::Tag) {
                self.push_directive(directive);
            } else {
                self.attribute();
            }
        };
        self.tokens[tag] = Token::Tag {
            kind,
            name: name.clone(),
        };
        self.tokens.push(Token::TagEnd);
        if kind == "start_tag" {
            self.raw_text(&self.source[name].to_ascii_lowercase());
        }
    }

    /// Blade compiles a component also between the attributes of another tag, where it prints some.
    /// Reads only a self-closing one. Any other ends at the `>` that ends the outer tag too, so the
    /// caller need not try again in that tag.
    fn component_in_tag(&mut self) -> bool {
        let (start, tokens, absent) = (self.at, self.tokens.len(), self.absent.len());
        self.in_component = true;
        self.in_new_scope(Self::tag);
        self.in_component = false;
        let closed = matches!(
            self.tokens[tokens],
            Token::Tag {
                kind: "self_closing_tag",
                ..
            }
        );
        if !closed {
            self.tokens.truncate(tokens);
            self.absent.truncate(absent);
            self.at = start;
        }
        closed
    }

    /// Scripts and styles end only at their own end tag.
    fn raw_text(&mut self, name: &str) {
        if name != "script" && name != "style" {
            return;
        }
        let start = self.at;
        while self.at < self.bytes.len() {
            let rest = &self.bytes[self.at..];
            if rest.starts_with(b"</")
                && rest.len() > name.len() + 2
                && rest[2..name.len() + 2].eq_ignore_ascii_case(name.as_bytes())
                && !is_name_byte(rest[name.len() + 2])
            {
                break;
            }
            self.at += 1;
        }
        self.tokens.push(Token::Leaf("raw_text", start..self.at));
    }

    fn attribute(&mut self) {
        let start = self.at;
        self.tokens.push(Token::Open("attribute", start));
        while self.at < self.bytes.len()
            && !self.bytes[self.at].is_ascii_whitespace()
            && !matches!(self.bytes[self.at], b'=' | b'>')
            && !self.starts(self.at, "/>")
            && !self.starts(self.at, "{{")
            && (self.at == start || !self.starts(self.at, "{!!"))
        {
            self.at += 1;
        }
        self.tokens
            .push(Token::Leaf("attribute_name", start..self.at));
        let name_end = self.at;
        self.skip_space();
        if self.byte(self.at) != b'=' {
            self.at = name_end;
            self.tokens.push(Token::Close);
            return;
        }
        self.tokens.push(Token::Sign("=", self.at..self.at + 1));
        self.at += 1;
        self.skip_space();
        match self.byte(self.at) {
            b'"' => self.in_new_scope(|lexer| lexer.quoted_value("\"")),
            b'\'' => self.in_new_scope(|lexer| lexer.quoted_value("'")),
            _ => self.unquoted_value(),
        }
        self.tokens.push(Token::Close);
    }

    fn unquoted_value(&mut self) {
        let mut start = self.at;
        loop {
            let echo = self.starts(self.at, "{{") || self.starts(self.at, "{!!");
            let ends = self.at == self.bytes.len()
                || self.bytes[self.at].is_ascii_whitespace()
                || self.bytes[self.at] == b'>'
                || self.starts(self.at, "/>");
            if (echo || ends) && start < self.at {
                self.tokens
                    .push(Token::Leaf("attribute_value", start..self.at));
            }
            if ends {
                return;
            }
            if echo {
                self.comment_or_php(Place::Quoted);
                start = self.at;
            } else {
                self.at += 1;
            }
        }
    }

    fn quoted_value(&mut self, quote: &'static str) {
        let mut start = self.at + 1;
        self.tokens
            .push(Token::Open("quoted_attribute_value", self.at));
        self.tokens.push(Token::Sign(quote, self.at..start));
        self.at = start;
        loop {
            let ends = self.at == self.bytes.len() || self.starts(self.at, quote);
            let php = !ends
                && (self.starts(self.at, "{{")
                    || self.starts(self.at, "{!!")
                    || self.starts(self.at, "<?"))
                && self.byte(self.at - 1) != b'@';
            let directive = if ends || php {
                None
            } else {
                self.directive(Place::Quoted)
            };
            if !ends && !php && directive.is_none() {
                self.at += 1;
                continue;
            }
            let text = self.source[start..self.at].trim_ascii();
            if !text.is_empty() {
                let text_start = self.at - self.source[start..self.at].trim_ascii_start().len();
                self.tokens
                    .push(Token::Text(text_start..text_start + text.len()));
            }
            if ends {
                break;
            }
            match directive {
                Some(directive) => self.push_directive(directive),
                None => {
                    self.comment_or_php(Place::Quoted);
                }
            }
            start = self.at;
        }
        if self.at < self.bytes.len() {
            self.at += 1;
            self.tokens.push(Token::Sign(quote, self.at - 1..self.at));
        }
        self.tokens.push(Token::Close);
    }
}

/// Matches every block directive with its end, innermost first. A directive without an end stands
/// alone, so a forgotten or custom directive does not swallow the rest of the template.
fn pair_directives(source: &str, tokens: &mut [Token]) {
    // Directives without an end so far, and where to find them by scope and name.
    let mut open = Vec::<(usize, (usize, String))>::new();
    let mut places = HashMap::<(usize, String), Vec<usize>>::new();
    for index in 0..tokens.len() {
        let Token::Directive(directive) = &tokens[index] else {
            continue;
        };
        let scope = directive.scope;
        let name = &source[directive.name.start + 1..directive.name.end];
        if is_end(name) {
            let nearest = |starts: Vec<String>| {
                let places = starts
                    .into_iter()
                    .filter_map(|start| places.get(&(scope, start))?.last().copied());
                places.max()
            };
            let starts = starts_of(name);
            let is_if = COMPILED_TO_IF.contains(&starts[0].as_str());
            let place = nearest(starts).or_else(|| {
                let starts = COMPILED_TO_IF.iter().map(|&start| start.to_owned());
                is_if.then(|| nearest(starts.collect())).flatten()
            });
            let Some(place) = place else { continue };
            let start = open[place].0;
            for (_, key) in open.drain(place..) {
                places.get_mut(&key).and_then(Vec::pop);
            }
            for (index, pairing) in [(start, Pairing::Start), (index, Pairing::End)] {
                if let Token::Directive(directive) = &mut tokens[index] {
                    directive.pairing = pairing;
                }
            }
        } else if !(name == "section" && section_has_content(source, directive)
            || name == "empty" && directive.arguments.is_none())
        {
            let key = (scope, name.to_ascii_lowercase());
            places.entry(key.clone()).or_default().push(open.len());
            open.push((index, key));
        }
    }
}

/// `@section('title', 'Home')` is complete without an end.
fn section_has_content(source: &str, directive: &Directive) -> bool {
    directive
        .arguments
        .as_ref()
        .is_some_and(|arguments| split_arguments(source, arguments).len() > 1)
}

/// Goes through PHP code. Parentheses, commas and quotes inside strings and comments mean nothing.
#[derive(Default)]
struct PhpUnits {
    /// No comment up to the end of a line begins before this position.
    no_comment_before: usize,
}

impl PhpUnits {
    /// Position after the PHP string, the PHP comment or the single byte at `at`.
    fn after(&mut self, bytes: &[u8], at: usize) -> usize {
        let rest = &bytes[at..];
        let length = match rest[0] {
            quote @ (b'\'' | b'"') => {
                let mut length = 1;
                while length < rest.len() && rest[length] != quote {
                    length += if rest[length] == b'\\' { 2 } else { 1 };
                }
                length + 1
            }
            b'#' => self.line_comment(rest, at),
            b'/' if rest.starts_with(b"//") => self.line_comment(rest, at),
            b'/' if rest.starts_with(b"/*") => rest[2..]
                .windows(2)
                .position(|pair| pair == b"*/")
                .map_or(rest.len(), |end| end + 4),
            _ => 1,
        };
        at + length
    }

    /// Length of a comment up to the end of its line. A line that closes a parenthesis it did not
    /// open is no comment: in `@color(#fff)` and `@link(//host)` the directive ends there.
    fn line_comment(&mut self, rest: &[u8], at: usize) -> usize {
        if at < self.no_comment_before {
            return 1;
        }
        let mut depth = 0;
        for (length, byte) in rest.iter().enumerate() {
            match byte {
                b'\n' => return length,
                b'(' => depth += 1,
                b')' if depth == 0 => {
                    // It is also one that a later part of the line did not open.
                    self.no_comment_before = at + length;
                    return 1;
                }
                b')' => depth -= 1,
                _ => {}
            }
        }
        rest.len()
    }
}

/// Splits `(a, b)` at its outer commas.
fn split_arguments(source: &str, arguments: &Range<usize>) -> Vec<Range<usize>> {
    let bytes = source.as_bytes();
    let mut parts = Vec::new();
    let (mut start, mut at, mut depth) = (arguments.start + 1, arguments.start + 1, 0);
    let mut units = PhpUnits::default();
    while at < arguments.end - 1 {
        match bytes[at] {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            b',' if depth == 0 => {
                parts.push(start..at);
                start = at + 1;
            }
            _ => {}
        }
        at = units.after(bytes, at);
    }
    parts.push(start..arguments.end - 1);
    parts
}

enum Frame {
    Lexical,
    Quoted,
    Element(Range<usize>),
    Block(&'static str),
}

struct Builder<'a> {
    source: &'a str,
    nodes: Vec<Node>,
    open: Vec<(usize, Frame)>,
    /// Depths of the open elements with each name, and of the open blocks.
    elements: HashMap<String, Vec<usize>>,
    blocks: Vec<usize>,
    /// End of the last token, which is where a token in a quoted value starts.
    end: usize,
}

impl<'a> Builder<'a> {
    fn new(source: &'a str) -> Self {
        Self {
            source,
            nodes: Vec::new(),
            open: Vec::new(),
            elements: HashMap::new(),
            blocks: Vec::new(),
            end: 0,
        }
    }

    fn build(mut self, tokens: &[Token]) -> Tree {
        self.open("document", 0, Frame::Block("document"));
        for token in tokens {
            match token {
                Token::Open(kind, start) => {
                    let frame = if *kind == "quoted_attribute_value" {
                        Frame::Quoted
                    } else {
                        Frame::Lexical
                    };
                    let start = self.start(*start);
                    self.open(kind, start, frame);
                    self.end = start;
                }
                Token::Close | Token::TagEnd => self.close(),
                Token::Leaf(kind, range) => self.leaf(kind, true, range.clone()),
                Token::Sign(kind, range) => self.leaf(kind, false, range.clone()),
                Token::Text(range) => self.text(range.clone()),
                Token::Php { open, code, close } => self.php(open, code.clone(), close.as_ref()),
                Token::Directive(directive) => self.directive(directive),
                Token::Tag { kind, name } => self.tag(kind, name.clone()),
                Token::EndTag { name, end } => self.end_tag(name.clone(), *end),
            }
            self.finish_empty_elements(token);
        }
        while !self.open.is_empty() {
            self.close();
        }
        let first = self.nodes.get(1).map_or(0, |node| node.range.start);
        self.nodes[0].range = first..self.source.len();
        Tree { nodes: self.nodes }
    }

    fn open(&mut self, kind: &'static str, start: usize, frame: Frame) {
        let index = self.nodes.len();
        self.nodes.push(Node {
            kind,
            named: true,
            range: start..start,
            parent: self.open.last().map(|(parent, _)| *parent),
            next: index + 1,
        });
        let depth = self.open.len();
        match &frame {
            Frame::Element(name) => {
                for name in end_tags_of(&self.source[name.clone()]) {
                    self.elements.entry(name).or_default().push(depth);
                }
            }
            Frame::Block(_) => self.blocks.push(depth),
            _ => {}
        }
        self.open.push((index, frame));
    }

    fn close(&mut self) {
        if let Some((index, frame)) = self.open.pop() {
            match frame {
                Frame::Element(name) => {
                    for name in end_tags_of(&self.source[name]) {
                        self.elements.get_mut(&name).and_then(Vec::pop);
                    }
                }
                Frame::Block(_) => {
                    self.blocks.pop();
                }
                _ => {}
            }
            self.nodes[index].next = self.nodes.len();
            self.nodes[index].range.end = self.end.max(self.nodes[index].range.start);
        }
    }

    fn close_down_to(&mut self, depth: usize) {
        while self.open.len() > depth {
            self.close_before_next();
        }
    }

    /// Closes an element that has no end tag. It extends to the token that ends it.
    fn close_before_next(&mut self) {
        let rest = &self.source[self.end..];
        self.end += rest.len() - rest.trim_ascii_start().len();
        self.close();
    }

    /// A token in a quoted value takes the space before it. Elsewhere that space belongs to no node.
    fn start(&self, start: usize) -> usize {
        match self.open.last() {
            Some((_, Frame::Quoted)) => self.end,
            _ => start,
        }
    }

    fn leaf(&mut self, kind: &'static str, named: bool, range: Range<usize>) {
        let start = self.start(range.start);
        let index = self.nodes.len();
        self.nodes.push(Node {
            kind,
            named,
            range: start..range.end,
            parent: self.open.last().map(|(parent, _)| *parent),
            next: index + 1,
        });
        self.end = range.end;
    }

    /// Text and PHP code include the space after them, except behind a few signs.
    fn with_space(&self, range: Range<usize>, limit: usize) -> Range<usize> {
        let last = self.source.as_bytes()[range.end - 1];
        if matches!(last, b'!' | b'(' | b')' | b'-' | b'{' | b'}') {
            return range;
        }
        let rest = &self.source[range.end..limit];
        range.start..range.end + rest.len() - rest.trim_ascii_start().len()
    }

    fn text(&mut self, mut range: Range<usize>) {
        let quoted = matches!(self.open.last(), Some((_, Frame::Quoted)));
        // Between directives, a quoted value has the same text and entities as content.
        while !quoted && let Some(entity) = entity(self.source.as_bytes(), range.start) {
            let rest = self.source[entity.end..range.end].trim_ascii_start();
            range.start = range.end - rest.len();
            self.leaf("entity", true, entity);
            if range.is_empty() {
                return;
            }
        }
        let (kind, range) = if quoted {
            ("attribute_value", range)
        } else {
            let space = self.source.as_bytes()[range.end - 1].is_ascii_whitespace();
            let limit = if space { range.end } else { self.source.len() };
            ("text", self.with_space(range, limit))
        };
        let parent = self.open.last().map(|(parent, _)| *parent);
        if let Some(last) = self.nodes.last_mut()
            && last.kind == kind
            && last.parent == parent
        {
            last.range.end = range.end;
            self.end = range.end;
            return;
        }
        self.leaf(kind, true, range);
    }

    fn php(
        &mut self,
        open: &(&'static str, bool, Range<usize>),
        code: Range<usize>,
        close: Option<&(&'static str, bool, Range<usize>)>,
    ) {
        let start = self.start(open.2.start);
        self.open("php_statement", start, Frame::Lexical);
        self.leaf(open.0, open.1, start..open.2.end);
        let text = self.source[code.clone()].trim_ascii();
        if !text.is_empty() {
            let start = code.end - self.source[code.clone()].trim_ascii_start().len();
            let code = self.with_space(start..start + text.len(), code.end);
            self.leaf("php_only", true, code);
        }
        if let Some((kind, named, range)) = close {
            self.leaf(kind, *named, range.clone());
        }
        self.close();
    }

    fn directive(&mut self, directive: &Directive) {
        let name = &self.source[directive.name.start + 1..directive.name.end];
        let start = self.start(directive.name.start);
        if directive.place == Place::Tag {
            return self.tag_directive(directive, name);
        }
        match directive.pairing {
            Pairing::Start => {
                let kind = block_kind(name);
                self.open(kind, start, Frame::Block(kind));
                self.name_and_arguments("directive_start", start, directive);
                return;
            }
            Pairing::End => {
                if let Some(&block) = self.blocks.last() {
                    self.close_down_to(block + 1);
                }
                self.name_and_arguments("directive_end", directive.name.start, directive);
                self.close();
                return;
            }
            Pairing::Alone => {}
        }
        let block = match self.blocks.last().map(|&block| &self.open[block].1) {
            Some(Frame::Block(kind)) => *kind,
            _ => "document",
        };
        let separates = match name {
            "case" | "default" => block == "switch",
            "empty" => block == "loop" && directive.arguments.is_none(),
            _ => name.starts_with("else") && block == "conditional",
        };
        if separates {
            while matches!(self.open.last(), Some((_, Frame::Element(_)))) {
                self.close_before_next();
            }
        }
        let wrapper = if name.starts_with("else") && separates {
            Some("conditional_keyword")
        } else if KEYWORDS.contains(&name) {
            Some("keyword")
        } else if name == "php" && directive.arguments.is_some() {
            Some("php_statement")
        } else if name == "section" && section_has_content(self.source, directive) {
            Some("section")
        } else if name.starts_with("end") {
            Some("ERROR")
        } else if directive.arguments.is_none() && !ARGUMENTLESS_INLINE.contains(&name) {
            // An unknown word such as `@media` is text, together with one space.
            let end = directive.name.end;
            let space = self
                .source
                .as_bytes()
                .get(end)
                .is_some_and(u8::is_ascii_whitespace);
            return self.text(directive.name.start..end + usize::from(space));
        } else {
            None
        };
        let kind = if wrapper == Some("ERROR") {
            "directive_end"
        } else {
            "directive"
        };
        if let Some(wrapper) = wrapper {
            self.open(wrapper, start, Frame::Lexical);
        }
        self.name_and_arguments(kind, start, directive);
        if wrapper.is_some() {
            self.close();
        }
    }

    /// Blade allows `@if` around attributes. Such directives stand next to the attributes, and
    /// directives that print an attribute, such as `@class`, stand inside one.
    fn tag_directive(&mut self, directive: &Directive, name: &str) {
        let start = directive.name.start;
        if directive.pairing == Pairing::End || is_end(name) {
            self.name_and_arguments("directive_end", start, directive);
        } else if directive.pairing == Pairing::Start || is_known_block(name) {
            self.name_and_arguments("directive_start", start, directive);
        } else {
            let wrapper = if name.starts_with("else") {
                "conditional_keyword"
            } else if KEYWORDS.contains(&name) {
                "keyword"
            } else {
                "attribute"
            };
            self.open(wrapper, start, Frame::Lexical);
            let php = name == "php" && directive.arguments.is_some();
            if php {
                self.open("php_statement", start, Frame::Lexical);
            }
            self.name_and_arguments("directive", start, directive);
            if php {
                self.close();
            }
            self.close();
        }
    }

    fn name_and_arguments(&mut self, kind: &'static str, start: usize, directive: &Directive) {
        self.leaf(kind, true, start..directive.name.end);
        let Some(arguments) = &directive.arguments else {
            return;
        };
        self.end = arguments.start;
        self.leaf("(", false, arguments.start..arguments.start + 1);
        let name = &self.source[directive.name.start + 1..directive.name.end];
        let parts = if name == "section" {
            split_arguments(self.source, arguments)
        } else {
            let whole = arguments.start + 1..arguments.end - 1;
            vec![whole]
        };
        for (index, part) in parts.into_iter().enumerate() {
            if index > 0 {
                self.leaf(",", false, part.start - 1..part.start);
            }
            if !part.is_empty() {
                self.leaf("parameter", true, part);
            }
        }
        self.leaf(")", false, arguments.end - 1..arguments.end);
    }

    fn tag(&mut self, kind: &'static str, name: Range<usize>) {
        let start = name.start - 1;
        let tag_name = self.source[name.clone()].to_ascii_lowercase();
        if kind != "ERROR" {
            while let Some((_, Frame::Element(open))) = self.open.last()
                && ends_before(&self.source[open.clone()].to_ascii_lowercase(), &tag_name)
            {
                self.close_before_next();
            }
            let element = match (tag_name.as_str(), kind) {
                ("script", "start_tag") => "script_element",
                ("style", "start_tag") => "style_element",
                _ => "element",
            };
            self.open(element, start, Frame::Element(name.clone()));
        }
        self.open(kind, start, Frame::Lexical);
        self.leaf("<", false, start..start + 1);
        self.leaf("tag_name", true, name);
    }

    /// Closes elements that cannot have content once their tag is complete.
    fn finish_empty_elements(&mut self, token: &Token) {
        if !matches!(token, Token::TagEnd) {
            return;
        }
        let Some((element, Frame::Element(name))) = self.open.last() else {
            return;
        };
        let name = self.source[name.clone()].to_ascii_lowercase();
        if VOID_ELEMENTS.contains(&name.as_str())
            || self.nodes[element + 1].kind == "self_closing_tag"
        {
            self.close();
        }
    }

    fn end_tag(&mut self, name: Range<usize>, end: usize) {
        // An end tag cannot close an element outside of the block it stands in.
        let block = self.blocks.last().copied();
        let element = self
            .elements
            .get(&self.source[name.clone()].to_ascii_lowercase())
            .and_then(|depths| depths.last().copied())
            .filter(|&depth| Some(depth) > block);
        let (kind, name_kind) = match element {
            Some(depth) => {
                self.close_down_to(depth + 1);
                ("end_tag", "tag_name")
            }
            None => ("erroneous_end_tag", "erroneous_end_tag_name"),
        };
        let start = name.start - 2;
        self.open(kind, start, Frame::Lexical);
        self.leaf("</", false, start..start + 2);
        self.leaf(name_kind, true, name);
        if self.source[..end].ends_with('>') {
            self.leaf(">", false, end - 1..end);
        }
        self.close();
        if element.is_some() {
            self.close();
        }
    }
}

/// End tags, in lower case, that close an element. `</x-slot>` also closes `<x-slot:title>`.
fn end_tags_of(name: &str) -> Vec<String> {
    let name = name.to_ascii_lowercase();
    if name.starts_with("x-slot:") {
        return vec![name, "x-slot".to_owned()];
    }
    vec![name]
}

/// Whether the HTML standard lets a start tag end the open element without an end tag.
fn ends_before(open: &str, next: &str) -> bool {
    match open {
        "p" => ENDS_PARAGRAPH.contains(&next),
        "li" => next == "li",
        "dt" | "dd" => matches!(next, "dt" | "dd"),
        "rt" | "rp" => matches!(next, "rt" | "rp"),
        "option" => matches!(next, "option" | "optgroup" | "hr"),
        "optgroup" => matches!(next, "optgroup" | "hr"),
        "td" | "th" => matches!(next, "td" | "th" | "tr" | "tbody" | "tfoot"),
        "tr" => matches!(next, "tr" | "tbody" | "tfoot"),
        "thead" | "tbody" => matches!(next, "tbody" | "tfoot"),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Named nodes as nested lists, with the text of those that have no named children.
    fn outline(source: &str) -> String {
        fn write(tree: &Tree, source: &str, node: usize, out: &mut String) {
            out.push('(');
            out.push_str(tree.nodes[node].kind);
            let named = tree
                .children(node)
                .filter(|&child| tree.nodes[child].named)
                .collect::<Vec<_>>();
            for &child in &named {
                out.push(' ');
                write(tree, source, child, out);
            }
            if named.is_empty() {
                out.push_str(&format!(" {:?}", &source[tree.nodes[node].range.clone()]));
            }
            out.push(')');
        }
        let mut out = String::new();
        write(&parse(source), source, 0, &mut out);
        out
    }

    #[test]
    fn inline_directives_stay_inside_their_element() {
        assert_eq!(
            outline("<p>@lang('a.b')</p>"),
            r#"(document (element (start_tag (tag_name "p")) (directive "@lang") (parameter "'a.b'") (end_tag (tag_name "p"))))"#
        );
    }

    #[test]
    fn arguments_are_one_parameter_up_to_their_own_parenthesis() {
        assert_eq!(
            outline(r#"@if (count($a) > 0 && $b !== ")") x @endif"#),
            r#"(document (conditional (directive_start "@if") (parameter "count($a) > 0 && $b !== \")\"") (text "x ") (directive_end "@endif")))"#
        );
    }

    #[test]
    fn php_comments_in_arguments_do_not_open_strings_or_parentheses() {
        assert_eq!(
            outline("@props(['a', // Don't (\n /* ) */ 'b'])@color(#fff // #(#)#)"),
            concat!(
                r#"(document (directive "@props") (parameter "['a', // Don't (\n /* ) */ 'b']") "#,
                r##"(directive "@color") (parameter "#fff // #(#)#"))"##
            )
        );
    }

    #[test]
    fn an_end_without_its_own_start_closes_the_nearest_directive_that_compiles_to_if() {
        assert_eq!(
            outline("@isset($a)b@else c@endif"),
            concat!(
                r#"(document (conditional (directive_start "@isset") (parameter "$a") (text "b") "#,
                r#"(conditional_keyword (directive "@else")) (text "c") (directive_end "@endif")))"#
            )
        );
        // The end belongs to its own start, even when another directive between them has none.
        assert_eq!(
            outline("@if($a)@isset($b)c@endif"),
            concat!(
                r#"(document (conditional (directive_start "@if") (parameter "$a") "#,
                r#"(directive "@isset") (parameter "$b") (text "c") (directive_end "@endif")))"#
            )
        );
    }

    #[test]
    fn sections_and_slots_close_with_their_documented_short_forms() {
        assert_eq!(
            outline("@section('a')x@stop"),
            r#"(document (section (directive_start "@section") (parameter "'a'") (text "x") (directive_end "@stop")))"#
        );
        assert_eq!(
            outline("<x-slot:title>x</x-slot>"),
            r#"(document (element (start_tag (tag_name "x-slot:title")) (text "x") (end_tag (tag_name "x-slot"))))"#
        );
    }

    #[test]
    fn a_component_between_attributes_is_an_element_in_the_tag() {
        assert_eq!(
            outline("<div @if($a) <x-icon b=\"c\"/> @endif d>e</div>"),
            concat!(
                r#"(document (element (start_tag (tag_name "div") (directive_start "@if") (parameter "$a") "#,
                r#"(element (self_closing_tag (tag_name "x-icon") (attribute (attribute_name "b") (quoted_attribute_value (attribute_value "c"))))) "#,
                r#"(directive_end "@endif") (attribute (attribute_name "d"))) (text "e") (end_tag (tag_name "div"))))"#
            )
        );
        // The component has no end, so the tag is read again, with an echo that still has its end.
        assert_eq!(
            outline("<a <x-b {{ $c }} {{ d>"),
            outline("<a <y-b {{ $c }} {{ d>").replace("<y-b", "<x-b")
        );
    }

    #[test]
    fn echoes_and_php_blocks_stand_where_an_attribute_would() {
        assert_eq!(
            outline("<li{!! $a !!} @php $b = 1 > 0; @endphp>c</li>"),
            concat!(
                r#"(document (element (start_tag (tag_name "li") (attribute (php_statement (php_only "$a "))) "#,
                r#"(attribute (php_statement (directive_start "@php") (php_only "$b = 1 > 0; ") (directive_end "@endphp")))) "#,
                r#"(text "c") (end_tag (tag_name "li"))))"#
            )
        );
    }

    #[test]
    fn directives_around_attributes_are_not_attributes() {
        assert_eq!(
            outline("<option @if($a > 1) selected @endif>"),
            r#"(document (element (start_tag (tag_name "option") (directive_start "@if") (parameter "$a > 1") (attribute (attribute_name "selected")) (directive_end "@endif"))))"#
        );
    }

    #[test]
    fn echoes_and_php_are_found_in_content_and_attribute_values() {
        assert_eq!(
            outline("<a href='/{{ $id }}'>{!! $b !!}</a>@php $c = 1; @endphp"),
            concat!(
                r#"(document (element (start_tag (tag_name "a") (attribute (attribute_name "href") "#,
                r#"(quoted_attribute_value (attribute_value "/") (php_statement (php_only "$id "))))) "#,
                r#"(php_statement (php_only "$b ")) (end_tag (tag_name "a"))) "#,
                r#"(php_statement (directive_start "@php") (php_only "$c = 1; ") (directive_end "@endphp")))"#
            )
        );
    }

    #[test]
    fn a_mistake_does_not_reach_beyond_its_parent() {
        assert_eq!(
            outline("<div><p>@if($a)x</div>@if($b)y@endif"),
            concat!(
                r#"(document (element (start_tag (tag_name "div")) (element (start_tag (tag_name "p")) "#,
                r#"(directive "@if") (parameter "$a") (text "x")) (end_tag (tag_name "div"))) "#,
                r#"(conditional (directive_start "@if") (parameter "$b") (text "y") (directive_end "@endif")))"#
            )
        );
    }

    /// Cuts a template that uses every construct at every character, and joins the halves of two
    /// cuts, as an unfinished edit does.
    #[test]
    fn unfinished_templates_still_give_a_well_formed_tree() {
        let source = concat!(
            "<!doctype html><!-- é --><x-a :b=\"$c['d']\" {{ $e }} @class(['f' => ')'])/>",
            "@section('g')<p>@if($h)<li class='{{ $i }}'>&amp;ü@else<br>@endif{{-- j --}}@stop",
            "@php $k = '@endphp'; @endphp<?= $l ?>{!! $m !!}<script>n</script>@csrf@@if @o.p</x-a>"
        );
        let cuts = (0..=source.len()).filter(|&at| source.is_char_boundary(at));
        for cut in cuts.collect::<Vec<_>>() {
            let (start, end) = source.split_at(cut);
            for template in [start, end, &format!("{end}{start}")] {
                let nodes = parse(template).nodes;
                for (index, node) in nodes.iter().enumerate() {
                    assert!(template.get(node.range.clone()).is_some(), "{template}");
                    let Some(parent) = node.parent else { continue };
                    let parent_node = &nodes[parent];
                    assert!(
                        parent < index && node.next <= parent_node.next,
                        "{template}"
                    );
                    assert!(
                        parent_node.range.start <= node.range.start
                            && node.range.end <= parent_node.range.end,
                        "{template}"
                    );
                }
            }
        }
    }
}
