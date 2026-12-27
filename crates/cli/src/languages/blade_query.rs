//! Structural queries over a [`blade_syntax::Tree`](super::blade_syntax::Tree).
//!
//! Accepts the part of the documented Tree-sitter query syntax that Blade callers can use: nested
//! node patterns, sibling groups, alternations, quantifiers, anchors, captures, wildcards, and the
//! `#eq?`, `#match?` and `#any-of?` predicates with their negations. Everything else is an error
//! that names the unsupported part, so a caller never mistakes it for "no matches".

use std::collections::{BTreeSet, HashMap, HashSet};

use regex::Regex;

use super::blade_syntax::{ANONYMOUS_KINDS, NAMED_KINDS, Tree};

/// Bounds the work of one query on one template. Patterns with several unrelated siblings can match
/// in as many ways as there are combinations of siblings.
const MAX_STEPS: usize = 5_000_000;

/// Bounds how deep matching can recurse, whatever the template.
const MAX_PARTS: usize = 200;

/// Captured nodes of one match, as (capture index, node index).
pub(crate) type Captures = Vec<(usize, usize)>;

/// A parsed query.
#[derive(Debug)]
pub(crate) struct Query {
    patterns: Vec<TopLevel>,
    captures: Vec<String>,
}

#[derive(Debug)]
struct TopLevel {
    siblings: Siblings,
    predicates: Vec<Predicate>,
}

#[derive(Debug, Default)]
struct Siblings {
    items: Vec<Item>,
    /// A trailing `.`: nothing named may follow the last item.
    ends_anchored: bool,
}

impl Siblings {
    fn is_quantified(&self) -> bool {
        self.items.iter().any(Item::is_quantified)
    }
}

#[derive(Debug)]
struct Item {
    /// A leading `.`: nothing named may stand between the previous item and this one.
    anchored: bool,
    shape: Shape,
    quantifier: Quantifier,
    captures: Vec<usize>,
}

