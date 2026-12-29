//! Path-heuristic builders for retrieval projection families.
//!
//! Derives test-subject links, entrypoint surfaces, path relations, subtree coverage, surface
//! terms, and anchor sketches from stored path-witness projections and overlay records.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::Path;

use memchr::memmem::Finder;
use rayon::prelude::*;

use crate::storage::{
    PathAnchorSketchProjection, PathRelationProjection, PathSurfaceTermProjection,
    SubtreeCoverageProjection,
};

use super::super::overlay_projection::{
    StoredEntrypointSurfaceProjection, StoredTestSubjectProjection,
};
use super::super::path_witness_projection::{
    GenericWitnessSurfaceFamily, StoredPathWitnessProjection, family_bits_for_projection,
    generic_surface_families_for_projection,
};
use super::normalize::MAX_ANCHOR_SKETCHES_PER_PATH;
use super::{RETRIEVAL_PROJECTION_INPUT_MODE_PATH, Sources, insert_bounded};

const MAX_RELATIONS_PER_SOURCE: usize = 8;
const MAX_SHARED_TERMS: usize = 8;
const MAX_SURFACE_TERMS_PER_PATH: usize = 24;
/// What a term of the path and the file stem add to the score of a line.
const TERM_SCORE: usize = 6;
const FILE_STEM_SCORE: usize = 10;

/// Builds the relations from `sources` that follow from paths. `test_subject` has the links from those
/// of them that are tests.
pub(crate) fn build_path_relation_projection_records(
    sources: Sources<'_>,
    path_witness: &[&StoredPathWitnessProjection],
    test_subject: &[StoredTestSubjectProjection],
) -> Vec<PathRelationProjection> {
    let witness_by_path = path_witness
        .iter()
        .map(|projection| (projection.path.as_str(), *projection))
        .collect::<HashMap<_, _>>();
    let mut rows = Vec::new();

    for record in test_subject {
        rows.push(PathRelationProjection {
            src_path: record.test_path.clone(),
            dst_path: record.subject_path.clone(),
            relation_kind: "test_subject".to_owned(),
            evidence_source: RETRIEVAL_PROJECTION_INPUT_MODE_PATH.to_owned(),
            src_family_bits: witness_by_path
                .get(record.test_path.as_str())
                .map(|projection| family_bits_for_projection(projection))
                .unwrap_or_default(),
            dst_family_bits: witness_by_path
                .get(record.subject_path.as_str())
                .map(|projection| family_bits_for_projection(projection))
                .unwrap_or_default(),
            shared_terms: record.shared_terms.clone(),
            score_hint: record.score_hint,
        });
    }

    let subtrees_of_sources = path_witness
        .iter()
        .filter(|projection| sources.contains(&projection.path))
        .filter_map(|projection| projection.subtree_root.as_deref())
        .collect::<HashSet<_>>();
    let files = files_in_subtrees(path_witness, &subtrees_of_sources);
    let pairs = pairs_by_path(&files, &relation_terms(&files), sources, |_| true);
    let row = |(src, dst, relation_kind, score_hint): PathPair| {
        let (src, dst) = (files[src], files[dst]);
        PathRelationProjection {
            src_path: src.path.clone(),
            dst_path: dst.path.clone(),
            relation_kind: relation_kind.to_owned(),
            evidence_source: RETRIEVAL_PROJECTION_INPUT_MODE_PATH.to_owned(),
            src_family_bits: family_bits_for_projection(src),
            dst_family_bits: family_bits_for_projection(dst),
            shared_terms: shared_terms_between(
                &src.path_terms,
                &dst.path_terms,
                &src.file_stem,
                &dst.file_stem,
            ),
            score_hint,
        }
    };
    rows.par_extend(pairs.into_par_iter().map(row));

    rows.sort_by(|left, right| {
        left.src_path
            .cmp(&right.src_path)
            .then(left.dst_path.cmp(&right.dst_path))
            .then(left.relation_kind.cmp(&right.relation_kind))
    });
    rows.dedup_by(|left, right| {
        left.src_path == right.src_path
            && left.dst_path == right.dst_path
            && left.relation_kind == right.relation_kind
    });
    rows
}

