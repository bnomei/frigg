//! Build versioned search projections for a manifest snapshot. Path and AST evidence
//! supply terms, anchors and relations; optional SCIP data augments anchors and relations.

use std::collections::BTreeSet;

mod ast;
mod builders;
mod bundle;
mod file_rows;
mod normalize;
mod scip;

pub(crate) const RETRIEVAL_PROJECTION_INPUT_MODE_PATH: &str = "path";
pub(crate) const RETRIEVAL_PROJECTION_INPUT_MODE_AST: &str = "ast";
pub(crate) const RETRIEVAL_PROJECTION_INPUT_MODE_SCIP: &str = "scip";
pub(crate) const RETRIEVAL_PROJECTION_FAMILY_PATH_WITNESS: &str = "path_witness";
pub(crate) const RETRIEVAL_PROJECTION_FAMILY_TEST_SUBJECT: &str = "test_subject";
pub(crate) const RETRIEVAL_PROJECTION_FAMILY_ENTRYPOINT_SURFACE: &str = "entrypoint_surface";
pub(crate) const RETRIEVAL_PROJECTION_FAMILY_PATH_RELATION: &str = "path_relation";
pub(crate) const RETRIEVAL_PROJECTION_FAMILY_SUBTREE_COVERAGE: &str = "subtree_coverage";
pub(crate) const RETRIEVAL_PROJECTION_FAMILY_PATH_SURFACE_TERM: &str = "path_surface_term";
pub(crate) const RETRIEVAL_PROJECTION_FAMILY_PATH_ANCHOR_SKETCH: &str = "path_anchor_sketch";
pub(crate) const TEST_SUBJECT_PROJECTION_HEURISTIC_VERSION: i64 = 1;
pub(crate) const ENTRYPOINT_SURFACE_PROJECTION_HEURISTIC_VERSION: i64 = 1;
pub(crate) const PATH_RELATION_PROJECTION_HEURISTIC_VERSION: i64 = 2;
pub(crate) const SUBTREE_COVERAGE_PROJECTION_HEURISTIC_VERSION: i64 = 1;
pub(crate) const PATH_SURFACE_TERM_PROJECTION_HEURISTIC_VERSION: i64 = 2;
pub(crate) const PATH_ANCHOR_SKETCH_PROJECTION_HEURISTIC_VERSION: i64 = 2;

/// Family versions used to select a searchable snapshot and a reusable indexing base.
/// Their order also contributes to the portable cache fingerprint.
pub(crate) fn required_retrieval_projection_versions() -> [(&'static str, i64); 7] {
    [
        (
            RETRIEVAL_PROJECTION_FAMILY_PATH_WITNESS,
            super::path_witness_projection::PATH_WITNESS_PROJECTION_HEURISTIC_VERSION,
        ),
        (
            RETRIEVAL_PROJECTION_FAMILY_TEST_SUBJECT,
            TEST_SUBJECT_PROJECTION_HEURISTIC_VERSION,
        ),
        (
            RETRIEVAL_PROJECTION_FAMILY_ENTRYPOINT_SURFACE,
            ENTRYPOINT_SURFACE_PROJECTION_HEURISTIC_VERSION,
        ),
        (
            RETRIEVAL_PROJECTION_FAMILY_PATH_RELATION,
            PATH_RELATION_PROJECTION_HEURISTIC_VERSION,
        ),
        (
            RETRIEVAL_PROJECTION_FAMILY_SUBTREE_COVERAGE,
            SUBTREE_COVERAGE_PROJECTION_HEURISTIC_VERSION,
        ),
        (
            RETRIEVAL_PROJECTION_FAMILY_PATH_SURFACE_TERM,
            PATH_SURFACE_TERM_PROJECTION_HEURISTIC_VERSION,
        ),
        (
            RETRIEVAL_PROJECTION_FAMILY_PATH_ANCHOR_SKETCH,
            PATH_ANCHOR_SKETCH_PROJECTION_HEURISTIC_VERSION,
        ),
    ]
}

/// Restrict outgoing relations, not the set of files eligible as targets.
#[derive(Clone, Copy)]
pub(crate) enum Sources<'a> {
    All,
    Only(&'a BTreeSet<String>),
}

impl Sources<'_> {
    pub(crate) fn contains(self, path: &str) -> bool {
        match self {
            Self::All => true,
            Self::Only(paths) => paths.contains(path),
        }
    }
}

/// Inserts into an ascending list that keeps only its `limit` smallest distinct values.
pub(crate) fn insert_bounded<T: Ord>(kept: &mut Vec<T>, value: T, limit: usize) {
    if kept.len() == limit && kept.last().is_some_and(|largest| *largest <= value) {
        return;
    }
    if let Err(position) = kept.binary_search(&value) {
        kept.insert(position, value);
        kept.truncate(limit);
    }
}

pub(crate) use ast::{KnownFiles, ReadSources, changed_links, has_symbol_relations, stored_links};
pub(crate) use builders::{
    build_path_anchor_sketch_projection_records, build_path_relation_projection_records,
    build_path_surface_term_projection_records, build_subtree_coverage_projection_records,
    sources_with_other_path_relations,
};
pub(crate) use bundle::{
    ChangedPathRows, PathRows, RelationInputs, add_groups_that_differ,
    build_retrieval_projection_bundle, read_files, test_links_in_order,
};
pub(crate) use file_rows::{file_may_have_terms, read_file_rows, words_in_any_case};
use normalize::normalize_path_anchor_sketch_projection_records;
pub(crate) use normalize::normalize_path_relation_projection_records;
pub(crate) use scip::{
    augment_path_relation_projection_records_with_scip_evidence, current_scip_key,
    scip_anchors_by_path,
};
