//! Retrieval projection bundle assembly for a manifest snapshot.
//!
//! Orchestrates path-, AST-, and SCIP-backed builders into one `RetrievalProjectionBundle` with
//! versioned heuristic metadata for each projection family.

use std::collections::{BTreeSet, HashMap, HashSet};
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
use super::ast::{KnownFiles, LinkedSource, ReadSources, push_symbol_relations, read_sources};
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

/// What follows from the paths of files.
pub(crate) struct PathRows {
    path_witness: Vec<StoredPathWitnessProjection>,
    relations: Vec<PathRelationProjection>,
    /// Rows of the families that follow from the list of files alone, if they are needed.
    families: Option<PathFamilies>,
}

struct PathFamilies {
    path_witness: Vec<PathWitnessProjection>,
    test_subject: Vec<TestSubjectProjection>,
    entrypoint_surface: Vec<EntrypointSurfaceProjection>,
    subtree_coverage: Vec<SubtreeCoverageProjection>,
}

impl PathRows {
    /// Builds everything that follows from the list of all files.
    pub(crate) fn of_all_files(paths: &[String]) -> FriggResult<Self> {
        let path_witness = build_path_witness_projection_records_from_paths(paths);
        let decoded_path_witness = decode_path_witness_projection_records(&path_witness);
        let test_links = link_tests_to_subjects(&decoded_path_witness);
        let entrypoint_surface = build_entrypoint_surface_projection_records_from_paths(paths);
        let relations = build_path_relation_projection_records(
            Sources::All,
            &decoded_path_witness,
            &test_links,
            &decode_entrypoint_surface_projection_records(&entrypoint_surface)?,
        );
        let mut test_subject = encode_test_subject_projection_records(&test_links);
        test_subject.par_sort_by(|left, right| {
            (&left.test_path, &left.subject_path).cmp(&(&right.test_path, &right.subject_path))
        });
        let subtree_coverage = build_subtree_coverage_projection_records(&decoded_path_witness);
        Ok(Self {
            path_witness: decoded_path_witness,
            relations,
            families: Some(PathFamilies {
                path_witness,
                test_subject,
                entrypoint_surface,
                subtree_coverage,
            }),
        })
    }

    /// Builds only the relations from `sources`. `test_subjects` are the links from those of them
    /// that are tests.
    pub(crate) fn of_sources(
        paths: &[String],
        sources: &BTreeSet<String>,
        test_subjects: &[TestSubjectProjection],
    ) -> FriggResult<Self> {
        Self::relations_from(Sources::Only(sources), paths, test_subjects)
    }

    fn relations_from(
        sources: Sources<'_>,
        paths: &[String],
        test_subjects: &[TestSubjectProjection],
    ) -> FriggResult<Self> {
        let source_paths = match sources {
            Sources::All => paths,
            Sources::Only(sources) => &sources.iter().cloned().collect::<Vec<_>>(),
        };
        let entrypoint_surface =
            build_entrypoint_surface_projection_records_from_paths(source_paths);
        let path_witness = paths
            .par_iter()
            .map(|path| StoredPathWitnessProjection::from_path(path))
            .collect::<Vec<_>>();
        let relations = build_path_relation_projection_records(
            sources,
            &path_witness,
            &decode_test_subject_projection_records(test_subjects)?,
            &decode_entrypoint_surface_projection_records(&entrypoint_surface)?,
        );
        Ok(Self {
            path_witness,
            relations,
            families: None,
        })
    }

    /// Files with other relations here than among `earlier_paths`, whose tests had the links
    /// `earlier_test_subjects`.
    pub(crate) fn sources_that_differ(
        &self,
        earlier_paths: &[String],
        earlier_test_subjects: &[TestSubjectProjection],
    ) -> FriggResult<BTreeSet<String>> {
        let earlier = Self::relations_from(Sources::All, earlier_paths, &[])?;
        // The links of tests take the most time to find, so the stored ones stand for the earlier.
        let without_tests = |rows: &Self| {
            let rows = rows.relations.iter();
            let rows = rows.filter(|row| row.relation_kind != "test_subject");
            rows.cloned().collect::<Vec<_>>()
        };
        let test_subjects = (self.families.as_ref()).map_or(&[][..], |rows| &rows.test_subject);
        let mut sources = BTreeSet::new();
        add_groups_that_differ(
            [&earlier.relations, &without_tests(self)],
            |row| &row.src_path,
            &mut sources,
        );
        add_groups_that_differ(
            [earlier_test_subjects, test_subjects],
            |row| &row.test_path,
            &mut sources,
        );
        Ok(sources)
    }
}

/// Adds the files that do not have the same rows on both sides. The rows of a file stand together.
fn add_groups_that_differ<R: PartialEq>(
    sides: [&[R]; 2],
    file: impl Fn(&R) -> &String,
    files: &mut BTreeSet<String>,
) {
    let mut rows_by_file = HashMap::<&String, [&[R]; 2]>::new();
    for (side, rows) in sides.into_iter().enumerate() {
        for rows in rows.chunk_by(|left, right| file(left) == file(right)) {
            rows_by_file.entry(file(&rows[0])).or_default()[side] = rows;
        }
    }
    let differ = rows_by_file
        .into_iter()
        .filter(|(_, [left, right])| left != right);
    files.extend(differ.map(|(file, _)| file.clone()));
}

