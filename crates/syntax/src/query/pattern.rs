//! Compiles the text of a query into steps (`query.c`).
//!
//! A pattern becomes a list of steps, one for each node that it names. A step has the depth of its
//! node, so the steps after it with a higher depth are its children. Alternations and quantifiers
//! add branches: a step can have an alternative, which is the index of another step.

use std::ops::Range;

use frigg_syntax_tables::{FieldId, LanguageTables, Symbol};

use crate::language::{field_id_for_name, subtypes, symbol_for_name, symbol_metadata};
use crate::tree::supertype_bit;

const MAX_STEP_CAPTURE_COUNT: usize = 3;
const MAX_NEGATED_FIELD_COUNT: usize = 8;

/// The depth of the step after the last one of a pattern.
pub(super) const DONE: u16 = u16::MAX;
/// No alternative, or no capture.
pub(super) const NONE: u16 = u16::MAX;
/// The symbol of `_` and `(_)`, which any node matches.
pub(super) const WILDCARD: Symbol = 0;

#[derive(Clone, Copy, Debug)]
#[allow(clippy::struct_excessive_bools)]
pub(super) struct Step {
    pub(super) symbol: Symbol,
    pub(super) supertype: Symbol,
    /// The bit of `supertype` in [`crate::Node::supertypes`].
    pub(super) supertype_bit: u32,
    pub(super) field: FieldId,
    /// The captures, and [`NONE`] after the last one.
    pub(super) captures: [u16; MAX_STEP_CAPTURE_COUNT],
    pub(super) depth: u16,
    /// Another step to try in place of this one. The step of a repetition goes back.
    pub(super) alternative: u16,
    /// Where the fields that the node must not have start in [`Patterns::negated_fields`].
    pub(super) negated_fields: u16,
    pub(super) is_named: bool,
    /// There is an anchor before the step.
    pub(super) is_immediate: bool,
    /// There is an anchor after the step, at the end of its parent.
    pub(super) is_last_child: bool,
    pub(super) is_missing: bool,
    /// The step matches no node. It adds its alternative to the way to the next step.
    pub(super) is_pass_through: bool,
    /// The step matches no node. The way goes on at its alternative.
    pub(super) is_dead_end: bool,
    /// Set only on the repeat step of a quantifier inside an alternation.
    is_inside_alternation: bool,
    /// The alternative is the way past a `?` or `*` that matched nothing. An anchor right after it
    /// then has nothing to be next to.
    pub(super) alternative_is_skip: bool,
    /// A repeat step whose body can match nothing, as in `((a)? (b)?)+`.
    pub(super) can_repeat_nothing: bool,
    /// The step or a child has a capture.
    pub(super) contains_captures: bool,
    /// A match that comes to this step cannot fail any more.
    pub(super) root_pattern_guaranteed: bool,
    /// The siblings from this step on cannot fail.
    pub(super) parent_pattern_guaranteed: bool,
}

impl Step {
    pub(super) fn new(symbol: Symbol, depth: u16, is_immediate: bool) -> Self {
        Self {
            symbol,
            supertype: 0,
            supertype_bit: 0,
            field: 0,
            captures: [NONE; MAX_STEP_CAPTURE_COUNT],
            depth,
            alternative: NONE,
            negated_fields: 0,
            is_named: false,
            is_immediate,
            is_last_child: false,
            is_missing: false,
            is_pass_through: false,
            is_dead_end: false,
            is_inside_alternation: false,
            alternative_is_skip: false,
            can_repeat_nothing: false,
            contains_captures: false,
            root_pattern_guaranteed: false,
            parent_pattern_guaranteed: false,
        }
    }

    pub(super) fn capture_ids(&self) -> impl Iterator<Item = u16> {
        self.captures.into_iter().take_while(|&id| id != NONE)
    }
}

/// A step that the match of a pattern can begin with.
#[derive(Clone, Copy, Debug)]
pub(super) struct Start {
    pub(super) step: u16,
    pub(super) pattern: u16,
    /// The pattern has one root node, and no siblings beside it.
    pub(super) is_rooted: bool,
}

