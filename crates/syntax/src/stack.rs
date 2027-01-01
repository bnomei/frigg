//! Graph-structured parse stack (`stack.c`). Versions share prefixes and merge compatible
//! heads at the same input position, retaining links to distinct paths.
//!
//! A single version can reduce its contiguous suffix in place. Cumulative totals at the
//! boundaries give the contribution of the entire suffix without summing each tree.

use frigg_syntax_tables::{BUILTIN_SYM_ERROR, StateId};

use crate::arena::{Arena, EXTRA, NodeId, Parent, Renames, Totals, clear};
use crate::language::{ERROR_COST_PER_RECOVERY, ERROR_STATE};
use crate::moves::Moves;

const MAX_LINK_COUNT: usize = 8;
const MAX_ITERATOR_COUNT: usize = 64;
/// Charge tree copies and summary comparisons in units of stack traversal steps.
const TREES_PER_STEP: usize = 16;
const ENTRIES_PER_STEP: usize = 8;

/// The first node, which has no link.
const BASE: u32 = 0;
const START_STATE: StateId = 1;

#[derive(Clone, Copy)]
struct Link {
    node: u32,
    tree: NodeId,
}

#[derive(Clone, Copy)]
pub(crate) struct StackNode {
    /// The first link: the node below and the tree between them.
    below: u32,
    pub(crate) tree: NodeId,
    pub(crate) position: u32,
    pub(crate) totals: Totals,
    pub(crate) state: StateId,
    link_count: u8,
    /// Whether the tree of the first link is an extra.
    pub(crate) is_extra: bool,
    /// The place of the other links, if there are any.
    more_links: u32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Status {
    Active,
    Paused,
    Halted,
}

struct Head {
    node: u32,
    node_count_at_last_error: u32,
    /// The state of the external scanner after the last external token.
    scanner_state: u32,
    status: Status,
    lookahead_when_paused: NodeId,
    summary: Vec<SummaryEntry>,
}

/// A state below an error, where the parser may go on.
#[derive(Clone, Copy)]
pub(crate) struct SummaryEntry {
    pub(crate) position: u32,
    pub(crate) depth: u32,
    pub(crate) state: StateId,
}

/// The trees that a version popped, from the lowest to the highest.
pub(crate) struct Slice {
    pub(crate) version: usize,
    pub(crate) trees: Vec<NodeId>,
}

struct Path {
    node: u32,
    trees: Vec<NodeId>,
    count: u32,
}

/// A path from the top of a version to the first node.
#[derive(Clone)]
pub(crate) struct WholePath {
    /// The last node that it reached.
    node: u32,
    /// Store link choices only at forks; single-link chains need no path storage.
    links: Vec<u8>,
    tree_count: usize,
}

impl WholePath {
    /// Goes on over a link, with its number if the node has several.
    fn follow(&mut self, link: Link, number: Option<u8>) {
        self.links.extend(number);
        self.node = link.node;
        self.tree_count += usize::from(!link.tree.is_none());
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Continue,
    Stop,
    PopAndStop,
}

pub(crate) struct Stack {
    nodes: Vec<StackNode>,
    links: Vec<[Link; MAX_LINK_COUNT - 1]>,
    heads: Vec<Head>,
    /// With one version, nodes from here on are contiguous and their predecessors' totals
    /// have not changed since each node was pushed.
    mark: u32,
    /// The nodes that a merge changed.
    changed: Vec<u32>,
    iterators: Vec<Path>,
    /// Empty between two calls of [`Stack::add_link`].
    merges: Vec<Merge>,
    /// Reusable empty buffers for stack walks.
    spare: Vec<Vec<NodeId>>,
    spare_slices: Vec<Vec<Slice>>,
    spare_summaries: Vec<Vec<SummaryEntry>>,
    /// See [`Stack::take_steps`].
    steps: usize,
}

/// A link that [`Stack::add_link`] does not add, because the nodes below merge.
struct Merge {
    target: u32,
    link: Link,
    /// The node that takes the links of the node below `link`.
    into: u32,
    /// The next of these links.
    index: usize,
}

impl Merge {
    fn new(target: u32, link: Link, into: u32) -> Self {
        Self {
            target,
            link,
            into,
            index: 0,
        }
    }
}

/// The nodes that a reduction takes off the end of the only version.
#[derive(Clone, Copy)]
pub(crate) struct Run {
    /// The node below.
    pub(crate) base: u32,
    /// The last node that is not a trailing extra.
    pub(crate) last: u32,
    pub(crate) top: u32,
}

impl Stack {
    pub(crate) fn new() -> Self {
        let mut stack = Self {
            nodes: Vec::new(),
            links: Vec::new(),
            heads: Vec::new(),
            mark: 0,
            changed: Vec::new(),
            iterators: Vec::new(),
            merges: Vec::new(),
            spare: Vec::new(),
            spare_slices: Vec::new(),
            spare_summaries: Vec::new(),
            steps: 0,
        };
        stack.clear();
        stack
    }

