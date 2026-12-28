//! AST-backed retrieval projection enrichment.
//!
//! This module extracts symbol and source-evidence context from manifest-backed source files and
//! uses that single prepared view to enrich relation, term, and anchor projections without
//! reparsing the same file set multiple times in one bundle build.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::ops::Range;
use std::path::{Path, PathBuf};

use rayon::prelude::*;

use crate::graph::RelationKind;
use crate::indexer::{SourceEvidence, SourceFacts, SymbolDefinition, SymbolKind, source_facts_key};
use crate::languages::{
    BladeSourceEvidence, PhpSourceEvidence, SymbolLanguage, php_symbol_indices_by_lower_name,
    php_symbol_indices_by_name, resolve_blade_relation_evidence_edges,
    resolve_php_target_evidence_edges,
};
use crate::storage::{
    PathAnchorSketchProjection, PathRelationProjection, PathSurfaceTermProjection,
    SourceFactsRecord,
};

use super::super::candidates::normalize_repository_relative_path;
use super::super::path_witness_projection::StoredPathWitnessProjection;
use super::super::path_witness_projection::family_bits_for_projection;
use super::RETRIEVAL_PROJECTION_INPUT_MODE_AST;
use super::normalize::MAX_ANCHOR_SKETCHES_PER_PATH;

struct AstProjectionSource<'a> {
    witness: &'a StoredPathWitnessProjection,
    facts: SourceFacts,
    /// Set when the file was parsed, so its facts can be stored.
    parsed: Option<SourceFactsRecord>,
}

/// One parsed file and the range its symbols occupy in the shared symbol list.
struct AstSourceSymbols<'a> {
    witness: &'a StoredPathWitnessProjection,
    symbols: Range<usize>,
}

struct PreparedAstProjectionContext<'a> {
    /// Ordered by path, so comparing source positions compares paths.
    sources: Vec<AstSourceSymbols<'a>>,
    symbols: Vec<SymbolDefinition>,
    /// Position in `sources` of the file that declares each symbol.
    source_by_symbol: Vec<usize>,
    symbol_index_by_stable_id: BTreeMap<String, usize>,
    symbol_indices_by_canonical_name: BTreeMap<String, Vec<usize>>,
    symbol_indices_by_lower_canonical_name: BTreeMap<String, Vec<usize>>,
    php_evidence: Vec<PhpSourceEvidence>,
    blade_evidence: Vec<BladeSourceEvidence>,
    parsed_facts: Vec<SourceFactsRecord>,
}

