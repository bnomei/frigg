//! Graph channel expansion from lexical anchors and retrieval projections.
//!
//! Builds a bounded candidate pool by walking symbol definitions, PHP/Blade evidence edges, and
//! projected path relations, then emits graph-channel hits with deterministic ordering.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::hash::BuildHasher;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, TryLockError};
use std::time::{Duration, UNIX_EPOCH};

use rayon::prelude::*;
use rustc_hash::{FxBuildHasher, FxHashSet};

use crate::domain::{
    EvidenceAnchor, EvidenceAnchorKind, EvidenceChannel, FriggError, FriggResult, model::TextMatch,
};
use crate::graph::{AdjacentSymbol, HeuristicConfidence, RelationKind, SymbolGraph};
use crate::indexer::{
    SourceEvidence, StableSymbolId, StoredSourceFacts, SymbolDefinition, SymbolsByFullName,
    SymbolsByName, order_by_name, php_declaration_relation_edges_for_relations,
    register_symbol_definitions, resolve_php_target_evidence_edges,
};
use crate::languages::{
    BladeSourceEvidence, PhpSourceEvidence, SymbolLanguage, resolve_blade_relation_evidence_edges,
};
use crate::manifest_validation::{LiveFiles, list_of_request};
use crate::mcp::{ByteLruCache, search_work_should_stop, string_vec_map_bytes, symbol_vec_bytes};
use crate::workspace_file;
use blake3::Hasher as SignatureHasher;

use super::super::projection_service::{AdjacentRelation, adjacent_relations};
use super::ProjectedGraphContext;
use super::{
    HYBRID_GRAPH_CACHE_MAX_BYTES, HYBRID_GRAPH_CANDIDATE_POOL_MIN,
    HYBRID_GRAPH_CANDIDATE_POOL_MULTIPLIER, HYBRID_GRAPH_MAX_ANCHORS,
    HYBRID_GRAPH_MAX_NEIGHBORS_PER_ANCHOR, HybridChannelHit, HybridDocumentRef,
    SearchCandidateFile, SearchCandidateUniverse, TextSearcher, hybrid_path_has_exact_stem_match,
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

const HYBRID_GRAPH_BATCH_FILES: usize = 256;
const HYBRID_GRAPH_WAIT_POLL: Duration = Duration::from_millis(10);

/// Names the exact files a graph was built from. Repositories indexed on their own all have the
/// same id, so the root is part of the key.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct HybridGraphKey {
    repository_id: String,
    root: PathBuf,
    /// Hash of the path, modification time and size of every file.
    files: [u8; 32],
}

/// Symbols of the PHP and Blade files of one repository and the relations between them.
#[derive(Default)]
struct HybridGraph {
    graph: SymbolGraph,
    symbols: Vec<SymbolDefinition>,
    symbols_by_relative_path: BTreeMap<String, Vec<usize>>,
    /// [`hash_of_listed_files`] when it was built. `None` if a watcher reports changes, because
    /// requests do not list the files then. A question with a filter uses only some of them.
    listed_files: Option<u64>,
}

impl HybridGraph {
    fn estimated_heap_bytes(&self) -> usize {
        self.graph.estimated_heap_bytes()
            + symbol_vec_bytes(&self.symbols)
            + string_vec_map_bytes(&self.symbols_by_relative_path)
    }
}

/// Graphs shared by all requests of the process, for queries that stored relations cannot answer
/// because files changed since the last index run.
pub(in crate::searcher) struct HybridGraphStore {
    graphs: Mutex<ByteLruCache<HybridGraphKey, Arc<HybridGraph>>>,
    builds: Mutex<BTreeMap<PathBuf, Arc<HybridGraphBuilds>>>,
}

/// Admits one build at a time per repository, so that memory for builds does not grow with the
/// number of requests.
#[derive(Default)]
struct HybridGraphBuilds {
    running: Mutex<()>,
    waiting: AtomicUsize,
}

impl Default for HybridGraphStore {
    fn default() -> Self {
        Self {
            graphs: Mutex::new(ByteLruCache::new(HYBRID_GRAPH_CACHE_MAX_BYTES)),
            builds: Mutex::default(),
        }
    }
}

