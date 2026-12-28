//! Candidate universe assembly for `TextSearcher`.
//!
//! Merges manifest-backed intake, filesystem walks, and intent-driven supplements (hidden CI
//! workflows, root-scoped runtime config) into per-repository candidate sets used by every
//! retrieval channel.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use rayon::prelude::*;

use crate::manifest_validation::latest_validated_manifest_snapshot;
use crate::storage::{Storage, resolve_provenance_db_path};
use crate::workspace_ignores::{build_root_ignore_matcher, should_ignore_runtime_path};

use super::attribution::elapsed_us;
use super::candidates::{
    hidden_workflow_candidates_for_repository, merge_candidate_files,
    normalize_repository_relative_path, repository_path_is_hidden,
    root_scoped_runtime_config_candidates_for_repository,
    search_root_scoped_runtime_config_candidates_for_repository,
    walk_candidate_files_for_repository,
};
use super::ordering::sort_search_diagnostics_deterministically;
use super::{
    HybridRankingIntent, ManifestCandidateFilesBuild, NormalizedSearchFilters,
    RepositoryCandidateUniverse, SearchCandidateFile, SearchCandidateUniverse,
    SearchCandidateUniverseBuild, SearchDiagnostic, SearchDiagnosticKind,
    SearchExecutionDiagnostics, SearchTextExecutionOptions, SearchTextQuery, TextSearcher,
};

impl TextSearcher {
    pub(super) fn build_candidate_universe(
        &self,
        query: &SearchTextQuery,
        filters: &NormalizedSearchFilters,
    ) -> SearchCandidateUniverse {
        self.build_candidate_universe_with_attribution(query, filters)
            .universe
    }

    /// Applies lexical-only path policy after manifest or walk intake but before any content
    /// backend is invoked. This intentionally shares one candidate set between native, ripgrep,
    /// mixed, and fallback execution.
    pub(super) fn candidate_universe_with_text_execution_options(
        &self,
        mut universe: SearchCandidateUniverse,
        options: &SearchTextExecutionOptions,
    ) -> SearchCandidateUniverse {
        for repository in &mut universe.repositories {
            repository
                .candidates
                .retain(|candidate| options.allows_path(&candidate.relative_path));
        }
        universe
    }

    pub(super) fn build_candidate_universe_with_attribution(
        &self,
        query: &SearchTextQuery,
        filters: &NormalizedSearchFilters,
    ) -> SearchCandidateUniverseBuild {
        let mut diagnostics = SearchExecutionDiagnostics::default();
        let mut repositories = self
            .repositories()
            .into_iter()
            .enumerate()
            .collect::<Vec<_>>();
        let mut candidate_intake_elapsed_us = 0_u64;
        let mut freshness_validation_elapsed_us = 0_u64;
        let mut manifest_backed_repository_count = 0_usize;
        repositories.sort_by(|(_, (left, _)), (_, (right, _))| {
            left.repository_id
                .cmp(&right.repository_id)
                .then(left.root_path.cmp(&right.root_path))
        });

        let repositories = repositories
            .into_iter()
            .filter(|(index, (repository, _))| {
                filters.repository_id.as_ref().is_none_or(|repository_id| {
                    self.repository_matches_filter(repository, *index, repository_id)
                })
            })
            .map(|(_, (repository, storage_repository_id))| {
                let repository_id = repository.repository_id.0;
                let root = PathBuf::from(repository.root_path);
                let manifest_candidates = self
                    .manifest_candidate_files_for_repository_with_attribution(
                        &repository_id,
                        &storage_repository_id,
                        &root,
                        query,
                        filters,
                    );
                let (snapshot_id, mut candidates) = match manifest_candidates {
                    Ok(Some(manifest)) => {
                        candidate_intake_elapsed_us = candidate_intake_elapsed_us
                            .saturating_add(manifest.candidate_intake_elapsed_us);
                        freshness_validation_elapsed_us = freshness_validation_elapsed_us
                            .saturating_add(manifest.freshness_validation_elapsed_us);
                        manifest_backed_repository_count =
                            manifest_backed_repository_count.saturating_add(1);
                        (Some(manifest.snapshot_id), manifest.candidates)
                    }
                    Ok(None) => {
                        let walk_started_at = Instant::now();
                        let walked = walk_candidate_files_for_repository(
                            &repository_id,
                            &root,
                            query,
                            filters,
                            &mut diagnostics,
                        );
                        candidate_intake_elapsed_us =
                            candidate_intake_elapsed_us.saturating_add(elapsed_us(walk_started_at));
                        (None, walked)
                    }
                    Err(err) => {
                        diagnostics.entries.push(SearchDiagnostic {
                            repository_id: repository_id.clone(),
                            path: Some(root.display().to_string()),
                            kind: SearchDiagnosticKind::Read,
                            message: format!(
                                "failed to read validated manifest snapshot from storage: {err}"
                            ),
                        });
                        let walk_started_at = Instant::now();
                        let walked = walk_candidate_files_for_repository(
                            &repository_id,
                            &root,
                            query,
                            filters,
                            &mut diagnostics,
                        );
                        candidate_intake_elapsed_us =
                            candidate_intake_elapsed_us.saturating_add(elapsed_us(walk_started_at));
                        (None, walked)
                    }
                };
                let path_scope_excludes_root =
                    query.path_regex.as_ref().is_some_and(|path_regex| {
                        !path_regex.is_match("Cargo.toml") && !path_regex.is_match("package.json")
                    });
                if !path_scope_excludes_root {
                    let root_config_started_at = Instant::now();
                    merge_candidate_files(
                        &mut candidates,
                        search_root_scoped_runtime_config_candidates_for_repository(
                            &repository_id,
                            &root,
                            query,
                            filters,
                            &mut diagnostics,
                        ),
                    );
                    candidate_intake_elapsed_us = candidate_intake_elapsed_us
                        .saturating_add(elapsed_us(root_config_started_at));
                }
                let candidates = contained_search_candidate_files(
                    &repository_id,
                    &root,
                    candidates,
                    &mut diagnostics,
                );
                RepositoryCandidateUniverse {
                    repository_id,
                    storage_repository_id,
                    root,
                    snapshot_id,
                    candidates,
                }
            })
            .collect::<Vec<_>>();
        let repository_count = repositories.len();
        let candidate_count = repositories
            .iter()
            .map(|repository| repository.candidates.len())
            .sum();

        sort_search_diagnostics_deterministically(&mut diagnostics.entries);

        SearchCandidateUniverseBuild {
            universe: SearchCandidateUniverse {
                repositories,
                diagnostics,
            },
            repository_count,
            candidate_count,
            manifest_backed_repository_count,
            candidate_intake_elapsed_us,
            freshness_validation_elapsed_us,
        }
    }

