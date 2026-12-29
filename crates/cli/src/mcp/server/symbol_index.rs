//! Symbol corpus construction and caching for navigation-oriented MCP tools.
//!
//! Repository corpora are expensive enough to cache across requests. The cache keeps one corpus
//! per repository within a byte budget, and concurrent requests share a single build.

use std::collections::HashSet;
use std::sync::{MutexGuard, TryLockError};

use rayon::prelude::*;

use super::*;
use crate::indexer::{
    Names, SourceEvidence, SourceFacts, StoredSourceFacts, SymbolsByFullName, SymbolsByName,
    name_order,
};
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
    /// The index snapshot that has exactly these files.
    snapshot_id: Option<String>,
    file_digests: Arc<Vec<FileMetadataDigest>>,
    diagnostics: RepositoryDiagnosticsSummary,
}

/// Files that are parsed at once. Rayon starts work from other requests only when its workers run
/// dry, so small batches let a search in another repository in between them.
const CORPUS_BATCH_FILES: usize = 256;
/// Files that are only read at once, which is many times faster than parsing. An index run gets its
/// turn after each batch as well, so small ones would add up its turns.
const READ_BATCH_FILES: usize = 2048;

/// Above this many reported paths, all files are compared.
const MAX_REPORTED_PATHS: usize = 4096;

/// How long a request waits for an index run that has not stored all symbols yet. An answer has to
/// be ready within 30 seconds, and it still parses or reads files after the wait.
const INDEX_RUN_WAIT: Duration = Duration::from_secs(if cfg!(test) { 3 } else { 15 });
const INDEX_RUN_POLL: Duration = Duration::from_millis(200);

/// New position of a symbol whose file changed or is gone.
const REMOVED: usize = usize::MAX;

/// What a corpus has to do for one file.
enum SourceFileUpdate {
    /// The old corpus has this content at this file position.
    Kept(usize),
    Read(Option<blake3::Hash>, Option<SourceFacts>),
    /// An index run is still to store the facts of this file.
    LeftToIndex,
}

/// A file whose facts an index run may have stored.
struct OpenFile<'a> {
    path: &'a Path,
    relative_path: String,
    hash: Option<blake3::Hash>,
    /// Hash of the content that the old corpus has.
    old_hash: Option<blake3::Hash>,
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

fn read_source(root: &Path, path: &Path) -> Option<(String, blake3::Hash)> {
    let source = workspace_file::read_to_string(root, path).ok()?;
    let hash = blake3::hash(source.as_bytes());
    Some((source, hash))
}

/// Waits until an index run has stored the facts of nearly all `open_files`, until it ends, or until
/// `answer_by`. Returns the stored facts, and whether files without facts are left to the run.
fn facts_of_index_run(
    root: &Path,
    repository_id: &str,
    mut open_files: Vec<OpenFile<'_>>,
    index_run_parses_files: impl Fn() -> bool,
    answer_by: Instant,
) -> (StoredSourceFacts, bool) {
    for batch in open_files.chunks_mut(READ_BATCH_FILES) {
        batch.par_iter_mut().with_max_len(8).for_each(|file| {
            file.hash = read_source(root, file.path).map(|(_, hash)| hash);
        });
    }
    // An index run reports all files, and most of them still have the content they had.
    open_files.retain(|file| file.hash != file.old_hash);

    let mut stored_facts = StoredSourceFacts::default();
    loop {
        // Asked first, because a run stores facts until its end.
        let index_run_goes_on = index_run_parses_files();
        let paths = open_files
            .iter()
            .map(|file| file.relative_path.as_str())
            .collect::<HashSet<_>>();
        stored_facts.add(StoredSourceFacts::load(root, repository_id, |path| {
            paths.contains(path)
        }));
        open_files.retain(|file| {
            file.hash
                .is_some_and(|hash| !stored_facts.is_current(&file.relative_path, &hash))
        });
        let misses_many = open_files.len() > CORPUS_BATCH_FILES;
        if !index_run_goes_on || !misses_many || Instant::now() >= answer_by {
            return (stored_facts, index_run_goes_on && misses_many);
        }
        std::thread::sleep(INDEX_RUN_POLL);
    }
}

