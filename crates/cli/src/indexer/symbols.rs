//! Symbol extraction, structural search, heuristic references, and graph registration.
//!
//! Coordinates tree-sitter extraction, structural inspection, and heuristic relation resolution
//! into symbol inventories the graph layer and retrieval projections can consume after indexing.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::domain::{FriggError, FriggResult};
use crate::graph::{HeuristicConfidence, SymbolGraph, SymbolNode};
use crate::languages::{
    GooseReferences, SymbolLanguage, blood_declarations, blood_mention_can_mean,
    blood_namespace_at, collect_blade_symbols_from_source, goose_declarations, is_blood_path,
    parse_blood_declarations, parser_for_path, symbol_readers,
};
use blake3::Hasher;
use frigg_syntax::{Language, Node, Query, Tree};
use serde::{Deserialize, Serialize};

mod extraction;
mod heuristics;
mod inspection;
mod model;
mod names;
mod spans;
mod syntax;

pub use extraction::{
    STABLE_SYMBOL_ID_ALGORITHM_VERSION, extract_symbols_for_paths,
    extract_symbols_for_paths_with_root, extract_symbols_from_file, extract_symbols_from_source,
    extract_symbols_from_source_with_identity_path,
};
pub(crate) use extraction::{
    assign_symbol_identity_path, extract_symbols_and_tree, push_symbol_definition,
};
pub use heuristics::{HeuristicReferenceResolver, resolve_heuristic_references};
pub(crate) use inspection::StructuralFollowUpFile;
#[cfg(test)]
pub use inspection::generated_follow_up_structural_for_focus;
pub use inspection::{
    inspect_syntax_tree_in_source, inspect_syntax_tree_with_follow_up_in_source,
    search_structural_grouped_in_source, search_structural_grouped_with_follow_up_in_source,
    search_structural_in_source, search_structural_with_follow_up_in_source,
};
pub use model::*;
pub(crate) use names::{Names, SymbolsByFullName, SymbolsByName, name_order, order_by_name};
pub(crate) use spans::{
    byte_offset_for_line_column, line_column_for_offset, source_span, source_span_from_offsets,
};
pub use syntax::StructuralQuery;

/// Registers extracted symbol definitions into the repository symbol graph.
pub fn register_symbol_definitions<'a>(
    graph: &mut SymbolGraph,
    repository_id: &str,
    symbols: impl IntoIterator<Item = &'a SymbolDefinition>,
) {
    graph.register_symbols(symbols.into_iter().map(|symbol| {
        SymbolNode::new(
            symbol.stable_id.to_string(),
            repository_id.to_owned(),
            symbol.name.clone(),
            symbol.kind.as_str().to_owned(),
            symbol.path.to_string_lossy().into_owned(),
            symbol.line,
        )
    }));
}

/// Ranks how closely a symbol definition matches a navigation query string.
pub fn navigation_symbol_target_rank(symbol: &SymbolDefinition, symbol_query: &str) -> Option<u8> {
    if StableSymbolId::parse(symbol_query) == Some(symbol.stable_id) {
        return Some(0);
    }
    if symbol.name == symbol_query {
        return Some(1);
    }
    if symbol.name.eq_ignore_ascii_case(symbol_query) {
        return Some(2);
    }

    None
}
