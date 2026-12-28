//! Go language adapter for tree-sitter symbol extraction.
//!
//! Registered through the language registry for indexer symbol corpora and MCP structural tools;
//! extension-gated parsing skips unrelated paths.

use std::path::Path;

use crate::indexer::SymbolKind;

use super::registry::{SymbolReader, node_field_text, node_name_text};

pub(crate) fn is_go_path(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("go"))
}

/// The reader for nodes of this kind, if they can declare a symbol.
pub(super) fn symbol_reader(kind: &str) -> Option<SymbolReader> {
    let reader: SymbolReader = match kind {
        "package_clause" => {
            |source, node| node_name_text(node, source).map(|name| (SymbolKind::Module, name))
        }
        "function_declaration" => |source, node| {
            node_field_text(node, source, "name").map(|name| (SymbolKind::Function, name))
        },
        "method_declaration" => |source, node| {
            node_field_text(node, source, "name").map(|name| (SymbolKind::Method, name))
        },
        "type_spec" => |source, node| {
            let name = node_field_text(node, source, "name")?;
            let kind = match node.child_by_field_name("type").map(|value| value.kind()) {
                Some("struct_type") => SymbolKind::Struct,
                Some("interface_type") => SymbolKind::Interface,
                _ => SymbolKind::TypeAlias,
            };
            Some((kind, name))
        },
        "type_alias" => |source, node| {
            node_field_text(node, source, "name").map(|name| (SymbolKind::TypeAlias, name))
        },
        "const_spec" => |source, node| {
            node_field_text(node, source, "name").map(|name| (SymbolKind::Const, name))
        },
        _ => return None,
    };
    Some(reader)
}
