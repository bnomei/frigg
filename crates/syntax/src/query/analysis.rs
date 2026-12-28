//! Finds out from the parse table which patterns no tree can match, and which steps cannot fail
//! once a match has come to them (`ts_query__analyze_patterns`).

use std::cmp::Ordering;
use std::sync::atomic::{self, AtomicBool};

use frigg_syntax_tables::{
    BUILTIN_SYM_ERROR, FieldId, LanguageTables, ParseAction, StateId, Symbol,
};

use super::pattern::{Argument, DONE, ErrorKind, NONE, PatternError, Patterns, WILDCARD};
use crate::language::{
    alias_sequence, aliases_for_symbol, field_map, for_each_lookahead, state_is_primary, subtypes,
    symbol_metadata,
};

const MAX_PREDECESSOR_COUNT: usize = 256;
const MAX_STATE_DEPTH: usize = 8;
const MAX_ITERATION_COUNT: usize = 256;

/// A nonterminal that the analysis is inside of.
#[derive(Clone, Copy, Default)]
struct Frame {
    parse_state: StateId,
    symbol: Symbol,
    child_index: u16,
    field: FieldId,
    is_done: bool,
}

/// A way through the grammar: the open nonterminals, and the step that comes next.
#[derive(Clone, Copy, Default)]
struct Way {
    frames: [Frame; MAX_STATE_DEPTH],
    depth: u16,
    step: u16,
    root_symbol: Symbol,
}

/// A place inside a nonterminal: a parse state, and the number of children before it.
#[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
struct Place {
    parse_state: StateId,
    child_index: u8,
    is_done: bool,
    production: u16,
}

/// The places inside one nonterminal.
struct Nonterminal {
    symbol: Symbol,
    start_states: Vec<StateId>,
    places: Vec<Place>,
}

/// What [`Analysis::run`] found out about the children of one node.
#[derive(Default)]
struct Analysis {
    ways: Vec<Way>,
    next_ways: Vec<Way>,
    /// Ways that enter a nonterminal again.
    deeper_ways: Vec<Way>,
    /// The steps that a match can come to when the children end.
    final_steps: Vec<u16>,
    /// Not empty if a match is possible.
    finished_symbols: Vec<Symbol>,
    did_abort: bool,
}

/// Marks the steps that cannot fail, or returns an error for a pattern that no tree can match.
/// After `stop`, no step counts as certain.
pub(super) fn analyze(patterns: &mut Patterns, stop: &AtomicBool) -> Result<(), PatternError> {
    let parents = mark_children(patterns)?;
    let nonterminals = nonterminals(patterns, &parents);
    let mut analysis = Analysis::default();
    for parent in parents {
        let symbol = patterns.steps[parent].symbol;
        if symbol == BUILTIN_SYM_ERROR {
            continue;
        }
        let Some(nonterminal) = find_nonterminal(&nonterminals, symbol) else {
            // The node has no children in the grammar.
            return Err(impossible(patterns, parent + 1));
        };
        analysis.ways.clear();
        analysis.deeper_ways.clear();
        analysis
            .ways
            .extend(nonterminal.start_states.iter().map(|&parse_state| {
                let mut way = Way {
                    depth: 1,
                    step: parent as u16 + 1,
                    root_symbol: symbol,
                    ..Way::default()
                };
                way.frames[0] = Frame {
                    parse_state,
                    symbol,
                    ..Frame::default()
                };
                way
            }));
        analysis.run(patterns, &nonterminals, stop);
        let depth = patterns.steps[parent].depth;
        if analysis.did_abort {
            // Then nothing is certain, but the pattern may match.
            let children = patterns.steps[parent + 1..].iter_mut();
            for step in children.take_while(|step| step.depth > depth && step.depth != DONE) {
                if !step.is_dead_end {
                    step.parent_pattern_guaranteed = false;
                    step.root_pattern_guaranteed = false;
                }
            }
            continue;
        }
        if analysis.finished_symbols.is_empty() {
            // Without a final step, the parent step itself cannot be reached.
            let step = analysis.final_steps.last();
            return Err(impossible(
                patterns,
                step.map_or(parent, |&step| step.into()),
            ));
        }
        for &step in &analysis.final_steps {
            let step = &mut patterns.steps[usize::from(step)];
            if step.depth != DONE && step.depth > depth && !step.is_dead_end {
                step.parent_pattern_guaranteed = false;
                step.root_pattern_guaranteed = false;
            }
        }
    }
    let_predicates_fail(patterns);
    spread_failure(patterns);
    Ok(())
}

