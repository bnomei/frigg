//! Runs a query over a tree (`ts_query_cursor__advance`).
//!
//! The search visits the nodes in order, and keeps a state for each way in which a pattern can
//! still match. A node can bring a state to its next step, split it where the pattern has a branch,
//! or end it. If several states match the same nodes, only the longest match remains.

use std::sync::atomic::{AtomicBool, Ordering};

use frigg_syntax_tables::Symbol;

use super::pattern::{DONE, NONE, Patterns, Start, Step, WILDCARD};
use crate::tree::{Node, Record, Tree};

/// A state without captures.
const NO_CAPTURES: u32 = u32::MAX;
const NO_ID: u32 = u32::MAX;

/// A node and the capture that it has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Captured {
    pub(super) node: u32,
    pub(super) capture: u32,
}

/// A match that is not complete, or waits for its turn.
#[derive(Clone, Copy, Debug)]
#[allow(clippy::struct_excessive_bools)]
pub(super) struct State {
    /// A number that the state gets when a capture is returned. Copies of the state keep it.
    id: u32,
    captures: u32,
    /// The order in which finished states were found.
    order: u32,
    /// How many of the captures `next_capture` returned.
    consumed: u32,
    start_depth: u32,
    step: u16,
    pub(super) pattern: u16,
    /// The next node has to match.
    is_immediate: bool,
    /// Another state may still become a longer match with the captures of this one.
    has_longer_alternatives: bool,
    /// The search began at the child of a wildcard, and still has to look at the parent.
    needs_parent: bool,
    /// The state just skipped a quantifier that had no anchor in front of it, so the anchor of its
    /// next step does not apply.
    skipped_quantifier: bool,
}

/// The captures of all states.
#[derive(Debug, Default)]
pub(super) struct CaptureLists {
    lists: Vec<Vec<Captured>>,
    free: Vec<u32>,
}

impl CaptureLists {
    pub(super) fn get(&self, list: u32) -> &[Captured] {
        self.lists.get(list as usize).map_or(&[], Vec::as_slice)
    }

    fn add(&mut self) -> u32 {
        self.free.pop().unwrap_or_else(|| {
            self.lists.push(Vec::new());
            self.lists.len() as u32 - 1
        })
    }

    fn copy(&mut self, list: u32) -> u32 {
        if list == NO_CAPTURES {
            return NO_CAPTURES;
        }
        let copy = self.add();
        let mut captures = std::mem::take(&mut self.lists[copy as usize]);
        captures.extend_from_slice(self.get(list));
        self.lists[copy as usize] = captures;
        copy
    }

    fn free(&mut self, list: u32) {
        if list != NO_CAPTURES {
            self.lists[list as usize].clear();
            self.free.push(list);
        }
    }
}

pub(super) struct Search<'q, 't> {
    patterns: &'q Patterns,
    /// The kinds of the nodes that a match can begin with.
    start_kinds: &'q [bool],
    /// See [`super::Query::new`].
    stop: &'q AtomicBool,
    pub(super) tree: &'t Tree,
    node: u32,
    depth: u32,
    /// The children of `node` are done.
    is_leaving: bool,
    is_done: bool,
    /// Sorted by start depth, then pattern, and then the first capture.
    states: Vec<State>,
    /// Complete matches. [`Search::next_capture`] keeps the first `heap_size` of them in a binary
    /// heap, so the one with the next capture is at the root.
    finished: Vec<State>,
    heap_size: usize,
    pub(super) captures: CaptureLists,
    next_id: u32,
    next_order: u32,
    /// Steps with `can_repeat_nothing` that the current state went back from.
    repeated: Vec<u16>,
}

/// What the steps of a pattern can ask about a node.
struct Current<'t> {
    node: Node<'t>,
    symbol: Symbol,
    is_named: bool,
    has_later_sibling: bool,
}

impl Current<'_> {
    fn has_later_named_sibling(&self) -> bool {
        std::iter::successors(self.node.next_sibling(), Node::next_sibling)
            .any(|sibling| sibling.is_named())
    }
}

