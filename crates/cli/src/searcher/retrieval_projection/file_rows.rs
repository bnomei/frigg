//! Rows that follow from the path and the content of one file.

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

/// What an index run stores about the content of one file, relations to other files aside.
#[derive(Debug)]
pub(crate) struct FileRows {
    pub(crate) surface_terms: PathSurfaceTermProjection,
    pub(crate) anchors: Vec<PathAnchorSketchProjection>,
    /// Names of all symbols that the file defines. Index runs leave them out.
    pub(crate) symbol_names: Vec<String>,
}

/// Whether [`read_file_rows`] would find one of `words` among the terms of a file. `pattern` finds
/// the same words in a text. The file is read but not parsed, so the answer can be a wrong yes.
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
    // The view of a Blade file has a name that follows from its path, with words that are too common
    // for the terms of the path.
    pattern.is_match(path.as_bytes())
        || has_word(terms_of_path(&StoredPathWitnessProjection::from_path(path)))
        || SymbolLanguage::from_path(&absolute_path).is_some()
            && (words.iter().any(|word| super::ast::is_kind_term(word))
                || workspace_file::read(workspace_root, &absolute_path)
                    .is_ok_and(|source| pattern.is_match(&source)))
}

/// A pattern for [`file_may_have_terms`]. The words of terms are lower case and stand in the text as
/// they are written there.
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

/// Reads and parses a file on the calling thread.
///
/// Questions wait for files that another question reads. If this handed work to rayon, all of its
/// workers could be waiting, and nobody would do that work.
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

/// Builds the rows of a file. Without `source` they follow from the path alone.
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
