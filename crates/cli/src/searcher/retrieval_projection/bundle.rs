//! Retrieval projection bundle assembly for a manifest snapshot.
//!
//! Orchestrates path-, AST-, and SCIP-backed builders into one `RetrievalProjectionBundle` with
//! versioned heuristic metadata for each projection family.

use std::collections::HashMap;
use std::path::Path;

use crate::domain::FriggResult;
use crate::storage::{
    EntrypointSurfaceProjection, PathRelationProjection, PathWitnessProjection,
    RetrievalProjectionBundle, SourceFactsRecord, SubtreeCoverageProjection, TestSubjectProjection,
};

use super::super::overlay_projection::{
    build_entrypoint_surface_projection_records_from_paths,
    decode_entrypoint_surface_projection_records, encode_test_subject_projection_records,
    link_tests_to_subjects,
};
use super::super::path_witness_projection::{
    PATH_WITNESS_PROJECTION_HEURISTIC_VERSION, StoredPathWitnessProjection,
    build_path_witness_projection_records_from_paths, decode_path_witness_projection_records,
};
use super::ast::{push_symbol_relations, read_sources};
use super::{
    ENTRYPOINT_SURFACE_PROJECTION_HEURISTIC_VERSION,
    PATH_ANCHOR_SKETCH_PROJECTION_HEURISTIC_VERSION, PATH_RELATION_PROJECTION_HEURISTIC_VERSION,
    PATH_SURFACE_TERM_PROJECTION_HEURISTIC_VERSION, RETRIEVAL_PROJECTION_FAMILY_ENTRYPOINT_SURFACE,
    RETRIEVAL_PROJECTION_FAMILY_PATH_ANCHOR_SKETCH, RETRIEVAL_PROJECTION_FAMILY_PATH_RELATION,
    RETRIEVAL_PROJECTION_FAMILY_PATH_SURFACE_TERM, RETRIEVAL_PROJECTION_FAMILY_PATH_WITNESS,
    RETRIEVAL_PROJECTION_FAMILY_SUBTREE_COVERAGE, RETRIEVAL_PROJECTION_FAMILY_TEST_SUBJECT,
    RETRIEVAL_PROJECTION_INPUT_MODE_AST, RETRIEVAL_PROJECTION_INPUT_MODE_PATH,
    SUBTREE_COVERAGE_PROJECTION_HEURISTIC_VERSION, TEST_SUBJECT_PROJECTION_HEURISTIC_VERSION,
    build_path_relation_projection_records, build_subtree_coverage_projection_records,
    normalize_path_anchor_sketch_projection_records, normalize_path_relation_projection_records,
};

pub(super) struct RetrievalProjectionInputModes {
    pub(super) path_relation: std::collections::BTreeSet<String>,
    pub(super) path_surface_term: std::collections::BTreeSet<String>,
    pub(super) path_anchor_sketch: std::collections::BTreeSet<String>,
}

/// Rows that follow from the paths of all files.
struct PathRows {
    path_witness: Vec<PathWitnessProjection>,
    decoded_path_witness: Vec<StoredPathWitnessProjection>,
    test_subject: Vec<TestSubjectProjection>,
    entrypoint_surface: Vec<EntrypointSurfaceProjection>,
    path_relations: Vec<PathRelationProjection>,
    subtree_coverage: Vec<SubtreeCoverageProjection>,
}

fn build_path_rows(paths: &[String]) -> FriggResult<PathRows> {
    let path_witness = build_path_witness_projection_records_from_paths(paths);
    let decoded_path_witness = decode_path_witness_projection_records(&path_witness);
    let test_links = link_tests_to_subjects(&decoded_path_witness);
    let entrypoint_surface = build_entrypoint_surface_projection_records_from_paths(paths);
    let path_relations = build_path_relation_projection_records(
        &decoded_path_witness,
        &test_links,
        &decode_entrypoint_surface_projection_records(&entrypoint_surface)?,
    );
    let subtree_coverage = build_subtree_coverage_projection_records(&decoded_path_witness);
    Ok(PathRows {
        path_witness,
        decoded_path_witness,
        test_subject: encode_test_subject_projection_records(&test_links),
        entrypoint_surface,
        path_relations,
        subtree_coverage,
    })
}

