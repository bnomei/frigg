//! Retrieval projection bundle assembly for a manifest snapshot.
//!
//! Orchestrates path-, AST-, and SCIP-backed builders into one `RetrievalProjectionBundle` with
//! versioned heuristic metadata for each projection family.

use std::collections::{BTreeSet, HashSet};
use std::path::Path;

use rayon::prelude::*;

use crate::domain::FriggResult;
use crate::storage::{
    EntrypointSurfaceProjection, LinkNames, PathRelationProjection, PathWitnessProjection,
    RetrievalProjectionBundle, RetrievalProjectionHeadRecord, SourceFactsRecord,
    SubtreeCoverageProjection, TestSubjectProjection,
};

use super::super::overlay_projection::{
    build_entrypoint_surface_projection_records_from_paths,
    decode_entrypoint_surface_projection_records, decode_test_subject_projection_records,
    encode_test_subject_projection_records, link_tests_to_subjects,
};
use super::super::path_witness_projection::{
    PATH_WITNESS_PROJECTION_HEURISTIC_VERSION, StoredPathWitnessProjection,
    build_path_witness_projection_records_from_paths, decode_path_witness_projection_records,
};
use super::ast::{
    KnownFiles, has_symbol_relations, push_symbol_relations, read_sources, stored_links,
};
use super::{
    ENTRYPOINT_SURFACE_PROJECTION_HEURISTIC_VERSION,
    PATH_ANCHOR_SKETCH_PROJECTION_HEURISTIC_VERSION, PATH_RELATION_PROJECTION_HEURISTIC_VERSION,
    PATH_SURFACE_TERM_PROJECTION_HEURISTIC_VERSION, RETRIEVAL_PROJECTION_FAMILY_ENTRYPOINT_SURFACE,
    RETRIEVAL_PROJECTION_FAMILY_PATH_ANCHOR_SKETCH, RETRIEVAL_PROJECTION_FAMILY_PATH_RELATION,
    RETRIEVAL_PROJECTION_FAMILY_PATH_SURFACE_TERM, RETRIEVAL_PROJECTION_FAMILY_PATH_WITNESS,
    RETRIEVAL_PROJECTION_FAMILY_SUBTREE_COVERAGE, RETRIEVAL_PROJECTION_FAMILY_TEST_SUBJECT,
    SUBTREE_COVERAGE_PROJECTION_HEURISTIC_VERSION, Sources,
    TEST_SUBJECT_PROJECTION_HEURISTIC_VERSION, build_path_relation_projection_records,
    build_subtree_coverage_projection_records, normalize_path_anchor_sketch_projection_records,
    normalize_path_relation_projection_records,
};

/// Rows that follow from the paths of all files.
#[derive(Default)]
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
        Sources::All,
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

/// Like [`build_path_rows`], with only the relations from some files.
fn build_path_relations(paths: &[String], affected: &AffectedRelations) -> FriggResult<PathRows> {
    let sources = affected.sources.iter().cloned().collect::<Vec<_>>();
    let entrypoint_surface = build_entrypoint_surface_projection_records_from_paths(&sources);
    let decoded_path_witness = paths
        .par_iter()
        .map(|path| StoredPathWitnessProjection::from_path(path))
        .collect::<Vec<_>>();
    let path_relations = build_path_relation_projection_records(
        Sources::Only(&affected.sources),
        &decoded_path_witness,
        &decode_test_subject_projection_records(&affected.test_subjects)?,
        &decode_entrypoint_surface_projection_records(&entrypoint_surface)?,
    );
    Ok(PathRows {
        decoded_path_witness,
        path_relations,
        ..PathRows::default()
    })
}

/// Relations that an edit can change although it adds and removes no files.
pub(crate) struct AffectedRelations {
    /// PHP and Blade files whose names or references changed, and those that refer to a name that a
    /// file declares now and did not before, or the other way around.
    pub(crate) sources: BTreeSet<String>,
    /// Unchanged files among the sources, and those that declare a name that a source refers to.
    pub(crate) linked: Vec<String>,
    /// Stored links from those sources that are tests. They follow from the list of files.
    pub(crate) test_subjects: Vec<TestSubjectProjection>,
}

pub(crate) enum ChangedRelations {
    None,
    Affected(AffectedRelations),
    All,
}

/// How the files of a new snapshot differ from those of an earlier one.
pub(crate) struct FileChanges {
    /// New files, and files whose stored rows or facts came from another text.
    pub(crate) to_read: Vec<String>,
    pub(crate) removed: Vec<String>,
    /// Whether files were added or removed.
    pub(crate) other_paths: bool,
    /// A file keeps only a few relations, chosen from those of all kinds, so a new file of any
    /// language can also displace those between PHP files.
    pub(crate) relations: ChangedRelations,
    /// Files whose stored facts are not those of their listed content.
    pub(crate) outdated_facts: HashSet<String>,
}

