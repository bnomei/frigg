//! Precise graph discovery, ingest, and process-wide cache reuse.
//!
//! SCIP data depends on the SCIP files and the precise config only, so it stays cached while source
//! files change. Concurrent requests share one load, and the cache has a byte budget.
//!
//! An index that Frigg makes itself counts only as long as it fits the sources, and is written again
//! after most edits. So it is a part of its own, and the other SCIP files stay loaded meanwhile.

use std::collections::HashMap;
use std::io;

use super::own_index::{FileParts, read_text};
use super::symbol_index::lock;
use super::*;
use crate::graph::ScipEncoding;
use crate::languages::resolver_named;

impl FriggMcpServer {
    pub(in crate::mcp::server) fn scip_candidate_directories(root: &Path) -> [PathBuf; 1] {
        [root.join(".frigg/scip")]
    }

    pub(in crate::mcp::server) fn system_time_to_unix_nanos(
        system_time: SystemTime,
    ) -> Option<u64> {
        system_time
            .duration_since(UNIX_EPOCH)
            .ok()
            .and_then(|duration| u64::try_from(duration.as_nanos()).ok())
    }

    pub(in crate::mcp::server) fn root_signature(file_digests: &[FileMetadataDigest]) -> String {
        let mut hasher = DeterministicSignatureHasher::new();
        for digest in file_digests {
            hasher.write_str(&digest.path.to_string_lossy());
            hasher.write_u64(digest.size_bytes);
            hasher.write_optional_u64(digest.mtime_ns);
        }
        hasher.finish_hex()
    }

    pub(in crate::mcp::server) fn scip_signature(
        artifact_digests: &[ScipArtifactDigest],
    ) -> String {
        let mut hasher = DeterministicSignatureHasher::new();
        for artifact in artifact_digests {
            hasher.write_str(&artifact.path.to_string_lossy());
            hasher.write_str(artifact.format.as_str());
            hasher.write_u64(artifact.size_bytes);
            hasher.write_optional_u64(artifact.mtime_ns);
        }
        hasher.finish_hex()
    }

    pub(in crate::mcp::server) fn collect_scip_artifact_digests(
        root: &Path,
    ) -> ScipArtifactDiscovery {
        let mut artifacts = Vec::new();
        let mut candidate_directories = Vec::new();
        let canonical_root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
        for directory in Self::scip_candidate_directories(root) {
            candidate_directories.push(directory.display().to_string());
            let read_dir = match fs::read_dir(&directory) {
                Ok(read_dir) => read_dir,
                Err(_) => continue,
            };

            for entry in read_dir {
                let entry = match entry {
                    Ok(entry) => entry,
                    Err(_) => continue,
                };
                let path = entry.path();
                let Some(format) = ScipArtifactFormat::from_path(&path) else {
                    continue;
                };
                if !Self::scip_artifact_path_within_root(&canonical_root, &path) {
                    continue;
                }
                let metadata = match entry.metadata() {
                    Ok(metadata) => metadata,
                    Err(_) => continue,
                };
                if !metadata.is_file() {
                    continue;
                }
                let mtime_ns = metadata
                    .modified()
                    .ok()
                    .and_then(Self::system_time_to_unix_nanos);
                artifacts.push(ScipArtifactDigest {
                    path,
                    format,
                    size_bytes: metadata.len(),
                    mtime_ns,
                });
            }
        }

        artifacts.sort_by(|left, right| {
            left.path
                .cmp(&right.path)
                .then(left.size_bytes.cmp(&right.size_bytes))
                .then(left.mtime_ns.cmp(&right.mtime_ns))
        });
        artifacts.dedup_by(|left, right| left.path == right.path);
        ScipArtifactDiscovery {
            candidate_directories,
            artifact_digests: artifacts,
        }
    }

    pub(super) fn scip_artifact_path_within_root(canonical_root: &Path, path: &Path) -> bool {
        path.canonicalize()
            .map(|canonical_path| canonical_path.starts_with(canonical_root))
            .unwrap_or(false)
    }

