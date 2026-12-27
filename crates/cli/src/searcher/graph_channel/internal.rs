//! Graph channel expansion from lexical anchors and retrieval projections.
//!
//! Builds a bounded candidate pool by walking symbol definitions, PHP/Blade evidence edges, and
//! projected path relations, then emits graph-channel hits with deterministic ordering.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::UNIX_EPOCH;

use crate::domain::{
    EvidenceAnchor, EvidenceAnchorKind, EvidenceChannel, FriggResult, model::TextMatch,
};
use crate::graph::{HeuristicConfidence, RelationKind, SymbolGraph};
use crate::indexer::{
    PhpDeclarationRelation, SymbolDefinition, extract_php_graph_analysis_from_source,
    extract_php_source_evidence_from_source, extract_symbols_from_source_with_identity_path,
    php_declaration_relation_edges_for_relations,
    php_heuristic_implementation_candidates_for_target, register_symbol_definitions,
    resolve_php_target_evidence_edges,
};
use crate::languages::{
    BladeSourceEvidence, PhpSourceEvidence, SymbolLanguage,
    extract_blade_source_evidence_from_source, php_symbol_indices_by_lower_name,
    php_symbol_indices_by_name, resolve_blade_relation_evidence_edges,
};
use crate::storage::PathRelationProjection;
use blake3::Hasher as SignatureHasher;

use super::ProjectedGraphContext;
use super::{
    HYBRID_GRAPH_CANDIDATE_POOL_MIN, HYBRID_GRAPH_CANDIDATE_POOL_MULTIPLIER,
    HYBRID_GRAPH_MAX_ANCHORS, HYBRID_GRAPH_MAX_NEIGHBORS_PER_ANCHOR, HybridChannelHit,
    HybridDocumentRef, HybridGraphFileAnalysis, HybridGraphFileAnalysisCacheKey,
    SearchCandidateUniverse, TextSearcher, hybrid_path_has_exact_stem_match,
    hybrid_query_exact_terms,
};
use crate::searcher::candidates::normalize_repository_relative_path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum HybridGraphAnchorKind {
    SymbolNameExact,
    FileStemExact,
    CanonicalFileSymbol,
}

#[derive(Debug, Clone)]
struct HybridGraphAnchor {
    symbol_id: String,
    symbol_name: String,
    symbol_path: String,
    symbol_line: usize,
    kind: HybridGraphAnchorKind,
    term: String,
}

#[derive(Debug, Clone)]
struct ProjectedGraphAnchor {
    path: String,
    line: usize,
    excerpt: String,
    kind: HybridGraphAnchorKind,
    term: String,
}

#[derive(Debug, Clone, Default)]
struct HybridGraphSymbolIndex {
    symbols_by_relative_path: BTreeMap<String, Vec<usize>>,
    symbol_index_by_stable_id: BTreeMap<String, usize>,
}

#[derive(Debug, Default)]
struct HybridGraphCandidateExtraction {
    symbols: Vec<SymbolDefinition>,
    php_declaration_relations_by_relative_path: BTreeMap<String, Vec<PhpDeclarationRelation>>,
    php_evidence_by_relative_path: BTreeMap<String, PhpSourceEvidence>,
    blade_evidence_by_relative_path: BTreeMap<String, BladeSourceEvidence>,
}

pub(in crate::searcher) const HYBRID_GRAPH_ARTIFACT_VERSION: u32 = 2;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(in crate::searcher) struct HybridGraphArtifactCacheKey {
    pub(in crate::searcher) repository_id: String,
    pub(in crate::searcher) snapshot_id: Option<String>,
    candidate_signature: String,
    artifact_version: u32,
}

#[derive(Debug, Clone)]
pub(in crate::searcher) struct HybridGraphArtifact {
    graph: Arc<SymbolGraph>,
    candidate_files: Vec<(String, PathBuf)>,
    symbols: Vec<SymbolDefinition>,
    symbol_index: HybridGraphSymbolIndex,
}

pub(in crate::searcher) fn search_graph_channel_hits(
    searcher: &TextSearcher,
    query_text: &str,
    candidate_universe: &SearchCandidateUniverse,
    lexical_matches: &[TextMatch],
    limit: usize,
) -> FriggResult<Vec<HybridChannelHit>> {
    if limit == 0 {
        return Ok(Vec::new());
    }

    let exact_terms = hybrid_query_exact_terms(query_text);

    let graph_candidate_limit = limit
        .saturating_mul(HYBRID_GRAPH_CANDIDATE_POOL_MULTIPLIER)
        .max(HYBRID_GRAPH_CANDIDATE_POOL_MIN);
    let mut graph_hits = Vec::new();

    for repository in &candidate_universe.repositories {
        let allowed_paths = select_hybrid_graph_candidate_paths(
            repository,
            lexical_matches,
            &exact_terms,
            graph_candidate_limit,
        );
        if allowed_paths.is_empty() {
            continue;
        }
        let non_exact_seed_paths =
            select_non_exact_graph_seed_paths(repository, lexical_matches, &allowed_paths);
        if let Some(projected_hits) = search_projected_graph_channel_hits(
            searcher,
            repository,
            &allowed_paths,
            &exact_terms,
            &non_exact_seed_paths,
            graph_candidate_limit,
        ) {
            graph_hits.extend(projected_hits);
            continue;
        }

        let Some(artifact) = hybrid_graph_artifact(searcher, repository) else {
            continue;
        };

        let anchors = select_hybrid_graph_anchors(
            &artifact.symbols,
            &artifact.symbol_index.symbols_by_relative_path,
            &allowed_paths,
            &exact_terms,
            &non_exact_seed_paths,
        );
        if anchors.is_empty() {
            continue;
        }
        let emittable_paths = expand_artifact_graph_emittable_paths(
            repository.root.as_path(),
            artifact.graph.as_ref(),
            &anchors,
            &artifact.candidate_files,
            &artifact.symbols,
            &artifact.symbol_index,
            &allowed_paths,
        );
        let selected_candidate_files = artifact
            .candidate_files
            .iter()
            .filter(|(relative_path, _)| emittable_paths.contains(relative_path))
            .cloned()
            .collect::<Vec<_>>();
        if selected_candidate_files.is_empty() {
            continue;
        }

        graph_hits.extend(build_hybrid_graph_channel_hits(
            &repository.repository_id,
            repository.root.as_path(),
            artifact.graph.as_ref(),
            &anchors,
            &selected_candidate_files,
            &artifact.symbols,
            &artifact.symbol_index,
            graph_candidate_limit,
            Some(&emittable_paths),
        ));
    }

    Ok(graph_hits)
}

