//! SCIP-backed enrichment for retrieval projection bundles.
//!
//! Applies bounded SCIP artifact ingestion to augment path relations and anchor sketches when live
//! symbol graphs are available alongside manifest path witnesses. It adds no surface terms: they help
//! to choose the files that are searched, and SCIP files must not hide text matches.

use std::collections::BTreeMap;
use std::fs;
use std::io::Cursor;
use std::path::Path;

use crate::graph::{
    PreciseOccurrenceRecord, PreciseSymbolRecord, ScipEncoding, ScipResourceBudgets, SymbolGraph,
    is_local_symbol,
};
use crate::storage::{PathAnchorSketchProjection, PathRelationProjection};

use super::super::path_witness_projection::{
    StoredPathWitnessProjection, family_bits_for_projection,
};
use super::RETRIEVAL_PROJECTION_INPUT_MODE_SCIP;
use super::builders::trim_excerpt;
use super::normalize::normalize_anchor_sketches_of_one_file;

const MAX_SCIP_ARTIFACTS: usize = 16;
const MAX_SCIP_ARTIFACT_BYTES: usize = MAX_SCIP_TOTAL_BYTES;
const MAX_SCIP_TOTAL_BYTES: usize = 8 * 1024 * 1024;
const MAX_SCIP_DOCUMENTS_PER_ARTIFACT: usize = 2_048;
const MAX_SCIP_ELAPSED_MS: u64 = 5_000;

/// One SCIP file within the size limits, with its content.
pub(super) struct ScipArtifactInput {
    path: std::path::PathBuf,
    label: String,
    encoding: ScipEncoding,
    payload: Vec<u8>,
}

/// Names the SCIP files that contribute to projections, by file name and content. Empty without
/// any, so a file that is regenerated with the same bytes, or is over the limits, changes nothing.
pub(super) fn scip_input_key(artifacts: &[ScipArtifactInput]) -> String {
    if artifacts.is_empty() {
        return String::new();
    }
    let mut hasher = blake3::Hasher::new();
    for artifact in artifacts {
        let name = artifact.path.file_name().unwrap_or_default();
        for part in [name.as_encoded_bytes(), &artifact.payload] {
            hasher.update(&(part.len() as u64).to_le_bytes());
            hasher.update(part);
        }
    }
    hasher.finalize().to_hex().to_string()
}

/// Key of the SCIP files that are on disk now.
pub(crate) fn current_scip_key(workspace_root: &Path) -> String {
    scip_input_key(&read_scip_artifact_inputs(workspace_root))
}

/// Precise data of a repository, limited to symbols that are defined in an indexed file.
struct PreparedScipProjectionContext<'a> {
    repository_id: &'a str,
    graph: SymbolGraph,
    witness_by_path: BTreeMap<String, &'a StoredPathWitnessProjection>,
    /// Symbol, definition, and family bits of the defining file.
    definitions_by_symbol: BTreeMap<String, (PreciseSymbolRecord, PreciseOccurrenceRecord, u64)>,
}

