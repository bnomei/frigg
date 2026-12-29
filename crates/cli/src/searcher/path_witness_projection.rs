//! Path-witness retrieval projection encoding and surface-family classification.
//!
//! Classifies repository paths into witness flags and generic surface families that drive
//! path-quality scoring, candidate supplements, and retrieval projection bundle assembly.

use std::borrow::Cow;
use std::path::Path;
use std::sync::{Arc, OnceLock};

use crate::domain::{PathClass, SourceClass};
use crate::path_class::{classify_repository_path, lower_path};
use crate::storage::{FileRow, PathWitnessProjection, ProjectionRows};
use rayon::prelude::*;

use super::policy::SharedPathFacts;
use super::projection_service::Texts;
use super::{
    coverage_subtree_root, hybrid_path_overlap_tokens, hybrid_source_class, is_bench_support_path,
    is_build_config_surface_path, is_ci_workflow_path, is_cli_test_support_path,
    is_entrypoint_build_workflow_path, is_entrypoint_runtime_path, is_example_support_path,
    is_frontend_runtime_noise_path, is_kotlin_android_ui_runtime_surface_path,
    is_laravel_blade_component_path, is_laravel_bootstrap_entrypoint_path,
    is_laravel_command_or_middleware_path, is_laravel_core_provider_path,
    is_laravel_form_action_blade_path, is_laravel_job_or_listener_path,
    is_laravel_layout_blade_view_path, is_laravel_livewire_component_path,
    is_laravel_livewire_view_path, is_laravel_nested_blade_component_path,
    is_laravel_non_livewire_blade_view_path, is_laravel_provider_path, is_laravel_route_path,
    is_laravel_view_component_class_path, is_package_surface_path, is_python_runtime_config_path,
    is_python_test_witness_path, is_runtime_companion_surface_path,
    is_runtime_config_artifact_path, is_scripts_ops_path, is_test_harness_path,
    is_test_support_path, is_workspace_config_surface_path,
};

/// Coarse path-witness surface family used for bitset encoding and family-level boosts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum GenericWitnessSurfaceFamily {
    Runtime,
    Tests,
    PackageSurface,
    BuildConfig,
    Entrypoint,
    WorkspaceConfig,
}

pub(crate) const PATH_WITNESS_PROJECTION_HEURISTIC_VERSION: i64 = 1;
const FAMILY_RUNTIME_BIT: u64 = 1 << 0;
const FAMILY_TESTS_BIT: u64 = 1 << 1;
const FAMILY_PACKAGE_SURFACE_BIT: u64 = 1 << 2;
const FAMILY_BUILD_CONFIG_BIT: u64 = 1 << 3;
const FAMILY_ENTRYPOINT_BIT: u64 = 1 << 4;
const FAMILY_WORKSPACE_CONFIG_BIT: u64 = 1 << 5;

/// Declares the flags of a path. They are stored as one number, with one bit per flag in the order of
/// this list, so a change of the list needs a new [`PATH_WITNESS_PROJECTION_HEURISTIC_VERSION`].
macro_rules! path_witness_projection_flags {
    ($($flag:ident),+ $(,)?) => {
        #[derive(Debug, Clone, PartialEq, Eq, Default)]
        pub(super) struct PathWitnessProjectionFlags {
            $(pub(super) $flag: bool,)+
        }

        impl PathWitnessProjectionFlags {
            pub(super) fn to_bits(&self) -> u64 {
                [$(self.$flag),+]
                    .into_iter()
                    .enumerate()
                    .fold(0, |bits, (position, flag)| bits | (u64::from(flag) << position))
            }

            fn from_bits(bits: u64) -> Self {
                let mut flags = (0..u64::BITS).map(|position| (bits >> position) & 1 == 1);
                Self {
                    $($flag: flags.next().unwrap_or_default(),)+
                }
            }
        }
    };
}

path_witness_projection_flags! {
    is_entrypoint_runtime,
    is_entrypoint_build_workflow,
    is_ci_workflow,
    is_runtime_config_artifact,
    is_package_surface,
    is_build_config_surface,
    is_runtime_companion_surface,
    is_workspace_config_surface,
    is_kotlin_android_ui_runtime_surface,
    is_python_runtime_config,
    is_python_test_witness,
    is_example_support,
    is_bench_support,
    is_cli_test_support,
    is_test_harness,
    is_scripts_ops,
    is_frontend_runtime_noise,
    is_test_support,
    is_laravel_non_livewire_blade_view,
    is_laravel_livewire_view,
    is_laravel_blade_component,
    is_laravel_nested_blade_component,
    is_laravel_form_action_blade,
    is_laravel_livewire_component,
    is_laravel_view_component_class,
    is_laravel_command_or_middleware,
    is_laravel_job_or_listener,
    is_laravel_layout_blade_view,
    is_laravel_route,
    is_laravel_bootstrap_entrypoint,
    is_laravel_core_provider,
    is_laravel_provider,
}