    pub(super) fn candidate_universe_with_hidden_workflows(
        &self,
        candidate_universe: &SearchCandidateUniverse,
        filters: &NormalizedSearchFilters,
        intent: &HybridRankingIntent,
    ) -> SearchCandidateUniverse {
        let mut candidate_universe = candidate_universe.clone();
        for repository in &mut candidate_universe.repositories {
            let mut candidates = repository
                .candidates
                .iter()
                .map(|candidate| {
                    (
                        candidate.relative_path.clone(),
                        candidate.absolute_path.clone(),
                    )
                })
                .collect::<Vec<_>>();
            merge_candidate_files(
                &mut candidates,
                hidden_workflow_candidates_for_repository(
                    &repository.repository_id,
                    &repository.root,
                    filters,
                    intent,
                    &mut candidate_universe.diagnostics,
                ),
            );
            merge_candidate_files(
                &mut candidates,
                root_scoped_runtime_config_candidates_for_repository(
                    &repository.repository_id,
                    &repository.root,
                    filters,
                    intent,
                    &mut candidate_universe.diagnostics,
                ),
            );
            repository.candidates = contained_search_candidate_files(
                &repository.repository_id,
                &repository.root,
                candidates,
                &mut candidate_universe.diagnostics,
            );
        }

        sort_search_diagnostics_deterministically(&mut candidate_universe.diagnostics.entries);
        candidate_universe
    }

    /// Manifest-backed candidates after freshness validation. Live ignore re-check only when the
    /// root is marked dirty (warm paths trust index-time ignore filtering).
    fn manifest_candidate_files_for_repository_with_attribution(
        &self,
        repository_id: &str,
        storage_repository_id: &str,
        root: &Path,
        query: &SearchTextQuery,
        filters: &NormalizedSearchFilters,
    ) -> crate::domain::FriggResult<Option<ManifestCandidateFilesBuild>> {
        let db_path = match resolve_provenance_db_path(root) {
            Ok(db_path) => db_path,
            Err(_) => return Ok(None),
        };
        if !db_path.exists() {
            return Ok(None);
        }

        let storage = Storage::new(db_path);
        let freshness_started_at = Instant::now();
        let Some(validated_snapshot) = latest_validated_manifest_snapshot(
            &storage,
            storage_repository_id,
            root,
            Some(&self.validated_manifest_candidate_cache),
        )?
        else {
            return Ok(None);
        };
        // Without a readable key the cached rows stay, which is better than failing the search.
        if let Ok(Some(scip_key)) =
            storage.load_projection_scip_key(storage_repository_id, &validated_snapshot.snapshot_id)
        {
            self.projection_store_service
                .observe_scip_key(repository_id, scip_key);
        }
        let freshness_validation_elapsed_us = elapsed_us(freshness_started_at);
        let candidate_intake_started_at = Instant::now();
        let root_is_dirty = self
            .validated_manifest_candidate_cache
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .is_dirty_root(root);
        let root_ignore_matcher = root_is_dirty.then(|| build_root_ignore_matcher(root));
        let mut candidates = Vec::new();
        for digest in validated_snapshot.digests {
            let path = digest.path;
            if let Some(matcher) = root_ignore_matcher.as_ref()
                && should_ignore_runtime_path(root, &path, Some(matcher))
            {
                continue;
            }
            let rel_path = normalize_repository_relative_path(root, &path);

            if let Some(language) = filters.language
                && !language.matches_path(&path)
            {
                continue;
            }
            if !filters.include_hidden && repository_path_is_hidden(&rel_path) {
                continue;
            }
            if let Some(path_regex) = &query.path_regex
                && !path_regex.is_match(&rel_path)
            {
                continue;
            }

            candidates.push((rel_path, path));
        }
        candidates.sort_by(|left, right| left.0.cmp(&right.0).then(left.1.cmp(&right.1)));
        candidates.dedup_by(|left, right| left.0 == right.0 && left.1 == right.1);
        Ok(Some(ManifestCandidateFilesBuild {
            snapshot_id: validated_snapshot.snapshot_id,
            candidates,
            candidate_intake_elapsed_us: elapsed_us(candidate_intake_started_at),
            freshness_validation_elapsed_us,
        }))
    }
}