fn prepare_scip_projection_context<'a>(
    repository_id: &'a str,
    scip_artifacts: Vec<ScipArtifactInput>,
    path_witness: &'a [StoredPathWitnessProjection],
) -> Option<PreparedScipProjectionContext<'a>> {
    if scip_artifacts.is_empty() {
        return None;
    }

    let witness_by_path = path_witness
        .iter()
        .map(|projection| (projection.path.clone(), projection))
        .collect::<BTreeMap<_, _>>();
    let mut graph = SymbolGraph::default();
    let mut ingested = false;
    let mut overlay = graph.scip_overlay(repository_id);
    // Ranking uses one definition per symbol. Kept apart, every local variable would be ranked.
    overlay.separates_local_symbols = false;

    for artifact in scip_artifacts {
        let budgets = ScipResourceBudgets {
            max_payload_bytes: MAX_SCIP_ARTIFACT_BYTES,
            max_documents: MAX_SCIP_DOCUMENTS_PER_ARTIFACT,
            max_elapsed_ms: MAX_SCIP_ELAPSED_MS,
        };
        let result = overlay.add(
            &artifact.label,
            artifact.encoding,
            Cursor::new(&artifact.payload),
            budgets,
        );
        if result.is_ok() {
            ingested = true;
        }
    }
    overlay.finish();

    if !ingested {
        return None;
    }

    let definitions_by_symbol = graph
        .precise_symbols_for_repository(repository_id)
        .into_iter()
        .filter_map(|symbol| {
            let definition =
                graph.precise_definition_occurrence_for_symbol(repository_id, &symbol.symbol)?;
            witness_by_path.get(&definition.path).map(|projection| {
                (
                    symbol.symbol.clone(),
                    (symbol, definition, family_bits_for_projection(projection)),
                )
            })
        })
        .collect::<BTreeMap<_, _>>();

    Some(PreparedScipProjectionContext {
        repository_id,
        graph,
        witness_by_path,
        definitions_by_symbol,
    })
}

/// Adds the path relations that the SCIP artifacts of a workspace contain.
pub(crate) fn augment_path_relation_projection_records_with_scip_evidence(
    repository_id: &str,
    workspace_root: &Path,
    path_witness: &[StoredPathWitnessProjection],
    path_relations: &mut Vec<PathRelationProjection>,
) {
    let scip_artifacts = read_scip_artifact_inputs(workspace_root);
    if let Some(prepared) =
        prepare_scip_projection_context(repository_id, scip_artifacts, path_witness)
    {
        push_scip_path_relations(&prepared, path_relations);
    }
}

fn push_scip_path_relations(
    prepared: &PreparedScipProjectionContext<'_>,
    path_relations: &mut Vec<PathRelationProjection>,
) {
    let PreparedScipProjectionContext {
        repository_id,
        graph,
        witness_by_path,
        definitions_by_symbol,
    } = prepared;
    // Some symbols do not say which file they mean, so they relate no files. Local symbols are
    // numbered per file. A Go package is a folder: scip-go 0.2.10 defines it in every file of the
    // package, and 0.1.26 in one of them. Other symbols can have several defining files too.
    let means_one_file = |symbol: &PreciseSymbolRecord, definition: &PreciseOccurrenceRecord| {
        let id = symbol.symbol.as_str();
        !is_local_symbol(id)
            && !(id.starts_with("scip-go ") && id.ends_with('/'))
            && graph
                .precise_definitions_for_symbol(repository_id, id)
                .iter()
                .all(|other| other.path == definition.path)
    };
    let mut relations = Vec::new();
    for (symbol_id, (symbol, definition, src_family_bits)) in definitions_by_symbol {
        if !means_one_file(symbol, definition) {
            continue;
        }
        for reference in graph.precise_references_for_symbol(repository_id, symbol_id) {
            let Some(dst_projection) = witness_by_path.get(&reference.path) else {
                continue;
            };
            if reference.path == definition.path {
                continue;
            }
            relations.push(PathRelationProjection {
                src_path: definition.path.clone(),
                dst_path: reference.path.clone(),
                relation_kind: "symbol_reference".to_owned(),
                evidence_source: RETRIEVAL_PROJECTION_INPUT_MODE_SCIP.to_owned(),
                src_symbol_id: Some(symbol_id.clone()),
                dst_symbol_id: None,
                src_family_bits: *src_family_bits,
                dst_family_bits: family_bits_for_projection(dst_projection),
                shared_terms: Vec::new(),
                score_hint: 120,
            });
        }

        for relation in graph.precise_relationships_from_symbol(repository_id, symbol_id) {
            let Some((target, target_definition, dst_family_bits)) =
                definitions_by_symbol.get(&relation.to_symbol)
            else {
                continue;
            };
            if target_definition.path == definition.path
                || !means_one_file(target, target_definition)
            {
                continue;
            }
            relations.push(PathRelationProjection {
                src_path: definition.path.clone(),
                dst_path: target_definition.path.clone(),
                relation_kind: precise_relation_kind_name(relation.kind).to_owned(),
                evidence_source: RETRIEVAL_PROJECTION_INPUT_MODE_SCIP.to_owned(),
                src_symbol_id: Some(relation.from_symbol.clone()),
                dst_symbol_id: Some(relation.to_symbol.clone()),
                src_family_bits: *src_family_bits,
                dst_family_bits: *dst_family_bits,
                shared_terms: Vec::new(),
                score_hint: precise_relation_score_hint(relation.kind),
            });
        }
    }

    // Ranking adds up the rows of a file and keeps eight per source, so two files get one row per
    // kind however many symbols link them. The strongest stays.
    relations.sort_by(|left, right| {
        left.src_path
            .cmp(&right.src_path)
            .then(left.dst_path.cmp(&right.dst_path))
            .then(left.relation_kind.cmp(&right.relation_kind))
            .then(right.score_hint.cmp(&left.score_hint))
            .then(left.src_symbol_id.cmp(&right.src_symbol_id))
            .then(left.dst_symbol_id.cmp(&right.dst_symbol_id))
    });
    relations.dedup_by(|later, kept| {
        later.src_path == kept.src_path
            && later.dst_path == kept.dst_path
            && later.relation_kind == kept.relation_kind
    });
    path_relations.append(&mut relations);
}