fn expand_artifact_graph_emittable_paths(
    root: &Path,
    graph: &SymbolGraph,
    anchors: &[HybridGraphAnchor],
    candidate_files: &[(String, PathBuf)],
    symbols: &[SymbolDefinition],
    symbol_index: &HybridGraphSymbolIndex,
    seed_paths: &BTreeSet<String>,
) -> BTreeSet<String> {
    let mut expanded = seed_paths.clone();
    let candidate_paths = candidate_files
        .iter()
        .map(|(relative_path, _)| relative_path.as_str())
        .collect::<BTreeSet<_>>();

    for anchor in anchors.iter().take(HYBRID_GRAPH_MAX_ANCHORS) {
        let mut adjacency = graph
            .incoming_adjacency(&anchor.symbol_id)
            .into_iter()
            .map(|adjacent| (0_u8, adjacent))
            .chain(
                graph
                    .outgoing_adjacency(&anchor.symbol_id)
                    .into_iter()
                    .map(|adjacent| (1_u8, adjacent)),
            )
            .collect::<Vec<_>>();
        adjacency.sort_by(|(left_direction, left), (right_direction, right)| {
            hybrid_graph_neighbor_order((*left_direction, left), (*right_direction, right))
        });
        adjacency.truncate(HYBRID_GRAPH_MAX_NEIGHBORS_PER_ANCHOR);
        for (_, adjacent) in adjacency {
            let relative_path =
                normalize_repository_relative_path(root, Path::new(&adjacent.symbol.path));
            if candidate_paths.contains(relative_path.as_str()) {
                expanded.insert(relative_path);
            }
        }

        if anchor.kind != HybridGraphAnchorKind::SymbolNameExact {
            continue;
        }
        let Some(target_symbol_index) = symbol_index
            .symbol_index_by_stable_id
            .get(&anchor.symbol_id)
            .copied()
        else {
            continue;
        };
        let target_symbol = &symbols[target_symbol_index];
        for (source_symbol_index, _) in php_heuristic_implementation_candidates_for_target(
            target_symbol,
            candidate_files,
            symbols,
            &symbol_index.symbols_by_relative_path,
            None,
            None,
        ) {
            let Some(symbol) = symbols.get(source_symbol_index) else {
                continue;
            };
            let relative_path = normalize_repository_relative_path(root, &symbol.path);
            if candidate_paths.contains(relative_path.as_str()) {
                expanded.insert(relative_path);
            }
        }
    }

    expanded
}

fn search_projected_graph_channel_hits(
    searcher: &TextSearcher,
    repository: &super::RepositoryCandidateUniverse,
    allowed_paths: &BTreeSet<String>,
    exact_terms: &[String],
    non_exact_seed_paths: &[String],
    limit: usize,
) -> Option<Vec<HybridChannelHit>> {
    let projected = searcher
        .projection_store_service
        .load_projected_graph_context_for_repository(repository)?;
    let anchors = select_projected_graph_anchors(
        &projected,
        allowed_paths,
        exact_terms,
        non_exact_seed_paths,
    );
    if anchors.is_empty() {
        return Some(Vec::new());
    }
    let emittable_paths =
        expand_projected_graph_emittable_paths(repository, &projected, allowed_paths, &anchors);

    let mut hits = Vec::new();
    let mut emitted_neighbor = false;
    for anchor in anchors.iter().take(HYBRID_GRAPH_MAX_ANCHORS) {
        hits.push(HybridChannelHit {
            channel: EvidenceChannel::GraphPrecise,
            document: HybridDocumentRef {
                repository_id: repository.repository_id.clone(),
                path: anchor.path.clone(),
                line: anchor.line,
                column: 1,
            },
            anchor: EvidenceAnchor::new(EvidenceAnchorKind::Symbol, anchor.line, 1, anchor.line, 1)
                .with_detail(anchor.excerpt.clone()),
            raw_score: hybrid_graph_anchor_kind_score(anchor.kind),
            excerpt: anchor.excerpt.as_str().into(),
            provenance_ids: vec![format!(
                "graph_projection:{}:{}:{}",
                anchor.term, anchor.path, anchor.line
            )],
        });

        let Some(adjacency) = projected.adjacency_by_path.get(&anchor.path) else {
            continue;
        };
        let mut emitted_neighbors = 0usize;
        for adjacent in adjacency {
            if !emittable_paths.contains(&adjacent.target_path) {
                continue;
            }
            let relation = &projected.relations[adjacent.relation_index];
            let target_path = &adjacent.target_path;
            let (line, excerpt) = projected_anchor_excerpt_for_path(&projected, target_path);
            hits.push(HybridChannelHit {
                channel: EvidenceChannel::GraphPrecise,
                document: HybridDocumentRef {
                    repository_id: repository.repository_id.clone(),
                    path: target_path.clone(),
                    line,
                    column: 1,
                },
                anchor: EvidenceAnchor::new(EvidenceAnchorKind::Symbol, line, 1, line, 1)
                    .with_detail(excerpt.clone()),
                raw_score: hybrid_graph_anchor_kind_score(anchor.kind)
                    * projected_graph_relation_score(relation)
                    * if adjacent.direction_rank == 0 {
                        1.0
                    } else {
                        0.95
                    },
                excerpt: excerpt.into(),
                provenance_ids: vec![format!(
                    "graph_projection:{}:{}:{}:{}",
                    anchor.term, relation.relation_kind, target_path, line
                )],
            });
            emitted_neighbor = true;
            emitted_neighbors = emitted_neighbors.saturating_add(1);
            if emitted_neighbors >= HYBRID_GRAPH_MAX_NEIGHBORS_PER_ANCHOR {
                break;
            }
        }
    }

    if !emitted_neighbor {
        return None;
    }

    hits.sort_by(|left, right| {
        right
            .raw_score
            .total_cmp(&left.raw_score)
            .then(left.document.cmp(&right.document))
            .then(left.provenance_ids.cmp(&right.provenance_ids))
            .then(left.excerpt.cmp(&right.excerpt))
    });
    hits.truncate(limit);
    Some(hits)
}

fn expand_projected_graph_emittable_paths(
    repository: &super::RepositoryCandidateUniverse,
    projected: &ProjectedGraphContext,
    seed_paths: &BTreeSet<String>,
    anchors: &[ProjectedGraphAnchor],
) -> BTreeSet<String> {
    let mut expanded = seed_paths.clone();
    let candidate_paths = repository
        .candidates
        .iter()
        .map(|candidate| candidate.relative_path.as_str())
        .collect::<BTreeSet<_>>();

    for anchor in anchors.iter().take(HYBRID_GRAPH_MAX_ANCHORS) {
        let Some(adjacency) = projected.adjacency_by_path.get(&anchor.path) else {
            continue;
        };
        for adjacent in adjacency {
            if candidate_paths.contains(adjacent.target_path.as_str()) {
                expanded.insert(adjacent.target_path.clone());
            }
        }
    }

    expanded
}

