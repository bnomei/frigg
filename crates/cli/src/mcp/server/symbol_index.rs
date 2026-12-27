//! Symbol corpus construction and caching for navigation-oriented MCP tools.
//!
//! Repository corpora are expensive enough to cache across requests. The cache keeps one corpus
//! per repository within a byte budget, and concurrent requests share a single build.

use std::sync::{MutexGuard, TryLockError};

use rayon::prelude::*;

use super::*;
use crate::indexer::{SourceEvidence, SourceFacts, source_facts_key};
use crate::languages::{
    RustIndexedSourceAnalysis, analyze_rust_indexed_source, assign_blood_containers,
    blood_symbol_names,
};
use crate::storage::SourceFactsRecord;

/// Manifest state that identifies one symbol corpus and lists the files it covers.
struct SymbolCorpusManifest {
    cache_key: SymbolCorpusCacheKey,
    cache_epoch: u64,
    file_digests: Arc<Vec<FileMetadataDigest>>,
    diagnostics: RepositoryDiagnosticsSummary,
}

const CORPUS_BATCH_FILES: usize = 256;

/// Facts of one file that need the merged symbol list, computed in parallel, merged in path order.
enum SymbolFacts {
    Rust(RustIndexedSourceAnalysis),
    Blood(Vec<(usize, String)>),
}

/// Locks `mutex` and reports whether another thread held it first.
fn lock_reporting_wait<T>(mutex: &Mutex<T>) -> (MutexGuard<'_, T>, bool) {
    match mutex.try_lock() {
        Ok(guard) => (guard, false),
        Err(TryLockError::Poisoned(poisoned)) => (poisoned.into_inner(), false),
        Err(TryLockError::WouldBlock) => (
            mutex
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()),
            true,
        ),
    }
}

impl FriggMcpServer {
    fn container_symbol_index_by_index(
        symbols: &[SymbolDefinition],
        symbols_by_relative_path: &BTreeMap<String, Vec<usize>>,
    ) -> Vec<Option<usize>> {
        let mut containers = vec![None; symbols.len()];
        for file_symbol_indices in symbols_by_relative_path.values() {
            let mut ordered = file_symbol_indices.clone();
            ordered.sort_by(|left, right| {
                let left_span = &symbols[*left].span;
                let right_span = &symbols[*right].span;
                left_span
                    .start_byte
                    .cmp(&right_span.start_byte)
                    .then(right_span.end_byte.cmp(&left_span.end_byte))
                    .then(symbols[*left].stable_id.cmp(&symbols[*right].stable_id))
            });

            let mut open_containers: Vec<usize> = Vec::new();
            for symbol_index in ordered {
                while open_containers.last().is_some_and(|candidate_index| {
                    !Self::source_span_strictly_contains(
                        &symbols[*candidate_index].span,
                        &symbols[symbol_index].span,
                    )
                }) {
                    open_containers.pop();
                }
                containers[symbol_index] = open_containers.last().copied();
                open_containers.push(symbol_index);
            }
        }
        containers
    }

    pub(super) fn invalidate_repository_symbol_corpus_cache(&self, repository_id: &str) {
        self.symbol_corpus_builds(repository_id)
            .epoch
            .fetch_add(1, Ordering::Relaxed);
        self.cache_state
            .symbol_corpus_cache
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .retain(|key| key.repository_id != repository_id);
    }

    fn symbol_corpus_builds(&self, repository_id: &str) -> Arc<SymbolCorpusBuilds> {
        let mut builds = self
            .cache_state
            .symbol_corpus_builds
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(existing) = builds.get(repository_id) {
            return Arc::clone(existing);
        }
        Arc::clone(builds.entry(repository_id.to_owned()).or_default())
    }

    fn next_symbol_corpus_ticket(&self) -> u64 {
        self.cache_state
            .symbol_corpus_clock
            .fetch_add(1, Ordering::Relaxed)
            + 1
    }

