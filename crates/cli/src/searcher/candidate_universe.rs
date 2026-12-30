//! Assemble repository-scoped candidates from validated manifests or live walks.
//! Intent can add hidden CI workflows and root configuration under the same containment checks.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Instant, SystemTime};

use rayon::prelude::*;
use rustc_hash::FxHashSet;

use crate::indexer::{FileMetadataDigest, FileState};
use crate::manifest_validation::{
    changes_since_snapshot, latest_validated_manifest_snapshot, list_of_request,
    live_files_in_request,
};
use crate::storage::{Storage, resolve_provenance_db_path};
use crate::workspace_ignores::{build_root_ignore_matcher, should_ignore_runtime_path};

use super::attribution::elapsed_us;
use super::candidates::{
    ListedFiles, candidate_files, hidden_workflow_candidates_for_repository,
    normalize_repository_relative_path, retain_candidate_files, retain_wanted_files,
    root_scoped_runtime_config_candidates_for_repository,
    search_root_scoped_runtime_config_candidates_for_repository, unlisted_candidate_files,
    walk_repository,
};
use super::file_pieces::settled_before;
use super::ordering::sort_search_diagnostics_deterministically;
use super::projection_service::FileChanges;
use super::retrieval_projection::required_retrieval_projection_versions;
use super::{
    HybridRankingIntent, ManifestCandidateFilesBuild, Moment, NormalizedSearchFilters,
    RepositoryCandidateUniverse, SearchCandidateFile, SearchCandidateFiles,
    SearchCandidateUniverse, SearchCandidateUniverseBuild, SearchDiagnostic, SearchDiagnosticKind,
    SearchExecutionDiagnostics, SearchTextExecutionOptions, SearchTextQuery, TextSearcher,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum CandidateSource {
    Lexical,
    Ranked,
    LiveIncludingHidden,
}

impl TextSearcher {
    pub(super) fn build_candidate_universe(
        &self,
        query: &SearchTextQuery,
        filters: &NormalizedSearchFilters,
    ) -> SearchCandidateUniverse {
        self.list_candidate_universe(query, filters, CandidateSource::Lexical)
            .universe
    }

    /// Apply path filters before backend selection so native, ripgrep, and fallback scans agree.
    pub(super) fn candidate_universe_with_text_execution_options(
        &self,
        query: &SearchTextQuery,
        filters: &NormalizedSearchFilters,
        options: &SearchTextExecutionOptions,
    ) -> SearchCandidateUniverse {
        let mut universe = if filters.include_hidden {
            self.list_candidate_universe(query, filters, CandidateSource::LiveIncludingHidden)
                .universe
        } else {
            self.build_candidate_universe(query, filters)
        };
        if options.include_glob.is_none() && options.exclude_glob.is_none() {
            return universe;
        }
        for repository in &mut universe.repositories {
            retain_candidate_files(&mut repository.candidates, |file| {
                options.allows_path(&file.relative_path)
            });
        }
        universe
    }

    /// Pair ranked candidates with a searchable snapshot and any live changes since that snapshot.
    pub(super) fn build_candidate_universe_with_attribution(
        &self,
        query: &SearchTextQuery,
        filters: &NormalizedSearchFilters,
    ) -> SearchCandidateUniverseBuild {
        self.list_candidate_universe(query, filters, CandidateSource::Ranked)
    }

    fn list_candidate_universe(
        &self,
        query: &SearchTextQuery,
        filters: &NormalizedSearchFilters,
        source: CandidateSource,
    ) -> SearchCandidateUniverseBuild {
        let mut diagnostics = SearchExecutionDiagnostics::default();
        let mut repositories = self
            .repositories()
            .into_iter()
            .enumerate()
            .collect::<Vec<_>>();
        let started = Moment::now();
        let listed_at = repositories
            .iter()
            .filter_map(|(_, (repository, _))| {
                Some(list_of_request(Path::new(&repository.root_path))?.listed_at)
            })
            .min()
            .unwrap_or(started);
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
                        source,
                    )
                    .unwrap_or_else(|err| {
                        diagnostics.entries.push(SearchDiagnostic {
                            repository_id: repository_id.clone(),
                            path: Some(root.display().to_string()),
                            kind: SearchDiagnosticKind::Read,
                            message: format!(
                                "failed to read validated manifest snapshot from storage: {err}"
                            ),
                        });
                        None
                    });
                let mut changed_files = Arc::default();
                let unconfirmed;
                let (snapshot_id, mut candidates) = match manifest_candidates {
                    Some(manifest) => {
                        candidate_intake_elapsed_us = candidate_intake_elapsed_us
                            .saturating_add(manifest.candidate_intake_elapsed_us);
                        freshness_validation_elapsed_us = freshness_validation_elapsed_us
                            .saturating_add(manifest.freshness_validation_elapsed_us);
                        manifest_backed_repository_count =
                            manifest_backed_repository_count.saturating_add(1);
                        changed_files = manifest.changed_files;
                        unconfirmed = manifest.unconfirmed;
                        (Some(manifest.snapshot_id), manifest.candidates)
                    }
                    None => {
                        let walk_started_at = Instant::now();
                        let (walked, not_confirmed) = self.walked_candidate_files(
                            &repository_id,
                            &root,
                            query,
                            filters,
                            source == CandidateSource::LiveIncludingHidden,
                            &mut diagnostics,
                        );
                        candidate_intake_elapsed_us =
                            candidate_intake_elapsed_us.saturating_add(elapsed_us(walk_started_at));
                        unconfirmed = not_confirmed;
                        (None, walked)
                    }
                };
                // Narrow filters favor individual checks over validating the entire listing.
                let are_inside_root = unconfirmed.as_ref().is_some_and(|all| {
                    candidates.len() * 4 >= all.files.len() * 3
                        && all.are_inside_root(started, |now| {
                            confirm_unlinked_files(&root, &all.files, now)
                        })
                });
                if !are_inside_root {
                    drop_candidate_files_outside_root(
                        &repository_id,
                        &root,
                        &mut candidates,
                        unconfirmed.is_none(),
                        listed_at,
                        &mut diagnostics,
                    );
                }
                let path_scope_excludes_root =
                    query.path_regex.as_ref().is_some_and(|path_regex| {
                        !path_regex.is_match("Cargo.toml") && !path_regex.is_match("package.json")
                    });
                // The full walk already includes eligible root configs. Supplementing it
                // from disk would reintroduce ignored files such as .env.
                if source != CandidateSource::LiveIncludingHidden && !path_scope_excludes_root {
                    let root_config_started_at = Instant::now();
                    let mut root_config =
                        search_root_scoped_runtime_config_candidates_for_repository(
                            &repository_id,
                            &root,
                            query,
                            filters,
                            &mut diagnostics,
                        );
                    // Filtering preserves ListedFiles order until the first supplement, so binary
                    // search can deduplicate config paths without hashing the entire repository.
                    root_config.retain(|(relative, absolute)| {
                        candidates
                            .binary_search_by(|file| {
                                (&file.relative_path, &file.absolute_path)
                                    .cmp(&(relative, absolute))
                            })
                            .is_err()
                    });
                    if !root_config.is_empty() {
                        let mut added = candidate_files(root_config);
                        drop_candidate_files_outside_root(
                            &repository_id,
                            &root,
                            &mut added,
                            false,
                            listed_at,
                            &mut diagnostics,
                        );
                        Arc::make_mut(&mut candidates).extend_from_slice(&added);
                    }
                    candidate_intake_elapsed_us = candidate_intake_elapsed_us
                        .saturating_add(elapsed_us(root_config_started_at));
                }
                RepositoryCandidateUniverse {
                    repository_id,
                    storage_repository_id,
                    root,
                    snapshot_id,
                    changed_files,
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
                listed_at,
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
            let mut added = hidden_workflow_candidates_for_repository(
                &repository.repository_id,
                &repository.root,
                filters,
                intent,
                &mut candidate_universe.diagnostics,
            );
            added.extend(root_scoped_runtime_config_candidates_for_repository(
                &repository.repository_id,
                &repository.root,
                filters,
                intent,
                &mut candidate_universe.diagnostics,
            ));
            if added.is_empty() {
                continue;
            }
            let mut added = unlisted_candidate_files(&repository.candidates, added);
            drop_candidate_files_outside_root(
                &repository.repository_id,
                &repository.root,
                &mut added,
                false,
                candidate_universe.listed_at,
                &mut candidate_universe.diagnostics,
            );
            if !added.is_empty() {
                Arc::make_mut(&mut repository.candidates).extend_from_slice(&added);
            }
        }

        sort_search_diagnostics_deterministically(&mut candidate_universe.diagnostics.entries);
        candidate_universe
    }

    /// Lexical scans need a validated manifest or a live walk. Ranked search can also
    /// overlay live changes on an older snapshot with compatible projections.
    fn manifest_candidate_files_for_repository_with_attribution(
        &self,
        repository_id: &str,
        storage_repository_id: &str,
        root: &Path,
        query: &SearchTextQuery,
        filters: &NormalizedSearchFilters,
        source: CandidateSource,
    ) -> crate::domain::FriggResult<Option<ManifestCandidateFilesBuild>> {
        if source == CandidateSource::LiveIncludingHidden {
            return Ok(None);
        }
        let db_path = match resolve_provenance_db_path(root) {
            Ok(db_path) => db_path,
            Err(_) => return Ok(None),
        };
        if !db_path.exists() {
            return Ok(None);
        }

        let storage = Storage::new(db_path);
        let freshness_started_at = Instant::now();
        // An interrupted index run can leave the newest manifest without projections.
        let mut indexed_id = if source == CandidateSource::Ranked {
            storage.load_newest_searchable_snapshot_id(
                storage_repository_id,
                &required_retrieval_projection_versions(),
            )?
        } else {
            None
        };
        // Check known changes first to avoid a redundant full validation on a dirty workspace.
        let mut since_index = match &indexed_id {
            Some(id)
                if self
                    .projection_store_service
                    .has_changed_files(repository_id) =>
            {
                changes_since_snapshot(
                    &storage,
                    id,
                    root,
                    &self.validated_manifest_candidate_cache,
                )?
            }
            _ => None,
        };
        let validated = if since_index
            .as_ref()
            .is_some_and(|changes| !changes.is_empty())
        {
            None
        } else {
            latest_validated_manifest_snapshot(
                &storage,
                storage_repository_id,
                root,
                &self.validated_manifest_candidate_cache,
            )?
        };
        if indexed_id.as_ref() == validated.as_ref().map(|latest| &latest.snapshot_id) {
            (indexed_id, since_index) = (None, None);
        } else if let (Some(id), None) = (&indexed_id, &since_index) {
            since_index = changes_since_snapshot(
                &storage,
                id,
                root,
                &self.validated_manifest_candidate_cache,
            )?;
        }
        let (snapshot_id, (files, unconfirmed), changes) =
            if let (Some(snapshot_id), Some(since_index)) = (indexed_id, since_index) {
                // These files were listed just now, with the current ignore rules.
                let relative = |path: &PathBuf| normalize_repository_relative_path(root, path);
                let files = &since_index.files;
                let listed =
                    self.shared_candidate_files(repository_id, root, files, filters.include_hidden);
                let changes = FileChanges {
                    snapshot_id: snapshot_id.clone(),
                    changed: since_index
                        .changed
                        .into_iter()
                        .map(|(path, hash)| (relative(&path), hash))
                        .collect(),
                    all_paths: since_index.other_files.then(|| {
                        let files = files.iter().enumerate();
                        files
                            .filter(|(place, _)| !since_index.not_readable.contains(place))
                            .map(|(_, file)| relative(&file.path))
                            .collect()
                    }),
                };
                (snapshot_id, listed, Some(changes))
            } else if let Some(snapshot) = validated {
                let (mut files, unconfirmed) = self.shared_candidate_files(
                    repository_id,
                    root,
                    &snapshot.files,
                    filters.include_hidden,
                );
                let root_is_dirty = self
                    .validated_manifest_candidate_cache
                    .read()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .is_dirty_root(root);
                if root_is_dirty {
                    let matcher = build_root_ignore_matcher(root);
                    retain_candidate_files(&mut files, |file| {
                        !should_ignore_runtime_path(root, &file.absolute_path, Some(&matcher))
                    });
                }
                self.projection_store_service
                    .forget_changed_files(repository_id);
                (snapshot.snapshot_id, (files, unconfirmed), None)
            } else {
                return Ok(None);
            };
        // An unavailable SCIP key leaves cached rows intact and does not fail retrieval.
        if let Ok(Some(scip_key)) =
            storage.load_projection_scip_key(storage_repository_id, &snapshot_id)
        {
            self.projection_store_service
                .observe_scip_key(repository_id, scip_key);
        }
        // A changed SCIP key invalidates shared rows before this lookup.
        let changed_files = changes.map_or_else(Arc::default, |changes| {
            self.projection_store_service.share_changed_files(
                repository_id,
                storage_repository_id,
                root,
                changes,
            )
        });
        let freshness_validation_elapsed_us = elapsed_us(freshness_started_at);
        let candidate_intake_started_at = Instant::now();
        let mut candidates = files;
        retain_wanted_files(&mut candidates, query, filters);
        Ok(Some(ManifestCandidateFilesBuild {
            snapshot_id,
            changed_files,
            candidates,
            unconfirmed,
            candidate_intake_elapsed_us: elapsed_us(candidate_intake_started_at),
            freshness_validation_elapsed_us,
        }))
    }

    /// Live filesystem fallback when no usable manifest is available.
    fn walked_candidate_files(
        &self,
        repository_id: &str,
        root: &Path,
        query: &SearchTextQuery,
        filters: &NormalizedSearchFilters,
        walk_hidden: bool,
        diagnostics: &mut SearchExecutionDiagnostics,
    ) -> (SearchCandidateFiles, Option<Arc<ListedFiles>>) {
        let Some(live) = walk_repository(repository_id, root, walk_hidden, diagnostics) else {
            return Default::default();
        };
        let (mut files, unconfirmed) =
            self.shared_candidate_files(repository_id, root, &live.entries, filters.include_hidden);
        retain_wanted_files(&mut files, query, filters);
        (files, unconfirmed)
    }

    /// Return visible candidates and, if metadata still needs confirmation, the full listing.
    fn shared_candidate_files(
        &self,
        repository_id: &str,
        root: &Path,
        files: &Arc<Vec<FileMetadataDigest>>,
        include_hidden: bool,
    ) -> (SearchCandidateFiles, Option<Arc<ListedFiles>>) {
        let service = &self.projection_store_service;
        let listed = service.listed_files(repository_id, root, files);
        if let Some(live) = list_of_request(root) {
            service.hybrid_graphs.forget_outdated(root, &live);
        }
        let live = live_files_in_request(root, files);
        let are_confirmed = live.is_some_and(|live| listed.confirm(&live));
        let files = listed.candidates(include_hidden);
        (files, (!are_confirmed).then_some(listed))
    }
}