/// Builds the projections of a snapshot.
///
/// With `changes`, the result has heads and rows only of the families that can differ from those of
/// the earlier snapshot. Without a head it has the search terms and anchors of the files that it read,
/// and the relations from the sources if only some of them are affected.
///
/// The facts of parsed files go to `on_parsed` a batch at a time, so they can be stored for other
/// requests and the next run meanwhile.
pub(crate) fn build_retrieval_projection_bundle(
    repository_id: &str,
    workspace_root: &Path,
    manifest_paths: &[String],
    known: &KnownFiles<'_>,
    changes: Option<&FileChanges>,
    on_parsed: impl FnMut(Vec<(SourceFactsRecord, LinkNames)>),
) -> FriggResult<RetrievalProjectionBundle> {
    let to_read = changes.map_or(manifest_paths, |changes| &changes.to_read);
    let relations = changes.map_or(&ChangedRelations::All, |changes| &changes.relations);
    let relation_sources = match relations {
        ChangedRelations::Affected(affected) => Sources::Only(&affected.sources),
        _ => Sources::All,
    };
    // Neither of the two runs on a thread of the pool. They give it one piece of work after the
    // other, and it takes those of other requests in between.
    let (path_rows, mut sources) = std::thread::scope(|scope| {
        let path_rows = match relations {
            ChangedRelations::None => None,
            ChangedRelations::Affected(affected) => {
                Some(scope.spawn(|| build_path_relations(manifest_paths, affected)))
            }
            ChangedRelations::All => Some(scope.spawn(|| build_path_rows(manifest_paths))),
        };
        let mut sources = read_sources(workspace_root, to_read, known, on_parsed);
        let all_linked;
        let linked = match relations {
            ChangedRelations::Affected(affected) => affected.linked.as_slice(),
            ChangedRelations::All if changes.is_some() => {
                let read = to_read.iter().collect::<HashSet<_>>();
                let linked = manifest_paths.iter();
                all_linked = linked
                    .filter(|path| has_symbol_relations(path) && !read.contains(path))
                    .cloned()
                    .collect::<Vec<_>>();
                &all_linked
            }
            _ => &[],
        };
        let links = stored_links(workspace_root, linked, known);
        sources.linked.extend(links);
        let path_rows = path_rows.map(|path_rows| {
            path_rows
                .join()
                .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
        });
        (path_rows, sources)
    });
    let mut path_rows = path_rows.transpose()?;
    if let Some(path_rows) = &mut path_rows {
        push_symbol_relations(
            std::mem::take(&mut sources.linked),
            relation_sources,
            &path_rows.decoded_path_witness,
            &mut path_rows.path_relations,
        );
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
        let witness_of_read_files;
        let (path_witness, path_relations) = match &mut path_rows {
            Some(path_rows) => (
                &path_rows.decoded_path_witness,
                Some(&mut path_rows.path_relations),
            ),
            None => {
                witness_of_read_files = to_read
                    .iter()
                    .map(|path| StoredPathWitnessProjection::from_path(path))
                    .collect::<Vec<_>>();
                (&witness_of_read_files, None)
            }
        };
        let read = changes.map(|_| to_read.iter().map(String::as_str).collect::<HashSet<_>>());
        super::scip::apply_scip_projection_contributions(
            repository_id,
            scip_artifacts,
            path_witness,
            path_relations,
            |path| read.as_ref().is_none_or(|read| read.contains(path)),
            &mut path_anchor_sketches,
        );
        normalize_path_anchor_sketch_projection_records(&mut path_anchor_sketches);
    }

    let mut bundle = RetrievalProjectionBundle {
        scip_key,
        outdated_paths: sources.outdated_paths,
        path_surface_terms,
        path_anchor_sketches,
        ..Default::default()
    };
    if changes.is_none() {
        bundle.heads.extend([
            head(
                RETRIEVAL_PROJECTION_FAMILY_PATH_SURFACE_TERM,
                PATH_SURFACE_TERM_PROJECTION_HEURISTIC_VERSION,
                bundle.path_surface_terms.len(),
            ),
            head(
                RETRIEVAL_PROJECTION_FAMILY_PATH_ANCHOR_SKETCH,
                PATH_ANCHOR_SKETCH_PROJECTION_HEURISTIC_VERSION,
                bundle.path_anchor_sketches.len(),
            ),
        ]);
    }
    let Some(path_rows) = path_rows else {
        return Ok(bundle);
    };
    bundle.path_relations = path_rows.path_relations;
    // SCIP files relate all files.
    let relations = &mut bundle.path_relations;
    relations.retain(|relation| relation_sources.contains(&relation.src_path));
    normalize_path_relation_projection_records(relations);
    if matches!(relation_sources, Sources::Only(_)) {
        return Ok(bundle);
    }
    bundle.heads.push(head(
        RETRIEVAL_PROJECTION_FAMILY_PATH_RELATION,
        PATH_RELATION_PROJECTION_HEURISTIC_VERSION,
        bundle.path_relations.len(),
    ));
    if changes.is_none_or(|changes| changes.other_paths) {
        bundle.path_witness = path_rows.path_witness;
        bundle.test_subject = path_rows.test_subject;
        bundle.entrypoint_surface = path_rows.entrypoint_surface;
        bundle.subtree_coverage = path_rows.subtree_coverage;
        bundle.heads.extend([
            head(
                RETRIEVAL_PROJECTION_FAMILY_PATH_WITNESS,
                PATH_WITNESS_PROJECTION_HEURISTIC_VERSION,
                bundle.path_witness.len(),
            ),
            head(
                RETRIEVAL_PROJECTION_FAMILY_TEST_SUBJECT,
                TEST_SUBJECT_PROJECTION_HEURISTIC_VERSION,
                bundle.test_subject.len(),
            ),
            head(
                RETRIEVAL_PROJECTION_FAMILY_ENTRYPOINT_SURFACE,
                ENTRYPOINT_SURFACE_PROJECTION_HEURISTIC_VERSION,
                bundle.entrypoint_surface.len(),
            ),
            head(
                RETRIEVAL_PROJECTION_FAMILY_SUBTREE_COVERAGE,
                SUBTREE_COVERAGE_PROJECTION_HEURISTIC_VERSION,
                bundle.subtree_coverage.len(),
            ),
        ]);
    }
    Ok(bundle)
}

fn head(family: &str, heuristic_version: i64, row_count: usize) -> RetrievalProjectionHeadRecord {
    RetrievalProjectionHeadRecord {
        family: family.to_owned(),
        heuristic_version,
        row_count,
    }
}