fn impossible(patterns: &Patterns, step: usize) -> PatternError {
    let offsets = &patterns.offsets;
    let order = |&(other, _): &(u16, usize)| usize::from(other).cmp(&step);
    let (place, _) = search(offsets, order);
    PatternError {
        kind: ErrorKind::Structure,
        offset: offsets[place.min(offsets.len() - 1)].1,
    }
}

/// Assumes that no child step can fail, and returns the steps with children. Children of a wildcard
/// can be anywhere, so they can always fail.
fn mark_children(patterns: &mut Patterns) -> Result<Vec<usize>, PatternError> {
    let language = patterns.language;
    let mut parents = Vec::new();
    for index in 0..patterns.steps.len() {
        let (before, later) = patterns.steps.split_at_mut(index + 1);
        let step = &mut before[index];
        if step.depth == DONE {
            step.parent_pattern_guaranteed = true;
            step.root_pattern_guaranteed = true;
            continue;
        }
        let is_child =
            |later: &super::pattern::Step| later.depth > step.depth && later.depth != DONE;
        let count = later.iter().take_while(|later| is_child(later)).count();
        let children = &mut later[..count];
        let has_captures = |step: &super::pattern::Step| step.captures[0] != NONE;
        step.contains_captures = has_captures(step) || children.iter().any(has_captures);
        if children.is_empty() {
            continue;
        }
        if step.symbol != WILDCARD {
            for child in children {
                child.root_pattern_guaranteed = true;
                child.parent_pattern_guaranteed = true;
            }
            parents.push(index);
        } else if step.supertype != 0 && language.abi_version >= 15 {
            // Each child of a supertype has to be one of its subtypes.
            let subtypes = subtypes(language, step.supertype);
            for (child_index, child) in children.iter().enumerate() {
                if child.depth == step.depth + 1
                    && child.symbol != WILDCARD
                    && !subtypes.contains(&child.symbol)
                {
                    let child_index = index + 1 + child_index;
                    let mut offsets = patterns.offsets.iter();
                    let is_later = |&&(other, _): &&(u16, usize)| usize::from(other) >= child_index;
                    if let Some(&(_, offset)) = offsets.find(is_later) {
                        return Err(PatternError {
                            kind: ErrorKind::Structure,
                            offset,
                        });
                    }
                }
            }
        }
    }
    Ok(parents)
}

fn find_nonterminal(nonterminals: &[Nonterminal], symbol: Symbol) -> Option<&Nonterminal> {
    let place = nonterminals.binary_search_by_key(&symbol, |nonterminal| nonterminal.symbol);
    Some(&nonterminals[place.ok()?])
}