/// Finds the files that paths relate to other files after some were added or removed. The links of
/// tests do not count.
pub(crate) fn sources_with_other_path_relations(
    others: &[&StoredPathWitnessProjection],
    removed: &[&StoredPathWitnessProjection],
    added: &[&StoredPathWitnessProjection],
) -> BTreeSet<String> {
    // Paths relate only files of the same subtree.
    let subtrees = removed
        .iter()
        .chain(added)
        .filter_map(|projection| projection.subtree_root.as_deref())
        .collect::<HashSet<_>>();
    let mut files = files_in_subtrees(others, &subtrees);
    let first_removed = files.len();
    files.extend(files_in_subtrees(removed, &subtrees));
    let first_added = files.len();
    files.extend(files_in_subtrees(added, &subtrees));

    // Most files are nobody's companion. When one of these comes or goes, only its own relations and
    // those from entrypoints can change.
    let changes_companions = files[first_removed..].iter().any(|file| is_companion(file));
    let sources = files.iter().enumerate().filter(|(index, file)| {
        changes_companions || *index >= first_removed || file.flags.is_entrypoint_runtime
    });
    let sources = sources.map(|(_, file)| file.path.clone()).collect();
    let sources = Sources::Only(&sources);

    let terms = relation_terms(&files);
    let mut before = pairs_by_path(&files, &terms, sources, |file| file < first_added);
    let mut after = pairs_by_path(&files, &terms, sources, |file| {
        !(first_removed..first_added).contains(&file)
    });
    before.sort_unstable();
    after.sort_unstable();
    let only_before = before
        .iter()
        .filter(|pair| after.binary_search(pair).is_err());
    let only_after = after
        .iter()
        .filter(|pair| before.binary_search(pair).is_err());
    only_before
        .chain(only_after)
        .map(|(src, ..)| files[*src].path.clone())
        .collect()
}

fn files_in_subtrees<'a>(
    files: &[&'a StoredPathWitnessProjection],
    subtrees: &HashSet<&str>,
) -> Vec<&'a StoredPathWitnessProjection> {
    let is_in_subtrees = |file: &&&StoredPathWitnessProjection| {
        let root = file.subtree_root.as_deref();
        root.is_some_and(|root| subtrees.contains(root))
    };
    files.iter().filter(is_in_subtrees).copied().collect()
}

