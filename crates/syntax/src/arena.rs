//! The nodes that a parse creates (`subtree.c`).
//!
//! Frigg parses whole files and never edits a tree, so a node stores where it starts and ends in
//! the file. It needs no reference count: the arena keeps all nodes until the parse ends, also
//! those of the versions that the parser gave up. [`crate::tree`] then copies the visible nodes.
//!
//! A node is a run of words:
//!
//! | Word | Token | Parent |
//! |---|---|---|
//! | 0 | symbol and flags | symbol and flags |
//! | 1, 2 | start and end | start and end |
//! | 3 | external scanner state, with [`EXTERNAL`] | number of children |
//! | 4 | | production |
//! | 5 | | number of visible descendants |
//! | 6, 7 | | error cost and dynamic precedence, with [`COST`] |
//! | then | | the children |

use std::cmp::Ordering;
use std::collections::HashMap;

use frigg_syntax_tables::{BUILTIN_SYM_ERROR, LanguageTables, Symbol};

use crate::language::{
    BUILTIN_SYM_ERROR_REPEAT, ERROR_COST_PER_MISSING_TREE, ERROR_COST_PER_RECOVERY,
    ERROR_COST_PER_SKIPPED_CHAR, ERROR_COST_PER_SKIPPED_LINE, ERROR_COST_PER_SKIPPED_TREE,
    alias_sequence,
};
use crate::lines::Lines;
use crate::moves::Moves;

/// The node has a place in the tree that callers see.
pub(crate) const VISIBLE: u16 = 1;
pub(crate) const NAMED: u16 = 1 << 1;
/// The grammar allows the node anywhere, such as a comment.
pub(crate) const EXTRA: u16 = 1 << 2;
/// The parser inserted the token to recover from an error.
pub(crate) const MISSING: u16 = 1 << 3;
/// The external scanner found the token.
pub(crate) const EXTERNAL: u16 = 1 << 4;
/// The node was made from children, although it can have none.
pub(crate) const PARENT: u16 = 1 << 5;
/// The node has an error cost or a dynamic precedence other than 0.
pub(crate) const COST: u16 = 1 << 6;
/// The lexer for keywords accepted the start of the token.
pub(crate) const KEYWORD: u16 = 1 << 7;
/// The external scanner has another state after the token than before it.
pub(crate) const NEW_STATE: u16 = 1 << 8;

const PARENT_WORDS: usize = 6;

/// A comparison of two trees that takes more steps than this looks for the pairs of nodes that
/// earlier ones compared.
const STEPS_BEFORE_LOOKUP: usize = 16;

/// A node of the current parse.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct NodeId(u32);

impl NodeId {
    /// No node: the place in a stack where the parser met an error, or no lookahead.
    pub(crate) const NONE: Self = Self(0);

    #[inline]
    pub(crate) fn is_none(self) -> bool {
        self == Self::NONE
    }
}

/// The places in the arena of the children of a node that a walk has not seen.
#[derive(Clone, Copy)]
pub(crate) struct ChildRange {
    next: u32,
    end: u32,
}

impl ChildRange {
    #[inline]
    pub(crate) fn is_empty(self) -> bool {
        self.next == self.end
    }
}

/// The memory that each array of a parser keeps for the next file.
const KEPT_BYTES: usize = 1 << 20;

/// Empties an array, and gives its memory back if a large file made it large.
pub(crate) fn clear<T>(array: &mut Vec<T>) {
    array.clear();
    array.shrink_to(KEPT_BYTES / size_of::<T>());
}

pub(crate) struct Arena {
    words: Vec<u32>,
    /// The numbers of children that callers see of hidden nodes, as far as an error asked for them.
    /// Each error can ask for the same nodes again.
    visible_child_counts: HashMap<NodeId, u32>,
    /// The hidden nodes of a walk, empty between two walks. Each comes with its count so far and
    /// the place of its parent, which comes first.
    hidden: Vec<(NodeId, u32, usize)>,
    /// The orders of pairs of nodes that a long comparison met. Two versions that go on side by side
    /// ask for the same pairs with each item of a list.
    orders: HashMap<(NodeId, NodeId), Ordering>,
    pub(crate) scanner_states: ScannerStates,
}

