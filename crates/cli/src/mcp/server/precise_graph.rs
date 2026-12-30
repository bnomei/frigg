//! Workspace SCIP generation, artifact discovery, and repository graphs shared across sessions.

use super::*;
use ignore::gitignore::{Gitignore, GitignoreBuilder};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use std::process::{Command, Stdio};
#[cfg(test)]
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use walkdir::WalkDir;

use crate::mcp::types::{
    WorkspacePreciseFailureClass, WorkspacePreciseGenerationAction,
    WorkspacePreciseGenerationPlanItem, WorkspacePreciseGenerationPlanSummary,
    WorkspacePreciseGenerationRunItem, WorkspacePreciseGenerationRunSummary,
    WorkspaceRecommendedAction,
};

mod config;
mod generation;
mod index_run;
mod ingest;
mod own_index;

use index_run::BegunGeneration;
pub use index_run::PreciseGenerationRun;
#[cfg(test)]
pub(in crate::mcp::server) use own_index::LOWER_LIMITS;
use own_index::{OWN_TOOL, OwnIndex};
pub(in crate::mcp::server) use own_index::{OwnIndexChecks, RepositoryFiles, read_text};

const PRECISE_WORKSPACE_CONFIG_FILE: &str = ".frigg/precise.json";

#[derive(Debug, Default, Clone, Deserialize)]
struct WorkspacePreciseConfigFile {
    #[serde(default)]
    precise: WorkspacePreciseConfig,
}

#[derive(Debug, Default, Clone, Deserialize)]
pub(super) struct WorkspacePreciseConfig {
    #[serde(default)]
    disabled_generators: Vec<String>,
    #[serde(default)]
    generation_excludes: Vec<String>,
    #[serde(default)]
    ingest_excludes: Vec<String>,
    #[serde(default)]
    generator_extra_args: BTreeMap<String, Vec<String>>,
}

/// Lookup policy for built-in indexes. Requests and prewarming share freshness checks
/// keyed by the symbol corpus signature.
#[derive(Debug, Clone, Copy)]
pub(super) enum ScipLookup<'a> {
    /// A navigation request can trigger a rebuild of stale indexes.
    Question(&'a str),
    /// Prewarming after a rebuild must not trigger another rebuild on concurrent edits.
    Ahead(&'a str),
    /// Recheck the sources without scheduling work.
    Status,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RepeatFailed {
    Yes,
    No,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct PreciseGeneratorSpec {
    pub(super) language: SymbolLanguage,
    pub(super) generator_id: &'static str,
    pub(super) tool_name: &'static str,
    pub(super) tool_candidates: &'static [&'static str],
    pub(super) version_arg_sets: &'static [&'static [&'static str]],
    pub(super) generate_args: &'static [&'static str],
    pub(super) infer_tsconfig: bool,
    pub(super) trigger_markers: &'static [&'static str],
    pub(super) output_artifact_name: &'static str,
    pub(super) stdout_artifact_fallback: bool,
    pub(super) output_flag: Option<&'static str>,
}

#[derive(Debug)]
pub(super) enum PreciseToolProbeError {
    MissingTool,
    /// User guidance when the built-in fallback exceeds its memory budget.
    TooLarge(String),
    Failed(String),
}

#[derive(Debug, Clone)]
pub(super) struct ResolvedPreciseGeneratorTool {
    pub(super) command: String,
    pub(super) display: String,
}

/// The resolved generator and its reported version.
type PreciseToolLookup = Result<(ResolvedPreciseGeneratorTool, String), PreciseToolProbeError>;

pub(in crate::mcp::server) fn workspace_is_laravel_php_precise_workspace(
    workspace_root: &Path,
) -> bool {
    (workspace_root.join("composer.json").is_file()
        || workspace_root.join("composer.lock").is_file())
        && workspace_root.join("bootstrap/app.php").is_file()
}

pub(in crate::mcp::server) fn php_precise_generator_tool_candidates(
    workspace_root: &Path,
) -> Vec<&'static str> {
    if workspace_is_laravel_php_precise_workspace(workspace_root) {
        vec!["vendor/bin/scip-laravel", "vendor/bin/scip-php", "scip-php"]
    } else {
        vec!["vendor/bin/scip-php", "scip-php"]
    }
}
