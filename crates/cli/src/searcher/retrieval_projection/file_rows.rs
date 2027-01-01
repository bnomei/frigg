//! File-local projection builder shared by indexing and live changed-file lookup.

use std::path::Path;

use regex::bytes::{Regex, RegexBuilder};

use crate::indexer::{
    StoredSourceFacts, SymbolDefinition, extract_symbols_from_source_with_identity_path,
};
use crate::languages::SymbolLanguage;
use crate::storage::{PathAnchorSketchProjection, PathSurfaceTermProjection};
use crate::workspace_file;

use super::super::overlay_projection::StoredEntrypointSurfaceProjection;
use super::super::path_witness_projection::StoredPathWitnessProjection;
use super::builders::{line_anchors, surface_terms_of_path};
use super::normalize::normalize_anchor_sketches_of_one_file;

/// Surface terms and anchor sketches independent of cross-file relations.
#[derive(Debug)]
pub(crate) struct FileRows {
    pub(crate) surface_terms: PathSurfaceTermProjection,
    pub(crate) anchors: Vec<PathAnchorSketchProjection>,
    /// Names of all symbols that the file defines. Index runs leave them out.
    pub(crate) symbol_names: Vec<String>,
}

/// Conservative prefilter for [`read_file_rows`]. `pattern` must cover `words`; false positives
/// cost a parse, but false negatives would suppress live matches.
pub(crate) fn file_may_have_terms(
    workspace_root: &Path,
    path: &str,
    words: &[&str],
    pattern: &Regex,
) -> bool {
    let has_word = |terms: PathSurfaceTermProjection| {
        words.iter().any(|word| {
            terms.term_weights.contains_key(*word)
                || terms.exact_terms.iter().any(|term| term == word)
        })
    };
    let absolute_path = workspace_root.join(path);
    // Blade view names can contain path words suppressed by ordinary path tokenization.
    pattern.is_match(path.as_bytes())
        || has_word(terms_of_path(&StoredPathWitnessProjection::from_path(path)))
        || SymbolLanguage::from_path(&absolute_path).is_some()
            && (words.iter().any(|word| super::ast::is_kind_term(word))
                || workspace_file::read(workspace_root, &absolute_path)
                    .is_ok_and(|source| pattern.is_match(&source)))
}

/// Match normalized query terms against source spelling for [`file_may_have_terms`].
pub(crate) fn words_in_any_case(words: &[&str]) -> Option<Regex> {
    let words = words.iter().map(|word| regex::escape(word));
    RegexBuilder::new(&words.collect::<Vec<_>>().join("|"))
        .unicode(false)
        .case_insensitive(true)
        .build()
        .ok()
}

fn terms_of_path(path_witness: &StoredPathWitnessProjection) -> PathSurfaceTermProjection {
    let entrypoint = StoredEntrypointSurfaceProjection::from_path(path_witness.path());
    surface_terms_of_path(path_witness, entrypoint.as_ref())
}

/// Parse inline: other requests can occupy all Rayon workers waiting for this file's rows.
pub(crate) fn read_file_rows(
    workspace_root: &Path,
    path: &str,
    scip_anchors: &[PathAnchorSketchProjection],
    kept: Option<&StoredSourceFacts>,
) -> FileRows {
    let absolute_path = workspace_root.join(path);
    let source = workspace_file::read_to_string(workspace_root, &absolute_path).ok();
    let symbols = source
        .as_deref()
        .zip(SymbolLanguage::from_path(&absolute_path))
        .and_then(|(source, language)| {
            // An editor may have replaced the file since the list of changes was made. The
            // symbols and the line anchors must come from the same bytes.
            if let Some(kept) = kept
                && let Some(facts) =
                    kept.stored(&absolute_path, path, &blake3::hash(source.as_bytes()))
                && !facts.parser_gave_up
            {
                return Some(facts.symbols);
            }
            extract_symbols_from_source_with_identity_path(
                language,
                &absolute_path,
                Path::new(path),
                source,
            )
            .ok()
        })
        .unwrap_or_default();
    let rows = build_file_rows(path, source.as_deref(), &symbols, scip_anchors);
    let symbol_names = symbols.into_iter().map(|symbol| symbol.name).collect();
    FileRows {
        symbol_names,
        ..rows
    }
}

/// Without source text, skip line anchors but still include any supplied symbols
/// and SCIP anchors. Only path and symbol evidence contribute surface terms.
pub(super) fn build_file_rows(
    path: &str,
    source: Option<&str>,
    symbols: &[SymbolDefinition],
    scip_anchors: &[PathAnchorSketchProjection],
) -> FileRows {
    let path_witness = StoredPathWitnessProjection::from_path(path);
    let mut surface_terms = terms_of_path(&path_witness);
    let mut anchors = source
        .map(|source| line_anchors(&path_witness, &surface_terms, source))
        .unwrap_or_default();
    anchors.extend(super::ast::apply_symbol_terms(
        symbols,
        &path_witness,
        &mut surface_terms,
    ));
    anchors.extend_from_slice(scip_anchors);
    normalize_anchor_sketches_of_one_file(&mut anchors);
    FileRows {
        surface_terms,
        anchors,
        symbol_names: Vec::new(),
    }
}