    /// Goes back to one version in the start state.
    pub(crate) fn clear(&mut self) {
        clear(&mut self.nodes);
        self.nodes.push(StackNode {
            below: BASE,
            tree: NodeId::NONE,
            position: 0,
            totals: Totals::default(),
            state: START_STATE,
            link_count: 0,
            is_extra: false,
            more_links: 0,
        });
        clear(&mut self.links);
        clear(&mut self.heads);
        self.heads.push(Head {
            node: BASE,
            node_count_at_last_error: 0,
            scanner_state: 0,
            status: Status::Active,
            lookahead_when_paused: NodeId::NONE,
            summary: Vec::new(),
        });
        self.mark = 1;
        clear(&mut self.changed);
        clear(&mut self.merges);
        clear(&mut self.spare);
        clear(&mut self.spare_slices);
        clear(&mut self.spare_summaries);
        self.steps = 0;
    }

    #[inline]
    pub(crate) fn bytes(&self) -> usize {
        size_of_val(&self.nodes[..]) + size_of_val(&self.links[..])
    }

    /// Frees the nodes that no version can reach.
    pub(crate) fn free_unused(&mut self) {
        let mut moves = Moves::new(self.nodes.len());
        let mut pending = vec![BASE];
        pending.extend(self.heads.iter().map(|head| head.node));
        while let Some(index) = pending.pop() {
            if moves.keep(index, 1) {
                let node = &self.nodes[index as usize];
                pending.extend(self.links_of(node).map(|link| link.node));
            }
        }
        moves.count();

        let mut links = Vec::new();
        let (mut next, mut count) = (0, 0);
        while let Some(index) = moves.next_used(next) {
            let mut node = self.nodes[index as usize];
            node.below = moves.new_place(node.below);
            if node.link_count > 1 {
                let mut others = self.links[node.more_links as usize];
                for link in &mut others[..usize::from(node.link_count) - 1] {
                    link.node = moves.new_place(link.node);
                }
                node.more_links = links.len() as u32;
                links.push(others);
            }
            self.nodes[count] = node;
            count += 1;
            next = index + 1;
        }
        self.nodes.truncate(count);
        self.links = links;
        self.changed.retain(|&node| moves.is_used(node));
        for node in &mut self.changed {
            *node = moves.new_place(*node);
        }
        self.changed.sort_unstable();
        self.changed.dedup();
        for head in &mut self.heads {
            head.node = moves.new_place(head.node);
        }
        self.after_removal();
    }

    /// The trees that the nodes and the versions have. Unused nodes count too.
    pub(crate) fn trees(&self) -> impl Iterator<Item = NodeId> {
        let links = self.nodes.iter().flat_map(|node| self.links_of(node));
        let paused = self.heads.iter().map(|head| head.lookahead_when_paused);
        links.map(|link| link.tree).chain(paused)
    }

    pub(crate) fn scanner_states(&self) -> impl Iterator<Item = u32> {
        self.heads.iter().map(|head| head.scanner_state)
    }

