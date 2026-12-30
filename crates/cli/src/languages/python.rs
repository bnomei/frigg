//! Python outlines include simple module and class bindings, local classes and their members,
//! but omit function-local helpers and type aliases.

use std::path::Path;

use frigg_syntax::Node;

use crate::indexer::SymbolKind;

use super::registry::{SymbolReader, node_name_text};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PythonScope {
    Module,
    Class,
    Function,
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
                PythonScope::Function => None,
            }
        }
        "assignment" => binding,
        "type_alias_statement" => |source, node| match enclosing_python_scope(node) {
            PythonScope::Function => None,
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
        PythonScope::Function => return None,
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

fn enclosing_python_scope(node: Node<'_>) -> PythonScope {
    let mut current = node.parent();
    while let Some(parent) = current {
        match parent.kind() {
            "class_definition" => return PythonScope::Class,
            "function_definition" | "async_function_definition" | "lambda" => {
                return PythonScope::Function;
            }
            _ => {}
        }
        current = parent.parent();
    }
    PythonScope::Module
}