    /// Also returns the hashes of the documents in an index that Frigg makes itself.
    fn ingest_precise_artifacts_for_repository(
        graph: &mut SymbolGraph,
        workspace_root: &Path,
        repository_id: &str,
        discovery: &ScipArtifactDiscovery,
        budgets: FindReferencesResourceBudgets,
    ) -> Result<(PreciseIngestStats, HashMap<String, String>), ErrorData> {
        let precise_config = Self::load_workspace_precise_config(workspace_root);
        let ingest_matcher = Self::compile_workspace_precise_exclude_matcher(
            workspace_root,
            &precise_config.ingest_excludes,
        );
        let artifact_digests = discovery
            .artifact_digests
            .iter()
            .filter(|digest| {
                !Self::workspace_precise_excludes_path(
                    workspace_root,
                    &digest.path,
                    ingest_matcher.as_ref(),
                    false,
                )
            })
            .collect::<Vec<_>>();
        let discovered_bytes = artifact_digests
            .iter()
            .fold(0u64, |acc, digest| acc.saturating_add(digest.size_bytes));
        let mut stats = PreciseIngestStats {
            candidate_directories: discovery.candidate_directories.clone(),
            discovered_artifacts: artifact_digests
                .iter()
                .take(Self::PRECISE_DISCOVERY_SAMPLE_LIMIT)
                .map(|digest| digest.path.display().to_string())
                .collect(),
            artifacts_discovered: artifact_digests.len(),
            artifacts_discovered_bytes: discovered_bytes,
            ..PreciseIngestStats::default()
        };
        let max_artifacts = Self::usize_to_u64(budgets.scip_max_artifacts);
        if stats.artifacts_discovered > budgets.scip_max_artifacts {
            return Err(Self::find_references_resource_budget_error(
                "scip",
                "scip_artifact_count",
                "find_references SCIP artifact count exceeds configured budget",
                json!({
                    "repository_id": repository_id,
                    "actual": Self::usize_to_u64(stats.artifacts_discovered),
                    "limit": max_artifacts,
                }),
            ));
        }

        let max_artifact_bytes = Self::usize_to_u64(budgets.scip_max_artifact_bytes);
        let max_total_bytes = Self::usize_to_u64(budgets.scip_max_total_bytes);
        if discovered_bytes > max_total_bytes {
            warn!(
                repository_id,
                discovered_bytes,
                max_total_bytes,
                "scip discovery bytes exceed configured budget; precise ingest may degrade to heuristic fallback"
            );
        }

        let started_at = Instant::now();
        let max_elapsed = Duration::from_millis(budgets.scip_max_elapsed_ms);
        let mut processed_artifacts = 0usize;
        let mut processed_bytes = 0u64;
        let total_artifacts = artifact_digests.len();
        let read_source = |path: &str| {
            let path = workspace_root.join(path);
            Self::navigation_path_within_root(workspace_root, &path)
                .then(|| read_text(workspace_root, &path))
                .flatten()
        };
        let mut overlay = graph.scip_overlay(repository_id);
        overlay.read_source = Some(&read_source);
        let mut document_hashes = HashMap::new();

        for (artifact_index, artifact_digest) in artifact_digests.iter().enumerate() {
            if started_at.elapsed() > max_elapsed {
                let elapsed_ms =
                    u64::try_from(started_at.elapsed().as_millis()).unwrap_or(u64::MAX);
                let skipped_artifacts = total_artifacts.saturating_sub(artifact_index);
                let skipped_bytes = artifact_digests[artifact_index..]
                    .iter()
                    .fold(0u64, |acc, digest| acc.saturating_add(digest.size_bytes));
                warn!(
                    repository_id,
                    actual_elapsed_ms = elapsed_ms,
                    limit_elapsed_ms = budgets.scip_max_elapsed_ms,
                    processed_artifacts,
                    bytes_processed = processed_bytes,
                    skipped_artifacts,
                    skipped_bytes,
                    "scip processing exceeded time budget; degrading precise path to heuristic fallback"
                );
                stats.artifacts_failed = stats.artifacts_failed.saturating_add(skipped_artifacts);
                stats.artifacts_failed_bytes =
                    stats.artifacts_failed_bytes.saturating_add(skipped_bytes);
                Self::push_precise_failure_sample(
                    &mut stats,
                    "<scip-processing-budget>".to_owned(),
                    "ingest_budget_elapsed_ms",
                    format!(
                        "scip processing elapsed_ms={} exceeded limit={} after processing {} artifacts and {} bytes; skipped {} artifacts and {} bytes",
                        elapsed_ms,
                        budgets.scip_max_elapsed_ms,
                        processed_artifacts,
                        processed_bytes,
                        skipped_artifacts,
                        skipped_bytes
                    ),
                );
                break;
            }

            // Of an own index, only a part may count. It has its turn when the file is open.
            let own = OwnIndex::at(workspace_root, &artifact_digest.path);
            if own.is_none() && artifact_digest.size_bytes > max_artifact_bytes {
                warn!(
                    repository_id,
                    path = %artifact_digest.path.display(),
                    actual_bytes = artifact_digest.size_bytes,
                    limit_bytes = max_artifact_bytes,
                    "skipping scip artifact that exceeds per-file byte budget"
                );
                stats.artifacts_failed += 1;
                stats.artifacts_failed_bytes = stats
                    .artifacts_failed_bytes
                    .saturating_add(artifact_digest.size_bytes);
                Self::push_precise_failure_sample(
                    &mut stats,
                    artifact_digest.path.display().to_string(),
                    "artifact_budget_bytes",
                    format!(
                        "artifact bytes {} exceed configured per-file limit {}",
                        artifact_digest.size_bytes, max_artifact_bytes
                    ),
                );
                continue;
            }
            let projected_processed_bytes =
                processed_bytes.saturating_add(artifact_digest.size_bytes);
            if projected_processed_bytes > max_total_bytes {
                warn!(
                    repository_id,
                    path = %artifact_digest.path.display(),
                    projected_processed_bytes,
                    limit_bytes = max_total_bytes,
                    "skipping scip artifact because cumulative byte budget would be exceeded"
                );
                stats.artifacts_failed += 1;
                stats.artifacts_failed_bytes = stats
                    .artifacts_failed_bytes
                    .saturating_add(artifact_digest.size_bytes);
                Self::push_precise_failure_sample(
                    &mut stats,
                    artifact_digest.path.display().to_string(),
                    "artifact_budget_total_bytes",
                    format!(
                        "projected cumulative bytes {} exceed configured total limit {}",
                        projected_processed_bytes, max_total_bytes
                    ),
                );
                continue;
            }
            processed_bytes = projected_processed_bytes;

            let opened = match own {
                Some(own) => own.open_intact().map(|index| {
                    document_hashes = index.hashes();
                    index.into_payload()
                }),
                None => {
                    workspace_file::open(workspace_root, &artifact_digest.path).and_then(|file| {
                        let bytes = file.metadata()?.len();
                        Ok(FileParts::new(std::iter::once(0..bytes), file))
                    })
                }
            };
            let payload = match opened {
                Ok(opened) => opened,
                Err(err) => {
                    warn!(
                        repository_id,
                        path = %artifact_digest.path.display(),
                        error = %err,
                        "failed to read scip artifact payload while resolving references"
                    );
                    stats.artifacts_failed += 1;
                    stats.artifacts_failed_bytes = stats
                        .artifacts_failed_bytes
                        .saturating_add(artifact_digest.size_bytes);
                    Self::push_precise_failure_sample(
                        &mut stats,
                        artifact_digest.path.display().to_string(),
                        "read_payload",
                        err.to_string(),
                    );
                    continue;
                }
            };
            let payload_bytes = payload.len();
            if payload_bytes > max_artifact_bytes {
                warn!(
                    repository_id,
                    path = %artifact_digest.path.display(),
                    actual_bytes = payload_bytes,
                    limit_bytes = max_artifact_bytes,
                    "skipping scip artifact payload that exceeds per-file byte budget after opening it"
                );
                stats.artifacts_failed += 1;
                stats.artifacts_failed_bytes =
                    stats.artifacts_failed_bytes.saturating_add(payload_bytes);
                Self::push_precise_failure_sample(
                    &mut stats,
                    artifact_digest.path.display().to_string(),
                    "payload_budget_bytes",
                    format!(
                        "payload bytes {} exceed configured per-file limit {}",
                        payload_bytes, max_artifact_bytes
                    ),
                );
                continue;
            }

            let artifact_label = artifact_digest.path.to_string_lossy().into_owned();
            let ingest_result = overlay.add(
                &artifact_label,
                artifact_digest.format.encoding(),
                payload,
                Self::scip_budgets(budgets),
            );
            match ingest_result {
                Ok(_) => {
                    stats.artifacts_ingested += 1;
                    stats.artifacts_ingested_bytes =
                        stats.artifacts_ingested_bytes.saturating_add(payload_bytes);
                }
                Err(err) => {
                    if let ScipIngestError::ResourceBudgetExceeded { diagnostic } = &err {
                        warn!(
                            repository_id,
                            path = %artifact_digest.path.display(),
                            budget_code = diagnostic.code.as_str(),
                            actual = diagnostic.actual,
                            limit = diagnostic.limit,
                            detail = %diagnostic.message,
                            "scip ingest exceeded resource budget; degrading precise path to heuristic fallback"
                        );
                        stats.artifacts_failed += 1;
                        stats.artifacts_failed_bytes =
                            stats.artifacts_failed_bytes.saturating_add(payload_bytes);
                        Self::push_precise_failure_sample(
                            &mut stats,
                            artifact_digest.path.display().to_string(),
                            &format!("ingest_budget_{}", diagnostic.code.as_str()),
                            format!(
                                "ingest budget {} exceeded (actual={}, limit={}): {}",
                                diagnostic.code.as_str(),
                                diagnostic.actual,
                                diagnostic.limit,
                                diagnostic.message
                            ),
                        );
                        continue;
                    }
                    warn!(
                        repository_id,
                        path = %artifact_digest.path.display(),
                        error = %err,
                        "failed to ingest scip artifact while resolving references"
                    );
                    stats.artifacts_failed += 1;
                    stats.artifacts_failed_bytes =
                        stats.artifacts_failed_bytes.saturating_add(payload_bytes);
                    let stage = match err {
                        ScipIngestError::ReadFailed { .. } => "read_payload",
                        _ => "ingest_payload",
                    };
                    Self::push_precise_failure_sample(
                        &mut stats,
                        artifact_digest.path.display().to_string(),
                        stage,
                        err.to_string(),
                    );
                }
            }
            processed_artifacts = processed_artifacts.saturating_add(1);
        }
        overlay.finish();

        Ok((stats, document_hashes))
    }

