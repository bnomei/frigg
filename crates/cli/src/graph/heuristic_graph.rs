//! Heuristic symbol registration and relation traversal on the in-memory graph.
//!
//! Registers tree-sitter symbol nodes and walks heuristic relation edges so graph-channel search
//! and navigation can expand from lexical seeds without waiting for SCIP ingest.

use std::collections::BTreeSet;

use super::string_table::Interner;
use super::*;

/// Tree-sitter symbols and the relations between them, with every distinct string stored once.
#[derive(Debug, Clone, Default)]
pub(super) struct HeuristicGraph {
    /// Symbol ids. The number of an id is also the position of its symbol in `nodes`.
    ids: Interner,
    /// Repository ids, display names, kinds, and paths.
    labels: Interner,
    nodes: Vec<StoredNode>,
    /// Source symbol, target symbol, and relation.
    outgoing: BTreeSet<(u32, u32, RelationKind)>,
    /// The same relations as target symbol, source symbol, and relation.
    incoming: BTreeSet<(u32, u32, RelationKind)>,
}

/// Label numbers and line of one symbol.
#[derive(Debug, Clone)]
struct StoredNode {
    repository_id: u32,
    display_name: u32,
    kind: u32,
    path: u32,
    line: usize,
}

impl HeuristicGraph {
    fn node(&self, id: u32) -> SymbolNode {
        let node = &self.nodes[id as usize];
        let label = |label| self.labels.get(label).to_owned();
        SymbolNode {
            symbol_id: self.ids.get(id).to_owned(),
            repository_id: label(node.repository_id),
            display_name: label(node.display_name),
            kind: label(node.kind),
            path: label(node.path),
            line: node.line,
        }
    }

    /// Symbols that relate to `symbol_id` in one direction, together with its own number.
    fn neighbors<'g>(
        &self,
        direction: &'g BTreeSet<(u32, u32, RelationKind)>,
        symbol_id: &str,
    ) -> impl Iterator<Item = (u32, u32, RelationKind)> + use<'g> {
        self.ids
            .find(symbol_id)
            .into_iter()
            .flat_map(|id| {
                direction
                    .range((id, 0, RelationKind::DefinedIn)..)
                    .take_while(move |(from, ..)| *from == id)
            })
            .copied()
    }
}

impl SymbolGraph {
    /// Inserts or updates a heuristic symbol node by `symbol_id`; returns `true` when newly created.
    ///
    /// A symbol that no longer fits the 32-bit string tables is left out.
    pub fn register_symbol(&mut self, symbol: SymbolNode) -> bool {
        let graph = &mut self.heuristic;
        let mut label = |value: &str| graph.labels.intern(value).ok();
        let (Some(repository_id), Some(display_name), Some(kind), Some(path)) = (
            label(&symbol.repository_id),
            label(&symbol.display_name),
            label(&symbol.kind),
            label(&symbol.path),
        ) else {
            return false;
        };
        let Ok(id) = graph.ids.intern(&symbol.symbol_id) else {
            return false;
        };
        let node = StoredNode {
            repository_id,
            display_name,
            kind,
            path,
            line: symbol.line,
        };
        if let Some(existing) = graph.nodes.get_mut(id as usize) {
            *existing = node;
            return false;
        }
        graph.nodes.push(node);
        true
    }

    /// Registers many heuristic symbols, overwriting metadata for existing ids.
    pub fn register_symbols<I>(&mut self, symbols: I)
    where
        I: IntoIterator<Item = SymbolNode>,
    {
        for symbol in symbols {
            let _ = self.register_symbol(symbol);
        }
        self.heuristic.ids.shrink_to_fit();
        self.heuristic.labels.shrink_to_fit();
        self.heuristic.nodes.shrink_to_fit();
    }

    /// Looks up a registered heuristic symbol by stable id.
    pub fn symbol(&self, symbol_id: &str) -> Option<SymbolNode> {
        let id = self.heuristic.ids.find(symbol_id)?;
        Some(self.heuristic.node(id))
    }

    /// Number of heuristic symbol nodes currently registered.
    pub fn symbol_count(&self) -> usize {
        self.heuristic.nodes.len()
    }

    /// Number of directed heuristic relation edges currently stored.
    pub fn relation_count(&self) -> usize {
        self.heuristic.outgoing.len()
    }

    /// Heap estimate, used by caches with a byte budget.
    pub(crate) fn estimated_heap_bytes(&self) -> usize {
        let graph = &self.heuristic;
        // B-tree nodes are about two thirds full on average.
        let relations = (graph.outgoing.len() + graph.incoming.len())
            * size_of::<(u32, u32, RelationKind)>()
            * 3
            / 2;
        graph.ids.heap_bytes()
            + graph.labels.heap_bytes()
            + graph.nodes.capacity() * size_of::<StoredNode>()
            + relations
            + self
                .precise
                .values()
                .flatten()
                .map(|part| part.heap_bytes())
                .sum::<usize>()
    }

