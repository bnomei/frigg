//! What parsing the files of a repository adds to its projections.
//!
//! One pass reads every file and builds the rows that follow from it alone. PHP and Blade files also
//! relate to each other through symbols, which are resolved once all of them are read.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::path::Path;
use std::sync::mpsc;

use rayon::prelude::*;

use crate::graph::RelationKind;
use crate::indexer::{
    SourceEvidence, SourceFacts, StableSymbolId, SymbolDefinition, SymbolKind, SymbolsByFullName,
    SymbolsByName, order_by_name, source_facts_key,
};
use crate::languages::{
    SymbolLanguage, resolve_blade_relation_evidence_edges, resolve_php_target_evidence_edges,
};
use crate::storage::{
    LinkNames, PathAnchorSketchProjection, PathRelationProjection, PathSurfaceTermProjection,
    SourceFactsRecord,
};

use super::super::path_witness_projection::StoredPathWitnessProjection;
use super::super::path_witness_projection::family_bits_for_projection;
use super::file_rows::{FileRows, build_file_rows};
use super::normalize::MAX_ANCHOR_SKETCHES_PER_PATH;
use super::{RETRIEVAL_PROJECTION_INPUT_MODE_AST, Sources};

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

/// What an index run knows about the files before it reads them.
#[derive(Default)]
pub(crate) struct KnownFiles<'a> {
    /// Hash of the content of each file in the file list.
    pub(crate) hashes: HashMap<&'a str, &'a str>,
    /// Stored parse results. Each one is used only for the text that it came from.
    pub(crate) facts: HashMap<String, SourceFactsRecord>,
}

/// What reading files yields.
pub(super) struct ReadSources {
    pub(super) rows: Vec<FileRows>,
    pub(super) linked: Vec<LinkedSource>,
    /// Files that no longer had the text of the file list.
    pub(super) outdated_paths: Vec<String>,
}

/// Whether a file can have relations that follow from its symbols.
pub(crate) fn has_symbol_relations(path: &str) -> bool {
    matches!(
        SymbolLanguage::from_path(Path::new(path)),
        Some(SymbolLanguage::Php | SymbolLanguage::Blade)
    )
}

/// Reads `paths` and builds their rows from the text that it parses, so both are always of the same
/// version of a file. The facts of the files that it parsed go to `on_parsed` in batches.
pub(super) fn read_sources(
    workspace_root: &Path,
    paths: &[String],
    known: &KnownFiles<'_>,
    mut on_parsed: impl FnMut(Vec<(SourceFactsRecord, LinkNames)>),
) -> ReadSources {
    let read = |path: &String| {
        let text = fs::read(workspace_root.join(path)).ok();
        let hash = text.as_deref().map(|text| blake3::hash(text).to_hex());
        let is_outdated = hash.as_deref() != known.hashes.get(path.as_str()).copied();
        let source = text.and_then(|text| String::from_utf8(text).ok());
        let (facts, parsed) = source
            .as_deref()
            .zip(hash.as_deref())
            .and_then(|(source, hash)| {
                let content_key = source_facts_key(hash);
                match stored_facts(workspace_root, path, &content_key, known) {
                    Some(facts) => Some((facts, None)),
                    None => {
                        let facts = parse_facts(workspace_root, path, source)?;
                        let parsed = facts.encode().ok().map(|encoded| {
                            let record = SourceFactsRecord {
                                path: path.clone(),
                                content_key,
                                facts: encoded,
                            };
                            (record, link_names(&facts))
                        });
                        Some((facts, parsed))
                    }
                }
            })
            .unzip();
        let symbols = facts.as_ref().map_or(&[][..], |facts| &facts.symbols);
        let rows = build_file_rows(path, source.as_deref(), symbols, &[]);
        let outdated_path = is_outdated.then(|| path.clone());
        let read = (rows, outdated_path, linked_source(path, facts));
        (read, parsed.flatten())
    };
    let mut parsed_files = Vec::new();
    let files = in_pieces(paths, read, |parsed| {
        parsed_files.extend(parsed);
        if parsed_files.len() >= FILES_PER_BATCH {
            on_parsed(std::mem::take(&mut parsed_files));
        }
    });
    if !parsed_files.is_empty() {
        on_parsed(parsed_files);
    }

    let mut sources = ReadSources {
        rows: Vec::with_capacity(paths.len()),
        linked: Vec::new(),
        outdated_paths: Vec::new(),
    };
    for (rows, outdated_path, linked) in files {
        sources.rows.push(rows);
        sources.outdated_paths.extend(outdated_path);
        sources.linked.extend(linked);
    }
    sources
}