/// Whether a directory between `root` and one of the files is a link, or a file is not below `root`.
fn has_linked_directory(root: &Path, files: &[Arc<SearchCandidateFile>]) -> bool {
    let mut directories = FxHashSet::default();
    let mut previous = None;
    for file in files {
        let Some(mut directory) = file.absolute_path.parent() else {
            return true;
        };
        // Files are sorted, so most of them are in the same directory as the one before.
        if previous.replace(directory.as_os_str()) == Some(directory.as_os_str()) {
            continue;
        }
        while directory != root && directories.insert(directory.as_os_str()) {
            let Some(above) = directory.parent() else {
                return true;
            };
            directory = above;
        }
    }
    directories
        .into_par_iter()
        .any(|directory| fs::symlink_metadata(directory).is_ok_and(|found| found.is_symlink()))
}

/// A symlink in any path component defeats bulk confirmation: its target may escape `root`.
fn confirm_unlinked_files(root: &Path, files: &[Arc<SearchCandidateFile>], now: Moment) -> bool {
    let settled = settled_before(SystemTime::now());
    !has_linked_directory(root, files)
        && files.par_iter().all(|file| {
            let Ok(metadata) = fs::symlink_metadata(&file.absolute_path) else {
                return false;
            };
            if metadata.is_symlink() {
                return false;
            }
            confirm(file, &metadata, now, settled);
            true
        })
}