    pub(crate) fn rename(&mut self, renames: &Renames) {
        for node in &mut self.nodes {
            node.tree = renames.node(node.tree);
            if node.link_count > 1 {
                let others = &mut self.links[node.more_links as usize];
                for link in &mut others[..usize::from(node.link_count) - 1] {
                    link.tree = renames.node(link.tree);
                }
            }
        }
        for head in &mut self.heads {
            head.scanner_state = renames.scanner_state(head.scanner_state);
            head.lookahead_when_paused = renames.node(head.lookahead_when_paused);
        }
    }

    fn links_of(&self, node: &StackNode) -> impl Iterator<Item = Link> {
        (0..usize::from(node.link_count)).map(|index| self.link_at(node, index))
    }

    pub(crate) fn remove_all_versions(&mut self) {
        self.heads.clear();
    }

    #[inline]
    pub(crate) fn version_count(&self) -> usize {
        self.heads.len()
    }

    pub(crate) fn halted_version_count(&self) -> usize {
        let halted = |head: &&Head| head.status == Status::Halted;
        self.heads.iter().filter(halted).count()
    }

    #[inline]
    fn head_node(&self, version: usize) -> &StackNode {
        &self.nodes[self.heads[version].node as usize]
    }

    #[inline]
    pub(crate) fn state(&self, version: usize) -> StateId {
        self.head_node(version).state
    }

    #[inline]
    pub(crate) fn position(&self, version: usize) -> u32 {
        self.head_node(version).position
    }

    pub(crate) fn dynamic_precedence(&self, version: usize) -> i32 {
        self.head_node(version).totals.dynamic_precedence
    }

    #[inline]
    pub(crate) fn scanner_state(&self, version: usize) -> u32 {
        self.heads[version].scanner_state
    }

    pub(crate) fn set_scanner_state(&mut self, version: usize, state: u32) {
        self.heads[version].scanner_state = state;
    }

    pub(crate) fn error_cost(&self, version: usize) -> u32 {
        let node = self.head_node(version);
        let is_new_error = node.state == ERROR_STATE && node.tree.is_none();
        if is_new_error || self.is_paused(version) {
            node.totals.error_cost + ERROR_COST_PER_RECOVERY
        } else {
            node.totals.error_cost
        }
    }

    pub(crate) fn node_count_since_error(&mut self, version: usize) -> u32 {
        let count = self.head_node(version).totals.node_count;
        let head = &mut self.heads[version];
        head.node_count_at_last_error = head.node_count_at_last_error.min(count);
        count - head.node_count_at_last_error
    }

    pub(crate) fn has_advanced_since_error(&self, arena: &Arena, version: usize) -> bool {
        let head = &self.heads[version];
        let mut node = self.head_node(version);
        if node.totals.error_cost == 0 {
            return true;
        }
        while node.link_count > 0 && !node.tree.is_none() {
            // C asks for the size with the space before the tree.
            let below = &self.nodes[node.below as usize];
            if arena.end(node.tree) > below.position {
                return true;
            }
            if node.totals.node_count <= head.node_count_at_last_error
                || arena.error_cost(node.tree) != 0
            {
                break;
            }
            node = below;
        }
        false
    }

    #[inline]
    pub(crate) fn is_active(&self, version: usize) -> bool {
        self.heads[version].status == Status::Active
    }

    pub(crate) fn is_paused(&self, version: usize) -> bool {
        self.heads[version].status == Status::Paused
    }

    pub(crate) fn is_halted(&self, version: usize) -> bool {
        self.heads[version].status == Status::Halted
    }

    pub(crate) fn halt(&mut self, version: usize) {
        self.heads[version].status = Status::Halted;
    }

    pub(crate) fn pause(&mut self, version: usize, lookahead: NodeId) {
        let node_count = self.head_node(version).totals.node_count;
        let head = &mut self.heads[version];
        head.status = Status::Paused;
        head.lookahead_when_paused = lookahead;
        head.node_count_at_last_error = node_count;
    }