/// Links of the files among `paths` that have stored facts of their current content.
pub(super) fn stored_links(
    workspace_root: &Path,
    paths: &[String],
    known: &KnownFiles<'_>,
) -> Vec<LinkedSource> {
    let links = |path: &String| {
        let content_key = source_facts_key(known.hashes.get(path.as_str())?);
        linked_source(
            path,
            stored_facts(workspace_root, path, &content_key, known),
        )
    };
    in_pieces(paths, |path| (links(path), None::<()>), |_| ())
        .into_iter()
        .flatten()
        .collect()
}

/// Does `work` for each path and returns the first part of the results in their order. The second
/// parts go to `on_done` as soon as they are there.
///
/// Keeps only a few pieces of work in the thread pool, so that other requests get their turn after
/// them. It waits for them, so it must not run on a thread of the pool.
fn in_pieces<T: Send, D: Send>(
    paths: &[String],
    work: impl Fn(&String) -> (T, Option<D>) + Sync,
    mut on_done: impl FnMut(Vec<D>),
) -> Vec<T> {
    debug_assert!(rayon::current_thread_index().is_none());
    let work = &work;
    let mut pieces = paths.chunks(FILES_PER_PIECE).enumerate();
    let mut results_by_piece = Vec::new();
    results_by_piece.resize_with(pieces.len(), Vec::new);
    let (done, results) = mpsc::channel();
    rayon::in_place_scope(|scope| {
        let mut start_piece = || {
            let (piece, paths) = pieces.next()?;
            let done = done.clone();
            scope.spawn(move |_| {
                // The loop below waits for every piece, so it must also hear of one that panics.
                let results = catch_unwind(AssertUnwindSafe(|| {
                    paths.iter().map(work).collect::<Vec<_>>()
                }));
                _ = done.send((piece, results));
            });
            Some(())
        };
        let in_pool = PIECES_PER_THREAD * rayon::current_num_threads();
        let mut running = std::iter::from_fn(&mut start_piece).take(in_pool).count();
        while running > 0
            && let Ok((piece, results)) = results.recv()
        {
            running -= 1;
            running += usize::from(start_piece().is_some());
            let results = results.unwrap_or_else(|panic| resume_unwind(panic));
            let (first, second) = results.into_iter().unzip::<_, _, Vec<_>, Vec<_>>();
            results_by_piece[piece] = first;
            on_done(second.into_iter().flatten().collect());
        }
    });
    results_by_piece.into_iter().flatten().collect()
}

/// Only relations from PHP and Blade files name symbols by id, and all of them lead to PHP.
fn identity_path(path: &str) -> Option<&Path> {
    has_symbol_relations(path).then(|| Path::new(path))
}

fn stored_facts(
    workspace_root: &Path,
    path: &str,
    content_key: &str,
    known: &KnownFiles<'_>,
) -> Option<SourceFacts> {
    let record = known.facts.get(path)?;
    if record.content_key != content_key {
        return None;
    }
    decode_facts(workspace_root, record)
}

fn decode_facts(workspace_root: &Path, record: &SourceFactsRecord) -> Option<SourceFacts> {
    let path = workspace_root.join(&record.path);
    let language = SymbolLanguage::from_path(&path)?;
    SourceFacts::decode(&record.facts, language, &path, identity_path(&record.path))
}