impl ReportedFiles {
    fn contains(&self, relative_path: &str) -> bool {
        Path::new(relative_path)
            .ancestors()
            .filter_map(Path::to_str)
            .any(|path| self.paths.contains_key(path))
    }
}

/// Lets `positions`, which are in the order of `order`, follow the symbols to `new_positions` and
/// merges `added` into them.
fn update_positions(
    positions: &mut Vec<usize>,
    new_positions: Option<&[usize]>,
    mut added: Vec<usize>,
    order: impl Fn(usize, usize) -> std::cmp::Ordering,
) {
    let order = |left: usize, right: usize| order(left, right).then(left.cmp(&right));
    let mut old = std::mem::take(positions);
    if let Some(new_positions) = new_positions {
        old.retain_mut(|position| {
            *position = new_positions[*position];
            *position != REMOVED
        });
    }
    added.sort_unstable_by(|left, right| order(*left, *right));
    positions.reserve_exact(old.len() + added.len());
    let mut old = old.as_slice();
    for position in added {
        let before = old.partition_point(|other| order(*other, position).is_lt());
        positions.extend(&old[..before]);
        positions.push(position);
        old = &old[before..];
    }
    positions.extend(old);
}

impl RepositorySymbolCorpus {
    /// Position of the symbol with this id. Of symbols that share an id, the last counts.
    pub(super) fn symbol_index(&self, stable_id: StableSymbolId) -> Option<usize> {
        let positions = &self.positions_by_stable_id;
        let id = |position: usize| self.symbols[position].stable_id;
        let end = positions.partition_point(|position| id(*position) <= stable_id);
        let position = *positions[..end].last()?;
        (id(position) == stable_id).then_some(position)
    }

