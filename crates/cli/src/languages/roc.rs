//! Roc language adapter for tree-sitter symbol extraction.
//!
//! Registered through the language registry for indexer symbol corpora and MCP structural tools;
//! extension-gated parsing skips unrelated paths.

use std::path::Path;

use frigg_syntax::Node;

use crate::indexer::SymbolKind;

use super::registry::{SymbolReader, node_field_text, node_name_text};

pub(crate) fn is_roc_path(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("roc"))
}

/// The reader for nodes of this kind, if they can declare a symbol.
pub(super) fn symbol_reader(kind: &str) -> Option<SymbolReader> {
    let reader: SymbolReader = match kind {
        "alias_type_def" | "nominal_type_def" | "opaque_type_def" => {
            |source, node| roc_type_name(node, source).map(|name| (SymbolKind::TypeAlias, name))
        }
        "value_declaration" => |source, node| {
            let name = value_declaration_name(node, source)?;
            let kind = roc_value_kind(node, source);
            Some((kind, name))
        },
        "var_declaration" => |source, node| {
            node_field_text(node, source, "name").map(|name| (roc_value_kind(node, source), name))
        },
        _ => return None,
    };
    Some(reader)
}

fn roc_type_name(node: Node<'_>, source: &str) -> Option<String> {
    node.children()
        .filter(|child| child.is_named() && child.kind() == "apply_type")
        .find_map(|child| {
            child
                .children()
                .filter(|grandchild| grandchild.is_named())
                .find(|grandchild| grandchild.kind() == "concrete_type")
                .and_then(|grandchild| grandchild.utf8_text(source.as_bytes()).ok())
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .map(ToOwned::to_owned)
        })
}

fn roc_value_kind(node: Node<'_>, source: &str) -> SymbolKind {
    match node.child_by_field_name("body") {
        Some(body) => match body.utf8_text(source.as_bytes()).ok().map(str::trim_start) {
            Some(text) if text.starts_with('\\') || text.contains("->") => SymbolKind::Function,
            _ => SymbolKind::Const,
        },
        None => SymbolKind::Const,
    }
}

fn value_declaration_name(node: Node<'_>, source: &str) -> Option<String> {
    node.named_children().find_map(|child| match child.kind() {
        "decl_left" => node_name_text(child, source).or_else(|| {
            child
                .children()
                .filter(|grandchild| grandchild.is_named())
                .find_map(|grandchild| {
                    node_name_text(grandchild, source).or_else(|| {
                        grandchild
                            .children()
                            .filter(|pattern_child| pattern_child.is_named())
                            .find_map(|pattern_child| node_name_text(pattern_child, source))
                    })
                })
        }),
        _ => None,
    })
}