impl Item {
    fn is_quantified(&self) -> bool {
        self.quantifier != Quantifier::One
            || match &self.shape {
                Shape::Node { children, .. } => children.is_quantified(),
                Shape::Group(siblings) => siblings.is_quantified(),
                Shape::Either(items) => items.iter().any(Item::is_quantified),
            }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Quantifier {
    One,
    Optional,
    Any,
    Some,
}

#[derive(Debug)]
enum Shape {
    Node {
        kind: Kind,
        children: Siblings,
    },
    /// Consecutive siblings in parentheses. A capture on the group names its first node.
    Group(Siblings),
    /// One of several items.
    Either(Vec<Item>),
}

#[derive(Debug, PartialEq, Eq)]
enum Kind {
    Named(String),
    Anonymous(String),
    AnyNamed,
    Any,
}

/// One round of a repetition.
struct Repeated {
    start: usize,
    after: usize,
    captures: Captures,
}

#[derive(Debug)]
struct Predicate {
    capture: usize,
    negated: bool,
    test: Test,
}

#[derive(Debug)]
enum Test {
    EqualsText(Vec<String>),
    EqualsCapture(usize),
    Matches(Regex),
}

impl Query {
    /// Parses a query, or says what is wrong with it and where.
    pub(crate) fn parse(text: &str) -> Result<Self, String> {
        let mut parser = Parser {
            text,
            at: 0,
            parts: 0,
            captures: Vec::new(),
            predicates: Vec::new(),
        };
        let mut patterns = Vec::new();
        loop {
            parser.skip_space();
            if parser.at == text.len() {
                break;
            }
            let item = parser.item(false)?;
            patterns.push(TopLevel {
                siblings: match item {
                    Item {
                        shape: Shape::Group(siblings),
                        quantifier: Quantifier::One,
                        captures,
                        ..
                    } if captures.is_empty() => siblings,
                    item => Siblings {
                        items: vec![item],
                        ends_anchored: false,
                    },
                },
                predicates: std::mem::take(&mut parser.predicates),
            });
        }
        if patterns.is_empty() {
            return Err("the query has no pattern".to_owned());
        }
        Ok(Self {
            patterns,
            captures: parser.captures,
        })
    }

    pub(crate) fn capture_names(&self) -> &[String] {
        &self.captures
    }

    /// Every distinct way the query matches, in document order of the matched nodes. A quantifier
    /// takes as much as it can, so a match whose captures all belong to a larger one is left out.
    pub(crate) fn matches(&self, tree: &Tree, source: &str) -> Result<Vec<Captures>, String> {
        let mut found = Vec::new();
        for pattern in &self.patterns {
            let mut run = Run {
                tree,
                source,
                predicates: &pattern.predicates,
                steps: 0,
                found: BTreeSet::new(),
            };
            for parent in 0..tree.nodes.len() {
                let siblings = tree.children(parent).collect::<Vec<_>>();
                if !siblings.is_empty() {
                    run.top_level(&pattern.siblings, &siblings);
                }
            }
            run.top_level(&pattern.siblings, &[0]);
            if run.steps > MAX_STEPS {
                return Err(
                    "the query matches in too many ways; anchor its siblings with `.` or name a closer parent"
                        .to_owned(),
                );
            }
            if pattern.siblings.is_quantified() {
                found.extend(largest(&run.found));
            } else {
                found.extend(run.found);
            }
        }
        Ok(found)
    }
}

/// Leaves out every match whose captures are a proper part of another match.
fn largest(found: &BTreeSet<Captures>) -> Vec<Captures> {
    let longest = found.iter().map(Vec::len).max();
    let mut with_capture = HashMap::<(usize, usize), Vec<&Captures>>::new();
    for captures in found {
        for &capture in captures {
            with_capture.entry(capture).or_default().push(captures);
        }
    }
    // Captures are in pattern order, so a part has them in the same order as the whole.
    let is_part_of = |part: &Captures, whole: &Captures| {
        let mut rest = whole.iter();
        part.len() < whole.len()
            && part
                .iter()
                .all(|capture| rest.any(|other| other == capture))
    };
    found
        .iter()
        .filter(|captures| {
            // A larger match has all of these captures, so the rarest one leads to it soonest.
            let rarest = captures.iter().map(|capture| &with_capture[capture]);
            Some(captures.len()) == longest
                || rarest
                    .min_by_key(|others| others.len())
                    .is_none_or(|others| !others.iter().any(|other| is_part_of(captures, other)))
        })
        .cloned()
        .collect()
}

/// Siblings at which the next item may start, both ends included.
#[derive(Clone, Copy)]
struct Window {
    from: usize,
    last: usize,
}

impl Window {
    /// The end of the siblings, so the window has no limit.
    const OPEN: usize = usize::MAX;

    fn after(from: usize) -> Self {
        Self {
            from,
            last: Self::OPEN,
        }
    }
}

/// What to do once an item matched and the next one may start in the given window.
type Next<'n, 'a> = &'n mut dyn FnMut(&mut Run<'a>, Window, &mut Captures);

struct Run<'a> {
    tree: &'a Tree,
    source: &'a str,
    predicates: &'a [Predicate],
    steps: usize,
    found: BTreeSet<Captures>,
}

impl<'a> Run<'a> {
    fn top_level(&mut self, pattern: &'a Siblings, siblings: &[usize]) {
        self.items(
            pattern,
            siblings,
            Window::after(0),
            &mut Vec::new(),
            &mut |run, _, captures| {
                if run.predicates_hold(captures) {
                    run.steps += captures.len();
                    run.found.insert(captures.clone());
                }
            },
        );
    }

    /// Calls `next` for every way the pattern matches in a row of siblings.
    fn items(
        &mut self,
        pattern: &'a Siblings,
        siblings: &[usize],
        window: Window,
        captures: &mut Captures,
        next: Next<'_, 'a>,
    ) {
        self.items_from(pattern, 0, siblings, window, captures, next);
    }

