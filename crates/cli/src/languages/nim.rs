//! Nim and NimScript outlines group procedures, iterators, templates and macros as functions.

use std::path::Path;

use frigg_syntax::Node;

use crate::indexer::SymbolKind;

use super::registry::{SymbolReader, node_field_text};

pub(crate) fn is_nim_path(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            extension.eq_ignore_ascii_case("nim") || extension.eq_ignore_ascii_case("nims")
        })
}

pub(super) fn symbol_reader(kind: &str) -> Option<SymbolReader> {
    let reader: SymbolReader = match kind {
        "proc_declaration"
        | "func_declaration"
        | "iterator_declaration"
        | "template_declaration"
        | "macro_declaration"
        | "converter_declaration" => {
            |source, node| declared_name(source, node).map(|name| (SymbolKind::Function, name))
        }
        "method_declaration" => {
            |source, node| declared_name(source, node).map(|name| (SymbolKind::Method, name))
        }
        "type_declaration" => nim_type_symbol,
        "enum_field_declaration" => |source, node| {
            let owner = node.parent()?;
            if owner.kind() != "enum_declaration" || owner.parent()?.kind() != "type_declaration" {
                return None;
            }
            let binding = node
                .named_children()
                .find(|child| child.kind() == "symbol_declaration")?;
            let name = declared_name(source, binding)?;
            (!name.is_empty() && name != "_").then_some((SymbolKind::EnumCase, name))
        },
        "symbol_declaration" => module_binding,
        _ => return None,
    };
    Some(reader)
}

fn module_binding(source: &str, node: Node<'_>) -> Option<(SymbolKind, String)> {
    let mut list = node.parent()?;
    while list.kind() == "tuple_deconstruct_declaration" {
        list = list.parent()?;
    }
    if list.kind() != "symbol_declaration_list" || list.parent()?.kind() != "variable_declaration" {
        return None;
    }
    let section = list.parent()?.parent()?;
    if section.parent()?.kind() != "source_file" {
        return None;
    }
    let kind = match section.kind() {
        "const_section" => SymbolKind::Const,
        "var_section" | "let_section" => SymbolKind::Static,
        _ => return None,
    };
    let name = declared_name(source, node)?;
    (name != "_").then_some((kind, name))
}

/// Strips the export marker from declarations such as `proc run*()`.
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