    pub(crate) fn resume(&mut self, version: usize) -> NodeId {
        let head = &mut self.heads[version];
        head.status = Status::Active;
        std::mem::replace(&mut head.lookahead_when_paused, NodeId::NONE)
    }

    /// Pushes a tree. [`NodeId::NONE`] marks the place of an error.
    #[inline]
    pub(crate) fn push(&mut self, arena: &Arena, version: usize, tree: NodeId, state: StateId) {
        let below = self.heads[version].node;
        let node = &self.nodes[below as usize];
        let (mut position, mut totals) = (node.position, node.totals);
        let mut is_extra = false;
        if tree.is_none() {
            self.heads[version].node_count_at_last_error = totals.node_count;
        } else {
            position = arena.end(tree);
            totals = totals.plus(arena.totals(tree));
            is_extra = arena.is_extra(tree);
        }
        self.push_node(version, tree, state, position, totals, is_extra);
    }

    #[inline]
    fn push_node(
        &mut self,
        version: usize,
        tree: NodeId,
        state: StateId,
        position: u32,
        totals: Totals,
        is_extra: bool,
    ) {
        let below = self.heads[version].node;
        self.heads[version].node = self.nodes.len() as u32;
        self.nodes.push(StackNode {
            below,
            tree,
            position,
            totals,
            state,
            link_count: 1,
            is_extra,
            more_links: 0,
        });
    }

    fn link_at(&self, node: &StackNode, index: usize) -> Link {
        match index.checked_sub(1) {
            None => Link {
                node: node.below,
                tree: node.tree,
            },
            Some(index) => self.links[node.more_links as usize][index],
        }
    }

    // ---- One version

    /// Finds the nodes of the last `count` trees, if there is one version and they follow each
    /// other. Extras do not count.
    #[inline]
    pub(crate) fn run(&self, count: u32) -> Option<Run> {
        let [head] = &self.heads[..] else {
            return None;
        };
        let top = head.node;
        let (mut node, mut last, mut left) = (top, top, count);
        while left > 0 {
            if node < self.mark {
                return None;
            }
            let entry = &self.nodes[node as usize];
            if entry.is_extra {
                // Extras above the last tree stay on the stack.
                last -= u32::from(left == count);
            } else {
                if entry.tree.is_none() {
                    return None;
                }
                left -= 1;
            }
            node -= 1;
        }
        Some(Run {
            base: node,
            last,
            top,
        })
    }

    #[inline]
    pub(crate) fn node(&self, node: u32) -> &StackNode {
        &self.nodes[node as usize]
    }

    #[inline]
    pub(crate) fn nodes(&self, range: std::ops::RangeInclusive<u32>) -> &[StackNode] {
        &self.nodes[*range.start() as usize..=*range.end() as usize]
    }

    /// Replace a contiguous run with its parent without reading the new node back from the arena.
    #[inline]
    pub(crate) fn reduce(&mut self, base: u32, tree: NodeId, state: StateId, parent: Parent) {
        let totals = parent.totals.with_root(parent.symbol, parent.flags);
        let totals = self.nodes[base as usize].totals.plus(totals);
        self.nodes.truncate(base as usize + 1);
        self.heads[0].node = base;
        self.push_node(
            0,
            tree,
            state,
            parent.end,
            totals,
            parent.flags & EXTRA != 0,
        );
    }

    /// Restores a contiguous suffix after a branching reduction. Only a single
    /// head without surviving merge links can discard the gap below its top node.
    pub(crate) fn compact(&mut self) {
        let [head] = &self.heads[..] else {
            return;
        };
        let top = head.node;
        let node = self.nodes[top as usize];
        let base = node.below;
        // Only a changed node links to a later one.
        let blocks = |&changed: &u32| changed <= base || changed == top;
        if node.link_count != 1 || self.changed.iter().any(blocks) {
            return;
        }
        self.changed.clear();
        self.links.clear();
        self.nodes.truncate(base as usize + 1);
        self.nodes.push(node);
        self.heads[0].node = base + 1;
        self.mark = base + 1;
    }

    // ---- Several versions