impl<'q, 't> Search<'q, 't> {
    pub(super) fn new(
        patterns: &'q Patterns,
        start_kinds: &'q [bool],
        stop: &'q AtomicBool,
        tree: &'t Tree,
    ) -> Self {
        Self {
            patterns,
            start_kinds,
            stop,
            tree,
            node: 0,
            depth: 0,
            is_leaving: false,
            is_done: false,
            states: Vec::new(),
            finished: Vec::new(),
            heap_size: 0,
            captures: CaptureLists::default(),
            next_id: 0,
            next_order: 0,
            repeated: Vec::new(),
        }
    }

    /// Finds more matches, in the order in which they end. Returns `false` at the end of the tree.
    pub(super) fn next_matches(&mut self, matches: &mut Vec<State>) -> bool {
        for state in matches.drain(..) {
            self.captures.free(state.captures);
        }
        let found = self.advance(false);
        matches.append(&mut self.finished);
        found
    }

    pub(super) fn captures_of(&self, state: &State) -> &[Captured] {
        self.captures.get(state.captures)
    }

    /// Goes on until a match is complete. With `stop_early`, also stops when a match can no longer
    /// fail.
    fn advance(&mut self, stop_early: bool) -> bool {
        let mut did_match = false;
        while !self.is_done && !did_match {
            if self.should_stop() {
                self.is_done = true;
                break;
            }
            did_match = if self.is_leaving {
                self.leave()
            } else {
                self.enter(stop_early)
            };
        }
        if self.is_done {
            for state in self.states.drain(..) {
                self.captures.free(state.captures);
            }
        }
        did_match
    }

    fn should_stop(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    fn record(&self, node: u32) -> &'t Record {
        &self.tree.nodes[node as usize]
    }

    fn finish(&mut self, state: State) {
        let order = self.next_order;
        self.next_order += 1;
        self.finished.push(State { order, ..state });
    }

    /// Leaves a node after its children.
    fn leave(&mut self) -> bool {
        let depth = self.depth;
        let mut did_match = false;
        if !self.states.is_empty() {
            let mut states = std::mem::take(&mut self.states);
            states.retain(|state| {
                let step_depth = self.patterns.steps[usize::from(state.step)].depth;
                if step_depth == DONE {
                    // The match waited for a longer one inside this node.
                    let is_finished = state.start_depth > depth || depth == 0;
                    if is_finished {
                        self.finish(*state);
                        did_match = true;
                    }
                    return !is_finished;
                }
                let can_go_on = state.start_depth + u32::from(step_depth) <= depth;
                if !can_go_on {
                    self.captures.free(state.captures);
                }
                can_go_on
            });
            self.states = states;
        }
        let record = self.record(self.node);
        if self.node == 0 {
            self.is_done = true;
        } else if record.next < self.record(record.parent).next {
            self.node = record.next;
            self.is_leaving = false;
        } else {
            self.node = record.parent;
            self.depth -= 1;
        }
        did_match
    }

    fn enter(&mut self, stop_early: bool) -> bool {
        if self.states.is_empty() {
            // Without a state, only a node that a pattern starts with changes anything.
            let nodes = &self.tree.nodes[self.node as usize..];
            let is_start = |record: &Record| self.start_kinds[record.info.kind()];
            let Some(distance) = nodes.iter().position(is_start) else {
                self.is_done = true;
                return false;
            };
            if distance > 0 {
                // Go up from both nodes to the one that contains both. From the root it would take
                // long in deeply nested code.
                let (mut before, mut above) = (self.node, self.node + distance as u32);
                self.node = above;
                while above > before {
                    above = self.record(above).parent;
                    self.depth += 1;
                }
                while before > above {
                    before = self.record(before).parent;
                    self.depth -= 1;
                }
            }
        }
        let node = self.tree.node(self.node);
        self.add_starts(node);
        let did_match = !self.states.is_empty() && self.visit(node, stop_early);
        if self.record(self.node).next > self.node + 1 {
            self.node += 1;
            self.depth += 1;
        } else {
            self.is_leaving = true;
        }
        did_match
    }

    /// Adds a state for each pattern that can begin with the node.
    fn add_starts(&mut self, node: Node<'t>) {
        let patterns = self.patterns;
        let is_in_error = node
            .parent()
            .is_some_and(|parent| parent.is_error_for_children());
        let wildcards = match node.is_error() {
            true => &[][..],
            false => &patterns.starts[..patterns.wildcard_start_count],
        };
        let can_start = |start: &Start| {
            let step = &patterns.steps[usize::from(start.step)];
            (start.is_rooted || !is_in_error)
                && (step.field == 0 || step.field == node.field_id())
                && (step.supertype == 0 || step.symbol != WILDCARD || node.supertypes() != 0)
        };
        let starts = wildcards
            .iter()
            .copied()
            .chain(patterns.starts_with(node.kind_id()));
        for start in starts.filter(can_start) {
            self.add_state(start);
        }
    }

