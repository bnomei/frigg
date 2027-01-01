//! Revalidate stored test and entrypoint paths against current heuristics. Accumulate
//! witness bonuses in thousandths, tracking SCIP separately from lexical seed evidence.

use std::borrow::Cow;
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;

use crate::domain::{FriggError, FriggResult, PathClass, SourceClass};
use crate::languages::SymbolLanguage;
use crate::path_class::classify_repository_path;
use crate::searcher::lexical_channel::HybridPathWitnessQueryContext;
use crate::searcher::projection_service::{
    PathRelation, PathRelations, QuestionTerms, TermMatch, TestSubjectBlock, TestSubjectLink,
    TestSubjects,
};
use crate::searcher::query_terms::hybrid_term_overlaps_any;
use crate::searcher::retrieval_projection::{RETRIEVAL_PROJECTION_INPUT_MODE_SCIP, insert_bounded};
use crate::storage::{EntrypointSurfaceProjection, ProjectionRows, TestSubjectProjection};
use rayon::prelude::*;
use rustc_hash::FxHashMap;

use super::{
    GenericWitnessSurfaceFamily, HybridRankingIntent, StoredPathWitnessProjection,
    generic_surface_families_for_projection, generic_surface_families_from_bits,
    hybrid_identifier_tokens, hybrid_overlap_count, hybrid_path_overlap_tokens,
    hybrid_source_class, is_ci_workflow_path, is_entrypoint_build_workflow_path,
    is_entrypoint_runtime_path, is_runtime_config_artifact_path, is_scripts_ops_path,
    is_test_harness_path, is_test_support_path,
};

const MAX_TEST_SUBJECT_LINKS_PER_TEST: usize = 6;
const MAX_TEST_SUBJECT_LINKS_PER_SUBJECT: usize = 6;
const SHARED_TERM_POINTS: usize = 10;
const SAME_STEM_POINTS: usize = 6;
const SAME_LANGUAGE_POINTS: usize = 3;
const RUNTIME_SUBJECT_POINTS: usize = 2;
/// Upper bound on non-term points for a test and subject with different stems.
const MOST_PATH_POINTS: usize = SAME_LANGUAGE_POINTS + RUNTIME_SUBJECT_POINTS;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(in crate::searcher) struct PathOverlayBoost {
    pub(in crate::searcher) bonus_millis: u32,
    /// The part of `bonus_millis` that comes from SCIP relations.
    scip_bonus_millis: u32,
    provenance_ids: BTreeSet<String>,
    /// Compact references to contributors; only final matches need formatted provenance IDs.
    relations: Vec<LiftingRelation>,
}

/// Contributing relation identified by block and row position.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct LiftingRelation {
    block: u32,
    index: u32,
    lifts_source: bool,
    exact_term_match: bool,
    shares_terms: bool,
}

/// Limit displayed provenance independently of the number of contributing relations.
const NAMED_RELATIONS: usize = 3;

impl PathOverlayBoost {
    pub(in crate::searcher) fn merge(&mut self, other: Self) {
        self.bonus_millis = self.bonus_millis.saturating_add(other.bonus_millis);
        self.scip_bonus_millis = self
            .scip_bonus_millis
            .saturating_add(other.scip_bonus_millis);
        self.provenance_ids.extend(other.provenance_ids);
        self.relations.extend(other.relations);
    }

    /// Resolve provenance against the same relation blocks used to compute the boost.
    pub(in crate::searcher) fn provenance_ids(
        &self,
        relations: &PathRelations,
    ) -> BTreeSet<String> {
        let mut ids = self.provenance_ids.clone();
        let mut kinds = BTreeSet::new();
        for lifting in &self.relations {
            let block = &relations[lifting.block as usize];
            let kind = block.name(block.relation(lifting.index).kind);
            kinds.insert((kind, lifting.lifts_source));
        }
        if let Some(lifting) = self.relations.first() {
            // Every relation here lifts the same file.
            let block = &relations[lifting.block as usize];
            let relation = block.relation(lifting.index);
            let path = block.path(if lifting.lifts_source {
                relation.src
            } else {
                relation.dst
            });
            for (kind, lifts_source) in kinds {
                let direction = if lifts_source { "src" } else { "dst" };
                ids.insert(format!("overlay:path_relation:{kind}:{direction}:{path}"));
            }
        }
        let exact = self
            .relations
            .iter()
            .filter(|lifting| lifting.exact_term_match);
        let shared = self
            .relations
            .iter()
            .filter(|lifting| !lifting.exact_term_match && lifting.shares_terms);
        for lifting in exact.chain(shared).take(NAMED_RELATIONS) {
            let block = &relations[lifting.block as usize];
            let relation = block.relation(lifting.index);
            let [src, dst] = [relation.src, relation.dst].map(|path| block.path(path));
            let mut name =
                |what: &str| ids.insert(format!("overlay:path_relation:{what}:{src}:{dst}"));
            if lifting.exact_term_match {
                name("exact");
            }
            if lifting.shares_terms {
                name("shared");
            }
        }
        ids
    }

    pub(in crate::searcher) fn bonus_score(&self) -> f32 {
        self.bonus_millis as f32 / 1000.0
    }