    fn after_removal(&mut self) {
        if let [head] = &self.heads[..] {
            // The nodes of the other versions lie between those of this one. The next node follows
            // the one below it only if that is the last node.
            let end = self.nodes.len() as u32;
            self.mark = if head.node + 1 == end { end } else { end + 1 };
        }
    }

    pub(crate) fn remove_version(&mut self, version: usize) {
        let head = self.heads.remove(version);
        self.recycle_summary(head.summary);
        self.after_removal();
    }

    /// Replaces version `to` with version `from`.
    pub(crate) fn renumber_version(&mut self, from: usize, to: usize) {
        if from == to {
            return;
        }
        assert!(to < from);
        let mut head = self.heads.remove(from);
        if head.summary.is_empty() {
            head.summary = std::mem::take(&mut self.heads[to].summary);
        }
        let replaced = std::mem::replace(&mut self.heads[to], head);
        self.recycle_summary(replaced.summary);
        self.after_removal();
    }

    fn recycle_summary(&mut self, mut summary: Vec<SummaryEntry>) {
        if summary.capacity() > 0 {
            summary.clear();
            self.spare_summaries.push(summary);
        }
    }

    pub(crate) fn swap_versions(&mut self, left: usize, right: usize) {
        self.heads.swap(left, right);
    }

    pub(crate) fn copy_version(&mut self, version: usize) -> usize {
        let head = &self.heads[version];
        self.heads.push(Head {
            summary: Vec::new(),
            ..*head
        });
        self.heads.len() - 1
    }

    /// Merge active heads only when position, parse state, error cost and scanner state agree.
    pub(crate) fn merge(&mut self, arena: &Arena, left: usize, right: usize) -> bool {
        if !self.can_merge(arena, left, right) {
            return false;
        }
        let (target, source) = (self.heads[left].node, *self.head_node(right));
        for index in 0..usize::from(source.link_count) {
            self.add_link(arena, target, self.link_at(&source, index));
        }
        let node = self.nodes[target as usize];
        if node.state == ERROR_STATE {
            self.heads[left].node_count_at_last_error = node.totals.node_count;
        }
        self.remove_version(right);
        true
    }

    pub(crate) fn can_merge(&self, arena: &Arena, left: usize, right: usize) -> bool {
        let (left_node, right_node) = (self.head_node(left), self.head_node(right));
        self.is_active(left)
            && self.is_active(right)
            && left_node.state == right_node.state
            && left_node.position == right_node.position
            && left_node.totals.error_cost == right_node.totals.error_cost
            && arena
                .scanner_states
                .equal(self.scanner_state(left), self.scanner_state(right))
    }

    /// Adds a link to `target`. If the nodes below both links can merge, then they merge instead, and
    /// so on down the stack.
    fn add_link(&mut self, arena: &Arena, target: u32, link: Link) {
        let Some(into) = self.add_or_find_link(arena, target, link) else {
            return;
        };
        // Merge iteratively: a shared suffix can contain arbitrarily many comments.
        let mut merges = std::mem::take(&mut self.merges);
        merges.push(Merge::new(target, link, into));
        while let Some(merge) = merges.last_mut() {
            let from = &self.nodes[merge.link.node as usize];
            if merge.index < usize::from(from.link_count) {
                let (target, link) = (merge.into, self.link_at(from, merge.index));
                merge.index += 1;
                if let Some(into) = self.add_or_find_link(arena, target, link) {
                    merges.push(Merge::new(target, link, into));
                }
            } else {
                let tree = arena.optional_totals(merge.link.tree);
                let precedence = from.totals.dynamic_precedence + tree.dynamic_precedence;
                let target = merge.target;
                merges.pop();
                self.raise_precedence(target, precedence);
            }
        }
        self.merges = merges;
    }