    fn add_state(&mut self, start: Start) {
        let step_depth = self.patterns.steps[usize::from(start.step)].depth;
        // A pattern that can match nothing also starts at its end. Such a match comes after those
        // that begin with the node.
        let start_depth = if step_depth == DONE {
            self.depth + 1
        } else if let Some(depth) = self.depth.checked_sub(u32::from(step_depth)) {
            depth
        } else {
            // The pattern starts with the parent, and the root has none.
            return;
        };
        let mut index = self.states.len();
        while let Some(previous) = index.checked_sub(1).map(|index| &self.states[index]) {
            if previous.start_depth < start_depth {
                break;
            }
            if previous.start_depth == start_depth {
                if (previous.pattern, previous.step) == (start.pattern, start.step) {
                    return;
                }
                if previous.pattern <= start.pattern {
                    break;
                }
            }
            index -= 1;
        }
        let state = State {
            id: NO_ID,
            captures: NO_CAPTURES,
            order: 0,
            consumed: 0,
            start_depth,
            step: start.step,
            pattern: start.pattern,
            is_immediate: true,
            has_longer_alternatives: false,
            needs_parent: step_depth == 1,
            skipped_quantifier: false,
        };
        self.states.insert(index, state);
    }

    /// Copies a state to the place after it.
    fn copy_state(&mut self, index: usize) {
        let state = self.states[index];
        let captures = self.captures.copy(state.captures);
        self.states.insert(index + 1, State { captures, ..state });
    }

    fn remove_state(&mut self, index: usize) {
        let state = self.states.remove(index);
        self.captures.free(state.captures);
    }

    fn capture(&mut self, index: usize, step: &Step, node: u32) {
        let mut captures = step.capture_ids().peekable();
        if captures.peek().is_none() {
            return;
        }
        let state = &mut self.states[index];
        if state.captures == NO_CAPTURES {
            state.captures = self.captures.add();
        }
        let list = &mut self.captures.lists[state.captures as usize];
        list.extend(captures.map(|capture| Captured {
            node,
            capture: capture.into(),
        }));
    }

    fn visit(&mut self, node: Node<'t>, stop_early: bool) -> bool {
        let current = Current {
            node,
            symbol: node.kind_id(),
            is_named: node.is_named(),
            has_later_sibling: node.next_sibling().is_some(),
        };
        let mut did_match = false;
        let mut index = 0;
        while index < self.states.len() {
            let state = &mut self.states[index];
            state.has_longer_alternatives = false;
            let step_depth = self.patterns.steps[usize::from(state.step)].depth;
            let is_next = state.start_depth + u32::from(step_depth) == self.depth;
            if is_next && step_depth != DONE {
                index += self.step_state(index, &current, stop_early, &mut did_match);
            } else {
                index += 1;
            }
        }
        self.sort_states();
        did_match | self.keep_longest_matches()
    }

    /// Compares the node with the step of a state. Returns the number of states that take its place.
    fn step_state(
        &mut self,
        index: usize,
        current: &Current<'t>,
        stop_early: bool,
        did_match: &mut bool,
    ) -> usize {
        let steps = &self.patterns.steps;
        let state = self.states[index];
        let step = &steps[usize::from(state.step)];
        let (does_match, later_can_match) = self.compare(&state, step, current);
        if !does_match {
            if later_can_match {
                return 1;
            }
            self.remove_state(index);
            return 0;
        }
        let mut count = 1;
        // A later sibling could match too, or be the better choice.
        if later_can_match && (step.contains_captures || self.is_fallible(state.step)) {
            self.copy_state(index);
            count += 1;
        }
        if state.needs_parent {
            // The search began at the child of a wildcard. Now capture the parent.
            let Some(parent) = current.node.parent() else {
                self.remove_state(index);
                return count - 1;
            };
            self.states[index].needs_parent = false;
            let before = steps[..usize::from(state.step)].iter().rev();
            let is_parent =
                |step: &&Step| !step.is_dead_end && !step.is_pass_through && step.depth == 0;
            if let Some(step) = before.clone().find(is_parent) {
                self.capture(index, step, parent.id() as u32);
            }
        }
        self.capture(index, step, current.node.id() as u32);

        let next = &steps[usize::from(state.step) + 1];
        let state = &mut self.states[index];
        state.step += 1;
        // `_` matches nodes without a name, so an anchor after it counts them too.
        state.is_immediate = step.symbol == WILDCARD && !step.is_named && next.is_immediate;
        // Only the step after the skipped quantifier is exempt from its anchor.
        state.skipped_quantifier = false;
        *did_match |= stop_early && next.root_pattern_guaranteed;
        count + self.split(index, current)
    }

