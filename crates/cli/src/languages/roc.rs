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
        "alias_type_def" | "nominal_type_def" | "opaque_type_def" | "where_alias_def" => {
            |source, node| roc_type_name(node, source).map(|name| (SymbolKind::TypeAlias, name))
        }
        "value_declaration" => |source, node| {
            let name = value_declaration_name(node, source)?;
            // `$n = 1` gives a new value to `var $n`.
            let kind = roc_value_kind(node, source);
            (!name.starts_with('$')).then_some((kind, name))
        },
        "annotation_type_def" | "inferred_associated_annotation" => |source, node| {
            let written = node
                .named_children()
                .find(|child| child.kind() == "annotation_pre_colon")?;
            // Names of types get here from code that the grammar cannot read.
            let name = node_name_text(written, source)
                .filter(|name| !name.starts_with(|first: char| first.is_uppercase()))?;
            // The platform implements such a function, or the compiler derives it.
            let kind = match node.kind() == "annotation_type_def" && !is_function_type(node) {
                true => SymbolKind::Const,
                false => SymbolKind::Function,
            };
            is_without_value(node, source, &name).then_some((kind, name))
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
    let body = node.child_by_field_name("body");
    let body = body.and_then(|body| body.utf8_text(source.as_bytes()).ok());
    match body.is_some_and(|body| body.trim_start().starts_with('|')) {
        true => SymbolKind::Function,
        false => SymbolKind::Const,
    }
}

/// Whether an annotation, or the type in its `where`, is one of a function.
fn is_function_type(annotation: Node<'_>) -> bool {
    annotation.named_children().any(|child| match child.kind() {
        "function_type" => true,
        "where_implements" => is_function_type(child),
        _ => false,
    })
}

/// Whether no value follows the annotation of its type. An annotation with something else behind it
/// on the line was not read to its end.
fn is_without_value(annotation: Node<'_>, source: &str, name: &str) -> bool {
    let rest = source[annotation.end_byte()..].trim_start_matches([' ', '\t', '\r']);
    if !rest.is_empty() && !rest.starts_with(['\n', '#', '}']) {
        return false;
    }
    let mut rest = rest.trim_start();
    while rest.starts_with('#') {
        rest = rest
            .split_once('\n')
            .map_or("", |(_, rest)| rest.trim_start());
    }
    let rest = rest.strip_prefix("var ").unwrap_or(rest).trim_start();
    let value = rest.strip_prefix(name).map(str::trim_start);
    !value.is_some_and(|value| value.starts_with('=') && !value.starts_with("=="))
}

/// The first name that the pattern on the left declares.
fn value_declaration_name(node: Node<'_>, source: &str) -> Option<String> {
    let left = node
        .named_children()
        .find(|child| child.kind() == "decl_left")?;
    left.descendants().find_map(|part| match part.kind() {
        "identifier_pattern" => node_name_text(part, source),
        // `{ name }` declares it, and `{ field: name }` has another pattern behind the colon.
        "record_field_pattern" => {
            let mut inside = part.named_children();
            let field = inside.next().filter(|_| inside.next().is_none())?;
            field.utf8_text(source.as_bytes()).ok().map(str::to_owned)
        }
        _ => None,
    })
}