/// What a node adds to a stack that holds it, or to its parent.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Totals {
    pub(crate) error_cost: u32,
    pub(crate) node_count: u32,
    pub(crate) dynamic_precedence: i32,
}

impl Totals {
    #[inline]
    pub(crate) fn plus(self, other: Self) -> Self {
        Self {
            error_cost: self.error_cost.wrapping_add(other.error_cost),
            node_count: self.node_count.wrapping_add(other.node_count),
            dynamic_precedence: self
                .dynamic_precedence
                .wrapping_add(other.dynamic_precedence),
        }
    }

    #[inline]
    pub(crate) fn minus(self, other: Self) -> Self {
        Self {
            error_cost: self.error_cost.wrapping_sub(other.error_cost),
            node_count: self.node_count.wrapping_sub(other.node_count),
            dynamic_precedence: self
                .dynamic_precedence
                .wrapping_sub(other.dynamic_precedence),
        }
    }
}

/// A parent without its children.
#[derive(Clone, Copy)]
pub(crate) struct Parent {
    pub(crate) symbol: Symbol,
    pub(crate) flags: u16,
    pub(crate) production: u16,
    pub(crate) start: u32,
    pub(crate) end: u32,
    /// The sums over the children.
    pub(crate) totals: Totals,
}

impl Arena {
    pub(crate) fn new() -> Self {
        Self {
            words: vec![0],
            visible_child_counts: HashMap::new(),
            hidden: Vec::new(),
            orders: HashMap::new(),
            scanner_states: ScannerStates::new(),
        }
    }

    /// Forgets all nodes.
    pub(crate) fn clear(&mut self) {
        clear(&mut self.words);
        self.words.push(0);
        self.visible_child_counts = HashMap::new();
        self.hidden = Vec::new();
        self.orders = HashMap::new();
        self.scanner_states.clear();
    }

    /// The memory that the nodes and the states of the scanner take.
    #[inline]
    pub(crate) fn bytes(&self) -> usize {
        size_of_val(&self.words[..]) + self.scanner_states.bytes.len()
    }

    /// Frees the nodes and the scanner states that none of the given ones needs. The others move, so
    /// the caller has to change its own copies of them.
    pub(crate) fn free_unused(
        &mut self,
        nodes: impl Iterator<Item = NodeId>,
        scanner_states: impl Iterator<Item = u32>,
    ) -> Renames {
        let mut renames = Renames {
            nodes: Moves::new(self.words.len()),
            scanner_states: Moves::new(self.scanner_states.ends.len()),
        };
        // The first word is no node, and state 0 is empty.
        renames.nodes.keep(0, 1);
        renames.scanner_states.keep(0, 1);
        for state in scanner_states {
            renames.scanner_states.keep(state, 1);
        }
        let mut pending: Vec<NodeId> = nodes.collect();
        while let Some(node) = pending.pop() {
            if node.is_none() || !renames.nodes.keep(node.0, self.size(node)) {
                continue;
            }
            renames.scanner_states.keep(self.scanner_state(node), 1);
            pending.extend_from_slice(self.children(node));
        }
        renames.nodes.count();
        renames.scanner_states.count();

        let (mut end, mut new_end) = (1, 1);
        while let Some(node) = renames.nodes.next_used(end) {
            let (first, size) = (node as usize, self.size(NodeId(node)) as usize);
            let flags = self.flags(NodeId(node));
            if flags & PARENT != 0 {
                for child in &mut self.words[first + parent_words(flags)..first + size] {
                    *child = renames.nodes.new_place(*child);
                }
            } else if flags & EXTERNAL != 0 {
                let state = &mut self.words[first + 3];
                *state = renames.scanner_states.new_place(*state);
            }
            self.words.copy_within(first..first + size, new_end);
            new_end += size;
            end = node + size as u32;
        }
        self.words.truncate(new_end);
        let counts = std::mem::take(&mut self.visible_child_counts).into_iter();
        let counts = counts.filter(|(node, _)| renames.nodes.is_used(node.0));
        self.visible_child_counts = counts.map(|(n, count)| (renames.node(n), count)).collect();
        self.orders = HashMap::new();
        self.scanner_states.free_unused(&renames.scanner_states);
        renames
    }