    /// Returns the current symbol corpus, building it at most once for all waiting requests.
    ///
    /// A corpus of a large repository takes seconds and hundreds of megabytes to build, so each
    /// repository builds one at a time. Requests that wait share the next result, but never one
    /// whose manifest was read before they arrived. A build that has started always finishes and
    /// reaches the cache, even when its own request times out, so a retry does not start over.
    pub(super) fn collect_repository_symbol_corpus(
        &self,
        repository_id: String,
        runtime_repository_id: String,
        root: PathBuf,
    ) -> Result<Arc<RepositorySymbolCorpus>, ErrorData> {
        Self::ensure_symbol_corpus_still_wanted()?;
        let builds = self.symbol_corpus_builds(&repository_id);
        let mut ticket = self.next_symbol_corpus_ticket();
        let mut manifest =
            self.symbol_corpus_manifest(&builds, &repository_id, &runtime_repository_id, &root)?;
        if let Some(cached) = self.cached_symbol_corpus(&manifest.cache_key) {
            return Ok(cached);
        }

        let (mut latest, waited) = lock_reporting_wait(&builds.latest);
        if latest.ticket > ticket
            && let Some(corpus) = latest.corpus.upgrade()
        {
            return Ok(corpus);
        }
        Self::ensure_symbol_corpus_still_wanted()?;
        let mut cached = None;
        if waited {
            // Files may have changed during the wait, and the build that just ended may have
            // cached exactly the corpus this request needs.
            ticket = self.next_symbol_corpus_ticket();
            manifest = self.symbol_corpus_manifest(
                &builds,
                &repository_id,
                &runtime_repository_id,
                &root,
            )?;
            cached = self.cached_symbol_corpus(&manifest.cache_key);
        }
        let corpus = match cached {
            Some(corpus) => corpus,
            None => self.build_symbol_corpus(
                &builds,
                repository_id,
                runtime_repository_id,
                root,
                manifest,
            )?,
        };
        *latest = LatestSymbolCorpus {
            ticket,
            corpus: Arc::downgrade(&corpus),
        };
        Ok(corpus)
    }

    fn ensure_symbol_corpus_still_wanted() -> Result<(), ErrorData> {
        if crate::mcp::search_work_should_stop() {
            return Err(Self::timeout(
                "symbol corpus construction was cancelled",
                Some(json!({ "operation": "search_symbol" })),
            ));
        }
        Ok(())
    }

    fn cached_symbol_corpus(
        &self,
        cache_key: &SymbolCorpusCacheKey,
    ) -> Option<Arc<RepositorySymbolCorpus>> {
        self.cache_state
            .symbol_corpus_cache
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(cache_key)
    }

