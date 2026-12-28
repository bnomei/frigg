//! Rows that follow from the path and the content of one file.

use std::fs;
use std::path::Path;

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

/// What an index run would store about one file, relations to other files aside.
#[derive(Debug)]
pub(crate) struct FileRows {
    pub(crate) path_witness: StoredPathWitnessProjection,
    pub(crate) surface_terms: PathSurfaceTermProjection,
    pub(crate) anchors: Vec<PathAnchorSketchProjection>,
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
    let entrypoint = StoredEntrypointSurfaceProjection::from_path(path);
    let mut surface_terms = build_path_surface_term_projection_records(
        std::slice::from_ref(&path_witness),
        entrypoint.as_slice(),
    )
    .pop()?;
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
        path_witness,
        surface_terms,
        anchors,
    })
}