#[derive(Clone, Debug)]
pub(super) struct Pattern {
    /// Where the pattern starts in the text of the query.
    pub(super) offset: usize,
    pub(super) steps: Range<usize>,
    /// The part of [`Patterns::arguments`] for the predicates of the pattern.
    pub(super) arguments: Range<usize>,
}

/// A part of a predicate. The names are indices in [`Patterns::captures`] and
/// [`Patterns::strings`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Argument {
    Capture(u16),
    String(u16),
    /// The end of a predicate.
    End,
}

#[derive(Debug)]
pub(super) struct Patterns {
    pub(super) language: &'static LanguageTables,
    pub(super) steps: Vec<Step>,
    pub(super) patterns: Vec<Pattern>,
    /// First the starts with a wildcard, then the others by their symbols and patterns.
    pub(super) starts: Vec<Start>,
    pub(super) wildcard_start_count: usize,
    /// Lists of fields that end with 0. The first list is empty.
    pub(super) negated_fields: Vec<FieldId>,
    pub(super) arguments: Vec<Argument>,
    pub(super) captures: Names,
    pub(super) strings: Names,
    /// Steps and their places in the text of the query, for errors.
    pub(super) offsets: Vec<(u16, usize)>,
}

/// Different names, in the order in which they first came.
#[derive(Debug, Default)]
pub(super) struct Names(pub(super) Vec<Box<str>>);

impl Names {
    fn find(&self, name: &str) -> Option<u16> {
        // C compares the names up to a zero byte, if they are as long as each other.
        let start = |name: &str| name.split('\0').next().map(str::len);
        let is_same = |other: &str| {
            other.len() == name.len() && start(other) == start(name) && {
                let end = start(name).unwrap_or(0);
                other.as_bytes()[..end] == name.as_bytes()[..end]
            }
        };
        let place = self.0.iter().position(|other| is_same(other))?;
        Some(place as u16)
    }