/// Collects the places inside each node that a pattern gives children, and inside each hidden
/// nonterminal.
fn nonterminals(patterns: &Patterns, parents: &[usize]) -> Vec<Nonterminal> {
    let language = patterns.language;
    let hidden = (language.token_count as Symbol..language.symbol_count as Symbol)
        .filter(|&symbol| !symbol_metadata(language, symbol).visible);
    let mut symbols: Vec<Symbol> = parents
        .iter()
        .map(|&parent| patterns.steps[parent].symbol)
        .chain(hidden)
        .collect();
    symbols.sort_unstable();
    symbols.dedup();
    let mut nonterminals: Vec<Nonterminal> = symbols
        .into_iter()
        .map(|symbol| Nonterminal {
            symbol,
            start_states: Vec::new(),
            places: Vec::new(),
        })
        .collect();

    let mut predecessors = Predecessors::new(language);
    let mut visit = |symbol: Symbol, change: &mut dyn FnMut(&mut Nonterminal)| {
        for alias in aliases_for_symbol(language, symbol) {
            if let Ok(place) = nonterminals.binary_search_by_key(alias, |other| other.symbol) {
                change(&mut nonterminals[place]);
            }
        }
    };
    for state in 1..language.state_count as StateId {
        for_each_lookahead(language, state, |symbol, value| {
            if u32::from(symbol) >= language.token_count {
                if value != state {
                    predecessors.add(value, state);
                }
                if state_is_primary(language, state) {
                    visit(symbol, &mut |nonterminal| {
                        if nonterminal.start_states.last() != Some(&state) {
                            nonterminal.start_states.push(state);
                        }
                    });
                }
                return;
            }
            for action in language.action_list(usize::from(value)).1.iter() {
                match action {
                    ParseAction::Reduce {
                        symbol,
                        child_count,
                        production_id,
                        ..
                    } => visit(symbol, &mut |nonterminal| {
                        let last = nonterminal.places.last();
                        if last.is_none_or(|last| last.parse_state != state) {
                            nonterminal.places.push(Place {
                                parse_state: state,
                                child_index: child_count,
                                is_done: true,
                                production: production_id,
                            });
                        }
                    }),
                    ParseAction::Shift {
                        state: next,
                        extra: false,
                        ..
                    } => predecessors.add(next, state),
                    _ => {}
                }
            }
        });
    }

    // Go back from the end of each production to its start.
    nonterminals.retain(|nonterminal| !nonterminal.places.is_empty());
    let mut pending = Vec::new();
    for Nonterminal { places, .. } in &mut nonterminals {
        pending.clone_from(places);
        while let Some(place) = pending.pop() {
            if place.child_index <= 1 {
                continue;
            }
            for &parse_state in predecessors.of(place.parse_state) {
                let before = Place {
                    parse_state,
                    child_index: place.child_index - 1,
                    is_done: false,
                    production: place.production,
                };
                if let Err(index) = places.binary_search(&before) {
                    places.insert(index, before);
                    pending.push(before);
                }
            }
        }
    }
    nonterminals
}

/// The parse states from which each parse state can follow.
struct Predecessors {
    /// A row for each state: the number of predecessors, and then up to 256 of them.
    rows: Vec<StateId>,
}

impl Predecessors {
    const ROW: usize = MAX_PREDECESSOR_COUNT + 1;

    fn new(language: &LanguageTables) -> Self {
        Self {
            rows: vec![0; language.state_count as usize * Self::ROW],
        }
    }

    fn add(&mut self, state: StateId, predecessor: StateId) {
        let row = &mut self.rows[usize::from(state) * Self::ROW..][..Self::ROW];
        let count = usize::from(row[0]);
        if count == 0 || (count < MAX_PREDECESSOR_COUNT && row[count] != predecessor) {
            row[0] += 1;
            row[count + 1] = predecessor;
        }
    }

    fn of(&self, state: StateId) -> &[StateId] {
        let row = &self.rows[usize::from(state) * Self::ROW..][..Self::ROW];
        &row[1..=usize::from(row[0])]
    }
}

impl Way {
    fn top(&mut self) -> &mut Frame {
        &mut self.frames[usize::from(self.depth.saturating_sub(1))]
    }

    /// How many of the open nonterminals are inside of one with the same symbol.
    fn recursion_depth(&self) -> usize {
        let frames = &self.frames[..usize::from(self.depth)];
        let is_inside_itself = |&index: &usize| {
            let symbol = frames[index].symbol;
            frames[..index].iter().any(|frame| frame.symbol == symbol)
        };
        (0..frames.len()).filter(is_inside_itself).count()
    }

    fn is_inside(&self, symbol: Symbol) -> bool {
        let frames = &self.frames[..usize::from(self.depth)];
        frames.iter().any(|frame| frame.symbol == symbol)
    }

    /// Orders the ways so that those that came the least far are first. This is the order of C,
    /// which is not a total order: a way with fewer frames than the other is always greater.
    fn compare(&self, other: &Self) -> Ordering {
        if self.depth < other.depth {
            return Ordering::Greater;
        }
        for index in 0..usize::from(self.depth) {
            if index >= usize::from(other.depth) {
                return Ordering::Less;
            }
            let key = |way: &Self| {
                let frame = &way.frames[index];
                (
                    frame.child_index,
                    frame.symbol,
                    frame.parse_state,
                    frame.field,
                )
            };
            let order = key(self).cmp(&key(other));
            if order.is_ne() {
                return order;
            }
        }
        self.step.cmp(&other.step)
    }

    fn insert_into(self, ways: &mut Vec<Self>) {
        if let (place, false) = search(ways, |way| way.compare(&self)) {
            ways.insert(place, self);
        }
    }
}