    pub(in crate::searcher) fn bonus_millis_without_scip(&self) -> u32 {
        self.bonus_millis - self.scip_bonus_millis
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(in crate::searcher) struct TestSubjectProjectionFlags {
    pub(in crate::searcher) exact_stem_match: bool,
    pub(in crate::searcher) same_language: bool,
    pub(in crate::searcher) runtime_subject: bool,
    pub(in crate::searcher) support_subject: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StoredTestSubjectProjection {
    pub(in crate::searcher) test_path: String,
    pub(in crate::searcher) subject_path: String,
    pub(in crate::searcher) shared_terms: Vec<String>,
    pub(in crate::searcher) score_hint: usize,
    pub(in crate::searcher) flags: TestSubjectProjectionFlags,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(in crate::searcher) struct EntrypointSurfaceProjectionFlags {
    pub(in crate::searcher) is_runtime_entrypoint: bool,
    pub(in crate::searcher) is_build_workflow: bool,
    pub(in crate::searcher) is_runtime_config_artifact: bool,
    pub(in crate::searcher) is_ci_workflow: bool,
    pub(in crate::searcher) is_scripts_ops: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StoredEntrypointSurfaceProjection {
    pub(in crate::searcher) path: String,
    pub(in crate::searcher) path_class: PathClass,
    pub(in crate::searcher) source_class: SourceClass,
    pub(in crate::searcher) path_terms: Vec<String>,
    pub(in crate::searcher) surface_terms: Vec<String>,
    pub(in crate::searcher) flags: EntrypointSurfaceProjectionFlags,
}

pub(crate) fn build_test_subject_projection_records(
    paths: &[String],
) -> Vec<TestSubjectProjection> {
    let candidates = paths
        .par_iter()
        .map(|path| TestSubjectCandidate::from_path(path))
        .collect::<Vec<_>>();
    encode_test_subject_projection_records(&link_test_subject_candidates(&candidates))
}

pub(crate) fn encode_test_subject_projection_records(
    links: &[StoredTestSubjectProjection],
) -> Vec<TestSubjectProjection> {
    links
        .par_iter()
        .map(encode_test_subject_projection_record)
        .collect()
}

/// Infer likely subjects from path and language evidence. Limit subjects per test
/// first, then limit how many tests may claim the same subject.
pub(crate) fn link_tests_to_subjects(
    files: &[&StoredPathWitnessProjection],
) -> Vec<StoredTestSubjectProjection> {
    let candidates = files
        .par_iter()
        .map(|file| TestSubjectCandidate::from_witness(file))
        .collect::<Vec<_>>();
    link_test_subject_candidates(&candidates)
}

/// Sparse or dense subject membership for a single term.
enum SubjectsWithTerm {
    Few(Vec<usize>),
    /// One byte per subject for block-wise overlap counting.
    Many(Vec<u8>),
}

fn subjects_by_term<'a>(
    subjects: &[&'a TestSubjectCandidate<'_>],
) -> HashMap<&'a str, SubjectsWithTerm> {
    let mut subjects_by_term = HashMap::<&str, Vec<usize>>::new();
    for (index, subject) in subjects.iter().enumerate() {
        for term in &subject.subject_terms {
            subjects_by_term.entry(term).or_default().push(index);
        }
    }
    subjects_by_term
        .into_iter()
        .map(|(term, with_term)| {
            if with_term.len() < subjects.len() / 16 {
                return (term, SubjectsWithTerm::Few(with_term));
            }
            let mut row = vec![0; subjects.len()];
            for subject in with_term {
                row[subject] = 1;
            }
            (term, SubjectsWithTerm::Many(row))
        })
        .collect()
}

fn link_test_subject_candidates(
    candidates: &[TestSubjectCandidate<'_>],
) -> Vec<StoredTestSubjectProjection> {
    let tests = candidates
        .iter()
        .filter(|candidate| candidate.is_testish)
        .collect::<Vec<_>>();
    // Sorted by path, so the lower index wins between subjects with equal scores.
    let mut subjects = candidates
        .iter()
        .filter(|candidate| candidate.is_subjectish)
        .collect::<Vec<_>>();
    subjects.sort_by(|left, right| left.path.cmp(right.path));

    let subjects_by_term = subjects_by_term(&subjects);
    let subject_stems = subjects
        .iter()
        .map(|subject| subject.file_stem_subject.as_str())
        .collect::<HashSet<_>>();

    // Apply both caps to index pairs before allocating potentially quadratic projection rows.
    let links_by_test = tests
        .par_iter()
        .map_init(
            || vec![0u16; subjects.len()],
            |shared_term_counts, test| {
                shared_term_counts.fill(0);
                for term in &test.subject_terms {
                    match subjects_by_term.get(term.as_ref()) {
                        Some(SubjectsWithTerm::Few(with_term)) => {
                            for &subject in with_term {
                                shared_term_counts[subject] += 1;
                            }
                        }
                        Some(SubjectsWithTerm::Many(row)) => {
                            for (count, has_term) in shared_term_counts.iter_mut().zip(row) {
                                *count += u16::from(*has_term);
                            }
                        }
                        None => {}
                    }
                }
                let has_stem = subject_stems.contains(test.file_stem_subject.as_str());
                strongest_subjects(test, &subjects, shared_term_counts, has_stem)
            },
        )
        .collect::<Vec<_>>();

    let mut links_by_subject = BTreeMap::<&str, Vec<_>>::new();
    for (test, links) in tests.iter().zip(links_by_test) {
        for (score, subject) in links {
            insert_bounded(
                links_by_subject.entry(subjects[subject].path).or_default(),
                (score, test.path, subject),
                MAX_TEST_SUBJECT_LINKS_PER_SUBJECT,
            );
        }
    }

    let tests_by_path = tests
        .iter()
        .map(|test| (test.path, *test))
        .collect::<HashMap<_, _>>();
    let mut retained = links_by_subject
        .into_values()
        .flatten()
        .collect::<Vec<_>>()
        .into_par_iter()
        .filter_map(|(_, test_path, subject)| {
            build_test_subject_projection_from_candidates(
                tests_by_path[test_path],
                subjects[subject],
            )
        })
        .collect::<Vec<_>>();
    retained.sort_by(test_subject_projection_order);
    retained.dedup_by(|left, right| {
        left.test_path == right.test_path && left.subject_path == right.subject_path
    });

    retained
}

/// The subjects with the best scores for one test, best first.
fn strongest_subjects(
    test: &TestSubjectCandidate<'_>,
    subjects: &[&TestSubjectCandidate<'_>],
    shared_term_counts: &[u16],
    has_stem: bool,
) -> Vec<(Reverse<usize>, usize)> {
    const BLOCK: usize = 32;
    let most_other_points = if has_stem {
        SAME_STEM_POINTS + MOST_PATH_POINTS
    } else {
        MOST_PATH_POINTS
    };
    let mut strongest = Vec::new();
    // Skip blocks whose best possible overlap cannot reach the current cutoff.
    let mut fewest_shared_terms = 1;
    for (block, counts) in shared_term_counts.chunks(BLOCK).enumerate() {
        if counts.iter().fold(0, |most, &count| most.max(count)) < fewest_shared_terms {
            continue;
        }
        for (offset, &shared_terms) in counts.iter().enumerate() {
            let subject = block * BLOCK + offset;
            if shared_terms < fewest_shared_terms
                || !test_subject_languages_compatible(test.language, subjects[subject].language)
            {
                continue;
            }
            let score = test_subject_score_hint(test, subjects[subject], shared_terms.into());
            insert_bounded(
                &mut strongest,
                (Reverse(score), subject),
                MAX_TEST_SUBJECT_LINKS_PER_TEST,
            );
            if let Some((Reverse(weakest), _)) = strongest.get(MAX_TEST_SUBJECT_LINKS_PER_TEST - 1)
                && let Some(points) = weakest.checked_sub(most_other_points)
            {
                fewest_shared_terms = (points / SHARED_TERM_POINTS) as u16 + 1;
            }
        }
    }
    strongest
}

/// Recompute shared terms and scores from the stored path pairs. One invalid pair
/// rejects the batch rather than silently dropping a test link.
pub(crate) fn decode_test_subject_projection_records(
    rows: &[TestSubjectProjection],
) -> FriggResult<Vec<StoredTestSubjectProjection>> {
    rows.par_iter()
        .map(decode_test_subject_projection_record)
        .collect()
}

pub(in crate::searcher) fn decode_test_subject_projection_record(
    record: &TestSubjectProjection,
) -> FriggResult<StoredTestSubjectProjection> {
    let _stored_terms = &record.shared_terms;

    let test_candidate = TestSubjectCandidate::from_path(&record.test_path);
    let subject_candidate = TestSubjectCandidate::from_path(&record.subject_path);
    build_test_subject_projection_from_candidates(&test_candidate, &subject_candidate).ok_or_else(
        || {
            FriggError::Internal(format!(
                "stored test subject projection '{} -> {}' is no longer valid under live generic heuristics",
                record.test_path, record.subject_path
            ))
        },
    )
}

pub(in crate::searcher) fn build_entrypoint_surface_projection_record(
    path: &str,
) -> Option<EntrypointSurfaceProjection> {
    let projection = StoredEntrypointSurfaceProjection::from_path(path)?;
    Some(EntrypointSurfaceProjection {
        path: path.to_owned(),
        path_class: projection.path_class,
        source_class: projection.source_class,
        path_terms: projection.path_terms,
        surface_terms: projection.surface_terms,
    })
}

pub(crate) fn build_entrypoint_surface_projection_records_from_paths(
    paths: &[String],
) -> Vec<EntrypointSurfaceProjection> {
    let mut rows = paths
        .par_iter()
        .filter_map(|path| build_entrypoint_surface_projection_record(path))
        .collect::<Vec<_>>();
    rows.sort_by(|left, right| left.path.cmp(&right.path));
    rows.dedup_by(|left, right| left.path == right.path);
    rows
}

pub(in crate::searcher) fn decode_entrypoint_surface_projection_record(
    record: &EntrypointSurfaceProjection,
) -> FriggResult<StoredEntrypointSurfaceProjection> {
    let path_class = record.path_class;
    let source_class = record.source_class;
    let _stored_terms = &record.path_terms;
    let _stored_surface_terms = &record.surface_terms;

    let Some(projection) = StoredEntrypointSurfaceProjection::from_path(&record.path) else {
        return Err(FriggError::Internal(format!(
            "stored entrypoint surface projection '{}' is no longer valid under live generic heuristics",
            record.path
        )));
    };
    if projection.path_class != path_class || projection.source_class != source_class {
        return Err(FriggError::Internal(format!(
            "stored entrypoint surface projection '{}' no longer matches live path/source classification",
            record.path
        )));
    }

    Ok(projection)
}

/// Recompute terms and flags from each path. Reject the batch if a path no longer
/// qualifies for the entrypoint surface or its path or source class has changed.
pub(crate) fn decode_entrypoint_surface_projection_records(
    rows: &[EntrypointSurfaceProjection],
) -> FriggResult<Vec<StoredEntrypointSurfaceProjection>> {
    rows.iter()
        .map(decode_entrypoint_surface_projection_record)
        .collect()
}

pub(in crate::searcher) fn entrypoint_surface_overlay_boost(
    projection: &StoredEntrypointSurfaceProjection,
    intent: &HybridRankingIntent,
    query_context: &HybridPathWitnessQueryContext,
) -> Option<PathOverlayBoost> {
    if !intent.wants_entrypoint_build_flow
        && !intent.wants_runtime_config_artifacts
        && !intent.wants_ci_workflow_witnesses
        && !intent.wants_scripts_ops_witnesses
    {
        return None;
    }

    let term_overlap = hybrid_overlap_count(
        &projection.surface_terms,
        &query_context.query_overlap_terms,
    ) as u32;
    let path_overlap =
        hybrid_overlap_count(&projection.path_terms, &query_context.query_overlap_terms) as u32;
    let exact_term_match = query_context.exact_terms.iter().any(|term| {
        projection
            .surface_terms
            .iter()
            .any(|candidate| candidate == term)
            || projection
                .path_terms
                .iter()
                .any(|candidate| candidate == term)
    });

    let mut boost = PathOverlayBoost::default();
    if term_overlap > 0 {
        boost.bonus_millis = boost
            .bonus_millis
            .saturating_add(term_overlap.saturating_mul(140));
        boost.provenance_ids.insert(format!(
            "overlay:entrypoint_surface:terms:{}",
            projection.path
        ));
    }
    if path_overlap > 0 {
        boost.bonus_millis = boost
            .bonus_millis
            .saturating_add(path_overlap.saturating_mul(80));
        boost.provenance_ids.insert(format!(
            "overlay:entrypoint_surface:path:{}",
            projection.path
        ));
    }
    if exact_term_match {
        boost.bonus_millis = boost.bonus_millis.saturating_add(160);
        boost.provenance_ids.insert(format!(
            "overlay:entrypoint_surface:exact:{}",
            projection.path
        ));
    }

    if intent.wants_entrypoint_build_flow && projection.flags.is_runtime_entrypoint {
        boost.bonus_millis = boost.bonus_millis.saturating_add(420);
        boost.provenance_ids.insert(format!(
            "overlay:entrypoint_surface:runtime:{}",
            projection.path
        ));
    }
    if intent.wants_entrypoint_build_flow && projection.flags.is_build_workflow {
        boost.bonus_millis = boost.bonus_millis.saturating_add(360);
        boost.provenance_ids.insert(format!(
            "overlay:entrypoint_surface:build:{}",
            projection.path
        ));
    }
    if intent.wants_runtime_config_artifacts && projection.flags.is_runtime_config_artifact {
        boost.bonus_millis = boost.bonus_millis.saturating_add(380);
        boost.provenance_ids.insert(format!(
            "overlay:entrypoint_surface:config:{}",
            projection.path
        ));
    }
    if intent.wants_ci_workflow_witnesses && projection.flags.is_ci_workflow {
        boost.bonus_millis = boost.bonus_millis.saturating_add(320);
        boost
            .provenance_ids
            .insert(format!("overlay:entrypoint_surface:ci:{}", projection.path));
    }
    if intent.wants_scripts_ops_witnesses && projection.flags.is_scripts_ops {
        boost.bonus_millis = boost.bonus_millis.saturating_add(320);
        boost.provenance_ids.insert(format!(
            "overlay:entrypoint_surface:scripts:{}",
            projection.path
        ));
    }

    (boost.bonus_millis > 0).then_some(boost)
}

pub(in crate::searcher) fn accumulate_test_subject_overlay_boosts(
    test_subjects: &TestSubjects,
    intent: &HybridRankingIntent,
    query_context: &HybridPathWitnessQueryContext,
) -> BTreeMap<String, PathOverlayBoost> {
    if !intent.wants_tests && !intent.wants_test_witness_recall {
        return BTreeMap::new();
    }

    let mut boosts = BTreeMap::<String, PathOverlayBoost>::new();
    for block in test_subjects.iter() {
        // Compare each distinct term with the query once per block, not once per link.
        let terms = block.terms().map(|term| {
            let overlaps = hybrid_term_overlaps_any(term, &query_context.query_overlap_terms);
            let mut exact_terms = query_context.exact_terms.iter();
            (overlaps, exact_terms.any(|exact| exact == term))
        });
        let terms = terms.collect::<Vec<_>>();
        if !terms
            .iter()
            .any(|(overlaps, is_exact)| *overlaps || *is_exact)
        {
            continue;
        }
        for link in block.iter() {
            add_test_subject_boosts(&mut boosts, block, link, &terms, intent);
        }
    }

    boosts
}

/// `terms` holds overlap and exact-match flags indexed by block-local term ID.
fn add_test_subject_boosts(
    boosts: &mut BTreeMap<String, PathOverlayBoost>,
    block: &TestSubjectBlock,
    link: &TestSubjectLink,
    terms: &[(bool, bool)],
    intent: &HybridRankingIntent,
) {
    let shared_terms = block
        .shared_terms(link)
        .iter()
        .map(|term| terms[*term as usize]);
    let shared_overlap = shared_terms
        .clone()
        .filter(|(overlaps, _)| *overlaps)
        .count() as u32;
    let exact_term_match = shared_terms.clone().any(|(_, is_exact)| is_exact);
    if shared_overlap == 0 && !exact_term_match {
        return;
    }

    let (test_path, subject_path) = (block.test_path(link), block.subject_path(link));
    let capped_score_hint = link.score_hint.min(24) as u32;
    let mut test_boost = PathOverlayBoost {
        bonus_millis: shared_overlap
            .saturating_mul(180)
            .saturating_add(capped_score_hint.saturating_mul(10)),
        scip_bonus_millis: 0,
        provenance_ids: BTreeSet::from([format!(
            "overlay:test_subject:test:{test_path}:{subject_path}"
        )]),
        relations: Vec::new(),
    };
    if exact_term_match {
        test_boost.bonus_millis = test_boost.bonus_millis.saturating_add(160);
    }
    if link.flags.exact_stem_match {
        test_boost.bonus_millis = test_boost.bonus_millis.saturating_add(120);
    }
    if link.flags.same_language {
        test_boost.bonus_millis = test_boost.bonus_millis.saturating_add(60);
    }
    if link.flags.runtime_subject {
        test_boost.bonus_millis = test_boost.bonus_millis.saturating_add(120);
    }
    if link.flags.support_subject {
        test_boost.bonus_millis = test_boost.bonus_millis.saturating_add(40);
    }
    boosts
        .entry(test_path.to_owned())
        .or_default()
        .merge(test_boost);

    let mut subject_boost = PathOverlayBoost {
        bonus_millis: shared_overlap
            .saturating_mul(90)
            .saturating_add(capped_score_hint.saturating_mul(6)),
        scip_bonus_millis: 0,
        provenance_ids: BTreeSet::from([format!(
            "overlay:test_subject:subject:{subject_path}:{test_path}"
        )]),
        relations: Vec::new(),
    };
    if exact_term_match {
        subject_boost.bonus_millis = subject_boost.bonus_millis.saturating_add(80);
    }
    if link.flags.exact_stem_match {
        subject_boost.bonus_millis = subject_boost.bonus_millis.saturating_add(60);
    }
    if link.flags.runtime_subject {
        subject_boost.bonus_millis = subject_boost.bonus_millis.saturating_add(90);
    }
    if link.flags.runtime_subject
        && intent.wants_test_witness_recall
        && !intent.wants_entrypoint_build_flow
    {
        subject_boost.bonus_millis = subject_boost.bonus_millis.saturating_add(360);
        subject_boost.provenance_ids.insert(format!(
            "overlay:test_subject:reverse_focus:{subject_path}:{test_path}"
        ));
    }
    boosts
        .entry(subject_path.to_owned())
        .or_default()
        .merge(subject_boost);
}

pub(in crate::searcher) fn accumulate_companion_surface_overlay_boosts(
    projections: &ProjectionRows<StoredPathWitnessProjection>,
    intent: &HybridRankingIntent,
    query_context: &HybridPathWitnessQueryContext,
) -> BTreeMap<String, PathOverlayBoost> {
    if !wants_companion_surface_overlay(intent) {
        return BTreeMap::new();
    }

    let anchors = projections
        .iter()
        .filter_map(|projection| companion_surface_anchor(projection, query_context))
        .collect::<Vec<_>>();
    if anchors.is_empty() {
        return BTreeMap::new();
    }

    let mut boosts = BTreeMap::<String, PathOverlayBoost>::new();
    for projection in projections.iter() {
        let Some(subtree_root) = projection.subtree_root() else {
            continue;
        };
        let families = generic_surface_families_for_projection(projection);
        if families.is_empty() {
            continue;
        }

        let query_match =
            query_context.match_projection_path(projection.path(), projection.path_terms());
        let mut best_boost = PathOverlayBoost::default();
        for anchor in &anchors {
            if anchor.path == projection.path() {
                continue;
            }
            if !subtree_roots_related(subtree_root, &anchor.subtree_root) {
                continue;
            }

            let family_bonus = companion_surface_family_bonus(&families, &anchor.families, intent);
            if family_bonus == 0 {
                continue;
            }

            let same_family = families
                .iter()
                .any(|family| anchor.families.contains(family));
            let mut bonus_millis = 120_u32.saturating_add(family_bonus);
            if same_family {
                bonus_millis = bonus_millis.saturating_add(70);
            }
            let term_overlap = (query_match.path_overlap.min(3) as u32)
                .saturating_add(anchor.path_overlap.min(3) as u32)
                .min(4);
            bonus_millis = bonus_millis.saturating_add(term_overlap.saturating_mul(45));
            if query_match.has_exact_query_term_match || anchor.exact_term_match {
                bonus_millis = bonus_millis.saturating_add(80);
            }
            if query_match.specific_witness_path_overlap > 0 || anchor.specific_witness_overlap > 0
            {
                bonus_millis = bonus_millis.saturating_add(120);
            }

            let mut provenance_ids = BTreeSet::from([format!(
                "overlay:companion_surface:subtree:{}:{}",
                anchor.path,
                projection.path()
            )]);
            if same_family {
                provenance_ids.insert(format!(
                    "overlay:companion_surface:family:{}:{}",
                    anchor.path,
                    projection.path()
                ));
            } else {
                provenance_ids.insert(format!(
                    "overlay:companion_surface:companion:{}:{}",
                    anchor.path,
                    projection.path()
                ));
            }
            if query_match.specific_witness_path_overlap > 0 || anchor.specific_witness_overlap > 0
            {
                provenance_ids.insert(format!(
                    "overlay:companion_surface:specific:{}:{}",
                    anchor.path,
                    projection.path()
                ));
            }
            if query_match.has_exact_query_term_match || anchor.exact_term_match {
                provenance_ids.insert(format!(
                    "overlay:companion_surface:exact:{}:{}",
                    anchor.path,
                    projection.path()
                ));
            }

            if bonus_millis > best_boost.bonus_millis {
                best_boost = PathOverlayBoost {
                    bonus_millis,
                    scip_bonus_millis: 0,
                    provenance_ids,
                    relations: Vec::new(),
                };
            }
        }

        if best_boost.bonus_millis > 0 {
            boosts.insert(projection.path().to_owned(), best_boost);
        }
    }

    boosts
}

/// Per-file accumulator for path-relation boosts and provenance.
struct RelatedFile<'r> {
    path: &'r str,
    own_match: Option<SurfaceTermMatch>,
    boost: PathOverlayBoost,
    /// Only the strongest SCIP edge counts, preventing highly connected files from dominating.
    strongest_scip: Option<(u32, LiftingRelation, u32)>,
    /// A bit for each kind and direction among the relations of `boost`.
    kinds: u64,
    /// Provenance counts for exact matches and weaker overlaps.
    named: [usize; 2],
}

impl RelatedFile<'_> {
    fn add_relation(&mut self, bonus_millis: u32, relation: LiftingRelation, kind: u32) {
        let boost = &mut self.boost;
        boost.bonus_millis = boost.bonus_millis.saturating_add(bonus_millis);
        let kind = 1_u64.checked_shl(2 * kind + u32::from(relation.lifts_source));
        let is_new_kind = kind.is_none_or(|kind| self.kinds & kind == 0);
        self.kinds |= kind.unwrap_or(0);
        let named = match relation {
            _ if relation.exact_term_match => Some(&mut self.named[0]),
            _ if relation.shares_terms => Some(&mut self.named[1]),
            _ => None,
        };
        let is_named = named.is_some_and(|count| {
            *count += 1;
            *count <= NAMED_RELATIONS
        });
        if is_new_kind || is_named {
            boost.relations.push(relation);
        }
    }
}

/// The stronger query match boosts the opposite endpoint regardless of edge
/// direction. A positive tie boosts both files; two zero scores contribute nothing.
pub(in crate::searcher) fn accumulate_relation_overlay_boosts<'r>(
    relations: &'r PathRelations,
    surface_terms: &QuestionTerms<'_>,
    intent: &HybridRankingIntent,
    query_context: &HybridPathWitnessQueryContext,
) -> Vec<(&'r str, PathOverlayBoost)> {
    if !wants_companion_surface_overlay(intent) {
        return Vec::new();
    }

    let mut files = Vec::<RelatedFile<'r>>::new();
    let mut positions = FxHashMap::<&'r str, usize>::default();
    let mut family_bonuses = FxHashMap::default();
    let mut kinds = Vec::<&'r str>::new();
    for (block, place) in relations.iter().zip(0..) {
        // A block has many more relations than paths, kinds and terms.
        let mut own_kinds = vec![None; block.name_count()];
        let mut overlapping_terms = vec![None; block.name_count()];
        let mut own_positions = vec![None; block.path_count()];
        for (relation, index) in block.iter().zip(0..) {
            let (kind, kind_bonus) = *own_kinds[relation.kind as usize].get_or_insert_with(|| {
                let kind = block.name(relation.kind);
                let number = kinds.iter().position(|known| *known == kind);
                let number = number.unwrap_or_else(|| {
                    kinds.push(kind);
                    kinds.len() - 1
                });
                (number as u32, relation_kind_bonus(kind, intent))
            });
            let relation_bonus = kind_bonus.unwrap_or_else(|| {
                let families = [relation.src_family_bits, relation.dst_family_bits];
                *family_bonuses.entry(families).or_insert_with(|| {
                    let [left, right] = families.map(generic_surface_families_from_bits);
                    companion_surface_family_bonus(&left, &right, intent)
                })
            });
            if relation_bonus == 0 {
                continue;
            }

            let shared_terms = block.shared_terms(relation).iter();
            let shared_overlap = shared_terms
                .filter(|&&term| {
                    *overlapping_terms[term as usize].get_or_insert_with(|| {
                        let query_terms = &query_context.query_overlap_terms;
                        hybrid_term_overlaps_any(block.name(term), query_terms)
                    })
                })
                .count()
                .min(4) as u32;
            let [src, dst] = [relation.src, relation.dst].map(|path| {
                *own_positions[path as usize].get_or_insert_with(|| {
                    let path = block.path(path);
                    *positions.entry(path).or_insert_with(|| {
                        files.push(RelatedFile {
                            path,
                            own_match: surface_terms.get(path).map(SurfaceTermMatch::from),
                            boost: PathOverlayBoost::default(),
                            strongest_scip: None,
                            kinds: 0,
                            named: [0; 2],
                        });
                        files.len() - 1
                    })
                })
            });
            let [src_match, dst_match] = [src, dst].map(|position| {
                files[position]
                    .own_match
                    .map(|own_match| own_match.with_shared_overlap(shared_overlap))
                    .unwrap_or_default()
            });
            if src_match.total == 0 && dst_match.total == 0 {
                continue;
            }

            let evidence_source = block.name(relation.evidence_source);
            let is_scip = evidence_source == RETRIEVAL_PROJECTION_INPUT_MODE_SCIP;
            let mut lift = |target: usize, lifts_source: bool, surface_match: SurfaceTermMatch| {
                let bonus_millis = relation_overlay_bonus(relation, surface_match, relation_bonus);
                let lifting = LiftingRelation {
                    block: place,
                    index,
                    lifts_source,
                    exact_term_match: surface_match.exact_term_match,
                    shares_terms: surface_match.shared_overlap > 0,
                };
                let file = &mut files[target];
                if !is_scip {
                    file.add_relation(bonus_millis, lifting, kind);
                } else if file
                    .strongest_scip
                    .is_none_or(|(strongest, ..)| bonus_millis > strongest)
                {
                    file.strongest_scip = Some((bonus_millis, lifting, kind));
                }
            };
            if src_match.total >= dst_match.total && src_match.total > 0 {
                lift(dst, false, src_match);
            }
            if dst_match.total >= src_match.total && dst_match.total > 0 {
                lift(src, true, dst_match);
            }
        }
    }

    files
        .into_iter()
        .filter_map(|mut file| {
            if let Some((bonus_millis, lifting, kind)) = file.strongest_scip {
                file.add_relation(bonus_millis, lifting, kind);
                file.boost.scip_bonus_millis = bonus_millis;
            }
            (file.boost.bonus_millis > 0).then_some((file.path, file.boost))
        })
        .collect()
}

#[derive(Debug, Clone)]
struct CompanionSurfaceAnchor {
    path: String,
    subtree_root: String,
    families: Vec<GenericWitnessSurfaceFamily>,
    path_overlap: usize,
    specific_witness_overlap: usize,
    exact_term_match: bool,
}

fn wants_companion_surface_overlay(intent: &HybridRankingIntent) -> bool {
    intent.wants_runtime_witnesses
        || intent.wants_tests
        || intent.wants_test_witness_recall
        || intent.wants_entrypoint_build_flow
        || intent.wants_runtime_config_artifacts
}

fn companion_surface_anchor(
    projection: &StoredPathWitnessProjection,
    query_context: &HybridPathWitnessQueryContext,
) -> Option<CompanionSurfaceAnchor> {
    let subtree_root = projection.subtree_root().map(str::to_owned)?;
    let families = generic_surface_families_for_projection(projection);
    if families.is_empty() {
        return None;
    }

    let query_match =
        query_context.match_projection_path(projection.path(), projection.path_terms());
    if query_match.path_overlap == 0
        && query_match.specific_witness_path_overlap == 0
        && !query_match.has_exact_query_term_match
    {
        return None;
    }

    Some(CompanionSurfaceAnchor {
        path: projection.path().to_owned(),
        subtree_root,
        families,
        path_overlap: query_match.path_overlap,
        specific_witness_overlap: query_match.specific_witness_path_overlap,
        exact_term_match: query_match.has_exact_query_term_match,
    })
}

fn companion_surface_family_bonus(
    left: &[GenericWitnessSurfaceFamily],
    right: &[GenericWitnessSurfaceFamily],
    intent: &HybridRankingIntent,
) -> u32 {
    let mut best = 0_u32;
    for &left_family in left {
        for &right_family in right {
            let bonus = family_pair_bonus(left_family, right_family, intent);
            if bonus > best {
                best = bonus;
            }
        }
    }
    best
}

fn family_pair_bonus(
    left: GenericWitnessSurfaceFamily,
    right: GenericWitnessSurfaceFamily,
    intent: &HybridRankingIntent,
) -> u32 {
    use GenericWitnessSurfaceFamily::{
        BuildConfig, Entrypoint, PackageSurface, Runtime, Tests, WorkspaceConfig,
    };

    if left == right && left == Tests {
        return 0;
    }
    if left == right {
        return 140;
    }

    match (left, right) {
        (Runtime, Tests) | (Tests, Runtime)
            if intent.wants_runtime_witnesses
                || intent.wants_tests
                || intent.wants_test_witness_recall =>
        {
            120
        }
        (Runtime, Entrypoint) | (Entrypoint, Runtime)
            if intent.wants_runtime_witnesses || intent.wants_entrypoint_build_flow =>
        {
            110
        }
        (Runtime, PackageSurface)
        | (PackageSurface, Runtime)
        | (Runtime, BuildConfig)
        | (BuildConfig, Runtime)
        | (Runtime, WorkspaceConfig)
        | (WorkspaceConfig, Runtime)
            if intent.wants_runtime_witnesses || intent.wants_runtime_config_artifacts =>
        {
            100
        }
        (Entrypoint, BuildConfig)
        | (BuildConfig, Entrypoint)
        | (Entrypoint, WorkspaceConfig)
        | (WorkspaceConfig, Entrypoint)
        | (Entrypoint, PackageSurface)
        | (PackageSurface, Entrypoint)
            if intent.wants_entrypoint_build_flow || intent.wants_runtime_config_artifacts =>
        {
            95
        }
        (PackageSurface, BuildConfig)
        | (BuildConfig, PackageSurface)
        | (PackageSurface, WorkspaceConfig)
        | (WorkspaceConfig, PackageSurface)
        | (BuildConfig, WorkspaceConfig)
        | (WorkspaceConfig, BuildConfig)
            if intent.wants_runtime_config_artifacts =>
        {
            90
        }
        (Tests, Entrypoint) | (Entrypoint, Tests)
            if intent.wants_test_witness_recall || intent.wants_entrypoint_build_flow =>
        {
            85
        }
        _ => 0,
    }
}

fn subtree_roots_related(left: &str, right: &str) -> bool {
    left == right
        || left
            .strip_prefix(right)
            .is_some_and(|suffix| suffix.starts_with('/'))
        || right
            .strip_prefix(left)
            .is_some_and(|suffix| suffix.starts_with('/'))
}

#[derive(Debug, Clone, Copy, Default)]
struct SurfaceTermMatch {
    total: u32,
    weighted_overlap: u32,
    shared_overlap: u32,
    exact_term_match: bool,
}

impl SurfaceTermMatch {
    fn with_shared_overlap(self, shared_overlap: u32) -> Self {
        Self {
            total: self.total.saturating_add(shared_overlap.saturating_mul(3)),
            shared_overlap,
            ..self
        }
    }
}

/// File-local overlap before considering terms shared through a relation.
impl From<TermMatch> for SurfaceTermMatch {
    fn from(found: TermMatch) -> Self {
        Self {
            total: found.weight + if found.is_exact { 6 } else { 0 },
            weighted_overlap: found.weight,
            shared_overlap: 0,
            exact_term_match: found.is_exact,
        }
    }
}

/// `None` defers scoring to the surface families of the two endpoints.
fn relation_kind_bonus(kind: &str, intent: &HybridRankingIntent) -> Option<u32> {
    match kind {
        "companion_surface" if wants_companion_surface_overlay(intent) => Some(220),
        "entrypoint_workflow" if intent.wants_entrypoint_build_flow => Some(240),
        "entrypoint_config"
            if intent.wants_runtime_config_artifacts || intent.wants_entrypoint_build_flow =>
        {
            Some(230)
        }
        "entrypoint_package"
            if intent.wants_runtime_config_artifacts || intent.wants_runtime_witnesses =>
        {
            Some(215)
        }
        "entrypoint_workspace"
            if intent.wants_runtime_config_artifacts || intent.wants_entrypoint_build_flow =>
        {
            Some(205)
        }
        "test_subject" if intent.wants_tests || intent.wants_test_witness_recall => Some(200),
        _ => None,
    }
}

fn relation_overlay_bonus(
    relation: &PathRelation,
    surface_match: SurfaceTermMatch,
    relation_bonus: u32,
) -> u32 {
    relation_bonus
        .saturating_add(surface_match.weighted_overlap.saturating_mul(20))
        .saturating_add(surface_match.shared_overlap.saturating_mul(35))
        .saturating_add(u32::from(surface_match.exact_term_match).saturating_mul(90))
        .saturating_add((relation.score_hint.min(32) as u32).saturating_mul(4))
}

fn encode_test_subject_projection_record(
    projection: &StoredTestSubjectProjection,
) -> TestSubjectProjection {
    TestSubjectProjection {
        test_path: projection.test_path.clone(),
        subject_path: projection.subject_path.clone(),
        shared_terms: projection.shared_terms.clone(),
        score_hint: projection.score_hint,
    }
}

fn build_test_subject_projection_from_candidates(
    test_candidate: &TestSubjectCandidate<'_>,
    subject_candidate: &TestSubjectCandidate<'_>,
) -> Option<StoredTestSubjectProjection> {
    if test_candidate.path == subject_candidate.path {
        return None;
    }
    if !test_candidate.is_testish || !subject_candidate.is_subjectish {
        return None;
    }
    if !test_subject_languages_compatible(test_candidate.language, subject_candidate.language) {
        return None;
    }

    let shared_terms = test_candidate
        .subject_terms
        .iter()
        .filter(|term| subject_candidate.subject_terms.contains(*term))
        .map(|term| term.as_ref().to_owned())
        .collect::<Vec<_>>();
    if shared_terms.is_empty() {
        return None;
    }

    let exact_stem_match = test_candidate.file_stem_subject == subject_candidate.file_stem_subject
        && !test_candidate.file_stem_subject.is_empty();
    let same_language =
        test_candidate.language == subject_candidate.language && test_candidate.language.is_some();
    let runtime_subject = subject_candidate.path_class == PathClass::Runtime;
    let support_subject = subject_candidate.path_class == PathClass::Support;
    let score_hint = test_subject_score_hint(test_candidate, subject_candidate, shared_terms.len());

    Some(StoredTestSubjectProjection {
        test_path: test_candidate.path.to_owned(),
        subject_path: subject_candidate.path.to_owned(),
        shared_terms,
        score_hint,
        flags: TestSubjectProjectionFlags {
            exact_stem_match,
            same_language,
            runtime_subject,
            support_subject,
        },
    })
}

fn test_subject_score_hint(
    test: &TestSubjectCandidate<'_>,
    subject: &TestSubjectCandidate<'_>,
    shared_terms: usize,
) -> usize {
    let exact_stem_match =
        test.file_stem_subject == subject.file_stem_subject && !test.file_stem_subject.is_empty();
    let same_language = test.language == subject.language && test.language.is_some();
    shared_terms * SHARED_TERM_POINTS
        + usize::from(exact_stem_match) * SAME_STEM_POINTS
        + usize::from(same_language) * SAME_LANGUAGE_POINTS
        + usize::from(subject.path_class == PathClass::Runtime) * RUNTIME_SUBJECT_POINTS
        + usize::from(subject.path_class == PathClass::Support)
}

fn test_subject_projection_order(
    left: &StoredTestSubjectProjection,
    right: &StoredTestSubjectProjection,
) -> std::cmp::Ordering {
    right
        .score_hint
        .cmp(&left.score_hint)
        .then_with(|| left.test_path.cmp(&right.test_path))
        .then_with(|| left.subject_path.cmp(&right.subject_path))
}

#[derive(Debug, Clone)]
struct TestSubjectCandidate<'a> {
    path: &'a str,
    path_class: PathClass,
    language: Option<SymbolLanguage>,
    subject_terms: BTreeSet<Cow<'a, str>>,
    file_stem_subject: String,
    is_testish: bool,
    is_subjectish: bool,
}

impl<'a> TestSubjectCandidate<'a> {
    fn from_path(path: &'a str) -> Self {
        Self::new(
            path,
            classify_repository_path(path),
            hybrid_source_class(path),
            hybrid_path_overlap_tokens(path).into_iter().map(Cow::Owned),
            is_test_support_path(path) || is_test_harness_path(path),
        )
    }