pub(super) fn apply_scip_projection_contributions(
    repository_id: &str,
    scip_artifacts: Vec<ScipArtifactInput>,
    path_witness: &[StoredPathWitnessProjection],
    path_relations: &mut Vec<PathRelationProjection>,
    path_anchor_sketches: &mut Vec<PathAnchorSketchProjection>,
    input_modes: &mut super::bundle::RetrievalProjectionInputModes,
) {
    let Some(prepared) =
        prepare_scip_projection_context(repository_id, scip_artifacts, path_witness)
    else {
        return;
    };

    let relation_count_before = path_relations.len();
    push_scip_path_relations(&prepared, path_relations);
    if path_relations.len() > relation_count_before {
        input_modes
            .path_relation
            .insert(RETRIEVAL_PROJECTION_INPUT_MODE_SCIP.to_owned());
    }

    let mut anchor_candidates = path_anchor_sketches
        .drain(..)
        .map(|projection| (projection.path.clone(), projection))
        .fold(
            BTreeMap::<String, Vec<PathAnchorSketchProjection>>::new(),
            |mut acc, (path, row)| {
                acc.entry(path).or_default().push(row);
                acc
            },
        );

    for anchor in definition_anchors(&prepared) {
        anchor_candidates
            .entry(anchor.path.clone())
            .or_default()
            .push(anchor);
        input_modes
            .path_anchor_sketch
            .insert(RETRIEVAL_PROJECTION_INPUT_MODE_SCIP.to_owned());
    }

    *path_anchor_sketches = anchor_candidates.into_values().flatten().collect();
}

/// The strongest anchors that the SCIP files of a workspace give each of `paths`.
pub(crate) fn scip_anchors_by_path<'a>(
    repository_id: &str,
    workspace_root: &Path,
    paths: impl Iterator<Item = &'a str>,
) -> BTreeMap<String, Vec<PathAnchorSketchProjection>> {
    let scip_artifacts = read_scip_artifact_inputs(workspace_root);
    if scip_artifacts.is_empty() {
        return BTreeMap::new();
    }
    let path_witness = paths
        .map(StoredPathWitnessProjection::from_path)
        .collect::<Vec<_>>();
    let mut anchors = BTreeMap::<_, Vec<_>>::new();
    if let Some(prepared) =
        prepare_scip_projection_context(repository_id, scip_artifacts, &path_witness)
    {
        for anchor in definition_anchors(&prepared) {
            anchors.entry(anchor.path.clone()).or_default().push(anchor);
        }
    }
    for rows in anchors.values_mut() {
        normalize_anchor_sketches_of_one_file(rows);
    }
    anchors
}