    fn symbol_corpus_manifest(
        &self,
        builds: &SymbolCorpusBuilds,
        repository_id: &str,
        runtime_repository_id: &str,
        root: &Path,
    ) -> Result<SymbolCorpusManifest, ErrorData> {
        let cache_epoch = builds.epoch.load(Ordering::Relaxed);
        let dirty_root = self
            .runtime_state
            .validated_manifest_candidate_cache
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .is_dirty_root(root);
        let can_trust_validated_manifest_cache = !dirty_root
            && self.repository_has_active_watch_lease(repository_id)
            && !self.repository_has_active_runtime_work(repository_id);
        let trusted_snapshot = if can_trust_validated_manifest_cache {
            Self::load_latest_cached_validated_manifest_snapshot_shared(
                root,
                runtime_repository_id,
                &self.runtime_state.validated_manifest_candidate_cache,
            )?
        } else {
            None
        };
        let validated_snapshot = match trusted_snapshot {
            Some(snapshot) => Some(snapshot),
            None => Self::load_latest_validated_manifest_snapshot_shared(
                root,
                runtime_repository_id,
                can_trust_validated_manifest_cache
                    .then_some(&self.runtime_state.validated_manifest_candidate_cache),
            )?,
        };
        let mut diagnostics = RepositoryDiagnosticsSummary::default();
        let (file_digests, manifest_token) = match validated_snapshot {
            Some(snapshot) => (
                snapshot.digests,
                format!("snapshot:{}", snapshot.snapshot_id),
            ),
            None => {
                let live_output = ManifestBuilder::default()
                    .build_metadata_with_diagnostics(root)
                    .map_err(Self::map_frigg_error)?;
                for manifest_diagnostic in &live_output.diagnostics {
                    match manifest_diagnostic.kind {
                        ManifestDiagnosticKind::Walk => diagnostics.manifest_walk_count += 1,
                        ManifestDiagnosticKind::Read => diagnostics.manifest_read_count += 1,
                    }
                }
                let live_signature = Self::root_signature(&live_output.entries);
                (
                    Arc::new(live_output.entries),
                    format!("live:{live_signature}"),
                )
            }
        };
        Ok(SymbolCorpusManifest {
            cache_key: SymbolCorpusCacheKey {
                repository_id: repository_id.to_owned(),
                manifest_token,
            },
            cache_epoch,
            file_digests,
            diagnostics,
        })
    }