    fn from_witness(witness: &'a StoredPathWitnessProjection) -> Self {
        Self::new(
            witness.path(),
            witness.path_class,
            witness.source_class,
            witness.path_terms().map(Cow::Borrowed),
            witness.flags.is_test_support || witness.flags.is_test_harness,
        )
    }

    fn new(
        path: &'a str,
        path_class: PathClass,
        source_class: SourceClass,
        path_terms: impl Iterator<Item = Cow<'a, str>>,
        is_test_file: bool,
    ) -> Self {
        let file_stem_subject = normalized_subject_stem(path);
        let subject_terms = path_terms
            .chain(
                hybrid_identifier_tokens(&file_stem_subject)
                    .into_iter()
                    .map(Cow::Owned),
            )
            .filter(|term| !is_low_signal_test_subject_term(term))
            .collect();
        let is_testish = matches!(source_class, SourceClass::Tests)
            || is_test_file
            || path_contains_test_signal(path);
        let is_subjectish = !is_testish
            && !matches!(
                source_class,
                SourceClass::Documentation
                    | SourceClass::Readme
                    | SourceClass::Fixtures
                    | SourceClass::BenchmarkDocs
                    | SourceClass::Playbooks
                    | SourceClass::Specs
                    | SourceClass::Other
            );

        Self {
            path,
            path_class,
            language: SymbolLanguage::from_path(Path::new(path)),
            subject_terms,
            file_stem_subject,
            is_testish,
            is_subjectish,
        }
    }
}

impl StoredEntrypointSurfaceProjection {
    pub(in crate::searcher) fn from_path(path: &str) -> Option<Self> {
        let flags = build_entrypoint_surface_projection_flags(path);
        if !flags.is_runtime_entrypoint
            && !flags.is_build_workflow
            && !flags.is_runtime_config_artifact
            && !flags.is_ci_workflow
            && !flags.is_scripts_ops
        {
            return None;
        }

        Some(Self {
            path: path.to_owned(),
            path_class: classify_repository_path(path),
            source_class: hybrid_source_class(path),
            path_terms: hybrid_path_overlap_tokens(path),
            surface_terms: build_entrypoint_surface_terms(path, &flags),
            flags,
        })
    }
}

fn build_entrypoint_surface_projection_flags(path: &str) -> EntrypointSurfaceProjectionFlags {
    EntrypointSurfaceProjectionFlags {
        is_runtime_entrypoint: is_entrypoint_runtime_path(path),
        is_build_workflow: is_entrypoint_build_workflow_path(path),
        is_runtime_config_artifact: is_runtime_config_artifact_path(path),
        is_ci_workflow: is_ci_workflow_path(path),
        is_scripts_ops: is_scripts_ops_path(path),
    }
}

fn build_entrypoint_surface_terms(
    path: &str,
    flags: &EntrypointSurfaceProjectionFlags,
) -> Vec<String> {
    let mut terms = hybrid_path_overlap_tokens(path)
        .into_iter()
        .collect::<BTreeSet<_>>();
    if flags.is_runtime_entrypoint {
        terms.extend(
            [
                "entrypoint",
                "startup",
                "bootstrap",
                "runtime",
                "main",
                "app",
            ]
            .into_iter()
            .map(str::to_owned),
        );
    }
    if flags.is_build_workflow {
        terms.extend(
            ["build", "workflow", "compile", "pipeline"]
                .into_iter()
                .map(str::to_owned),
        );
    }
    if flags.is_runtime_config_artifact {
        terms.extend(
            ["config", "manifest", "runtime", "settings"]
                .into_iter()
                .map(str::to_owned),
        );
    }
    if flags.is_ci_workflow {
        terms.extend(
            ["ci", "workflow", "automation"]
                .into_iter()
                .map(str::to_owned),
        );
    }
    if flags.is_scripts_ops {
        terms.extend(
            ["script", "ops", "automation"]
                .into_iter()
                .map(str::to_owned),
        );
    }

    terms.into_iter().collect()
}

fn normalized_subject_stem(path: &str) -> String {
    let stem = Path::new(path)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let mut normalized = stem.as_str();
    for prefix in [
        "test_",
        "tests_",
        "spec_",
        "specs_",
        "integration_",
        "unit_",
        "e2e_",
    ] {
        if let Some(stripped) = normalized.strip_prefix(prefix) {
            normalized = stripped;
            break;
        }
    }
    for suffix in [
        "_test",
        "_tests",
        "_spec",
        "_specs",
        "_integration",
        "_unit",
        "_e2e",
        "_suite",
        "_case",
    ] {
        if let Some(stripped) = normalized.strip_suffix(suffix) {
            normalized = stripped;
            break;
        }
    }
    normalized.to_owned()
}

fn is_low_signal_test_subject_term(term: &str) -> bool {
    matches!(
        term,
        "test"
            | "tests"
            | "spec"
            | "specs"
            | "integration"
            | "unit"
            | "e2e"
            | "fixture"
            | "fixtures"
            | "helper"
            | "helpers"
            | "harness"
            | "support"
            | "case"
            | "cases"
            | "suite"
            | "suites"
            | "snapshot"
            | "smoke"
            | "bench"
            | "benches"
            | "benchmark"
    )
}

fn path_contains_test_signal(path: &str) -> bool {
    path.split('/').any(|segment| {
        matches!(
            segment.to_ascii_lowercase().as_str(),
            "test" | "tests" | "spec" | "specs"
        )
    })
}

fn test_subject_languages_compatible(
    test_language: Option<SymbolLanguage>,
    subject_language: Option<SymbolLanguage>,
) -> bool {
    match (test_language, subject_language) {
        (Some(SymbolLanguage::Php), Some(SymbolLanguage::Blade))
        | (Some(SymbolLanguage::Blade), Some(SymbolLanguage::Php)) => true,
        (Some(left), Some(right)) => left == right,
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::searcher::projection_service::SurfaceTerms;
    use crate::storage::{PathRelationProjection, PathSurfaceTermProjection};

    #[test]
    fn test_subject_projection_pairs_generic_test_and_runtime_subject_paths() {
        let rows = build_test_subject_projection_records(&[
            "tests/unit/user_service_test.rs".to_owned(),
            "src/user_service.rs".to_owned(),
            "src/other.rs".to_owned(),
        ]);

        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].test_path, "tests/unit/user_service_test.rs");
        assert_eq!(rows[0].subject_path, "src/user_service.rs");
        assert!(rows[0].score_hint > 0);
    }