    /// The number of words that a node takes.
    fn size(&self, node: NodeId) -> u32 {
        let flags = self.flags(node);
        if flags & PARENT != 0 {
            parent_words(flags) as u32 + self.word(node, 3)
        } else if flags & EXTERNAL != 0 {
            4
        } else {
            3
        }
    }

    #[inline]
    fn word(&self, node: NodeId, index: usize) -> u32 {
        self.words[node.0 as usize + index]
    }

    #[inline]
    pub(crate) fn symbol(&self, node: NodeId) -> Symbol {
        self.word(node, 0) as Symbol
    }

    #[inline]
    pub(crate) fn flags(&self, node: NodeId) -> u16 {
        (self.word(node, 0) >> 16) as u16
    }

    #[inline]
    pub(crate) fn is_extra(&self, node: NodeId) -> bool {
        self.flags(node) & EXTRA != 0
    }

    #[inline]
    pub(crate) fn start(&self, node: NodeId) -> u32 {
        self.word(node, 1)
    }

    #[inline]
    pub(crate) fn end(&self, node: NodeId) -> u32 {
        self.word(node, 2)
    }

    /// The state of the external scanner after this token.
    pub(crate) fn scanner_state(&self, node: NodeId) -> u32 {
        if self.flags(node) & EXTERNAL == 0 {
            0
        } else {
            self.word(node, 3)
        }
    }

    pub(crate) fn production(&self, node: NodeId) -> u16 {
        if self.flags(node) & PARENT == 0 {
            0
        } else {
            self.word(node, 4) as u16
        }
    }

    fn visible_descendants(&self, node: NodeId) -> u32 {
        if self.flags(node) & PARENT == 0 {
            0
        } else {
            self.word(node, 5)
        }
    }

    pub(crate) fn error_cost(&self, node: NodeId) -> u32 {
        let flags = self.flags(node);
        if flags & MISSING != 0 {
            ERROR_COST_PER_MISSING_TREE + ERROR_COST_PER_RECOVERY
        } else if flags & COST != 0 {
            self.word(node, 6)
        } else {
            0
        }
    }

    pub(crate) fn dynamic_precedence(&self, node: NodeId) -> i32 {
        if self.flags(node) & COST == 0 {
            0
        } else {
            self.word(node, 7).cast_signed()
        }
    }

    /// What the node adds to a stack. The node count measures progress, so it includes the hidden
    /// nodes that hold skipped tokens.
    #[inline]
    pub(crate) fn totals(&self, node: NodeId) -> Totals {
        let flags = self.flags(node);
        if flags & (PARENT | MISSING) == 0 {
            return Totals {
                node_count: u32::from(flags & VISIBLE),
                ..Totals::default()
            };
        }
        let counts = flags & VISIBLE != 0 || self.symbol(node) == BUILTIN_SYM_ERROR_REPEAT;
        Totals {
            error_cost: self.error_cost(node),
            node_count: self.visible_descendants(node) + u32::from(counts),
            dynamic_precedence: self.dynamic_precedence(node),
        }
    }

    pub(crate) fn optional_totals(&self, node: NodeId) -> Totals {
        if node.is_none() {
            Totals::default()
        } else {
            self.totals(node)
        }
    }

    #[inline]
    pub(crate) fn children(&self, node: NodeId) -> &[NodeId] {
        let flags = self.flags(node);
        if flags & PARENT == 0 {
            return &[];
        }
        let count = self.word(node, 3) as usize;
        let first = node.0 as usize + parent_words(flags);
        node_ids(&self.words[first..first + count])
    }