    fn items_from(
        &mut self,
        pattern: &'a Siblings,
        index: usize,
        siblings: &[usize],
        window: Window,
        captures: &mut Captures,
        next: Next<'_, 'a>,
    ) {
        if let Some(item) = pattern.items.get(index) {
            return self.item(
                item,
                siblings,
                window,
                captures,
                &mut |run, window, captures| {
                    run.items_from(pattern, index + 1, siblings, window, captures, next);
                },
            );
        }
        // A limited window means that the last quantifier could have taken more.
        let anything_follows = || {
            siblings[window.from..]
                .iter()
                .any(|&node| self.tree.nodes[node].named)
        };
        if window.last == Window::OPEN && !(pattern.ends_anchored && anything_follows()) {
            next(self, window, captures);
        }
    }

    /// Calls `next` for every way one item matches. A quantifier takes as much as it can: `next`
    /// gets a shorter repetition only together with a window that rules out the longer one.
    fn item(
        &mut self,
        item: &'a Item,
        siblings: &[usize],
        window: Window,
        captures: &mut Captures,
        next: Next<'_, 'a>,
    ) {
        let mut end = siblings.len().min(window.last.saturating_add(1));
        if item.anchored
            && let Some(named) = siblings[window.from..]
                .iter()
                .position(|&node| self.tree.nodes[node].named)
        {
            end = end.min(window.from + named + 1);
        }
        let mut first = Window::OPEN;
        let mut taken = BTreeSet::new();
        for start in window.from..end {
            if matches!(item.quantifier, Quantifier::One | Quantifier::Optional) {
                self.shape(
                    item,
                    siblings,
                    start,
                    captures,
                    &mut |run, after, captures| {
                        first = first.min(start);
                        next(run, Window::after(after), captures);
                    },
                );
                continue;
            }
            if taken.contains(&start) {
                continue;
            }
            for round in self.rounds(item, siblings, start) {
                first = first.min(start);
                let run = self.repetition(item, siblings, round);
                let length = captures.len();
                let mut lengths = Vec::with_capacity(run.len());
                for one in &run {
                    taken.insert(one.start);
                    captures.extend(&one.captures);
                    lengths.push(captures.len());
                }
                for (index, one) in run.iter().enumerate().rev() {
                    captures.truncate(lengths[index]);
                    let window = Window {
                        from: one.after,
                        last: run
                            .get(index + 1)
                            .map_or(Window::OPEN, |longer| longer.start),
                    };
                    next(self, window, captures);
                }
                captures.truncate(length);
            }
        }
        if matches!(item.quantifier, Quantifier::Optional | Quantifier::Any) {
            let window = Window {
                from: window.from,
                last: window.last.min(first),
            };
            next(self, window, captures);
        }
    }

    /// The longest repetition that begins with `round`. Rounds follow each other without a gap.
    fn repetition(&mut self, item: &'a Item, siblings: &[usize], round: Repeated) -> Vec<Repeated> {
        let mut run = vec![round];
        while let Some(last) = run.last()
            && last.after < siblings.len()
            && let Some(round) = self.rounds(item, siblings, last.after).into_iter().next()
        {
            run.push(round);
        }
        run
    }

    /// One round of a repetition for every place where the item can end when it starts at `at`.
    /// Matches that end at the same place share a round, which has the captures of all of them.
    fn rounds(&mut self, item: &'a Item, siblings: &[usize], at: usize) -> Vec<Repeated> {
        let mut rounds = Vec::<Repeated>::new();
        let mut ending_at = HashMap::new();
        self.shape(
            item,
            siblings,
            at,
            &mut Vec::new(),
            &mut |run, after, way| {
                run.steps += way.len();
                let round = *ending_at.entry(after).or_insert_with(|| {
                    rounds.push(Repeated {
                        start: at,
                        after,
                        captures: Vec::new(),
                    });
                    rounds.len() - 1
                });
                rounds[round].captures.extend_from_slice(way);
            },
        );
        for round in &mut rounds {
            let mut seen = HashSet::new();
            round.captures.retain(|capture| seen.insert(*capture));
        }
        rounds
    }