    #[test]
    fn a_test_gets_its_best_subjects_among_many_that_share_a_term() {
        let mut paths = (0..200)
            .map(|number| format!("src/cart/item{number:03}.rs"))
            .collect::<Vec<_>>();
        paths.extend(
            [
                "src/cart/other.py",
                "src/zebra/cart.rs",
                "tests/cart_test.rs",
                "tests/zebra_test.rs",
            ]
            .map(str::to_owned),
        );
        let rows = build_test_subject_projection_records(&paths);
        let subjects = |test: &str| {
            rows.iter()
                .filter(|row| row.test_path == test)
                .map(|row| row.subject_path.as_str())
                .collect::<Vec<_>>()
        };
        // The file with the same stem comes last by path and shares no more terms than the others.
        assert_eq!(
            subjects("tests/cart_test.rs"),
            [
                "src/zebra/cart.rs",
                "src/cart/item000.rs",
                "src/cart/item001.rs",
                "src/cart/item002.rs",
                "src/cart/item003.rs",
                "src/cart/item004.rs",
            ]
        );
        assert_eq!(subjects("tests/zebra_test.rs"), ["src/zebra/cart.rs"]);
    }

    #[test]
    fn entrypoint_surface_projection_marks_runtime_and_build_artifacts() {
        let runtime = StoredEntrypointSurfaceProjection::from_path("src/main.rs")
            .expect("runtime entrypoint should project");
        assert!(runtime.flags.is_runtime_entrypoint);
        assert!(
            runtime
                .surface_terms
                .iter()
                .any(|term| term == "entrypoint")
        );

        let workflow = StoredEntrypointSurfaceProjection::from_path(".github/workflows/ci.yml")
            .expect("workflow surface should project");
        assert!(workflow.flags.is_build_workflow || workflow.flags.is_ci_workflow);
        assert!(workflow.surface_terms.iter().any(|term| term == "workflow"));
    }