    fn build_symbol_corpus(
        &self,
        builds: &SymbolCorpusBuilds,
        repository_id: String,
        runtime_repository_id: String,
        root: PathBuf,
        manifest: SymbolCorpusManifest,
    ) -> Result<Arc<RepositorySymbolCorpus>, ErrorData> {
        let SymbolCorpusManifest {
            cache_key,
            cache_epoch,
            file_digests,
            mut diagnostics,
        } = manifest;
        let root_signature = Self::symbol_corpus_root_signature(file_digests.as_ref());
        let mut source_paths = Self::manifest_source_paths_for_digests(file_digests.as_ref());
        source_paths.sort();
        drop(file_digests);

        let stored_facts = Self::stored_source_facts(&root, &runtime_repository_id);
        let mut symbols = Vec::new();
        let mut php_evidence_by_relative_path = BTreeMap::new();
        let mut blade_evidence_by_relative_path = BTreeMap::new();
        let mut canonical_symbol_name_by_stable_id = BTreeMap::new();
        // Rayon starts work from other requests only when its workers run dry, so small batches let
        // a search in another repository in between them. Merging follows the sorted path order.
        for paths in source_paths.chunks(CORPUS_BATCH_FILES) {
            let batch = paths
                .par_iter()
                .with_max_len(8)
                .map(|path| Self::current_source_facts(&root, path, &stored_facts))
                .collect::<Vec<_>>();
            for (path, facts) in paths.iter().zip(batch) {
                let Some(mut facts) = facts else {
                    diagnostics.symbol_extraction_count += 1;
                    continue;
                };
                symbols.append(&mut facts.symbols);
                let Some(evidence) = facts.evidence else {
                    continue;
                };
                if !Self::navigation_path_within_root(&root, path) {
                    continue;
                }
                let relative_path = Self::relative_display_path(&root, path);
                match evidence {
                    SourceEvidence::Php(evidence) => {
                        canonical_symbol_name_by_stable_id
                            .extend(evidence.canonical_names_by_stable_id.clone());
                        php_evidence_by_relative_path.insert(relative_path, evidence);
                    }
                    SourceEvidence::Blade(evidence) => {
                        blade_evidence_by_relative_path.insert(relative_path, evidence);
                    }
                }
            }
        }
        drop(stored_facts);
        let symbols_by_relative_path = Self::symbols_by_relative_path(&root, &symbols);
        let symbol_index_by_stable_id = Self::symbol_index_by_stable_id(&symbols);
        let symbol_indices_by_name = Self::symbol_indices_by_name(&symbols);
        let symbol_indices_by_lower_name = Self::symbol_indices_by_lower_name(&symbols);
        for evidence in blade_evidence_by_relative_path.values_mut() {
            mark_local_flux_overlays(evidence, &symbols, &symbol_indices_by_name);
        }
        let mut rust_symbol_context_by_index = vec![None; symbols.len()];
        let mut rust_implementation_facts = Vec::new();
        let mut blood_names_by_stable_id = BTreeMap::new();

        // Rust and Blood facts refer to positions in the merged symbol list.
        let symbol_facts = |path: &PathBuf| {
            let language = supported_language_for_path(path, LanguageCapability::SymbolCorpus)?;
            if !matches!(language, SymbolLanguage::Rust | SymbolLanguage::Blood) {
                return None;
            }
            let file_symbol_indices =
                symbols_by_relative_path.get(&Self::relative_display_path(&root, path))?;
            if !Self::navigation_path_within_root(&root, path) {
                return None;
            }
            let source = fs::read_to_string(path).ok()?;
            Some(match language {
                SymbolLanguage::Rust => SymbolFacts::Rust(analyze_rust_indexed_source(
                    &source,
                    &symbols,
                    file_symbol_indices,
                )),
                _ => SymbolFacts::Blood(blood_symbol_names(&source, &symbols, file_symbol_indices)),
            })
        };
        for paths in source_paths.chunks(CORPUS_BATCH_FILES) {
            for facts in paths
                .par_iter()
                .with_max_len(8)
                .filter_map(symbol_facts)
                .collect::<Vec<_>>()
            {
                match facts {
                    SymbolFacts::Rust(analysis) => {
                        for (symbol_index, context) in analysis.symbol_contexts_by_index {
                            if let Some(slot) = rust_symbol_context_by_index.get_mut(symbol_index) {
                                *slot = Some(context);
                            }
                        }
                        rust_implementation_facts.extend(analysis.implementation_facts);
                    }
                    SymbolFacts::Blood(names) => blood_names_by_stable_id.extend(
                        names
                            .into_iter()
                            .map(|(index, name)| (symbols[index].stable_id.clone(), name)),
                    ),
                }
            }
        }
        let symbol_indices_by_canonical_name = Self::symbol_indices_by_canonical_name(
            &symbol_index_by_stable_id,
            &canonical_symbol_name_by_stable_id,
        );
        let symbol_indices_by_lower_canonical_name = Self::symbol_indices_by_lower_canonical_name(
            &symbol_index_by_stable_id,
            &canonical_symbol_name_by_stable_id,
        );
        let mut container_symbol_index_by_index =
            Self::container_symbol_index_by_index(&symbols, &symbols_by_relative_path);
        assign_blood_containers(
            &symbols,
            &symbols_by_relative_path,
            &blood_names_by_stable_id,
            &mut container_symbol_index_by_index,
        );
        // Added after the two canonical indexes, which Blood lookups do not need.
        canonical_symbol_name_by_stable_id.append(&mut blood_names_by_stable_id);

        let corpus = Arc::new(RepositorySymbolCorpus {
            repository_id: repository_id.clone(),
            runtime_repository_id,
            root,
            root_signature,
            source_paths,
            symbols,
            container_symbol_index_by_index,
            symbols_by_relative_path,
            symbol_index_by_stable_id,
            symbol_indices_by_name,
            symbol_indices_by_lower_name,
            canonical_symbol_name_by_stable_id,
            symbol_indices_by_canonical_name,
            symbol_indices_by_lower_canonical_name,
            rust_symbol_context_by_index,
            rust_implementation_facts,
            php_evidence_by_relative_path,
            blade_evidence_by_relative_path,
            diagnostics,
        });

        let mut cache = self
            .cache_state
            .symbol_corpus_cache
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if builds.epoch.load(Ordering::Relaxed) == cache_epoch {
            cache.retain(|key| key.repository_id != repository_id);
            let bytes = corpus.estimated_heap_bytes();
            cache.insert(cache_key, Arc::clone(&corpus), bytes);
        }

        Ok(corpus)
    }

