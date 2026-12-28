//! PHP language adapter wiring namespace resolution, declaration relations, and graph evidence.

use frigg_syntax::Node;

use crate::indexer::SymbolKind;

use super::registry::{SymbolReader, node_name_text};

#[path = "php/declarations.rs"]
mod declarations;
#[path = "php/evidence.rs"]
mod evidence;
#[path = "php/resolution.rs"]
mod resolution;

#[allow(unused_imports)]
pub(crate) use declarations::{
    PhpDeclarationRelation, declaration_relation_edges_for_relations,
    heuristic_implementation_candidates_for_target, symbol_indices_by_lower_name,
    symbol_indices_by_name,
};
#[allow(unused_imports)]
pub(crate) use evidence::{
    PhpLiteralEvidence, PhpSourceEvidence, PhpTargetEvidence, PhpTargetEvidenceKind,
    PhpTypeEvidence, PhpTypeEvidenceKind, extract_source_evidence_from_source,
    extract_source_evidence_from_tree, resolve_target_evidence_edges,
};
#[allow(unused_imports)]
pub(crate) use resolution::{
    PhpNameResolutionContext, PhpSymbolLookup, php_class_like_name_candidates,
    php_name_resolution_context_for_namespace_node, php_name_resolution_context_from_root,
    php_relation_targets_symbol_name, resolve_php_declaration_relation_indices,
};

/// The symbol that one node declares.
fn symbol_from_node(source: &str, node: Node<'_>) -> Option<(SymbolKind, String)> {
    symbol_reader(node.kind())?(source, node)
}

/// The reader for nodes of this kind, if they can declare a symbol.
pub(super) fn symbol_reader(kind: &str) -> Option<SymbolReader> {
    let reader: SymbolReader = match kind {
        "namespace_definition" => {
            |source, node| node_name_text(node, source).map(|name| (SymbolKind::Module, name))
        }
        "function_definition" => {
            |source, node| node_name_text(node, source).map(|name| (SymbolKind::Function, name))
        }
        "class_declaration" => {
            |source, node| node_name_text(node, source).map(|name| (SymbolKind::Class, name))
        }
        "interface_declaration" => {
            |source, node| node_name_text(node, source).map(|name| (SymbolKind::Interface, name))
        }
        "trait_declaration" => {
            |source, node| node_name_text(node, source).map(|name| (SymbolKind::PhpTrait, name))
        }
        "enum_declaration" => {
            |source, node| node_name_text(node, source).map(|name| (SymbolKind::PhpEnum, name))
        }
        "enum_case" => {
            |source, node| node_name_text(node, source).map(|name| (SymbolKind::EnumCase, name))
        }
        "method_declaration" => {
            |source, node| node_name_text(node, source).map(|name| (SymbolKind::Method, name))
        }
        "property_element" => {
            |source, node| node_name_text(node, source).map(|name| (SymbolKind::Property, name))
        }
        "const_element" => {
            |source, node| node_name_text(node, source).map(|name| (SymbolKind::Constant, name))
        }
        _ => return None,
    };
    Some(reader)
}