    fn insert(&mut self, name: &str) -> u16 {
        self.find(name).unwrap_or_else(|| {
            self.0.push(name.into());
            self.0.len() as u16 - 1
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ErrorKind {
    Syntax,
    NodeType,
    Field,
    Capture,
    /// No tree can have such nodes.
    Structure,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct PatternError {
    pub(super) kind: ErrorKind,
    pub(super) offset: usize,
}

/// What [`Compiler::pattern`] read.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Item {
    Pattern,
    /// The `)` or `]` of the parent, which it does not read.
    EndOfParent,
}

/// The place of a pattern in its parents.
#[derive(Clone, Copy)]
struct Place {
    depth: u16,
    is_immediate: bool,
    is_inside_alternation: bool,
}

struct Compiler<'a> {
    text: Text<'a>,
    patterns: Patterns,
}

/// The way past the step at `index`: its alternative, or [`NONE`]. Always a later step.
///
/// A repeat step matches nothing itself, so what follows it comes next. C takes its alternative,
/// which goes back to where the repetition starts. For a repetition that can match nothing, like
/// `((a)?)+`, C then never ends.
pub(super) fn next_alternative(steps: &[Step], index: usize) -> usize {
    let step = &steps[index];
    if step.is_pass_through {
        index + 1
    } else {
        usize::from(step.alternative)
    }
}

impl Patterns {
    /// Reads the patterns, but does not check yet whether a tree can have such nodes.
    pub(super) fn parse(
        language: &'static LanguageTables,
        source: &str,
    ) -> Result<Self, PatternError> {
        let mut compiler = Compiler {
            text: Text::new(source),
            patterns: Self {
                language,
                steps: Vec::new(),
                patterns: Vec::new(),
                starts: Vec::new(),
                wildcard_start_count: 0,
                negated_fields: vec![0],
                arguments: Vec::new(),
                captures: Names::default(),
                strings: Names::default(),
                offsets: Vec::new(),
            },
        };
        compiler.text.skip_space();
        while compiler.text.at < source.len() {
            compiler.top_level_pattern()?;
        }
        Ok(compiler.patterns)
    }

    /// The starts for nodes with this symbol, without those for any node.
    pub(super) fn starts_with(&self, symbol: Symbol) -> impl Iterator<Item = Start> {
        let starts = &self.starts[self.wildcard_start_count..];
        let symbol_of = |start: &Start| self.steps[usize::from(start.step)].symbol;
        let first = starts.partition_point(|start| symbol_of(start) < symbol);
        let is_same = move |start: &Start| symbol_of(start) == symbol;
        starts[first..].iter().copied().take_while(is_same)
    }

    fn add_start(&mut self, start: Start) {
        let symbol_of = |start: &Start| self.steps[usize::from(start.step)].symbol;
        let symbol = symbol_of(&start);
        let index = if symbol == WILDCARD {
            self.wildcard_start_count += 1;
            self.wildcard_start_count - 1
        } else {
            let key = (symbol, start.pattern);
            let others = &self.starts[self.wildcard_start_count..];
            let before = others.partition_point(|other| (symbol_of(other), other.pattern) < key);
            self.wildcard_start_count + before
        };
        self.starts.insert(index, start);
    }

    /// Finds the steps that a match of the pattern can begin with.
    fn add_starts(&mut self, pattern: u16, first: usize) {
        let mut index = first;
        let mut alternative_of_wildcard = NONE;
        loop {
            // A repeat step matches nothing, and the steps it goes back to are done already.
            while self.steps[index].is_pass_through {
                index += 1;
            }
            let mut step = self.steps[index];
            // Few nodes have the symbol of a child, but all match a wildcard. The search looks at
            // the parent when it finds the child.
            if step.symbol == WILDCARD && step.depth == 0 && step.field == 0 {
                let second = self.steps[index + 1];
                if second.symbol != WILDCARD && second.depth == 1 && !second.is_immediate {
                    alternative_of_wildcard = step.alternative;
                    index += 1;
                    step = second;
                }
            }
            let mut later = self.steps[index + 1..].iter();
            let end = later.find(|later| later.is_dead_end || later.depth == step.depth);
            let has_sibling = end.is_some_and(|end| !end.is_dead_end);
            self.add_start(Start {
                step: index as u16,
                pattern,
                is_rooted: step.depth == 0 && !has_sibling,
            });
            if step.alternative != NONE {
                index = usize::from(step.alternative);
            } else if alternative_of_wildcard != NONE {
                index = usize::from(std::mem::replace(&mut alternative_of_wildcard, NONE));
            } else {
                return;
            }
        }
    }

    /// Keeps the repetition of one alternation branch from trying the others.
    ///
    /// A `+` or `*` jumps back to the first step of its branch, and that step's alternative is the
    /// next branch. Such a jump now goes to a copy of the step without an alternative, which
    /// continues after the original. The copies follow the steps of the pattern and its end.
    fn separate_loops_from_branches(&mut self, Range { start, end }: Range<usize>) {
        for index in start..end {
            let step = self.steps[index];
            let target_index = usize::from(step.alternative);
            if !step.is_pass_through || !step.is_inside_alternation || target_index >= index {
                continue;
            }
            let target = self.steps[target_index];
            let branch = usize::from(target.alternative);
            if branch <= target_index || branch >= end {
                continue;
            }
            self.steps[index].alternative = self.steps.len() as u16;
            self.steps.push(Step {
                alternative: NONE,
                ..target
            });
            self.steps.push(Step {
                is_dead_end: true,
                alternative: target_index as u16 + 1,
                ..Step::new(0, target.depth, false)
            });
        }
    }

    /// Whether a repeat step leads back to itself without a node to match.
    fn can_repeat_nothing(&self, repeat_index: usize) -> bool {
        let repeat = &self.steps[repeat_index];
        if !repeat.is_pass_through {
            return false;
        }
        let mut index = usize::from(repeat.alternative);
        while index < repeat_index {
            index = next_alternative(&self.steps, index);
        }
        index == repeat_index
    }

    /// Changes the first step of a pattern and those that can replace it.
    fn for_each_alternative(&mut self, first: usize, mut change: impl FnMut(&mut Step)) {
        let mut index = first;
        while index < self.steps.len() {
            change(&mut self.steps[index]);
            index = next_alternative(&self.steps, index);
        }
    }

    /// The place of a list of fields. Equal lists share one.
    fn add_negated_fields(&mut self, fields: &[FieldId]) -> u16 {
        let mut start = 0;
        for list in self.negated_fields.split_inclusive(|&field| field == 0) {
            if list[..list.len() - 1] == *fields {
                return start as u16;
            }
            start += list.len();
        }
        self.negated_fields.extend_from_slice(fields);
        self.negated_fields.push(0);
        start as u16
    }
}

impl Compiler<'_> {
    fn error<T>(&self, kind: ErrorKind) -> Result<T, PatternError> {
        Self::error_at(kind, self.text.at)
    }

    fn error_at<T>(kind: ErrorKind, offset: usize) -> Result<T, PatternError> {
        Err(PatternError { kind, offset })
    }

    fn steps(&mut self) -> &mut Vec<Step> {
        &mut self.patterns.steps
    }

    /// Not a part of [`Compiler::pattern`], which calls itself: in a debug build, each step that a
    /// function creates takes more of the stack.
    fn add_step(&mut self, symbol: Symbol, place: Place) {
        let step = Step::new(symbol, place.depth, place.is_immediate);
        self.steps().push(step);
    }

    fn top_level_pattern(&mut self) -> Result<(), PatternError> {
        let offset = self.text.at;
        let (first, first_argument) = (self.steps().len(), self.patterns.arguments.len());
        let place = Place {
            depth: 0,
            is_immediate: false,
            is_inside_alternation: false,
        };
        if self.pattern(place)? == Item::EndOfParent {
            return self.error(ErrorKind::Syntax);
        }
        let end = self.steps().len();
        self.steps().push(Step::new(0, DONE, false));
        let number = self.patterns.patterns.len() as u16;
        self.patterns.add_starts(number, first);
        self.patterns.separate_loops_from_branches(first..end);
        for index in first..end {
            self.steps()[index].can_repeat_nothing = self.patterns.can_repeat_nothing(index);
        }
        let pattern = Pattern {
            offset,
            steps: first..end + 1,
            arguments: first_argument..self.patterns.arguments.len(),
        };
        self.patterns.patterns.push(pattern);
        Ok(())
    }

    fn pattern(&mut self, place: Place) -> Result<Item, PatternError> {
        if matches!(self.text.next, ')' | ']') {
            return Ok(Item::EndOfParent);
        }
        let first = self.steps().len();
        let is_known = |&(step, _): &(u16, usize)| usize::from(step) == first;
        if !self.patterns.offsets.last().is_some_and(is_known) {
            self.patterns.offsets.push((first as u16, self.text.at));
        }
        match self.text.next {
            '[' => self.alternation(place)?,
            '(' => {
                self.text.advance();
                self.text.skip_space();
                match self.text.next {
                    '(' | '"' | '[' => self.group(place)?,
                    '.' | '#' => {
                        self.text.advance();
                        self.predicate()?;
                        return Ok(Item::Pattern);
                    }
                    _ => self.node(place)?,
                }
            }
            '_' => {
                self.text.advance();
                self.text.skip_space();
                self.add_step(WILDCARD, place);
            }
            '"' => {
                let symbol = self.anonymous_symbol()?;
                self.add_step(symbol, place);
            }
            _ if self.text.is_in_name() => self.field(place, first)?,
            _ => return self.error(ErrorKind::Syntax),
        }
        self.text.skip_space();
        self.suffixes(place, first)?;
        Ok(Item::Pattern)
    }

    /// `[...]`
    fn alternation(&mut self, place: Place) -> Result<(), PatternError> {
        self.text.advance();
        self.text.skip_space();
        let place = Place {
            is_inside_alternation: true,
            ..place
        };
        let mut branches: Vec<usize> = Vec::new();
        loop {
            let start = self.steps().len();
            if self.pattern(place)? == Item::EndOfParent {
                if self.text.next != ']' || branches.is_empty() {
                    return self.error(ErrorKind::Syntax);
                }
                self.text.advance();
                break;
            }
            branches.push(start);
            // A place for the jump from the end of this branch to the end of the alternation.
            self.add_step(
                0,
                Place {
                    is_immediate: false,
                    ..place
                },
            );
        }
        self.steps().pop();
        self.join_branches(&branches);
        Ok(())
    }

    /// Lets each branch of an alternation go on after the last one, or to the next branch.
    fn join_branches(&mut self, branches: &[usize]) {
        let end = self.steps().len() as u16;
        for pair in branches.windows(2) {
            let (branch, next) = (pair[0], pair[1]);
            self.steps()[branch].alternative = next as u16;
            let jump = &mut self.steps()[next - 1];
            jump.alternative = end;
            jump.is_dead_end = true;
        }
    }

    /// `((...) (...))`, after the first parenthesis.
    fn group(&mut self, mut place: Place) -> Result<(), PatternError> {
        loop {
            if self.text.next == '.' {
                let anchor = self.text.at;
                place.is_immediate = true;
                self.text.advance();
                self.text.skip_space();
                // A group is not a node, so it has no last child to anchor.
                if self.text.next == ')' {
                    return Self::error_at(ErrorKind::Syntax, anchor);
                }
            }
            if self.pattern(place)? == Item::EndOfParent {
                if self.text.next != ')' {
                    return self.error(ErrorKind::Syntax);
                }
                self.text.advance();
                return Ok(());
            }
            place.is_immediate = false;
        }
    }

    /// `(name ...)`, `(_ ...)` or `(MISSING ...)`, after the parenthesis.
    fn node(&mut self, place: Place) -> Result<(), PatternError> {
        let index = self.steps().len();
        self.add_node_step(place)?;
        self.text.skip_space();
        self.children(place, index)
    }

    /// The name of a node, or two for a supertype and its subtype.
    fn add_node_step(&mut self, place: Place) -> Result<(), PatternError> {
        let language = self.patterns.language;
        if !self.text.is_in_name() {
            return self.error(ErrorKind::Syntax);
        }
        let name_offset = self.text.at;
        let name = self.text.name();
        let mut is_missing = false;
        let symbol = match name {
            "_" => WILDCARD,
            "MISSING" => {
                is_missing = true;
                self.text.skip_space();
                match self.text.next {
                    ')' => WILDCARD,
                    '"' => self.anonymous_symbol()?,
                    _ if self.text.is_in_name() => self.named_symbol()?,
                    _ => return self.error(ErrorKind::Syntax),
                }
            }
            name => match symbol_for_name(language, name.as_bytes(), true) {
                0 => return Self::error_at(ErrorKind::NodeType, name_offset),
                symbol => symbol,
            },
        };
        let mut step = Step::new(symbol, place.depth, place.is_immediate);
        step.is_missing = is_missing;
        step.is_named = symbol == WILDCARD;
        if symbol_metadata(language, symbol).supertype {
            step.supertype = symbol;
            step.supertype_bit = supertype_bit(language, symbol);
            step.symbol = WILDCARD;
        }
        if self.text.next == '/' {
            let wrong_structure = Self::error_at(ErrorKind::Structure, name_offset - 1);
            if step.supertype == 0 {
                return wrong_structure;
            }
            self.text.advance();
            step.symbol = match self.text.next {
                // Here the error is at the quote, and not after it.
                '"' => {
                    let offset = self.text.at;
                    let error = |error: PatternError| match error.kind {
                        ErrorKind::NodeType => PatternError { offset, ..error },
                        _ => error,
                    };
                    self.anonymous_symbol().map_err(error)?
                }
                _ if self.text.is_in_name() => self.named_symbol()?,
                _ => return self.error(ErrorKind::Syntax),
            };
            // Grammars of ABI 14 do not list the subtypes.
            if language.abi_version >= 15
                && !subtypes(language, step.supertype).contains(&step.symbol)
            {
                return wrong_structure;
            }
        }
        self.steps().push(step);
        Ok(())
    }

    /// The children of the node of a step, its negated fields and the closing parenthesis.
    fn children(&mut self, place: Place, parent: usize) -> Result<(), PatternError> {
        let mut place = Place {
            depth: place.depth + 1,
            is_immediate: false,
            ..place
        };
        let mut last_child = 0;
        let mut negated_fields: Vec<FieldId> = Vec::new();
        loop {
            if self.text.next == '!' {
                let field = self.negated_field()?;
                if negated_fields.len() < MAX_NEGATED_FIELD_COUNT {
                    negated_fields.push(field);
                }
                continue;
            }
            if self.text.next == '.' {
                place.is_immediate = true;
                self.text.advance();
                self.text.skip_space();
            }
            let child = self.steps().len();
            if self.pattern(place)? == Item::EndOfParent {
                if self.text.next != ')' {
                    return self.error(ErrorKind::Syntax);
                }
                break;
            }
            // A predicate adds no steps.
            last_child = child.min(self.steps().len() - 1);
            place.is_immediate = false;
        }
        if place.is_immediate {
            if last_child == 0 {
                return self.error(ErrorKind::Syntax);
            }
            self.patterns
                .for_each_alternative(last_child, |step| step.is_last_child = true);
        }
        if !negated_fields.is_empty() {
            let list = self.patterns.add_negated_fields(&negated_fields);
            self.steps()[parent].negated_fields = list;
        }
        self.text.advance();
        Ok(())
    }

    /// `!name`
    fn negated_field(&mut self) -> Result<FieldId, PatternError> {
        self.text.advance();
        self.text.skip_space();
        if !self.text.is_in_name() {
            return self.error(ErrorKind::Syntax);
        }
        let offset = self.text.at;
        let name = self.text.name();
        self.text.skip_space();
        match field_id_for_name(self.patterns.language, name.as_bytes()) {
            0 => Self::error_at(ErrorKind::Field, offset),
            field => Ok(field),
        }
    }

    /// `name: ...`
    fn field(&mut self, place: Place, first: usize) -> Result<(), PatternError> {
        let offset = self.text.at;
        let name = self.text.name();
        self.text.skip_space();
        if self.text.next != ':' {
            return Self::error_at(ErrorKind::Syntax, offset);
        }
        self.text.advance();
        self.text.skip_space();
        if self.pattern(place)? == Item::EndOfParent {
            return self.error(ErrorKind::Syntax);
        }
        let field = field_id_for_name(self.patterns.language, name.as_bytes());
        if field == 0 {
            return Self::error_at(ErrorKind::Field, offset);
        }
        self.patterns
            .for_each_alternative(first, |step| step.field = field);
        Ok(())
    }

    /// The quantifiers and captures after a pattern. Several quantifiers act as the one that they
    /// combine to.
    fn suffixes(&mut self, place: Place, first: usize) -> Result<(), PatternError> {
        let (mut can_repeat, mut can_skip) = (false, false);
        loop {
            match self.text.next {
                '+' => can_repeat = true,
                '*' => (can_repeat, can_skip) = (true, true),
                '?' => can_skip = true,
                '@' => {
                    self.text.advance();
                    if !self.text.is_in_name() {
                        return self.error(ErrorKind::Syntax);
                    }
                    let name = self.text.name();
                    self.text.skip_space();
                    let id = self.patterns.captures.insert(name);
                    self.patterns.for_each_alternative(first, |step| {
                        if let Some(free) = step.captures.iter_mut().find(|id| **id == NONE) {
                            *free = id;
                        }
                    });
                    continue;
                }
                _ => break,
            }
            self.text.advance();
            self.text.skip_space();
        }
        let end = self.steps().len();
        if can_repeat {
            self.steps().push(Step {
                is_pass_through: true,
                is_inside_alternation: place.is_inside_alternation,
                alternative: first as u16,
                ..Step::new(WILDCARD, place.depth, false)
            });
        }
        if can_skip {
            // The last alternative of the pattern skips it and the repeat step.
            let skip = self.steps().len() as u16;
            let mut index = first;
            while index < end {
                let next = next_alternative(self.steps(), index);
                let step = &mut self.steps()[index];
                if next >= end && !step.is_pass_through {
                    step.alternative = skip;
                    step.alternative_is_skip = true;
                }
                index = next;
            }
        }
        Ok(())
    }

    /// `(#name? ...)`, after the `#`. The caller gives it a meaning.
    fn predicate(&mut self) -> Result<(), PatternError> {
        if !self.text.is_in_name() {
            return self.error(ErrorKind::Syntax);
        }
        let start = self.text.at;
        self.text.name();
        if !matches!(self.text.next, '?' | '!') {
            return self.error(ErrorKind::Syntax);
        }
        self.text.advance();
        let name = &self.text.source[start..self.text.at];
        let name = self.patterns.strings.insert(name);
        self.patterns.arguments.push(Argument::String(name));
        self.text.skip_space();
        loop {
            let argument = match self.text.next {
                ')' => {
                    self.text.advance();
                    self.text.skip_space();
                    self.patterns.arguments.push(Argument::End);
                    return Ok(());
                }
                '@' => {
                    self.text.advance();
                    if !self.text.is_in_name() {
                        return self.error(ErrorKind::Syntax);
                    }
                    let offset = self.text.at;
                    let name = self.text.name();
                    match self.patterns.captures.find(name) {
                        Some(id) => Argument::Capture(id),
                        None => return Self::error_at(ErrorKind::Capture, offset),
                    }
                }
                '"' => {
                    let string = self.text.string()?;
                    Argument::String(self.patterns.strings.insert(&string))
                }
                _ if self.text.is_in_name() => {
                    let name = self.text.name();
                    Argument::String(self.patterns.strings.insert(name))
                }
                _ => return self.error(ErrorKind::Syntax),
            };
            self.patterns.arguments.push(argument);
            self.text.skip_space();
        }
    }

    fn named_symbol(&mut self) -> Result<Symbol, PatternError> {
        let offset = self.text.at;
        let name = self.text.name();
        match symbol_for_name(self.patterns.language, name.as_bytes(), true) {
            0 => Self::error_at(ErrorKind::NodeType, offset),
            symbol => Ok(symbol),
        }
    }

    fn anonymous_symbol(&mut self) -> Result<Symbol, PatternError> {
        let offset = self.text.at + 1;
        let name = self.text.string()?;
        match symbol_for_name(self.patterns.language, name.as_bytes(), false) {
            0 => Self::error_at(ErrorKind::NodeType, offset),
            symbol => Ok(symbol),
        }
    }
}

/// The text of a query.
struct Text<'a> {
    source: &'a str,
    at: usize,
    /// The character at `at`, or `\0` at the end.
    next: char,
}

impl<'a> Text<'a> {
    fn new(source: &'a str) -> Self {
        let next = source.chars().next().unwrap_or('\0');
        Self {
            source,
            at: 0,
            next,
        }
    }

