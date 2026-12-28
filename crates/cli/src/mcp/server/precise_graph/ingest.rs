//! Precise graph discovery, ingest, and process-wide cache reuse.
//!
//! SCIP data depends on the SCIP files and the precise config only, so it stays cached while source
//! files change. Concurrent requests share one load, and the cache has a byte budget.

use super::symbol_index::lock;
use super::*;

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

    fn scip_artifact_path_within_root(canonical_root: &Path, path: &Path) -> bool {
        path.canonicalize()
            .map(|canonical_path| canonical_path.starts_with(canonical_root))
            .unwrap_or(false)
    }

    fn ingest_precise_artifacts_for_repository(
        graph: &mut SymbolGraph,
        workspace_root: &Path,
        repository_id: &str,
        discovery: &ScipArtifactDiscovery,
        budgets: FindReferencesResourceBudgets,
    ) -> Result<PreciseIngestStats, ErrorData> {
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
        let mut overlay = graph.scip_overlay(repository_id);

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

            if artifact_digest.size_bytes > max_artifact_bytes {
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

            let opened = fs::File::open(&artifact_digest.path)
                .and_then(|file| file.metadata().map(|metadata| (file, metadata.len())));
            let (payload, payload_bytes) = match opened {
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
            let encoding = match artifact_digest.format {
                ScipArtifactFormat::Json => ScipEncoding::Json,
                ScipArtifactFormat::Protobuf => ScipEncoding::Protobuf,
            };
            let ingest_result = overlay.add(
                &artifact_label,
                encoding,
                payload,
                ScipResourceBudgets {
                    max_payload_bytes: budgets.scip_max_artifact_bytes,
                    max_documents: budgets.scip_max_documents_per_artifact,
                    max_elapsed_ms: budgets.scip_max_elapsed_ms,
                },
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

        Ok(stats)
    }

    fn precise_config_digest(root: &Path) -> Option<(u64, Option<u64>)> {
        let metadata = fs::metadata(root.join(PRECISE_WORKSPACE_CONFIG_FILE)).ok()?;
        let modified = metadata.modified().ok();
        Some((
            metadata.len(),
            modified.and_then(Self::system_time_to_unix_nanos),
        ))
    }

    /// Returns the cached SCIP data if the SCIP files and the precise config are still the same.
    pub(in crate::mcp::server) fn cached_precise_graph(
        &self,
        repository_id: &str,
        root: &Path,
    ) -> Option<Arc<CachedPreciseGraph>> {
        let cached = self
            .cache_state
            .precise_graph_cache
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(repository_id)?;
        let is_current = Self::collect_scip_artifact_digests(root).artifact_digests
            == cached.discovery.artifact_digests
            && Self::precise_config_digest(root) == cached.config_digest;
        is_current.then_some(cached)
    }

    pub(in crate::mcp::server) fn precise_graph_for_corpus(
        &self,
        corpus: &RepositorySymbolCorpus,
        budgets: FindReferencesResourceBudgets,
    ) -> Result<CachedPreciseGraph, ErrorData> {
        self.precise_graph_for_repository_root(&corpus.repository_id, &corpus.root, budgets)
    }

    /// Returns the SCIP data of a repository, loading it at most once for all waiting requests.
    ///
    /// Decoding a large SCIP file takes about a second and several times the memory of the result.
    pub(in crate::mcp::server) fn precise_graph_for_repository_root(
        &self,
        repository_id: &str,
        root: &Path,
        budgets: FindReferencesResourceBudgets,
    ) -> Result<CachedPreciseGraph, ErrorData> {
        if let Some(cached) = self.cached_precise_graph(repository_id, root) {
            return Ok((*cached).clone());
        }
        let builds = self.symbol_corpus_builds(repository_id);
        let _one_load = lock(&builds.precise_graph_load);
        if let Some(cached) = self.cached_precise_graph(repository_id, root) {
            return Ok((*cached).clone());
        }

        drop(self.take_cached_precise_graph(repository_id));
        let config_digest = Self::precise_config_digest(root);
        let discovery = Self::collect_scip_artifact_digests(root);
        let mut graph = SymbolGraph::default();
        let ingest_stats = Self::ingest_precise_artifacts_for_repository(
            &mut graph,
            root,
            repository_id,
            &discovery,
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
        let bytes = graph.estimated_heap_bytes();
        let cached = CachedPreciseGraph {
            graph: Arc::new(graph),
            ingest_stats,
            discovery,
            config_digest,
            coverage_mode,
        };
        self.cache_state
            .precise_graph_cache
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(repository_id.to_owned(), Arc::new(cached.clone()), bytes);
        Ok(cached)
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
        let mut cache = self
            .cache_state
            .precise_graph_cache
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if cache
            .get(repository_id)
            .is_some_and(|cached| cached.ingest_stats.artifacts_failed > 0)
        {
            cache.remove(repository_id);
        }
    }
}