    /// Parse results that the last index run stored, by repository-relative path. They only save
    /// parsing, so a database that cannot be read is the same as one without them.
    fn stored_source_facts(
        root: &Path,
        repository_id: &str,
    ) -> BTreeMap<String, SourceFactsRecord> {
        resolve_provenance_db_path(root)
            .ok()
            .filter(|db_path| db_path.exists())
            .and_then(|db_path| Storage::new(db_path).open_session().ok())
            .and_then(|session| session.load_source_facts(repository_id).ok())
            .unwrap_or_default()
            .into_iter()
            .map(|record| (record.path.clone(), record))
            .collect()
    }

    /// Symbols and evidence of a file as it is on disk now. A stored result is used only when it
    /// came from the same bytes. Returns `None` when the file cannot be read or parsed.
    fn current_source_facts(
        root: &Path,
        path: &Path,
        stored_facts: &BTreeMap<String, SourceFactsRecord>,
    ) -> Option<SourceFacts> {
        let language = SymbolLanguage::from_path(path)?;
        let identity_path = path.strip_prefix(root).ok()?;
        let source = fs::read_to_string(path).ok()?;
        stored_facts
            .get(&Self::relative_display_path(root, path))
            .filter(|record| {
                record.content_key == source_facts_key(&blake3::hash(source.as_bytes()).to_hex())
            })
            .and_then(|record| SourceFacts::decode(&record.facts, language, path, identity_path))
            .or_else(|| SourceFacts::extract(language, path, identity_path, &source).ok())
    }

    pub(super) fn load_latest_manifest_snapshot(
        root: &Path,
        repository_id: &str,
    ) -> Option<crate::storage::RepositoryManifestSnapshot> {
        let db_path = resolve_provenance_db_path(root).ok()?;
        if !db_path.exists() {
            return None;
        }
        let storage = Storage::new(db_path);
        storage
            .load_latest_manifest_for_repository(repository_id)
            .ok()?
    }

    fn load_latest_validated_manifest_snapshot_shared(
        root: &Path,
        repository_id: &str,
        cache: Option<
            &std::sync::Arc<
                std::sync::RwLock<crate::manifest_validation::ValidatedManifestCandidateCache>,
            >,
        >,
    ) -> Result<Option<crate::manifest_validation::SharedValidatedManifestSnapshot>, ErrorData>
    {
        let db_path = resolve_provenance_db_path(root).map_err(Self::map_frigg_error)?;
        if !db_path.exists() {
            return Ok(None);
        }
        let storage = Storage::new(db_path);
        crate::manifest_validation::latest_validated_manifest_snapshot_shared(
            &storage,
            repository_id,
            root,
            cache,
        )
        .map_err(Self::map_frigg_error)
    }

    fn load_latest_cached_validated_manifest_snapshot_shared(
        root: &Path,
        repository_id: &str,
        cache: &std::sync::Arc<
            std::sync::RwLock<crate::manifest_validation::ValidatedManifestCandidateCache>,
        >,
    ) -> Result<Option<crate::manifest_validation::SharedValidatedManifestSnapshot>, ErrorData>
    {
        let db_path = resolve_provenance_db_path(root).map_err(Self::map_frigg_error)?;
        if !db_path.exists() {
            return Ok(None);
        }
        let storage = Storage::new(db_path);
        crate::manifest_validation::latest_cached_validated_manifest_snapshot_shared(
            &storage,
            repository_id,
            root,
            cache,
        )
        .map_err(Self::map_frigg_error)
    }