    /// Adds a directed heuristic edge if both endpoints exist and the edge is not already present.
    ///
    /// Returns `Ok(true)` when inserted; `Ok(false)` on duplicate; errors if either symbol is unknown.
    pub fn add_relation(
        &mut self,
        from_symbol: &str,
        to_symbol: &str,
        relation: RelationKind,
    ) -> SymbolGraphResult<bool> {
        let graph = &mut self.heuristic;
        let from = graph
            .ids
            .find(from_symbol)
            .ok_or_else(|| SymbolGraphError::UnknownFromSymbol(from_symbol.to_owned()))?;
        let to = graph
            .ids
            .find(to_symbol)
            .ok_or_else(|| SymbolGraphError::UnknownToSymbol(to_symbol.to_owned()))?;
        graph.incoming.insert((to, from, relation));
        Ok(graph.outgoing.insert((from, to, relation)))
    }

    /// Outgoing heuristic edges from `symbol_id`, sorted for stable graph-channel expansion.
    ///
    /// Unknown symbols yield an empty list rather than an error.
    pub fn outgoing_relations(&self, symbol_id: &str) -> Vec<SymbolRelation> {
        let graph = &self.heuristic;
        let mut relations = graph
            .neighbors(&graph.outgoing, symbol_id)
            .map(|(_, target, relation)| SymbolRelation {
                from_symbol: symbol_id.to_owned(),
                to_symbol: graph.ids.get(target).to_owned(),
                relation,
            })
            .collect::<Vec<_>>();
        relations.sort_by(symbol_relation_order);
        relations
    }

    /// Incoming heuristic edges to `symbol_id`, sorted for stable graph-channel expansion.
    pub fn incoming_relations(&self, symbol_id: &str) -> Vec<SymbolRelation> {
        let graph = &self.heuristic;
        let mut relations = graph
            .neighbors(&graph.incoming, symbol_id)
            .map(|(_, source, relation)| SymbolRelation {
                from_symbol: graph.ids.get(source).to_owned(),
                to_symbol: symbol_id.to_owned(),
                relation,
            })
            .collect::<Vec<_>>();
        relations.sort_by(symbol_relation_order);
        relations
    }

    /// Neighbor nodes reachable via outgoing heuristic edges (relation + full node payload).
    pub fn outgoing_adjacency(&self, symbol_id: &str) -> Vec<AdjacentSymbol> {
        self.adjacency(&self.heuristic.outgoing, symbol_id)
    }

    /// Neighbor nodes that point at `symbol_id` via heuristic edges.
    pub fn incoming_adjacency(&self, symbol_id: &str) -> Vec<AdjacentSymbol> {
        self.adjacency(&self.heuristic.incoming, symbol_id)
    }

    fn adjacency(
        &self,
        direction: &BTreeSet<(u32, u32, RelationKind)>,
        symbol_id: &str,
    ) -> Vec<AdjacentSymbol> {
        let graph = &self.heuristic;
        let mut adjacency = graph
            .neighbors(direction, symbol_id)
            .map(|(_, neighbor, relation)| AdjacentSymbol {
                relation,
                symbol: graph.node(neighbor),
            })
            .collect::<Vec<_>>();
        adjacency.sort_by(adjacent_symbol_order);
        adjacency
    }

    /// Incoming heuristic relations as ranked hints (confidence + path/line) for navigation UX.
    pub fn heuristic_relation_hints_for_target(
        &self,
        target_symbol_id: &str,
    ) -> Vec<HeuristicRelationHint> {
        let graph = &self.heuristic;
        let mut hints = graph
            .neighbors(&graph.incoming, target_symbol_id)
            .map(|(target, source, relation)| HeuristicRelationHint {
                source_symbol: graph.node(source),
                target_symbol: graph.node(target),
                relation,
                confidence: HeuristicConfidence::from_relation(relation),
            })
            .collect::<Vec<_>>();
        hints.sort_by(heuristic_relation_hint_order);
        hints
    }
}

/// Stable ordering for heuristic relation edge lists.
fn symbol_relation_order(left: &SymbolRelation, right: &SymbolRelation) -> std::cmp::Ordering {
    left.from_symbol
        .cmp(&right.from_symbol)
        .then(left.to_symbol.cmp(&right.to_symbol))
        .then(left.relation.cmp(&right.relation))
}

/// Stable ordering for heuristic adjacency results (relation, then symbol id/path/line).
fn adjacent_symbol_order(left: &AdjacentSymbol, right: &AdjacentSymbol) -> std::cmp::Ordering {
    left.relation
        .cmp(&right.relation)
        .then(left.symbol.symbol_id.cmp(&right.symbol.symbol_id))
        .then(left.symbol.path.cmp(&right.symbol.path))
        .then(left.symbol.line.cmp(&right.symbol.line))
}

/// Orders heuristic hints by descending confidence, then source location.
fn heuristic_relation_hint_order(
    left: &HeuristicRelationHint,
    right: &HeuristicRelationHint,
) -> std::cmp::Ordering {
    right
        .confidence
        .rank()
        .cmp(&left.confidence.rank())
        .then(left.source_symbol.path.cmp(&right.source_symbol.path))
        .then(left.source_symbol.line.cmp(&right.source_symbol.line))
        .then(
            left.source_symbol
                .symbol_id
                .cmp(&right.source_symbol.symbol_id),
        )
        .then(
            left.target_symbol
                .symbol_id
                .cmp(&right.target_symbol.symbol_id),
        )
        .then(left.relation.cmp(&right.relation))
}