/// In-memory path-witness row: path class, source class, terms, and ecosystem flags for one path.
#[derive(Debug, Clone)]
pub(crate) struct StoredPathWitnessProjection {
    /// All rows of a stored block share this. A row has its path there, then its file stem, its path
    /// terms, and its subtree root if there is one.
    texts: Arc<Texts>,
    first_text: u32,
    term_count: u32,
    has_subtree_root: bool,
    pub(super) path_class: PathClass,
    pub(super) source_class: SourceClass,
    pub(super) flags: PathWitnessProjectionFlags,
    path_facts: OnceLock<SharedPathFacts>,
}

/// Cached projections of the searched repositories, each sorted by path, as a source of path facts.
#[derive(Debug, Clone, Default)]
pub(crate) struct StoredPathFacts(pub(super) Vec<Arc<ProjectionRows<StoredPathWitnessProjection>>>);

impl FileRow for StoredPathWitnessProjection {
    fn path(&self) -> &str {
        self.path()
    }
}

impl StoredPathFacts {
    pub(super) fn get(&self, path: &str) -> Option<&StoredPathWitnessProjection> {
        self.0
            .iter()
            .find_map(|projections| projections.of_file(path))
    }
}

impl StoredPathWitnessProjection {
    pub(super) fn path(&self) -> &str {
        self.texts.get(self.first_text)
    }

    pub(super) fn file_stem(&self) -> &str {
        self.texts.get(self.first_text + 1)
    }

    pub(super) fn path_terms(&self) -> impl ExactSizeIterator<Item = &str> + Clone {
        // An exact size needs a range of `usize`.
        let first = self.first_text as usize + 2;
        let terms = first..first + self.term_count as usize;
        terms.map(|term| self.texts.get(term as u32))
    }

    pub(super) fn subtree_root(&self) -> Option<&str> {
        let root = self.first_text + 2 + self.term_count;
        self.has_subtree_root.then(|| self.texts.get(root))
    }

    /// Facts that follow from the path alone. Classifying a path costs far more than scoring it, so
    /// a cached projection keeps them for the queries after the first.
    pub(super) fn path_facts(&self) -> &SharedPathFacts {
        self.path_facts
            .get_or_init(|| SharedPathFacts::from_path(self.path()))
    }

    pub(super) fn from_path(path: &str) -> Self {
        let rows = decode_path_witness_projection_records(&[build_path_witness_projection(path)]);
        rows.into_iter().next().expect("a row for each path")
    }
}

pub(crate) fn generic_surface_families_for_projection(
    projection: &StoredPathWitnessProjection,
) -> Vec<GenericWitnessSurfaceFamily> {
    generic_surface_families(&projection.flags)
}

fn generic_surface_families(
    flags: &PathWitnessProjectionFlags,
) -> Vec<GenericWitnessSurfaceFamily> {
    let mut families = Vec::new();
    if flags.is_runtime_companion_surface {
        families.push(GenericWitnessSurfaceFamily::Runtime);
    }
    if flags.is_test_support || flags.is_test_harness {
        families.push(GenericWitnessSurfaceFamily::Tests);
    }
    if flags.is_package_surface {
        families.push(GenericWitnessSurfaceFamily::PackageSurface);
    }
    if flags.is_runtime_config_artifact {
        families.push(GenericWitnessSurfaceFamily::BuildConfig);
    }
    if flags.is_build_config_surface || flags.is_entrypoint_build_workflow {
        families.push(GenericWitnessSurfaceFamily::BuildConfig);
    }
    if flags.is_entrypoint_runtime {
        families.push(GenericWitnessSurfaceFamily::Entrypoint);
    }
    if flags.is_workspace_config_surface {
        families.push(GenericWitnessSurfaceFamily::WorkspaceConfig);
    }
    families.sort();
    families.dedup();
    families
}

pub(crate) fn family_bits_for_projection(projection: &StoredPathWitnessProjection) -> u64 {
    family_bits(&projection.flags)
}