    pub(super) fn current_root_signature_for_repository(
        root: &Path,
        repository_id: &str,
    ) -> Result<String, ErrorData> {
        match Self::load_latest_validated_manifest_snapshot_shared(root, repository_id, None) {
            Ok(Some(snapshot)) => {
                return Ok(Self::symbol_corpus_root_signature(
                    snapshot.digests.as_ref(),
                ));
            }
            Ok(None) => {}
            Err(err) => return Err(err),
        }

        ManifestBuilder::default()
            .build_metadata_with_diagnostics(root)
            .map(|output| Self::symbol_corpus_root_signature(&output.entries))
            .map_err(Self::map_frigg_error)
    }

    fn symbol_corpus_root_signature(file_digests: &[FileMetadataDigest]) -> String {
        format!(
            "stable-symbol-v{}:{}",
            crate::indexer::STABLE_SYMBOL_ID_ALGORITHM_VERSION,
            Self::root_signature(file_digests)
        )
    }

    pub(super) fn manifest_source_paths_for_digests(
        file_digests: &[FileMetadataDigest],
    ) -> Vec<PathBuf> {
        let mut source_paths = Vec::new();
        for digest in file_digests {
            if supported_language_for_path(&digest.path, LanguageCapability::SymbolCorpus).is_some()
            {
                source_paths.push(digest.path.clone());
            }
        }
        source_paths
    }

    pub(super) fn symbols_by_relative_path(
        root: &Path,
        symbols: &[SymbolDefinition],
    ) -> BTreeMap<String, Vec<usize>> {
        let mut symbols_by_relative_path = BTreeMap::new();
        for (index, symbol) in symbols.iter().enumerate() {
            symbols_by_relative_path
                .entry(Self::relative_display_path(root, &symbol.path))
                .or_insert_with(Vec::new)
                .push(index);
        }
        for indices in symbols_by_relative_path.values_mut() {
            indices.sort_by(|left, right| {
                symbols[*left]
                    .line
                    .cmp(&symbols[*right].line)
                    .then(
                        symbols[*left]
                            .span
                            .start_column
                            .cmp(&symbols[*right].span.start_column),
                    )
                    .then(symbols[*left].stable_id.cmp(&symbols[*right].stable_id))
            });
        }
        symbols_by_relative_path
    }

    pub(super) fn symbol_index_by_stable_id(
        symbols: &[SymbolDefinition],
    ) -> BTreeMap<String, usize> {
        symbols
            .iter()
            .enumerate()
            .map(|(index, symbol)| (symbol.stable_id.clone(), index))
            .collect()
    }

    pub(super) fn symbol_indices_by_name(
        symbols: &[SymbolDefinition],
    ) -> BTreeMap<String, Vec<usize>> {
        let mut symbol_indices_by_name = BTreeMap::new();
        for (index, symbol) in symbols.iter().enumerate() {
            symbol_indices_by_name
                .entry(symbol.name.clone())
                .or_insert_with(Vec::new)
                .push(index);
        }
        symbol_indices_by_name
    }

    pub(super) fn symbol_indices_by_lower_name(
        symbols: &[SymbolDefinition],
    ) -> BTreeMap<String, Vec<usize>> {
        let mut symbol_indices_by_lower_name = BTreeMap::new();
        for (index, symbol) in symbols.iter().enumerate() {
            symbol_indices_by_lower_name
                .entry(symbol.name.to_ascii_lowercase())
                .or_insert_with(Vec::new)
                .push(index);
        }
        symbol_indices_by_lower_name
    }

    pub(super) fn symbol_indices_by_canonical_name(
        symbol_index_by_stable_id: &BTreeMap<String, usize>,
        canonical_symbol_name_by_stable_id: &BTreeMap<String, String>,
    ) -> BTreeMap<String, Vec<usize>> {
        let mut symbol_indices_by_canonical_name = BTreeMap::new();
        for (stable_id, canonical_name) in canonical_symbol_name_by_stable_id {
            let Some(symbol_index) = symbol_index_by_stable_id.get(stable_id).copied() else {
                continue;
            };
            symbol_indices_by_canonical_name
                .entry(canonical_name.clone())
                .or_insert_with(Vec::new)
                .push(symbol_index);
        }
        symbol_indices_by_canonical_name
    }