    #[inline]
    pub(crate) fn child_range(&self, node: NodeId) -> ChildRange {
        let flags = self.flags(node);
        if flags & PARENT == 0 {
            return ChildRange { next: 0, end: 0 };
        }
        let next = node.0 + parent_words(flags) as u32;
        ChildRange {
            next,
            end: next + self.word(node, 3),
        }
    }

    #[inline]
    pub(crate) fn next_child(&self, range: &mut ChildRange) -> Option<NodeId> {
        if range.is_empty() {
            return None;
        }
        let child = NodeId(self.words[range.next as usize]);
        range.next += 1;
        Some(child)
    }

    #[inline]
    fn next_id(&self) -> NodeId {
        // The parser rejects a file long before it needs so many words.
        NodeId(u32::try_from(self.words.len()).expect("a parse needs less than 16 GiB"))
    }

    #[inline]
    pub(crate) fn push_token(
        &mut self,
        symbol: Symbol,
        flags: u16,
        (start, end): (u32, u32),
        scanner_state: u32,
    ) -> NodeId {
        let node = self.next_id();
        self.words.extend([head(symbol, flags), start, end]);
        if flags & EXTERNAL != 0 {
            self.words.push(scanner_state);
        }
        node
    }

    /// Copies a token with another symbol or other flags. The parser can use the token again in
    /// another version of the stack, so it must not change.
    pub(crate) fn copy_token(&mut self, token: NodeId, symbol: Symbol, flags: u16) -> NodeId {
        let span = (self.start(token), self.end(token));
        self.push_token(symbol, flags, span, self.scanner_state(token))
    }

    #[inline]
    pub(crate) fn push_parent(
        &mut self,
        parent: Parent,
        children: impl ExactSizeIterator<Item = NodeId>,
    ) -> NodeId {
        let node = self.next_id();
        let Totals {
            error_cost,
            node_count,
            dynamic_precedence,
        } = parent.totals;
        let mut flags = parent.flags | PARENT;
        if error_cost != 0 || dynamic_precedence != 0 {
            flags |= COST;
        }
        self.words.reserve(parent_words(flags) + children.len());
        self.words.extend([
            head(parent.symbol, flags),
            parent.start,
            parent.end,
            children.len() as u32,
            u32::from(parent.production),
            node_count,
        ]);
        if flags & COST != 0 {
            self.words
                .extend([error_cost, dynamic_precedence.cast_unsigned()]);
        }
        self.words.extend(children.map(|child| child.0));
        node
    }

    /// Removes a root. A root after it takes its place. No node has a root as its child, so nobody
    /// asks for what [`Arena::compare`] noted about it.
    pub(crate) fn remove_root(&mut self, root: NodeId) {
        let first = root.0 as usize;
        let end = first + self.size(root) as usize;
        self.words.drain(first..end);
    }

    /// The span of a parent. Without children, it is empty and at `position`.
    pub(crate) fn span(&self, children: &[NodeId], position: u32) -> (u32, u32) {
        match children {
            [] => (position, position),
            [first, .., last] | [first @ last] => (self.start(*first), self.end(*last)),
        }
    }

    /// The totals of a parent of `children` (`ts_subtree_summarize_children`).
    pub(crate) fn summarize(
        &mut self,
        language: &LanguageTables,
        lines: &mut Lines<'_>,
        symbol: Symbol,
        production: u16,
        children: &[NodeId],
    ) -> Totals {
        let is_error = symbol == BUILTIN_SYM_ERROR || symbol == BUILTIN_SYM_ERROR_REPEAT;
        let mut totals = self.sum(language, lines, is_error, production, children);
        if is_error {
            totals.error_cost += extent_cost(lines, self.span(children, 0));
        }
        totals
    }

