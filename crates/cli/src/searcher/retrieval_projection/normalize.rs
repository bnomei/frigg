//! Deterministic normalization and per-path caps for retrieval projection rows.
//!
//! Sorts, deduplicates, and bounds relation, anchor-sketch, and surface-term projections before
//! they are persisted or loaded into the projection service cache.

use std::cmp::Reverse;

use rayon::prelude::*;

use super::{
    RETRIEVAL_PROJECTION_INPUT_MODE_AST, RETRIEVAL_PROJECTION_INPUT_MODE_SCIP, insert_bounded,
};
use crate::storage::{
    PathAnchorSketchProjection, PathRelationProjection, PathSurfaceTermProjection,
};

const MAX_RELATIONS_PER_SOURCE: usize = 8;
pub(super) const MAX_ANCHOR_SKETCHES_PER_PATH: usize = 3;
const MAX_SURFACE_TERMS_PER_PATH: usize = 24;

/// Sorts the relations and keeps the strongest of each source.
///
/// Ties are broken by what the rows say, never by where a symbol stands in its file. So an edit that
/// keeps the names and references of a file keeps all relations.
pub(crate) fn normalize_path_relation_projection_records(rows: &mut Vec<PathRelationProjection>) {
    rows.par_sort_by(|left, right| {
        left.src_path
            .cmp(&right.src_path)
            .then(left.dst_path.cmp(&right.dst_path))
            .then(left.relation_kind.cmp(&right.relation_kind))
            .then(left.evidence_source.cmp(&right.evidence_source))
            .then(right.score_hint.cmp(&left.score_hint))
            .then_with(|| left.shared_terms.cmp(&right.shared_terms))
    });
    // Equal rows from symbols come from different symbols of the file, and ranking counts each.
    rows.dedup_by(|left, right| {
        left.evidence_source != RETRIEVAL_PROJECTION_INPUT_MODE_AST
            && left.src_path == right.src_path
            && left.dst_path == right.dst_path
            && left.relation_kind == right.relation_kind
            && left.evidence_source == right.evidence_source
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

/// Sets the terms of a row from weights that belong together when their terms are equal.
///
/// All terms become exact terms, and the strongest ones keep their weight.
pub(super) fn set_surface_terms(
    row: &mut PathSurfaceTermProjection,
    mut terms: Vec<(String, u16)>,
) {
    terms.sort_unstable_by(|(left, _), (right, _)| left.cmp(right));
    terms.dedup_by(|(later, more), (first, weight)| {
        let same = later == first;
        if same {
            *weight = weight.saturating_add(*more);
        }
        same
    });
    // The terms are sorted by name, so the first names win among those with the same weight.
    let mut strongest = Vec::new();
    for (index, (_, weight)) in terms.iter().enumerate() {
        insert_bounded(
            &mut strongest,
            (Reverse(*weight), index),
            MAX_SURFACE_TERMS_PER_PATH,
        );
    }
    row.term_weights = strongest
        .into_iter()
        .map(|(Reverse(weight), index)| (terms[index].0.clone(), weight))
        .collect();
    row.exact_terms = terms.into_iter().map(|(term, _)| term).collect();
    // The rows of thousands of files stay in memory.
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
        // Every term comes twice, so its weight is a sum.
        let name = |number: u16| format!("term{number:02}");
        let weights = (0..60).map(|number| (name(number), 1 + number % 3));
        let more = (0..60).rev().map(|number| (name(number), 1));
        let mut row = PathSurfaceTermProjection {
            path: "src/main.rs".to_owned(),
            term_weights: Default::default(),
            exact_terms: Vec::new(),
        };
        set_surface_terms(&mut row, weights.chain(more).collect());
        assert!(row.exact_terms.iter().cloned().eq((0..60).map(name)));
        assert_eq!(row.term_weights["term02"], 4);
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