/// A binary search that finds the last of several equal items. It makes the comparisons of C, which
/// matters where the order is not total.
fn search<T>(items: &[T], compare: impl Fn(&T) -> Ordering) -> (usize, bool) {
    let (mut index, mut size) = (0, items.len());
    if size == 0 {
        return (0, false);
    }
    while size > 1 {
        let half = size / 2;
        if compare(&items[index + half]).is_le() {
            index += half;
        }
        size -= half;
    }
    match compare(&items[index]) {
        Ordering::Equal => (index, true),
        Ordering::Less => (index + 1, false),
        Ordering::Greater => (index, false),
    }
}

fn insert_sorted(items: &mut Vec<u16>, item: u16) {
    if let Err(place) = items.binary_search(&item) {
        items.insert(place, item);
    }
}

impl Analysis {
    /// Follows `ways` through the grammar until each one ended.
    fn run(&mut self, patterns: &Patterns, nonterminals: &[Nonterminal], stop: &AtomicBool) {
        let mut recursion_limit = 0;
        let mut final_step_count = 0;
        self.did_abort = false;
        self.final_steps.clear();
        self.finished_symbols.clear();
        for iteration in 0.. {
            if iteration == MAX_ITERATION_COUNT {
                self.did_abort = true;
                return;
            }
            if self.ways.is_empty() {
                // Go deeper into recursive nonterminals only if the last time found new ends.
                if self.deeper_ways.is_empty() || self.final_steps.len() <= final_step_count {
                    return;
                }
                final_step_count = self.final_steps.len();
                recursion_limit += 1;
                std::mem::swap(&mut self.ways, &mut self.deeper_ways);
                continue;
            }
            self.next_ways.clear();
            let ways = std::mem::take(&mut self.ways);
            for (index, way) in ways.iter().enumerate() {
                if stop.load(atomic::Ordering::Relaxed) {
                    self.did_abort = true;
                    return;
                }
                // Those that came the least far go first.
                if let Some(last) = self.next_ways.last() {
                    match way.compare(last) {
                        Ordering::Less => {}
                        Ordering::Equal => {
                            way.insert_into(&mut self.next_ways);
                            continue;
                        }
                        Ordering::Greater => {
                            self.next_ways.extend_from_slice(&ways[index..]);
                            break;
                        }
                    }
                }
                self.follow(patterns, nonterminals, *way, recursion_limit);
            }
            self.ways = std::mem::replace(&mut self.next_ways, ways);
        }
    }

    /// Goes to all places that can follow after one more child.
    fn follow(
        &mut self,
        patterns: &Patterns,
        nonterminals: &[Nonterminal],
        mut way: Way,
        recursion_limit: usize,
    ) {
        let language = patterns.language;
        let top = *way.top();
        let Some(nonterminal) = find_nonterminal(nonterminals, top.symbol) else {
            return;
        };
        for_each_lookahead(language, top.parse_state, |symbol, value| {
            let mut next = Place {
                parse_state: top.parse_state,
                child_index: top.child_index as u8,
                ..Place::default()
            };
            if u32::from(symbol) < language.token_count {
                match language.action_list(usize::from(value)).1.last() {
                    Some(ParseAction::Shift { extra: true, .. }) => {}
                    Some(ParseAction::Shift { state, .. }) => {
                        next.parse_state = state;
                        next.child_index += 1;
                    }
                    _ => return,
                }
            } else {
                next.parse_state = value;
                next.child_index += 1;
            }
            let key = |place: &Place| (place.parse_state, place.child_index);
            let first = nonterminal.places.partition_point(|place| *place < next);
            let places = nonterminal.places[first..].iter();
            for place in places.take_while(|place| key(place) == key(&next)) {
                self.take_child(patterns, way, symbol, *place, recursion_limit);
            }
        });
    }