fn family_bits(flags: &PathWitnessProjectionFlags) -> u64 {
    generic_surface_families(flags)
        .into_iter()
        .fold(0u64, |bits, family| bits | family_bit(family))
}

#[allow(dead_code)]
pub(crate) fn generic_surface_families_from_bits(bits: u64) -> Vec<GenericWitnessSurfaceFamily> {
    let mut families = Vec::new();
    for family in [
        GenericWitnessSurfaceFamily::Runtime,
        GenericWitnessSurfaceFamily::Tests,
        GenericWitnessSurfaceFamily::PackageSurface,
        GenericWitnessSurfaceFamily::BuildConfig,
        GenericWitnessSurfaceFamily::Entrypoint,
        GenericWitnessSurfaceFamily::WorkspaceConfig,
    ] {
        if bits & family_bit(family) != 0 {
            families.push(family);
        }
    }
    families
}

pub(crate) fn generic_surface_family_from_name(value: &str) -> Option<GenericWitnessSurfaceFamily> {
    match value.trim() {
        "runtime" => Some(GenericWitnessSurfaceFamily::Runtime),
        "tests" => Some(GenericWitnessSurfaceFamily::Tests),
        "package_surface" => Some(GenericWitnessSurfaceFamily::PackageSurface),
        "build_config" => Some(GenericWitnessSurfaceFamily::BuildConfig),
        "entrypoint" => Some(GenericWitnessSurfaceFamily::Entrypoint),
        "workspace_config" => Some(GenericWitnessSurfaceFamily::WorkspaceConfig),
        _ => None,
    }
}

fn build_path_witness_projection(path: &str) -> PathWitnessProjection {
    let flags = build_path_witness_projection_flags(path);
    PathWitnessProjection {
        path: path.to_owned(),
        path_class: classify_repository_path(path),
        source_class: hybrid_source_class(path),
        file_stem: file_stem_for_path(path),
        path_terms: hybrid_path_overlap_tokens(path),
        subtree_root: coverage_subtree_root(path),
        family_bits: family_bits(&flags),
        flag_bits: flags.to_bits(),
        heuristic_version: PATH_WITNESS_PROJECTION_HEURISTIC_VERSION,
    }
}

pub(crate) fn build_path_witness_projection_records_from_paths(
    paths: &[String],
) -> Vec<PathWitnessProjection> {
    let mut rows = paths
        .par_iter()
        .map(|path| build_path_witness_projection(path))
        .collect::<Vec<_>>();
    rows.sort_by(|left, right| left.path.cmp(&right.path));
    rows.dedup_by(|left, right| left.path == right.path);
    rows
}

/// Builds a row of another version again, except for its classes.
fn current_path_witness_projection(
    record: &PathWitnessProjection,
) -> Cow<'_, PathWitnessProjection> {
    if record.heuristic_version == PATH_WITNESS_PROJECTION_HEURISTIC_VERSION
        && !record.file_stem.is_empty()
    {
        return Cow::Borrowed(record);
    }
    Cow::Owned(PathWitnessProjection {
        path_class: record.path_class,
        source_class: record.source_class,
        ..build_path_witness_projection(&record.path)
    })
}

/// Decodes stored rows, which then share their texts. Legacy `Playbooks` source class maps to
/// `Project`.
pub(crate) fn decode_path_witness_projection_records(
    records: &[PathWitnessProjection],
) -> Vec<StoredPathWitnessProjection> {
    let records = records.par_iter().map(current_path_witness_projection);
    let records = records.collect::<Vec<_>>();
    let texts = records.iter().flat_map(|record| {
        let names = [&record.path, &record.file_stem].into_iter();
        names.chain(&record.path_terms).chain(&record.subtree_root)
    });
    let texts = Arc::new(texts.collect::<Texts>());
    let mut next_text = 0;
    let rows = records.iter().map(|record| {
        let row = StoredPathWitnessProjection {
            texts: Arc::clone(&texts),
            first_text: next_text,
            term_count: record.path_terms.len() as u32,
            has_subtree_root: record.subtree_root.is_some(),
            path_class: record.path_class,
            source_class: match record.source_class {
                SourceClass::Playbooks => SourceClass::Project,
                other => other,
            },
            flags: PathWitnessProjectionFlags::from_bits(record.flag_bits),
            path_facts: OnceLock::new(),
        };
        next_text += 2 + row.term_count + u32::from(row.has_subtree_root);
        row
    });
    rows.collect()
}

