//! Symbol corpus construction and caching for navigation-oriented MCP tools.
//!
//! Repository corpora are expensive enough to cache across requests. The cache keeps one corpus
//! per repository within a byte budget, and concurrent requests share a single build.

use std::sync::{MutexGuard, TryLockError};

use rayon::prelude::*;

use super::*;
use crate::indexer::{SourceEvidence, StoredSourceFacts};
use crate::languages::{
    RustIndexedSourceAnalysis, analyze_rust_indexed_source, assign_blood_containers,
    blood_symbol_names,
};
use crate::manifest_validation::{
    ValidatedManifestSnapshot, latest_validated_manifest_snapshot, recheck_latest_manifest_snapshot,
};

/// Manifest state that identifies one symbol corpus and lists the files it covers.
struct SymbolCorpusManifest {
    root_signature: String,
    file_digests: Arc<Vec<FileMetadataDigest>>,
    diagnostics: RepositoryDiagnosticsSummary,
}

const CORPUS_BATCH_FILES: usize = 256;

/// Above this many reported paths, all files are compared.
const MAX_REPORTED_PATHS: usize = 4096;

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
        Err(TryLockError::WouldBlock) => (lock(mutex), true),
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn read_source(path: &Path) -> Option<(String, blake3::Hash)> {
    let source = fs::read_to_string(path).ok()?;
    let hash = blake3::hash(source.as_bytes());
    Some((source, hash))
}

