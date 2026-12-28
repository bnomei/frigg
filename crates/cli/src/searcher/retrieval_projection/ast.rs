//! What parsing the files of a repository adds to its projections.
//!
//! One pass reads every file and builds the rows that follow from it alone. PHP and Blade files also
//! relate to each other through symbols, which are resolved once all of them are read.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::path::Path;
use std::sync::mpsc;

use rayon::prelude::*;

use crate::graph::RelationKind;
use crate::indexer::{SourceEvidence, SourceFacts, SymbolDefinition, SymbolKind, source_facts_key};
use crate::languages::{
    SymbolLanguage, php_symbol_indices_by_lower_name, php_symbol_indices_by_name,
    resolve_blade_relation_evidence_edges, resolve_php_target_evidence_edges,
};
use crate::storage::{
    PathAnchorSketchProjection, PathRelationProjection, PathSurfaceTermProjection,
    SourceFactsRecord,
};

use super::super::path_witness_projection::StoredPathWitnessProjection;
use super::super::path_witness_projection::family_bits_for_projection;
use super::RETRIEVAL_PROJECTION_INPUT_MODE_AST;
use super::file_rows::{FileRows, build_file_rows};
use super::normalize::MAX_ANCHOR_SKETCHES_PER_PATH;

/// Files that one thread reads before the pool takes other work.
const FILES_PER_PIECE: usize = 8;

/// Pieces per thread that are in the pool at a time. Other requests wait for these, and with fewer
/// a thread could run out of work before the next piece arrives.
const PIECES_PER_THREAD: usize = 4;

/// Parsed files that are stored together.
const FILES_PER_BATCH: usize = 256;

/// A PHP or Blade file, with what links it to other files.
pub(super) struct LinkedSource {
    path: String,
    symbols: Vec<SymbolDefinition>,
    evidence: SourceEvidence,
}

/// The files of a repository after one pass over them.
pub(super) struct ReadSources {
    /// In the order of the paths.
    pub(super) rows: Vec<FileRows>,
    pub(super) linked: Vec<LinkedSource>,
    pub(super) has_symbols: bool,
}

/// Reads all files, and parses those without `unchanged_facts`. The facts of the files that it parsed
/// go to `on_parsed` in batches.
///
/// Keeps only a few pieces of work in the thread pool, so that other requests get their turn after
/// them. It waits for them, so it must not run on a thread of the pool.
pub(super) fn read_sources(
    workspace_root: &Path,
    paths: &[String],
    unchanged_facts: &HashMap<String, Vec<u8>>,
    mut on_parsed: impl FnMut(Vec<SourceFactsRecord>),
) -> ReadSources {
    debug_assert!(rayon::current_thread_index().is_none());
    let read = |path: &String| {
        let source = fs::read_to_string(workspace_root.join(path)).ok();
        let (facts, parsed) = source
            .as_deref()
            .and_then(|source| facts_of_source(workspace_root, path, source, unchanged_facts))
            .unzip();
        let symbols = facts.as_ref().map_or(&[][..], |facts| &facts.symbols);
        let rows = build_file_rows(path, source.as_deref(), symbols, &[]);
        let has_symbols = !symbols.is_empty();
        let read = (rows, has_symbols, linked_source(path, facts));
        (read, parsed.flatten())
    };
    let read = &read;

    let mut pieces = paths.chunks(FILES_PER_PIECE).enumerate();
    let mut files_by_piece = Vec::new();
    files_by_piece.resize_with(pieces.len(), Vec::new);
    let mut parsed_files = Vec::new();
    let (done, results) = mpsc::channel();
    rayon::in_place_scope(|scope| {
        let mut start_piece = || {
            let (piece, paths) = pieces.next()?;
            let done = done.clone();
            scope.spawn(move |_| {
                // The loop below waits for every piece, so it must also hear of one that panics.
                let files = catch_unwind(AssertUnwindSafe(|| {
                    paths.iter().map(read).collect::<Vec<_>>()
                }));
                _ = done.send((piece, files));
            });
            Some(())
        };
        let in_pool = PIECES_PER_THREAD * rayon::current_num_threads();
        let mut running = std::iter::from_fn(&mut start_piece).take(in_pool).count();
        while running > 0
            && let Ok((piece, files)) = results.recv()
        {
            running -= 1;
            running += usize::from(start_piece().is_some());
            for (file, parsed) in files.unwrap_or_else(|panic| resume_unwind(panic)) {
                files_by_piece[piece].push(file);
                parsed_files.extend(parsed);
            }
            if parsed_files.len() >= FILES_PER_BATCH {
                on_parsed(std::mem::take(&mut parsed_files));
            }
        }
    });
    if !parsed_files.is_empty() {
        on_parsed(parsed_files);
    }

    let mut sources = ReadSources {
        rows: Vec::with_capacity(paths.len()),
        linked: Vec::new(),
        has_symbols: false,
    };
    for (rows, has_symbols, linked) in files_by_piece.into_iter().flatten() {
        sources.rows.push(rows);
        sources.linked.extend(linked);
        sources.has_symbols |= has_symbols;
    }
    sources
}