    /// Goes on after a child with this symbol, if `place` is where the way is then.
    fn take_child(
        &mut self,
        patterns: &Patterns,
        mut way: Way,
        symbol: Symbol,
        place: Place,
        recursion_limit: usize,
    ) {
        let language = patterns.language;
        let step = &patterns.steps[usize::from(way.step)];
        let top = *way.top();
        let is_inside_supertype = step.supertype == 0 || way.is_inside(step.supertype);

        // The production at the end of this way decides the name and the field of the child.
        let aliases = alias_sequence(language, place.production);
        let visible_symbol = match aliases.get(usize::from(top.child_index)) {
            Some(&alias) if alias != 0 => alias,
            _ if language.symbol_metadata[usize::from(symbol)].visible => {
                language.public_symbol_map[usize::from(symbol)]
            }
            _ => 0,
        };
        let mut field = top.field;
        if field == 0 {
            let mut entries = field_map(language, place.production).iter();
            let entry = entries
                .find(|entry| !entry.inherited && u16::from(entry.child_index) == top.child_index);
            field = entry.map_or(0, |entry| entry.field_id);
        }

        let next_top = way.top();
        next_top.child_index = place.child_index.into();
        next_top.parse_state = place.parse_state;
        next_top.is_done |= place.is_done;

        let mut does_match = false;
        if step.symbol == BUILTIN_SYM_ERROR {
            // An error can be anywhere.
            does_match = true;
        } else if visible_symbol != 0 {
            let is_same = if step.symbol == WILDCARD {
                !step.is_named || language.symbol_metadata[usize::from(visible_symbol)].named
            } else {
                step.symbol == visible_symbol
            };
            does_match = is_same && (step.field == 0 || step.field == field) && is_inside_supertype;
        } else if u32::from(symbol) >= language.token_count {
            // The children of a hidden child take its place. A frame at its end is not needed any
            // more.
            if !way.top().is_done {
                if usize::from(way.depth) + 1 >= MAX_STATE_DEPTH {
                    self.did_abort = true;
                    return;
                }
                way.depth += 1;
            }
            *way.top() = Frame {
                parse_state: top.parse_state,
                symbol,
                child_index: 0,
                field,
                is_done: false,
            };
            if way.recursion_depth() > recursion_limit {
                way.insert_into(&mut self.deeper_ways);
                return;
            }
        }
        while way.depth > 0 && way.top().is_done {
            way.depth -= 1;
        }

        let next_step = |way: &Way| &patterns.steps[usize::from(way.step)];
        if does_match {
            // The children of the step have an analysis of their own.
            loop {
                way.step += 1;
                let next = next_step(&way);
                if next.depth == DONE || next.depth <= step.depth {
                    break;
                }
            }
        } else if place.parse_state == top.parse_state {
            return;
        }
        loop {
            // A repetition makes nothing possible that is not possible without it.
            while next_step(&way).is_pass_through {
                way.step += 1;
            }
            let next = next_step(&way);
            if !next.is_dead_end {
                if next.depth != step.depth {
                    insert_sorted(&mut self.finished_symbols, way.root_symbol);
                } else if way.depth == 0 {
                    insert_sorted(&mut self.final_steps, way.step);
                } else {
                    way.insert_into(&mut self.next_ways);
                }
            }
            if !does_match || next.alternative == NONE || next.alternative <= way.step {
                return;
            }
            way.step = next.alternative;
        }
    }
}

/// A predicate can refuse a match. So a step whose capture it reads does not make a match certain.
fn let_predicates_fail(patterns: &mut Patterns) {
    for pattern in &patterns.patterns {
        let arguments = &patterns.arguments[pattern.arguments.clone()];
        for step in &mut patterns.steps[pattern.steps.clone()] {
            if step
                .capture_ids()
                .any(|id| arguments.contains(&Argument::Capture(id)))
            {
                step.root_pattern_guaranteed = false;
            }
        }
    }
}

/// A step that can fail makes the steps before it uncertain, unless a later alternative is certain.
fn spread_failure(patterns: &mut Patterns) {
    let steps = &mut patterns.steps;
    let mut is_done = false;
    while !is_done {
        is_done = true;
        for index in (1..steps.len()).rev() {
            if steps[index].depth == DONE {
                continue;
            }
            let mut is_certain = false;
            let mut next = index;
            while let Some(step) = steps.get(next) {
                if step.root_pattern_guaranteed {
                    is_certain = true;
                    break;
                }
                // Stop where the alternative goes back to the start of a repetition or from a
                // copied step to the original.
                if usize::from(step.alternative) <= next {
                    break;
                }
                next = usize::from(step.alternative);
            }
            let before = &mut steps[index - 1];
            if !is_certain
                && !before.is_dead_end
                && before.depth != DONE
                && before.root_pattern_guaranteed
            {
                before.root_pattern_guaranteed = false;
                is_done = false;
            }
        }
    }
}