fn prepare_ast_projection_context<'a>(
    workspace_root: &Path,
    absolute_manifest_paths: &[PathBuf],
    unchanged_facts: &HashMap<String, Vec<u8>>,
    path_witness: &'a [StoredPathWitnessProjection],
) -> PreparedAstProjectionContext<'a> {
    let witness_by_path = path_witness
        .iter()
        .map(|projection| (projection.path.as_str(), projection))
        .collect::<HashMap<_, _>>();

    // Large files, such as a directory of data tables, are neighbors in path order. Small batches
    // keep one worker from being left with all of them.
    let mut ast_sources = absolute_manifest_paths
        .par_iter()
        .with_max_len(8)
        .filter_map(|absolute_path| {
            prepare_ast_projection_source(
                workspace_root,
                absolute_path,
                unchanged_facts,
                &witness_by_path,
            )
        })
        .collect::<Vec<_>>();
    ast_sources.sort_by(|left, right| left.witness.path.cmp(&right.witness.path));

    let mut sources = Vec::with_capacity(ast_sources.len());
    let mut symbols = Vec::new();
    let mut source_by_symbol = Vec::new();
    let mut php_canonical_names_by_stable_id = BTreeMap::<String, String>::new();
    let mut php_evidence = Vec::new();
    let mut blade_evidence = Vec::new();
    let mut parsed_facts = Vec::new();
    for source in ast_sources {
        parsed_facts.extend(source.parsed);
        let first_symbol = symbols.len();
        symbols.extend(source.facts.symbols);
        source_by_symbol.resize(symbols.len(), sources.len());
        sources.push(AstSourceSymbols {
            witness: source.witness,
            symbols: first_symbol..symbols.len(),
        });
        match source.facts.evidence {
            Some(SourceEvidence::Php(mut evidence)) => {
                php_canonical_names_by_stable_id
                    .extend(std::mem::take(&mut evidence.canonical_names_by_stable_id));
                php_evidence.push(evidence);
            }
            Some(SourceEvidence::Blade(evidence)) => blade_evidence.push(evidence),
            None => {}
        }
    }
    // Only PHP and Blade evidence is resolved by symbol id.
    let symbol_index_by_stable_id = if php_evidence.is_empty() && blade_evidence.is_empty() {
        BTreeMap::new()
    } else {
        symbols
            .iter()
            .enumerate()
            .map(|(index, symbol)| (symbol.stable_id.clone(), index))
            .collect()
    };

    let mut symbol_indices_by_canonical_name = BTreeMap::<String, Vec<usize>>::new();
    let mut symbol_indices_by_lower_canonical_name = BTreeMap::<String, Vec<usize>>::new();
    for (stable_id, canonical_name) in &php_canonical_names_by_stable_id {
        let Some(symbol_index) = symbol_index_by_stable_id.get(stable_id).copied() else {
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

    PreparedAstProjectionContext {
        sources,
        symbols,
        source_by_symbol,
        symbol_index_by_stable_id,
        symbol_indices_by_canonical_name,
        symbol_indices_by_lower_canonical_name,
        php_evidence,
        blade_evidence,
        parsed_facts,
    }
}

fn prepare_ast_projection_source<'a>(
    workspace_root: &Path,
    absolute_path: &Path,
    unchanged_facts: &HashMap<String, Vec<u8>>,
    witness_by_path: &HashMap<&str, &'a StoredPathWitnessProjection>,
) -> Option<AstProjectionSource<'a>> {
    let relative_path = normalize_repository_relative_path(workspace_root, absolute_path);
    let witness = *witness_by_path.get(relative_path.as_str())?;

    let language = SymbolLanguage::from_path(absolute_path)?;
    // Only relations from PHP and Blade files name symbols by id, and all of them lead to PHP.
    let identity_path = matches!(language, SymbolLanguage::Php | SymbolLanguage::Blade)
        .then(|| Path::new(&relative_path));
    if let Some(facts) = unchanged_facts
        .get(&relative_path)
        .and_then(|facts| SourceFacts::decode(facts, language, absolute_path, identity_path))
    {
        return Some(AstProjectionSource {
            witness,
            facts,
            parsed: None,
        });
    }

    let source = fs::read_to_string(absolute_path).ok()?;
    let facts = SourceFacts::extract(language, absolute_path, identity_path, &source).ok()?;
    let parsed = facts.encode().ok().map(|encoded| SourceFactsRecord {
        // The file may have changed since the manifest was built, so the key names what was parsed.
        content_key: source_facts_key(&blake3::hash(source.as_bytes()).to_hex()),
        facts: encoded,
        path: relative_path,
    });
    Some(AstProjectionSource {
        witness,
        facts,
        parsed,
    })
}

fn augment_path_relation_projection_records_with_ast_relation_evidence_prepared(
    prepared: &PreparedAstProjectionContext<'_>,
    path_relations: &mut Vec<PathRelationProjection>,
) {
    for evidence in &prepared.php_evidence {
        for (source_symbol_index, target_symbol_index, relation) in
            resolve_php_target_evidence_edges(
                &prepared.symbols,
                &prepared.symbol_index_by_stable_id,
                &prepared.symbol_indices_by_canonical_name,
                &prepared.symbol_indices_by_lower_canonical_name,
                evidence,
            )
        {
            push_ast_relation_projection(
                path_relations,
                prepared,
                source_symbol_index,
                target_symbol_index,
                relation,
            );
        }
    }

    if prepared.blade_evidence.is_empty() {
        return;
    }
    let symbol_indices_by_name = php_symbol_indices_by_name(&prepared.symbols);
    let symbol_indices_by_lower_name = php_symbol_indices_by_lower_name(&prepared.symbols);
    for evidence in &prepared.blade_evidence {
        for (source_symbol_index, target_symbol_index, relation) in
            resolve_blade_relation_evidence_edges(
                &prepared.symbols,
                &prepared.symbol_index_by_stable_id,
                &symbol_indices_by_name,
                &symbol_indices_by_lower_name,
                evidence,
            )
        {
            push_ast_relation_projection(
                path_relations,
                prepared,
                source_symbol_index,
                target_symbol_index,
                relation,
            );
        }
    }
}