    #[test]
    fn decode_test_subject_projection_record_recomputes_live_terms_and_flags() {
        let record = TestSubjectProjection {
            test_path: "tests/unit/user_service_test.rs".to_owned(),
            subject_path: "src/user_service.rs".to_owned(),
            shared_terms: vec!["stale".to_owned()],
            score_hint: 1,
        };

        let decoded =
            decode_test_subject_projection_record(&record).expect("decode should succeed");

        assert!(
            decoded.shared_terms.iter().any(|term| term == "user"),
            "live decode should recover current shared subject terms: {:?}",
            decoded.shared_terms
        );
        assert!(decoded.flags.exact_stem_match);
    }

    #[test]
    fn decode_entrypoint_surface_projection_record_recomputes_live_surface_terms() {
        let record = EntrypointSurfaceProjection {
            path: "Cargo.toml".to_owned(),
            path_class: PathClass::Project,
            source_class: SourceClass::Project,
            path_terms: Vec::new(),
            surface_terms: Vec::new(),
        };

        let decoded = decode_entrypoint_surface_projection_record(&record)
            .expect("decode should succeed for runtime config artifacts");

        assert!(decoded.flags.is_runtime_config_artifact);
        assert!(
            decoded.surface_terms.iter().any(|term| term == "config"),
            "live decode should recover generic config surface terms"
        );
    }