    pub(super) fn symbols_by_name(&self) -> SymbolsByName<'_> {
        SymbolsByName::new(&self.symbols, &self.positions_by_name)
    }

    pub(super) fn symbols_by_canonical_name(&self) -> SymbolsByFullName<'_> {
        SymbolsByFullName::new(
            &self.canonical_symbol_names,
            &self.positions_by_canonical_name,
        )
    }

    pub(super) fn canonical_symbol_name(&self, stable_id: StableSymbolId) -> Option<&str> {
        self.canonical_symbol_names[self.symbol_index(stable_id)?].as_deref()
    }

    pub(super) fn source_within_root(&self, path: &Path) -> Option<String> {
        FriggMcpServer::navigation_path_within_root(&self.root, path)
            .then(|| workspace_file::read_to_string(&self.root, path).ok())
            .flatten()
    }

    pub(super) fn goose_symbols(&self) -> GooseSymbols<'_> {
        GooseSymbols {
            symbols: &self.symbols,
            by_name: self.symbols_by_name(),
            full_names: &self.canonical_symbol_names,
            imports: &self.goose_imports,
        }
    }

    /// Relations between symbols that PHP and Blade files state, such as parent types and handlers.
    pub(super) fn relations(&self) -> &SymbolGraph {
        self.relations.get_or_init(|| {
            let php = &self.php_evidence_by_relative_path;
            let declarations = php.par_iter().flat_map_iter(|(relative_path, evidence)| {
                php_declaration_relation_edges_for_relations(
                    relative_path,
                    &self.symbols,
                    &self.symbols_by_relative_path,
                    self.symbols_by_name(),
                    &evidence.declaration_relations,
                )
            });
            let php_targets = php.par_iter().flat_map_iter(|(_, evidence)| {
                resolve_php_target_evidence_edges(
                    &self.symbols,
                    |id| self.symbol_index(id),
                    self.symbols_by_canonical_name(),
                    evidence,
                )
            });
            let blade = &self.blade_evidence_by_relative_path;
            let blade_targets = blade.par_iter().flat_map_iter(|(_, evidence)| {
                resolve_blade_relation_evidence_edges(
                    &self.symbols,
                    |id| self.symbol_index(id),
                    self.symbols_by_name(),
                    evidence,
                )
            });
            let id = |position: usize| self.symbols[position].stable_id;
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
                .into_par_iter()
                .filter_map(|position| Some(&self.symbols[self.symbol_index(id(position))?]))
                .collect::<Vec<_>>();
            register_symbol_definitions(&mut graph, &self.repository_id, symbols);
            for (source, target, relation) in edges {
                let _ =
                    graph.add_relation(&id(source).to_string(), &id(target).to_string(), relation);
            }
            graph
        })
    }

    /// Brings the corpus to the state of `files`, which are sorted by path. Only changed files are
    /// read, and the result equals a corpus built from nothing.
    ///
    /// The indexes refer to symbols by position. So the symbols of unchanged files move to their
    /// new places first, then the indexes follow them, and the changed files are added last.
    ///
    /// With many changed files and an index run that parses them as well, this waits until
    /// `answer_by` for what the run stores, and then leaves out the rest.
    fn update(
        &mut self,
        files: &[&FileMetadataDigest],
        reported: &ReportedFiles,
        index_run_parses_files: impl Fn() -> bool,
        answer_by: Instant,
    ) {
        self.relations = OnceLock::new();
        let root = self.root.clone();
        let old_paths = std::mem::take(&mut self.source_paths);
        let old_files = std::mem::take(&mut self.source_files);
        let old_position = |file: &FileMetadataDigest| old_paths.binary_search(&file.path).ok();
        let same_metadata = |file: &FileMetadataDigest, old: usize| {
            let old = &old_files[old];
            !old.left_to_index && old.size_bytes == file.size_bytes && old.mtime_ns == file.mtime_ns
        };
        let changed = files
            .iter()
            .filter(|file| !old_position(file).is_some_and(|old| same_metadata(file, old)))
            .count();
        let mut open_files = Vec::new();
        if index_run_parses_files() {
            open_files.extend(files.iter().filter_map(|file| {
                let relative_path = FriggMcpServer::relative_display_path(&root, &file.path);
                let old = old_position(file);
                let is_unchanged = old.is_some_and(|old| same_metadata(file, old))
                    && !reported.contains(&relative_path);
                (!is_unchanged).then(|| OpenFile {
                    path: &file.path,
                    relative_path,
                    hash: None,
                    old_hash: old.and_then(|old| old_files[old].hash),
                })
            }));
        }
        let (stored_facts, leaves_rest_to_index) = if open_files.len() > CORPUS_BATCH_FILES {
            facts_of_index_run(
                &root,
                &self.runtime_repository_id,
                open_files,
                index_run_parses_files,
                answer_by,
            )
        } else if changed > CORPUS_BATCH_FILES {
            // The few files of an edit are newer than the stored results.
            let stored = StoredSourceFacts::load(&root, &self.runtime_repository_id, |_| true);
            (stored, false)
        } else {
            (StoredSourceFacts::default(), false)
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
            let Some((source, hash)) = read_source(&root, &file.path) else {
                return SourceFileUpdate::Read(None, None);
            };
            match old {
                Some(old) if old_files[old].hash == Some(hash) => SourceFileUpdate::Kept(old),
                _ if leaves_rest_to_index && !stored_facts.is_current(&relative_path, &hash) => {
                    SourceFileUpdate::LeftToIndex
                }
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
        // Each batch is merged at once, because the buffers of all files together would leave holes
        // between the strings that stay.
        let batch_files = if leaves_rest_to_index {
            READ_BATCH_FILES
        } else {
            CORPUS_BATCH_FILES
        };
        for files in files.chunks(batch_files) {
            let updates = files
                .par_iter()
                .with_max_len(8)
                .map(compare)
                .collect::<Vec<_>>();
            for (file, update) in files.iter().zip(updates) {
                let first_symbol = self.symbols.len();
                let left_to_index = matches!(update, SourceFileUpdate::LeftToIndex);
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
                    SourceFileUpdate::LeftToIndex => (None, false),
                };
                self.source_paths.push(file.path.clone());
                self.source_files.push(CorpusSourceFile {
                    size_bytes: file.size_bytes,
                    mtime_ns: file.mtime_ns,
                    hash,
                    parsed,
                    left_to_index,
                    first_symbol,
                    symbol_count: self.symbols.len() - first_symbol,
                });
            }
        }
        drop(stored_facts);
        self.is_incomplete = self.source_files.iter().any(|file| file.left_to_index);
        #[cfg(all(target_os = "linux", target_env = "gnu"))]
        if changed > CORPUS_BATCH_FILES {
            // They take up to a seventh of the finished corpus.
            crate::heap_trim::trim();
        }
        for (path, _) in old_paths.iter().zip(gone).filter(|(_, gone)| *gone) {
            self.remove_evidence(path);
        }
        self.symbols.shrink_to_fit();
        self.canonical_symbol_names.shrink_to_fit();
        self.rust_symbol_context_by_index.shrink_to_fit();
        new_positions.resize(new_positions.len() + old_symbols.count(), REMOVED);
        self.diagnostics.symbol_extraction_count = self
            .source_files
            .iter()
            .filter(|file| !file.parsed && !file.left_to_index)
            .count();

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
        let symbols = self.symbols.as_slice();
        let names = self.canonical_symbol_names.as_slice();
        let files = &self.source_files;
        let read_symbols = move || {
            read_files.iter().flat_map(|file| {
                let file = files[*file];
                file.first_symbol..file.first_symbol + file.symbol_count
            })
        };
        let stable_id = move |position: usize| symbols[position].stable_id;
        let by_stable_id = &mut self.positions_by_stable_id;
        let by_name = &mut self.positions_by_name;
        let by_canonical_name = &mut self.positions_by_canonical_name;
        rayon::scope(|scope| {
            scope.spawn(|_| {
                if moved {
                    self.symbols_by_relative_path.retain(|_, positions| {
                        positions.retain_mut(|position| {
                            *position = new_positions[*position];
                            *position != REMOVED
                        });
                        !positions.is_empty()
                    });
                }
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
            let new_positions = moved.then_some(new_positions);
            scope.spawn(move |_| {
                let added = read_symbols().collect();
                update_positions(by_stable_id, new_positions, added, |left, right| {
                    stable_id(left).cmp(&stable_id(right))
                });
            });
            scope.spawn(move |_| {
                let added = read_symbols().collect();
                update_positions(by_name, new_positions, added, |left, right| {
                    name_order(&symbols[left].name, &symbols[right].name)
                });
            });
            // Only PHP has names at this point.
            scope.spawn(move |_| {
                let added = read_symbols().filter(|position| names[*position].is_some());
                update_positions(
                    by_canonical_name,
                    new_positions,
                    added.collect(),
                    |left, right| {
                        name_order(names.name(left), names.name(right))
                            .then_with(|| stable_id(left).cmp(&stable_id(right)))
                    },
                );
            });
        });
        self.rust_implementation_facts.retain_mut(|fact| {
            fact.source_symbol_index = new_positions[fact.source_symbol_index];
            fact.source_symbol_index != REMOVED
        });
    }

    /// Adds the Rust, Blood and Goose facts of `read_files`, which refer to positions of symbols.
    fn add_symbol_facts(&mut self, read_files: &[usize]) {
        let read_files = read_files
            .iter()
            .filter_map(|file| {
                let path = &self.source_paths[*file];
                let language = supported_language_for_path(path, LanguageCapability::SymbolCorpus)?;
                matches!(
                    language,
                    SymbolLanguage::Rust | SymbolLanguage::Blood | SymbolLanguage::Goose
                )
                .then_some((*file, language))
            })
            .collect::<Vec<_>>();
        for files in read_files.chunks(READ_BATCH_FILES) {
            let batch = files
                .par_iter()
                .with_max_len(8)
                .filter_map(|(file, language)| Some((*file, self.symbol_facts(*file, *language)?)))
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

    fn symbol_facts(&self, file: usize, language: SymbolLanguage) -> Option<SymbolFacts> {
        let path = &self.source_paths[file];
        let file_symbol_indices = self
            .symbols_by_relative_path
            .get(&FriggMcpServer::relative_display_path(&self.root, path))
            .map(Vec::as_slice)
            // A Goose file that declares nothing still imports others.
            .or((language == SymbolLanguage::Goose).then_some(&[]))?;
        if !FriggMcpServer::navigation_path_within_root(&self.root, path) {
            return None;
        }
        let (source, hash) = read_source(&self.root, path)?;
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
        if paths.is_none() {
            self.forget_whether_own_indexes_are_current(repository_id);
        }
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
        let (source, hash) = read_source(&workspace.root, path)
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
    ///
    /// While an index run has not stored the symbols of many files yet, the corpus is incomplete.
    /// It stays in the cache only as the start of the next update.
    pub(super) fn collect_repository_symbol_corpus(
        &self,
        repository_id: String,
        runtime_repository_id: String,
        root: PathBuf,
    ) -> Result<Arc<RepositorySymbolCorpus>, ErrorData> {
        Self::ensure_symbol_corpus_still_wanted()?;
        // Counts from the arrival, so requests that wait for each other do not add up their waits.
        let answer_by = Instant::now() + INDEX_RUN_WAIT;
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
                answer_by,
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

    /// Returns the cached corpus if it was built from all files that the manifest lists.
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
                !corpus.is_incomplete
                    && corpus.root_signature == manifest.root_signature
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
            .all(|(path, file)| read_source(&corpus.root, path).map(|(_, hash)| hash) == file.hash)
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
        let snapshot_id = validated_snapshot
            .as_ref()
            .map(|snapshot| snapshot.snapshot_id.clone());
        let mut diagnostics = RepositoryDiagnosticsSummary::default();
        let mut states_hash = None;
        let mut unsettled = Vec::new();
        let file_digests = match validated_snapshot {
            Some(snapshot) => snapshot.digests,
            None => {
                let live = live_files(root).map_err(Self::map_frigg_error)?;
                if !watched {
                    states_hash = Some(live.states_hash());
                    let files = live.unsettled_files();
                    unsettled = files
                        .map(|path| Self::relative_display_path(root, path))
                        .collect();
                }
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
            // Nobody reports an edit that keeps size and time. But then the files no longer match the
            // index, or match a newer one, or have another state if they did not match before. So
            // every change makes the next request compare all files. Only a file that was edited right
            // before the last request can have changed again and kept its state.
            let mut last_files = lock(&builds.unwatched_files);
            let last_unsettled = std::mem::replace(&mut *lock(&builds.unsettled_files), unsettled);
            let files = Some(UnwatchedFiles {
                root_signature: root_signature.clone(),
                snapshot_id: snapshot_id.clone(),
                states_hash,
            });
            if *last_files != files {
                self.report_symbol_corpus_files(repository_id, None);
                *last_files = files;
            } else if !last_unsettled.is_empty() {
                self.forget_whether_own_indexes_are_current(repository_id);
                self.report_symbol_corpus_files(repository_id, Some(&last_unsettled));
            }
        }
        Ok(SymbolCorpusManifest {
            root_signature,
            snapshot_id,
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
        answer_by: Instant,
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
        // The search data of a snapshot is stored after all of its files were parsed. What an index
        // run does then, such as embeddings, brings no more symbols.
        let storage = resolve_provenance_db_path(&corpus.root).map(Storage::new);
        let runtime_repository_id = corpus.runtime_repository_id.clone();
        let is_searchable = |snapshot_id: &str| {
            let newest = storage.as_ref().ok().and_then(|storage| {
                let versions = crate::searcher::required_retrieval_projection_versions();
                storage
                    .load_newest_searchable_snapshot_id(&runtime_repository_id, &versions)
                    .ok()?
            });
            newest.as_deref() == Some(snapshot_id)
        };
        let reported = lock(&builds.reported).clone();
        corpus.root_signature = manifest.root_signature;
        corpus.diagnostics = manifest.diagnostics;
        corpus.update(
            &Self::symbol_corpus_files(&manifest.file_digests),
            &reported,
            || {
                !self
                    .active_repository_index_tasks(&repository_id)
                    .is_empty()
                    && !manifest.snapshot_id.as_deref().is_some_and(is_searchable)
            },
            answer_by,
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
                stable_id: blake3::hash(id.as_bytes()).into(),
                language: SymbolLanguage::Rust,
                kind: SymbolKind::Function,
                name: id.to_owned(),
                path: Path::new(path).into(),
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
                Instant::now(),
            );
        });

        let cached = server
            .cached_symbol_corpus("repo", &manifest())
            .expect("the retry should find the finished corpus");
        let inner = cached
            .symbols_by_name()
            .named("inner")
            .next()
            .expect("the corpus should hold the inner symbol");
        let container = cached.container_symbol_index_by_index[inner]
            .expect("containers should be resolved for every symbol");
        assert_eq!(cached.symbols[container].name, "outer");
        let _ = fs::remove_dir_all(root);
    }
}