    /// Returns the merge destination for `link.node` if the link's predecessors can merge.
    fn add_or_find_link(&mut self, arena: &Arena, target: u32, link: Link) -> Option<u32> {
        self.steps += 1;
        if link.node == target {
            return None;
        }
        let link_totals = arena.optional_totals(link.tree);
        let from_position = self.nodes[link.node as usize].position;
        for index in 0..usize::from(self.nodes[target as usize].link_count) {
            let existing = self.link_at(&self.nodes[target as usize], index);
            if !arena.is_equivalent(
                (existing.tree, self.nodes[existing.node as usize].position),
                (link.tree, from_position),
            ) {
                continue;
            }
            // Of two trees between the same nodes, keep the one with the higher precedence.
            if existing.node == link.node {
                let precedence = arena.optional_totals(existing.tree).dynamic_precedence;
                if link_totals.dynamic_precedence > precedence {
                    let from = self.nodes[link.node as usize].totals.dynamic_precedence;
                    let node = &mut self.nodes[target as usize];
                    node.totals.dynamic_precedence = from + link_totals.dynamic_precedence;
                    match index.checked_sub(1) {
                        // Equivalent trees are both extras or both not.
                        None => node.tree = link.tree,
                        Some(index) => self.links[node.more_links as usize][index] = link,
                    }
                    self.changed.push(target);
                }
                return None;
            }
            // If the nodes below can merge, then merge them and not these.
            let below = self.nodes[existing.node as usize];
            let from = self.nodes[link.node as usize];
            if below.state == from.state
                && below.position == from.position
                && below.totals.error_cost == from.totals.error_cost
            {
                return Some(existing.node);
            }
        }
        let from = self.nodes[link.node as usize].totals;
        let node = &mut self.nodes[target as usize];
        let count = usize::from(node.link_count);
        if count == MAX_LINK_COUNT {
            return None;
        }
        if count == 0 {
            node.below = link.node;
            node.tree = link.tree;
            node.is_extra = arena.is_extra(link.tree);
        } else {
            if count == 1 {
                node.more_links = self.links.len() as u32;
                self.links.push([link; MAX_LINK_COUNT - 1]);
            }
            self.links[node.more_links as usize][count - 1] = link;
        }
        node.link_count += 1;
        let node_count = from.node_count + link_totals.node_count;
        node.totals.node_count = node.totals.node_count.max(node_count);
        self.changed.push(target);
        self.raise_precedence(
            target,
            from.dynamic_precedence + link_totals.dynamic_precedence,
        );
        None
    }

    fn raise_precedence(&mut self, node: u32, precedence: i32) {
        let totals = &mut self.nodes[node as usize].totals;
        if precedence > totals.dynamic_precedence {
            totals.dynamic_precedence = precedence;
            self.changed.push(node);
        }
    }

    // ---- Popping

    /// Drains the work counter for stack walks, merges, tree copies and summary comparisons.
    pub(crate) fn take_steps(&mut self) -> usize {
        std::mem::take(&mut self.steps)
    }

    pub(crate) fn spare_trees(&mut self) -> Vec<NodeId> {
        self.spare.pop().unwrap_or_default()
    }

    /// Takes back an array that [`Stack::pop_count`] and others return.
    pub(crate) fn recycle(&mut self, mut trees: Vec<NodeId>) {
        trees.clear();
        self.spare.push(trees);
    }

    /// Takes back the array of slices that [`Stack::pop_count`] and others return.
    pub(crate) fn recycle_slices(&mut self, mut slices: Vec<Slice>) {
        for slice in slices.drain(..) {
            self.recycle(slice.trees);
        }
        self.spare_slices.push(slices);
    }

    /// Pops `count` non-extra trees, returning one slice per path. Paths ending at the same
    /// node share a new version and occupy adjacent slices.
    pub(crate) fn pop_count(&mut self, arena: &Arena, version: usize, count: u32) -> Vec<Slice> {
        let mut trees = self.spare_trees();
        let (mut node, mut left) = (self.heads[version].node, count);
        while left > 0 {
            let entry = &self.nodes[node as usize];
            if entry.link_count != 1 {
                self.recycle(trees);
                return self.iterate(arena, version, true, |_, popped, _| {
                    if popped == count {
                        Action::PopAndStop
                    } else {
                        Action::Continue
                    }
                });
            }
            if !entry.tree.is_none() {
                trees.push(entry.tree);
            }
            left -= u32::from(!entry.is_extra);
            node = entry.below;
        }
        trees.reverse();
        let version = self.add_version(version, node);
        let mut slices = self.spare_slices.pop().unwrap_or_default();
        slices.push(Slice { version, trees });
        slices
    }