    pub(super) fn symbol_indices_by_lower_canonical_name(
        symbol_index_by_stable_id: &BTreeMap<String, usize>,
        canonical_symbol_name_by_stable_id: &BTreeMap<String, String>,
    ) -> BTreeMap<String, Vec<usize>> {
        let mut symbol_indices_by_lower_canonical_name = BTreeMap::new();
        for (stable_id, canonical_name) in canonical_symbol_name_by_stable_id {
            let Some(symbol_index) = symbol_index_by_stable_id.get(stable_id).copied() else {
                continue;
            };
            symbol_indices_by_lower_canonical_name
                .entry(canonical_name.to_ascii_lowercase())
                .or_insert_with(Vec::new)
                .push(symbol_index);
        }
        symbol_indices_by_lower_canonical_name
    }

    pub(super) fn register_php_declaration_relations(
        graph: &mut SymbolGraph,
        corpus: &RepositorySymbolCorpus,
    ) {
        for path in &corpus.source_paths {
            let relative_path = Self::relative_display_path(&corpus.root, path);
            let edges = match php_declaration_relation_edges_for_file(
                &relative_path,
                path,
                &corpus.symbols,
                &corpus.symbols_by_relative_path,
                Some(&corpus.symbol_indices_by_name),
                Some(&corpus.symbol_indices_by_lower_name),
            ) {
                Ok(edges) => edges,
                Err(err) => {
                    warn!(
                        repository_id = corpus.repository_id,
                        path = %path.display(),
                        error = %err,
                        "failed to build php declaration relations while building heuristic graph"
                    );
                    continue;
                }
            };

            for (source_symbol_index, target_symbol_index, relation) in edges {
                let source_symbol = &corpus.symbols[source_symbol_index];
                let target_symbol = &corpus.symbols[target_symbol_index];
                if source_symbol.stable_id == target_symbol.stable_id {
                    continue;
                }

                let _ = graph.add_relation(
                    &source_symbol.stable_id,
                    &target_symbol.stable_id,
                    relation,
                );
            }
        }
    }

    pub(super) fn register_php_target_evidence_relations(
        graph: &mut SymbolGraph,
        corpus: &RepositorySymbolCorpus,
    ) {
        for evidence in corpus.php_evidence_by_relative_path.values() {
            for (source_symbol_index, target_symbol_index, relation) in
                resolve_php_target_evidence_edges(
                    &corpus.symbols,
                    &corpus.symbol_index_by_stable_id,
                    &corpus.symbol_indices_by_canonical_name,
                    &corpus.symbol_indices_by_lower_canonical_name,
                    evidence,
                )
            {
                let source_symbol = &corpus.symbols[source_symbol_index];
                let target_symbol = &corpus.symbols[target_symbol_index];
                if source_symbol.stable_id == target_symbol.stable_id {
                    continue;
                }
                let _ = graph.add_relation(
                    &source_symbol.stable_id,
                    &target_symbol.stable_id,
                    relation,
                );
            }
        }
    }

    pub(super) fn register_blade_relation_evidence(
        graph: &mut SymbolGraph,
        corpus: &RepositorySymbolCorpus,
    ) {
        for evidence in corpus.blade_evidence_by_relative_path.values() {
            for (source_symbol_index, target_symbol_index, relation) in
                resolve_blade_relation_evidence_edges(
                    &corpus.symbols,
                    &corpus.symbol_index_by_stable_id,
                    &corpus.symbol_indices_by_name,
                    &corpus.symbol_indices_by_lower_name,
                    evidence,
                )
            {
                let source_symbol = &corpus.symbols[source_symbol_index];
                let target_symbol = &corpus.symbols[target_symbol_index];
                if source_symbol.stable_id == target_symbol.stable_id {
                    continue;
                }
                let _ = graph.add_relation(
                    &source_symbol.stable_id,
                    &target_symbol.stable_id,
                    relation,
                );
            }
        }
    }

