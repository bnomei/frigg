//! Candidate file discovery for lexical and hybrid search.
//!
//! Walks repository trees (or manifest digests) to build the candidate universe that downstream
//! lexical scans, path-witness recall, and retrieval projections consume.

use std::collections::{BTreeSet, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::SystemTime;

use crate::indexer::{FileMetadataDigest, ManifestDiagnosticKind};
use crate::manifest_validation::{LiveFiles, live_files};
use crate::workspace_ignores::hard_excluded_runtime_path;
use ignore::{WalkBuilder, WalkState};
use rayon::prelude::*;

use super::file_pieces::{FilePiecesStore, settled_before};
use super::surfaces::{
    NESTED_ROOT_SCOPED_RUNTIME_CONFIG_PATHS, is_ci_workflow_path,
    is_entrypoint_build_workflow_path, is_root_scoped_runtime_config_path,
};
use super::{
    HybridRankingIntent, Moment, NormalizedSearchFilters, SearchCandidateFile,
    SearchCandidateFiles, SearchDiagnostic, SearchDiagnosticKind, SearchExecutionDiagnostics,
    SearchTextQuery,
};

/// The files of `supplement` that `listed` does not have yet, each once.
///
/// A repository has many files and a supplement only a few, so only listed files with the path of
/// such a file are kept for the comparison.
pub(super) fn unlisted_candidate_files(
    listed: &[Arc<SearchCandidateFile>],
    supplement: Vec<(String, PathBuf)>,
) -> SearchCandidateFiles {
    let supplement = candidate_files(supplement);
    let paths = supplement
        .iter()
        .map(|file| file.relative_path.as_str())
        .collect::<HashSet<_>>();
    let mut seen = listed
        .iter()
        .filter(|file| paths.contains(file.relative_path.as_str()))
        .map(|file| (&file.relative_path, &file.absolute_path))
        .collect::<HashSet<_>>();
    let unlisted = supplement
        .iter()
        .filter(|file| seen.insert((&file.relative_path, &file.absolute_path)));
    Arc::new(unlisted.cloned().collect())
}

pub(super) fn candidate_files(files: Vec<(String, PathBuf)>) -> SearchCandidateFiles {
    FilePiecesStore::of_process().list(files)
}

/// The files of a repository in the order of an answer.
pub(super) struct ListedFiles {
    pub(super) files: SearchCandidateFiles,
    visible: OnceLock<SearchCandidateFiles>,
    /// Where each file is in the list that this one was made from.
    places: Vec<u32>,
    /// When the last look at all files began, and whether it found all of them inside the root.
    last_look: Mutex<Option<(Moment, bool)>>,
}

impl ListedFiles {
    /// `files` has each file once.
    pub(super) fn new(root: &Path, files: &[FileMetadataDigest]) -> Self {
        let files = files.iter().zip(0..);
        let mut files = files
            .map(|(file, place)| {
                let relative_path = normalize_repository_relative_path(root, &file.path);
                (relative_path, file.path.clone(), place)
            })
            .collect::<Vec<_>>();
        files.sort_unstable();
        let places = files.iter().map(|(_, _, place)| *place).collect();
        let files = files
            .into_iter()
            .map(|(relative, path, _)| (relative, path));
        Self {
            files: candidate_files(files.collect()),
            visible: OnceLock::new(),
            places,
            last_look: Mutex::default(),
        }
    }

    /// Text search normally skips hidden files. This depends only on the paths in the list.
    pub(super) fn candidates(&self, include_hidden: bool) -> SearchCandidateFiles {
        if include_hidden {
            return Arc::clone(&self.files);
        }
        Arc::clone(self.visible.get_or_init(|| {
            let mut files = Arc::clone(&self.files);
            retain_candidate_files(&mut files, |file| {
                !repository_path_is_hidden(&file.relative_path)
            });
            files
        }))
    }

    /// Share a link and metadata check only if it started after this search began. A request that
    /// arrives mid-check must see any edits made before it arrived, so it waits for the next check.
    /// A list with links still needs the individual path checks and diagnostics.
    pub(super) fn are_inside_root(&self, since: Moment, look: impl FnOnce(Moment) -> bool) -> bool {
        // The check calls Rayon under the lock. A worker must never wait for that same lock.
        if rayon::current_thread_index().is_some() {
            return false;
        }
        let mut last_look = self
            .last_look
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        match *last_look {
            Some((_, false)) => false,
            Some((began_at, true)) if began_at > since => true,
            _ => {
                let began_at = Moment::now();
                let are_inside = look(began_at);
                *last_look = Some((began_at, are_inside));
                are_inside
            }
        }
    }

    /// Notes the state in which `live`, a list of the same files, found each of them. Returns `false` if
    /// it does not know them.
    pub(super) fn confirm(&self, live: &LiveFiles) -> bool {
        let Some(states) = &live.states else {
            return false;
        };
        let settled = settled_before(SystemTime::now());
        let files = self.files.par_iter().zip(&self.places);
        files.for_each(|(file, place)| {
            if let Some(state) = states[*place as usize] {
                file.pieces.confirm(state, live.listed_at, settled);
            }
        });
        true
    }

    /// Whether a list made from `files` would be this one.
    pub(super) fn is_of(&self, files: &[FileMetadataDigest]) -> bool {
        let places = self.places.iter().map(|place| files.get(*place as usize));
        let mut both = self.files.iter().zip(places);
        files.len() == self.files.len()
            && both.all(|(own, file)| {
                file.is_some_and(|file| file.path.as_os_str() == own.absolute_path.as_os_str())
            })
    }
}

/// Drops the files that `keep` refuses. A list that keeps all of them stays shared.
pub(super) fn retain_candidate_files(
    files: &mut SearchCandidateFiles,
    keep: impl Fn(&SearchCandidateFile) -> bool,
) {
    let kept = files.iter().filter(|file| keep(file)).cloned();
    let kept = kept.collect::<Vec<_>>();
    if kept.len() < files.len() {
        *files = Arc::new(kept);
    }
}

/// Drops the files that the filters or the path scope of a question leave out.
pub(super) fn retain_wanted_files(
    files: &mut SearchCandidateFiles,
    query: &SearchTextQuery,
    filters: &NormalizedSearchFilters,
) {
    if filters.language.is_none() && query.path_regex.is_none() {
        return;
    }
    retain_candidate_files(files, |file| {
        filters
            .language
            .is_none_or(|language| language.matches_path(&file.absolute_path))
            && query
                .path_regex
                .as_ref()
                .is_none_or(|path_regex| path_regex.is_match(&file.relative_path))
    });
}

/// Lists all files of a repository, and reports what could not be read.
pub(super) fn walk_repository(
    repository_id: &str,
    root: &Path,
    diagnostics: &mut SearchExecutionDiagnostics,
) -> Option<Arc<LiveFiles>> {
    let mut report = |path: Option<&Path>, kind, message| {
        diagnostics.entries.push(SearchDiagnostic {
            repository_id: repository_id.to_owned(),
            path: path.map(|path| normalize_repository_relative_path(root, path)),
            kind,
            message,
        });
    };
    let live = match live_files(root) {
        Ok(live) => live,
        Err(error) => {
            report(None, SearchDiagnosticKind::Walk, error.to_string());
            return None;
        }
    };
    for diagnostic in &live.diagnostics {
        let kind = match diagnostic.kind {
            ManifestDiagnosticKind::Walk => SearchDiagnosticKind::Walk,
            ManifestDiagnosticKind::Read | ManifestDiagnosticKind::Parse => {
                SearchDiagnosticKind::Read
            }
        };
        report(diagnostic.path.as_deref(), kind, diagnostic.message.clone());
    }
    Some(live)
}

pub(super) fn hidden_workflow_candidates_for_repository(
    repository_id: &str,
    root: &Path,
    filters: &NormalizedSearchFilters,
    intent: &HybridRankingIntent,
    diagnostics: &mut SearchExecutionDiagnostics,
) -> Vec<(String, PathBuf)> {
    if !intent.wants_entrypoint_build_flow && !intent.wants_ci_workflow_witnesses {
        return Vec::new();
    }

    let workflows_root = root.join(".github/workflows");
    if !workflows_root.is_dir() {
        return Vec::new();
    }

    let mut builder = WalkBuilder::new(&workflows_root);
    builder
        .standard_filters(true)
        .hidden(false)
        .require_git(false);
    let language = filters.language;
    let wants_entrypoint_build_flow = intent.wants_entrypoint_build_flow;
    let wants_ci_workflow_witnesses = intent.wants_ci_workflow_witnesses;
    let (file_candidates, mut walk_diagnostics) = collect_candidate_files_parallel(
        repository_id,
        root,
        builder,
        Some(".github/workflows".to_owned()),
        move |path, rel_path| {
            if wants_entrypoint_build_flow {
                let allow_ci_witness = wants_ci_workflow_witnesses && is_ci_workflow_path(rel_path);
                if !allow_ci_witness && !is_entrypoint_build_workflow_path(rel_path) {
                    return false;
                }
            } else if !is_ci_workflow_path(rel_path) {
                return false;
            }

            if let Some(language) = language
                && !language.matches_path(path)
            {
                return false;
            }

            true
        },
    );
    diagnostics.entries.append(&mut walk_diagnostics);
    file_candidates
}

pub(super) fn root_scoped_runtime_config_candidates_for_repository(
    repository_id: &str,
    root: &Path,
    _filters: &NormalizedSearchFilters,
    intent: &HybridRankingIntent,
    diagnostics: &mut SearchExecutionDiagnostics,
) -> Vec<(String, PathBuf)> {
    if !intent.wants_entrypoint_build_flow && !intent.wants_runtime_config_artifacts {
        return Vec::new();
    }
    collect_root_scoped_runtime_config_candidates(
        repository_id,
        root,
        diagnostics,
        |_path, rel_path| is_root_scoped_runtime_config_path(rel_path),
    )
}

pub(super) fn search_root_scoped_runtime_config_candidates_for_repository(
    repository_id: &str,
    root: &Path,
    query: &SearchTextQuery,
    filters: &NormalizedSearchFilters,
    diagnostics: &mut SearchExecutionDiagnostics,
) -> Vec<(String, PathBuf)> {
    let path_regex = query.path_regex.clone();
    let language = filters.language;
    let include_hidden = filters.include_hidden;
    collect_root_scoped_runtime_config_candidates(
        repository_id,
        root,
        diagnostics,
        move |path, rel_path| {
            if !is_root_scoped_runtime_config_path(rel_path) {
                return false;
            }
            if let Some(language) = language
                && !language.matches_path(path)
            {
                return false;
            }
            if !include_hidden && repository_path_is_hidden(rel_path) {
                return false;
            }
            if let Some(path_regex) = &path_regex
                && !path_regex.is_match(rel_path)
            {
                return false;
            }
            true
        },
    )
}

pub(super) fn normalize_repository_relative_path(root: &Path, path: &Path) -> String {
    // Every search does this for every file, and nearly all of them only need the root cut off.
    if let (Some(root), Some(path)) = (root.to_str(), path.to_str())
        && !root.is_empty()
        && let Some(relative) = path.strip_prefix(root)
        && let Some(relative) = relative.strip_prefix('/')
        && !relative.contains('\\')
        && !relative.starts_with(['/', '.'])
        && !relative.ends_with(['/', '.'])
    {
        return relative.to_owned();
    }
    path.strip_prefix(root)
        .ok()
        .map(|path| path.to_string_lossy().to_string())
        .unwrap_or_else(|| path.to_string_lossy().to_string())
        .replace('\\', "/")
        .trim_start_matches("./")
        .to_owned()
}

pub(super) fn repository_path_is_hidden(path: &str) -> bool {
    path.split('/')
        .filter(|component| !component.is_empty())
        .any(|component| component.starts_with('.'))
}

fn collect_candidate_files_parallel(
    repository_id: &str,
    root: &Path,
    builder: WalkBuilder,
    diagnostic_path: Option<String>,
    should_include: impl Fn(&Path, &str) -> bool + Send + Sync + 'static,
) -> (Vec<(String, PathBuf)>, Vec<SearchDiagnostic>) {
    let repository_id = Arc::<str>::from(repository_id.to_owned());
    let root = Arc::new(root.to_path_buf());
    let diagnostic_path = diagnostic_path.map(Arc::<str>::from);
    let should_include = Arc::new(should_include);
    let candidates = Arc::new(Mutex::new(Vec::new()));
    let diagnostics = Arc::new(Mutex::new(Vec::new()));

    builder.build_parallel().run(|| {
        let repository_id = Arc::clone(&repository_id);
        let root = Arc::clone(&root);
        let diagnostic_path = diagnostic_path.clone();
        let should_include = Arc::clone(&should_include);
        let candidates = Arc::clone(&candidates);
        let diagnostics = Arc::clone(&diagnostics);
        Box::new(move |dent| {
            match dent {
                Ok(entry) => {
                    if !entry.file_type().is_some_and(|ft| ft.is_file()) {
                        return WalkState::Continue;
                    }

                    let path = entry.path();
                    if hard_excluded_runtime_path(root.as_ref(), path) {
                        return WalkState::Continue;
                    }

                    let rel_path = normalize_repository_relative_path(root.as_ref(), path);
                    if !should_include(path, &rel_path) {
                        return WalkState::Continue;
                    }

                    candidates
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner())
                        .push((rel_path, path.to_path_buf()));
                }
                Err(err) => {
                    diagnostics
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner())
                        .push(SearchDiagnostic {
                            repository_id: repository_id.to_string(),
                            path: diagnostic_path.as_deref().map(str::to_owned),
                            kind: SearchDiagnosticKind::Walk,
                            message: err.to_string(),
                        });
                }
            }
            WalkState::Continue
        })
    });

    let mut candidates = candidates
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone();
    let mut diagnostics = diagnostics
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone();
    candidates.sort_by(|left, right| left.0.cmp(&right.0).then(left.1.cmp(&right.1)));
    candidates.dedup_by(|left, right| left.0 == right.0 && left.1 == right.1);
    sort_search_diagnostics(&mut diagnostics);
    (candidates, diagnostics)
}

