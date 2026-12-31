//! Kotlin and Kotlin script outlines classify functions by their nearest enclosing scope
//! and omit local functions and properties.

use std::path::Path;

use frigg_syntax::Node;

use crate::indexer::SymbolKind;

use super::registry::{SymbolReader, node_name_text};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KotlinScope {
    Module,
    ClassLike,
    Function,
}

pub(crate) fn is_kotlin_path(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            extension.eq_ignore_ascii_case("kt") || extension.eq_ignore_ascii_case("kts")
        })
}

pub(super) fn symbol_reader(kind: &str) -> Option<SymbolReader> {
    let reader: SymbolReader = match kind {
        "package_header" => |source, node| {
            declaration_name_text(node, source).map(|name| (SymbolKind::Module, name))
        },
        "class_declaration" => |source, node| {
            declaration_name_text(node, source).map(|name| (class_kind(source, node), name))
        },
        "enum_entry" => |source, node| {
            declaration_name_text(node, source).map(|name| (SymbolKind::EnumCase, name))
        },
        "interface_declaration" => |source, node| {
            declaration_name_text(node, source).map(|name| (SymbolKind::Interface, name))
        },
        "object_declaration" | "companion_object" => |source, node| {
            declaration_name_text(node, source).map(|name| (SymbolKind::Object, name))
        },
        "function_declaration" => |source, node| match enclosing_kotlin_scope(node) {
            KotlinScope::Module => {
                declaration_name_text(node, source).map(|name| (SymbolKind::Function, name))
            }
            KotlinScope::ClassLike => {
                declaration_name_text(node, source).map(|name| (SymbolKind::Method, name))
            }
            KotlinScope::Function => None,
        },
        "property_declaration" => |source, node| match enclosing_kotlin_scope(node) {
            KotlinScope::Function => None,
            KotlinScope::Module | KotlinScope::ClassLike => {
                property_name_text(node, source).map(|name| (SymbolKind::Property, name))
            }
        },
        "class_parameter" => |source, node| {
            // Only `val` and `var` make a primary constructor parameter a property.
            node.named_children()
                .find(|child| child.kind() == "binding_pattern_kind")?;
            property_name_text(node, source).map(|name| (SymbolKind::Property, name))
        },
        "type_alias" => |source, node| {
            declaration_name_text(node, source).map(|name| (SymbolKind::TypeAlias, name))
        },
        _ => return None,
    };
    Some(reader)
}

/// Local functions own calls even though they are absent from the file outline.
pub(crate) fn kotlin_local_function_name(node: Node<'_>) -> Option<Node<'_>> {
    if node.kind() != "function_declaration"
        || enclosing_kotlin_scope(node) != KotlinScope::Function
    {
        return None;
    }
    node.named_children()
        .find(|child| child.kind() == "simple_identifier")
}

fn enclosing_kotlin_scope(node: Node<'_>) -> KotlinScope {
    let mut current = node.parent();
    while let Some(parent) = current {
        match parent.kind() {
            "function_declaration" | "anonymous_function" | "lambda_literal" => {
                return KotlinScope::Function;
            }
            "class_declaration"
            | "interface_declaration"
            | "object_declaration"
            | "object_literal"
            | "companion_object" => {
                return KotlinScope::ClassLike;
            }
            _ => {}
        }
        current = parent.parent();
    }
    KotlinScope::Module
}

fn class_kind(source: &str, node: Node<'_>) -> SymbolKind {
    for child in node.children() {
        match child.kind() {
            "interface" => return SymbolKind::Interface,
            "enum_class_body" => return SymbolKind::Enum,
            "modifiers"
                if child
                    .utf8_text(source.as_bytes())
                    .is_ok_and(|text| text.split_whitespace().any(|token| token == "enum")) =>
            {
                return SymbolKind::Enum;
            }
            _ => {}
        }
    }
    SymbolKind::Class
}

fn declaration_name_text(node: Node<'_>, source: &str) -> Option<String> {
    node_name_text(node, source).or_else(|| {
        node.named_children()
            .find(|child| matches!(child.kind(), "type_identifier" | "simple_identifier"))
            .and_then(|child| child.utf8_text(source.as_bytes()).ok())
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(ToOwned::to_owned)
    })
}

fn property_name_text(node: Node<'_>, source: &str) -> Option<String> {
    node.named_children().find_map(|child| match child.kind() {
        "variable_declaration" => declaration_name_text(child, source),
        "simple_identifier" => child
            .utf8_text(source.as_bytes())
            .ok()
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(ToOwned::to_owned),
        _ => None,
    })
}