fn definition_anchors(
    prepared: &PreparedScipProjectionContext<'_>,
) -> impl Iterator<Item = PathAnchorSketchProjection> {
    prepared
        .definitions_by_symbol
        .values()
        .filter_map(|(symbol, definition, _)| {
            let terms = symbol_projection_terms(&symbol.display_name);
            (!terms.is_empty()).then(|| PathAnchorSketchProjection {
                path: definition.path.clone(),
                anchor_rank: 0,
                line: definition.range.start_line.max(1),
                anchor_kind: "scip_definition".to_owned(),
                excerpt: trim_excerpt(&format!("{} {}", symbol.kind, symbol.display_name)),
                terms,
                score_hint: 64,
            })
        })
}

fn symbol_projection_terms(name: &str) -> Vec<String> {
    let mut terms = super::super::query_terms::hybrid_query_exact_terms(name);
    let normalized_name = name.trim().to_ascii_lowercase();
    if !normalized_name.is_empty() && !terms.iter().any(|term| term == &normalized_name) {
        terms.push(normalized_name);
    }
    terms.sort();
    terms.dedup();
    terms
}

fn precise_relation_kind_name(kind: crate::graph::PreciseRelationshipKind) -> &'static str {
    match kind {
        crate::graph::PreciseRelationshipKind::Definition => "symbol_definition",
        crate::graph::PreciseRelationshipKind::Reference => "symbol_reference",
        crate::graph::PreciseRelationshipKind::Implementation => "symbol_implementation",
        crate::graph::PreciseRelationshipKind::TypeDefinition => "symbol_type_definition",
    }
}

fn precise_relation_score_hint(kind: crate::graph::PreciseRelationshipKind) -> usize {
    match kind {
        crate::graph::PreciseRelationshipKind::Implementation => 132,
        crate::graph::PreciseRelationshipKind::Reference => 124,
        crate::graph::PreciseRelationshipKind::TypeDefinition => 120,
        crate::graph::PreciseRelationshipKind::Definition => 112,
    }
}

/// Reads the SCIP files that projections use, in name order and within the size limits.
pub(super) fn read_scip_artifact_inputs(workspace_root: &Path) -> Vec<ScipArtifactInput> {
    let scip_root = workspace_root.join(".frigg/scip");
    let Ok(read_dir) = fs::read_dir(&scip_root) else {
        return Vec::new();
    };
    let mut artifacts = read_dir
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let path = entry.path();
            let metadata = entry.metadata().ok()?;
            if !metadata.is_file() {
                return None;
            }
            let encoding = match path.extension().and_then(|ext| ext.to_str()) {
                Some("json") => ScipEncoding::Json,
                Some("scip") => ScipEncoding::Protobuf,
                _ => return None,
            };
            Some((path, encoding, metadata.len()))
        })
        .collect::<Vec<_>>();
    artifacts.sort_by(|left, right| left.0.cmp(&right.0));

    let mut inputs = Vec::new();
    let mut total_bytes = 0usize;
    for (path, encoding, file_bytes) in artifacts.into_iter().take(MAX_SCIP_ARTIFACTS) {
        if file_bytes > MAX_SCIP_ARTIFACT_BYTES as u64 {
            continue;
        }
        let Ok(payload) = fs::read(&path) else {
            continue;
        };
        if payload.len() > MAX_SCIP_ARTIFACT_BYTES {
            continue;
        }
        if total_bytes.saturating_add(payload.len()) > MAX_SCIP_TOTAL_BYTES {
            break;
        }
        total_bytes = total_bytes.saturating_add(payload.len());
        inputs.push(ScipArtifactInput {
            label: format!("index:{}", path.display()),
            path,
            encoding,
            payload,
        });
    }
    inputs
}
