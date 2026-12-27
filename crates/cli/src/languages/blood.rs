//! Blood language adapter.

use std::path::Path;

use tree_sitter::Node;

use crate::indexer::{SourceSpan, SymbolKind, source_span};

use super::registry::node_field_text;

pub(crate) fn is_blood_path(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("blood"))
}

/// `package.blood` and `workspace.blood` hold package metadata, not program source.
pub(crate) fn is_blood_manifest_path(path: &Path) -> bool {
    matches!(
        path.file_name().and_then(|name| name.to_str()),
        Some("package.blood" | "workspace.blood")
    )
}

/// The file names the compiler puts in its test batch. A file named only `spec.blood` is source.
pub(crate) fn is_blood_test_path(path: &Path) -> bool {
    is_blood_path(path)
        && path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .is_some_and(|stem| {
                stem == "tests" || stem.ends_with("_tests") || stem.ends_with("_spec")
            })
}

/// Declarations of one file in source order: kind, name without its owner, and span.
///
/// Items only occur at the top level and directly inside a trait, impl, service or layer, so
/// function bodies are not visited. Spans start after the attributes, as they do for Rust.
pub(crate) fn blood_declarations(
    source: &str,
    root: Node<'_>,
) -> Vec<(SymbolKind, String, SourceSpan)> {
    let mut declarations = Vec::new();
    collect_declarations(source, root, false, &mut declarations);
    declarations
}

fn collect_declarations(
    source: &str,
    parent: Node<'_>,
    is_member: bool,
    declarations: &mut Vec<(SymbolKind, String, SourceSpan)>,
) {
    let mut cursor = parent.walk();
    for node in parent.children(&mut cursor) {
        if node.is_error() {
            collect_declarations(source, node, is_member, declarations);
            continue;
        }
        let Some((kind, name)) = declaration(source, node, is_member) else {
            continue;
        };
        declarations.push((kind, name, declaration_span(node)));
        if matches!(
            node.kind(),
            "trait_item" | "impl_item" | "service_item" | "layer_item" | "enum_item"
        ) {
            collect_declarations(source, node, true, declarations);
        }
    }
}

fn declaration(source: &str, node: Node<'_>, is_member: bool) -> Option<(SymbolKind, String)> {
    let kind = match node.kind() {
        "namespace_item" => {
            let mut cursor = node.walk();
            let path = identifier_texts(source, node.children(&mut cursor));
            return (!path.is_empty()).then(|| (SymbolKind::Module, path.join(".")));
        }
        "impl_item" => {
            let implemented_trait = node_field_text(node, source, "trait")?;
            let implementing_type = node_field_text(node, source, "type")?;
            return Some((
                SymbolKind::Impl,
                format!("impl {implemented_trait} for {implementing_type}"),
            ));
        }
        "test_item" => {
            let title = node_field_text(node, source, "name")?;
            let mut cursor = node.walk();
            let keyword = node
                .children(&mut cursor)
                .map(|child| child.kind())
                .find(|kind| matches!(*kind, "test" | "prop"))?;
            return Some((SymbolKind::Function, format!("{keyword} {title}")));
        }
        "fn_item" => SymbolKind::Function,
        "struct_item" => SymbolKind::Struct,
        "enum_item" => SymbolKind::Enum,
        "variant" => SymbolKind::EnumCase,
        "trait_item" => SymbolKind::Trait,
        "type_item" | "bundle_item" => SymbolKind::TypeAlias,
        "const_item" => SymbolKind::Const,
        // A service declares operations, and a layer is one implementation of it.
        "service_item" => SymbolKind::Interface,
        "layer_item" => SymbolKind::Class,
        _ => return None,
    };

    let mut cursor = node.walk();
    let mut path = identifier_texts(source, node.children_by_field_name("name", &mut cursor));
    let name = path.pop()?;
    let is_method = kind == SymbolKind::Function
        && (is_member
            || path
                .last()
                .is_some_and(|owner| owner.starts_with(|first: char| first.is_ascii_uppercase())));
    Some((if is_method { SymbolKind::Method } else { kind }, name))
}

fn identifier_texts<'tree>(source: &str, nodes: impl Iterator<Item = Node<'tree>>) -> Vec<String> {
    nodes
        .filter(|node| matches!(node.kind(), "identifier" | "raw_identifier"))
        .filter_map(|node| node.utf8_text(source.as_bytes()).ok())
        .map(|text| text.strip_prefix("r#").unwrap_or(text).to_owned())
        .collect()
}

fn declaration_span(node: Node<'_>) -> SourceSpan {
    let mut span = source_span(node);
    let mut cursor = node.walk();
    if let Some(first) = node.children(&mut cursor).find(|child| {
        !matches!(
            child.kind(),
            "attribute" | "pin" | "doc_comment" | "line_comment"
        )
    }) {
        span.start_byte = first.start_byte();
        span.start_line = first.start_position().row + 1;
        span.start_column = first.start_position().column + 1;
    }
    span
}