/// A relation that follows from the paths of two files: their positions in a list, its kind and its
/// score.
type PathPair = (usize, usize, &'static str, usize);

/// Finds what paths relate to those of `files` that are sources. Only the files that `exist` count.
///
/// Whole subtrees relate to each other, so the pairs stay integers, and each file gets only the
/// strongest.
fn pairs_by_path(
    files: &[&StoredPathWitnessProjection],
    terms: &[RelationTerms],
    sources: Sources<'_>,
    exists: impl Fn(usize) -> bool + Sync,
) -> Vec<PathPair> {
    let mut subtrees = HashMap::<&str, SubtreeRelationTargets>::new();
    let mut by_path = (0..files.len())
        .filter(|file| exists(*file))
        .collect::<Vec<_>>();
    by_path.sort_by(|left, right| files[*left].path.cmp(&files[*right].path));
    for index in by_path {
        let candidate = files[index];
        let Some(subtree_root) = candidate.subtree_root.as_deref() else {
            continue;
        };
        let targets = subtrees.entry(subtree_root).or_default();
        if let Some(relation_kind) = relation_kind_for_entrypoint_pair(candidate) {
            targets.of_entrypoints.push((index, relation_kind));
        }
        if is_companion(candidate) {
            targets.of_companions.push(index);
            if let Some(stem) = terms[index].stem {
                let with_stem = targets.companions_by_stem.entry(stem).or_default();
                with_stem.push(index);
            }
        }
    }
    let sources_with_targets = |is_wanted: fn(&StoredPathWitnessProjection) -> bool| {
        let subtrees = &subtrees;
        let exists = &exists;
        files
            .par_iter()
            .enumerate()
            .filter(move |(src, file)| {
                is_wanted(file) && exists(*src) && sources.contains(&file.path)
            })
            .filter_map(move |(src, file)| {
                Some((src, subtrees.get(file.subtree_root.as_deref()?)?))
            })
    };

    let entrypoints = sources_with_targets(|file| file.flags.is_entrypoint_runtime);
    let mut pairs = entrypoints
        .flat_map_iter(|(src, targets)| {
            // Targets are in path order, so their position breaks ties between equal scores.
            let mut strongest = Vec::new();
            for (position, &(dst, _)) in targets.of_entrypoints.iter().enumerate() {
                let shared_terms = terms[src].shared_with(&terms[dst]);
                if dst == src || shared_terms == 0 {
                    continue;
                }
                let score_hint = 100
                    + shared_terms * 12
                    + usize::from(terms[src].same_stem(&terms[dst])) * 18
                    + usize::from(files[dst].source_class == files[src].source_class) * 6;
                insert_bounded(
                    &mut strongest,
                    (Reverse(score_hint), position),
                    MAX_RELATIONS_PER_SOURCE,
                );
            }
            strongest
                .into_iter()
                .map(move |(Reverse(score_hint), position)| {
                    let (dst, relation_kind) = targets.of_entrypoints[position];
                    (src, dst, relation_kind, score_hint)
                })
        })
        .collect::<Vec<_>>();

    let with_companions = sources_with_targets(|file| {
        file.flags.is_runtime_companion_surface || file.flags.is_entrypoint_runtime
    });
    pairs.par_extend(with_companions.flat_map_iter(|(src, targets)| {
        let of_source = &terms[src];
        let same_stem = of_source
            .stem
            .and_then(|stem| targets.companions_by_stem.get(&stem));
        let same_stem = same_stem.into_iter().flatten().map(|&dst| (dst, 100));
        let sharing_terms = targets.of_companions.iter().filter(|&&dst| {
            !of_source.same_stem(&terms[dst]) && of_source.shared_with(&terms[dst]) > 0
        });
        same_stem
            .chain(sharing_terms.map(|&dst| (dst, 80)))
            .filter(move |(dst, _)| *dst != src)
            .take(MAX_RELATIONS_PER_SOURCE)
            .map(move |(dst, score_hint)| (src, dst, "companion_surface", score_hint))
    }));
    pairs
}

pub(crate) fn build_subtree_coverage_projection_records(
    path_witness: &[&StoredPathWitnessProjection],
) -> Vec<SubtreeCoverageProjection> {
    let mut grouped = BTreeMap::<(String, String), Vec<&StoredPathWitnessProjection>>::new();
    for projection in path_witness {
        let Some(subtree_root) = projection.subtree_root.clone() else {
            continue;
        };
        for family in generic_surface_families_for_projection(projection) {
            grouped
                .entry((subtree_root.clone(), family_name(family).to_owned()))
                .or_default()
                .push(projection);
        }
    }

    let mut rows = grouped
        .into_iter()
        .map(|((subtree_root, family), mut projections)| {
            projections.sort_by(|left, right| {
                projection_score_hint(right)
                    .cmp(&projection_score_hint(left))
                    .then(left.path.cmp(&right.path))
            });
            let exemplar = projections[0];
            SubtreeCoverageProjection {
                subtree_root,
                family,
                path_count: projections.len(),
                exemplar_path: exemplar.path.clone(),
                exemplar_score_hint: projection_score_hint(exemplar),
            }
        })
        .collect::<Vec<_>>();
    rows.sort_by(|left, right| {
        left.subtree_root
            .cmp(&right.subtree_root)
            .then(left.family.cmp(&right.family))
    });
    rows
}

pub(crate) fn build_path_surface_term_projection_records(
    path_witness: &[StoredPathWitnessProjection],
    entrypoint_surface: &[StoredEntrypointSurfaceProjection],
) -> Vec<PathSurfaceTermProjection> {
    let entrypoint_by_path = entrypoint_surface
        .iter()
        .map(|projection| (projection.path.as_str(), projection))
        .collect::<BTreeMap<_, _>>();
    let mut rows = path_witness
        .iter()
        .map(|projection| {
            let entrypoint = entrypoint_by_path.get(projection.path.as_str()).copied();
            surface_terms_of_path(projection, entrypoint)
        })
        .collect::<Vec<_>>();
    rows.sort_by(|left, right| left.path.cmp(&right.path));
    rows
}

pub(super) fn surface_terms_of_path(
    projection: &StoredPathWitnessProjection,
    entrypoint: Option<&StoredEntrypointSurfaceProjection>,
) -> PathSurfaceTermProjection {
    let mut term_weights = BTreeMap::<String, u16>::new();
    for term in &projection.path_terms {
        push_weighted_term(&mut term_weights, term, 3);
    }
    if !projection.file_stem.is_empty() {
        push_weighted_term(&mut term_weights, &projection.file_stem, 4);
    }
    for alias in family_aliases(projection) {
        push_weighted_term(&mut term_weights, alias, 2);
    }
    if let Some(entrypoint) = entrypoint {
        for term in &entrypoint.surface_terms {
            push_weighted_term(&mut term_weights, term, 3);
        }
    }

    while term_weights.len() > MAX_SURFACE_TERMS_PER_PATH {
        let Some(weakest_key) = term_weights
            .iter()
            .min_by(|left, right| left.1.cmp(right.1).then_with(|| right.0.cmp(left.0)))
            .map(|(term, _)| term.clone())
        else {
            break;
        };
        term_weights.remove(&weakest_key);
    }

    PathSurfaceTermProjection {
        path: projection.path.clone(),
        exact_terms: term_weights.keys().cloned().collect(),
        term_weights,
    }
}

pub(crate) fn build_path_anchor_sketch_projection_records(
    workspace_root: &Path,
    path_witness: &[StoredPathWitnessProjection],
    path_surface_terms: &[PathSurfaceTermProjection],
) -> Vec<PathAnchorSketchProjection> {
    let surface_terms_by_path = path_surface_terms
        .iter()
        .map(|projection| (projection.path.as_str(), projection))
        .collect::<BTreeMap<_, _>>();
    let mut rows = path_witness
        .par_iter()
        .filter_map(|projection| {
            let surface_terms = surface_terms_by_path.get(projection.path.as_str())?;
            let source = fs::read_to_string(workspace_root.join(&projection.path)).ok()?;
            Some(line_anchors(projection, surface_terms, &source))
        })
        .flatten()
        .collect::<Vec<_>>();

    rows.sort_by(|left, right| {
        left.path
            .cmp(&right.path)
            .then(left.anchor_rank.cmp(&right.anchor_rank))
    });
    rows
}

/// The lines of a file that contain most of its terms.
pub(super) fn line_anchors(
    projection: &StoredPathWitnessProjection,
    surface_terms: &PathSurfaceTermProjection,
    source: &str,
) -> Vec<PathAnchorSketchProjection> {
    let contents = super::super::content_scrub::scrub_search_content(&projection.path, source);
    let strongest = strongest_lines(&contents, &surface_terms.exact_terms, &projection.file_stem);

    strongest
        .into_iter()
        .enumerate()
        .map(|(anchor_rank, (Reverse(score_hint), start, trimmed))| {
            let lines_before = memchr::memchr_iter(b'\n', &contents.as_bytes()[..start]);
            PathAnchorSketchProjection {
                path: projection.path.clone(),
                anchor_rank,
                line: lines_before.count() + 1,
                anchor_kind: "line_excerpt".to_owned(),
                excerpt: trim_excerpt(trimmed),
                terms: terms_in_line(&surface_terms.exact_terms, &trimmed.to_ascii_lowercase())
                    .cloned()
                    .collect(),
                score_hint,
            }
        })
        .collect()
}

/// The lines with the best scores, best first and then in the order of the file, as score, offset and
/// text. The first line counts even without a word of the path.
///
/// Most lines cannot get among the best. So this does not score every line, but looks for the words
/// in the whole text and goes on to the next line that has enough of them.
fn strongest_lines<'a>(
    contents: &'a str,
    terms: &[String],
    file_stem: &str,
) -> Vec<(Reverse<usize>, usize, &'a str)> {
    let lower = contents.to_ascii_lowercase();
    let mut words = terms
        .iter()
        .map(|term| AnchorWord::new(term, TERM_SCORE))
        .collect::<Vec<_>>();
    if !file_stem.is_empty() {
        match terms.iter().position(|term| term == file_stem) {
            Some(term) => words[term].score += FILE_STEM_SCORE,
            None => words.push(AnchorWord::new(file_stem, FILE_STEM_SCORE)),
        }
    }

    let mut strongest = Vec::new();
    let mut start = 0;
    loop {
        let length = memchr::memchr(b'\n', &lower.as_bytes()[start..]);
        let end = length.map_or(lower.len(), |length| start + length);
        let trimmed = contents[start..end].trim();
        let lower_line = lower[start..end].trim();
        let mut score = terms_in_line(terms, lower_line).count() * TERM_SCORE;
        if !file_stem.is_empty() && lower_line.contains(file_stem) {
            score += FILE_STEM_SCORE;
        }
        if start == 0 {
            score = score.max(1);
        }
        if score > 0 && !trimmed.is_empty() {
            insert_bounded(
                &mut strongest,
                (Reverse(score), start, trimmed),
                MAX_ANCHOR_SKETCHES_PER_PATH,
            );
        }

        // Of two lines with the same score the first one stays.
        let score_to_beat = match strongest.get(MAX_ANCHOR_SKETCHES_PER_PATH - 1) {
            Some((Reverse(score), ..)) => *score,
            None => 0,
        };
        if end == lower.len() {
            return strongest;
        }
        match next_line_above(score_to_beat, lower.as_bytes(), end + 1, &mut words) {
            Some(line) => start = line,
            None => return strongest,
        }
    }
}