impl ReportedFiles {
    fn contains(&self, relative_path: &str) -> bool {
        Path::new(relative_path)
            .ancestors()
            .filter_map(Path::to_str)
            .any(|path| self.paths.contains_key(path))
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

    /// Makes the next request compare these files with the cached corpus by content. `None` stands
    /// for all files.
    ///
    /// The corpus stays cached. Index runs and repeated events report files that the corpus has
    /// read already, and dropping a large corpus here would hold up the watcher.
    pub(super) fn report_symbol_corpus_files(&self, repository_id: &str, paths: Option<&[String]>) {
        let builds = self.symbol_corpus_builds(repository_id);
        let mut reported = lock(&builds.reported);
        reported.reports += 1;
        let number = reported.reports;
        match paths {
            Some(paths) if reported.paths.len() + paths.len() <= MAX_REPORTED_PATHS => {
                reported
                    .paths
                    .extend(paths.iter().map(|path| (path.clone(), number)));
            }
            _ => reported.paths = BTreeMap::from([(String::new(), number)]),
        }
    }

    pub(super) fn drop_cached_symbol_corpus(&self, repository_id: &str) {
        let outdated = self
            .cache_state
            .symbol_corpus_cache
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(repository_id);
        if outdated.is_some() {
            // Freeing millions of small blocks takes hundreds of milliseconds.
            rayon::spawn(move || drop(outdated));
        }
    }

    fn symbol_corpus_builds(&self, repository_id: &str) -> Arc<SymbolCorpusBuilds> {
        let mut builds = lock(&self.cache_state.symbol_corpus_builds);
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
            self.symbol_corpus_manifest(&repository_id, &runtime_repository_id, &root)?;
        let nothing_reported = lock(&builds.reported).paths.is_empty();
        if nothing_reported
            && let Some(cached) = self.cached_symbol_corpus(&repository_id, &manifest)
        {
            return Ok(cached);
        }

        let (mut latest, waited) = lock_reporting_wait(&builds.latest);
        if latest.ticket > ticket
            && let Some(corpus) = latest.corpus.upgrade()
        {
            return Ok(corpus);
        }
        Self::ensure_symbol_corpus_still_wanted()?;
        if waited {
            // Files may have changed during the wait, and the build that just ended may have
            // cached exactly the corpus this request needs.
            ticket = self.next_symbol_corpus_ticket();
            manifest =
                self.symbol_corpus_manifest(&repository_id, &runtime_repository_id, &root)?;
        }
        // Reports that arrive from here on may be about content that is not read below.
        let last_report = lock(&builds.reported).reports;
        let corpus = match self.unchanged_symbol_corpus(&builds, &repository_id, &manifest) {
            Some(corpus) => corpus,
            None => {
                self.drop_cached_symbol_corpus(&repository_id);
                self.build_symbol_corpus(repository_id, runtime_repository_id, root, manifest)?
            }
        };
        lock(&builds.reported)
            .paths
            .retain(|_, report| *report > last_report);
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

    /// Returns the cached corpus if it was built from the files that the manifest lists.
    fn cached_symbol_corpus(
        &self,
        repository_id: &str,
        manifest: &SymbolCorpusManifest,
    ) -> Option<Arc<RepositorySymbolCorpus>> {
        self.cache_state
            .symbol_corpus_cache
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(repository_id)
            .filter(|corpus| {
                corpus.root_signature == manifest.root_signature
                    && corpus.diagnostics.manifest_walk_count
                        == manifest.diagnostics.manifest_walk_count
                    && corpus.diagnostics.manifest_read_count
                        == manifest.diagnostics.manifest_read_count
            })
    }

    /// Returns the cached corpus if the reported files still have the content it was built from.
    /// Two quick edits can leave a file with the same size and time, so the manifest alone does
    /// not tell. Call this only while holding `builds.latest`.
    fn unchanged_symbol_corpus(
        &self,
        builds: &SymbolCorpusBuilds,
        repository_id: &str,
        manifest: &SymbolCorpusManifest,
    ) -> Option<Arc<RepositorySymbolCorpus>> {
        let corpus = self.cached_symbol_corpus(repository_id, manifest)?;
        let files = {
            let reported = lock(&builds.reported);
            corpus
                .source_paths
                .iter()
                .zip(&corpus.source_hashes)
                .filter(|(path, _)| {
                    reported.contains(&Self::relative_display_path(&corpus.root, path))
                })
                .collect::<Vec<_>>()
        };
        files
            .par_iter()
            .all(|(path, hash)| read_source(path).map(|(_, hash)| hash) == **hash)
            .then_some(())?;
        Some(corpus)
    }

    fn symbol_corpus_manifest(
        &self,
        repository_id: &str,
        runtime_repository_id: &str,
        root: &Path,
    ) -> Result<SymbolCorpusManifest, ErrorData> {
        let dirty_root = self
            .runtime_state
            .validated_manifest_candidate_cache
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .is_dirty_root(root);
        let watched = self.repository_has_active_watch_lease(repository_id);
        let can_trust_validated_manifest_cache =
            !dirty_root && watched && self.active_repository_index_tasks(repository_id).is_empty();
        let cache = &self.runtime_state.validated_manifest_candidate_cache;
        let check = if can_trust_validated_manifest_cache {
            latest_validated_manifest_snapshot
        } else {
            recheck_latest_manifest_snapshot
        };
        let validated_snapshot = Self::with_manifest_storage(root, |storage| {
            check(storage, runtime_repository_id, root, cache)
        })?;
        let matches_index = validated_snapshot.is_some();
        let mut diagnostics = RepositoryDiagnosticsSummary::default();
        let file_digests = match validated_snapshot {
            Some(snapshot) => snapshot.digests,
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
                Arc::new(live_output.entries)
            }
        };
        let builds = self.symbol_corpus_builds(repository_id);
        let root_signature = {
            let mut last = lock(&builds.signature);
            let list = Arc::downgrade(&file_digests);
            if !last.0.ptr_eq(&list) {
                *last = (list, Self::symbol_corpus_root_signature(&file_digests));
            }
            last.1.clone()
        };
        if !watched {
            // Nobody reports an edit that keeps size and time, but such a file stops to match the
            // index. So every change of state makes the next request compare all files.
            let mut last_files = lock(&builds.unwatched_files);
            let files = Some((root_signature.clone(), matches_index));
            if *last_files != files {
                self.report_symbol_corpus_files(repository_id, None);
                *last_files = files;
            }
        }
        Ok(SymbolCorpusManifest {
            root_signature,
            file_digests,
            diagnostics,
        })
    }

    fn build_symbol_corpus(
        &self,
        repository_id: String,
        runtime_repository_id: String,
        root: PathBuf,
        manifest: SymbolCorpusManifest,
    ) -> Result<Arc<RepositorySymbolCorpus>, ErrorData> {
        let SymbolCorpusManifest {
            root_signature,
            file_digests,
            mut diagnostics,
        } = manifest;
        let mut source_paths = Self::manifest_source_paths_for_digests(file_digests.as_ref());
        source_paths.sort();
        drop(file_digests);

        let stored_facts = StoredSourceFacts::load(&root, &runtime_repository_id, |_| true);
        let mut source_hashes = Vec::with_capacity(source_paths.len());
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
                .map(|path| {
                    let Some((source, hash)) = read_source(path) else {
                        return (None, None);
                    };
                    let relative_path = Self::relative_display_path(&root, path);
                    let facts = stored_facts.current(path, &relative_path, &source, &hash);
                    (Some(hash), facts)
                })
                .collect::<Vec<_>>();
            for (path, (hash, facts)) in paths.iter().zip(batch) {
                source_hashes.push(hash);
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
            source_hashes,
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

        let bytes = corpus.estimated_heap_bytes();
        self.cache_state
            .symbol_corpus_cache
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(repository_id, Arc::clone(&corpus), bytes);

        Ok(corpus)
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

    /// Runs `check` on the storage of `root`, or returns nothing when it has none yet.
    fn with_manifest_storage(
        root: &Path,
        check: impl FnOnce(&Storage) -> FriggResult<Option<ValidatedManifestSnapshot>>,
    ) -> Result<Option<ValidatedManifestSnapshot>, ErrorData> {
        let db_path = resolve_provenance_db_path(root).map_err(Self::map_frigg_error)?;
        if !db_path.exists() {
            return Ok(None);
        }
        check(&Storage::new(db_path)).map_err(Self::map_frigg_error)
    }

    pub(super) fn current_root_signature_for_repository(
        &self,
        root: &Path,
        repository_id: &str,
    ) -> Result<String, ErrorData> {
        let snapshot = Self::with_manifest_storage(root, |storage| {
            recheck_latest_manifest_snapshot(
                storage,
                repository_id,
                root,
                &self.runtime_state.validated_manifest_candidate_cache,
            )
        })?;
        if let Some(snapshot) = snapshot {
            return Ok(Self::symbol_corpus_root_signature(&snapshot.digests));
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
        for (relative_path, evidence) in &corpus.php_evidence_by_relative_path {
            let edges = php_declaration_relation_edges_for_relations(
                relative_path,
                &corpus.symbols,
                &corpus.symbols_by_relative_path,
                &corpus.symbol_indices_by_name,
                &corpus.symbol_indices_by_lower_name,
                &evidence.declaration_relations,
            );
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
        let manifest = || {
            server
                .symbol_corpus_manifest("repo", "repo", &root)
                .expect("manifest should build")
        };
        let deadline_passed = Arc::new(std::sync::atomic::AtomicBool::new(true));

        crate::mcp::with_search_work_cancellation(Some(deadline_passed), || {
            server
                .build_symbol_corpus("repo".into(), "repo".into(), root.clone(), manifest())
                .expect("a started build should finish");
        });

        let cached = server
            .cached_symbol_corpus("repo", &manifest())
            .expect("the retry should find the finished corpus");
        let inner = cached.symbol_indices_by_name["inner"][0];
        let container = cached.container_symbol_index_by_index[inner]
            .expect("containers should be resolved for every symbol");
        assert_eq!(cached.symbols[container].name, "outer");
        let _ = fs::remove_dir_all(root);
    }
}