fn confirm(file: &SearchCandidateFile, metadata: &fs::Metadata, now: Moment, settled: SystemTime) {
    if let Some(state) = FileState::of(metadata) {
        file.pieces.confirm(state, now, settled);
    }
}

fn drop_candidate_files_outside_root(
    repository_id: &str,
    root: &Path,
    candidates: &mut SearchCandidateFiles,
    are_confirmed: bool,
    listed_at: Moment,
    diagnostics: &mut SearchExecutionDiagnostics,
) {
    let canonical_root = fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let resolves_inside_root = |path: &Path| match fs::canonicalize(path) {
        Ok(canonical_path) => canonical_path.starts_with(&canonical_root),
        Err(_) => true,
    };
    // With unlinked ancestors, only file symlinks need individual target resolution.
    let resolved_directories = has_linked_directory(root, candidates).then(|| {
        candidates
            .iter()
            .filter_map(|file| file.absolute_path.parent())
            .collect::<HashSet<_>>()
            .into_par_iter()
            .map(|directory| (directory, resolves_inside_root(directory)))
            .collect::<HashMap<_, _>>()
    });
    if are_confirmed && resolved_directories.is_none() {
        return;
    }
    let settled = settled_before(SystemTime::now());
    let inside_root = candidates
        .par_iter()
        .map(|file| {
            let path = file.absolute_path.as_path();
            // A confirmed file was found by the walk, which leaves out links.
            match (!are_confirmed).then(|| fs::symlink_metadata(path)) {
                Some(Ok(metadata)) if metadata.is_symlink() => {
                    if let Ok(target) = fs::metadata(path) {
                        confirm(file, &target, listed_at, settled);
                    }
                    return resolves_inside_root(path);
                }
                Some(Ok(metadata)) => confirm(file, &metadata, listed_at, settled),
                Some(Err(_)) | None => {}
            }
            resolved_directories.as_ref().is_none_or(|directories| {
                let directory = path.parent().and_then(|parent| directories.get(parent));
                directory
                    .copied()
                    .unwrap_or_else(|| resolves_inside_root(path))
            })
        })
        .collect::<Vec<_>>();
    if inside_root.iter().all(|inside_root| *inside_root) {
        return;
    }
    let mut kept = Vec::with_capacity(candidates.len());
    for (file, inside_root) in candidates.iter().zip(inside_root) {
        if inside_root {
            kept.push(Arc::clone(file));
            continue;
        }
        diagnostics.entries.push(SearchDiagnostic {
            repository_id: repository_id.to_owned(),
            path: Some(file.relative_path.clone()),
            kind: SearchDiagnosticKind::Read,
            message:
                "skipped search candidate whose canonical target is outside the repository root"
                    .to_owned(),
        });
    }
    *candidates = Arc::new(kept);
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
    fn candidate_files_that_escape_by_symlink_are_dropped() {
        let workspace = temp_search_root("candidate-symlink-escape");
        let repo_root = workspace.join("repo");
        let src_root = repo_root.join("src");
        fs::create_dir_all(&src_root).expect("failed to create repo fixture");
        let outside_path = workspace.join("outside-secret.rs");
        fs::write(&outside_path, "pub fn outside_secret() {}\n")
            .expect("failed to seed outside fixture");
        let deep_path = workspace.join("other/deep.rs");
        fs::create_dir(workspace.join("other"))
            .and_then(|()| fs::write(&deep_path, "pub fn deep_secret() {}\n"))
            .expect("failed to seed nested outside fixture");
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
            "src/linked/other/deep.rs",
            "src/linked/outside-secret.rs",
            "src/missing.rs",
        ];
        let files = paths.map(|path| (path.to_owned(), repo_root.join(path)));
        let mut candidates = candidate_files(files.into());
        let listed_at = Moment::now();
        drop_candidate_files_outside_root(
            "repo",
            &repo_root,
            &mut candidates,
            false,
            listed_at,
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
        assert!(skipped.eq([
            Some("src/leak.rs"),
            Some("src/linked/other/deep.rs"),
            Some("src/linked/outside-secret.rs"),
        ]));

        let _ = fs::remove_dir_all(&workspace);
    }
}