fn select_projected_graph_anchors(
    projected: &ProjectedGraphContext,
    allowed_paths: &BTreeSet<String>,
    exact_terms: &[String],
    non_exact_seed_paths: &[String],
) -> Vec<ProjectedGraphAnchor> {
    let mut anchors = allowed_paths
        .iter()
        .filter_map(|path| {
            let surface_terms = projected.surface_terms_by_path.get(path)?;
            let exact_term = exact_terms
                .iter()
                .find(|term| {
                    surface_terms
                        .exact_terms
                        .iter()
                        .any(|candidate| candidate == *term)
                })
                .cloned();
            let (kind, term) = if let Some(term) = exact_term {
                (HybridGraphAnchorKind::SymbolNameExact, term)
            } else if hybrid_path_has_exact_stem_match(path, exact_terms) {
                let term = Path::new(path)
                    .file_stem()
                    .and_then(|stem| stem.to_str())
                    .unwrap_or_default()
                    .trim()
                    .to_ascii_lowercase();
                (HybridGraphAnchorKind::FileStemExact, term)
            } else {
                return None;
            };
            let (line, excerpt) = projected_anchor_excerpt_for_path(projected, path);
            Some(ProjectedGraphAnchor {
                path: path.clone(),
                line,
                excerpt,
                kind,
                term,
            })
        })
        .collect::<Vec<_>>();

    anchors.sort_by(|left, right| {
        hybrid_graph_anchor_order(
            &HybridGraphAnchor {
                symbol_id: left.path.clone(),
                symbol_name: left.excerpt.clone(),
                symbol_path: left.path.clone(),
                symbol_line: left.line,
                kind: left.kind,
                term: left.term.clone(),
            },
            &HybridGraphAnchor {
                symbol_id: right.path.clone(),
                symbol_name: right.excerpt.clone(),
                symbol_path: right.path.clone(),
                symbol_line: right.line,
                kind: right.kind,
                term: right.term.clone(),
            },
        )
    });
    anchors.truncate(HYBRID_GRAPH_MAX_ANCHORS);
    if !anchors.is_empty() {
        return anchors;
    }

    let mut fallback = non_exact_seed_paths
        .iter()
        .filter(|path| allowed_paths.contains(*path))
        .map(|path| {
            let (line, excerpt) = projected_anchor_excerpt_for_path(projected, path);
            ProjectedGraphAnchor {
                path: path.clone(),
                line,
                excerpt,
                kind: HybridGraphAnchorKind::CanonicalFileSymbol,
                term: Path::new(path)
                    .file_stem()
                    .and_then(|stem| stem.to_str())
                    .unwrap_or_default()
                    .trim()
                    .to_ascii_lowercase(),
            }
        })
        .collect::<Vec<_>>();
    fallback.sort_by(|left, right| left.path.cmp(&right.path).then(left.line.cmp(&right.line)));
    fallback.dedup_by(|left, right| left.path == right.path);
    fallback.truncate(HYBRID_GRAPH_MAX_ANCHORS);
    fallback
}

fn projected_anchor_excerpt_for_path(
    projected: &ProjectedGraphContext,
    path: &str,
) -> (usize, String) {
    if let Some(anchor) = projected
        .anchors_by_path
        .get(path)
        .and_then(|anchors| anchors.first())
    {
        return (anchor.line.max(1), anchor.excerpt.clone());
    }

    let fallback = Path::new(path)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or(path)
        .to_owned();
    (1, fallback)
}

fn projected_graph_relation_score(relation: &PathRelationProjection) -> f32 {
    let evidence = match relation.evidence_source.as_str() {
        "scip" => 1.0,
        "ast" => 0.88,
        _ => 0.74,
    };
    evidence
        * match relation.relation_kind.as_str() {
            "symbol_implementation" => 1.0,
            "symbol_reference" | "symbol_definition" | "symbol_type_definition" => 0.94,
            "test_subject" | "entrypoint_workflow" | "entrypoint_config" => 0.9,
            "entrypoint_package" | "entrypoint_workspace" | "companion_surface" => 0.84,
            _ => 0.8,
        }
}

fn language_supports_relation_evidence(language: SymbolLanguage) -> bool {
    matches!(language, SymbolLanguage::Php | SymbolLanguage::Blade)
}

fn select_hybrid_graph_anchors(
    symbols: &[SymbolDefinition],
    symbols_by_relative_path: &BTreeMap<String, Vec<usize>>,
    allowed_paths: &BTreeSet<String>,
    exact_terms: &[String],
    non_exact_seed_paths: &[String],
) -> Vec<HybridGraphAnchor> {
    let mut by_symbol = BTreeMap::<String, HybridGraphAnchor>::new();

    for symbol in allowed_paths.iter().flat_map(|relative_path| {
        symbols_by_relative_path
            .get(relative_path)
            .into_iter()
            .flatten()
            .map(|index| &symbols[*index])
    }) {
        let normalized_name = symbol.name.trim().to_ascii_lowercase();
        if normalized_name.is_empty() {
            continue;
        }
        let file_stem = symbol
            .path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .map(|stem| stem.trim().to_ascii_lowercase())
            .unwrap_or_default();
        let matched_term = exact_terms
            .iter()
            .find(|term| **term == normalized_name)
            .cloned()
            .map(|term| (HybridGraphAnchorKind::SymbolNameExact, term))
            .or_else(|| {
                exact_terms
                    .iter()
                    .find(|term| **term == file_stem)
                    .cloned()
                    .map(|term| (HybridGraphAnchorKind::FileStemExact, term))
            });
        let Some((kind, term)) = matched_term else {
            continue;
        };

        let anchor = HybridGraphAnchor {
            symbol_id: symbol.stable_id.clone(),
            symbol_name: symbol.name.clone(),
            symbol_path: symbol.path.to_string_lossy().into_owned(),
            symbol_line: symbol.line,
            kind,
            term,
        };
        let replace = by_symbol
            .get(&symbol.stable_id)
            .is_none_or(|existing| hybrid_graph_anchor_order(&anchor, existing).is_lt());
        if replace {
            by_symbol.insert(symbol.stable_id.clone(), anchor);
        }
    }

    let mut anchors = by_symbol.into_values().collect::<Vec<_>>();
    anchors.sort_by(hybrid_graph_anchor_order);
    anchors.truncate(HYBRID_GRAPH_MAX_ANCHORS);
    if !anchors.is_empty() {
        return anchors;
    }

    let mut fallback_anchors = Vec::new();
    for relative_path in non_exact_seed_paths
        .iter()
        .filter(|relative_path| allowed_paths.contains(*relative_path))
        .take(HYBRID_GRAPH_MAX_ANCHORS)
    {
        fallback_anchors.extend(select_canonical_file_symbol_anchors(
            symbols,
            symbols_by_relative_path,
            relative_path,
        ));
        if fallback_anchors.len() >= HYBRID_GRAPH_MAX_ANCHORS {
            break;
        }
    }

    fallback_anchors.sort_by(hybrid_graph_anchor_order);
    fallback_anchors.dedup_by(|left, right| left.symbol_id == right.symbol_id);
    fallback_anchors.truncate(HYBRID_GRAPH_MAX_ANCHORS);
    fallback_anchors
}