    #[test]
    fn entrypoint_surface_overlay_boost_rewards_matching_runtime_config_surfaces() {
        let projection = StoredEntrypointSurfaceProjection::from_path("Cargo.toml")
            .expect("runtime config artifact should project");
        let intent = HybridRankingIntent::from_query("runtime config manifest settings");
        let query_context =
            HybridPathWitnessQueryContext::from_query_text("runtime config manifest settings");

        let boost = entrypoint_surface_overlay_boost(&projection, &intent, &query_context)
            .expect("matching config query should produce an overlay boost");

        assert!(boost.bonus_millis >= 500);
        assert!(
            boost
                .provenance_ids
                .iter()
                .any(|id| id.starts_with("overlay:entrypoint_surface:config:"))
        );
    }

    #[test]
    fn test_subject_overlay_boosts_promote_related_tests_and_subjects() {
        let link = |test_path: &str, subject_path: &str, shared_terms: &[&str], score_hint| {
            StoredTestSubjectProjection {
                test_path: test_path.to_owned(),
                subject_path: subject_path.to_owned(),
                shared_terms: shared_terms.iter().map(|term| (*term).to_owned()).collect(),
                score_hint,
                flags: TestSubjectProjectionFlags::default(),
            }
        };
        let mut user = link(
            "tests/user_service.rs",
            "src/user_service.rs",
            &["user", "service"],
            23,
        );
        user.flags = TestSubjectProjectionFlags {
            exact_stem_match: true,
            same_language: true,
            runtime_subject: true,
            support_subject: false,
        };
        let projections = vec![
            link("tests/billing.rs", "src/billing.rs", &["billing"], 12),
            // Plural overlap without an exact query term.
            link("tests/services.rs", "src/services.rs", &["services"], 30),
            user,
        ];
        let intent = HybridRankingIntent::from_query("user service tests");
        let query_context = HybridPathWitnessQueryContext::from_query_text("user service tests");

        let boosts =
            accumulate_test_subject_overlay_boosts(&projections.into(), &intent, &query_context);

        let boosts = boosts.iter();
        let boosts = boosts.map(|(path, boost)| (path.as_str(), boost.bonus_millis));
        assert_eq!(
            boosts.collect::<Vec<_>>(),
            [
                ("src/services.rs", 90 + 24 * 6),
                ("src/user_service.rs", 2 * 90 + 23 * 6 + 80 + 60 + 90 + 360),
                ("tests/services.rs", 180 + 24 * 10),
                (
                    "tests/user_service.rs",
                    2 * 180 + 23 * 10 + 160 + 120 + 60 + 120
                ),
            ]
        );
    }