    /// What each of `children` adds to the totals of its parent.
    pub(crate) fn sum(
        &mut self,
        language: &LanguageTables,
        lines: &mut Lines<'_>,
        is_error: bool,
        production: u16,
        children: &[NodeId],
    ) -> Totals {
        let aliases = alias_sequence(language, production);
        let mut totals = Totals::default();
        let mut structural_index = 0;
        for &child in children {
            let flags = self.flags(child);
            let child_symbol = self.symbol(child);
            totals.dynamic_precedence += self.dynamic_precedence(child);
            totals.node_count += self.visible_descendants(child);
            let is_aliased = flags & EXTRA == 0
                && aliases
                    .get(structural_index)
                    .is_some_and(|&alias| alias != 0);
            totals.node_count += u32::from(is_aliased || flags & VISIBLE != 0);
            totals.error_cost += self.error_cost(child);
            if child_symbol == BUILTIN_SYM_ERROR_REPEAT {
                // This node charges for the extent of the skipped tokens again below.
                totals.error_cost -= extent_cost(lines, self.span(&[child], 0));
            } else if is_error && flags & EXTRA == 0 {
                if flags & VISIBLE != 0 {
                    if child_symbol != BUILTIN_SYM_ERROR || !self.children(child).is_empty() {
                        totals.error_cost += ERROR_COST_PER_SKIPPED_TREE;
                    }
                } else {
                    totals.error_cost +=
                        ERROR_COST_PER_SKIPPED_TREE * self.visible_child_count(language, child);
                }
            }
            structural_index += usize::from(flags & EXTRA == 0);
        }
        totals
    }

    /// The number of children that a caller sees, through hidden nodes.
    fn visible_child_count(&mut self, language: &LanguageTables, node: NodeId) -> u32 {
        if let Some(&count) = self.visible_child_counts.get(&node) {
            return count;
        }
        let mut hidden = std::mem::take(&mut self.hidden);
        hidden.push((node, 0, 0));
        let mut next = 0;
        while let Some(&(node, mut count, _)) = hidden.get(next) {
            let aliases = alias_sequence(language, self.production(node));
            let mut structural_index = 0;
            for &child in self.children(node) {
                let flags = self.flags(child);
                let is_aliased = flags & EXTRA == 0
                    && aliases
                        .get(structural_index)
                        .is_some_and(|&alias| alias != 0);
                if is_aliased || flags & VISIBLE != 0 {
                    count += 1;
                } else if let Some(known) = self.visible_child_counts.get(&child) {
                    count += known;
                } else if flags & PARENT != 0 {
                    hidden.push((child, 0, next));
                }
                structural_index += usize::from(flags & EXTRA == 0);
            }
            hidden[next].1 = count;
            next += 1;
        }
        let mut total = 0;
        while let Some((node, count, parent)) = hidden.pop() {
            self.visible_child_counts.insert(node, count);
            match hidden.get_mut(parent) {
                Some(parent) => parent.1 += count,
                None => total = count,
            }
        }
        self.hidden = hidden;
        total
    }

    /// Whether a stack need not keep both of two trees that end at the same position. Each comes
    /// with the position of the stack node below it.
    pub(crate) fn is_equivalent(&self, left: (NodeId, u32), right: (NodeId, u32)) -> bool {
        let ((left, left_position), (right, right_position)) = (left, right);
        if left == right {
            return true;
        }
        if left.is_none() || right.is_none() || self.symbol(left) != self.symbol(right) {
            return false;
        }
        if self.error_cost(left) > 0 && self.error_cost(right) > 0 {
            return true;
        }
        let size = |node| self.end(node) - self.start(node);
        self.start(left) - left_position == self.start(right) - right_position
            && size(left) == size(right)
            && self.children(left).len() == self.children(right).len()
            && self.is_extra(left) == self.is_extra(right)
            && self
                .scanner_states
                .equal(self.scanner_state(left), self.scanner_state(right))
    }