/// A term or the file stem, and where it is next in a text.
struct AnchorWord<'a> {
    finder: Finder<'a>,
    /// What the word adds to the score of a line.
    score: usize,
    /// `usize::MAX` after the last one.
    next: usize,
}

impl<'a> AnchorWord<'a> {
    fn new(word: &'a str, score: usize) -> Self {
        Self {
            finder: Finder::new(word),
            score,
            next: 0,
        }
    }
}

/// The start of the next line whose words may add up to more than `score`, from the line at `start`
/// on.
fn next_line_above(
    score: usize,
    text: &[u8],
    mut start: usize,
    words: &mut [AnchorWord<'_>],
) -> Option<usize> {
    loop {
        for word in &mut *words {
            if word.next < start {
                let next = word.finder.find(&text[start..]);
                word.next = next.map_or(usize::MAX, |next| start + next);
            }
        }
        // No line before the word that brings the sum above `score` can have enough words.
        words.sort_unstable_by_key(|word| word.next);
        let mut sum = 0;
        let decisive = words.iter().find(|word| {
            sum += word.score;
            sum > score
        })?;
        if decisive.next == usize::MAX {
            return None;
        }
        match memchr::memrchr(b'\n', &text[start..decisive.next]) {
            // The other words may not be in that line.
            Some(line_break) => start += line_break + 1,
            None => return Some(start),
        }
    }
}

fn terms_in_line<'a>(terms: &'a [String], lower_line: &'a str) -> impl Iterator<Item = &'a String> {
    terms
        .iter()
        .filter(|term| lower_line.contains(term.as_str()))
        .take(8)
}

fn relation_kind_for_entrypoint_pair(
    candidate: &StoredPathWitnessProjection,
) -> Option<&'static str> {
    if candidate.flags.is_entrypoint_build_workflow {
        return Some("entrypoint_workflow");
    }
    if candidate.flags.is_runtime_config_artifact || candidate.flags.is_build_config_surface {
        return Some("entrypoint_config");
    }
    if candidate.flags.is_package_surface {
        return Some("entrypoint_package");
    }
    if candidate.flags.is_workspace_config_surface {
        return Some("entrypoint_workspace");
    }
    if candidate.flags.is_runtime_companion_surface {
        return Some("companion_surface");
    }
    None
}