    /// Pops the error at the top, if there is one.
    pub(crate) fn pop_error(&mut self, arena: &Arena, version: usize) -> Option<Vec<NodeId>> {
        let node = *self.head_node(version);
        let is_error = |tree: NodeId| !tree.is_none() && arena.symbol(tree) == BUILTIN_SYM_ERROR;
        (0..usize::from(node.link_count))
            .find(|&index| is_error(self.link_at(&node, index).tree))?;
        let mut found = false;
        let mut slices = self.iterate(arena, version, true, |_, _, trees| match trees {
            [] => Action::Continue,
            [tree, ..] if !found && is_error(*tree) => {
                found = true;
                Action::PopAndStop
            }
            _ => Action::Stop,
        });
        // `is_error` holds for one link, so there is one slice.
        let slice = slices.pop();
        self.recycle_slices(slices);
        let slice = slice?;
        self.renumber_version(slice.version, version);
        Some(slice.trees)
    }

    /// Returns paths to the base, or `None` if their combined tree count exceeds `max_trees`.
    /// Shared prefixes count once per path because each candidate root needs its own child list.
    pub(crate) fn whole_paths(
        &mut self,
        version: usize,
        max_trees: usize,
    ) -> Option<Vec<WholePath>> {
        let mut found = Vec::new();
        let mut paths = vec![WholePath {
            node: self.heads[version].node,
            links: Vec::new(),
            tree_count: 0,
        }];
        let mut left = max_trees;
        while !paths.is_empty() {
            let (mut index, mut size) = (0, paths.len());
            while index < size {
                self.steps += 1;
                let node = self.nodes[paths[index].node as usize];
                if node.link_count == 0 {
                    let path = paths.remove(index);
                    left = left.checked_sub(path.tree_count)?;
                    found.push(path);
                    size -= 1;
                    continue;
                }
                // The other links get paths of their own, in the order of `Stack::iterate`.
                for link in 1..node.link_count {
                    if paths.len() < MAX_ITERATOR_COUNT {
                        let mut path = paths[index].clone();
                        path.follow(self.link_at(&node, link.into()), Some(link));
                        paths.push(path);
                    }
                }
                let link = (node.link_count > 1).then_some(0);
                paths[index].follow(self.link_at(&node, 0), link);
                index += 1;
            }
        }
        Some(found)
    }

    /// The trees on a path that starts at `version`, from the lowest to the highest.
    pub(crate) fn trees_on(&mut self, version: usize, path: &WholePath) -> Vec<NodeId> {
        let mut trees = self.spare_trees();
        let mut links = path.links.iter();
        let mut node = &self.nodes[self.heads[version].node as usize];
        while node.link_count > 0 {
            let choice = if node.link_count > 1 {
                links.next()
            } else {
                None
            };
            let link = self.link_at(node, choice.map_or(0, |&link| link.into()));
            if !link.tree.is_none() {
                trees.push(link.tree);
            }
            node = &self.nodes[link.node as usize];
        }
        trees.reverse();
        trees
    }

    /// Saves nearby parse states as recovery targets before skipping any more tokens.
    pub(crate) fn record_summary(&mut self, arena: &Arena, version: usize, max_depth: u32) {
        let mut summary = self.spare_summaries.pop().unwrap_or_default();
        let mut compared = 0;
        let slices = self.iterate(arena, version, false, |node, depth, _| {
            if depth > max_depth {
                return Action::Stop;
            }
            let is_known = summary
                .iter()
                .rev()
                .take_while(|entry| entry.depth >= depth)
                .inspect(|_| compared += 1)
                .any(|entry| entry.depth == depth && entry.state == node.state);
            if !is_known {
                summary.push(SummaryEntry {
                    position: node.position,
                    depth,
                    state: node.state,
                });
            }
            Action::Continue
        });
        self.recycle_slices(slices);
        self.steps += compared / ENTRIES_PER_STEP;
        let replaced = std::mem::replace(&mut self.heads[version].summary, summary);
        self.recycle_summary(replaced);
    }