    fn precise_config_digest(root: &Path) -> Option<(u64, Option<u64>)> {
        let metadata = fs::metadata(root.join(PRECISE_WORKSPACE_CONFIG_FILE)).ok()?;
        let modified = metadata.modified().ok();
        Some((
            metadata.len(),
            modified.and_then(Self::system_time_to_unix_nanos),
        ))
    }

    /// The SCIP files that Frigg did not make itself.
    pub(super) fn other_scip_files(root: &Path) -> ScipFileSet {
        ScipFileSet {
            resolver: None,
            discovery: Self::collect_scip_artifact_digests(root),
            config_digest: Self::precise_config_digest(root),
        }
    }

    /// The SCIP files that a request can use now, in the sets that are loaded together, and what is
    /// just being written, see [`PreciseIngestStats::being_written`].
    fn scip_file_sets(
        &self,
        repository_id: &str,
        root: &Path,
        lookup: ScipLookup<'_>,
    ) -> (Vec<ScipFileSet>, Vec<&'static str>) {
        let others = Self::other_scip_files(root);
        let (own, being_written) = self.usable_own_indexes(repository_id, root, lookup, &others);
        (std::iter::once(others).chain(own).collect(), being_written)
    }

    /// Every SCIP file that a request can use now.
    pub(in crate::mcp::server) fn usable_scip_files(
        &self,
        workspace: &AttachedWorkspace,
    ) -> ScipArtifactDiscovery {
        let (sets, _) = self.scip_file_sets(
            &workspace.repository_id,
            &workspace.root,
            ScipLookup::Status,
        );
        Self::join_scip_discoveries(sets.iter())
    }

