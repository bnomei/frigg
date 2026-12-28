//! Rows that follow from the path and the content of one file.

use std::fs;
use std::path::Path;

use regex::bytes::{Regex, RegexBuilder};

use crate::indexer::extract_symbols_from_source_with_identity_path;
use crate::languages::SymbolLanguage;
use crate::storage::{PathAnchorSketchProjection, PathSurfaceTermProjection};

use super::super::overlay_projection::StoredEntrypointSurfaceProjection;
use super::super::path_witness_projection::StoredPathWitnessProjection;
use super::builders::{
    build_path_anchor_sketch_projection_records_for_path,
    build_path_surface_term_projection_records,
};
use super::normalize::{normalize_anchor_sketches_of_one_file, normalize_surface_terms};

/// What an index run would store about the content of one file, relations to other files aside.
#[derive(Debug)]
pub(crate) struct FileRows {
    pub(crate) surface_terms: PathSurfaceTermProjection,
    pub(crate) anchors: Vec<PathAnchorSketchProjection>,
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
        || terms_of_path(&StoredPathWitnessProjection::from_path(path)).is_some_and(has_word)
        || SymbolLanguage::from_path(&absolute_path).is_some()
            && (words.iter().any(|word| super::ast::is_kind_term(word))
                || fs::read(&absolute_path).is_ok_and(|source| pattern.is_match(&source)))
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

fn terms_of_path(path_witness: &StoredPathWitnessProjection) -> Option<PathSurfaceTermProjection> {
    let entrypoint = StoredEntrypointSurfaceProjection::from_path(&path_witness.path);
    build_path_surface_term_projection_records(
        std::slice::from_ref(path_witness),
        entrypoint.as_slice(),
    )
    .pop()
}

/// Reads and parses a file on the calling thread.
///
/// Questions wait for files that another question reads. If this handed work to rayon, all of its
/// workers could be waiting, and nobody would do that work.
pub(crate) fn read_file_rows(
    workspace_root: &Path,
    path: &str,
    scip_anchors: &[PathAnchorSketchProjection],
) -> Option<FileRows> {
    let path_witness = StoredPathWitnessProjection::from_path(path);
    let mut surface_terms = terms_of_path(&path_witness)?;
    let mut anchors = build_path_anchor_sketch_projection_records_for_path(
        workspace_root,
        &path_witness,
        &surface_terms,
    )
    .unwrap_or_default();

    let absolute_path = workspace_root.join(path);
    if let Some(language) = SymbolLanguage::from_path(&absolute_path)
        && let Ok(source) = fs::read_to_string(&absolute_path)
        && let Ok(symbols) = extract_symbols_from_source_with_identity_path(
            language,
            &absolute_path,
            Path::new(path),
            &source,
        )
    {
        anchors.extend(super::ast::apply_symbol_terms(
            &symbols,
            &path_witness,
            &mut surface_terms,
        ));
    }
    anchors.extend_from_slice(scip_anchors);
    normalize_surface_terms(&mut surface_terms);
    normalize_anchor_sketches_of_one_file(&mut anchors);
    Some(FileRows {
        surface_terms,
        anchors,
    })
}