pub(crate) fn augment_path_relation_projection_records_with_ast_relation_evidence(
    workspace_root: &Path,
    absolute_manifest_paths: &[PathBuf],
    path_witness: &[StoredPathWitnessProjection],
    path_relations: &mut Vec<PathRelationProjection>,
) {
    let prepared = prepare_ast_projection_context(
        workspace_root,
        absolute_manifest_paths,
        &HashMap::new(),
        path_witness,
    );
    augment_path_relation_projection_records_with_ast_relation_evidence_prepared(
        &prepared,
        path_relations,
    );
}

/// Adds symbol relations, terms and anchors, and returns the facts of the files it parsed.
#[allow(clippy::too_many_arguments)]
pub(super) fn apply_ast_bundle_contributions(
    workspace_root: &Path,
    absolute_manifest_paths: &[PathBuf],
    unchanged_facts: &HashMap<String, Vec<u8>>,
    path_witness: &[StoredPathWitnessProjection],
    path_relations: &mut Vec<PathRelationProjection>,
    path_surface_terms: &mut [PathSurfaceTermProjection],
    path_anchor_sketches: &mut Vec<PathAnchorSketchProjection>,
    input_modes: &mut super::bundle::RetrievalProjectionInputModes,
) -> Vec<SourceFactsRecord> {
    let prepared = prepare_ast_projection_context(
        workspace_root,
        absolute_manifest_paths,
        unchanged_facts,
        path_witness,
    );
    augment_path_relation_projection_records_with_ast_relation_evidence_prepared(
        &prepared,
        path_relations,
    );
    apply_ast_projection_contributions_prepared(
        &prepared,
        path_surface_terms,
        path_anchor_sketches,
        input_modes,
    );
    prepared.parsed_facts
}

fn apply_ast_projection_contributions_prepared(
    prepared: &PreparedAstProjectionContext<'_>,
    path_surface_terms: &mut [PathSurfaceTermProjection],
    path_anchor_sketches: &mut Vec<PathAnchorSketchProjection>,
    input_modes: &mut super::bundle::RetrievalProjectionInputModes,
) {
    let source_by_path = prepared
        .sources
        .iter()
        .map(|source| (source.witness.path.as_str(), source))
        .collect::<HashMap<_, _>>();
    // Every witness path has a surface-term row, so walking the rows reaches every source.
    let anchor_sketches = path_surface_terms
        .par_iter_mut()
        .filter_map(|projection| {
            let source = source_by_path.get(projection.path.as_str())?;
            let symbols = &prepared.symbols[source.symbols.clone()];
            Some(apply_symbol_terms(symbols, source.witness, projection))
        })
        .flatten_iter()
        .collect::<Vec<_>>();
    if !anchor_sketches.is_empty() {
        for modes in [
            &mut input_modes.path_surface_term,
            &mut input_modes.path_anchor_sketch,
        ] {
            modes.insert(RETRIEVAL_PROJECTION_INPUT_MODE_AST.to_owned());
        }
        path_anchor_sketches.extend(anchor_sketches);
    }
}

/// Adds one file's symbol terms to its surface row and returns its strongest symbol anchors.
pub(super) fn apply_symbol_terms(
    symbols: &[SymbolDefinition],
    witness: &StoredPathWitnessProjection,
    projection: &mut PathSurfaceTermProjection,
) -> Vec<PathAnchorSketchProjection> {
    add_symbol_terms(symbols, witness, projection);
    strongest_symbol_anchors(symbols, witness, &projection.path)
}

