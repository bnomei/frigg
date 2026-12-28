//! Symbol corpus construction and caching for navigation-oriented MCP tools.
//!
//! Repository corpora are expensive enough to cache across requests. The cache keeps one corpus
//! per repository within a byte budget, and concurrent requests share a single build.

use std::sync::{MutexGuard, TryLockError};

use rayon::prelude::*;

use super::*;
use crate::indexer::{SourceEvidence, SourceFacts, StoredSourceFacts};
use crate::languages::{
    BladeSourceEvidence, GooseImport, GooseSymbols, PhpSourceEvidence, RustIndexedSourceAnalysis,
    analyze_rust_indexed_source, assign_blood_containers, assign_goose_containers,
    blood_symbol_names, goose_imports, goose_symbol_names,
};
use crate::manifest_validation::{
    ValidatedManifestSnapshot, forget_file_checks, latest_validated_manifest_snapshot, live_files,
    live_files_number, recheck_latest_manifest_snapshot,
};
use crate::mcp::server_state::CorpusSourceFile;
use crate::storage::StorageSession;

/// Manifest state that identifies one symbol corpus and lists the files it covers.
struct SymbolCorpusManifest {
    root_signature: String,
    file_digests: Arc<Vec<FileMetadataDigest>>,
    diagnostics: RepositoryDiagnosticsSummary,
}

const CORPUS_BATCH_FILES: usize = 256;

/// Above this many reported paths, all files are compared.
const MAX_REPORTED_PATHS: usize = 4096;

/// New position of a symbol whose file changed or is gone.
const REMOVED: usize = usize::MAX;

/// What a corpus has to do for one file.
enum SourceFileUpdate {
    /// The old corpus has this content at this file position.
    Kept(usize),
    Read(Option<blake3::Hash>, Option<SourceFacts>),
}

/// Facts of one file that need the merged symbol list, computed in parallel, merged in path order.
enum SymbolFacts {
    Rust(RustIndexedSourceAnalysis),
    Blood(Vec<(usize, String)>),
    Goose(Vec<(usize, String)>, Vec<GooseImport>),
    /// The file is not the one its symbols came from any more.
    Outdated,
}

/// Locks `mutex` and reports whether another thread held it first.
fn lock_reporting_wait<T>(mutex: &Mutex<T>) -> (MutexGuard<'_, T>, bool) {
    match mutex.try_lock() {
        Ok(guard) => (guard, false),
        Err(TryLockError::Poisoned(poisoned)) => (poisoned.into_inner(), false),
        Err(TryLockError::WouldBlock) => (lock(mutex), true),
    }
}

pub(super) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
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

/// Adds a position to the ones listed under `key`, which stay ordered by `order`.
fn insert_position<'a, T: Ord>(
    positions_by_key: &mut BTreeMap<String, Vec<usize>>,
    key: String,
    position: usize,
    order: impl Fn(usize) -> T + 'a,
) {
    let positions = positions_by_key.entry(key).or_default();
    let place = positions.partition_point(|other| order(*other) < order(position));
    positions.insert(place, position);
}

impl RepositorySymbolCorpus {
    /// Position of the symbol with this id. Of symbols that share an id, the last counts.
    pub(super) fn symbol_index(&self, stable_id: &str) -> Option<usize> {
        let positions = &self.positions_by_stable_id;
        let id = |position: usize| self.symbols[position].stable_id.as_str();
        let end = positions.partition_point(|position| id(*position) <= stable_id);
        let position = *positions[..end].last()?;
        (id(position) == stable_id).then_some(position)
    }

    pub(super) fn canonical_symbol_name(&self, stable_id: &str) -> Option<&str> {
        self.canonical_symbol_names[self.symbol_index(stable_id)?].as_deref()
    }

    pub(super) fn source_within_root(&self, path: &Path) -> Option<String> {
        FriggMcpServer::navigation_path_within_root(&self.root, path)
            .then(|| fs::read_to_string(path).ok())
            .flatten()
    }

