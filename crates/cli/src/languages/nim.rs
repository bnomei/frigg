//! Nim language adapter for tree-sitter symbol extraction.
//!
//! Registered through the language registry for indexer symbol corpora and MCP structural tools;
//! extension-gated parsing skips unrelated paths.

use std::path::Path;

use frigg_syntax::Node;

use crate::indexer::SymbolKind;

use super::registry::node_field_text;

pub(crate) fn is_nim_path(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            extension.eq_ignore_ascii_case("nim") || extension.eq_ignore_ascii_case("nims")
        })
}

pub(super) fn symbol_from_node(source: &str, node: Node<'_>) -> Option<(SymbolKind, String)> {
    match node.kind() {
        "proc_declaration"
        | "func_declaration"
        | "iterator_declaration"
        | "template_declaration"
        | "macro_declaration"
        | "converter_declaration" => {
            declared_name(source, node).map(|name| (SymbolKind::Function, name))
        }
        "method_declaration" => declared_name(source, node).map(|name| (SymbolKind::Method, name)),
        "type_declaration" => nim_type_symbol(source, node),
        _ => None,
    }
}

/// The name without the `*` that exports it, as in `proc run*()`.
fn declared_name(source: &str, node: Node<'_>) -> Option<String> {
    let mut name = node_field_text(node, source, "name")?;
    if let Some(exported) = name.strip_suffix('*') {
        name.truncate(exported.trim_end().len());
    }
    Some(name)
}

fn nim_type_symbol(source: &str, node: Node<'_>) -> Option<(SymbolKind, String)> {
    let name = node
        .children()
        .find(|child| child.is_named() && child.kind() == "type_symbol_declaration")
        .and_then(|child| declared_name(source, child))?;

    let kind = node
        .named_children()
        .find_map(|child| match child.kind() {
            "enum_declaration" => Some(SymbolKind::Enum),
            "object_declaration" => Some(SymbolKind::Struct),
            _ => None,
        })
        .unwrap_or(SymbolKind::TypeAlias);

    Some((kind, name))
}
