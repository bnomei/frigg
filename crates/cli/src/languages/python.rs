//! Python outlines include bindings and type aliases at module and class scope,
//! plus instance fields and local classes. Nested helper functions are omitted.

use std::path::Path;

use frigg_syntax::Node;

use crate::indexer::SymbolKind;

use super::registry::{SymbolReader, node_name_text};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PythonScope<'tree> {
    Module,
    Class,
    Function(Node<'tree>),
}

pub(crate) fn is_python_path(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            extension.eq_ignore_ascii_case("py") || extension.eq_ignore_ascii_case("pyi")
        })
}

pub(super) fn symbol_reader(kind: &str) -> Option<SymbolReader> {
    let reader: SymbolReader = match kind {
        "class_definition" => {
            |source, node| node_name_text(node, source).map(|name| (SymbolKind::Class, name))
        }
        "function_definition" | "async_function_definition" => {
            |source, node| match enclosing_python_scope(node) {
                PythonScope::Module => {
                    node_name_text(node, source).map(|name| (SymbolKind::Function, name))
                }
                PythonScope::Class => {
                    node_name_text(node, source).map(|name| (SymbolKind::Method, name))
                }
                PythonScope::Function(_) => None,
            }
        }
        "assignment" => binding,
        "identifier" => instance_field,
        "type_alias_statement" => |source, node| match enclosing_python_scope(node) {
            PythonScope::Function(_) => None,
            // The alias identifier precedes any type parameters.
            PythonScope::Module | PythonScope::Class => node
                .child_by_field_name("left")?
                .descendants()
                .find(|node| node.kind() == "identifier")?
                .utf8_text(source.as_bytes())
                .ok()
                .map(|name| (SymbolKind::TypeAlias, name.to_owned())),
        },
        _ => return None,
    };
    Some(reader)
}

fn binding(source: &str, node: Node<'_>) -> Option<(SymbolKind, String)> {
    let target = node.child_by_field_name("left")?;
    // In `a = b = value` the inner assignment is the outer assignment's right side.
    if target.kind() != "identifier"
        || node.parent()?.kind() == "assignment"
        || node
            .child_by_field_name("right")
            .is_some_and(|right| right.kind() == "assignment")
    {
        return None;
    }
    let kind = match enclosing_python_scope(node) {
        PythonScope::Function(_) => return None,
        PythonScope::Class => SymbolKind::Property,
        PythonScope::Module => {
            let ty = node
                .child_by_field_name("type")
                .and_then(|annotation| annotation.utf8_text(source.as_bytes()).ok())
                .unwrap_or_default();
            match ty.split('[').next()?.trim() {
                "Final" | "typing.Final" | "typing_extensions.Final" => SymbolKind::Const,
                _ => SymbolKind::Static,
            }
        }
    };
    let name = target.utf8_text(source.as_bytes()).ok()?;
    (!name.is_empty()).then(|| (kind, name.to_owned()))
}

// Read the attribute identifier itself so the span excludes the receiver and initializer.
fn instance_field(source: &str, node: Node<'_>) -> Option<(SymbolKind, String)> {
    if node.field_name() != Some("attribute") || node.is_missing() {
        return None;
    }
    let target = node.parent()?;
    if target.field_name() != Some("left") || target.parent()?.kind() != "assignment" {
        return None;
    }
    let object = target.child_by_field_name("object")?;
    let PythonScope::Function(method) = enclosing_python_scope(target) else {
        return None;
    };
    if object.kind() != "identifier" || enclosing_python_scope(method) != PythonScope::Class {
        return None;
    }

    let parent = method.parent()?;
    if parent.kind() == "decorated_definition" {
        for mut expr in parent.named_children().filter(|n| n.kind() == "decorator") {
            while matches!(
                expr.kind(),
                "decorator" | "call" | "parenthesized_expression"
            ) {
                expr = expr.named_children().find(|n| !n.is_extra())?;
            }
            let name = expr.child_by_field_name("attribute").unwrap_or(expr);
            let name = source.get(name.byte_range())?;
            if matches!(name, "classmethod" | "staticmethod") {
                return None;
            }
        }
    }

    // The first positional parameter is the receiver, even when it isn't called `self`.
    let first = method
        .child_by_field_name("parameters")?
        .named_children()
        .find(|n| !n.is_extra())?;
    let receiver = match first.kind() {
        "typed_parameter" | "default_parameter" | "typed_default_parameter" => {
            first.named_children().find(|n| !n.is_extra())?
        }
        _ => first,
    };
    if receiver.kind() != "identifier"
        || source.get(receiver.byte_range())? != source.get(object.byte_range())?
    {
        return None;
    }
    Some((SymbolKind::Field, source.get(node.byte_range())?.to_owned()))
}

fn enclosing_python_scope(node: Node<'_>) -> PythonScope<'_> {
    let mut current = node.parent();
    while let Some(parent) = current {
        match parent.kind() {
            "class_definition" => return PythonScope::Class,
            "function_definition" | "async_function_definition" | "lambda" => {
                return PythonScope::Function(parent);
            }
            _ => {}
        }
        current = parent.parent();
    }
    PythonScope::Module
}