/// Returns `None` for files that are not parsed.
fn parse_facts(workspace_root: &Path, path: &str, source: &str) -> Option<SourceFacts> {
    let absolute_path = workspace_root.join(path);
    let language = SymbolLanguage::from_path(&absolute_path)?;
    let facts = SourceFacts::extract(language, &absolute_path, identity_path(path), source);
    // Stored as well, so the next run does not try again.
    Some(facts.unwrap_or(SourceFacts {
        symbols: Vec::new(),
        evidence: None,
        parser_gave_up: true,
    }))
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

/// Hash of a name that consists of `parts`, without regard to ASCII case (FNV-1a).
fn name_hash(parts: &[&str]) -> u32 {
    let bytes = parts.iter().flat_map(|part| part.bytes());
    bytes.fold(0x811c_9dc5, |hash, byte| {
        (hash ^ u32::from(byte.to_ascii_lowercase())).wrapping_mul(0x0100_0193)
    })
}

/// Files find the symbols of others by full name. Blade files refer only to PHP namespaces, and the full
/// name of a namespace is its name.
fn link_names(facts: &SourceFacts) -> LinkNames {
    let mut names = LinkNames::default();
    match &facts.evidence {
        Some(SourceEvidence::Php(evidence)) => {
            let full_names = evidence.canonical_names_by_stable_id.values();
            names
                .declared
                .extend(full_names.map(|name| name_hash(&[name])));
            for target in &evidence.target_evidence {
                let name = target.target_canonical_name.as_str();
                names.used.push(name_hash(&[name]));
                let member = target.target_member_name.as_deref();
                let member = member.map(|member| name_hash(&[name, "::", member]));
                names.used.extend(member);
            }
        }
        Some(SourceEvidence::Blade(evidence)) => {
            let relations = evidence.relations.iter();
            let hashes = relations.map(|relation| name_hash(&[&relation.target_name]));
            names.used.extend(hashes);
        }
        None => {}
    }
    for hashes in [&mut names.declared, &mut names.used] {
        hashes.sort_unstable();
        hashes.dedup();
    }
    names
}

/// The names and references of a file. Its relations and those of other files to it follow from
/// nothing else, so they stay when an edit keeps these.
#[derive(PartialEq, Eq)]
struct Links<'a> {
    /// Kind, name and canonical name of the symbols, in their order in the file.
    symbols: Vec<(SymbolKind, &'a str, Option<&'a str>)>,
    /// Position of the symbol that refers, and the name, member and kind that it refers to.
    references: BTreeSet<(usize, &'a str, Option<&'a str>, Option<SymbolKind>)>,
}

impl<'a> Links<'a> {
    fn of(source: &'a LinkedSource) -> Self {
        let canonical_names = match &source.evidence {
            SourceEvidence::Php(evidence) => Some(&evidence.canonical_names_by_stable_id),
            SourceEvidence::Blade(_) => None,
        };
        let canonical_name = |id: &StableSymbolId| {
            canonical_names.and_then(|names| names.get(id).map(String::as_str))
        };
        let symbols = source.symbols.iter().map(|symbol| {
            let canonical_name = canonical_name(&symbol.stable_id);
            (symbol.kind, symbol.name.as_str(), canonical_name)
        });
        let positions = source.symbols.iter().enumerate();
        let positions = positions
            .map(|(position, symbol)| (symbol.stable_id, position))
            .collect::<HashMap<_, _>>();
        let position = |owner: &Option<StableSymbolId>| positions.get(owner.as_ref()?).copied();
        let references = match &source.evidence {
            SourceEvidence::Php(evidence) => (evidence.target_evidence.iter())
                .filter_map(|target| {
                    let name = target.target_canonical_name.as_str();
                    let member = target.target_member_name.as_deref();
                    Some((position(&target.owner_symbol_id)?, name, member, None))
                })
                .collect(),
            SourceEvidence::Blade(evidence) => (evidence.relations.iter())
                .filter_map(|relation| {
                    let name = relation.target_name.as_str();
                    let kind = Some(relation.target_symbol_kind);
                    Some((position(&relation.owner_symbol_id)?, name, None, kind))
                })
                .collect(),
        };
        Self {
            symbols: symbols.collect(),
            references,
        }
    }
}

/// PHP and Blade files with other names or references than before.
#[derive(Default)]
pub(crate) struct ChangedLinks {
    pub(crate) files: BTreeSet<String>,
    /// Names that a file declares now and did not before, or the other way around.
    pub(crate) declared: HashSet<u32>,
    /// All names that the files refer to now.
    pub(crate) used: HashSet<u32>,
}

/// Finds the files among `paths` with other names or references than `earlier_facts` say.
///
/// Returns `None` if a file has no earlier facts, or no longer has the text of the file list: it can
/// get that text back before its rows are built.
pub(crate) fn changed_links(
    workspace_root: &Path,
    paths: &[String],
    hashes: &HashMap<&str, &str>,
    earlier_facts: &HashMap<String, SourceFactsRecord>,
) -> Option<ChangedLinks> {
    let compare = |path: &String| {
        if !has_symbol_relations(path) {
            return Some(None);
        }
        let earlier = decode_facts(workspace_root, earlier_facts.get(path)?)?;
        let source = fs::read_to_string(workspace_root.join(path)).ok()?;
        let hash = blake3::hash(source.as_bytes()).to_hex();
        if hashes.get(path.as_str()) != Some(&hash.as_str()) {
            return None;
        }
        let current = parse_facts(workspace_root, path, &source)?;
        let used = link_names(&current).used;
        let [earlier, current] = [earlier, current].map(|facts| linked_source(path, Some(facts)));
        let [earlier, current] = [&earlier, &current].map(|source| source.as_ref().map(Links::of));
        if earlier == current {
            return Some(None);
        }
        let mut more_than_before = BTreeMap::<_, isize>::new();
        for (links, count) in [(earlier, -1), (current, 1)] {
            for symbol in links.into_iter().flat_map(|links| links.symbols) {
                *more_than_before.entry(symbol).or_default() += count;
            }
        }
        let declared = more_than_before
            .into_iter()
            .filter(|(_, count)| *count != 0)
            .filter_map(|((_, _, full_name), _)| Some(name_hash(&[full_name?])))
            .collect::<Vec<_>>();
        Some(Some((path.clone(), declared, used)))
    };
    let mut changed = ChangedLinks::default();
    for links in in_pieces(paths, |path| (compare(path), None::<()>), |_| ()) {
        if let Some((path, declared, used)) = links? {
            changed.files.insert(path);
            changed.declared.extend(declared);
            changed.used.extend(used);
        }
    }
    Some(changed)
}