/// Each different term of a symbol weighs 2, and its kind 1 more.
fn add_symbol_terms(
    symbols: &[SymbolDefinition],
    witness: &StoredPathWitnessProjection,
    projection: &mut PathSurfaceTermProjection,
) {
    let mut terms = std::mem::take(&mut projection.term_weights)
        .into_iter()
        .collect::<Vec<_>>();
    terms.reserve(symbols.len());
    // Most terms of a symbol are the few that all symbols of its kind have.
    let mut kind_term_weights = Vec::<(&str, usize)>::new();
    let mut kind_terms = Vec::new();
    for symbol in symbols {
        kind_terms.clear();
        push_symbol_kind_terms(&mut kind_terms, symbol, witness);
        terms.extend(
            symbol_projection_terms(&symbol.name)
                .into_iter()
                .filter(|term| !kind_terms.contains(&term.as_str()))
                .map(|term| (term, 2)),
        );
        let weighted_terms = kind_terms.iter().map(|term| (*term, 2));
        for (term, weight) in weighted_terms.chain([(symbol.kind.as_str(), 1)]) {
            match kind_term_weights
                .iter_mut()
                .find(|(known, _)| *known == term)
            {
                Some((_, total)) => *total += weight,
                None => kind_term_weights.push((term, weight)),
            }
        }
    }
    terms.extend(
        kind_term_weights
            .into_iter()
            .map(|(term, weight)| (term.to_owned(), u16::try_from(weight).unwrap_or(u16::MAX))),
    );
    super::normalize::set_surface_terms(projection, terms);
}

fn strongest_symbol_anchors(
    symbols: &[SymbolDefinition],
    witness: &StoredPathWitnessProjection,
    path: &str,
) -> Vec<PathAnchorSketchProjection> {
    let mut strongest = Vec::<PathAnchorSketchProjection>::new();
    for symbol in symbols {
        // All anchors have the same score, so the first lines of the file win.
        let line = symbol.line.max(1);
        let anchor_kind = ast_anchor_kind(symbol, witness);
        if strongest.len() == MAX_ANCHOR_SKETCHES_PER_PATH
            && strongest
                .last()
                .is_some_and(|last| (last.line, last.anchor_kind.as_str()) < (line, anchor_kind))
        {
            continue;
        }
        let kind = symbol.kind.as_str();
        let excerpt = super::builders::trim_excerpt(&format!("{kind} {}", symbol.name));
        let place = strongest.binary_search_by(|kept| {
            (kept.line, kept.anchor_kind.as_str(), &kept.excerpt).cmp(&(
                line,
                anchor_kind,
                &excerpt,
            ))
        });
        if let Err(place) = place {
            let mut kind_terms = Vec::new();
            push_symbol_kind_terms(&mut kind_terms, symbol, witness);
            let mut terms = symbol_projection_terms(&symbol.name);
            terms.extend(kind_terms.into_iter().map(str::to_owned));
            let anchor = PathAnchorSketchProjection {
                path: path.to_owned(),
                anchor_rank: 0,
                line,
                anchor_kind: anchor_kind.to_owned(),
                excerpt,
                // Sorted and without repetitions once the anchors are chosen.
                terms,
                score_hint: 48,
            };
            strongest.insert(place, anchor);
            strongest.truncate(MAX_ANCHOR_SKETCHES_PER_PATH);
        }
    }
    super::normalize::normalize_anchor_sketches_of_one_file(&mut strongest);
    strongest
}

fn push_ast_relation_projection(
    path_relations: &mut Vec<PathRelationProjection>,
    prepared: &PreparedAstProjectionContext<'_>,
    source_symbol_index: usize,
    target_symbol_index: usize,
    relation: RelationKind,
) {
    let src_source = prepared.source_by_symbol[source_symbol_index];
    let dst_source = prepared.source_by_symbol[target_symbol_index];
    if src_source == dst_source {
        return;
    }
    let source_symbol = &prepared.symbols[source_symbol_index];
    let target_symbol = &prepared.symbols[target_symbol_index];
    let src_projection = prepared.sources[src_source].witness;
    let dst_projection = prepared.sources[dst_source].witness;

    path_relations.push(PathRelationProjection {
        src_path: src_projection.path.clone(),
        dst_path: dst_projection.path.clone(),
        relation_kind: relation.as_str().to_owned(),
        evidence_source: RETRIEVAL_PROJECTION_INPUT_MODE_AST.to_owned(),
        src_symbol_id: Some(source_symbol.stable_id.clone()),
        dst_symbol_id: Some(target_symbol.stable_id.clone()),
        src_family_bits: family_bits_for_projection(src_projection),
        dst_family_bits: family_bits_for_projection(dst_projection),
        shared_terms: symbol_projection_terms(&target_symbol.name),
        score_hint: ast_relation_score_hint(relation),
    });
}

