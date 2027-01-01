//! Whole-tree queries following Tree-sitter 0.26.13 (`query.c` and its Rust binding)
//! for syntax, diagnostics and match order.

mod analysis;
mod pattern;
mod search;
mod texts;

use std::fmt;
use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use regex::bytes::Regex;

use self::pattern::{Argument, ErrorKind, Names, PatternError, Patterns};
use self::search::{Captured, Search, State};
use self::texts::NeededTexts;
use crate::language::{Language, symbol_count};
use crate::tree::{Node, Tree};

/// Compiled patterns for one grammar. Pass [`Query::matches`] and [`Query::captures`]
/// a tree of that grammar and the exact bytes used to parse it. Predicates index
/// those bytes by node range; a shorter source can panic.
#[derive(Debug)]
pub struct Query {
    patterns: Patterns,
    /// The text predicates of each pattern.
    predicates: Box<[Box<[Predicate]>]>,
    /// The kinds of nodes that a match can begin with.
    start_kinds: Box<[bool]>,
    stop: Arc<AtomicBool>,
    needed_texts: NeededTexts,
}

/// A node bound to a query capture. `index` identifies the capture name in
/// [`Query::capture_names`], not the occurrence or the pattern.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Capture<'tree> {
    pub index: usize,
    pub node: Node<'tree>,
}

/// The reason why a query does not compile.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QueryError(String);

impl fmt::Display for QueryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for QueryError {}

/// A condition on the text of the nodes with one capture.
#[derive(Debug)]
struct Predicate {
    capture: u16,
    condition: Condition,
    is_positive: bool,
    /// False for the `any-` variants of `eq?` and `match?`.
    for_all: bool,
}

#[derive(Debug)]
enum Condition {
    /// The nodes with this other capture have the same texts.
    SameAs(u16),
    Is(Box<str>),
    Matches(Regex),
    IsOneOf(Box<[Box<str>]>),
}

impl Query {
    /// Compiles a query for `language`. Setting `stop` can shorten pattern analysis
    /// and end searches early without reporting a cancellation error.
    ///
    /// Each step keeps at most three captures and each node pattern checks at most
    /// eight negated fields. Additional entries are parsed but ignored when matching.
    /// `#set!`, `#is?` and `#is-not?` check argument syntax only. Unknown predicate
    /// functions do not filter matches.
    ///
    /// # Errors
    /// Invalid syntax, malformed built-in predicates, unknown node or field names,
    /// or patterns proven impossible for this grammar.
    pub fn new(
        language: Language,
        source: &str,
        stop: Arc<AtomicBool>,
    ) -> Result<Self, QueryError> {
        let compile = || {
            let mut patterns = Patterns::parse(language.tables, source)?;
            analysis::analyze(&mut patterns, &stop)?;
            Ok(patterns)
        };
        let patterns = compile().map_err(|error| describe(source, error))?;
        let predicates = patterns.patterns.iter().map(|pattern| {
            let row = source[..pattern.offset].matches('\n').count();
            predicates(&patterns, pattern.arguments.clone()).map_err(|message| {
                QueryError(format!(
                    "Query error at {}:1. Invalid predicate: {message}",
                    row + 1
                ))
            })
        });
        let predicates = predicates.collect::<Result<Box<[_]>, _>>()?;
        let mut start_kinds =
            vec![patterns.wildcard_start_count > 0; symbol_count(language.tables)];
        // An error has the kind 0, and does not match a wildcard.
        start_kinds[0] = false;
        for start in &patterns.starts[patterns.wildcard_start_count..] {
            let symbol = usize::from(patterns.steps[usize::from(start.step)].symbol);
            let kind = if symbol < start_kinds.len() {
                symbol
            } else {
                0
            };
            start_kinds[kind] = true;
        }
        Ok(Self {
            needed_texts: NeededTexts::new(&patterns, &predicates),
            patterns,
            predicates,
            start_kinds: start_kinds.into(),
            stop,
        })
    }