impl HybridGraphStore {
    pub(in crate::searcher) fn invalidate_repository(&self, repository_id: &str) {
        lock(&self.graphs).retain(|key, _| key.repository_id != repository_id);
    }

    /// Drops the graphs of a repository that were made when it had other PHP and Blade files than
    /// `live`. Without a watcher nobody else notices that they changed.
    pub(in crate::searcher) fn forget_outdated(&self, root: &Path, live: &LiveFiles) {
        // Most repositories have no graph, and to hash a long list takes milliseconds.
        if !lock(&self.graphs).keys().any(|key| key.root == root) {
            return;
        }
        let listed_files = hash_of_listed_files(live);
        lock(&self.graphs).retain(|key, graph| {
            key.root != root || graph.listed_files.is_none_or(|files| files == listed_files)
        });
    }

    #[cfg(test)]
    pub(in crate::searcher) fn len(&self) -> usize {
        lock(&self.graphs).keys().count()
    }

    /// Returns the graph of the repository's files as they are now, from the cache if possible.
    fn graph(
        &self,
        repository: &super::RepositoryCandidateUniverse,
    ) -> FriggResult<Arc<HybridGraph>> {
        let files = repository
            .candidates
            .iter()
            // PHP and Blade share this ending. Most repositories have no such file, and asking for the
            // language of each file takes milliseconds.
            .filter(|file| file.relative_path.ends_with(".php"))
            .filter(|file| {
                SymbolLanguage::from_path(&file.absolute_path)
                    .is_some_and(language_supports_relation_evidence)
            })
            .collect::<Vec<_>>();
        if files.is_empty() {
            return Ok(Arc::default());
        }
        let key = hybrid_graph_key(repository, &files);
        if let Some(graph) = lock(&self.graphs).get(&key) {
            return Ok(graph);
        }

        let builds = Arc::clone(lock(&self.builds).entry(key.root).or_default());
        let _running = builds.wait_for_turn()?;
        // Files may have changed during the wait, and the build that just ended may have made
        // exactly the graph this request needs.
        let key = hybrid_graph_key(repository, &files);
        if let Some(graph) = lock(&self.graphs).get(&key) {
            return Ok(graph);
        }
        let graph = Arc::new(build_hybrid_graph(repository, &files, &builds)?);
        let bytes = graph.estimated_heap_bytes();
        lock(&self.graphs).insert(key, Arc::clone(&graph), bytes);
        Ok(graph)
    }
}

impl HybridGraphBuilds {
    /// Waits until no other request builds a graph of this repository, or this request ends.
    fn wait_for_turn(&self) -> FriggResult<MutexGuard<'_, ()>> {
        self.waiting.fetch_add(1, Ordering::Relaxed);
        let turn = loop {
            match self.running.try_lock() {
                Ok(turn) => break Ok(turn),
                Err(TryLockError::Poisoned(poisoned)) => break Ok(poisoned.into_inner()),
                Err(TryLockError::WouldBlock) if search_work_should_stop() => {
                    break Err(hybrid_graph_cancelled());
                }
                Err(TryLockError::WouldBlock) => std::thread::sleep(HYBRID_GRAPH_WAIT_POLL),
            }
        };
        self.waiting.fetch_sub(1, Ordering::Relaxed);
        turn
    }

    /// Fails when the request that builds has ended and no other request waits for the result.
    fn ensure_wanted(&self) -> FriggResult<()> {
        if search_work_should_stop() && self.waiting.load(Ordering::Relaxed) == 0 {
            return Err(hybrid_graph_cancelled());
        }
        Ok(())
    }
}