fn file_stem_for_path(path: &str) -> String {
    Path::new(path)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .map(|stem| stem.trim().to_ascii_lowercase())
        .unwrap_or_default()
}

fn build_path_witness_projection_flags(path: &str) -> PathWitnessProjectionFlags {
    // For the predicates that compare without regard to case, so that each does not convert it again.
    let lower = &*lower_path(path);
    PathWitnessProjectionFlags {
        is_entrypoint_runtime: is_entrypoint_runtime_path(path),
        is_entrypoint_build_workflow: is_entrypoint_build_workflow_path(path),
        is_ci_workflow: is_ci_workflow_path(path),
        is_runtime_config_artifact: is_runtime_config_artifact_path(lower),
        is_package_surface: is_package_surface_path(lower),
        is_build_config_surface: is_build_config_surface_path(lower),
        is_runtime_companion_surface: is_runtime_companion_surface_path(lower),
        is_workspace_config_surface: is_workspace_config_surface_path(lower),
        is_kotlin_android_ui_runtime_surface: is_kotlin_android_ui_runtime_surface_path(path),
        is_python_runtime_config: is_python_runtime_config_path(lower),
        is_python_test_witness: is_python_test_witness_path(lower),
        is_example_support: is_example_support_path(path),
        is_bench_support: is_bench_support_path(path),
        is_cli_test_support: is_cli_test_support_path(lower),
        is_test_harness: is_test_harness_path(lower),
        is_scripts_ops: is_scripts_ops_path(lower),
        is_frontend_runtime_noise: is_frontend_runtime_noise_path(lower),
        is_test_support: is_test_support_path(lower),
        is_laravel_non_livewire_blade_view: is_laravel_non_livewire_blade_view_path(path),
        is_laravel_livewire_view: is_laravel_livewire_view_path(path),
        is_laravel_blade_component: is_laravel_blade_component_path(path),
        is_laravel_nested_blade_component: is_laravel_nested_blade_component_path(path),
        is_laravel_form_action_blade: is_laravel_form_action_blade_path(lower),
        is_laravel_livewire_component: is_laravel_livewire_component_path(path),
        is_laravel_view_component_class: is_laravel_view_component_class_path(path),
        is_laravel_command_or_middleware: is_laravel_command_or_middleware_path(path),
        is_laravel_job_or_listener: is_laravel_job_or_listener_path(path),
        is_laravel_layout_blade_view: is_laravel_layout_blade_view_path(lower),
        is_laravel_route: is_laravel_route_path(path),
        is_laravel_bootstrap_entrypoint: is_laravel_bootstrap_entrypoint_path(path),
        is_laravel_core_provider: is_laravel_core_provider_path(lower),
        is_laravel_provider: is_laravel_provider_path(path),
    }
}

