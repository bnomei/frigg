//! Go symbol extraction treats packages as modules and distinguishes methods from functions.

use std::path::Path;

use frigg_syntax::Node;

use crate::indexer::SymbolKind;

use super::registry::{SymbolReader, node_field_text, node_name_text};

pub(crate) fn is_go_path(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("go"))
}

pub(super) fn symbol_reader(kind: &str) -> Option<SymbolReader> {
    let reader: SymbolReader = match kind {
        "package_clause" => {
            |source, node| node_name_text(node, source).map(|name| (SymbolKind::Module, name))
        }
        "function_declaration" => |source, node| {
            node_field_text(node, source, "name").map(|name| (SymbolKind::Function, name))
        },
        "method_declaration" | "method_elem" => |source, node| {
            node_field_text(node, source, "name").map(|name| (SymbolKind::Method, name))
        },
        "type_spec" => |source, node| {
            let name = node_field_text(node, source, "name")?;
            let kind = match node.child_by_field_name("type").map(|value| value.kind()) {
                Some("struct_type") => SymbolKind::Struct,
                Some("interface_type") => SymbolKind::Interface,
                _ => SymbolKind::Type,
            };
            Some((kind, name))
        },
        "type_alias" => |source, node| {
            node_field_text(node, source, "name").map(|name| (SymbolKind::TypeAlias, name))
        },
        "field_identifier" => |source, node| {
            if node.field_name() != Some("name") || node.parent()?.kind() != "field_declaration" {
                return None;
            }
            let name = node.utf8_text(source.as_bytes()).ok()?;
            (name != "_").then(|| (SymbolKind::Field, name.to_owned()))
        },
        "const_spec" | "var_spec" | "identifier" => package_binding,
        _ => return None,
    };
    Some(reader)
}

fn package_binding(source: &str, node: Node<'_>) -> Option<(SymbolKind, String)> {
    let is_name = node.kind() == "identifier";
    let spec = if is_name {
        if node.field_name() != Some("name") {
            return None;
        }
        node.parent()?
    } else {
        node
    };
    let kind = match spec.kind() {
        "const_spec" => SymbolKind::Constant,
        "var_spec" => SymbolKind::Variable,
        _ => return None,
    };
    let mut declaration = spec.parent()?;
    if declaration.kind() == "var_spec_list" {
        declaration = declaration.parent()?;
    }
    if declaration.parent()?.kind() != "source_file" {
        return None;
    }

    // Keep the full spec span for a single name. Multiple names need disjoint
    // spans so the outline lists them as siblings, not nested declarations.
    let mut names = spec.children_by_field_name("name");
    let first = names.next()?;
    if is_name != names.next().is_some() {
        return None;
    }
    let name = if is_name { node } else { first };
    let text = name.utf8_text(source.as_bytes()).ok()?;
    (!text.is_empty() && text != "_").then(|| (kind, text.to_owned()))
}