/// Whether runtime files of the same subtree are related to this one.
fn is_companion(candidate: &StoredPathWitnessProjection) -> bool {
    let flags = &candidate.flags;
    flags.is_test_support
        || flags.is_test_harness
        || flags.is_package_surface
        || flags.is_build_config_surface
        || flags.is_workspace_config_surface
        || flags.is_entrypoint_build_workflow
        || flags.is_runtime_config_artifact
}

/// Relation targets of one subtree, in path order.
#[derive(Default)]
struct SubtreeRelationTargets {
    of_entrypoints: Vec<(usize, &'static str)>,
    of_companions: Vec<usize>,
    companions_by_stem: HashMap<u32, Vec<usize>>,
}

/// Interned path terms and file stem of one witness row.
struct RelationTerms {
    terms: Vec<u32>,
    stem: Option<u32>,
}

impl RelationTerms {
    fn same_stem(&self, other: &Self) -> bool {
        self.stem.is_some() && self.stem == other.stem
    }

    /// Counts what [`shared_terms_between`] returns for the same two rows.
    fn shared_with(&self, other: &Self) -> usize {
        let shared = self
            .terms
            .iter()
            .filter(|term| other.terms.contains(term))
            .count();
        let stem_is_extra = self.same_stem(other)
            && !self
                .stem
                .is_some_and(|stem| self.terms.contains(&stem) && other.terms.contains(&stem));
        (shared + usize::from(stem_is_extra)).min(MAX_SHARED_TERMS)
    }
}

fn relation_terms(path_witness: &[&StoredPathWitnessProjection]) -> Vec<RelationTerms> {
    let mut ids = HashMap::<&str, u32>::new();
    let mut intern = |term| {
        let next = ids.len() as u32;
        *ids.entry(term).or_insert(next)
    };
    path_witness
        .iter()
        .map(|projection| {
            let mut terms = projection
                .path_terms
                .iter()
                .map(|term| intern(term.as_str()))
                .collect::<Vec<_>>();
            terms.sort_unstable();
            terms.dedup();
            RelationTerms {
                terms,
                stem: (!projection.file_stem.is_empty())
                    .then(|| intern(projection.file_stem.as_str())),
            }
        })
        .collect()
}

fn shared_terms_between(
    left_terms: &[String],
    right_terms: &[String],
    left_file_stem: &str,
    right_file_stem: &str,
) -> Vec<String> {
    let mut shared = left_terms
        .iter()
        .filter(|term| right_terms.iter().any(|candidate| candidate == *term))
        .cloned()
        .collect::<BTreeSet<_>>();
    if !left_file_stem.is_empty() && left_file_stem == right_file_stem {
        shared.insert(left_file_stem.to_owned());
    }
    shared.into_iter().take(MAX_SHARED_TERMS).collect()
}

fn push_weighted_term(term_weights: &mut BTreeMap<String, u16>, term: &str, weight: u16) {
    if term.is_empty() {
        return;
    }
    if let Some(total) = term_weights.get_mut(term) {
        *total = total.saturating_add(weight);
    } else {
        term_weights.insert(term.to_owned(), weight);
    }
}

fn family_aliases(projection: &StoredPathWitnessProjection) -> &'static [&'static str] {
    if projection.flags.is_entrypoint_runtime {
        return &["entrypoint", "main", "bootstrap", "startup"];
    }
    if projection.flags.is_runtime_companion_surface {
        return &["runtime", "service", "server"];
    }
    if projection.flags.is_package_surface {
        return &["package", "manifest", "dependency"];
    }
    if projection.flags.is_build_config_surface || projection.flags.is_entrypoint_build_workflow {
        return &["build", "config", "workflow"];
    }
    if projection.flags.is_workspace_config_surface {
        return &["workspace", "tooling", "monorepo"];
    }
    if projection.flags.is_test_support || projection.flags.is_test_harness {
        return &["test", "tests", "spec", "integration"];
    }
    &[]
}

