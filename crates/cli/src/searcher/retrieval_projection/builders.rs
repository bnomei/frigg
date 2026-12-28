//! Path-heuristic builders for retrieval projection families.
//!
//! Derives test-subject links, entrypoint surfaces, path relations, subtree coverage, surface
//! terms, and anchor sketches from stored path-witness projections and overlay records.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::Path;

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
use super::{RETRIEVAL_PROJECTION_INPUT_MODE_PATH, insert_bounded};

const MAX_RELATIONS_PER_SOURCE: usize = 8;
const MAX_SHARED_TERMS: usize = 8;
const MAX_ANCHOR_SKETCHES_PER_PATH: usize = 3;
const MAX_SURFACE_TERMS_PER_PATH: usize = 24;

pub(crate) fn build_path_relation_projection_records(
    path_witness: &[StoredPathWitnessProjection],
    test_subject: &[StoredTestSubjectProjection],
    entrypoint_surface: &[StoredEntrypointSurfaceProjection],
) -> Vec<PathRelationProjection> {
    let witness_by_path = path_witness
        .iter()
        .map(|projection| (projection.path.as_str(), projection))
        .collect::<HashMap<_, _>>();
    let mut rows = Vec::new();

    for record in test_subject {
        rows.push(PathRelationProjection {
            src_path: record.test_path.clone(),
            dst_path: record.subject_path.clone(),
            relation_kind: "test_subject".to_owned(),
            evidence_source: RETRIEVAL_PROJECTION_INPUT_MODE_PATH.to_owned(),
            src_symbol_id: None,
            dst_symbol_id: None,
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

    // Pairs stay integers until the per-source cap is applied: whole subtrees relate to each other,
    // so building a row per pair would hold sources x candidates rows in memory.
    let terms = relation_terms(path_witness);
    let mut subtrees = HashMap::<&str, SubtreeRelationTargets>::new();
    let mut by_path = (0..path_witness.len()).collect::<Vec<_>>();
    by_path.sort_by(|left, right| path_witness[*left].path.cmp(&path_witness[*right].path));
    for index in by_path {
        let candidate = &path_witness[index];
        let Some(subtree_root) = candidate.subtree_root.as_deref() else {
            continue;
        };
        let targets = subtrees.entry(subtree_root).or_default();
        if let Some(relation_kind) = relation_kind_for_entrypoint_pair(candidate) {
            targets.of_entrypoints.push((index, relation_kind));
        }
        if candidate.flags.is_test_support
            || candidate.flags.is_test_harness
            || candidate.flags.is_package_surface
            || candidate.flags.is_build_config_surface
            || candidate.flags.is_workspace_config_surface
            || candidate.flags.is_entrypoint_build_workflow
            || candidate.flags.is_runtime_config_artifact
        {
            targets.of_companions.push(index);
        }
    }
    let targets_of = |projection: &StoredPathWitnessProjection| {
        subtrees.get(projection.subtree_root.as_deref()?)
    };
    let relation = |src: usize, dst: usize, relation_kind: &str, score_hint: usize| {
        let (src, dst) = (&path_witness[src], &path_witness[dst]);
        PathRelationProjection {
            src_path: src.path.clone(),
            dst_path: dst.path.clone(),
            relation_kind: relation_kind.to_owned(),
            evidence_source: RETRIEVAL_PROJECTION_INPUT_MODE_PATH.to_owned(),
            src_symbol_id: None,
            dst_symbol_id: None,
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

    let runtime_entrypoints = entrypoint_surface
        .iter()
        .filter(|projection| projection.flags.is_runtime_entrypoint)
        .map(|projection| projection.path.as_str())
        .collect::<BTreeSet<_>>();
    rows.par_extend(
        path_witness
            .par_iter()
            .enumerate()
            .filter(|(_, projection)| runtime_entrypoints.contains(projection.path.as_str()))
            .filter_map(|(src, projection)| Some((src, projection, targets_of(projection)?)))
            .flat_map_iter(|(src, projection, targets)| {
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
                        + usize::from(path_witness[dst].source_class == projection.source_class)
                            * 6;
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
                        relation(src, dst, relation_kind, score_hint)
                    })
            }),
    );

    rows.par_extend(
        path_witness
            .par_iter()
            .enumerate()
            .filter(|(_, projection)| {
                projection.flags.is_runtime_companion_surface
                    || projection.flags.is_entrypoint_runtime
            })
            .filter_map(|(src, projection)| Some((src, targets_of(projection)?)))
            .flat_map_iter(|(src, targets)| {
                let mut same_stem = Vec::new();
                let mut sharing_terms = Vec::new();
                for &dst in targets.of_companions.iter().filter(|dst| **dst != src) {
                    if terms[src].same_stem(&terms[dst]) {
                        same_stem.push((dst, 100));
                        if same_stem.len() == MAX_RELATIONS_PER_SOURCE {
                            break;
                        }
                    } else if sharing_terms.len() < MAX_RELATIONS_PER_SOURCE
                        && terms[src].shared_with(&terms[dst]) > 0
                    {
                        sharing_terms.push((dst, 80));
                    }
                }
                same_stem
                    .into_iter()
                    .chain(sharing_terms)
                    .take(MAX_RELATIONS_PER_SOURCE)
                    .map(move |(dst, score_hint)| {
                        relation(src, dst, "companion_surface", score_hint)
                    })
            }),
    );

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

pub(crate) fn build_subtree_coverage_projection_records(
    path_witness: &[StoredPathWitnessProjection],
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
    let mut rows = Vec::new();

    for projection in path_witness {
        let mut term_weights = BTreeMap::<String, u16>::new();
        let mut exact_terms = BTreeSet::<String>::new();
        for term in &projection.path_terms {
            push_weighted_term(&mut term_weights, term, 3);
            exact_terms.insert(term.clone());
        }
        if !projection.file_stem.is_empty() {
            push_weighted_term(&mut term_weights, &projection.file_stem, 4);
            exact_terms.insert(projection.file_stem.clone());
        }
        for alias in family_aliases(projection) {
            push_weighted_term(&mut term_weights, alias, 2);
            exact_terms.insert((*alias).to_owned());
        }
        if let Some(entrypoint) = entrypoint_by_path.get(projection.path.as_str()) {
            for term in &entrypoint.surface_terms {
                push_weighted_term(&mut term_weights, term, 3);
                exact_terms.insert(term.to_owned());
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
            exact_terms.remove(&weakest_key);
        }

        rows.push(PathSurfaceTermProjection {
            path: projection.path.clone(),
            term_weights,
            exact_terms: exact_terms.into_iter().collect(),
        });
    }

    rows.sort_by(|left, right| left.path.cmp(&right.path));
    rows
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
            build_path_anchor_sketch_projection_records_for_path(
                workspace_root,
                projection,
                surface_terms,
            )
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

pub(super) fn build_path_anchor_sketch_projection_records_for_path(
    workspace_root: &Path,
    projection: &StoredPathWitnessProjection,
    surface_terms: &PathSurfaceTermProjection,
) -> Option<Vec<PathAnchorSketchProjection>> {
    let file_path = workspace_root.join(&projection.path);
    let Ok(contents) = fs::read_to_string(&file_path) else {
        return None;
    };
    let contents = super::super::content_scrub::scrub_search_content(&projection.path, &contents);
    let ranked = contents
        .lines()
        .enumerate()
        .filter_map(|(index, line)| {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                return None;
            }
            let lower = trimmed.to_ascii_lowercase();
            let matched_terms = surface_terms
                .exact_terms
                .iter()
                .filter(|term| lower.contains(term.as_str()))
                .take(8)
                .cloned()
                .collect::<Vec<_>>();
            let mut score = matched_terms.len() * 6;
            if !projection.file_stem.is_empty() && lower.contains(&projection.file_stem) {
                score += 10;
            }
            if score == 0 && index > 0 {
                return None;
            }
            Some((
                score.max(1),
                index + 1,
                trim_excerpt(trimmed),
                matched_terms,
            ))
        })
        .collect::<Vec<_>>();
    let mut ranked = ranked;
    ranked.sort_by(|left, right| {
        right
            .0
            .cmp(&left.0)
            .then(left.1.cmp(&right.1))
            .then(left.2.cmp(&right.2))
    });
    ranked.truncate(MAX_ANCHOR_SKETCHES_PER_PATH);

    Some(
        ranked
            .into_iter()
            .enumerate()
            .map(
                |(anchor_rank, (score_hint, line, excerpt, matched_terms))| {
                    PathAnchorSketchProjection {
                        path: projection.path.clone(),
                        anchor_rank,
                        line,
                        anchor_kind: "line_excerpt".to_owned(),
                        excerpt,
                        terms: matched_terms,
                        score_hint,
                    }
                },
            )
            .collect(),
    )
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

/// Relation targets of one subtree, in path order.
#[derive(Default)]
struct SubtreeRelationTargets {
    of_entrypoints: Vec<(usize, &'static str)>,
    of_companions: Vec<usize>,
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

fn relation_terms(path_witness: &[StoredPathWitnessProjection]) -> Vec<RelationTerms> {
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

pub(crate) fn push_weighted_term(
    term_weights: &mut BTreeMap<String, u16>,
    term: &str,
    weight: u16,
) {
    if term.is_empty() {
        return;
    }
    *term_weights.entry(term.to_owned()).or_insert(0) = term_weights
        .get(term)
        .copied()
        .unwrap_or_default()
        .saturating_add(weight);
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