fn hybrid_graph_cancelled() -> FriggError {
    FriggError::Internal("hybrid graph construction was cancelled".to_owned())
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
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

        let artifact = searcher
            .projection_store_service
            .hybrid_graphs
            .graph(repository)?;

        let anchors = select_hybrid_graph_anchors(
            &artifact.symbols,
            &artifact.symbols_by_relative_path,
            &allowed_paths,
            &exact_terms,
            &non_exact_seed_paths,
        );
        if anchors.is_empty() {
            continue;
        }
        let emittable_paths = expand_artifact_graph_emittable_paths(
            repository.root.as_path(),
            &artifact.graph,
            &anchors,
            &allowed_paths,
        );
        graph_hits.extend(build_hybrid_graph_channel_hits(
            &repository.repository_id,
            repository.root.as_path(),
            &artifact.graph,
            &anchors,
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
    seed_paths: &BTreeSet<String>,
) -> BTreeSet<String> {
    let mut expanded = seed_paths.clone();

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
        for adjacent in adjacency
            .into_iter()
            .map(|(_, adjacent)| adjacent)
            .chain(php_implementations_of_anchor(graph, anchor))
        {
            expanded.insert(normalize_repository_relative_path(
                root,
                Path::new(&adjacent.symbol.path),
            ));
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
    let adjacency = anchors
        .par_iter()
        .map(|anchor| adjacent_relations(&projected.relations, &anchor.path))
        .collect::<Vec<_>>();
    let adjacent_paths = adjacency
        .iter()
        .flatten()
        .map(|adjacent| adjacent.target_path)
        .collect::<FxHashSet<_>>();
    let emittable_paths = repository
        .candidates
        .iter()
        .map(|candidate| candidate.relative_path.as_str())
        .filter(|path| adjacent_paths.contains(path))
        .chain(allowed_paths.iter().map(String::as_str))
        .collect::<FxHashSet<_>>();

    let mut hits = Vec::new();
    let mut emitted_neighbor = false;
    for (anchor, adjacency) in anchors.iter().zip(&adjacency) {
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

        let mut emitted_neighbors = 0usize;
        for adjacent in adjacency {
            if !emittable_paths.contains(adjacent.target_path) {
                continue;
            }
            let target_path = adjacent.target_path;
            let (line, excerpt) = projected_anchor_excerpt_for_path(&projected, target_path);
            hits.push(HybridChannelHit {
                channel: EvidenceChannel::GraphPrecise,
                document: HybridDocumentRef {
                    repository_id: repository.repository_id.clone(),
                    path: target_path.to_owned(),
                    line,
                    column: 1,
                },
                anchor: EvidenceAnchor::new(EvidenceAnchorKind::Symbol, line, 1, line, 1)
                    .with_detail(excerpt.clone()),
                raw_score: hybrid_graph_anchor_kind_score(anchor.kind)
                    * projected_graph_relation_score(adjacent)
                    * if adjacent.target_is_source { 0.95 } else { 1.0 },
                excerpt: excerpt.into(),
                provenance_ids: vec![format!(
                    "graph_projection:{}:{}:{}:{}",
                    anchor.term, adjacent.kind, target_path, line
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

fn select_projected_graph_anchors(
    projected: &ProjectedGraphContext,
    allowed_paths: &BTreeSet<String>,
    exact_terms: &[String],
    non_exact_seed_paths: &[String],
) -> Vec<ProjectedGraphAnchor> {
    let mut anchors = projected
        .surface_terms
        .first_exact_terms(allowed_paths.iter().map(String::as_str), exact_terms)
        .filter_map(|(path, exact_term)| {
            let (kind, term) = if let Some(term) = exact_term {
                (HybridGraphAnchorKind::SymbolNameExact, term.clone())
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
                path: path.to_owned(),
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
        .and_then(|mut anchors| anchors.next())
    {
        return (anchor.line().max(1), anchor.excerpt().to_owned());
    }

    let fallback = Path::new(path)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or(path)
        .to_owned();
    (1, fallback)
}

fn projected_graph_relation_score(relation: &AdjacentRelation<'_>) -> f32 {
    let evidence = match relation.evidence_source {
        "scip" => 1.0,
        "ast" => 0.88,
        _ => 0.74,
    };
    evidence
        * match relation.kind {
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
    let mut by_symbol = BTreeMap::<StableSymbolId, HybridGraphAnchor>::new();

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
            symbol_id: symbol.stable_id.to_string(),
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
            by_symbol.insert(symbol.stable_id, anchor);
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
                symbol_id: symbol.stable_id.to_string(),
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
        symbol_id: symbol.stable_id.to_string(),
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

fn build_hybrid_graph_channel_hits(
    repository_id: &str,
    root: &Path,
    graph: &SymbolGraph,
    anchors: &[HybridGraphAnchor],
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
            graph,
            anchor,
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

/// Classes and interfaces that extend or implement an anchor which the query names. Only PHP
/// declarations add these relations.
fn php_implementations_of_anchor(
    graph: &SymbolGraph,
    anchor: &HybridGraphAnchor,
) -> Vec<AdjacentSymbol> {
    if anchor.kind != HybridGraphAnchorKind::SymbolNameExact {
        return Vec::new();
    }
    let mut implementations = graph.incoming_adjacency(&anchor.symbol_id);
    implementations.retain(|adjacent| {
        matches!(
            adjacent.relation,
            RelationKind::Extends | RelationKind::Implements
        )
    });
    implementations
}

fn build_hybrid_graph_heuristic_implementation_hits(
    repository_id: &str,
    root: &Path,
    graph: &SymbolGraph,
    anchor: &HybridGraphAnchor,
    allowed_paths: Option<&BTreeSet<String>>,
) -> Vec<HybridChannelHit> {
    php_implementations_of_anchor(graph, anchor)
        .into_iter()
        .filter_map(|AdjacentSymbol { symbol, relation }| {
            let relative_path = normalize_repository_relative_path(root, Path::new(&symbol.path));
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
                .with_detail(symbol.display_name.clone()),
                raw_score: hybrid_graph_anchor_kind_score(anchor.kind)
                    * hybrid_graph_relation_score(relation)
                    * 0.92,
                excerpt: symbol.display_name.as_str().into(),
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
    left: (u8, &AdjacentSymbol),
    right: (u8, &AdjacentSymbol),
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
        for candidate in repository.candidates.iter() {
            let relative_path = &candidate.relative_path;
            let absolute_path = &candidate.absolute_path;
            if !hybrid_path_has_exact_stem_match(relative_path, exact_terms) {
                continue;
            }
            let Some(language) = SymbolLanguage::from_path(absolute_path) else {
                continue;
            };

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

fn hybrid_graph_key(
    repository: &super::RepositoryCandidateUniverse,
    files: &[&Arc<SearchCandidateFile>],
) -> HybridGraphKey {
    let mut hasher = SignatureHasher::new();
    for file in files {
        hasher.update(file.relative_path.as_bytes());
        hasher.update(&[0]);
        // A file that disappeared has no symbols, so it only needs to differ from existing ones.
        if let Ok(metadata) = fs::metadata(&file.absolute_path) {
            let modified_unix_nanos = metadata
                .modified()
                .ok()
                .and_then(|modified| modified.duration_since(UNIX_EPOCH).ok())
                .map_or(0, |modified| modified.as_nanos());
            hasher.update(&modified_unix_nanos.to_le_bytes());
            hasher.update(&metadata.len().to_le_bytes());
        }
        hasher.update(&[0xff]);
    }
    HybridGraphKey {
        repository_id: repository.repository_id.clone(),
        root: repository.root.clone(),
        files: hasher.finalize().into(),
    }
}

/// Differs if a PHP or Blade file was added, removed, renamed or edited.
fn hash_of_listed_files(live: &LiveFiles) -> u64 {
    let files = live.entries.par_iter().enumerate().filter(|(_, file)| {
        let path = file.path.as_os_str().as_encoded_bytes();
        path.ends_with(b".php")
    });
    let hashes = files.map(|(place, file)| {
        // Windows has no states, and a state stays the same when a directory gets another name.
        let state = live.states.as_ref().map(|states| states[place]);
        let path = file.path.as_os_str();
        FxBuildHasher.hash_one((path, file.size_bytes, file.mtime_ns, state))
    });
    FxBuildHasher.hash_one(hashes.collect::<Vec<_>>())
}

fn build_hybrid_graph(
    repository: &super::RepositoryCandidateUniverse,
    files: &[&Arc<SearchCandidateFile>],
    builds: &HybridGraphBuilds,
) -> FriggResult<HybridGraph> {
    let stored_facts = StoredSourceFacts::load(
        &repository.root,
        &repository.storage_repository_id,
        |path| {
            SymbolLanguage::from_path(Path::new(path))
                .is_some_and(language_supports_relation_evidence)
        },
    );
    let mut symbols = Vec::new();
    let mut php_evidence_by_relative_path = BTreeMap::new();
    let mut blade_evidence_by_relative_path = BTreeMap::new();
    for files in files.chunks(HYBRID_GRAPH_BATCH_FILES) {
        builds.ensure_wanted()?;
        let batch = files
            .par_iter()
            .with_max_len(8)
            .map(|file| {
                let source =
                    workspace_file::read_to_string(&repository.root, &file.absolute_path).ok()?;
                let hash = blake3::hash(source.as_bytes());
                stored_facts.current(&file.absolute_path, &file.relative_path, &source, &hash)
            })
            .collect::<Vec<_>>();
        for (file, facts) in files.iter().zip(batch) {
            let Some(facts) = facts else {
                continue;
            };
            symbols.extend(facts.symbols);
            match facts.evidence {
                Some(SourceEvidence::Php(evidence)) => {
                    php_evidence_by_relative_path.insert(file.relative_path.clone(), evidence);
                }
                Some(SourceEvidence::Blade(evidence)) => {
                    blade_evidence_by_relative_path.insert(file.relative_path.clone(), evidence);
                }
                None => {}
            }
        }
    }
    drop(stored_facts);
    builds.ensure_wanted()?;
    symbols.sort_by(symbol_definition_order_in_graph_search);

    let mut symbols_by_relative_path = BTreeMap::<String, Vec<usize>>::new();
    let mut symbol_index_by_stable_id = BTreeMap::new();
    for (index, symbol) in symbols.iter().enumerate() {
        symbols_by_relative_path
            .entry(normalize_repository_relative_path(
                &repository.root,
                &symbol.path,
            ))
            .or_default()
            .push(index);
        symbol_index_by_stable_id.insert(symbol.stable_id, index);
    }

    let mut graph = SymbolGraph::default();
    register_symbol_definitions(&mut graph, &repository.repository_id, &symbols);
    register_search_php_declaration_relations(
        &mut graph,
        &php_evidence_by_relative_path,
        &symbols,
        &symbols_by_relative_path,
    );
    register_search_php_target_evidence_relations(
        &mut graph,
        &symbols,
        &symbol_index_by_stable_id,
        &php_evidence_by_relative_path,
    );
    register_search_blade_relation_evidence(
        &mut graph,
        &symbols,
        &symbol_index_by_stable_id,
        &blade_evidence_by_relative_path,
    );
    Ok(HybridGraph {
        graph,
        symbols,
        symbols_by_relative_path,
        listed_files: list_of_request(&repository.root).map(|live| hash_of_listed_files(&live)),
    })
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

fn register_search_php_declaration_relations(
    graph: &mut SymbolGraph,
    php_evidence_by_relative_path: &BTreeMap<String, PhpSourceEvidence>,
    symbols: &[SymbolDefinition],
    symbols_by_relative_path: &BTreeMap<String, Vec<usize>>,
) {
    let positions_by_name = order_by_name(symbols, 0..symbols.len());
    let symbols_by_name = SymbolsByName::new(symbols, &positions_by_name);
    for (relative_path, evidence) in php_evidence_by_relative_path {
        let edges = php_declaration_relation_edges_for_relations(
            relative_path,
            symbols,
            symbols_by_relative_path,
            symbols_by_name,
            &evidence.declaration_relations,
        );
        for (source_symbol_index, target_symbol_index, relation) in edges {
            let source_symbol = &symbols[source_symbol_index];
            let target_symbol = &symbols[target_symbol_index];
            if source_symbol.stable_id == target_symbol.stable_id {
                continue;
            }
            let [source, target] =
                [source_symbol, target_symbol].map(|it| it.stable_id.to_string());
            let _ = graph.add_relation(&source, &target, relation);
        }
    }
}

fn register_search_php_target_evidence_relations(
    graph: &mut SymbolGraph,
    symbols: &[SymbolDefinition],
    symbol_index_by_stable_id: &BTreeMap<StableSymbolId, usize>,
    php_evidence_by_relative_path: &BTreeMap<String, PhpSourceEvidence>,
) {
    let mut names = vec![None; symbols.len()];
    for evidence in php_evidence_by_relative_path.values() {
        for (stable_id, name) in &evidence.canonical_names_by_stable_id {
            if let Some(position) = symbol_index_by_stable_id.get(stable_id) {
                names[*position] = Some(name.as_str().into());
            }
        }
    }
    let named = (0..symbols.len()).filter(|position| names[*position].is_some());
    let positions_by_name = order_by_name(names.as_slice(), named);
    let symbols_by_full_name = SymbolsByFullName::new(&names, &positions_by_name);

    for evidence in php_evidence_by_relative_path.values() {
        for (source_symbol_index, target_symbol_index, relation) in
            resolve_php_target_evidence_edges(
                symbols,
                |id| symbol_index_by_stable_id.get(&id).copied(),
                symbols_by_full_name,
                evidence,
            )
        {
            let source_symbol = &symbols[source_symbol_index];
            let target_symbol = &symbols[target_symbol_index];
            if source_symbol.stable_id == target_symbol.stable_id {
                continue;
            }
            let [source, target] =
                [source_symbol, target_symbol].map(|it| it.stable_id.to_string());
            let _ = graph.add_relation(&source, &target, relation);
        }
    }
}

fn register_search_blade_relation_evidence(
    graph: &mut SymbolGraph,
    symbols: &[SymbolDefinition],
    symbol_index_by_stable_id: &BTreeMap<StableSymbolId, usize>,
    blade_evidence_by_relative_path: &BTreeMap<String, BladeSourceEvidence>,
) {
    let positions_by_name = order_by_name(symbols, 0..symbols.len());
    let symbols_by_name = SymbolsByName::new(symbols, &positions_by_name);

    for evidence in blade_evidence_by_relative_path.values() {
        for (source_symbol_index, target_symbol_index, relation) in
            resolve_blade_relation_evidence_edges(
                symbols,
                |id| symbol_index_by_stable_id.get(&id).copied(),
                symbols_by_name,
                evidence,
            )
        {
            let source_symbol = &symbols[source_symbol_index];
            let target_symbol = &symbols[target_symbol_index];
            if source_symbol.stable_id == target_symbol.stable_id {
                continue;
            }
            let [source, target] =
                [source_symbol, target_symbol].map(|it| it.stable_id.to_string());
            let _ = graph.add_relation(&source, &target, relation);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::with_search_work_cancellation;
    use std::sync::atomic::AtomicBool;

    #[test]
    fn graph_builds_end_with_the_last_request_that_wants_them() {
        let builds = HybridGraphBuilds::default();
        let deadline_passed = Arc::new(AtomicBool::new(false));
        let running = builds.wait_for_turn().expect("no build runs");

        std::thread::scope(|scope| {
            let waiting = scope.spawn(|| {
                with_search_work_cancellation(Some(Arc::clone(&deadline_passed)), || {
                    builds.wait_for_turn().is_err()
                })
            });
            while builds.waiting.load(Ordering::Relaxed) == 0 {
                std::thread::yield_now();
            }
            with_search_work_cancellation(Some(Arc::new(AtomicBool::new(true))), || {
                assert!(builds.ensure_wanted().is_ok(), "another request waits");
                deadline_passed.store(true, Ordering::Relaxed);
                assert!(waiting.join().expect("waiting request"), "it stops waiting");
                assert!(builds.ensure_wanted().is_err(), "nobody waits");
            });
        });
        assert!(
            builds.ensure_wanted().is_ok(),
            "the request is still active"
        );
        drop(running);
    }
}
