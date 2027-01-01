//! Rattle program declarations and module-qualified outline names. The grammar
//! keeps embedded logic in proof blocks, outside the program's identifier space.

use std::collections::HashSet;
use std::path::Path;

use crate::indexer::{SymbolDefinition, SymbolKind};

use super::registry::{SymbolLanguage, SymbolReader, node_name_text, parser_for_language};
use super::rust;

pub(super) fn symbol_reader(kind: &str) -> Option<SymbolReader> {
    match kind {
        "associated_type" => Some(|source, node| {
            node_name_text(node, source).map(|name| (SymbolKind::TypeAlias, name))
        }),
        "field_declaration" => {
            Some(|source, node| node_name_text(node, source).map(|name| (SymbolKind::Field, name)))
        }
        _ => rust::symbol_reader(kind),
    }
}

pub(crate) fn is_rattle_test_path(path: &Path) -> bool {
    path.extension().is_some_and(|ext| ext == "rt")
        && (path.iter().any(|part| part == "tests" || part == "test")
            || path
                .file_stem()
                .and_then(|stem| stem.to_str())
                .is_some_and(|stem| {
                    matches!(stem, "test" | "tests")
                        || stem.starts_with("test_")
                        || stem.ends_with("_test")
                        || stem.ends_with("_tests")
                }))
}

/// Builds qualified names from one file's symbol indices in source order. File modules
/// start below the crate's `src`; inline modules, types and impls supply the rest.
/// A local item has no module-level path.
pub(crate) fn rattle_symbol_names(
    relative: &str,
    symbols: &[SymbolDefinition],
    indices: &[usize],
) -> Vec<(usize, String)> {
    let path = relative
        .rsplit_once("/src/")
        .map_or(relative, |(_, path)| path);
    let mut prefix = rust::relative_path_module_segments(path).join("::");
    let mut parents: Vec<(usize, usize)> = Vec::new();
    let mut local_until = 0;
    let mut names = Vec::new();
    for &index in indices {
        let symbol = &symbols[index];
        if symbol.span.start_byte < local_until {
            continue;
        }
        while let Some(&(end, len)) = parents.last() {
            if end > symbol.span.start_byte {
                break;
            }
            parents.pop();
            prefix.truncate(len);
        }
        let before = prefix.len();
        let name = if symbol.kind == SymbolKind::Impl {
            let Some((_, ty)) = rust::parse_impl_signature(&symbol.name) else {
                continue;
            };
            ty.split('<')
                .next()
                .unwrap_or(ty)
                .rsplit("::")
                .next()
                .unwrap_or(ty)
        } else {
            &symbol.name
        };
        if !prefix.is_empty() {
            prefix.push_str("::");
        }
        prefix.push_str(name);
        // Bound retained strings for arbitrarily deeply nested source modules.
        if symbol.kind != SymbolKind::Impl && prefix.len() <= 4096 {
            names.push((index, prefix.clone()));
        }
        if matches!(symbol.kind, SymbolKind::Function | SymbolKind::Method) {
            local_until = symbol.span.end_byte;
        }
        parents.push((symbol.span.end_byte, before));
    }
    names
}

pub(super) fn is_program_name(node: frigg_syntax::Node<'_>) -> bool {
    matches!(
        node.kind(),
        "identifier" | "type_identifier" | "field_identifier" | "shorthand_field_identifier"
    ) && !node.parent().is_some_and(|parent| {
        matches!(
            parent.kind(),
            "contract_clause" | "ghost_item" | "ghost_field" | "logic_clause"
        )
    })
}

/// Returns zero-based byte offsets of matching program identifiers. Lexical
/// fallback ignores comments and proof text even before SCIP is ready.
pub(crate) fn rattle_program_names(source: &str, name: &str) -> HashSet<usize> {
    if !source.contains(name) {
        return HashSet::new();
    }
    let Some(tree) = parser_for_language(SymbolLanguage::Rattle)
        .ok()
        .and_then(|mut parser| parser.parse(source))
    else {
        return HashSet::new();
    };
    tree.root_node()
        .descendants()
        .filter(|node| is_program_name(*node) && source.get(node.byte_range()) == Some(name))
        .map(|node| node.start_byte())
        .collect()
}
