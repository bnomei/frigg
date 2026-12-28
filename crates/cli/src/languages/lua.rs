//! Lua language adapter for tree-sitter symbol extraction.
//!
//! Registered through the language registry for indexer symbol corpora and MCP structural tools;
//! extension-gated parsing skips unrelated paths.

use std::path::Path;

use frigg_syntax::Node;

use crate::indexer::SymbolKind;

use super::registry::{SymbolReader, node_field_text, node_name_text};

pub(crate) fn is_lua_path(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("lua"))
}

/// The reader for nodes of this kind, if they can declare a symbol.
pub(super) fn symbol_reader(kind: &str) -> Option<SymbolReader> {
    (kind == "function_declaration").then_some(function_symbol)
}

fn function_symbol(source: &str, node: Node<'_>) -> Option<(SymbolKind, String)> {
    let name_node = node.child_by_field_name("name")?;
    match name_node.kind() {
        "method_index_expression" => {
            node_field_text(name_node, source, "method").map(|name| (SymbolKind::Method, name))
        }
        "dot_index_expression" => {
            node_field_text(name_node, source, "field").map(|name| (SymbolKind::Function, name))
        }
        _ => node_name_text(name_node, source)
            .or_else(|| node_name_text(node, source))
            .map(|name| (SymbolKind::Function, name)),
    }
}