    /// Capture names without `@`, in order of first appearance.
    #[must_use]
    pub fn capture_names(&self) -> &[Box<str>] {
        &self.patterns.captures.0
    }

    /// Checks required predicate text before parsing. `false` rules out a match;
    /// `true` still requires a tree search.
    #[must_use]
    pub fn can_match(&self, source: &[u8]) -> bool {
        self.needed_texts.are_in(source)
    }

    /// Groups captures by match in completion order. Read each group with [`Matches::next_match`].
    #[must_use]
    pub fn matches<'a, 'tree>(&'a self, tree: &'tree Tree, source: &'a [u8]) -> Matches<'a, 'tree> {
        Matches {
            query: self,
            source,
            search: self.search(tree),
            found: Vec::new(),
            next: 0,
        }
    }

    /// Yields captures in source order across overlapping matches, rather than
    /// flattening [`Query::matches`] in completion order.
    ///
    /// Like C, this yields captures as soon as a match is certain. Repeated patterns can
    /// therefore yield the same node more than once.
    #[must_use]
    pub fn captures<'a, 'tree>(
        &'a self,
        tree: &'tree Tree,
        source: &'a [u8],
    ) -> Captures<'a, 'tree> {
        Captures {
            query: self,
            source,
            search: self.search(tree),
        }
    }

    fn search<'a, 'tree>(&'a self, tree: &'tree Tree) -> Search<'a, 'tree> {
        Search::new(&self.patterns, &self.start_kinds, &self.stop, tree)
    }

    /// Whether the texts of the captured nodes meet the predicates.
    fn accepts(&self, search: &Search<'_, '_>, state: &State, source: &[u8]) -> bool {
        let captures = search.captures_of(state);
        let predicates = &self.predicates[usize::from(state.pattern)];
        predicates
            .iter()
            .all(|predicate| predicate.accepts(search.tree, captures, source))
    }
}

impl Predicate {
    fn accepts(&self, tree: &Tree, captures: &[Captured], source: &[u8]) -> bool {
        let texts = |capture: u16| {
            captures
                .iter()
                .filter(move |captured| captured.capture == u32::from(capture))
                .map(|captured| &source[tree.node(captured.node).byte_range()])
        };
        let mut nodes = texts(self.capture);
        let mut refuses = |meets: &dyn Fn(&[u8]) -> bool| {
            // As in Tree-sitter's Rust binding, `any-eq?` with a literal and
            // `any-match?` accept even when no captured text satisfies them.
            self.for_all && nodes.any(|text| meets(text) != self.is_positive)
        };
        match &self.condition {
            Condition::Is(expected) => !refuses(&|text| text == expected.as_bytes()),
            Condition::Matches(regex) => !refuses(&|text| regex.is_match(text)),
            Condition::IsOneOf(expected) => {
                !refuses(&|text| expected.iter().any(|expected| text == expected.as_bytes()))
            }
            Condition::SameAs(other) => {
                let mut others = texts(*other);
                loop {
                    match (nodes.next(), others.next()) {
                        (Some(text), Some(other)) => {
                            let is_met = (text == other) == self.is_positive;
                            if is_met != self.for_all {
                                return is_met;
                            }
                        }
                        (text, other) => return text.is_none() && other.is_none(),
                    }
                }
            }
        }
    }
}

/// Matches in completion order, grouped by [`Matches::next_match`].
pub struct Matches<'a, 'tree> {
    query: &'a Query,
    source: &'a [u8],
    search: Search<'a, 'tree>,
    found: Vec<State>,
    next: usize,
}