fn select_canonical_file_symbol_anchors(
    symbols: &[SymbolDefinition],
    symbols_by_relative_path: &BTreeMap<String, Vec<usize>>,
    relative_path: &str,
) -> Vec<HybridGraphAnchor> {
    let Some(symbol_indices) = symbols_by_relative_path.get(relative_path) else {
        return Vec::new();
    };
    let file_stem = Path::new(relative_path)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .map(|stem| stem.trim().to_ascii_lowercase())
        .unwrap_or_default();
    if file_stem.is_empty() {
        return Vec::new();
    }

    let anchors = symbol_indices
        .iter()
        .filter_map(|index| {
            let symbol = symbols.get(*index)?;
            (symbol.name.trim().to_ascii_lowercase() == file_stem).then(|| HybridGraphAnchor {
                symbol_id: symbol.stable_id.clone(),
                symbol_name: symbol.name.clone(),
                symbol_path: symbol.path.to_string_lossy().into_owned(),
                symbol_line: symbol.line,
                kind: HybridGraphAnchorKind::CanonicalFileSymbol,
                term: file_stem.clone(),
            })
        })
        .collect::<Vec<_>>();
    if !anchors.is_empty() {
        return anchors;
    }

    if symbol_indices.len() != 1 {
        return Vec::new();
    }
    let Some(symbol) = symbols.get(symbol_indices[0]) else {
        return Vec::new();
    };
    vec![HybridGraphAnchor {
        symbol_id: symbol.stable_id.clone(),
        symbol_name: symbol.name.clone(),
        symbol_path: symbol.path.to_string_lossy().into_owned(),
        symbol_line: symbol.line,
        kind: HybridGraphAnchorKind::CanonicalFileSymbol,
        term: file_stem,
    }]
}

fn hybrid_graph_anchor_order(
    left: &HybridGraphAnchor,
    right: &HybridGraphAnchor,
) -> std::cmp::Ordering {
    hybrid_graph_anchor_kind_rank(left.kind)
        .cmp(&hybrid_graph_anchor_kind_rank(right.kind))
        .then(left.symbol_name.cmp(&right.symbol_name))
        .then(left.symbol_path.cmp(&right.symbol_path))
        .then(left.symbol_line.cmp(&right.symbol_line))
        .then(left.term.cmp(&right.term))
        .then(left.symbol_id.cmp(&right.symbol_id))
}

fn hybrid_graph_anchor_kind_rank(kind: HybridGraphAnchorKind) -> u8 {
    match kind {
        HybridGraphAnchorKind::SymbolNameExact => 0,
        HybridGraphAnchorKind::FileStemExact => 1,
        HybridGraphAnchorKind::CanonicalFileSymbol => 2,
    }
}

#[allow(clippy::too_many_arguments)]
fn build_hybrid_graph_channel_hits(
    repository_id: &str,
    root: &Path,
    graph: &SymbolGraph,
    anchors: &[HybridGraphAnchor],
    candidate_files: &[(String, PathBuf)],
    symbols: &[SymbolDefinition],
    symbol_index: &HybridGraphSymbolIndex,
    limit: usize,
    allowed_paths: Option<&BTreeSet<String>>,
) -> Vec<HybridChannelHit> {
    let mut hits = Vec::new();
    let emittable_paths =
        allowed_paths.map(|paths| expand_graph_emittable_paths(root, graph, anchors, paths));

    for anchor in anchors.iter().take(HYBRID_GRAPH_MAX_ANCHORS) {
        let anchor_relative_path =
            normalize_repository_relative_path(root, Path::new(&anchor.symbol_path));
        hits.push(HybridChannelHit {
            channel: EvidenceChannel::GraphPrecise,
            document: HybridDocumentRef {
                repository_id: repository_id.to_owned(),
                path: anchor_relative_path.clone(),
                line: anchor.symbol_line,
                column: 1,
            },
            anchor: EvidenceAnchor::new(
                EvidenceAnchorKind::Symbol,
                anchor.symbol_line,
                1,
                anchor.symbol_line,
                1,
            )
            .with_detail(anchor.symbol_name.clone()),
            raw_score: hybrid_graph_anchor_kind_score(anchor.kind),
            excerpt: anchor.symbol_name.as_str().into(),
            provenance_ids: vec![format!(
                "graph:{}:anchor:{}:{}",
                anchor.term, anchor_relative_path, anchor.symbol_line
            )],
        });

        let mut adjacency = graph
            .incoming_adjacency(&anchor.symbol_id)
            .into_iter()
            .map(|adjacent| (0_u8, adjacent))
            .chain(
                graph
                    .outgoing_adjacency(&anchor.symbol_id)
                    .into_iter()
                    .map(|adjacent| (1_u8, adjacent)),
            )
            .collect::<Vec<_>>();
        adjacency.sort_by(|(left_direction, left), (right_direction, right)| {
            hybrid_graph_neighbor_order((*left_direction, left), (*right_direction, right))
        });
        adjacency.truncate(HYBRID_GRAPH_MAX_NEIGHBORS_PER_ANCHOR);

        for (direction_rank, adjacent) in adjacency {
            let adjacent_path = Path::new(&adjacent.symbol.path);
            let relative_path = normalize_repository_relative_path(root, adjacent_path);
            if emittable_paths
                .as_ref()
                .is_some_and(|paths| !paths.contains(&relative_path))
            {
                continue;
            }
            let raw_score = hybrid_graph_anchor_kind_score(anchor.kind)
                * hybrid_graph_relation_score(adjacent.relation)
                * if direction_rank == 0 { 1.0 } else { 0.95 };
            hits.push(HybridChannelHit {
                channel: EvidenceChannel::GraphPrecise,
                document: HybridDocumentRef {
                    repository_id: repository_id.to_owned(),
                    path: relative_path.clone(),
                    line: adjacent.symbol.line,
                    column: 1,
                },
                anchor: EvidenceAnchor::new(
                    EvidenceAnchorKind::Symbol,
                    adjacent.symbol.line,
                    1,
                    adjacent.symbol.line,
                    1,
                )
                .with_detail(adjacent.symbol.display_name.clone()),
                raw_score,
                excerpt: adjacent.symbol.display_name.as_str().into(),
                provenance_ids: vec![format!(
                    "graph:{}:{}:{}:{}",
                    anchor.term,
                    adjacent.relation.as_str(),
                    relative_path,
                    adjacent.symbol.line
                )],
            });
        }

        hits.extend(build_hybrid_graph_heuristic_implementation_hits(
            repository_id,
            root,
            anchor,
            candidate_files,
            symbols,
            symbol_index,
            allowed_paths,
        ));
    }

    hits.sort_by(|left, right| {
        right
            .raw_score
            .total_cmp(&left.raw_score)
            .then(left.document.cmp(&right.document))
            .then(left.provenance_ids.cmp(&right.provenance_ids))
            .then(left.excerpt.cmp(&right.excerpt))
    });
    hits.truncate(limit);
    hits
}