    fn join_scip_discoveries<'a>(
        sets: impl Iterator<Item = &'a ScipFileSet>,
    ) -> ScipArtifactDiscovery {
        let mut all = ScipArtifactDiscovery::default();
        for ScipFileSet { discovery, .. } in sets {
            all.candidate_directories
                .extend_from_slice(&discovery.candidate_directories);
            all.artifact_digests
                .extend_from_slice(&discovery.artifact_digests);
        }
        all
    }

    /// Returns the cached SCIP data if it is what a request would load now.
    pub(in crate::mcp::server) fn cached_precise_graph(
        &self,
        repository_id: &str,
        root: &Path,
    ) -> Option<Arc<CachedPreciseGraph>> {
        let (sets, _) = self.scip_file_sets(repository_id, root, ScipLookup::Status);
        self.cached_scip_data(repository_id, &sets)
    }

    fn cached_scip_data(
        &self,
        repository_id: &str,
        sets: &[ScipFileSet],
    ) -> Option<Arc<CachedPreciseGraph>> {
        self.cache_state
            .precise_graph_cache
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(repository_id)
            .filter(|cached| cached.parts.iter().map(|part| &part.files).eq(sets))
    }

    pub(in crate::mcp::server) fn precise_graph_for_corpus(
        &self,
        corpus: &RepositorySymbolCorpus,
        budgets: FindReferencesResourceBudgets,
    ) -> Result<CachedPreciseGraph, ErrorData> {
        let lookup = ScipLookup::Question(&corpus.root_signature);
        self.load_precise_graph(&corpus.repository_id, &corpus.root, lookup, budgets)
    }

    /// The SCIP data for a question about a name in a file.
    ///
    /// For a file of a language that an index does not have, it is no coverage, and does not tell why
    /// precise data is missing. Nobody knows which languages a broken index has, and an index of another
    /// tool can have some that Frigg does not know. If there is none of another tool, the data tells
    /// where Frigg looked for it.
    pub(in crate::mcp::server) fn precise_graph_for_file(
        mut data: CachedPreciseGraph,
        path: &str,
    ) -> CachedPreciseGraph {
        let has_file = |name: &str| {
            resolver_named(name)
                .is_some_and(|own| own.role_of(path) == Some(frigg_scip::Role::Source))
        };
        let language = SymbolLanguage::of_names_in(Path::new(path));
        let has_language = |part: &LoadedScipFiles| {
            let stats = &part.ingest_stats;
            stats.artifacts_ingested == 0
                || stats.artifacts_failed > 0
                || language.is_none_or(|language| part.languages.contains(&language))
        };
        let mut ingest_stats =
            Self::ingest_stats_of(data.parts.iter().filter(|part| match part.files.resolver {
                Some(name) => has_file(name),
                None => has_language(part),
            }));
        ingest_stats.being_written = data.ingest_stats.being_written;
        ingest_stats.being_written.retain(|name| has_file(name));
        data.coverage_mode = Self::precise_coverage_mode(&ingest_stats);
        data.ingest_stats = ingest_stats;
        data
    }

    fn ingest_stats_of<'a>(
        parts: impl Iterator<Item = &'a Arc<LoadedScipFiles>>,
    ) -> PreciseIngestStats {
        let mut ingest_stats = PreciseIngestStats::default();
        for part in parts {
            ingest_stats.add(&part.ingest_stats);
        }
        ingest_stats
    }

    pub(in crate::mcp::server) fn precise_graph_for_repository_root(
        &self,
        repository_id: &str,
        root: &Path,
        budgets: FindReferencesResourceBudgets,
    ) -> Result<CachedPreciseGraph, ErrorData> {
        self.load_precise_graph(repository_id, root, ScipLookup::Status, budgets)
    }

    /// Returns the SCIP data of a repository, loading it at most once for all waiting requests, and
    /// only the sets of files that changed.
    ///
    /// Decoding a large SCIP file takes about a second and several times the memory of the result.
    pub(in crate::mcp::server) fn load_precise_graph(
        &self,
        repository_id: &str,
        root: &Path,
        lookup: ScipLookup<'_>,
        budgets: FindReferencesResourceBudgets,
    ) -> Result<CachedPreciseGraph, ErrorData> {
        let answer = |cached: Arc<CachedPreciseGraph>, being_written| {
            let mut data = (*cached).clone();
            data.ingest_stats.being_written = being_written;
            Ok(data)
        };
        let (sets, being_written) = self.scip_file_sets(repository_id, root, lookup);
        if let Some(cached) = self.cached_scip_data(repository_id, &sets) {
            return answer(cached, being_written);
        }
        let builds = self.symbol_corpus_builds(repository_id);
        let _one_load = lock(&builds.precise_graph_load);
        let (sets, being_written) = self.scip_file_sets(repository_id, root, lookup);
        if let Some(cached) = self.cached_scip_data(repository_id, &sets) {
            return answer(cached, being_written);
        }

        // What is outdated goes before its successor is loaded, except for own indexes. Their next
        // version takes over most of the last one, so nothing else may hold on to that any more.
        let cached = self.take_cached_precise_graph(repository_id);
        let mut kept = cached.map_or_else(Vec::new, |cached| {
            let CachedPreciseGraph {
                mut parts,
                outdated,
                ..
            } = Arc::unwrap_or_clone(cached);
            parts.extend(outdated);
            parts
        });
        kept.retain(|part| sets.contains(&part.files) || part.files.resolver.is_some());
        let mut parts = Vec::with_capacity(sets.len());
        for files in sets {
            let mut take = |is_meant: &dyn Fn(&ScipFileSet) -> bool| {
                let index = kept.iter().position(|part| is_meant(&part.files))?;
                Some(kept.swap_remove(index))
            };
            if let Some(part) = take(&|kept| *kept == files) {
                parts.push(part);
                continue;
            }
            let is_last = |kept: &ScipFileSet| {
                files.resolver.is_some()
                    && kept.resolver == files.resolver
                    && kept.config_digest == files.config_digest
            };
            let last = take(&is_last).and_then(|last| {
                let own = OwnIndex::at(root, &files.discovery.artifact_digests.first()?.path)?;
                Self::update_own_index(repository_id, &own, &files, last, budgets)
            });
            parts.push(Arc::new(match last {
                Some(part) => part,
                None => Self::load_scip_files(repository_id, root, files, budgets)?,
            }));
        }
        kept.retain(|part| {
            let resolver = part.files.resolver;
            resolver.is_some_and(|resolver| being_written.contains(&resolver))
        });
        answer(
            self.cache_scip_data(repository_id, parts, kept),
            being_written,
        )
    }

    /// Loads only the documents of an own index that changed since `last` was loaded. Returns `None`
    /// if everything has to be loaded, because that is not faster or this does not work.
    pub(super) fn update_own_index(
        repository_id: &str,
        own: &OwnIndex<'_>,
        files: &ScipFileSet,
        last: Arc<LoadedScipFiles>,
        budgets: FindReferencesResourceBudgets,
    ) -> Option<LoadedScipFiles> {
        let mut index = own.open()?;
        let document_hashes = index.hashes();
        let changed = document_hashes.iter();
        let changed = changed.filter(|(path, hash)| last.document_hashes.get(*path) != Some(hash));
        let changed = changed.map(|(path, _)| path).collect::<Vec<_>>();
        let outdated = last.document_hashes.iter();
        let outdated = outdated.filter(|(path, hash)| document_hashes.get(*path) != Some(hash));
        let outdated = outdated.map(|(path, _)| path.clone()).collect();
        let bytes = index.bytes();
        // Strings that nothing uses any more stay in memory. The index was written anew if its file is
        // smaller now, so to load all of it then keeps them below the size of what is outdated there.
        let size = |files: &ScipFileSet| files.discovery.artifact_digests[0].size_bytes;
        if last.ingest_stats.artifacts_ingested == 0
            || size(files) < size(&last.files)
            || index.bytes_of(changed.iter().copied()) > bytes / 4
            || bytes > Self::usize_to_u64(budgets.scip_max_artifact_bytes)
            || document_hashes.len() > budgets.scip_max_documents_per_artifact
        {
            return None;
        }
        let mut payload = Vec::new();
        for path in changed {
            payload.extend(index.document(path).ok()?);
        }
        let mut newer = SymbolGraph::default();
        let mut overlay = newer.scip_overlay(repository_id);
        let (label, encoding) = (own.path().display().to_string(), ScipEncoding::Protobuf);
        let budgets = Self::scip_budgets(budgets);
        overlay
            .add(&label, encoding, io::Cursor::new(payload), budgets)
            .ok()?;
        overlay.finish();
        let last = Arc::unwrap_or_clone(last);
        let graph = last
            .graph
            .with_documents_of(repository_id, newer, &outdated)?;
        Some(LoadedScipFiles {
            files: files.clone(),
            languages: graph.precise_languages(repository_id),
            graph,
            ingest_stats: PreciseIngestStats {
                artifacts_discovered_bytes: bytes,
                artifacts_ingested_bytes: bytes,
                ..last.ingest_stats
            },
            document_hashes,
        })
    }

    fn scip_budgets(budgets: FindReferencesResourceBudgets) -> ScipResourceBudgets {
        ScipResourceBudgets {
            max_payload_bytes: budgets.scip_max_artifact_bytes,
            max_documents: budgets.scip_max_documents_per_artifact,
            max_elapsed_ms: budgets.scip_max_elapsed_ms,
        }
    }

    pub(super) fn load_scip_files(
        repository_id: &str,
        root: &Path,
        files: ScipFileSet,
        budgets: FindReferencesResourceBudgets,
    ) -> Result<LoadedScipFiles, ErrorData> {
        let mut graph = SymbolGraph::default();
        let (ingest_stats, document_hashes) = Self::ingest_precise_artifacts_for_repository(
            &mut graph,
            root,
            repository_id,
            &files.discovery,
            budgets,
        )?;
        let coverage_mode = Self::precise_coverage_mode(&ingest_stats);
        if coverage_mode == PreciseCoverageMode::Partial {
            warn!(
                repository_id,
                artifacts_ingested = ingest_stats.artifacts_ingested,
                artifacts_failed = ingest_stats.artifacts_failed,
                "retaining partial precise graph because some SCIP artifacts ingested successfully"
            );
        }
        if coverage_mode == PreciseCoverageMode::None && ingest_stats.artifacts_failed > 0 {
            warn!(
                repository_id,
                artifacts_ingested = ingest_stats.artifacts_ingested,
                artifacts_failed = ingest_stats.artifacts_failed,
                "precise graph has no usable artifact data after SCIP ingest failures"
            );
        }
        Ok(LoadedScipFiles {
            files,
            languages: graph.precise_languages(repository_id),
            graph,
            ingest_stats,
            document_hashes,
        })
    }

    /// Puts the parts together, which copies none of their data.
    fn cache_scip_data(
        &self,
        repository_id: &str,
        parts: Vec<Arc<LoadedScipFiles>>,
        outdated: Vec<Arc<LoadedScipFiles>>,
    ) -> Arc<CachedPreciseGraph> {
        let graph = SymbolGraph::sharing_precise_data(parts.iter().map(|part| &part.graph));
        let ingest_stats = Self::ingest_stats_of(parts.iter());
        let outdated_bytes = outdated
            .iter()
            .map(|part| part.graph.estimated_heap_bytes());
        let bytes = graph.estimated_heap_bytes() + outdated_bytes.sum::<usize>();
        let cached = Arc::new(CachedPreciseGraph {
            graph: Arc::new(graph),
            coverage_mode: Self::precise_coverage_mode(&ingest_stats),
            ingest_stats,
            discovery: Self::join_scip_discoveries(parts.iter().map(|part| &part.files)),
            parts,
            outdated,
        });
        self.cache_state
            .precise_graph_cache
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(repository_id.to_owned(), Arc::clone(&cached), bytes);
        cached
    }

    /// Drops the loaded version of an own index if it takes more than `room` bytes.
    ///
    /// The other parts stay, and with them the sign that the repository is in use, so that the next
    /// version is loaded as soon as it is written.
    pub(super) fn unload_own_index_above(&self, repository_id: &str, resolver: &str, room: u64) {
        let builds = self.symbol_corpus_builds(repository_id);
        // A load that is still going would put it back.
        let _no_load = lock(&builds.precise_graph_load);
        let cached = self
            .cache_state
            .precise_graph_cache
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(repository_id);
        let Some(cached) = cached else {
            return;
        };
        let is_other = |part: &&Arc<LoadedScipFiles>| part.files.resolver != Some(resolver);
        let own = cached.parts.iter().chain(&cached.outdated);
        let own = own.filter(|part| !is_other(part));
        let bytes = own.map(|part| part.graph.estimated_heap_bytes()).sum();
        if Self::usize_to_u64(bytes) > room {
            let [parts, outdated] = [&cached.parts, &cached.outdated]
                .map(|parts| parts.iter().filter(is_other).cloned().collect());
            self.cache_scip_data(repository_id, parts, outdated);
        }
    }

    pub(in crate::mcp::server) fn take_cached_precise_graph(
        &self,
        repository_id: &str,
    ) -> Option<Arc<CachedPreciseGraph>> {
        self.cache_state
            .precise_graph_cache
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(repository_id)
    }

    /// Lets the next request load SCIP files again that failed, for example because the machine
    /// was too busy to decode them in time.
    pub(in crate::mcp::server) fn retry_failed_precise_artifacts(&self, repository_id: &str) {
        let cached = self
            .cache_state
            .precise_graph_cache
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(repository_id);
        if let Some(cached) = cached.filter(|cached| cached.ingest_stats.artifacts_failed > 0) {
            let mut parts = cached.parts.clone();
            parts.retain(|part| part.ingest_stats.artifacts_failed == 0);
            self.cache_scip_data(repository_id, parts, cached.outdated.clone());
        }
    }
}