/// Adds the relations from `sources` that follow from the symbols of PHP and Blade files.
///
/// `linked` has these files and all that declare a name they refer to.
pub(super) fn push_symbol_relations(
    mut linked: Vec<LinkedSource>,
    sources: Sources<'_>,
    path_witness: &[StoredPathWitnessProjection],
    path_relations: &mut Vec<PathRelationProjection>,
) {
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
        let is_source = sources.contains(&source.path);
        match source.evidence {
            SourceEvidence::Php(evidence) => php_evidence.push((is_source, evidence)),
            SourceEvidence::Blade(evidence) if is_source => blade_evidence.push(evidence),
            SourceEvidence::Blade(_) => {}
        }
    }
    if symbols.is_empty() {
        return;
    }
    let symbol_index_by_stable_id = symbols
        .iter()
        .enumerate()
        .map(|(index, symbol)| (symbol.stable_id, index))
        .collect::<BTreeMap<_, _>>();

    let mut full_names = vec![None; symbols.len()];
    for (_, evidence) in &mut php_evidence {
        for (stable_id, full_name) in std::mem::take(&mut evidence.canonical_names_by_stable_id) {
            if let Some(position) = symbol_index_by_stable_id.get(&stable_id) {
                full_names[*position] = Some(full_name.into_boxed_str());
            }
        }
    }
    let named = (0..symbols.len()).filter(|position| full_names[*position].is_some());
    let positions_by_full_name = order_by_name(full_names.as_slice(), named);
    let symbols_by_full_name = SymbolsByFullName::new(&full_names, &positions_by_full_name);

    let (symbols, witness_by_symbol) = (symbols.as_slice(), witness_by_symbol.as_slice());
    let relations = |edges: Vec<(usize, usize, RelationKind)>| {
        edges
            .into_iter()
            .filter_map(move |(source, target, relation)| {
                let (src, dst) = (witness_by_symbol[source], witness_by_symbol[target]);
                let is_other_file = src.path != dst.path;
                is_other_file.then(|| symbol_relation(src, (&symbols[target], dst), relation))
            })
    };
    php_evidence.retain(|(is_source, _)| *is_source);
    path_relations.par_extend(php_evidence.par_iter().flat_map_iter(|(_, evidence)| {
        relations(resolve_php_target_evidence_edges(
            symbols,
            |id| symbol_index_by_stable_id.get(&id).copied(),
            symbols_by_full_name,
            evidence,
        ))
    }));
    if !blade_evidence.is_empty() {
        let php_symbols = (0..symbols.len())
            .filter(|position| symbols[*position].language == SymbolLanguage::Php);
        let positions_by_name = order_by_name(symbols, php_symbols);
        let symbols_by_name = SymbolsByName::new(symbols, &positions_by_name);
        path_relations.par_extend(blade_evidence.par_iter().flat_map_iter(|evidence| {
            relations(resolve_blade_relation_evidence_edges(
                symbols,
                |id| symbol_index_by_stable_id.get(&id).copied(),
                symbols_by_name,
                evidence,
            ))
        }));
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

fn symbol_relation(
    src: &StoredPathWitnessProjection,
    (target, dst): (&SymbolDefinition, &StoredPathWitnessProjection),
    relation: RelationKind,
) -> PathRelationProjection {
    PathRelationProjection {
        src_path: src.path.clone(),
        dst_path: dst.path.clone(),
        relation_kind: relation.as_str().to_owned(),
        evidence_source: RETRIEVAL_PROJECTION_INPUT_MODE_AST.to_owned(),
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