fn expand_graph_emittable_paths(
    root: &Path,
    graph: &SymbolGraph,
    anchors: &[HybridGraphAnchor],
    seed_paths: &BTreeSet<String>,
) -> BTreeSet<String> {
    let mut expanded = seed_paths.clone();

    for anchor in anchors.iter().take(HYBRID_GRAPH_MAX_ANCHORS) {
        for adjacent in graph
            .incoming_adjacency(&anchor.symbol_id)
            .into_iter()
            .chain(graph.outgoing_adjacency(&anchor.symbol_id))
        {
            let relative_path =
                normalize_repository_relative_path(root, Path::new(&adjacent.symbol.path));
            expanded.insert(relative_path);
        }
    }

    expanded
}

fn build_hybrid_graph_heuristic_implementation_hits(
    repository_id: &str,
    root: &Path,
    anchor: &HybridGraphAnchor,
    candidate_files: &[(String, PathBuf)],
    symbols: &[SymbolDefinition],
    symbol_index: &HybridGraphSymbolIndex,
    allowed_paths: Option<&BTreeSet<String>>,
) -> Vec<HybridChannelHit> {
    if anchor.kind != HybridGraphAnchorKind::SymbolNameExact {
        return Vec::new();
    }

    let Some(target_symbol_index) = symbol_index
        .symbol_index_by_stable_id
        .get(&anchor.symbol_id)
        .copied()
    else {
        return Vec::new();
    };
    let target_symbol = &symbols[target_symbol_index];
    let implementation_candidates = php_heuristic_implementation_candidates_for_target(
        target_symbol,
        candidate_files,
        symbols,
        &symbol_index.symbols_by_relative_path,
        None,
        None,
    );
    if implementation_candidates.is_empty() {
        return Vec::new();
    }

    implementation_candidates
        .into_iter()
        .filter_map(|(source_symbol_index, relation)| {
            let symbol = symbols.get(source_symbol_index)?;
            let relative_path = normalize_repository_relative_path(root, &symbol.path);
            if allowed_paths.is_some_and(|paths| !paths.contains(&relative_path)) {
                return None;
            }
            Some(HybridChannelHit {
                channel: EvidenceChannel::GraphPrecise,
                document: HybridDocumentRef {
                    repository_id: repository_id.to_owned(),
                    path: relative_path.clone(),
                    line: symbol.line,
                    column: 1,
                },
                anchor: EvidenceAnchor::new(
                    EvidenceAnchorKind::Symbol,
                    symbol.line,
                    1,
                    symbol.line,
                    1,
                )
                .with_detail(symbol.name.clone()),
                raw_score: hybrid_graph_anchor_kind_score(anchor.kind)
                    * hybrid_graph_relation_score(relation)
                    * 0.92,
                excerpt: symbol.name.as_str().into(),
                provenance_ids: vec![format!(
                    "graph:{}:heuristic:{}:{}:{}",
                    anchor.term,
                    relation.as_str(),
                    relative_path,
                    symbol.line
                )],
            })
        })
        .collect()
}

fn hybrid_graph_neighbor_order(
    left: (u8, &crate::graph::AdjacentSymbol),
    right: (u8, &crate::graph::AdjacentSymbol),
) -> std::cmp::Ordering {
    hybrid_graph_relation_rank(right.1.relation)
        .cmp(&hybrid_graph_relation_rank(left.1.relation))
        .then(left.0.cmp(&right.0))
        .then(left.1.symbol.path.cmp(&right.1.symbol.path))
        .then(left.1.symbol.line.cmp(&right.1.symbol.line))
        .then(left.1.symbol.display_name.cmp(&right.1.symbol.display_name))
}

fn hybrid_graph_anchor_kind_score(kind: HybridGraphAnchorKind) -> f32 {
    match kind {
        HybridGraphAnchorKind::SymbolNameExact => 1.0,
        HybridGraphAnchorKind::FileStemExact => 0.82,
        HybridGraphAnchorKind::CanonicalFileSymbol => 0.76,
    }
}

fn hybrid_graph_relation_score(relation: RelationKind) -> f32 {
    match HeuristicConfidence::from_relation(relation) {
        HeuristicConfidence::High => 1.0,
        HeuristicConfidence::Medium => 0.72,
        HeuristicConfidence::Low => 0.48,
    }
}

fn hybrid_graph_relation_rank(relation: RelationKind) -> u8 {
    match HeuristicConfidence::from_relation(relation) {
        HeuristicConfidence::High => 3,
        HeuristicConfidence::Medium => 2,
        HeuristicConfidence::Low => 1,
    }
}

fn build_hybrid_graph_symbol_index(
    candidate_files: &[(String, PathBuf)],
    symbols: &[SymbolDefinition],
) -> HybridGraphSymbolIndex {
    let relative_path_by_absolute_path = candidate_files
        .iter()
        .map(|(relative_path, absolute_path)| (absolute_path.clone(), relative_path.clone()))
        .collect::<BTreeMap<_, _>>();
    let mut index = HybridGraphSymbolIndex::default();

    for (symbol_index, symbol) in symbols.iter().enumerate() {
        if let Some(relative_path) = relative_path_by_absolute_path.get(&symbol.path) {
            index
                .symbols_by_relative_path
                .entry(relative_path.clone())
                .or_default()
                .push(symbol_index);
        }
        index
            .symbol_index_by_stable_id
            .insert(symbol.stable_id.clone(), symbol_index);
    }

    index
}