    #[test]
    fn relation_overlay_boosts_add_up_except_for_scip() {
        let query = "editor ui runtime config main";
        let surface_terms = ["src/a.rs", "src/b.rs"].map(|path| PathSurfaceTermProjection {
            path: path.to_owned(),
            term_weights: BTreeMap::from([("config".to_owned(), 3)]),
            exact_terms: Vec::new(),
        });
        let query_context = HybridPathWitnessQueryContext::from_query_text(query);
        let stored = vec![surface_terms.as_slice().into()];
        let surface_terms = SurfaceTerms::new(Arc::default(), Arc::new(stored.into()));
        let surface_terms = surface_terms.for_question(&query_context);
        let bonus = |evidence_source: &str, sources: &[(&str, usize)]| {
            let relations = sources
                .iter()
                .map(|(src_path, score_hint)| PathRelationProjection {
                    src_path: (*src_path).to_owned(),
                    dst_path: "src/shared.rs".to_owned(),
                    relation_kind: "companion_surface".to_owned(),
                    evidence_source: evidence_source.to_owned(),
                    src_family_bits: 0,
                    dst_family_bits: 0,
                    shared_terms: Vec::new(),
                    score_hint: *score_hint,
                })
                .collect::<Vec<_>>();
            accumulate_relation_overlay_boosts(
                &relations.into(),
                &surface_terms,
                &HybridRankingIntent::from_query(query),
                &query_context,
            )
            .into_iter()
            .find(|(path, _)| *path == "src/shared.rs")
            .expect("both relations should lift the shared file")
            .1
            .bonus_millis
        };

        let weak = bonus("scip", &[("src/a.rs", 10)]);
        let strong = bonus("scip", &[("src/b.rs", 20)]);
        assert!(0 < weak && weak < strong);
        let both = [("src/a.rs", 10), ("src/b.rs", 20)];
        assert_eq!(bonus("scip", &both), strong);
        assert_eq!(bonus("path", &both), weak + strong);
    }