    pub(super) fn collect_repository_symbol_corpora(
        &self,
        repository_id: Option<&str>,
    ) -> Result<Vec<Arc<RepositorySymbolCorpus>>, ErrorData> {
        let mut corpora = self
            .attached_workspaces_for_repository(repository_id)?
            .into_iter()
            .map(|workspace| {
                self.collect_repository_symbol_corpus(
                    workspace.repository_id,
                    workspace.runtime_repository_id,
                    workspace.root,
                )
            })
            .collect::<Vec<_>>()
            .into_iter()
            .collect::<Result<Vec<_>, ErrorData>>()?;

        corpora.sort_by(|left, right| left.repository_id.cmp(&right.repository_id));
        Ok(corpora)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::indexer::{SourceSpan, SymbolKind};
    use crate::languages::SymbolLanguage;

    #[test]
    fn container_lookup_is_scoped_by_file_and_selects_nearest_parent() {
        fn symbol(id: &str, path: &str, start: usize, end: usize) -> SymbolDefinition {
            SymbolDefinition {
                stable_id: id.to_owned(),
                language: SymbolLanguage::Rust,
                kind: SymbolKind::Function,
                name: id.to_owned(),
                path: PathBuf::from(path),
                line: start,
                span: SourceSpan {
                    start_byte: start,
                    end_byte: end,
                    start_line: start,
                    start_column: 0,
                    end_line: end,
                    end_column: 0,
                },
            }
        }

        let root = PathBuf::from("/repo");
        let symbols = vec![
            symbol("outer", "/repo/src/a.rs", 0, 100),
            symbol("inner", "/repo/src/a.rs", 10, 80),
            symbol("leaf", "/repo/src/a.rs", 20, 30),
            symbol("other-file", "/repo/src/b.rs", 20, 30),
        ];
        let by_path = FriggMcpServer::symbols_by_relative_path(&root, &symbols);

        assert_eq!(
            FriggMcpServer::container_symbol_index_by_index(&symbols, &by_path),
            vec![None, Some(0), Some(1), None]
        );
    }

    #[test]
    fn corpus_build_that_outlives_its_request_is_complete_and_cached() {
        let root = std::env::temp_dir().join(format!(
            "frigg-corpus-outlives-request-{}",
            std::process::id()
        ));
        fs::create_dir_all(root.join(".git")).expect("failed to create Git marker");
        fs::create_dir_all(root.join("src")).expect("failed to create source directory");
        fs::write(
            root.join("src/lib.rs"),
            "mod outer {\n    pub fn inner() {}\n}\n",
        )
        .expect("failed to write source fixture");
        let server = FriggMcpServer::new(
            FriggConfig::from_workspace_roots(vec![root.clone()])
                .expect("workspace root must produce valid config"),
        );
        let builds = server.symbol_corpus_builds("repo");
        let manifest = server
            .symbol_corpus_manifest(&builds, "repo", "repo", &root)
            .expect("manifest should build");
        let cache_key = manifest.cache_key.clone();
        let deadline_passed = Arc::new(std::sync::atomic::AtomicBool::new(true));

        crate::mcp::with_search_work_cancellation(Some(deadline_passed), || {
            server
                .build_symbol_corpus(
                    &builds,
                    "repo".into(),
                    "repo".into(),
                    root.clone(),
                    manifest,
                )
                .expect("a started build should finish");
        });

        let cached = server
            .cached_symbol_corpus(&cache_key)
            .expect("the retry should find the finished corpus");
        let inner = cached.symbol_indices_by_name["inner"][0];
        let container = cached.container_symbol_index_by_index[inner]
            .expect("containers should be resolved for every symbol");
        assert_eq!(cached.symbols[container].name, "outer");
        let _ = fs::remove_dir_all(root);
    }
}