fn select_hybrid_graph_candidate_paths(
    repository: &super::RepositoryCandidateUniverse,
    lexical_matches: &[TextMatch],
    exact_terms: &[String],
    graph_candidate_limit: usize,
) -> BTreeSet<String> {
    let repository_id = repository.repository_id.as_str();
    let repository_root = repository.root.as_path();
    let mut candidates_by_relative_path = BTreeMap::new();
    let mut relation_candidate_count = 0usize;
    let mut exact_stem_relation_candidate_count = 0usize;

    for matched in lexical_matches {
        if matched.repository_id != repository_id {
            continue;
        }

        let absolute_path = repository_root.join(&matched.path);
        let Some(language) = SymbolLanguage::from_path(&absolute_path) else {
            continue;
        };
        if !absolute_path.exists() {
            continue;
        }

        if candidates_by_relative_path
            .insert(matched.path.clone(), absolute_path)
            .is_none()
            && language_supports_relation_evidence(language)
        {
            relation_candidate_count += 1;
            if hybrid_path_has_exact_stem_match(&matched.path, exact_terms) {
                exact_stem_relation_candidate_count += 1;
            }
        }
    }

    if exact_stem_relation_candidate_count == 0 || relation_candidate_count < 2 {
        for candidate in &repository.candidates {
            let relative_path = &candidate.relative_path;
            let absolute_path = &candidate.absolute_path;
            let Some(language) = SymbolLanguage::from_path(absolute_path) else {
                continue;
            };
            if !hybrid_path_has_exact_stem_match(relative_path, exact_terms) {
                continue;
            }

            if candidates_by_relative_path
                .insert(relative_path.clone(), absolute_path.clone())
                .is_none()
                && language_supports_relation_evidence(language)
            {
                relation_candidate_count += 1;
                exact_stem_relation_candidate_count += 1;
            }
            if candidates_by_relative_path.len() >= graph_candidate_limit
                || (exact_stem_relation_candidate_count > 0 && relation_candidate_count >= 2)
            {
                break;
            }
        }
    }

    candidates_by_relative_path.into_keys().collect()
}

fn select_non_exact_graph_seed_paths(
    repository: &super::RepositoryCandidateUniverse,
    lexical_matches: &[TextMatch],
    allowed_paths: &BTreeSet<String>,
) -> Vec<String> {
    let repository_root = repository.root.as_path();
    let mut seed_paths = Vec::new();
    let mut seen = BTreeSet::new();

    for matched in lexical_matches {
        if matched.repository_id != repository.repository_id {
            continue;
        }
        if !allowed_paths.contains(&matched.path) || !seen.insert(matched.path.clone()) {
            continue;
        }

        let absolute_path = repository_root.join(&matched.path);
        let Some(language) = SymbolLanguage::from_path(&absolute_path) else {
            continue;
        };
        if !language_supports_relation_evidence(language) {
            continue;
        }

        seed_paths.push(matched.path.clone());
        if seed_paths.len() >= HYBRID_GRAPH_MAX_ANCHORS {
            break;
        }
    }

    seed_paths
}

fn hybrid_graph_artifact(
    searcher: &TextSearcher,
    repository: &super::RepositoryCandidateUniverse,
) -> Option<Arc<HybridGraphArtifact>> {
    let (cache_key, candidate_files) = hybrid_graph_artifact_cache_material(repository)?;
    let cache = match searcher.hybrid_graph_artifact_cache.read() {
        Ok(cache) => cache,
        Err(poisoned) => poisoned.into_inner(),
    };
    if let Some(cached) = cache.get(&cache_key).cloned() {
        return Some(cached);
    }
    drop(cache);

    let extracted = extract_graph_candidate_data(searcher, &candidate_files);
    if extracted.symbols.is_empty() {
        return None;
    }
    let symbol_index = build_hybrid_graph_symbol_index(&candidate_files, &extracted.symbols);

    let mut graph = SymbolGraph::default();
    register_symbol_definitions(&mut graph, &repository.repository_id, &extracted.symbols);
    register_search_php_declaration_relations(
        &mut graph,
        &extracted.php_declaration_relations_by_relative_path,
        &extracted.symbols,
        &symbol_index.symbols_by_relative_path,
    );
    register_search_php_target_evidence_relations(
        &mut graph,
        &extracted.symbols,
        &symbol_index,
        &extracted.php_evidence_by_relative_path,
    );
    register_search_blade_relation_evidence(
        &mut graph,
        &extracted.symbols,
        &symbol_index.symbols_by_relative_path,
        &extracted.blade_evidence_by_relative_path,
    );

    let artifact = Arc::new(HybridGraphArtifact {
        graph: Arc::new(graph),
        candidate_files,
        symbols: extracted.symbols,
        symbol_index,
    });
    let mut cache = match searcher.hybrid_graph_artifact_cache.write() {
        Ok(cache) => cache,
        Err(poisoned) => poisoned.into_inner(),
    };
    cache.retain(|existing_key, _| {
        if existing_key.repository_id != cache_key.repository_id {
            return true;
        }
        match (&existing_key.snapshot_id, &cache_key.snapshot_id) {
            (Some(existing_snapshot), Some(current_snapshot)) => {
                existing_snapshot == current_snapshot
            }
            (None, None) => existing_key.candidate_signature == cache_key.candidate_signature,
            _ => false,
        }
    });
    cache.insert(cache_key, artifact.clone());
    Some(artifact)
}

fn hybrid_graph_artifact_cache_material(
    repository: &super::RepositoryCandidateUniverse,
) -> Option<(HybridGraphArtifactCacheKey, Vec<(String, PathBuf)>)> {
    let candidate_files = repository
        .candidates
        .iter()
        .filter_map(|candidate| {
            let language = SymbolLanguage::from_path(&candidate.absolute_path)?;
            if !language_supports_relation_evidence(language) {
                return None;
            }
            Some((
                candidate.relative_path.clone(),
                candidate.absolute_path.clone(),
            ))
        })
        .collect::<Vec<_>>();
    if candidate_files.is_empty() {
        return None;
    }

    let candidate_signature =
        hybrid_graph_candidate_signature(repository.snapshot_id.as_deref(), &candidate_files)?;
    Some((
        HybridGraphArtifactCacheKey {
            repository_id: repository.repository_id.clone(),
            snapshot_id: repository.snapshot_id.clone(),
            candidate_signature,
            artifact_version: HYBRID_GRAPH_ARTIFACT_VERSION,
        },
        candidate_files,
    ))
}

