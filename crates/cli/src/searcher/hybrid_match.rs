//! Classify hybrid matches for MCP navigation hints. A path can be a useful pivot
//! independently of language support for document symbols or definition lookup.
//! These hints do not check whether a particular symbol resolves.

use std::path::Path;

use crate::domain::{PathClass, SourceClass};
use crate::languages::{LanguageCapability, supported_language_for_path};

use super::path_witness_projection::{self, StoredPathFacts, StoredPathWitnessProjection};
use super::surfaces::is_repo_metadata_path;

/// Path-derived evidence exposed with a hybrid match.
pub(crate) struct HybridMatchPathFacts {
    pub(crate) path_class: PathClass,
    pub(crate) source_class: SourceClass,
    pub(crate) surface_families: Vec<String>,
    pub(crate) is_live_navigation_pivot: bool,
}

/// Prefer stored classifications; derive path facts live only for missing projections.
pub(crate) fn hybrid_match_path_facts(
    path: &str,
    stored: &StoredPathFacts,
) -> HybridMatchPathFacts {
    let computed;
    let projection = match stored.get(path) {
        Some(projection) => projection,
        None => {
            computed = StoredPathWitnessProjection::from_path(path);
            &computed
        }
    };
    HybridMatchPathFacts {
        path_class: projection.path_class,
        source_class: projection.source_class,
        surface_families: surface_family_names(projection),
        is_live_navigation_pivot: !projection.flags.is_frontend_runtime_noise
            && matches!(
                projection.source_class,
                SourceClass::Runtime | SourceClass::Support | SourceClass::Tests
            )
            && !is_repo_metadata_path(path),
    }
}

fn surface_family_names(projection: &StoredPathWitnessProjection) -> Vec<String> {
    path_witness_projection::generic_surface_families_for_projection(projection)
        .into_iter()
        .map(|family| {
            match family {
                path_witness_projection::GenericWitnessSurfaceFamily::Runtime => "runtime",
                path_witness_projection::GenericWitnessSurfaceFamily::Tests => "tests",
                path_witness_projection::GenericWitnessSurfaceFamily::PackageSurface => {
                    "package_surface"
                }
                path_witness_projection::GenericWitnessSurfaceFamily::BuildConfig => "build_config",
                path_witness_projection::GenericWitnessSurfaceFamily::Entrypoint => "entrypoint",
                path_witness_projection::GenericWitnessSurfaceFamily::WorkspaceConfig => {
                    "workspace_config"
                }
            }
            .to_owned()
        })
        .collect()
}

pub(crate) fn hybrid_match_document_symbols_supported(path: &str) -> bool {
    supported_language_for_path(Path::new(path), LanguageCapability::DocumentSymbols).is_some()
}

pub(crate) fn hybrid_match_definition_navigation_supported(path: &str) -> bool {
    supported_language_for_path(Path::new(path), LanguageCapability::SymbolCorpus).is_some()
}