    /// Whether the node matches the step, and whether a later sibling could.
    fn compare(&self, state: &State, step: &Step, current: &Current<'t>) -> (bool, bool) {
        let node = current.node;
        let mut does_match = if step.symbol != WILDCARD {
            current.symbol == step.symbol && (!step.is_missing || node.is_missing())
        } else if step.is_missing {
            node.is_missing()
        } else {
            !node.is_error() && (current.is_named || !step.is_named)
        };
        let is_anchored = step.is_immediate && current.is_named && !state.skipped_quantifier;
        let mut later_can_match = current.has_later_sibling && !is_anchored && !state.is_immediate;
        if step.is_last_child && current.has_later_named_sibling() {
            does_match = false;
        }
        if step.supertype != 0 && node.supertypes() & step.supertype_bit == 0 {
            does_match = false;
        }
        if step.field != 0 {
            if step.field == node.field_id() {
                later_can_match &= node.field_continues();
            } else {
                does_match = false;
            }
        }
        if does_match && step.negated_fields != 0 {
            let fields = self.patterns.negated_fields[usize::from(step.negated_fields)..].iter();
            let mut fields = fields.take_while(|&&field| field != 0);
            does_match = fields.all(|&field| node.child_by_field_id(field).is_none());
        }
        (does_match, later_can_match)
    }

    /// Whether the rest of the pattern can still fail after this step matched.
    fn is_fallible(&self, step_index: u16) -> bool {
        let index = usize::from(step_index);
        let step = &self.patterns.steps[index];
        let mut later = self.patterns.steps[index + 1..].iter();
        let next = later
            .find(|step| !step.is_pass_through)
            .expect("a pattern ends with a step that is not a repeat step");
        next.depth != DONE
            && (next.depth > step.depth || (next.depth == step.depth && next.is_immediate))
            && (!next.parent_pattern_guaranteed || step.symbol == WILDCARD)
    }

    /// Splits a state that came to a step with an alternative, and the new states too. Returns the
    /// number of new states.
    fn split(&mut self, first: usize, current: &Current<'t>) -> usize {
        let steps = &self.patterns.steps;
        self.repeated.clear();
        let mut count = 0;
        let mut index = first;
        while index <= first + count {
            let step_index = self.states[index].step;
            let step = &steps[usize::from(step_index)];
            if step.alternative == NONE {
                index += 1;
                continue;
            }
            if step.is_dead_end {
                self.states[index].step = step.alternative;
                continue;
            }
            if step.is_pass_through {
                self.states[index].step += 1;
                // Going back twice from here without a node in between would never end.
                if step.can_repeat_nothing {
                    if self.repeated.contains(&step_index) {
                        continue;
                    }
                    self.repeated.push(step_index);
                }
            }
            // Skipping a quantified last child is only possible if the node that just matched is
            // the last named child.
            let must_be_last = step.alternative_is_skip && step.is_last_child;
            if !(must_be_last && current.has_later_named_sibling()) {
                self.copy_state(index);
                count += 1;
                let next = usize::from(self.states[index].step);
                let copy = &mut self.states[index + 1];
                copy.step = step.alternative;
                copy.is_immediate |= step.is_pass_through;
                if step.alternative_is_skip {
                    if !step.is_immediate {
                        // `Q* . B`: without a Q, B can be anywhere.
                        let target = &steps[usize::from(step.alternative)];
                        copy.skipped_quantifier = target.depth == step.depth;
                    } else if steps[next - 1].depth < step.depth {
                        // `(P . Q* Y)`: without a Q, Y has to be the first child.
                        copy.is_immediate = true;
                    }
                    // `A . Q* . B`: B keeps its own anchor.
                }
            }
            // After a repeat step, the state goes on to the next step before its copy does.
            if !step.is_pass_through {
                index += 1;
            }
        }
        count
    }