    pub(super) fn goose_symbols(&self) -> GooseSymbols<'_> {
        GooseSymbols {
            symbols: &self.symbols,
            indices_by_name: &self.symbol_indices_by_name,
            full_names: &self.canonical_symbol_names,
            imports: &self.goose_imports,
        }
    }

    /// Relations between symbols that PHP and Blade files state, such as parent types and handlers.
    pub(super) fn relations(&self) -> &SymbolGraph {
        self.relations.get_or_init(|| {
            let php = &self.php_evidence_by_relative_path;
            let declarations = php.iter().flat_map(|(relative_path, evidence)| {
                php_declaration_relation_edges_for_relations(
                    relative_path,
                    &self.symbols,
                    &self.symbols_by_relative_path,
                    &self.symbol_indices_by_name,
                    &self.symbol_indices_by_lower_name,
                    &evidence.declaration_relations,
                )
            });
            let php_targets = php.values().flat_map(|evidence| {
                resolve_php_target_evidence_edges(
                    &self.symbols,
                    |id| self.symbol_index(id),
                    &self.symbol_indices_by_canonical_name,
                    &self.symbol_indices_by_lower_canonical_name,
                    evidence,
                )
            });
            let blade = self.blade_evidence_by_relative_path.values();
            let blade_targets = blade.flat_map(|evidence| {
                resolve_blade_relation_evidence_edges(
                    &self.symbols,
                    |id| self.symbol_index(id),
                    &self.symbol_indices_by_name,
                    &self.symbol_indices_by_lower_name,
                    evidence,
                )
            });
            let id = |position: usize| self.symbols[position].stable_id.as_str();
            let edges = declarations
                .chain(php_targets)
                .chain(blade_targets)
                .filter(|(source, target, _)| id(*source) != id(*target))
                .collect::<Vec<_>>();
            let mut positions = edges
                .iter()
                .flat_map(|(source, target, _)| [*source, *target])
                .collect::<Vec<_>>();
            positions.sort_unstable();
            positions.dedup();
            let mut graph = SymbolGraph::default();
            // Of symbols that share an id, the last counts.
            let symbols = positions
                .into_iter()
                .filter_map(|position| Some(&self.symbols[self.symbol_index(id(position))?]));
            register_symbol_definitions(&mut graph, &self.repository_id, symbols);
            for (source, target, relation) in edges {
                let _ = graph.add_relation(id(source), id(target), relation);
            }
            graph
        })
    }

    /// Brings the corpus to the state of `files`, which are sorted by path. Only changed files are
    /// read, and the result equals a corpus built from nothing.
    ///
    /// The indexes refer to symbols by position. So the symbols of unchanged files move to their
    /// new places first, then the indexes follow them, and the changed files are added last.
    fn update(&mut self, files: &[&FileMetadataDigest], reported: &ReportedFiles) {
        self.relations = OnceLock::new();
        let root = self.root.clone();
        let old_paths = std::mem::take(&mut self.source_paths);
        let old_files = std::mem::take(&mut self.source_files);
        let old_position = |file: &FileMetadataDigest| old_paths.binary_search(&file.path).ok();
        let same_metadata = |file: &FileMetadataDigest, old: usize| {
            old_files[old].size_bytes == file.size_bytes && old_files[old].mtime_ns == file.mtime_ns
        };
        let changed = files
            .iter()
            .filter(|file| !old_position(file).is_some_and(|old| same_metadata(file, old)))
            .count();
        // The few files of an edit are newer than the stored results.
        let stored_facts = if changed > CORPUS_BATCH_FILES {
            StoredSourceFacts::load(&root, &self.runtime_repository_id, |_| true)
        } else {
            StoredSourceFacts::default()
        };
        let compare = |file: &&FileMetadataDigest| {
            let old = old_position(file);
            let relative_path = FriggMcpServer::relative_display_path(&root, &file.path);
            if let Some(old) = old
                && same_metadata(file, old)
                && !reported.contains(&relative_path)
            {
                return SourceFileUpdate::Kept(old);
            }
            let Some((source, hash)) = read_source(&file.path) else {
                return SourceFileUpdate::Read(None, None);
            };
            match old {
                Some(old) if old_files[old].hash == Some(hash) => SourceFileUpdate::Kept(old),
                _ => SourceFileUpdate::Read(
                    Some(hash),
                    stored_facts.current(&file.path, &relative_path, &source, &hash),
                ),
            }
        };
        let old_symbols = std::mem::take(&mut self.symbols);
        let old_symbol_count = old_symbols.len();
        let mut old_symbols = old_symbols
            .into_iter()
            .zip(std::mem::take(&mut self.canonical_symbol_names))
            .zip(std::mem::take(&mut self.rust_symbol_context_by_index));
        let mut new_positions = Vec::with_capacity(old_symbol_count);
        self.symbols.reserve_exact(old_symbol_count);
        self.canonical_symbol_names.reserve_exact(old_symbol_count);
        self.rust_symbol_context_by_index
            .reserve_exact(old_symbol_count);
        let mut read_files = Vec::new();
        let mut gone = vec![true; old_files.len()];
        // Rayon starts work from other requests only when its workers run dry, so small batches let
        // a search in another repository in between them. Each batch is merged at once, because the
        // buffers of all files together would leave holes between the strings that stay.
        for files in files.chunks(CORPUS_BATCH_FILES) {
            let updates = files
                .par_iter()
                .with_max_len(8)
                .map(compare)
                .collect::<Vec<_>>();
            for (file, update) in files.iter().zip(updates) {
                let first_symbol = self.symbols.len();
                let (hash, parsed) = match update {
                    SourceFileUpdate::Kept(old) => {
                        gone[old] = false;
                        let old = old_files[old];
                        while new_positions.len() < old.first_symbol {
                            old_symbols.next();
                            new_positions.push(REMOVED);
                        }
                        for ((symbol, name), context) in old_symbols.by_ref().take(old.symbol_count)
                        {
                            new_positions.push(self.symbols.len());
                            self.symbols.push(symbol);
                            self.canonical_symbol_names.push(name);
                            self.rust_symbol_context_by_index.push(context);
                        }
                        (old.hash, old.parsed)
                    }
                    SourceFileUpdate::Read(hash, facts) => {
                        if let Some(old) = old_position(file) {
                            gone[old] = false;
                            self.remove_evidence(&file.path);
                        }
                        let parsed = facts.is_some();
                        if let Some(facts) = facts {
                            self.append_facts(&file.path, facts);
                        }
                        read_files.push(self.source_files.len());
                        (hash, parsed)
                    }
                };
                self.source_paths.push(file.path.clone());
                self.source_files.push(CorpusSourceFile {
                    size_bytes: file.size_bytes,
                    mtime_ns: file.mtime_ns,
                    hash,
                    parsed,
                    first_symbol,
                    symbol_count: self.symbols.len() - first_symbol,
                });
            }
        }
        drop(stored_facts);
        for (path, _) in old_paths.iter().zip(gone).filter(|(_, gone)| *gone) {
            self.remove_evidence(path);
        }
        self.symbols.shrink_to_fit();
        self.canonical_symbol_names.shrink_to_fit();
        self.rust_symbol_context_by_index.shrink_to_fit();
        new_positions.resize(new_positions.len() + old_symbols.count(), REMOVED);
        self.diagnostics.symbol_extraction_count =
            self.source_files.iter().filter(|file| !file.parsed).count();

        self.update_indexes(&new_positions, &read_files);
        self.add_symbol_facts(&read_files);
        self.goose_imports.resolve();
        self.container_symbol_index_by_index = FriggMcpServer::container_symbol_index_by_index(
            &self.symbols,
            &self.symbols_by_relative_path,
        );
        assign_blood_containers(
            &self.symbols,
            &self.symbols_by_relative_path,
            &self.canonical_symbol_names,
            &mut self.container_symbol_index_by_index,
        );
        assign_goose_containers(
            &self.symbols,
            &self.symbols_by_relative_path,
            &self.canonical_symbol_names,
            &mut self.container_symbol_index_by_index,
        );
    }

    fn remove_evidence(&mut self, path: &Path) {
        let relative_path = FriggMcpServer::relative_display_path(&self.root, path);
        self.php_evidence_by_relative_path.remove(&relative_path);
        self.blade_evidence_by_relative_path.remove(&relative_path);
        self.goose_imports.by_file.remove(path);
    }

    fn append_facts(&mut self, path: &Path, facts: SourceFacts) {
        let evidence = facts
            .evidence
            .filter(|_| FriggMcpServer::navigation_path_within_root(&self.root, path));
        let relative_path = FriggMcpServer::relative_display_path(&self.root, path);
        let names = match &evidence {
            Some(SourceEvidence::Php(evidence)) => Some(&evidence.canonical_names_by_stable_id),
            _ => None,
        };
        self.canonical_symbol_names
            .extend(facts.symbols.iter().map(|symbol| {
                names
                    .and_then(|names| names.get(&symbol.stable_id))
                    .map(|name| name.as_str().into())
            }));
        self.symbols.extend(facts.symbols);
        self.rust_symbol_context_by_index
            .resize(self.symbols.len(), None);
        // Only the relations are read from here. The rest takes a quarter of the corpus of Symfony.
        match evidence {
            Some(SourceEvidence::Php(evidence)) => {
                let relations = PhpSourceEvidence {
                    declaration_relations: evidence.declaration_relations,
                    target_evidence: evidence.target_evidence,
                    ..PhpSourceEvidence::default()
                };
                self.php_evidence_by_relative_path
                    .insert(relative_path, relations);
            }
            Some(SourceEvidence::Blade(evidence)) => {
                let relations = BladeSourceEvidence {
                    relations: evidence.relations,
                    ..BladeSourceEvidence::default()
                };
                self.blade_evidence_by_relative_path
                    .insert(relative_path, relations);
            }
            None => {}
        }
    }

    /// Lets every index follow the symbols to `new_positions` and adds those of `read_files`.
    fn update_indexes(&mut self, new_positions: &[usize], read_files: &[usize]) {
        let moved = new_positions
            .iter()
            .enumerate()
            .any(|(old, new)| old != *new);
        let follow = |positions_by_key: &mut BTreeMap<String, Vec<usize>>| {
            if moved {
                positions_by_key.retain(|_, positions| {
                    positions.retain_mut(|position| {
                        *position = new_positions[*position];
                        *position != REMOVED
                    });
                    !positions.is_empty()
                });
            }
        };
        let symbols = &self.symbols;
        let names = &self.canonical_symbol_names;
        let files = &self.source_files;
        let read_symbols = || {
            read_files.iter().flat_map(|file| {
                let file = files[*file];
                file.first_symbol..file.first_symbol + file.symbol_count
            })
        };
        let stable_id = |position: usize| symbols[position].stable_id.as_str();
        rayon::scope(|scope| {
            scope.spawn(|_| {
                follow(&mut self.symbols_by_relative_path);
                for file in read_files {
                    let CorpusSourceFile {
                        first_symbol,
                        symbol_count,
                        ..
                    } = files[*file];
                    if symbol_count == 0 {
                        continue;
                    }
                    let mut positions =
                        (first_symbol..first_symbol + symbol_count).collect::<Vec<_>>();
                    positions.sort_by_key(|position| {
                        let symbol = &symbols[*position];
                        (symbol.line, symbol.span.start_column, &symbol.stable_id)
                    });
                    self.symbols_by_relative_path.insert(
                        FriggMcpServer::relative_display_path(
                            &self.root,
                            &self.source_paths[*file],
                        ),
                        positions,
                    );
                }
            });
            scope.spawn(|_| {
                let mut added = read_symbols().collect::<Vec<_>>();
                added.sort_unstable_by_key(|position| (stable_id(*position), *position));
                let mut old = std::mem::take(&mut self.positions_by_stable_id);
                if moved {
                    old.retain_mut(|position| {
                        *position = new_positions[*position];
                        *position != REMOVED
                    });
                }
                let mut old = old.as_slice();
                self.positions_by_stable_id.reserve_exact(symbols.len());
                for position in added {
                    let key = (stable_id(position), position);
                    let before = old.partition_point(|other| (stable_id(*other), *other) < key);
                    self.positions_by_stable_id.extend(&old[..before]);
                    self.positions_by_stable_id.push(position);
                    old = &old[before..];
                }
                self.positions_by_stable_id.extend(old);
            });
            scope.spawn(|_| {
                follow(&mut self.symbol_indices_by_name);
                for position in read_symbols() {
                    let name = symbols[position].name.clone();
                    insert_position(&mut self.symbol_indices_by_name, name, position, |at| at);
                }
            });
            scope.spawn(|_| {
                follow(&mut self.symbol_indices_by_lower_name);
                for position in read_symbols() {
                    let name = symbols[position].name.to_ascii_lowercase();
                    insert_position(
                        &mut self.symbol_indices_by_lower_name,
                        name,
                        position,
                        |at| at,
                    );
                }
            });
            // Only PHP has names at this point. Blood and Goose lookups do not need these two.
            scope.spawn(|_| {
                follow(&mut self.symbol_indices_by_canonical_name);
                for position in read_symbols() {
                    if let Some(name) = names[position].as_deref() {
                        insert_position(
                            &mut self.symbol_indices_by_canonical_name,
                            name.to_owned(),
                            position,
                            stable_id,
                        );
                    }
                }
            });
            scope.spawn(|_| {
                follow(&mut self.symbol_indices_by_lower_canonical_name);
                for position in read_symbols() {
                    if let Some(name) = names[position].as_deref() {
                        insert_position(
                            &mut self.symbol_indices_by_lower_canonical_name,
                            name.to_ascii_lowercase(),
                            position,
                            stable_id,
                        );
                    }
                }
            });
        });
        self.rust_implementation_facts.retain_mut(|fact| {
            fact.source_symbol_index = new_positions[fact.source_symbol_index];
            fact.source_symbol_index != REMOVED
        });
    }

    /// Adds the Rust, Blood and Goose facts of `read_files`, which refer to positions of symbols.
    fn add_symbol_facts(&mut self, read_files: &[usize]) {
        for files in read_files.chunks(CORPUS_BATCH_FILES) {
            let batch = files
                .par_iter()
                .with_max_len(8)
                .filter_map(|file| Some((*file, self.symbol_facts(*file)?)))
                .collect::<Vec<_>>();
            for (file, facts) in batch {
                match facts {
                    SymbolFacts::Rust(analysis) => {
                        for (position, context) in analysis.symbol_contexts_by_index {
                            self.rust_symbol_context_by_index[position] = Some(context);
                        }
                        let first_symbol = self.source_files[file].first_symbol;
                        let place = self
                            .rust_implementation_facts
                            .partition_point(|fact| fact.source_symbol_index < first_symbol);
                        self.rust_implementation_facts
                            .splice(place..place, analysis.implementation_facts);
                    }
                    SymbolFacts::Blood(names) => self.set_full_names(names),
                    SymbolFacts::Goose(names, imports) => {
                        self.set_full_names(names);
                        self.goose_imports
                            .by_file
                            .insert(self.source_paths[file].clone(), imports);
                    }
                    // Without a hash, the next request that hears of the edit reads it again.
                    SymbolFacts::Outdated => self.source_files[file].hash = None,
                }
            }
        }
    }

    fn set_full_names(&mut self, names: Vec<(usize, String)>) {
        for (position, name) in names {
            self.canonical_symbol_names[position] = Some(name.into());
        }
    }

    fn symbol_facts(&self, file: usize) -> Option<SymbolFacts> {
        let path = &self.source_paths[file];
        let language = supported_language_for_path(path, LanguageCapability::SymbolCorpus)?;
        if !matches!(
            language,
            SymbolLanguage::Rust | SymbolLanguage::Blood | SymbolLanguage::Goose
        ) {
            return None;
        }
        let file_symbol_indices = self
            .symbols_by_relative_path
            .get(&FriggMcpServer::relative_display_path(&self.root, path))
            .map(Vec::as_slice)
            // A Goose file that declares nothing still imports others.
            .or((language == SymbolLanguage::Goose).then_some(&[]))?;
        if !FriggMcpServer::navigation_path_within_root(&self.root, path) {
            return None;
        }
        let (source, hash) = read_source(path)?;
        if self.source_files[file].hash != Some(hash) {
            return Some(SymbolFacts::Outdated);
        }
        Some(match language {
            SymbolLanguage::Rust => SymbolFacts::Rust(analyze_rust_indexed_source(
                &source,
                &self.symbols,
                file_symbol_indices,
            )),
            SymbolLanguage::Goose => SymbolFacts::Goose(
                goose_symbol_names(&source, &self.symbols, file_symbol_indices),
                goose_imports(&source),
            ),
            _ => SymbolFacts::Blood(blood_symbol_names(
                &source,
                &self.symbols,
                file_symbol_indices,
            )),
        })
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

    pub(super) fn take_cached_symbol_corpus(
        &self,
        repository_id: &str,
    ) -> Option<Arc<RepositorySymbolCorpus>> {
        self.cache_state
            .symbol_corpus_cache
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(repository_id)
    }

    pub(super) fn symbol_corpus_builds(&self, repository_id: &str) -> Arc<SymbolCorpusBuilds> {
        let mut builds = lock(&self.cache_state.symbol_corpus_builds);
        if let Some(existing) = builds.get(repository_id) {
            return Arc::clone(existing);
        }
        Arc::clone(builds.entry(repository_id.to_owned()).or_default())
    }

    /// What a corpus knows about one file, if the file has the expected content. `stored` is the
    /// database of the repository, if it has one.
    pub(super) fn current_file_facts(
        stored: Option<&StorageSession>,
        workspace: &AttachedWorkspace,
        path: &Path,
        expected_hash: Option<&blake3::Hash>,
    ) -> Option<SourceFacts> {
        supported_language_for_path(path, LanguageCapability::SymbolCorpus)?;
        let relative_path = Self::relative_display_path(&workspace.root, path);
        let (source, hash) = read_source(path)
            .filter(|(_, hash)| expected_hash.is_none_or(|expected| expected == hash))?;
        StoredSourceFacts::load_file(stored, &workspace.runtime_repository_id, &relative_path)
            .current(path, &relative_path, &source, &hash)
    }

    /// Returns the current symbol corpus, building it at most once for all waiting requests.
    ///
    /// A corpus of a large repository takes seconds and hundreds of megabytes to build, so each
    /// repository builds one at a time. Requests that wait share the next result, but never one
    /// whose manifest was read before they arrived. A build that has started always finishes and
    /// reaches the cache, even when its own request times out, so a retry does not start over.
    /// After an edit, a build only reads the changed files and updates the previous corpus.
    pub(super) fn collect_repository_symbol_corpus(
        &self,
        repository_id: String,
        runtime_repository_id: String,
        root: PathBuf,
    ) -> Result<Arc<RepositorySymbolCorpus>, ErrorData> {
        Self::ensure_symbol_corpus_still_wanted()?;
        let builds = self.symbol_corpus_builds(&repository_id);
        let mut ticket = live_files_number(&root);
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
            forget_file_checks(&root);
            ticket = live_files_number(&root);
            manifest =
                self.symbol_corpus_manifest(&repository_id, &runtime_repository_id, &root)?;
        }
        // Reports that arrive from here on may be about content that is not read below.
        let last_report = lock(&builds.reported).reports;
        let corpus = match self.unchanged_symbol_corpus(&builds, &repository_id, &manifest) {
            Some(corpus) => corpus,
            None => self.update_symbol_corpus(
                &builds,
                repository_id,
                runtime_repository_id,
                root,
                manifest,
            ),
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
                .zip(&corpus.source_files)
                .filter(|(path, _)| {
                    reported.contains(&Self::relative_display_path(&corpus.root, path))
                })
                .collect::<Vec<_>>()
        };
        files
            .par_iter()
            .all(|(path, file)| read_source(path).map(|(_, hash)| hash) == file.hash)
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
                let live = live_files(root).map_err(Self::map_frigg_error)?;
                for manifest_diagnostic in &live.diagnostics {
                    match manifest_diagnostic.kind {
                        ManifestDiagnosticKind::Walk => diagnostics.manifest_walk_count += 1,
                        ManifestDiagnosticKind::Read => diagnostics.manifest_read_count += 1,
                        // Only index runs report it.
                        ManifestDiagnosticKind::Parse => {}
                    }
                }
                Arc::clone(&live.entries)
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

    /// Brings the repository's cached corpus up to date with the manifest, or builds the first one.
    fn update_symbol_corpus(
        &self,
        builds: &SymbolCorpusBuilds,
        repository_id: String,
        runtime_repository_id: String,
        root: PathBuf,
        manifest: SymbolCorpusManifest,
    ) -> Arc<RepositorySymbolCorpus> {
        let cached = self.take_cached_symbol_corpus(&repository_id);
        // Copied only while another request still uses the old state.
        let mut corpus = cached.map_or_else(
            || RepositorySymbolCorpus {
                repository_id: repository_id.clone(),
                runtime_repository_id,
                root,
                ..RepositorySymbolCorpus::default()
            },
            Arc::unwrap_or_clone,
        );
        self.retry_failed_precise_artifacts(&repository_id);
        let reported = lock(&builds.reported).clone();
        corpus.root_signature = manifest.root_signature;
        corpus.diagnostics = manifest.diagnostics;
        corpus.update(
            &Self::symbol_corpus_files(&manifest.file_digests),
            &reported,
        );

        let corpus = Arc::new(corpus);
        let bytes = corpus.estimated_heap_bytes();
        self.cache_state
            .symbol_corpus_cache
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(repository_id, Arc::clone(&corpus), bytes);
        corpus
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

    fn symbol_corpus_root_signature(file_digests: &[FileMetadataDigest]) -> String {
        format!(
            "stable-symbol-v{}:{}",
            crate::indexer::STABLE_SYMBOL_ID_ALGORITHM_VERSION,
            Self::root_signature(file_digests)
        )
    }

    pub(super) fn symbol_corpus_files(
        file_digests: &[FileMetadataDigest],
    ) -> Vec<&FileMetadataDigest> {
        file_digests
            .iter()
            .filter(|digest| {
                supported_language_for_path(&digest.path, LanguageCapability::SymbolCorpus)
                    .is_some()
            })
            .collect()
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

    /// Lets tests compare whole corpora.
    impl PartialEq for SymbolGraph {
        fn eq(&self, other: &Self) -> bool {
            format!("{self:?}") == format!("{other:?}")
        }
    }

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

        let symbols = vec![
            symbol("outer", "/repo/src/a.rs", 0, 100),
            symbol("inner", "/repo/src/a.rs", 10, 80),
            symbol("leaf", "/repo/src/a.rs", 20, 30),
            symbol("other-file", "/repo/src/b.rs", 20, 30),
        ];
        let by_path = BTreeMap::from([
            ("src/a.rs".to_owned(), vec![0, 1, 2]),
            ("src/b.rs".to_owned(), vec![3]),
        ]);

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
            server.update_symbol_corpus(
                &SymbolCorpusBuilds::default(),
                "repo".into(),
                "repo".into(),
                root.clone(),
                manifest(),
            );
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