    #[test]
    fn companion_surface_overlay_boosts_promote_same_subtree_runtime_and_config_surfaces() {
        let projections = vec![
            StoredPathWitnessProjection::from_path("packages/editor-ui/src/main.ts"),
            StoredPathWitnessProjection::from_path("packages/editor-ui/package.json"),
            StoredPathWitnessProjection::from_path("packages/editor-ui/tsconfig.base.json"),
            StoredPathWitnessProjection::from_path("packages/worker/src/main.ts"),
        ];
        let intent = HybridRankingIntent::from_query("editor ui runtime config main tsconfig");
        let query_context = HybridPathWitnessQueryContext::from_query_text(
            "editor ui runtime config main tsconfig",
        );

        let boosts = accumulate_companion_surface_overlay_boosts(
            &projections.into(),
            &intent,
            &query_context,
        );

        assert!(
            boosts
                .get("packages/editor-ui/package.json")
                .is_some_and(|boost| boost.bonus_millis > 0),
            "same-subtree package surface should receive a companion boost"
        );
        assert!(
            boosts
                .get("packages/editor-ui/tsconfig.base.json")
                .is_some_and(|boost| boost.bonus_millis > 0),
            "same-subtree workspace config should receive a companion boost"
        );
        assert!(
            boosts
                .get("packages/worker/src/main.ts")
                .is_none_or(|boost| boost.bonus_millis == 0),
            "sibling workspace runtime should not inherit an editor-ui companion boost"
        );
    }
}