    /// Orders the states of one pattern and start depth by their first capture, those without
    /// captures first. So [`Search::keep_longest_matches`] can stop at the first state that begins
    /// after the current one ends.
    fn sort_states(&mut self) {
        if self.states.len() < 2 {
            return;
        }
        let key = |state: &State| {
            let first = self.captures.get(state.captures).first();
            let start = first.map(|first| self.tree.nodes[first.node as usize].start);
            (state.start_depth, state.pattern, start)
        };
        if !self.states.is_sorted_by_key(key) {
            self.states.sort_by_key(key);
        }
    }

    /// Removes the states whose captures another state has too, and finishes the complete matches
    /// that have no longer alternative.
    fn keep_longest_matches(&mut self) -> bool {
        let mut did_match = false;
        let mut index = 0;
        // Many states can take seconds at one node.
        'states: while index < self.states.len() && !self.should_stop() {
            let mut other_index = index + 1;
            while other_index < self.states.len() {
                let (state, other) = (self.states[index], self.states[other_index]);
                if (state.start_depth, state.pattern) != (other.start_depth, other.pattern) {
                    break;
                }
                let left = self.captures.get(state.captures);
                let right = self.captures.get(other.captures);
                // Neither can contain the other once one starts after the other ends, and all
                // later ones start after that.
                if let (Some(last), Some(first)) = (left.last(), right.first())
                    && self.record(first.node).start >= self.record(last.node).end
                {
                    break;
                }
                // Of two states at the same step the one with fewer captures goes, unless it alone
                // may skip nodes.
                let is_same_step = state.step == other.step;
                let (left_contains_right, right_contains_left) = self.compare_captures(left, right);
                if left_contains_right {
                    if is_same_step && (other.is_immediate || !state.is_immediate) {
                        self.remove_state(other_index);
                        continue;
                    }
                    self.states[other_index].has_longer_alternatives = true;
                }
                if right_contains_left {
                    if is_same_step && (state.is_immediate || !other.is_immediate) {
                        self.remove_state(index);
                        continue 'states;
                    }
                    self.states[index].has_longer_alternatives = true;
                }
                other_index += 1;
            }
            let state = self.states[index];
            let is_complete = self.patterns.steps[usize::from(state.step)].depth == DONE;
            if is_complete && !state.has_longer_alternatives {
                self.states.remove(index);
                self.finish(state);
                did_match = true;
            } else {
                index += 1;
            }
        }
        did_match
    }

    /// Whether each of two lists has all captures of the other.
    fn compare_captures(&self, left: &[Captured], right: &[Captured]) -> (bool, bool) {
        let (mut left_contains_right, mut right_contains_left) = (true, true);
        let (mut i, mut j) = (0, 0);
        while let (Some(l), Some(r)) = (left.get(i), right.get(j)) {
            if l == r {
                (i, j) = (i + 1, j + 1);
                continue;
            }
            // The one that comes first in the file, or holds the other, is missing in the other
            // list.
            let place = |captured: &Captured| {
                let record = self.record(captured.node);
                (record.start, std::cmp::Reverse(record.end))
            };
            let order = match l.node == r.node {
                true => std::cmp::Ordering::Equal,
                false => place(l).cmp(&place(r)),
            };
            if order.is_le() {
                right_contains_left = false;
                i += 1;
            }
            if order.is_ge() {
                left_contains_right = false;
                j += 1;
            }
        }
        (
            left_contains_right && j == right.len(),
            right_contains_left && i == left.len(),
        )
    }

    // ---- Captures in the order of the file

    /// Finds the next capture. Returns a copy of its state, and which of the state's captures it is.
    ///
    /// Patterns can overlap, so a match can end after another one that began later. The search waits
    /// until no unfinished match can have an earlier capture.
    pub(super) fn next_capture(&mut self) -> Option<(State, usize)> {
        while !self.should_stop() {
            self.add_to_heap();
            let unfinished = self.first_unfinished();
            let mut comes_first = false;
            while let Some(state) = self.finished.first() {
                let next = self.captures_of(state).get(state.consumed as usize);
                let Some(next) = next.map(|next| self.record(next.node)) else {
                    self.remove_finished(0);
                    continue;
                };
                // C leaves out nodes that end where the range of the search starts. So it never
                // returns an empty node at the start of the file.
                if next.end == 0 {
                    self.finished[0].consumed += 1;
                    self.sift_down(0);
                    continue;
                }
                let place = (next.start, state.pattern);
                comes_first = unfinished.is_none_or(|(other, ..)| place < other);
                break;
            }
            let state = if comes_first {
                Some(&mut self.finished[0])
            } else {
                unfinished
                    .filter(|&(_, is_certain, _)| is_certain)
                    .map(|(_, _, index)| &mut self.states[index])
            };
            if let Some(state) = state {
                if state.id == NO_ID {
                    state.id = self.next_id;
                    self.next_id += 1;
                }
                let result = (*state, state.consumed as usize);
                state.consumed += 1;
                if comes_first {
                    self.sift_down(0);
                }
                return Some(result);
            }
            if !self.advance(true) && self.finished.is_empty() {
                break;
            }
        }
        None
    }

    /// Gives up a match that [`Search::next_capture`] returned a capture of.
    pub(super) fn remove_match(&mut self, state: State) {
        self.add_to_heap();
        let is_same = |other: &State| other.id == state.id;
        if let Some(index) = self.finished.iter().position(is_same) {
            self.remove_finished(index);
        } else if let Some(index) = self.states.iter().position(is_same) {
            self.remove_state(index);
        }
    }

    /// The unfinished state with the first capture that was not returned: the place of the capture,
    /// whether the match is certain, and the index of the state.
    fn first_unfinished(&mut self) -> Option<((u32, u16), bool, usize)> {
        let mut first: Option<((u32, u16), bool, usize)> = None;
        for (index, state) in self.states.iter_mut().enumerate() {
            let captures = self.captures.get(state.captures);
            let mut left = captures
                .get(state.consumed as usize..)
                .unwrap_or_default()
                .iter();
            let nodes = &self.tree.nodes;
            let next = left.find(|next| {
                let is_returned = nodes[next.node as usize].end != 0;
                state.consumed += u32::from(!is_returned);
                is_returned
            });
            let Some(next) = next else { continue };
            let place = (nodes[next.node as usize].start, state.pattern);
            if first.is_none_or(|(other, ..)| place < other) {
                let step = &self.patterns.steps[usize::from(state.step)];
                let is_certain = step.root_pattern_guaranteed && !step.is_immediate;
                first = Some((place, is_certain, index));
            }
        }
        first
    }

    /// The order in the heap: the next capture, then the pattern, then the order in which the
    /// states finished. States whose captures were all returned go last.
    fn heap_key(&self, index: usize) -> (bool, u32, u16, u32) {
        let state = &self.finished[index];
        match self.captures_of(state).get(state.consumed as usize) {
            Some(next) => (
                false,
                self.record(next.node).start,
                state.pattern,
                state.order,
            ),
            None => (true, 0, 0, 0),
        }
    }

    fn add_to_heap(&mut self) {
        while self.heap_size < self.finished.len() {
            self.sift_up(self.heap_size);
            self.heap_size += 1;
        }
    }

    fn sift_up(&mut self, mut index: usize) {
        while index > 0 {
            let parent = (index - 1) / 2;
            if self.heap_key(index) >= self.heap_key(parent) {
                return;
            }
            self.finished.swap(index, parent);
            index = parent;
        }
    }

    fn sift_down(&mut self, mut index: usize) {
        loop {
            let mut smallest = index;
            for child in [2 * index + 1, 2 * index + 2] {
                if child < self.finished.len() && self.heap_key(child) < self.heap_key(smallest) {
                    smallest = child;
                }
            }
            if smallest == index {
                return;
            }
            self.finished.swap(index, smallest);
            index = smallest;
        }
    }

    fn remove_finished(&mut self, index: usize) {
        let state = self.finished.swap_remove(index);
        self.captures.free(state.captures);
        self.heap_size = self.finished.len();
        if index < self.finished.len() {
            // The state that filled the gap may belong further up or down.
            self.sift_up(index);
            self.sift_down(index);
        }
    }
}