fn hybrid_graph_candidate_signature(
    snapshot_id: Option<&str>,
    candidate_files: &[(String, PathBuf)],
) -> Option<String> {
    let mut hasher = SignatureHasher::new();
    hasher.update(&HYBRID_GRAPH_ARTIFACT_VERSION.to_le_bytes());
    if let Some(snapshot_id) = snapshot_id {
        hasher.update(snapshot_id.as_bytes());
        hasher.update(&[0xff]);
    }
    for (relative_path, absolute_path) in candidate_files {
        hasher.update(relative_path.as_bytes());
        hasher.update(&[0x00]);
        if snapshot_id.is_none() {
            let metadata = hybrid_graph_file_analysis_cache_key(relative_path, absolute_path)?;
            hasher.update(relative_path.as_bytes());
            hasher.update(&[0x01]);
            hasher.update(&metadata.modified_unix_nanos.to_le_bytes());
            hasher.update(&metadata.size_bytes.to_le_bytes());
        }
        hasher.update(&[0xfe]);
    }
    Some(hasher.finalize().to_hex().to_string())
}

fn extract_graph_candidate_data(
    searcher: &TextSearcher,
    candidate_files: &[(String, PathBuf)],
) -> HybridGraphCandidateExtraction {
    let mut extraction = HybridGraphCandidateExtraction::default();

    for (relative_path, absolute_path) in candidate_files {
        let Some(file_analysis) =
            hybrid_graph_file_analysis(searcher, relative_path, absolute_path)
        else {
            continue;
        };
        extraction
            .symbols
            .extend(file_analysis.symbols.iter().cloned());
        if let Some(relations) = file_analysis.php_declaration_relations.as_ref() {
            extraction
                .php_declaration_relations_by_relative_path
                .insert(relative_path.clone(), relations.clone());
        }
        if let Some(evidence) = file_analysis.php_evidence.as_ref() {
            extraction
                .php_evidence_by_relative_path
                .insert(relative_path.clone(), evidence.clone());
        }
        if let Some(evidence) = file_analysis.blade_evidence.as_ref() {
            extraction
                .blade_evidence_by_relative_path
                .insert(relative_path.clone(), evidence.clone());
        }
    }

    extraction
        .symbols
        .sort_by(symbol_definition_order_in_graph_search);
    extraction
}

fn hybrid_graph_file_analysis(
    searcher: &TextSearcher,
    relative_path: &str,
    absolute_path: &Path,
) -> Option<std::sync::Arc<HybridGraphFileAnalysis>> {
    let cache_key = hybrid_graph_file_analysis_cache_key(relative_path, absolute_path);
    if let Some(key) = cache_key.as_ref()
        && let Some(cached) = searcher
            .hybrid_graph_file_analysis_cache
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(key)
            .cloned()
    {
        return Some(cached);
    }

    let analysis = std::sync::Arc::new(build_hybrid_graph_file_analysis(
        relative_path,
        absolute_path,
    )?);
    if let Some(key) = cache_key {
        let mut cache = searcher
            .hybrid_graph_file_analysis_cache
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        cache.retain(|existing_key, _| existing_key.path != key.path || *existing_key == key);
        cache.insert(key, analysis.clone());
    }
    Some(analysis)
}

fn hybrid_graph_file_analysis_cache_key(
    relative_path: &str,
    absolute_path: &Path,
) -> Option<HybridGraphFileAnalysisCacheKey> {
    let metadata = fs::metadata(absolute_path).ok()?;
    let modified_unix_nanos = metadata
        .modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()?
        .as_nanos();
    let mut identity_hasher = SignatureHasher::new();
    identity_hasher.update(absolute_path.to_string_lossy().as_bytes());
    identity_hasher.update(&[0]);
    identity_hasher.update(relative_path.as_bytes());
    let cache_identity_path = PathBuf::from(format!(
        "{}#frigg-identity-{}",
        absolute_path.display(),
        identity_hasher.finalize().to_hex()
    ));
    Some(HybridGraphFileAnalysisCacheKey {
        path: cache_identity_path,
        modified_unix_nanos,
        size_bytes: metadata.len(),
    })
}

fn build_hybrid_graph_file_analysis(
    relative_path: &str,
    absolute_path: &Path,
) -> Option<HybridGraphFileAnalysis> {
    match SymbolLanguage::from_path(absolute_path) {
        Some(SymbolLanguage::Php) => {
            let source = fs::read_to_string(absolute_path).ok()?;
            let mut analysis =
                extract_php_graph_analysis_from_source(absolute_path, &source).ok()?;
            crate::indexer::assign_symbol_identity_path(
                &mut analysis.symbols,
                Path::new(relative_path),
            );
            analysis.source_evidence =
                extract_php_source_evidence_from_source(absolute_path, &source, &analysis.symbols)
                    .ok()?;
            Some(HybridGraphFileAnalysis {
                symbols: analysis.symbols,
                php_declaration_relations: Some(analysis.declaration_relations),
                php_evidence: Some(analysis.source_evidence),
                blade_evidence: None,
            })
        }
        Some(SymbolLanguage::Blade) => {
            let source = fs::read_to_string(absolute_path).ok()?;
            let symbols = extract_symbols_from_source_with_identity_path(
                SymbolLanguage::Blade,
                absolute_path,
                Path::new(relative_path),
                &source,
            )
            .ok()?;
            let blade_evidence = extract_blade_source_evidence_from_source(&source, &symbols);
            Some(HybridGraphFileAnalysis {
                symbols,
                php_declaration_relations: None,
                php_evidence: None,
                blade_evidence: Some(blade_evidence),
            })
        }
        Some(language) => fs::read_to_string(absolute_path)
            .ok()
            .and_then(|source| {
                extract_symbols_from_source_with_identity_path(
                    language,
                    absolute_path,
                    Path::new(relative_path),
                    &source,
                )
                .ok()
            })
            .map(|symbols| HybridGraphFileAnalysis {
                symbols,
                php_declaration_relations: None,
                php_evidence: None,
                blade_evidence: None,
            }),
        None => None,
    }
}

fn symbol_definition_order_in_graph_search(
    left: &SymbolDefinition,
    right: &SymbolDefinition,
) -> std::cmp::Ordering {
    left.path
        .cmp(&right.path)
        .then(left.span.start_byte.cmp(&right.span.start_byte))
        .then(left.span.end_byte.cmp(&right.span.end_byte))
        .then(left.kind.cmp(&right.kind))
        .then(left.name.cmp(&right.name))
        .then(left.stable_id.cmp(&right.stable_id))
}