impl<'tree> Matches<'_, 'tree> {
    /// Borrows the next match's captures until the search reuses their storage.
    pub fn next_match(&mut self) -> Option<impl ExactSizeIterator<Item = Capture<'tree>> + '_> {
        let state = loop {
            let Some(state) = self.found.get(self.next) else {
                self.next = 0;
                if !self.search.next_matches(&mut self.found) {
                    return None;
                }
                continue;
            };
            self.next += 1;
            if self.query.accepts(&self.search, state, self.source) {
                break *state;
            }
        };
        let tree = self.search.tree;
        let captures = self.search.captures_of(&state).iter();
        Some(captures.map(|captured| Capture::new(tree, *captured)))
    }
}

/// Captures in source order across matches, as returned by [`Query::captures`].
pub struct Captures<'a, 'tree> {
    query: &'a Query,
    source: &'a [u8],
    search: Search<'a, 'tree>,
}

impl<'tree> Iterator for Captures<'_, 'tree> {
    type Item = Capture<'tree>;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            let (state, index) = self.search.next_capture()?;
            if self.query.accepts(&self.search, &state, self.source) {
                let captured = self.search.captures_of(&state)[index];
                return Some(Capture::new(self.search.tree, captured));
            }
            self.search.remove_match(state);
        }
    }
}

impl<'tree> Capture<'tree> {
    fn new(tree: &'tree Tree, captured: Captured) -> Self {
        Self {
            index: captured.capture as usize,
            node: tree.node(captured.node),
        }
    }
}

// ---- Predicates

/// Compile text filters and check property arguments without evaluating properties.
fn predicates(patterns: &Patterns, range: Range<usize>) -> Result<Box<[Predicate]>, String> {
    let (names, strings) = (&patterns.captures, &patterns.strings);
    let mut predicates = Vec::new();
    let calls = patterns.arguments[range].split(|&argument| argument == Argument::End);
    for call in calls {
        let [Argument::String(function), arguments @ ..] = call else {
            continue;
        };
        let function = name(strings, *function);
        let (function, is_positive, for_all) = match function {
            "not-eq?" => ("eq?", false, true),
            "any-eq?" => ("eq?", true, false),
            "any-not-eq?" => ("eq?", false, false),
            "not-match?" => ("match?", false, true),
            "any-match?" => ("match?", true, false),
            "any-not-match?" => ("match?", false, false),
            "not-any-of?" => ("any-of?", false, true),
            function => (function, true, true),
        };
        let (capture, condition) = match function {
            "eq?" | "match?" => {
                let [first, second] = arguments else {
                    return Err(format!(
                        "Wrong number of arguments to #{function} predicate. Expected 2, got {}.",
                        arguments.len()
                    ));
                };
                let capture = first_capture(function, strings, *first)?;
                let condition = match *second {
                    Argument::Capture(other) if function == "eq?" => Condition::SameAs(other),
                    Argument::Capture(other) => {
                        return Err(format!(
                            "Second argument to #match? predicate must be a literal. Got capture @{}.",
                            name(names, other)
                        ));
                    }
                    argument => {
                        let text = string(strings, argument);
                        if function == "eq?" {
                            Condition::Is(text.into())
                        } else {
                            let regex = Regex::new(text);
                            Condition::Matches(
                                regex.map_err(|_| format!("Invalid regex '{text}'"))?,
                            )
                        }
                    }
                };
                (capture, condition)
            }
            "any-of?" => {
                let [first, values @ ..] = arguments else {
                    return Err(
                        "Wrong number of arguments to #any-of? predicate. Expected at least 1, got 0."
                            .to_owned(),
                    );
                };
                let capture = first_capture(function, strings, *first)?;
                let values = values.iter().map(|&value| match value {
                    Argument::Capture(other) => Err(format!(
                        "Arguments to #any-of? predicate must be literals. Got capture @{}.",
                        name(names, other)
                    )),
                    value => Ok(string(strings, value).into()),
                });
                (
                    capture,
                    Condition::IsOneOf(values.collect::<Result<_, _>>()?),
                )
            }
            "set!" | "is?" | "is-not?" => {
                check_property(function, names, strings, arguments)?;
                continue;
            }
            _ => continue,
        };
        predicates.push(Predicate {
            capture,
            condition,
            is_positive,
            for_all,
        });
    }
    Ok(predicates.into())
}