    /// Goes to the next character. Returns `false` at the end.
    fn advance(&mut self) -> bool {
        if self.at < self.source.len() {
            self.at += self.next.len_utf8();
        }
        let next = self.source[self.at..].chars().next();
        self.next = next.unwrap_or('\0');
        next.is_some()
    }

    fn skip_space(&mut self) {
        loop {
            match self.next {
                '\t'..='\r' | ' ' => {
                    self.advance();
                }
                ';' => while !matches!(self.next, '\0' | '\n') && self.advance() {},
                _ => return,
            }
        }
    }

    fn is_in_name(&self) -> bool {
        self.next.is_ascii_alphanumeric() || matches!(self.next, '_' | '-')
    }

    /// Reads a name. The caller saw its first character.
    fn name(&mut self) -> &'a str {
        let start = self.at;
        loop {
            self.advance();
            if !self.is_in_name() && self.next != '.' {
                return &self.source[start..self.at];
            }
        }
    }

    /// Reads a string in quotes. The caller saw the first quote.
    fn string(&mut self) -> Result<String, PatternError> {
        let start = self.at;
        let mut string = String::new();
        let mut is_escaped = false;
        while self.advance() {
            match self.next {
                next if is_escaped => {
                    is_escaped = false;
                    string.push(match next {
                        'n' => '\n',
                        'r' => '\r',
                        't' => '\t',
                        '0' => '\0',
                        next => next,
                    });
                }
                '\\' => is_escaped = true,
                '"' => {
                    self.advance();
                    return Ok(string);
                }
                '\n' => break,
                next => string.push(next),
            }
        }
        Err(PatternError {
            kind: ErrorKind::Syntax,
            offset: start,
        })
    }
}