    /// Orders two arrays of trees by the numbers of trees, and then the first trees that differ by
    /// their symbols and numbers of children (`ts_subtree_compare`). Also returns the number of pairs
    /// of nodes that it looked at.
    pub(crate) fn compare(&mut self, left: &[NodeId], right: &[NodeId]) -> (Ordering, usize) {
        let mut pending = Vec::new();
        // The compared pairs, each with the number of pairs that were pending behind it.
        let mut compared = Vec::new();
        let mut steps = 0;
        let mut children = (left, right);
        let order = loop {
            let (left, right) = children;
            let order = left.len().cmp(&right.len());
            if order.is_ne() {
                break order;
            }
            pending.extend(left.iter().copied().zip(right.iter().copied()).rev());
            // Trees that both parents share are equal.
            let Some(pair) = std::iter::from_fn(|| pending.pop()).find(|(a, b)| a != b) else {
                break Ordering::Equal;
            };
            steps += 1;
            if steps > STEPS_BEFORE_LOOKUP
                && let Some(&order) = self.orders.get(&pair)
            {
                if order.is_ne() {
                    break order;
                }
                children = (&[], &[]);
                continue;
            }
            let order = self.symbol(pair.0).cmp(&self.symbol(pair.1));
            if order.is_ne() {
                break order;
            }
            compared.push((pair, pending.len()));
            children = (self.children(pair.0), self.children(pair.1));
        };
        if steps > STEPS_BEFORE_LOOKUP {
            // The pairs must not take much more memory than the nodes. A pair takes up to 24 bytes.
            if self.orders.len() > self.words.len() / 4 {
                self.orders = HashMap::new();
            }
            // The nodes above the place that decided have its order, and those before it are equal.
            let mut above = pending.len();
            for (pair, behind) in compared.into_iter().rev() {
                let is_above = behind <= above;
                above = above.min(behind);
                self.orders
                    .insert(pair, if is_above { order } else { Ordering::Equal });
            }
        }
        (order, steps)
    }
}

#[inline]
fn head(symbol: Symbol, flags: u16) -> u32 {
    u32::from(symbol) | u32::from(flags) << 16
}

/// The number of words before the children of a parent.
#[inline]
fn parent_words(flags: u16) -> usize {
    if flags & COST == 0 {
        PARENT_WORDS
    } else {
        PARENT_WORDS + 2
    }
}

/// The part of an error's cost for the text that it covers.
pub(crate) fn extent_cost(lines: &mut Lines<'_>, (start, end): (u32, u32)) -> u32 {
    ERROR_COST_PER_RECOVERY
        + ERROR_COST_PER_SKIPPED_CHAR * (end - start)
        + ERROR_COST_PER_SKIPPED_LINE * lines.between(start, end)
}

#[allow(unsafe_code)]
fn node_ids(words: &[u32]) -> &[NodeId] {
    const {
        assert!(size_of::<NodeId>() == size_of::<u32>());
        assert!(align_of::<NodeId>() == align_of::<u32>());
    }
    // SAFETY: `NodeId` holds one `u32` and accepts all its values, and the size and the alignment
    // are the same.
    unsafe { std::slice::from_raw_parts(words.as_ptr().cast(), words.len()) }
}

/// The new names of all nodes and scanner states that [`Arena::free_unused`] kept.
pub(crate) struct Renames {
    nodes: Moves,
    scanner_states: Moves,
}

impl Renames {
    pub(crate) fn node(&self, node: NodeId) -> NodeId {
        NodeId(self.nodes.new_place(node.0))
    }

    pub(crate) fn scanner_state(&self, state: u32) -> u32 {
        self.scanner_states.new_place(state)
    }
}

/// The states of the external scanner that the tokens of a file have.
pub(crate) struct ScannerStates {
    bytes: Vec<u8>,
    /// Where each state ends. State 0 is empty.
    ends: Vec<u32>,
}

impl ScannerStates {
    fn new() -> Self {
        Self {
            bytes: Vec::new(),
            ends: vec![0],
        }
    }

    fn clear(&mut self) {
        clear(&mut self.bytes);
        clear(&mut self.ends);
        self.ends.push(0);
    }