fn collect_root_scoped_runtime_config_candidates(
    repository_id: &str,
    root: &Path,
    diagnostics: &mut SearchExecutionDiagnostics,
    should_include: impl Fn(&Path, &str) -> bool,
) -> Vec<(String, PathBuf)> {
    let mut candidates = Vec::new();
    let mut seen = BTreeSet::new();

    match fs::read_dir(root) {
        Ok(entries) => {
            for entry in entries {
                let Ok(entry) = entry else {
                    continue;
                };
                let path = entry.path();
                if hard_excluded_runtime_path(root, &path) || !path.is_file() {
                    continue;
                }
                let relative_path = normalize_repository_relative_path(root, &path);
                if !is_root_scoped_runtime_config_path(&relative_path)
                    || !should_include(&path, &relative_path)
                {
                    continue;
                }
                if seen.insert((relative_path.clone(), path.clone())) {
                    candidates.push((relative_path, path));
                }
            }
        }
        Err(error) => diagnostics.entries.push(SearchDiagnostic {
            repository_id: repository_id.to_owned(),
            path: Some(root.display().to_string()),
            kind: SearchDiagnosticKind::Read,
            message: format!("failed to enumerate root-scoped runtime config candidates: {error}"),
        }),
    }

    for relative_path in NESTED_ROOT_SCOPED_RUNTIME_CONFIG_PATHS {
        let path = root.join(relative_path);
        if hard_excluded_runtime_path(root, &path) || !path.is_file() {
            continue;
        }
        let normalized_relative_path = normalize_repository_relative_path(root, &path);
        if !should_include(&path, &normalized_relative_path) {
            continue;
        }
        if seen.insert((normalized_relative_path.clone(), path.clone())) {
            candidates.push((normalized_relative_path, path));
        }
    }

    candidates
}

fn sort_search_diagnostics(diagnostics: &mut [SearchDiagnostic]) {
    diagnostics.sort_by(|left, right| {
        left.repository_id
            .cmp(&right.repository_id)
            .then(left.path.cmp(&right.path))
            .then(left.kind.cmp(&right.kind))
            .then(left.message.cmp(&right.message))
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn questions_share_a_look_that_began_after_them() {
        let mut listed = ListedFiles::new(Path::new("/repo"), &[]);
        // A concurrent request checked all files while this one waited.
        listed.last_look = Mutex::new(Some((Moment(2), true)));
        assert!(listed.are_inside_root(Moment(1), |_| false));

        // Even at the same clock reading, the request could have arrived after a link replaced a file.
        assert!(!listed.are_inside_root(Moment(2), |_| false));
        assert!(!listed.are_inside_root(Moment(3), |_| true));
    }
}