/// Builds every projection family of a snapshot.
///
/// Files listed in `unchanged_facts` are not parsed. The facts of the others go to `on_parsed` a
/// batch at a time, so they can be stored for other requests and the next run meanwhile.
pub(crate) fn build_retrieval_projection_bundle(
    repository_id: &str,
    workspace_root: &Path,
    manifest_paths: &[String],
    unchanged_facts: &HashMap<String, Vec<u8>>,
    on_parsed: impl FnMut(Vec<SourceFactsRecord>),
) -> FriggResult<RetrievalProjectionBundle> {
    // Neither of the two runs on a thread of the pool. They give it one piece of work after the
    // other, and it takes those of other requests in between.
    let (path_rows, sources) = std::thread::scope(|scope| {
        let path_rows = scope.spawn(|| build_path_rows(manifest_paths));
        let sources = read_sources(workspace_root, manifest_paths, unchanged_facts, on_parsed);
        let path_rows = path_rows
            .join()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
        (path_rows, sources)
    });
    let PathRows {
        path_witness,
        decoded_path_witness,
        test_subject,
        entrypoint_surface,
        mut path_relations,
        subtree_coverage,
    } = path_rows?;

    let from_path = || [RETRIEVAL_PROJECTION_INPUT_MODE_PATH.to_owned()].into();
    let mut input_modes = RetrievalProjectionInputModes {
        path_relation: from_path(),
        path_surface_term: from_path(),
        path_anchor_sketch: from_path(),
    };
    if push_symbol_relations(sources.linked, &decoded_path_witness, &mut path_relations) {
        input_modes
            .path_relation
            .insert(RETRIEVAL_PROJECTION_INPUT_MODE_AST.to_owned());
    }
    if sources.has_symbols {
        for modes in [
            &mut input_modes.path_surface_term,
            &mut input_modes.path_anchor_sketch,
        ] {
            modes.insert(RETRIEVAL_PROJECTION_INPUT_MODE_AST.to_owned());
        }
    }
    let mut path_surface_terms = Vec::with_capacity(sources.rows.len());
    let mut path_anchor_sketches = Vec::new();
    for rows in sources.rows {
        path_surface_terms.push(rows.surface_terms);
        path_anchor_sketches.extend(rows.anchors);
    }

    let scip_artifacts = super::scip::read_scip_artifact_inputs(workspace_root);
    let scip_key = super::scip::scip_input_key(&scip_artifacts);
    if !scip_artifacts.is_empty() {
        super::scip::apply_scip_projection_contributions(
            repository_id,
            scip_artifacts,
            &decoded_path_witness,
            &mut path_relations,
            &mut path_anchor_sketches,
            &mut input_modes,
        );
        normalize_path_anchor_sketch_projection_records(&mut path_anchor_sketches);
    }
    normalize_path_relation_projection_records(&mut path_relations);

    Ok(RetrievalProjectionBundle {
        scip_key,
        heads: vec![
            head(
                RETRIEVAL_PROJECTION_FAMILY_PATH_WITNESS,
                PATH_WITNESS_PROJECTION_HEURISTIC_VERSION,
                path_witness.len(),
                &[RETRIEVAL_PROJECTION_INPUT_MODE_PATH.to_owned()],
            ),
            head(
                RETRIEVAL_PROJECTION_FAMILY_TEST_SUBJECT,
                TEST_SUBJECT_PROJECTION_HEURISTIC_VERSION,
                test_subject.len(),
                &[RETRIEVAL_PROJECTION_INPUT_MODE_PATH.to_owned()],
            ),
            head(
                RETRIEVAL_PROJECTION_FAMILY_ENTRYPOINT_SURFACE,
                ENTRYPOINT_SURFACE_PROJECTION_HEURISTIC_VERSION,
                entrypoint_surface.len(),
                &[RETRIEVAL_PROJECTION_INPUT_MODE_PATH.to_owned()],
            ),
            head(
                RETRIEVAL_PROJECTION_FAMILY_PATH_RELATION,
                PATH_RELATION_PROJECTION_HEURISTIC_VERSION,
                path_relations.len(),
                &input_modes
                    .path_relation
                    .iter()
                    .cloned()
                    .collect::<Vec<_>>(),
            ),
            head(
                RETRIEVAL_PROJECTION_FAMILY_SUBTREE_COVERAGE,
                SUBTREE_COVERAGE_PROJECTION_HEURISTIC_VERSION,
                subtree_coverage.len(),
                &[RETRIEVAL_PROJECTION_INPUT_MODE_PATH.to_owned()],
            ),
            head(
                RETRIEVAL_PROJECTION_FAMILY_PATH_SURFACE_TERM,
                PATH_SURFACE_TERM_PROJECTION_HEURISTIC_VERSION,
                path_surface_terms.len(),
                &input_modes
                    .path_surface_term
                    .iter()
                    .cloned()
                    .collect::<Vec<_>>(),
            ),
            head(
                RETRIEVAL_PROJECTION_FAMILY_PATH_ANCHOR_SKETCH,
                PATH_ANCHOR_SKETCH_PROJECTION_HEURISTIC_VERSION,
                path_anchor_sketches.len(),
                &input_modes
                    .path_anchor_sketch
                    .iter()
                    .cloned()
                    .collect::<Vec<_>>(),
            ),
        ],
        path_witness,
        test_subject,
        entrypoint_surface,
        path_relations,
        subtree_coverage,
        path_surface_terms,
        path_anchor_sketches,
    })
}

fn head(
    family: &str,
    heuristic_version: i64,
    row_count: usize,
    input_modes: &[String],
) -> crate::storage::RetrievalProjectionHeadRecord {
    crate::storage::RetrievalProjectionHeadRecord {
        family: family.to_owned(),
        heuristic_version,
        input_modes: input_modes.to_vec(),
        row_count,
    }
}
