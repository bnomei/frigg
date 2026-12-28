//! Deterministic normalization and per-path caps for retrieval projection rows.
//!
//! Sorts, deduplicates, and bounds relation, anchor-sketch, and surface-term projections before
//! they are persisted or loaded into the projection service cache.

use rayon::prelude::*;

use super::RETRIEVAL_PROJECTION_INPUT_MODE_SCIP;
use crate::storage::{
    PathAnchorSketchProjection, PathRelationProjection, PathSurfaceTermProjection,
};

const MAX_RELATIONS_PER_SOURCE: usize = 8;
pub(super) const MAX_ANCHOR_SKETCHES_PER_PATH: usize = 3;
const MAX_SURFACE_TERMS_PER_PATH: usize = 24;

pub(crate) fn normalize_path_relation_projection_records(rows: &mut Vec<PathRelationProjection>) {
    rows.par_sort_by(|left, right| {
        left.src_path
            .cmp(&right.src_path)
            .then(left.dst_path.cmp(&right.dst_path))
            .then(left.relation_kind.cmp(&right.relation_kind))
            .then(left.evidence_source.cmp(&right.evidence_source))
            .then(right.score_hint.cmp(&left.score_hint))
            .then(left.src_symbol_id.cmp(&right.src_symbol_id))
            .then(left.dst_symbol_id.cmp(&right.dst_symbol_id))
    });
    rows.dedup_by(|left, right| {
        left.src_path == right.src_path
            && left.dst_path == right.dst_path
            && left.relation_kind == right.relation_kind
            && left.evidence_source == right.evidence_source
            && left.src_symbol_id == right.src_symbol_id
            && left.dst_symbol_id == right.dst_symbol_id
    });

    let mut bounded = Vec::new();
    let mut current_src = None::<String>;
    let mut current_group = Vec::<PathRelationProjection>::new();
    for row in std::mem::take(rows) {
        if current_src.as_deref() != Some(row.src_path.as_str()) {
            flush_bounded_relations(&mut bounded, &mut current_group);
            current_src = Some(row.src_path.clone());
        }
        current_group.push(row);
    }
    flush_bounded_relations(&mut bounded, &mut current_group);
    bounded.par_sort_by(|left, right| {
        left.src_path
            .cmp(&right.src_path)
            .then(left.dst_path.cmp(&right.dst_path))
            .then(left.relation_kind.cmp(&right.relation_kind))
            .then(left.evidence_source.cmp(&right.evidence_source))
    });
    *rows = bounded;
}

#[allow(clippy::ptr_arg)]
pub(crate) fn normalize_path_surface_term_projection_records(
    rows: &mut Vec<PathSurfaceTermProjection>,
) {
    rows.par_iter_mut().for_each(normalize_surface_terms);
    rows.sort_by(|left, right| left.path.cmp(&right.path));
}

pub(super) fn normalize_surface_terms(row: &mut PathSurfaceTermProjection) {
    let mut terms = std::mem::take(&mut row.term_weights)
        .into_iter()
        .collect::<Vec<_>>();
    // They are sorted by name, and this keeps the order of terms with the same weight.
    terms.sort_by_key(|(_, weight)| std::cmp::Reverse(*weight));
    terms.truncate(MAX_SURFACE_TERMS_PER_PATH);
    row.term_weights = terms.into_iter().collect();
    row.exact_terms.sort();
    row.exact_terms.dedup();
    row.exact_terms
        .retain(|term| row.term_weights.contains_key(term) || !term.is_empty());
    // Every symbol of the file added its terms, so most of the room is not used any more. The rows
    // of thousands of files stay in memory.
    row.exact_terms.shrink_to_fit();
}

pub(crate) fn normalize_path_anchor_sketch_projection_records(
    rows: &mut Vec<PathAnchorSketchProjection>,
) {
    rows.par_sort_by(anchor_sketch_order);
    cap_sorted_anchor_sketches(rows);
}

/// Like [`normalize_path_anchor_sketch_projection_records`] for the rows of one file, on one thread.
pub(super) fn normalize_anchor_sketches_of_one_file(rows: &mut Vec<PathAnchorSketchProjection>) {
    rows.sort_by(anchor_sketch_order);
    cap_sorted_anchor_sketches(rows);
}