    /// Lends the summary of a version, which [`Stack::set_summary`] gives back.
    pub(crate) fn take_summary(&mut self, version: usize) -> Vec<SummaryEntry> {
        std::mem::take(&mut self.heads[version].summary)
    }

    pub(crate) fn set_summary(&mut self, version: usize, summary: Vec<SummaryEntry>) {
        self.heads[version].summary = summary;
    }

    fn add_version(&mut self, original: usize, node: u32) -> usize {
        let head = &self.heads[original];
        self.heads.push(Head {
            node,
            node_count_at_last_error: head.node_count_at_last_error,
            scanner_state: head.scanner_state,
            status: Status::Active,
            lookahead_when_paused: NodeId::NONE,
            summary: Vec::new(),
        });
        self.heads.len() - 1
    }

    /// Follows all paths down from a version. `visit` gets each node, with the number of trees
    /// above it that are not extras, and with `keep_trees` all trees above it from the highest to the
    /// lowest.
    fn iterate(
        &mut self,
        arena: &Arena,
        version: usize,
        keep_trees: bool,
        mut visit: impl FnMut(&StackNode, u32, &[NodeId]) -> Action,
    ) -> Vec<Slice> {
        let mut slices = self.spare_slices.pop().unwrap_or_default();
        let mut iterators = std::mem::take(&mut self.iterators);
        iterators.push(Path {
            node: self.heads[version].node,
            trees: self.spare_trees(),
            count: 0,
        });
        let mut steps = 0;
        while !iterators.is_empty() {
            let (mut index, mut size) = (0, iterators.len());
            while index < size {
                let iterator = &mut iterators[index];
                let node_id = iterator.node;
                let node = self.nodes[node_id as usize];
                let action = visit(&node, iterator.count, &iterator.trees);
                steps += 1;
                if action == Action::PopAndStop {
                    let mut trees = self.spare_trees();
                    trees.extend(iterator.trees.iter().rev());
                    steps += trees.len() / TREES_PER_STEP;
                    // Slices that end at the same node share a version.
                    let same = |slice: &Slice| self.heads[slice.version].node == node_id;
                    if let Some(place) = slices.iter().rposition(same) {
                        let version = slices[place].version;
                        slices.insert(place + 1, Slice { version, trees });
                    } else {
                        let version = self.add_version(version, node_id);
                        slices.push(Slice { version, trees });
                    }
                }
                if action != Action::Continue || node.link_count == 0 {
                    let iterator = iterators.remove(index);
                    self.recycle(iterator.trees);
                    size -= 1;
                    continue;
                }
                for link in 1..=usize::from(node.link_count) {
                    let (link, next) = if link == usize::from(node.link_count) {
                        (self.link_at(&node, 0), index)
                    } else {
                        if iterators.len() >= MAX_ITERATOR_COUNT {
                            continue;
                        }
                        let mut trees = self.spare_trees();
                        trees.extend_from_slice(&iterators[index].trees);
                        steps += trees.len() / TREES_PER_STEP;
                        let count = iterators[index].count;
                        iterators.push(Path {
                            node: node_id,
                            trees,
                            count,
                        });
                        (self.link_at(&node, link), iterators.len() - 1)
                    };
                    let next = &mut iterators[next];
                    next.node = link.node;
                    if link.tree.is_none() {
                        next.count += 1;
                    } else {
                        if keep_trees {
                            next.trees.push(link.tree);
                        }
                        next.count += u32::from(!arena.is_extra(link.tree));
                    }
                }
                index += 1;
            }
        }
        self.iterators = iterators;
        self.steps += steps;
        slices
    }
}