fn family_name(family: GenericWitnessSurfaceFamily) -> &'static str {
    match family {
        GenericWitnessSurfaceFamily::Runtime => "runtime",
        GenericWitnessSurfaceFamily::Tests => "tests",
        GenericWitnessSurfaceFamily::PackageSurface => "package_surface",
        GenericWitnessSurfaceFamily::BuildConfig => "build_config",
        GenericWitnessSurfaceFamily::Entrypoint => "entrypoint",
        GenericWitnessSurfaceFamily::WorkspaceConfig => "workspace_config",
    }
}

fn projection_score_hint(projection: &StoredPathWitnessProjection) -> usize {
    let mut score = projection.path_terms.len() * 4;
    if projection.flags.is_entrypoint_runtime {
        score += 24;
    }
    if projection.flags.is_runtime_companion_surface {
        score += 16;
    }
    if projection.flags.is_test_support || projection.flags.is_test_harness {
        score += 14;
    }
    if projection.flags.is_package_surface {
        score += 12;
    }
    if projection.flags.is_build_config_surface || projection.flags.is_entrypoint_build_workflow {
        score += 10;
    }
    if projection.flags.is_workspace_config_surface {
        score += 8;
    }
    score
}

pub(crate) fn trim_excerpt(line: &str) -> String {
    const MAX_CHARS: usize = 160;
    if line.chars().count() <= MAX_CHARS {
        return line.to_owned();
    }
    let mut trimmed = line.chars().take(MAX_CHARS).collect::<String>();
    trimmed.push_str("...");
    trimmed
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::time::{SystemTime, UNIX_EPOCH};

    use crate::storage::PathSurfaceTermProjection;

    use super::*;

    struct TempWorkspace {
        root: PathBuf,
    }

    impl TempWorkspace {
        fn new(name: &str) -> Self {
            let nonce = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("system clock before unix epoch")
                .as_nanos();
            let root = std::env::temp_dir().join(format!("frigg-anchor-sketch-{name}-{nonce}"));
            fs::create_dir_all(&root).expect("create temp workspace");
            Self { root }
        }

        fn write(&self, path: &str, contents: &str) {
            let absolute = self.root.join(path);
            if let Some(parent) = absolute.parent() {
                fs::create_dir_all(parent).expect("create temp parent");
            }
            fs::write(absolute, contents).expect("write temp file");
        }

        fn path(&self) -> &Path {
            &self.root
        }
    }

    impl Drop for TempWorkspace {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    fn surface_terms(path: &str, exact_terms: Vec<&str>) -> PathSurfaceTermProjection {
        PathSurfaceTermProjection {
            path: path.to_owned(),
            term_weights: BTreeMap::new(),
            exact_terms: exact_terms.into_iter().map(str::to_owned).collect(),
        }
    }

    #[test]
    fn path_anchor_sketch_keeps_the_lines_with_the_most_words_of_the_path() {
        let workspace = TempWorkspace::new("best-lines");
        let path = "std/json/parse.txt";
        let anchors_of = |contents: &str| {
            workspace.write(path, contents);
            let anchors = build_path_anchor_sketch_projection_records(
                workspace.path(),
                &[StoredPathWitnessProjection::from_path(path)],
                &[surface_terms(path, vec!["json", "parse", "std"])],
            );
            anchors
                .into_iter()
                .map(|anchor| (anchor.score_hint, anchor.line, anchor.excerpt, anchor.terms))
                .collect::<Vec<_>>()
        };
        let anchor = |score: usize, line: usize, excerpt: &str, terms: &[&str]| {
            let terms = terms.iter().map(|term| (*term).to_owned()).collect();
            (score, line, excerpt.to_owned(), terms)
        };

        // The first line counts without a word. The file stem adds 10 to the 6 of its term.
        let text = "a\r\n\n  json\njson std\njson\nJSON; std Parser\nstd json\nstd parse\n";
        assert_eq!(
            anchors_of(text),
            [
                anchor(28, 6, "JSON; std Parser", &["json", "parse", "std"]),
                anchor(22, 8, "std parse", &["parse", "std"]),
                anchor(12, 4, "json std", &["json", "std"]),
            ]
        );
        assert_eq!(
            anchors_of("a\nb\n\tstd\nc"),
            [anchor(6, 3, "std", &["std"]), anchor(1, 1, "a", &[])]
        );
        assert_eq!(anchors_of("\nb\n"), []);
    }

    #[test]
    fn path_anchor_sketch_scrubs_leading_markdown_html_comment() {
        let workspace = TempWorkspace::new("markdown-scrub");
        workspace.write(
            "README.md",
            "<!-- frigg-internal: hidden note -->\n# Project Runtime\n",
        );
        let path_witness = vec![StoredPathWitnessProjection::from_path("README.md")];
        let path_surface_terms = vec![surface_terms("README.md", vec!["project", "runtime"])];

        let anchors = build_path_anchor_sketch_projection_records(
            workspace.path(),
            &path_witness,
            &path_surface_terms,
        );

        assert_eq!(anchors.len(), 1);
        assert_eq!(anchors[0].line, 2);
        assert_eq!(anchors[0].excerpt, "# Project Runtime");
        assert!(
            !anchors[0].excerpt.contains("frigg-internal"),
            "markdown leading comment should not be persisted as an anchor excerpt"
        );
    }

    #[test]
    fn path_anchor_sketch_keeps_non_markdown_leading_comment() {
        let workspace = TempWorkspace::new("non-markdown-comment");
        workspace.write(
            "notes.txt",
            "<!-- visible text comment -->\n# Project Runtime\n",
        );
        let path_witness = vec![StoredPathWitnessProjection::from_path("notes.txt")];
        let path_surface_terms = vec![surface_terms("notes.txt", Vec::new())];

        let anchors = build_path_anchor_sketch_projection_records(
            workspace.path(),
            &path_witness,
            &path_surface_terms,
        );

        assert_eq!(anchors.len(), 1);
        assert_eq!(anchors[0].line, 1);
        assert_eq!(anchors[0].excerpt, "<!-- visible text comment -->");
    }
}