fn anchor_sketch_order(
    left: &PathAnchorSketchProjection,
    right: &PathAnchorSketchProjection,
) -> std::cmp::Ordering {
    left.path
        .cmp(&right.path)
        .then(right.score_hint.cmp(&left.score_hint))
        .then(left.line.cmp(&right.line))
        .then(left.anchor_kind.cmp(&right.anchor_kind))
        .then(left.excerpt.cmp(&right.excerpt))
}

fn cap_sorted_anchor_sketches(rows: &mut Vec<PathAnchorSketchProjection>) {
    rows.dedup_by(|left, right| {
        left.path == right.path
            && left.line == right.line
            && left.anchor_kind == right.anchor_kind
            && left.excerpt == right.excerpt
    });

    let mut current_path = None::<String>;
    let mut next_rank = 0;
    rows.retain_mut(|row| {
        if current_path.as_deref() != Some(row.path.as_str()) {
            current_path = Some(row.path.clone());
            next_rank = 0;
        }
        row.anchor_rank = next_rank;
        next_rank += 1;
        row.terms.sort();
        row.terms.dedup();
        row.anchor_rank < MAX_ANCHOR_SKETCHES_PER_PATH
    });
}

fn flush_bounded_relations(
    output: &mut Vec<PathRelationProjection>,
    group: &mut Vec<PathRelationProjection>,
) {
    if group.is_empty() {
        return;
    }
    group.sort_by(|left, right| {
        right
            .score_hint
            .cmp(&left.score_hint)
            .then(left.dst_path.cmp(&right.dst_path))
            .then(left.relation_kind.cmp(&right.relation_kind))
            .then(left.evidence_source.cmp(&right.evidence_source))
    });
    // SCIP rows have their own limit, so they do not push out rows found from paths.
    let (mut scip, mut others) = std::mem::take(group)
        .into_iter()
        .partition::<Vec<_>, _>(|row| row.evidence_source == RETRIEVAL_PROJECTION_INPUT_MODE_SCIP);
    for rows in [&mut scip, &mut others] {
        rows.truncate(MAX_RELATIONS_PER_SOURCE);
        output.append(rows);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scip_relations_do_not_use_up_the_limit_of_other_relations() {
        let mut rows = ["path", "scip"]
            .into_iter()
            .flat_map(|source| (0..10).map(move |index| (source, index)))
            .map(|(source, index)| PathRelationProjection {
                src_path: "src/lib.rs".to_owned(),
                dst_path: format!("src/{source}_{index}.rs"),
                relation_kind: "symbol_reference".to_owned(),
                evidence_source: source.to_owned(),
                src_symbol_id: None,
                dst_symbol_id: None,
                src_family_bits: 0,
                dst_family_bits: 0,
                shared_terms: Vec::new(),
                score_hint: if source == "scip" { 120 } else { 24 },
            })
            .collect::<Vec<_>>();
        normalize_path_relation_projection_records(&mut rows);

        let kept = |source: &str| {
            rows.iter()
                .filter(|row| row.evidence_source == source)
                .count()
        };
        assert_eq!((kept("path"), kept("scip")), (8, 8));
    }

    #[test]
    fn a_path_keeps_its_strongest_surface_terms_and_the_first_names_among_equals() {
        let weights = (0..60).map(|number| (format!("term{number:02}"), 1 + number % 3));
        let mut row = PathSurfaceTermProjection {
            path: "src/main.rs".to_owned(),
            term_weights: weights.collect(),
            exact_terms: Vec::new(),
        };
        normalize_surface_terms(&mut row);
        let strongest = (0..60).filter(|number| number % 3 == 2);
        let next = (0..60).filter(|number| number % 3 == 1).take(4);
        let expected = strongest
            .chain(next)
            .map(|number| format!("term{number:02}"));
        assert!(
            row.term_weights
                .keys()
                .eq(&expected.collect::<std::collections::BTreeSet<_>>())
        );
    }
}