fn ast_relation_score_hint(relation: RelationKind) -> usize {
    match relation {
        RelationKind::Calls => 116,
        RelationKind::RefersTo => 112,
        RelationKind::Implements | RelationKind::Extends => 108,
        RelationKind::Contains => 104,
        RelationKind::DefinedIn => 100,
    }
}

fn symbol_projection_terms(name: &str) -> Vec<String> {
    super::super::query_terms::hybrid_query_exact_terms(name)
}

fn terms_of_kind(kind: SymbolKind) -> &'static [&'static str] {
    match kind {
        SymbolKind::Module => &["module"],
        SymbolKind::Component | SymbolKind::Section | SymbolKind::Slot => &["component"],
        SymbolKind::Struct
        | SymbolKind::Enum
        | SymbolKind::EnumCase
        | SymbolKind::Class
        | SymbolKind::Interface
        | SymbolKind::PhpEnum
        | SymbolKind::TypeAlias => &["type"],
        SymbolKind::Trait | SymbolKind::PhpTrait => &["trait", "interface"],
        SymbolKind::Impl => &["impl", "implementation"],
        SymbolKind::Function => &["function"],
        SymbolKind::Method => &["function", "method"],
        SymbolKind::Property => &["property", "field"],
        SymbolKind::Const | SymbolKind::Static | SymbolKind::Constant => &["constant"],
    }
}

/// Whether a symbol can have this term without its name containing it.
pub(super) fn is_kind_term(term: &str) -> bool {
    matches!(term, "entrypoint" | "runtime" | "test")
        || SymbolKind::ALL
            .iter()
            .any(|kind| kind.as_str() == term || terms_of_kind(*kind).contains(&term))
}

fn push_symbol_kind_terms(
    terms: &mut Vec<&'static str>,
    symbol: &SymbolDefinition,
    witness_projection: &StoredPathWitnessProjection,
) {
    terms.extend_from_slice(terms_of_kind(symbol.kind));
    if symbol.name.eq_ignore_ascii_case("main") {
        terms.push("entrypoint");
    }
    if witness_projection.flags.is_entrypoint_runtime {
        terms.push("runtime");
    }
    if witness_projection.flags.is_test_support
        || witness_projection.flags.is_test_harness
        || has_prefix_ignoring_case(&symbol.name, "test")
    {
        terms.push("test");
    }
}

fn has_prefix_ignoring_case(text: &str, prefix: &str) -> bool {
    text.get(..prefix.len())
        .is_some_and(|start| start.eq_ignore_ascii_case(prefix))
}

fn ast_anchor_kind(
    symbol: &SymbolDefinition,
    witness_projection: &StoredPathWitnessProjection,
) -> &'static str {
    if symbol.name.eq_ignore_ascii_case("main") || witness_projection.flags.is_entrypoint_runtime {
        return "ast_entrypoint";
    }
    if witness_projection.flags.is_test_support || witness_projection.flags.is_test_harness {
        return "ast_test_symbol";
    }
    match symbol.kind {
        SymbolKind::Trait | SymbolKind::PhpTrait => "ast_trait",
        SymbolKind::Impl => "ast_impl",
        SymbolKind::Module => "ast_module",
        SymbolKind::Function => "ast_function",
        SymbolKind::Method => "ast_method",
        SymbolKind::Struct
        | SymbolKind::Enum
        | SymbolKind::Class
        | SymbolKind::Interface
        | SymbolKind::TypeAlias
        | SymbolKind::PhpEnum => "ast_type",
        _ => "ast_symbol",
    }
}