    /// Calls `done` with the position after the item for every way it matches exactly at `at`.
    fn shape(
        &mut self,
        item: &'a Item,
        siblings: &[usize],
        at: usize,
        captures: &mut Captures,
        done: &mut dyn FnMut(&mut Self, usize, &mut Captures),
    ) {
        self.steps += 1;
        if self.steps > MAX_STEPS {
            return;
        }
        let node = siblings[at];
        let length = captures.len();
        let only_here = Window { from: at, last: at };
        match &item.shape {
            Shape::Node { kind, children } => {
                if !self.is_kind(node, kind) {
                    return;
                }
                captures.extend(item.captures.iter().map(|&name| (name, node)));
                if children.items.is_empty() {
                    done(self, at + 1, captures);
                } else {
                    let nodes = self.tree.children(node).collect::<Vec<_>>();
                    let window = Window::after(0);
                    self.items(
                        children,
                        &nodes,
                        window,
                        captures,
                        &mut |run, _, captures| {
                            done(run, at + 1, captures);
                        },
                    );
                }
            }
            Shape::Group(group) => {
                captures.extend(item.captures.iter().map(|&name| (name, node)));
                self.items(
                    group,
                    siblings,
                    only_here,
                    captures,
                    &mut |run, window, captures| {
                        done(run, window.from, captures);
                    },
                );
            }
            Shape::Either(items) => {
                for either in items {
                    captures.truncate(length);
                    captures.extend(item.captures.iter().map(|&name| (name, node)));
                    self.item(
                        either,
                        siblings,
                        only_here,
                        captures,
                        &mut |run, window, captures| {
                            if window.last == Window::OPEN {
                                done(run, window.from, captures);
                            }
                        },
                    );
                }
            }
        }
        captures.truncate(length);
    }

    fn is_kind(&self, node: usize, kind: &Kind) -> bool {
        let node = &self.tree.nodes[node];
        match kind {
            // As in Tree-sitter, only `(ERROR)` matches an error.
            Kind::Any => node.kind != "ERROR",
            Kind::AnyNamed => node.named && node.kind != "ERROR",
            Kind::Named(name) => node.named && node.kind == name,
            Kind::Anonymous(name) => !node.named && node.kind == name,
        }
    }

    /// A predicate holds when it holds for every node its capture has in this match.
    fn predicates_hold(&self, captures: &Captures) -> bool {
        let texts = |capture: usize| {
            captures
                .iter()
                .filter(move |(name, _)| *name == capture)
                .map(|&(_, node)| &self.source[self.tree.nodes[node].range.clone()])
        };
        self.predicates.iter().all(|predicate| {
            let passes = |text: &str| match &predicate.test {
                Test::EqualsText(options) => options.iter().any(|option| option == text),
                Test::EqualsCapture(_) => true,
                Test::Matches(regex) => regex.is_match(text),
            };
            if let Test::EqualsCapture(other) = predicate.test {
                return texts(predicate.capture)
                    .zip(texts(other))
                    .all(|(left, right)| (left == right) != predicate.negated);
            }
            texts(predicate.capture).all(|text| passes(text) != predicate.negated)
        })
    }
}

struct Parser<'a> {
    text: &'a str,
    at: usize,
    parts: usize,
    captures: Vec<String>,
    predicates: Vec<Predicate>,
}

impl<'a> Parser<'a> {
    fn error<T>(&self, message: impl std::fmt::Display) -> Result<T, String> {
        let before = &self.text[..self.at];
        let line = before.matches('\n').count() + 1;
        let column = before.rsplit('\n').next().unwrap_or("").chars().count() + 1;
        Err(format!("query error at {line}:{column}: {message}"))
    }

    fn unsupported<T>(&self, part: impl std::fmt::Display) -> Result<T, String> {
        self.error(format_args!("{part} is not supported in Blade queries"))
    }

    fn peek(&self) -> Option<char> {
        self.text[self.at..].chars().next()
    }

    fn eat(&mut self, expected: char) -> bool {
        let found = self.peek() == Some(expected);
        if found {
            self.at += expected.len_utf8();
        }
        found
    }