    fn free_unused(&mut self, moves: &Moves) {
        let (mut state, mut count, mut end) = (0, 0, 0);
        while let Some(used) = moves.next_used(state) {
            let start = used
                .checked_sub(1)
                .map_or(0, |before| self.ends[before as usize]);
            let bytes = start as usize..self.ends[used as usize] as usize;
            let length = bytes.len();
            self.bytes.copy_within(bytes, end);
            end += length;
            self.ends[count] = end as u32;
            count += 1;
            state = used + 1;
        }
        self.bytes.truncate(end);
        self.ends.truncate(count);
    }

    pub(crate) fn get(&self, state: u32) -> &[u8] {
        let state = state as usize;
        match state.checked_sub(1) {
            None => &[],
            Some(before) => &self.bytes[self.ends[before] as usize..self.ends[state] as usize],
        }
    }

    pub(crate) fn add(&mut self, bytes: &[u8]) -> u32 {
        self.bytes.extend_from_slice(bytes);
        self.ends.push(self.bytes.len() as u32);
        self.ends.len() as u32 - 1
    }

    #[inline]
    pub(crate) fn equal(&self, left: u32, right: u32) -> bool {
        left == right || self.get(left) == self.get(right)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn push(arena: &mut Arena, symbol: Symbol, children: &[NodeId]) -> NodeId {
        let parent = Parent {
            symbol,
            flags: 0,
            production: 0,
            start: 0,
            end: 0,
            totals: Totals::default(),
        };
        arena.push_parent(parent, children.iter().copied())
    }

    /// The order without the pairs of earlier comparisons.
    fn order(arena: &Arena, left: &[NodeId], right: &[NodeId]) -> Ordering {
        let nodes = left.iter().zip(right);
        nodes.fold(left.len().cmp(&right.len()), |found, (&left, &right)| {
            found
                .then_with(|| arena.symbol(left).cmp(&arena.symbol(right)))
                .then_with(|| order(arena, arena.children(left), arena.children(right)))
        })
    }

    /// Lists that grow side by side, as in two versions of the stack. Each comparison would go down
    /// to the first element again.
    #[test]
    fn a_comparison_uses_the_ones_before_it() {
        for (last_symbol, expected) in [(2, Ordering::Less), (1, Ordering::Equal)] {
            let mut arena = Arena::new();
            let mut left = push(&mut arena, 1, &[]);
            let mut right = push(&mut arena, last_symbol, &[]);
            for _ in 0..1_000 {
                let elements = [push(&mut arena, 3, &[]), push(&mut arena, 3, &[])];
                left = push(&mut arena, 4, &[left, elements[0]]);
                right = push(&mut arena, 4, &[right, elements[1]]);
                let (order, steps) = arena.compare(&[left], &[right]);
                assert_eq!(order, expected);
                assert!(steps < 3 * STEPS_BEFORE_LOOKUP, "{steps} steps");
            }
        }
    }

    #[test]
    fn known_pairs_do_not_change_an_order() {
        let mut state = 1_u32;
        let mut random = |below: usize| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 16) as usize % below
        };
        let mut arena = Arena::new();
        // Lists that mostly grow in the same way, and sometimes start again from another one.
        let mut lists = [NodeId::NONE; 4].map(|_| push(&mut arena, 1, &[]));
        let mut counts = [0; 3];
        for _ in 0..3_000 {
            let is_last = random(2) == 0;
            for list in &mut lists {
                let element = if random(200) == 0 { 3 } else { 2 };
                let element = push(&mut arena, element, &[]);
                let children = if is_last {
                    [*list, element]
                } else {
                    [element, *list]
                };
                *list = push(&mut arena, 1, &children);
            }
            if random(20) == 0 {
                lists[random(4)] = lists[random(4)];
            }
            let (left, right) = (lists[random(4)], lists[random(4)]);
            let (found, _) = arena.compare(&[left], &[right]);
            assert_eq!(found, order(&arena, &[left], &[right]));
            counts[(found as i8 + 1) as usize] += 1;
        }
        assert!(counts.iter().all(|&count| count > 100), "{counts:?}");
    }
}