fn contained_search_candidate_files(
    repository_id: &str,
    root: &Path,
    candidates: Vec<(String, PathBuf)>,
    diagnostics: &mut SearchExecutionDiagnostics,
) -> Vec<SearchCandidateFile> {
    let canonical_root = fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let resolves_inside_root = |path: &Path| match fs::canonicalize(path) {
        Ok(canonical_path) => canonical_path.starts_with(&canonical_root),
        Err(_) => true,
    };
    // Resolving a path reads every directory above it, so a directory is resolved once for all of
    // its files.
    let directories = candidates
        .iter()
        .filter_map(|(_, path)| path.parent())
        .collect::<HashSet<_>>()
        .into_par_iter()
        .map(|directory| (directory, resolves_inside_root(directory)))
        .collect::<HashMap<_, _>>();
    let inside_root = candidates
        .par_iter()
        .map(|(_, path)| {
            let is_link = fs::symlink_metadata(path).is_ok_and(|file| file.is_symlink());
            match path.parent().and_then(|parent| directories.get(parent)) {
                Some(inside_root) if !is_link => *inside_root,
                _ => resolves_inside_root(path),
            }
        })
        .collect::<Vec<_>>();
    candidates
        .into_iter()
        .zip(inside_root)
        .filter_map(|((relative_path, absolute_path), inside_root)| {
            if inside_root {
                return Some(SearchCandidateFile {
                    relative_path,
                    absolute_path,
                });
            }

            diagnostics.entries.push(SearchDiagnostic {
                repository_id: repository_id.to_owned(),
                path: Some(relative_path),
                kind: SearchDiagnosticKind::Read,
                message:
                    "skipped search candidate whose canonical target is outside the repository root"
                        .to_owned(),
            });
            None
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;

    fn temp_search_root(test_name: &str) -> PathBuf {
        let nanos_since_epoch = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!(
            "frigg-searcher-{test_name}-{}-{nanos_since_epoch}",
            std::process::id()
        ))
    }

    #[cfg(unix)]
    #[test]
    fn contained_search_candidate_files_drops_symlink_escape() {
        let workspace = temp_search_root("candidate-symlink-escape");
        let repo_root = workspace.join("repo");
        let src_root = repo_root.join("src");
        fs::create_dir_all(&src_root).expect("failed to create repo fixture");
        let outside_path = workspace.join("outside-secret.rs");
        fs::write(&outside_path, "pub fn outside_secret() {}\n")
            .expect("failed to seed outside fixture");
        let link_path = src_root.join("leak.rs");
        let linked_directory = src_root.join("linked");
        std::os::unix::fs::symlink(&outside_path, &link_path)
            .and_then(|()| std::os::unix::fs::symlink(&workspace, &linked_directory))
            .and_then(|()| std::os::unix::fs::symlink("lib.rs", src_root.join("alias.rs")))
            .expect("failed to create symlink fixture");
        fs::write(src_root.join("lib.rs"), "pub fn inside() {}\n")
            .expect("failed to seed inside fixture");

        let mut diagnostics = SearchExecutionDiagnostics::default();
        let paths = [
            "src/alias.rs",
            "src/leak.rs",
            "src/lib.rs",
            "src/linked/outside-secret.rs",
            "src/missing.rs",
        ];
        let candidates = contained_search_candidate_files(
            "repo",
            &repo_root,
            paths
                .map(|path| (path.to_owned(), repo_root.join(path)))
                .into(),
            &mut diagnostics,
        );

        let kept = candidates.iter().map(|file| file.relative_path.as_str());
        assert!(
            kept.eq(["src/alias.rs", "src/lib.rs", "src/missing.rs"]),
            "escaped symlink candidates must not be searched"
        );
        let skipped = diagnostics
            .entries
            .iter()
            .map(|entry| entry.path.as_deref());
        assert!(skipped.eq([Some("src/leak.rs"), Some("src/linked/outside-secret.rs")]));

        let _ = fs::remove_dir_all(&workspace);
    }
}