fn family_bit(family: GenericWitnessSurfaceFamily) -> u64 {
    match family {
        GenericWitnessSurfaceFamily::Runtime => FAMILY_RUNTIME_BIT,
        GenericWitnessSurfaceFamily::Tests => FAMILY_TESTS_BIT,
        GenericWitnessSurfaceFamily::PackageSurface => FAMILY_PACKAGE_SURFACE_BIT,
        GenericWitnessSurfaceFamily::BuildConfig => FAMILY_BUILD_CONFIG_BIT,
        GenericWitnessSurfaceFamily::Entrypoint => FAMILY_ENTRYPOINT_BIT,
        GenericWitnessSurfaceFamily::WorkspaceConfig => FAMILY_WORKSPACE_CONFIG_BIT,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::PathWitnessProjection;

    #[test]
    fn stored_path_witness_projections_keep_every_part() {
        let paths = [
            "Makefile",
            "app/Providers/AppServiceProvider.php",
            "packages/editor-ui/src/main.ts",
            "resources/views/layouts/app.blade.php",
            "tests/unit/größe_test.rs",
        ];
        let records = build_path_witness_projection_records_from_paths(&paths.map(str::to_owned));
        let rows = decode_path_witness_projection_records(&records);
        assert_eq!(rows.len(), paths.len());
        for ((row, record), path) in rows.iter().zip(&records).zip(paths) {
            assert_eq!(row.path(), path);
            assert_eq!(row.path_class, record.path_class, "{path}");
            assert_eq!(row.source_class, record.source_class, "{path}");
            assert_eq!(row.file_stem(), record.file_stem, "{path}");
            assert!(row.path_terms().eq(&record.path_terms), "{path}");
            assert_eq!(row.subtree_root(), record.subtree_root.as_deref(), "{path}");
            assert_eq!(row.flags.to_bits(), record.flag_bits, "{path}");
        }
        assert_eq!(rows[0].subtree_root(), None);
        assert_eq!(rows[2].subtree_root(), Some("packages/editor-ui/src"));
    }

    #[test]
    fn decode_path_witness_projection_record_recomputes_live_terms_for_stale_rows() {
        let path = "autogpt_platform/backend/backend/blocks/mcp/test_helpers.py";
        let projection = StoredPathWitnessProjection::from_path(path);
        let stale_terms = vec![
            "autogpt_platform".to_owned(),
            "autogpt".to_owned(),
            "platform".to_owned(),
            "backend".to_owned(),
            "blocks".to_owned(),
            "test_helpers".to_owned(),
        ];
        let record = PathWitnessProjection {
            path: path.to_owned(),
            path_class: projection.path_class,
            source_class: projection.source_class,
            file_stem: projection.file_stem().to_owned(),
            path_terms: stale_terms.clone(),
            subtree_root: projection.subtree_root().map(str::to_owned),
            family_bits: family_bits_for_projection(&projection),
            flag_bits: projection.flags.to_bits(),
            heuristic_version: 0,
        };

        let decoded = &decode_path_witness_projection_records(&[record])[0];

        let path_terms = decoded.path_terms().collect::<Vec<_>>();
        assert!(
            path_terms.contains(&"helpers"),
            "live decoding should recover split helper token: {path_terms:?}"
        );
        assert_ne!(
            path_terms, stale_terms,
            "decoded path terms should not trust stale stored tokenization"
        );
    }

    #[test]
    fn decode_path_witness_projection_record_recomputes_live_flags_for_runtime_config_artifacts() {
        let path = "app/src/main/AndroidManifest.xml";
        let record = PathWitnessProjection {
            path: path.to_owned(),
            path_class: PathClass::Project,
            source_class: SourceClass::Project,
            file_stem: "androidmanifest".to_owned(),
            path_terms: Vec::new(),
            subtree_root: None,
            family_bits: 0,
            flag_bits: 0,
            heuristic_version: 0,
        };

        let decoded = &decode_path_witness_projection_records(&[record])[0];

        assert!(
            decoded.flags.is_runtime_config_artifact,
            "live decoding should recover Android and Gradle runtime config flags"
        );
    }

    #[test]
    fn path_witness_projection_derives_subtree_root_and_companion_surface_families() {
        let runtime = StoredPathWitnessProjection::from_path(
            "packages/editor-ui/src/components/canvas/NodeDetails.vue",
        );
        let tests = StoredPathWitnessProjection::from_path(
            "packages/editor-ui/tests/canvas/node_details.spec.ts",
        );
        let package_surface =
            StoredPathWitnessProjection::from_path("packages/editor-ui/package.json");
        let workspace_config =
            StoredPathWitnessProjection::from_path("packages/editor-ui/tsconfig.base.json");

        assert_eq!(runtime.subtree_root(), Some("packages/editor-ui/src"));
        assert_eq!(tests.subtree_root(), Some("packages/editor-ui/tests"));
        assert_eq!(package_surface.subtree_root(), Some("packages/editor-ui"));
        assert_eq!(workspace_config.subtree_root(), Some("packages/editor-ui"));
        assert!(
            runtime.flags.is_runtime_companion_surface,
            "runtime companion surface flag should be set for runtime siblings"
        );
        assert!(package_surface.flags.is_package_surface);
        assert!(workspace_config.flags.is_workspace_config_surface);
        assert_eq!(
            generic_surface_families_for_projection(&package_surface),
            vec![
                GenericWitnessSurfaceFamily::PackageSurface,
                GenericWitnessSurfaceFamily::BuildConfig,
            ]
        );
    }

    #[test]
    fn path_witness_projection_keeps_top_level_runtime_and_tests_in_same_workspace_root() {
        let runtime = StoredPathWitnessProjection::from_path("desktop/src/messages/layout.rs");
        let tests = StoredPathWitnessProjection::from_path("desktop/tests/layout.rs");

        assert_eq!(runtime.subtree_root(), Some("desktop"));
        assert_eq!(tests.subtree_root(), Some("desktop"));
    }
}