/// What the relations between files are built from.
pub(crate) struct RelationInputs {
    /// Files whose relations are built, if not those of all files.
    pub(crate) sources: Option<BTreeSet<String>>,
    pub(crate) path_rows: PathRows,
    /// PHP and Blade files that were not read, among them all that declare a name to which a source
    /// refers.
    pub(crate) linked: Vec<LinkedSource>,
}

/// Reads `to_read` and builds the rows that follow from the paths of `all_files` at the same time.
///
/// The facts of parsed files go to `on_parsed` a batch at a time, so they can be stored for other
/// requests and the next run meanwhile.
pub(crate) fn read_files(
    workspace_root: &Path,
    to_read: &[String],
    known: &KnownFiles<'_>,
    all_files: Option<&[String]>,
    on_parsed: impl FnMut(Vec<(SourceFactsRecord, LinkNames)>),
) -> FriggResult<(ReadSources, Option<PathRows>)> {
    // Neither of the two runs on a thread of the pool. They give it one piece of work after the
    // other, and it takes those of other requests in between.
    std::thread::scope(|scope| {
        let path_rows = all_files.map(|paths| scope.spawn(|| PathRows::of_all_files(paths)));
        let read = read_sources(workspace_root, to_read, known, on_parsed);
        let path_rows = path_rows.map(|path_rows| {
            path_rows
                .join()
                .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
        });
        Ok((read, path_rows.transpose()?))
    })
}

/// Builds the projections of a snapshot from the files that were read.
///
/// `read_paths` names them if they are not all files. Rows that replace only those of some files have
/// no head: the search terms and anchors of these files, and the relations from some sources.
pub(crate) fn build_retrieval_projection_bundle(
    repository_id: &str,
    workspace_root: &Path,
    read_paths: Option<&[String]>,
    read: ReadSources,
    relations: Option<RelationInputs>,
) -> RetrievalProjectionBundle {
    let mut path_surface_terms = Vec::with_capacity(read.rows.len());
    let mut path_anchor_sketches = Vec::new();
    for rows in read.rows {
        path_surface_terms.push(rows.surface_terms);
        path_anchor_sketches.extend(rows.anchors);
    }
    let mut bundle = RetrievalProjectionBundle {
        outdated_paths: read.outdated_paths,
        path_surface_terms,
        ..Default::default()
    };

    let mut path_witness = Vec::new();
    let mut path_relations = None;
    if let Some(relations) = relations {
        let sources = relations
            .sources
            .as_ref()
            .map_or(Sources::All, Sources::Only);
        let mut rows = relations.path_rows.relations;
        path_witness = relations.path_rows.path_witness;
        let mut linked = read.linked;
        linked.extend(relations.linked);
        push_symbol_relations(linked, sources, &path_witness, &mut rows);
        path_relations = Some((rows, relations.sources));
        if let Some(families) = relations.path_rows.families {
            bundle.path_witness = families.path_witness;
            bundle.test_subject = families.test_subject;
            bundle.entrypoint_surface = families.entrypoint_surface;
            bundle.subtree_coverage = families.subtree_coverage;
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
    }

    let scip_artifacts = super::scip::read_scip_artifact_inputs(workspace_root);
    bundle.scip_key = super::scip::scip_input_key(&scip_artifacts);
    if !scip_artifacts.is_empty() {
        if path_relations.is_none() {
            let read_paths = read_paths.unwrap_or_default().iter();
            path_witness = read_paths
                .map(|path| StoredPathWitnessProjection::from_path(path))
                .collect();
        }
        let read = read_paths.map(|paths| paths.iter().map(String::as_str).collect::<HashSet<_>>());
        super::scip::apply_scip_projection_contributions(
            repository_id,
            scip_artifacts,
            &path_witness,
            path_relations.as_mut().map(|(rows, _)| rows),
            |path| read.as_ref().is_none_or(|read| read.contains(path)),
            &mut path_anchor_sketches,
        );
        normalize_path_anchor_sketch_projection_records(&mut path_anchor_sketches);
    }
    bundle.path_anchor_sketches = path_anchor_sketches;

    if let Some((mut rows, sources)) = path_relations {
        if let Some(sources) = &sources {
            // Paths and SCIP files relate all files.
            rows.retain(|relation| sources.contains(&relation.src_path));
        }
        normalize_path_relation_projection_records(&mut rows);
        match sources {
            Some(sources) => bundle.relation_sources = sources,
            None => bundle.heads.push(head(
                RETRIEVAL_PROJECTION_FAMILY_PATH_RELATION,
                PATH_RELATION_PROJECTION_HEURISTIC_VERSION,
                rows.len(),
            )),
        }
        bundle.path_relations = rows;
    }
    if read_paths.is_none() {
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
    bundle
}

fn head(family: &str, heuristic_version: i64, row_count: usize) -> RetrievalProjectionHeadRecord {
    RetrievalProjectionHeadRecord {
        family: family.to_owned(),
        heuristic_version,
        row_count,
    }
}