fn clone_file_symbols(
    relative_path: &str,
    symbols: &[SymbolDefinition],
    symbols_by_relative_path: &BTreeMap<String, Vec<usize>>,
) -> Vec<SymbolDefinition> {
    symbols_by_relative_path
        .get(relative_path)
        .into_iter()
        .flatten()
        .map(|index| symbols[*index].clone())
        .collect()
}

fn register_search_php_declaration_relations(
    graph: &mut SymbolGraph,
    php_declaration_relations_by_relative_path: &BTreeMap<String, Vec<PhpDeclarationRelation>>,
    symbols: &[SymbolDefinition],
    symbols_by_relative_path: &BTreeMap<String, Vec<usize>>,
) {
    let symbol_indices_by_name = php_symbol_indices_by_name(symbols);
    let symbol_indices_by_lower_name = php_symbol_indices_by_lower_name(symbols);
    for (relative_path, relations) in php_declaration_relations_by_relative_path {
        let edges = php_declaration_relation_edges_for_relations(
            relative_path,
            symbols,
            symbols_by_relative_path,
            Some(&symbol_indices_by_name),
            Some(&symbol_indices_by_lower_name),
            relations,
        );
        if edges.is_empty() {
            continue;
        }

        for (source_symbol_index, target_symbol_index, relation) in edges {
            let source_symbol = &symbols[source_symbol_index];
            let target_symbol = &symbols[target_symbol_index];
            if source_symbol.stable_id == target_symbol.stable_id {
                continue;
            }
            let _ =
                graph.add_relation(&source_symbol.stable_id, &target_symbol.stable_id, relation);
        }
    }
}

fn register_search_php_target_evidence_relations(
    graph: &mut SymbolGraph,
    symbols: &[SymbolDefinition],
    symbol_index: &HybridGraphSymbolIndex,
    php_evidence_by_relative_path: &BTreeMap<String, PhpSourceEvidence>,
) {
    let mut canonical_symbol_name_by_stable_id = BTreeMap::new();

    for evidence in php_evidence_by_relative_path.values() {
        canonical_symbol_name_by_stable_id.extend(evidence.canonical_names_by_stable_id.clone());
    }

    let mut symbol_indices_by_canonical_name = BTreeMap::<String, Vec<usize>>::new();
    let mut symbol_indices_by_lower_canonical_name = BTreeMap::<String, Vec<usize>>::new();
    for (stable_id, canonical_name) in &canonical_symbol_name_by_stable_id {
        let Some(symbol_index) = symbol_index
            .symbol_index_by_stable_id
            .get(stable_id)
            .copied()
        else {
            continue;
        };
        symbol_indices_by_canonical_name
            .entry(canonical_name.clone())
            .or_default()
            .push(symbol_index);
        symbol_indices_by_lower_canonical_name
            .entry(canonical_name.to_ascii_lowercase())
            .or_default()
            .push(symbol_index);
    }

    for evidence in php_evidence_by_relative_path.values() {
        for (source_symbol_index, target_symbol_index, relation) in
            resolve_php_target_evidence_edges(
                symbols,
                &symbol_index.symbol_index_by_stable_id,
                &symbol_indices_by_canonical_name,
                &symbol_indices_by_lower_canonical_name,
                evidence,
            )
        {
            let source_symbol = &symbols[source_symbol_index];
            let target_symbol = &symbols[target_symbol_index];
            if source_symbol.stable_id == target_symbol.stable_id {
                continue;
            }
            let _ =
                graph.add_relation(&source_symbol.stable_id, &target_symbol.stable_id, relation);
        }
    }
}

fn register_search_blade_relation_evidence(
    graph: &mut SymbolGraph,
    symbols: &[SymbolDefinition],
    symbols_by_relative_path: &BTreeMap<String, Vec<usize>>,
    blade_evidence_by_relative_path: &BTreeMap<String, BladeSourceEvidence>,
) {
    let mut symbol_index_by_stable_id = BTreeMap::<String, usize>::new();
    let mut symbol_indices_by_name = BTreeMap::<String, Vec<usize>>::new();
    let mut symbol_indices_by_lower_name = BTreeMap::<String, Vec<usize>>::new();
    for (index, symbol) in symbols.iter().enumerate() {
        symbol_index_by_stable_id.insert(symbol.stable_id.clone(), index);
        symbol_indices_by_name
            .entry(symbol.name.clone())
            .or_default()
            .push(index);
        symbol_indices_by_lower_name
            .entry(symbol.name.to_ascii_lowercase())
            .or_default()
            .push(index);
    }

    for (relative_path, evidence) in blade_evidence_by_relative_path {
        if clone_file_symbols(relative_path, symbols, symbols_by_relative_path).is_empty() {
            continue;
        }
        for (source_symbol_index, target_symbol_index, relation) in
            resolve_blade_relation_evidence_edges(
                symbols,
                &symbol_index_by_stable_id,
                &symbol_indices_by_name,
                &symbol_indices_by_lower_name,
                evidence,
            )
        {
            let source_symbol = &symbols[source_symbol_index];
            let target_symbol = &symbols[target_symbol_index];
            if source_symbol.stable_id == target_symbol.stable_id {
                continue;
            }
            let _ =
                graph.add_relation(&source_symbol.stable_id, &target_symbol.stable_id, relation);
        }
    }
}

#[cfg(test)]
mod stable_identity_tests {
    use super::*;

    #[test]
    fn hybrid_file_cache_identity_includes_repository_relative_path() {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("system clock after epoch")
            .as_nanos();
        let temp = std::env::temp_dir().join(format!(
            "frigg-hybrid-cache-identity-{}-{nonce}",
            std::process::id()
        ));
        fs::create_dir_all(&temp).expect("create temporary graph cache fixture");
        let absolute_path = temp.join("shared.rs");
        fs::write(&absolute_path, "pub fn shared() {}\n").expect("write graph cache fixture");

        let root_key = hybrid_graph_file_analysis_cache_key("shared.rs", &absolute_path)
            .expect("root-relative cache key");
        let nested_key = hybrid_graph_file_analysis_cache_key("nested/shared.rs", &absolute_path)
            .expect("nested-relative cache key");

        assert_ne!(root_key.path, nested_key.path);
        assert_eq!(root_key.modified_unix_nanos, nested_key.modified_unix_nanos);
        assert_eq!(root_key.size_bytes, nested_key.size_bytes);

        fs::remove_dir_all(temp).expect("remove temporary graph cache fixture");
    }
}