    fn skip_space(&mut self) {
        while let Some(next) = self.peek() {
            if next == ';' {
                let rest = &self.text[self.at..];
                self.at += rest.find('\n').unwrap_or(rest.len());
            } else if next.is_whitespace() {
                self.at += next.len_utf8();
            } else {
                return;
            }
        }
    }

    fn word(&mut self) -> &'a str {
        let rest = &self.text[self.at..];
        let end = rest
            .find(|next: char| !(next.is_alphanumeric() || matches!(next, '_' | '-' | '.')))
            .unwrap_or(rest.len());
        self.at += end;
        &rest[..end]
    }

    fn string(&mut self) -> Result<String, String> {
        let start = self.at;
        self.at += 1;
        let mut value = String::new();
        while let Some(next) = self.peek() {
            self.at += next.len_utf8();
            match next {
                '"' => return Ok(value),
                '\\' => {
                    let Some(escaped) = self.peek() else { break };
                    self.at += escaped.len_utf8();
                    value.push(match escaped {
                        'n' => '\n',
                        't' => '\t',
                        'r' => '\r',
                        '0' => '\0',
                        other => other,
                    });
                }
                other => value.push(other),
            }
        }
        self.at = start;
        self.error("the string is not closed")
    }

    /// Items up to the closing parenthesis, which is consumed.
    fn siblings(&mut self) -> Result<Siblings, String> {
        let mut siblings = Siblings::default();
        let mut anchored = false;
        loop {
            self.skip_space();
            if self.eat('.') {
                anchored = true;
                continue;
            }
            if self.eat(')') {
                siblings.ends_anchored = anchored;
                return Ok(siblings);
            }
            if self.text[self.at..].starts_with("(#") {
                self.predicate()?;
                continue;
            }
            siblings.items.push(self.item(anchored)?);
            anchored = false;
        }
    }

    fn item(&mut self, anchored: bool) -> Result<Item, String> {
        self.parts += 1;
        if self.parts > MAX_PARTS {
            return self.error(format_args!(
                "a Blade query can have at most {MAX_PARTS} patterns"
            ));
        }
        let shape = self.shape()?;
        let mut item = Item {
            anchored,
            shape,
            quantifier: Quantifier::One,
            captures: Vec::new(),
        };
        loop {
            self.skip_space();
            let quantifier = match self.peek() {
                Some('?') => Quantifier::Optional,
                Some('*') => Quantifier::Any,
                Some('+') => Quantifier::Some,
                Some('@') => {
                    self.at += 1;
                    let name = self.word();
                    if name.is_empty() {
                        return self.error("a capture needs a name after `@`");
                    }
                    item.captures.push(self.capture(name));
                    continue;
                }
                _ => return Ok(item),
            };
            if item.quantifier != Quantifier::One {
                return self.error("a pattern can have only one of `?`, `*` and `+`");
            }
            self.at += 1;
            item.quantifier = quantifier;
        }
    }

    fn capture(&mut self, name: &str) -> usize {
        self.captures
            .iter()
            .position(|known| known == name)
            .unwrap_or_else(|| {
                self.captures.push(name.to_owned());
                self.captures.len() - 1
            })
    }

    fn shape(&mut self) -> Result<Shape, String> {
        let start = self.at;
        match self.peek() {
            Some('"') => {
                let name = self.string()?;
                if !ANONYMOUS_KINDS.contains(&name.as_str()) {
                    self.at = start;
                    return self.error(format_args!("Blade has no token {name:?}"));
                }
                Ok(Shape::Node {
                    kind: Kind::Anonymous(name),
                    children: Siblings::default(),
                })
            }
            Some('[') => {
                self.at += 1;
                let mut items = Vec::new();
                loop {
                    self.skip_space();
                    if self.eat(']') {
                        break;
                    }
                    items.push(self.item(false)?);
                }
                if items.is_empty() {
                    return self.error("an alternation needs at least one pattern");
                }
                Ok(Shape::Either(items))
            }
            Some('(') => {
                self.at += 1;
                self.skip_space();
                match self.peek() {
                    Some(next) if next == '_' || next.is_alphabetic() => self.node(),
                    Some('(' | '[' | '"' | '.') => Ok(Shape::Group(self.siblings()?)),
                    Some('#') => {
                        self.error("a predicate belongs inside the parentheses of its pattern")
                    }
                    _ => self.error("expected a node type"),
                }
            }
            Some('!') => self.unsupported("a negated field"),
            Some(next) if next == '_' || next.is_alphabetic() => {
                let word = self.word();
                if word == "_" {
                    return Ok(Shape::Node {
                        kind: Kind::Any,
                        children: Siblings::default(),
                    });
                }
                let field = self.peek() == Some(':');
                self.at = start;
                if field {
                    self.unsupported(format_args!("the field `{word}:`"))
                } else {
                    self.error(format_args!("write a node type as `({word})`"))
                }
            }
            Some(next) => self.error(format_args!("unexpected `{next}`")),
            None => self.error("the query ends too early"),
        }
    }

    /// A node pattern whose opening parenthesis is already consumed.
    fn node(&mut self) -> Result<Shape, String> {
        let start = self.at;
        let name = self.word();
        if name == "MISSING" {
            self.at = start;
            return self.unsupported("`MISSING`");
        }
        if self.peek() == Some('/') {
            self.at = start;
            return self.unsupported("a supertype with `/`");
        }
        let kind = if name == "_" {
            Kind::AnyNamed
        } else if NAMED_KINDS.contains(&name) {
            Kind::Named(name.to_owned())
        } else {
            self.at = start;
            return self.error(format_args!("Blade has no node type `{name}`"));
        };
        Ok(Shape::Node {
            kind,
            children: self.siblings()?,
        })
    }

    fn predicate(&mut self) -> Result<(), String> {
        let start = self.at;
        self.at += 2;
        let mut name = self.word().to_owned();
        if let Some(mark @ ('?' | '!')) = self.peek() {
            self.at += 1;
            name.push(mark);
        }
        let (test, negated) = match name.strip_prefix("not-") {
            Some(test) => (test, true),
            None => (name.as_str(), false),
        };
        if !matches!(test, "eq?" | "match?" | "any-of?") {
            self.at = start;
            return self.unsupported(format_args!("`#{name}`"));
        }
        self.skip_space();
        if !self.eat('@') {
            return self.error(format_args!("`#{name}` needs a capture first"));
        }
        let capture = self.known_capture()?;
        let mut texts = Vec::new();
        let mut other = None;
        loop {
            self.skip_space();
            match self.peek() {
                Some(')') => break,
                Some('"') => texts.push(self.string()?),
                Some('@') if test == "eq?" && other.is_none() && texts.is_empty() => {
                    self.at += 1;
                    other = Some(self.known_capture()?);
                }
                Some(next) if next == '_' || next.is_alphanumeric() => {
                    texts.push(self.word().to_owned());
                }
                _ => return self.error(format_args!("`#{name}` has an invalid argument")),
            }
        }
        let count = texts.len() + usize::from(other.is_some());
        if count == 0 || (count > 1 && test != "any-of?") {
            return self.error(format_args!("`#{name}` has the wrong number of arguments"));
        }
        self.at += 1;
        let test = match (test, other) {
            (_, Some(other)) => Test::EqualsCapture(other),
            ("match?", None) => match Regex::new(&texts[0]) {
                Ok(regex) => Test::Matches(regex),
                Err(error) => {
                    return self.error(format_args!("`#{name}` has an invalid regex: {error}"));
                }
            },
            _ => Test::EqualsText(texts),
        };
        self.predicates.push(Predicate {
            capture,
            negated,
            test,
        });
        Ok(())
    }

    fn known_capture(&mut self) -> Result<usize, String> {
        let name = self.word();
        match self.captures.iter().position(|known| known == name) {
            Some(capture) => Ok(capture),
            None => self.error(format_args!("no pattern captures `@{name}`")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::blade_syntax;
    use super::*;

    /// The captured texts of every match, such as `a=x b=y`.
    fn run(query: &str, source: &str) -> Vec<String> {
        let query = Query::parse(query).expect("query should parse");
        let tree = blade_syntax::parse(source);
        query
            .matches(&tree, source)
            .expect("query should run")
            .iter()
            .map(|captures| {
                captures
                    .iter()
                    .map(|&(name, node)| {
                        let text = &source[tree.nodes[node].range.clone()];
                        format!("{}={text}", query.capture_names()[name])
                    })
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .collect()
    }

    const TAGS: &str = r#"<a id="1" href="2">x</a><x-b href="3"/>"#;

    #[test]
    fn nested_patterns_alternatives_and_predicates_select_nodes() {
        assert_eq!(
            run(
                r#"[(start_tag (tag_name) @t (attribute (attribute_name) @n (quoted_attribute_value) @v))
                    (self_closing_tag (tag_name) @t (attribute (attribute_name) @n (quoted_attribute_value) @v))]
                   (_ (tag_name) @x (#match? @x "^x-"))
                   (attribute (attribute_name) @o (#not-eq? @o "href"))"#,
                TAGS
            ),
            [
                r#"t=a n=id v="1""#,
                r#"t=a n=href v="2""#,
                r#"t=x-b n=href v="3""#,
                "x=x-b",
                "o=id",
            ]
        );
    }

    #[test]
    fn anchors_require_neighbours() {
        assert_eq!(run("(start_tag . (_) @f)", TAGS), ["f=a"]);
        assert_eq!(run("(start_tag (attribute) @l .)", TAGS), [r#"l=href="2""#]);
        assert_eq!(
            run("(start_tag (tag_name) @t . (attribute) @a)", TAGS),
            [r#"t=a a=id="1""#]
        );
    }

    #[test]
    fn quantifiers_take_as_much_as_they_can() {
        assert_eq!(
            run("(start_tag (tag_name) @t (attribute)* @a)", "<a b c><d>"),
            ["t=a a=b a=c", "t=d"]
        );
        assert_eq!(
            run(
                "(document (comment)+ @c (text) @t)",
                "<!--1--><!--2-->x<!--3-->y"
            ),
            [
                "c=<!--1--> c=<!--2--> t=x",
                "c=<!--1--> c=<!--2--> t=y",
                "c=<!--3--> t=y"
            ]
        );
        assert_eq!(
            run("((text) (php_statement))+ @g", "a{{ 1 }}b{{ 2 }}c"),
            ["g=a g=b"]
        );
    }

    #[test]
    fn unsupported_and_mistaken_queries_name_the_part() {
        for (query, part) in [
            ("(element name: (tag_name) @t)", "the field `name:`"),
            ("(element !name) @t", "a negated field"),
            ("(MISSING) @t", "`MISSING`"),
            ("((text) @t (#lua-match? @t \"a\"))", "`#lua-match?`"),
            ("((text) @t (#set! a \"b\"))", "`#set!`"),
            ("(function_item) @t", "no node type `function_item`"),
            ("(text \"function\") @t", "no token \"function\""),
            ("((text) @t (#eq? @u \"a\"))", "`@u`"),
            ("(text", "ends too early"),
        ] {
            let error = Query::parse(query).expect_err(query);
            assert!(error.contains(part), "{query}: {error}");
        }
    }

    /// Matching must not recurse once per sibling, and must stop when a query explodes.
    #[test]
    fn long_templates_neither_overflow_the_stack_nor_run_forever() {
        let source = "<b>x</b>".repeat(20_000);
        let tree = blade_syntax::parse(&source);
        let all = Query::parse("(document (element)+ @e)").expect("query should parse");
        let matches = all.matches(&tree, &source).expect("query should run");
        assert_eq!(matches.iter().map(Vec::len).collect::<Vec<_>>(), [20_000]);
        let pairs = Query::parse("(document (element) @a (element) @b)").expect("should parse");
        let error = pairs.matches(&tree, &source).expect_err("should stop");
        assert!(error.contains("too many ways"), "{error}");
    }
}