/// Returns the facts of a file, and once more as stored if it had to be parsed.
fn facts_of_source(
    workspace_root: &Path,
    path: &str,
    source: &str,
    unchanged_facts: &HashMap<String, Vec<u8>>,
) -> Option<(SourceFacts, Option<SourceFactsRecord>)> {
    let absolute_path = workspace_root.join(path);
    let language = SymbolLanguage::from_path(&absolute_path)?;
    // Only relations from PHP and Blade files name symbols by id, and all of them lead to PHP.
    let identity_path =
        matches!(language, SymbolLanguage::Php | SymbolLanguage::Blade).then(|| Path::new(path));
    if let Some(facts) = unchanged_facts
        .get(path)
        .and_then(|facts| SourceFacts::decode(facts, language, &absolute_path, identity_path))
    {
        return Some((facts, None));
    }
    let facts = SourceFacts::extract(language, &absolute_path, identity_path, source).ok()?;
    let parsed = facts.encode().ok().map(|encoded| SourceFactsRecord {
        path: path.to_owned(),
        // The file may have changed since the manifest was built, so the key names what was parsed.
        content_key: source_facts_key(&blake3::hash(source.as_bytes()).to_hex()),
        facts: encoded,
    });
    Some((facts, parsed))
}

fn linked_source(path: &str, facts: Option<SourceFacts>) -> Option<LinkedSource> {
    let SourceFacts {
        symbols, evidence, ..
    } = facts?;
    Some(LinkedSource {
        path: path.to_owned(),
        symbols,
        evidence: evidence?,
    })
}

