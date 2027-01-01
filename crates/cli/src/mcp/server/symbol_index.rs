//! Incremental symbol corpora for search and navigation. Requests serialize builds per repository
//! and share a byte-budgeted cache.

use std::collections::HashSet;
use std::sync::{MutexGuard, TryLockError};

use rayon::prelude::*;

use super::*;
use crate::indexer::{
    Names, SourceEvidence, SourceFacts, StoredSourceFacts, SymbolKind, SymbolsByFullName,
    SymbolsByName, name_order,
};
use crate::languages::{
    BladeSourceEvidence, GooseImport, GooseSymbols, PhpSourceEvidence, RustIndexedSourceAnalysis,
    RustSymbolContext, analyze_rust_indexed_source, assign_blood_containers,
    assign_goose_containers, blood_symbol_names, goose_imports, goose_signature_suffixes,
    goose_symbol_names, rattle_symbol_names,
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

/// Small parse batches let Rayon schedule work for other repositories between batches.
const CORPUS_BATCH_FILES: usize = 256;
/// Read-only batches amortize scheduling overhead across more files than parse batches.
const READ_BATCH_FILES: usize = 2048;

/// Above this many reported paths, all files are compared.
const MAX_REPORTED_PATHS: usize = 4096;

/// Reserve time to read and parse files after waiting for the index writer.
const INDEX_RUN_WAIT: Duration = Duration::from_secs(if cfg!(test) { 3 } else { 15 });
const INDEX_RUN_POLL: Duration = Duration::from_millis(200);

/// Sentinel for old positions whose source file changed or disappeared.
const REMOVED: usize = usize::MAX;

enum SourceFileUpdate {
    /// Position of the unchanged file in the old corpus.
    Kept(usize),
    Read(Option<blake3::Hash>, Option<SourceFacts>),
    /// The index writer has not published this file's facts yet.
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

/// Per-file analysis that depends on final corpus positions rather than file-local offsets.
enum SymbolFacts {
    Rust(RustIndexedSourceAnalysis, Vec<(usize, String)>),
    Blood(Vec<(usize, String)>),
    Goose {
        names: Vec<(usize, String)>,
        imports: Vec<GooseImport>,
        suffixes: Vec<(usize, Box<str>)>,
    },
    /// Source changed after symbol extraction.
    Outdated,
}

/// A contended build lock signals that another request may have refreshed the corpus.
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

/// Waits for the writer until at most one parse batch remains, the run ends, or `answer_by`.
/// The flag defers a larger remainder to a still-active writer.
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
    // A full index report includes unchanged files.
    open_files.retain(|file| file.hash != file.old_hash);

    let mut stored_facts = StoredSourceFacts::default();
    loop {
        // Read activity first so a finishing writer's final batch is visible below.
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

/// Retained symbols keep their relative order, so only the new positions need sorting.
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
    /// The last definition in corpus order wins when stable ids collide.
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

    /// Builds the PHP and Blade relation graph on first use from declaration and target evidence.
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
            // Edges require registered endpoints. Resolve each id through the corpus even
            // when its winning definition did not contribute an edge.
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

    /// Updates the corpus from a path-sorted manifest. Remap retained symbols before merging
    /// new ones because lookup indexes store positions. Files deferred to the index writer
    /// make this corpus incomplete.
    fn update(
        &mut self,
        files: &[&FileMetadataDigest],
        reported: &ReportedFiles,
        index_run_parses_files: impl Fn() -> bool,
        answer_by: Instant,
    ) {
        self.relations = OnceLock::new();
        self.proto_maps = OnceLock::new();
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
            // Only large updates justify loading stored facts; small edits usually need parsing.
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
        // Merge per batch to limit temporary buffers interleaved with retained strings.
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
                            // Its declaring file may have changed or disappeared.
                            self.rust_symbol_context_by_index
                                .push(context.filter(|c| !c.inherited_module_gate));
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
            // Return temporary source-fact allocations after a large update.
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
        self.apply_rust_module_gates();
        self.goose_imports.resolve();
        self.container_symbol_index_by_index = FriggMcpServer::container_symbol_index_by_index(
            &self.symbols,
            &self.symbols_by_relative_path,
            &self.blade_evidence_by_relative_path,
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
        // Retain only the evidence needed for outlines and the lazy relation graph.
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
                    component_ends: evidence.component_ends,
                    ..BladeSourceEvidence::default()
                };
                self.blade_evidence_by_relative_path
                    .insert(relative_path, relations);
            }
            None => {}
        }
    }

    /// Remaps retained symbol positions and inserts symbols from reread files.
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
            // Only PHP supplies full names during extraction. Other languages add theirs later.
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
        self.rust_external_modules.retain_mut(|module| {
            module.source_symbol_index = new_positions[module.source_symbol_index];
            module.source_symbol_index != REMOVED
        });
        if moved {
            self.goose_signature_suffixes = std::mem::take(&mut self.goose_signature_suffixes)
                .into_iter()
                .filter_map(|(old, suffix)| {
                    let new = new_positions[old];
                    (new != REMOVED).then_some((new, suffix))
                })
                .collect();
        }
    }

    /// Analyze files in parallel, then merge language facts in path order.
    fn add_symbol_facts(&mut self, read_files: &[usize]) {
        let read_files = read_files
            .iter()
            .filter_map(|file| {
                let path = &self.source_paths[*file];
                let language = supported_language_for_path(path, LanguageCapability::SymbolCorpus)?;
                matches!(
                    language,
                    SymbolLanguage::Rust
                        | SymbolLanguage::Rattle
                        | SymbolLanguage::Blood
                        | SymbolLanguage::Goose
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
                    SymbolFacts::Rust(analysis, names) => {
                        self.set_full_names(names);
                        for (position, context) in analysis.symbol_contexts_by_index {
                            self.rust_symbol_context_by_index[position] = Some(context);
                        }
                        let first_symbol = self.source_files[file].first_symbol;
                        let place = self
                            .rust_external_modules
                            .partition_point(|module| module.source_symbol_index < first_symbol);
                        self.rust_external_modules
                            .splice(place..place, analysis.external_modules);
                        let place = self
                            .rust_implementation_facts
                            .partition_point(|fact| fact.source_symbol_index < first_symbol);
                        self.rust_implementation_facts
                            .splice(place..place, analysis.implementation_facts);
                    }
                    SymbolFacts::Blood(names) => self.set_full_names(names),
                    SymbolFacts::Goose {
                        names,
                        imports,
                        suffixes,
                    } => {
                        self.set_full_names(names);
                        self.goose_signature_suffixes.extend(suffixes);
                        self.goose_imports
                            .by_file
                            .insert(self.source_paths[file].clone(), imports);
                    }
                    // Force a reread on the next reported edit instead of reusing stale facts.
                    SymbolFacts::Outdated => self.source_files[file].hash = None,
                }
            }
        }
    }

    /// Only one explicit gate may claim a file. Another declaration (including a
    /// runtime alias) vetoes the inference regardless of source or batch order.
    fn apply_rust_module_gates(&mut self) {
        if self.is_incomplete {
            return;
        }
        let mut gates = BTreeMap::new();
        for module in &self.rust_external_modules {
            let Some(file) = module.target(&self.symbols, &self.source_paths) else {
                continue;
            };
            let support = module.path_attribute.is_none()
                && self.rust_symbol_context_by_index[module.source_symbol_index]
                    .is_some_and(|context| context.inside_cfg_test);
            gates
                .entry(file)
                .and_modify(|gate| *gate = false)
                .or_insert(support);
        }
        for (file, support) in gates {
            if support {
                let file = self.source_files[file];
                for context in &mut self.rust_symbol_context_by_index
                    [file.first_symbol..file.first_symbol + file.symbol_count]
                {
                    context.get_or_insert(RustSymbolContext {
                        inherited_module_gate: true,
                        ..RustSymbolContext::default()
                    });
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
            // Goose files can import symbols without declaring any.
            .or((language == SymbolLanguage::Goose).then_some(&[]))?;
        if !FriggMcpServer::navigation_path_within_root(&self.root, path) {
            return None;
        }
        let (source, hash) = read_source(&self.root, path)?;
        if self.source_files[file].hash != Some(hash) {
            return Some(SymbolFacts::Outdated);
        }
        Some(match language {
            SymbolLanguage::Rust | SymbolLanguage::Rattle => {
                let names = if language == SymbolLanguage::Rattle {
                    rattle_symbol_names(
                        &FriggMcpServer::relative_display_path(&self.root, path),
                        &self.symbols,
                        file_symbol_indices,
                    )
                } else {
                    Vec::new()
                };
                SymbolFacts::Rust(
                    analyze_rust_indexed_source(&source, &self.symbols, file_symbol_indices),
                    names,
                )
            }
            SymbolLanguage::Goose => SymbolFacts::Goose {
                names: goose_symbol_names(&source, &self.symbols, file_symbol_indices),
                imports: goose_imports(&source),
                suffixes: goose_signature_suffixes(&source, &self.symbols, file_symbol_indices),
            },
            _ => SymbolFacts::Blood(blood_symbol_names(
                &source,
                &self.symbols,
                file_symbol_indices,
            )),
        })
    }
}

impl FriggMcpServer {
    /// Keep live and cached outlines on the same enclosing symbols. Blade component
    /// bodies can contain children even though the navigation span covers only the name.
    pub(super) fn outline_ancestors<'a>(
        symbols: &[SymbolDefinition],
        index: usize,
        stack: &'a mut Vec<usize>,
        blade: Option<&BladeSourceEvidence>,
    ) -> &'a [usize] {
        let symbol = &symbols[index];
        while let Some(&parent) = stack.last() {
            let parent = &symbols[parent];
            if Self::source_span_strictly_contains(&parent.span, &symbol.span)
                || blade.is_some_and(|evidence| evidence.component_contains(parent, symbol))
            {
                break;
            }
            stack.pop();
        }
        // List TypeScript parameter properties and Python instance fields on the class
        // without popping the method for subsequent local symbols.
        if let [.., class, method] = stack.as_slice()
            && symbols[*method].kind == SymbolKind::Method
            && symbols[*class].kind == SymbolKind::Class
            && match (symbol.language, symbol.kind) {
                (SymbolLanguage::Python, SymbolKind::Field) => true,
                (SymbolLanguage::TypeScript, SymbolKind::Property) => {
                    symbols[*method].name == "constructor"
                        && symbol.span.end_byte.saturating_sub(symbol.span.start_byte)
                            == symbol.name.len()
                }
                _ => false,
            }
        {
            return &stack[..stack.len() - 1];
        }
        stack
    }

    fn container_symbol_index_by_index(
        symbols: &[SymbolDefinition],
        symbols_by_relative_path: &BTreeMap<String, Vec<usize>>,
        blade_evidence: &BTreeMap<String, BladeSourceEvidence>,
    ) -> Vec<Option<usize>> {
        let mut containers = vec![None; symbols.len()];
        for (path, file_symbol_indices) in symbols_by_relative_path {
            let blade = blade_evidence.get(path);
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
                containers[symbol_index] =
                    Self::outline_ancestors(symbols, symbol_index, &mut open_containers, blade)
                        .last()
                        .copied();
                open_containers.push(symbol_index);
            }
        }
        containers
    }

    /// Queues content checks for reported paths (`None` means all files). Deferring the checks
    /// keeps the watcher responsive and allows reuse after duplicate events.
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

    /// Reuses stored symbol facts only when their hash matches the live file and any expected hash.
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

    /// Build the corpus for an already scoped root. The public id keys the cache;
    /// the runtime id selects stored facts. Updates can populate the cache after timeout.
    /// Waiters can share a build whose manifest was read after they arrived, even if it
    /// is incomplete. Incomplete corpora seed later updates but never count as cache hits.
    pub(super) fn collect_repository_symbol_corpus(
        &self,
        repository_id: String,
        runtime_repository_id: String,
        root: PathBuf,
    ) -> Result<Arc<RepositorySymbolCorpus>, ErrorData> {
        Self::ensure_symbol_corpus_still_wanted()?;
        // Time waiting for another builder counts against the index wait budget.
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
            // Both files and cached results may have changed while waiting for the build lock.
            forget_file_checks(&root);
            ticket = live_files_number(&root);
            manifest =
                self.symbol_corpus_manifest(&repository_id, &runtime_repository_id, &root)?;
        }
        // Preserve later reports: they may describe edits this build never saw.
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

    /// Recheck reported paths by content: rapid edits can preserve both size and timestamp.
    /// The caller must hold `builds.latest` throughout the comparison.
    fn unchanged_symbol_corpus(
        &self,
        builds: &SymbolCorpusBuilds,
        repository_id: &str,
        manifest: &SymbolCorpusManifest,
    ) -> Option<Arc<RepositorySymbolCorpus>> {
        let corpus = self.cached_symbol_corpus(repository_id, manifest)?;
        let files = {
            let reported = lock(&builds.reported);
            // Schemas have no source hash below. Drop cached map spellings on a reported edit
            // even if it left the manifest's size and timestamp unchanged.
            if corpus.proto_maps.get().is_some()
                && manifest.file_digests.iter().any(|file| {
                    file.path.extension().is_some_and(|ext| ext == "proto")
                        && reported.contains(&Self::relative_display_path(&corpus.root, &file.path))
                })
            {
                return None;
            }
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
            Some(snapshot) => snapshot.files,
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
                        // A live manifest walk does not parse source files.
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
            // Without watch events, a changed snapshot or file state requires a full comparison.
            // Even with equal state, recheck recent edits that could share size and timestamp.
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
        // A concurrent reader must keep its original snapshot throughout navigation.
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
        // Once a snapshot is searchable, later indexing stages cannot add symbols to it.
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
        let (files, has_proto_schema) = Self::symbol_corpus_files(&manifest.file_digests);
        corpus.has_proto_schema = has_proto_schema;
        corpus.update(
            &files,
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

    /// An absent database selects the live manifest without creating storage on a read.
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
    ) -> (Vec<&FileMetadataDigest>, bool) {
        let mut files = Vec::new();
        let mut has_proto = false;
        for digest in file_digests {
            if supported_language_for_path(&digest.path, LanguageCapability::SymbolCorpus).is_some()
            {
                files.push(digest);
            } else if digest.path.extension().is_some_and(|ext| ext == "proto") {
                has_proto = true;
            }
        }
        (files, has_proto)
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
            FriggMcpServer::container_symbol_index_by_index(&symbols, &by_path, &BTreeMap::new()),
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
