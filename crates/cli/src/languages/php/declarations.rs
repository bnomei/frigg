//! PHP declaration relations, such as class extension, and the graph edges they resolve to.

use std::collections::BTreeMap;

use tree_sitter::{Node, Tree};

use crate::graph::RelationKind;
use crate::indexer::{SymbolDefinition, SymbolKind, source_span};

use super::super::registry::SymbolLanguage;
use super::evidence::PhpSourceEvidence;
use super::resolution::{
    PhpSymbolLookup, php_relation_targets_symbol_name, resolve_php_declaration_relation_indices,
};
use super::symbol_from_node;

/// One PHP declaration edge such as class extension or trait use extracted from syntax.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct PhpDeclarationRelation {
    pub(crate) source_kind: SymbolKind,
    pub(crate) source_name: String,
    pub(crate) source_line: usize,
    pub(crate) target_name: String,
    pub(crate) relation: RelationKind,
}

pub(crate) fn symbol_indices_by_name(symbols: &[SymbolDefinition]) -> BTreeMap<String, Vec<usize>> {
    let mut indices = BTreeMap::new();
    for (index, symbol) in symbols.iter().enumerate() {
        if symbol.language == SymbolLanguage::Php {
            indices
                .entry(symbol.name.clone())
                .or_insert_with(Vec::new)
                .push(index);
        }
    }
    indices
}

pub(crate) fn symbol_indices_by_lower_name(
    symbols: &[SymbolDefinition],
) -> BTreeMap<String, Vec<usize>> {
    let mut indices = BTreeMap::new();
    for (index, symbol) in symbols.iter().enumerate() {
        if symbol.language == SymbolLanguage::Php {
            indices
                .entry(symbol.name.to_ascii_lowercase())
                .or_insert_with(Vec::new)
                .push(index);
        }
    }
    indices
}

/// Returns the sorted declaration relations of a parsed file, used for graph edge construction.
pub(super) fn extract_declaration_relations_from_tree(
    source: &str,
    tree: &Tree,
) -> Vec<PhpDeclarationRelation> {
    let mut relations = Vec::new();
    collect_declaration_relations(source, tree.root_node(), &mut relations);
    relations.sort();
    relations.dedup();
    relations
}

pub(crate) fn declaration_relation_edges_for_relations(
    relative_path: &str,
    symbols: &[SymbolDefinition],
    symbols_by_relative_path: &BTreeMap<String, Vec<usize>>,
    symbol_indices_by_name: &BTreeMap<String, Vec<usize>>,
    symbol_indices_by_lower_name: &BTreeMap<String, Vec<usize>>,
    relations: &[PhpDeclarationRelation],
) -> Vec<(usize, usize, RelationKind)> {
    let lookup = PhpSymbolLookup {
        symbols,
        symbols_by_relative_path,
        symbol_indices_by_name,
        symbol_indices_by_lower_name,
    };

    let mut edges = Vec::new();
    for relation in relations {
        if let Some((source_symbol_index, target_symbol_index)) =
            resolve_php_declaration_relation_indices(&lookup, relative_path, relation)
        {
            edges.push((source_symbol_index, target_symbol_index, relation.relation));
        }
    }
    edges.sort_by(|left, right| {
        left.0
            .cmp(&right.0)
            .then(left.1.cmp(&right.1))
            .then(left.2.cmp(&right.2))
    });
    edges.dedup();
    edges
}

pub(crate) fn heuristic_implementation_candidates_for_target(
    target_symbol: &SymbolDefinition,
    evidence_by_relative_path: &BTreeMap<String, PhpSourceEvidence>,
    symbols: &[SymbolDefinition],
    symbols_by_relative_path: &BTreeMap<String, Vec<usize>>,
    symbol_indices_by_name: &BTreeMap<String, Vec<usize>>,
    symbol_indices_by_lower_name: &BTreeMap<String, Vec<usize>>,
) -> Vec<(usize, RelationKind)> {
    let target_name = target_symbol.name.trim();
    if target_name.is_empty() {
        return Vec::new();
    }
    if !matches!(
        target_symbol.kind,
        SymbolKind::Interface | SymbolKind::Class
    ) {
        return Vec::new();
    }
    let Some(target_symbol_index) = symbols
        .iter()
        .position(|symbol| symbol.stable_id == target_symbol.stable_id)
    else {
        return Vec::new();
    };

    let lookup = PhpSymbolLookup {
        symbols,
        symbols_by_relative_path,
        symbol_indices_by_name,
        symbol_indices_by_lower_name,
    };

    let mut matches = Vec::new();
    for (relative_path, evidence) in evidence_by_relative_path {
        for relation in &evidence.declaration_relations {
            if !php_relation_targets_symbol_name(relation, target_symbol) {
                continue;
            }
            let Some((source_symbol_index, resolved_target_index)) =
                resolve_php_declaration_relation_indices(&lookup, relative_path, relation)
            else {
                continue;
            };
            if resolved_target_index != target_symbol_index {
                continue;
            }
            matches.push((source_symbol_index, relation.relation));
        }
    }
    matches.sort_by(|left, right| {
        let left_symbol = &symbols[left.0];
        let right_symbol = &symbols[right.0];
        left_symbol
            .path
            .cmp(&right_symbol.path)
            .then(left_symbol.line.cmp(&right_symbol.line))
            .then(left_symbol.stable_id.cmp(&right_symbol.stable_id))
            .then(left.1.cmp(&right.1))
    });
    matches.dedup();
    matches
}

fn collect_declaration_relations(
    source: &str,
    node: Node<'_>,
    relations: &mut Vec<PhpDeclarationRelation>,
) {
    if let Some((source_kind, source_name)) = symbol_from_node(source, node) {
        let relation_kind = match source_kind {
            SymbolKind::Class | SymbolKind::Interface | SymbolKind::PhpEnum => Some(source_kind),
            _ => None,
        };
        if let Some(source_kind) = relation_kind {
            let source_line = source_span(node).start_line;
            let mut cursor = node.walk();
            for child in node.children(&mut cursor).filter(|child| child.is_named()) {
                let relation = match child.kind() {
                    "base_clause" => Some(RelationKind::Extends),
                    "class_interface_clause" => Some(RelationKind::Implements),
                    _ => None,
                };
                let Some(relation) = relation else {
                    continue;
                };

                let mut clause_cursor = child.walk();
                for target in child
                    .children(&mut clause_cursor)
                    .filter(|child| child.is_named())
                {
                    let Some(target_name) = target
                        .utf8_text(source.as_bytes())
                        .ok()
                        .map(str::trim)
                        .filter(|text| !text.is_empty())
                        .map(ToOwned::to_owned)
                    else {
                        continue;
                    };
                    relations.push(PhpDeclarationRelation {
                        source_kind,
                        source_name: source_name.clone(),
                        source_line,
                        target_name,
                        relation,
                    });
                }
            }
        }
    }

    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        collect_declaration_relations(source, child, relations);
    }
}