/// Adds the relations of PHP and Blade files that follow from their symbols, and returns whether
/// there are any.
pub(super) fn push_symbol_relations(
    mut linked: Vec<LinkedSource>,
    path_witness: &[StoredPathWitnessProjection],
    path_relations: &mut Vec<PathRelationProjection>,
) -> bool {
    // The first of several symbols with the same name wins, so the files need a fixed order.
    linked.sort_by(|left, right| left.path.cmp(&right.path));
    let witness_by_path = path_witness
        .iter()
        .map(|projection| (projection.path.as_str(), projection))
        .collect::<HashMap<_, _>>();
    let mut symbols = Vec::new();
    // The file that declares each symbol.
    let mut witness_by_symbol = Vec::new();
    let mut php_evidence = Vec::new();
    let mut blade_evidence = Vec::new();
    for source in linked {
        let Some(witness) = witness_by_path.get(source.path.as_str()).copied() else {
            continue;
        };
        symbols.extend(source.symbols);
        witness_by_symbol.resize(symbols.len(), witness);
        match source.evidence {
            SourceEvidence::Php(evidence) => php_evidence.push(evidence),
            SourceEvidence::Blade(evidence) => blade_evidence.push(evidence),
        }
    }
    if symbols.is_empty() {
        return false;
    }
    let symbol_index_by_stable_id = symbols
        .iter()
        .enumerate()
        .map(|(index, symbol)| (symbol.stable_id.clone(), index))
        .collect::<BTreeMap<_, _>>();

    let mut canonical_names = BTreeMap::new();
    for evidence in &mut php_evidence {
        canonical_names.extend(std::mem::take(&mut evidence.canonical_names_by_stable_id));
    }
    let mut symbol_indices_by_canonical_name = BTreeMap::<String, Vec<usize>>::new();
    let mut symbol_indices_by_lower_canonical_name = BTreeMap::<String, Vec<usize>>::new();
    for (stable_id, canonical_name) in canonical_names {
        let Some(index) = symbol_index_by_stable_id.get(&stable_id).copied() else {
            continue;
        };
        symbol_indices_by_lower_canonical_name
            .entry(canonical_name.to_ascii_lowercase())
            .or_default()
            .push(index);
        symbol_indices_by_canonical_name
            .entry(canonical_name)
            .or_default()
            .push(index);
    }

    let relations_before = path_relations.len();
    let mut push_edges = |edges: Vec<(usize, usize, RelationKind)>| {
        for (source, target, relation) in edges {
            let (src, dst) = (witness_by_symbol[source], witness_by_symbol[target]);
            if src.path != dst.path {
                path_relations.push(symbol_relation(
                    (&symbols[source], src),
                    (&symbols[target], dst),
                    relation,
                ));
            }
        }
    };
    for evidence in &php_evidence {
        push_edges(resolve_php_target_evidence_edges(
            &symbols,
            |id| symbol_index_by_stable_id.get(id).copied(),
            &symbol_indices_by_canonical_name,
            &symbol_indices_by_lower_canonical_name,
            evidence,
        ));
    }
    if !blade_evidence.is_empty() {
        let symbol_indices_by_name = php_symbol_indices_by_name(&symbols);
        let symbol_indices_by_lower_name = php_symbol_indices_by_lower_name(&symbols);
        for evidence in &blade_evidence {
            push_edges(resolve_blade_relation_evidence_edges(
                &symbols,
                |id| symbol_index_by_stable_id.get(id).copied(),
                &symbol_indices_by_name,
                &symbol_indices_by_lower_name,
                evidence,
            ));
        }
    }
    path_relations.len() > relations_before
}

/// Parses the PHP and Blade files among `paths` and adds the relations between them.
pub(crate) fn augment_path_relation_projection_records_with_ast_relation_evidence(
    workspace_root: &Path,
    paths: &[String],
    path_witness: &[StoredPathWitnessProjection],
    path_relations: &mut Vec<PathRelationProjection>,
) {
    let linked = paths
        .par_iter()
        .with_max_len(8)
        .filter(|path| {
            matches!(
                SymbolLanguage::from_path(Path::new(path)),
                Some(SymbolLanguage::Php | SymbolLanguage::Blade)
            )
        })
        .filter_map(|path| {
            let source = fs::read_to_string(workspace_root.join(path)).ok()?;
            let (facts, _) = facts_of_source(workspace_root, path, &source, &HashMap::new())?;
            linked_source(path, Some(facts))
        })
        .collect::<Vec<_>>();
    push_symbol_relations(linked, path_witness, path_relations);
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

fn symbol_relation(
    (source, src): (&SymbolDefinition, &StoredPathWitnessProjection),
    (target, dst): (&SymbolDefinition, &StoredPathWitnessProjection),
    relation: RelationKind,
) -> PathRelationProjection {
    PathRelationProjection {
        src_path: src.path.clone(),
        dst_path: dst.path.clone(),
        relation_kind: relation.as_str().to_owned(),
        evidence_source: RETRIEVAL_PROJECTION_INPUT_MODE_AST.to_owned(),
        src_symbol_id: Some(source.stable_id.clone()),
        dst_symbol_id: Some(target.stable_id.clone()),
        src_family_bits: family_bits_for_projection(src),
        dst_family_bits: family_bits_for_projection(dst),
        shared_terms: symbol_projection_terms(&target.name),
        score_hint: ast_relation_score_hint(relation),
    }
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