fn name(names: &Names, index: u16) -> &str {
    &names.0[usize::from(index)]
}

fn string(strings: &Names, argument: Argument) -> &str {
    match argument {
        Argument::String(index) => name(strings, index),
        Argument::Capture(_) | Argument::End => "",
    }
}

fn first_capture(function: &str, strings: &Names, argument: Argument) -> Result<u16, String> {
    match argument {
        Argument::Capture(capture) => Ok(capture),
        other => Err(format!(
            "First argument to #{function} predicate must be a capture name. Got literal \"{}\".",
            string(strings, other)
        )),
    }
}

/// Checks the arguments of a predicate that sets or tests a property: a key, and then perhaps a
/// value, and a capture anywhere.
fn check_property(
    function: &str,
    names: &Names,
    strings: &Names,
    arguments: &[Argument],
) -> Result<(), String> {
    if arguments.is_empty() || arguments.len() > 3 {
        return Err(format!(
            "Wrong number of arguments to {function} predicate. Expected 1 to 3, got {}.",
            arguments.len()
        ));
    }
    let (mut captures, mut values) = (0, 0);
    for &argument in arguments {
        if let Argument::Capture(capture) = argument {
            captures += 1;
            if captures > 1 {
                return Err(format!(
                    "Invalid arguments to {function} predicate. Unexpected second capture name @{}",
                    name(names, capture)
                ));
            }
        } else {
            values += 1;
            if values > 2 {
                return Err(format!(
                    "Invalid arguments to {function} predicate. Unexpected third argument @{}",
                    string(strings, argument)
                ));
            }
        }
    }
    if values == 0 {
        return Err(format!(
            "Invalid arguments to {function} predicate. Missing key argument"
        ));
    }
    Ok(())
}

// ---- Messages

fn describe(source: &str, PatternError { kind, offset }: PatternError) -> QueryError {
    // The binding of C does not count the `\r` of a line that ends with `\r\n`.
    let (mut row, mut line_start, mut line_with_error) = (0, 0, None);
    for line in source.lines() {
        let next = line_start + line.len() + 1;
        if next > offset {
            line_with_error = Some(line);
            break;
        }
        line_start = next;
        row += 1;
    }
    let column = offset - line_start;
    let title = match kind {
        ErrorKind::Syntax => "Invalid syntax:\n",
        ErrorKind::Structure => "Impossible pattern:\n",
        ErrorKind::NodeType => "Invalid node type ",
        ErrorKind::Field => "Invalid field name ",
        ErrorKind::Capture => "Invalid capture name ",
    };
    let message = match kind {
        ErrorKind::Syntax | ErrorKind::Structure => match line_with_error {
            Some(line) => format!("{line}\n{}^", " ".repeat(column)),
            None => "Unexpected EOF".to_owned(),
        },
        ErrorKind::NodeType | ErrorKind::Field | ErrorKind::Capture => {
            format!("\"{}\"", name_at(source, offset))
        }
    };
    QueryError(format!(
        "Query error at {}:{}. {title}{message}",
        row + 1,
        column + 1
    ))
}

/// The name at an offset, or the rest of the string if the offset is after a quote.
fn name_at(source: &str, offset: usize) -> &str {
    let rest = &source[offset..];
    let end = if source[..offset].ends_with('"') {
        let mut is_escaped = false;
        rest.find(|next| {
            let is_end = next == '"' && !is_escaped;
            is_escaped = next == '\\' && !is_escaped;
            is_end
        })
    } else {
        rest.find(|next: char| !next.is_alphanumeric() && next != '_' && next != '-')
    };
    &rest[..end.unwrap_or(rest.len())]
}
