//! Frigg's own index of Rust code, for repositories without one from rust-analyzer.
//!
//! [`frigg_scip_rust`] finds out what the names refer to. This module decides which files it reads,
//! keeps the result as a SCIP file, and tells whether that file still fits the sources.
//!
//! The index has its own directory, because everything in `.frigg/scip` also counts in ranking.

use std::collections::HashMap;
use std::io::{self, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::sync::{MutexGuard, PoisonError};

use frigg_scip_rust::{Document, SymbolKind};

use super::symbol_index::lock;
use super::*;
use crate::graph::scip::{
    ScipDocument, ScipMetadata, ScipOccurrence, ScipRange, ScipRelationship, ScipSymbol,
    ScipSymbolKind, ScipWriter, put_document,
};
use crate::graph::scip_index_covers;
use crate::manifest_validation::live_files;
use crate::settings::DEFAULT_MAX_FILE_BYTES;

/// Shown instead of an external tool.
pub(super) const OWN_RUST_TOOL: &str = "frigg";
const DIRECTORY: &str = ".frigg/rust";
const INDEX: &str = "index.scip";
/// What the next run continues from.
const STATE: &str = "index.state";
/// The sources that the index was made from, and the parts that it consists of.
const SOURCES: &str = "index.sources";
/// Resolving follows the nesting of the code. Only what is used of a stack takes memory.
const STACK_BYTES: usize = 32 << 20;
/// Larger files are left out. This is not the limit of the command line, because all processes have
/// to agree on which files belong to the index.
const MAX_SOURCE_BYTES: u64 = DEFAULT_MAX_FILE_BYTES as u64;
const SCIP_SYMBOL_ROLE_DEFINITION: u32 = 1;

/// What requests found out about the index that Frigg made itself, and from what.
///
/// The answers stay true until that changes. So a request without a change since the last one only
/// looks at the dates of a few files, and not at the whole repository.
#[derive(Default)]
pub(in crate::mcp::server) struct OwnIndexChecks {
    /// Whether another index of the language wins, by the SCIP files that there are.
    has_other: Answered<ScipFileSet>,
    /// Whether the index fits the sources, by the signature of the symbol corpus, the files of the
    /// index, and the precise config with the other SCIP files.
    is_current: Answered<(String, Vec<FileMetadataDigest>, ScipFileSet)>,
}

type Answered<Q> = Option<(Q, bool)>;

/// Returns the last answer if the question is the same, or finds out the new one.
fn remembered<Q: PartialEq>(
    last: &mut Answered<Q>,
    question: Q,
    find_out: impl FnOnce() -> bool,
) -> bool {
    match last {
        Some((asked, answer)) if *asked == question => *answer,
        _ => {
            let answer = find_out();
            *last = Some((question, answer));
            answer
        }
    }
}

/// A piece of the index file: its start, or the document of a source file.
///
/// The index can be damaged on disk, and then it would send readers to the wrong place. So every
/// piece is compared with its hash before anyone uses it.
struct Part {
    /// Empty for the start of the file.
    path: String,
    length: u64,
    hash: String,
}

impl Part {
    fn new(path: &str, bytes: &[u8]) -> Self {
        Self {
            path: path.to_owned(),
            length: bytes.len() as u64,
            hash: blake3::hash(bytes).to_hex().to_string(),
        }
    }

    fn parse(line: &str) -> Option<Self> {
        let (length, rest) = line.split_once(' ')?;
        let (hash, path) = rest.split_once(' ')?;
        Some(Self {
            path: serde_json::from_str(path).ok()?,
            length: length.parse().ok()?,
            hash: hash.to_owned(),
        })
    }

    /// The path is written with quotes, because it can contain line breaks.
    fn line(&self) -> String {
        let path = serde_json::Value::from(self.path.as_str());
        format!("{} {} {path}\n", self.length, self.hash)
    }

    /// Reads the piece from where the file is now.
    fn read(&self, index: &mut impl Read) -> io::Result<Vec<u8>> {
        let mut bytes = Vec::new();
        index.take(self.length).read_to_end(&mut bytes)?;
        if Self::new(&self.path, &bytes).hash != self.hash {
            return Err(io::Error::other("the index is damaged"));
        }
        Ok(bytes)
    }
}

/// The last index, to copy documents from that are still true.
struct EarlierIndex {
    index: fs::File,
    state: Vec<u8>,
    /// Documents with their offset, by path.
    documents: HashMap<String, (u64, Part)>,
}

impl EarlierIndex {
    /// Opens the last index of this version of Frigg, if it is complete.
    fn open(directory: &Path) -> Option<Self> {
        complete_signature(directory)?;
        let mut offset = 0u64;
        let mut documents = HashMap::new();
        for part in read_parts(directory)? {
            let start = offset;
            offset = offset.checked_add(part.length)?;
            documents.insert(part.path.clone(), (start, part));
        }
        let index = fs::File::open(directory.join(INDEX)).ok()?;
        (index.metadata().ok()?.len() == offset).then_some(Self {
            index,
            state: fs::read(directory.join(STATE)).ok()?,
            documents,
        })
    }

    fn document(&mut self, path: &str) -> io::Result<Vec<u8>> {
        let found = self.documents.get(path);
        let (offset, part) = found.ok_or_else(|| io::Error::other("a document is missing"))?;
        self.index.seek(SeekFrom::Start(*offset))?;
        part.read(&mut self.index)
    }
}

/// Whether there is a file that can be opened. A cloned repository can contain links, also to devices
/// that never end, and opening a named pipe waits for a writer.
fn is_regular_file(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|found| found.is_file())
}

/// The text of [`SOURCES`] without its last line, which is the hash of the others. All that reads the
/// index starts here, and without all of its files there is none.
fn read_sources(directory: &Path) -> Option<String> {
    if ![INDEX, STATE, SOURCES]
        .map(|name| directory.join(name))
        .iter()
        .all(|path| is_regular_file(path))
    {
        return None;
    }
    let mut text = fs::read_to_string(directory.join(SOURCES)).ok()?;
    let end = text.trim_end_matches('\n').rfind('\n')? + 1;
    let is_intact =
        text[end..].trim_end() == blake3::hash(&text.as_bytes()[..end]).to_hex().as_str();
    text.truncate(end);
    is_intact.then_some(text)
}

fn read_parts(directory: &Path) -> Option<Vec<Part>> {
    let sources = read_sources(directory)?;
    sources.lines().skip(1).map(Part::parse).collect()
}

/// The signature of the sources of an index, if this version of Frigg wrote it and nothing is
/// missing.
fn complete_signature(directory: &Path) -> Option<String> {
    let sources = read_sources(directory)?;
    let written = sources.lines().next()?;
    let (_, signature) = written.rsplit_once(' ')?;
    (stamp(directory, signature).ok()? == written).then(|| signature.to_owned())
}

/// Tells with which program and from which sources the files in a directory were made.
fn stamp(directory: &Path, signature: &str) -> io::Result<String> {
    let length = |name: &str| fs::metadata(directory.join(name)).map(|metadata| metadata.len());
    Ok(format!(
        "{} {:x} {} {} {signature}",
        env!("CARGO_PKG_VERSION"),
        frigg_scip_rust::version(),
        length(INDEX)?,
        length(STATE)?,
    ))
}

/// Makes the directory of the index. A cloned repository can contain symbolic links, and nothing
/// outside of it must be written because of them.
fn make_directory(root: &Path) -> FriggResult<PathBuf> {
    for name in [".frigg", DIRECTORY] {
        let directory = root.join(name);
        match fs::create_dir(&directory) {
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                if !fs::symlink_metadata(&directory)?.is_dir() {
                    let message = format!("{} has to be a directory", directory.display());
                    return Err(FriggError::InvalidInput(message));
                }
            }
            made => made?,
        }
    }
    Ok(root.join(DIRECTORY))
}

/// Makes a new file in the place of an unfinished one or of a link.
fn create_unfinished(root: &Path, name: &str) -> io::Result<fs::File> {
    let path = unfinished(root, name);
    let _ = fs::remove_file(&path);
    fs::File::create_new(path)
}

/// Another process can work on the same repository, and its lock ends with it. Some file systems
/// have no locks.
fn open_lock(root: &Path) -> io::Result<fs::File> {
    let path = unfinished(root, "lock");
    if fs::symlink_metadata(&path).is_ok_and(|found| !found.is_file()) {
        fs::remove_file(&path)?;
    }
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(false).open(path)
}

impl FriggMcpServer {
    pub(super) fn own_rust_index_path(root: &Path) -> PathBuf {
        root.join(DIRECTORY).join(INDEX)
    }

    /// Whether there is an index of Rust code from rust-analyzer or from the user. It always wins.
    pub(super) fn has_other_rust_index(root: &Path) -> bool {
        let Ok(entries) = fs::read_dir(root.join(".frigg/scip")) else {
            return false;
        };
        let config = Self::load_workspace_precise_config(root);
        let excluded =
            Self::compile_workspace_precise_exclude_matcher(root, &config.ingest_excludes);
        let canonical_root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
        let generators = Self::precise_generator_specs();
        entries.flatten().map(|entry| entry.path()).any(|path| {
            let Some(format) = ScipArtifactFormat::from_path(&path) else {
                return false;
            };
            if !is_regular_file(&path) {
                return false;
            }
            if Self::workspace_precise_excludes_path(root, &path, excluded.as_ref(), false)
                || !Self::scip_artifact_path_within_root(&canonical_root, &path)
            {
                return false;
            }
            // Only files that no generator of Frigg writes can be about anything.
            let name = path.file_name().unwrap_or_default();
            let mut generators = generators.iter();
            match generators.find(|generator| name == generator.output_artifact_name) {
                Some(generator) => generator.language == SymbolLanguage::Rust,
                // One that cannot be read is no help, so it does not stand in the way.
                None => fs::File::open(&path).is_ok_and(|payload| {
                    scip_index_covers(format.encoding(), payload, "rs").unwrap_or(false)
                }),
            }
        })
    }

    /// The files that the index covers, and a signature of their paths, sizes and times.
    fn own_rust_sources(root: &Path) -> FriggResult<(Vec<frigg_scip_rust::File>, String)> {
        let config = Self::load_workspace_precise_config(root);
        let excluded =
            Self::compile_workspace_precise_exclude_matcher(root, &config.generation_excludes);
        let live = live_files(root)?;
        let is_covered = |file: &&FileMetadataDigest| {
            let is_source = file
                .path
                .extension()
                .is_some_and(|extension| extension == "rs")
                || file
                    .path
                    .file_name()
                    .is_some_and(|name| name == "Cargo.toml");
            is_source
                && file.size_bytes <= MAX_SOURCE_BYTES
                && !Self::workspace_precise_excludes_path(
                    root,
                    &file.path,
                    excluded.as_ref(),
                    false,
                )
        };
        let mut entries: Vec<_> = live.entries.iter().filter(is_covered).cloned().collect();
        let mut files = Vec::with_capacity(entries.len());
        for entry in &mut entries {
            if let Ok(relative) = entry.path.strip_prefix(root) {
                entry.path = relative.to_path_buf();
            }
            let mut signature = DeterministicSignatureHasher::new();
            signature.write_u64(entry.size_bytes);
            signature.write_optional_u64(entry.mtime_ns);
            files.push(frigg_scip_rust::File {
                path: entry.path.to_string_lossy().replace('\\', "/"),
                signature: u64::from_str_radix(&signature.finish_hex()[..16], 16)
                    .map_err(|error| FriggError::Internal(error.to_string()))?,
            });
        }
        files.sort_by(|one, other| one.path.cmp(&other.path));
        Ok((files, Self::root_signature(&entries)))
    }

    /// Whether there is an index with all its files, from any state of the sources.
    pub(super) fn own_rust_index_is_complete(root: &Path) -> bool {
        complete_signature(&root.join(DIRECTORY)).is_some()
    }

    /// Whether the index was made from the files as they are now.
    pub(super) fn own_rust_index_is_current(root: &Path) -> bool {
        complete_signature(&root.join(DIRECTORY)).is_some_and(|written| {
            Self::own_rust_sources(root).is_ok_and(|(_, signature)| signature == written)
        })
    }

    /// The index of Rust code that Frigg made itself, if a request can use it now.
    ///
    /// Without it Frigg still finds its way in Rust code, so an outdated one with the wrong line
    /// numbers would only do harm. A navigation request that finds one starts the run that replaces
    /// it. `others` are the SCIP files that Frigg did not make itself.
    pub(super) fn usable_own_rust_index(
        &self,
        repository_id: &str,
        root: &Path,
        corpus_signature: Option<&str>,
        others: &ScipFileSet,
    ) -> Option<ScipArtifactDiscovery> {
        let directory = root.join(DIRECTORY);
        let mut files = Vec::new();
        for name in [INDEX, STATE, SOURCES] {
            let path = directory.join(name);
            let found = fs::symlink_metadata(&path).ok()?;
            if !found.is_file() {
                return None;
            }
            let modified = found.modified().ok();
            files.push(FileMetadataDigest {
                path,
                size_bytes: found.len(),
                mtime_ns: modified.and_then(Self::system_time_to_unix_nanos),
            });
        }
        let index = ScipArtifactDigest {
            path: files[0].path.clone(),
            format: ScipArtifactFormat::Protobuf,
            size_bytes: files[0].size_bytes,
            mtime_ns: files[0].mtime_ns,
        };

        let builds = self.symbol_corpus_builds(repository_id);
        let mut checks = lock(&builds.own_rust_index);
        if remembered(&mut checks.has_other, others.clone(), || {
            Self::has_other_rust_index(root)
        }) {
            return None;
        }
        let check = || Self::own_rust_index_is_current(root);
        let is_current = match corpus_signature {
            Some(signature) => {
                let question = (signature.to_owned(), files, others.clone());
                remembered(&mut checks.is_current, question, check)
            }
            None => check(),
        };
        drop(checks);
        if !is_current && corpus_signature.is_some() {
            self.refresh_outdated_own_rust_index(repository_id);
        }
        is_current.then(|| ScipArtifactDiscovery {
            candidate_directories: vec![directory.display().to_string()],
            artifact_digests: vec![index],
        })
    }

    /// Lets the next request look at the sources again, after a run that may have found the index up
    /// to date.
    pub(super) fn forget_whether_own_index_is_current(&self, repository_id: &str) {
        let builds = self.symbol_corpus_builds(repository_id);
        lock(&builds.own_rust_index).is_current = None;
    }

    /// Whether an opened index still says what was written.
    pub(super) fn own_rust_index_is_intact(root: &Path, index: &mut fs::File) -> bool {
        let Some(parts) = read_parts(&root.join(DIRECTORY)) else {
            return false;
        };
        let mut reader = BufReader::new(&mut *index);
        parts.iter().all(|part| part.read(&mut reader).is_ok()) && index.rewind().is_ok()
    }

    /// Makes a damaged index count as outdated, so that the next request writes it again.
    pub(super) fn discard_damaged_own_rust_index(root: &Path) -> io::Result<()> {
        let lock = open_lock(root)?;
        let _ = lock.lock();
        // Another process can have written it again since.
        let path = Self::own_rust_index_path(root);
        let is_intact = is_regular_file(&path)
            && Self::own_rust_index_is_intact(root, &mut fs::File::open(&path)?);
        match is_intact {
            true => Ok(()),
            false => fs::remove_file(root.join(DIRECTORY).join(SOURCES)),
        }
    }

    /// Starts to write a missing index while `frigg index` still fills the database, which this
    /// does not need. The generation that follows waits for it and reports it. One thread would
    /// only be shared.
    #[doc(hidden)]
    pub fn start_own_rust_generation(&self, repository_id: &str, threads: usize) {
        let mut specs = Self::precise_generator_specs().into_iter();
        let spec = specs.find(|spec| spec.language == SymbolLanguage::Rust);
        let workspace = self.workspace_for_precise_generation(repository_id);
        let (Some(spec), Ok(workspace), 2..) = (spec, workspace, threads) else {
            return;
        };
        if self.workspace_precise_generation_needed(&workspace, &spec, &[], &[])
            && Self::probe_precise_generator_tool(&workspace.root, &spec)
                .is_ok_and(|(tool, _)| tool.command == OWN_RUST_TOOL)
        {
            let root = workspace.root;
            let run = std::thread::spawn(move || {
                let started_at = Instant::now();
                let now = Self::scip_now_unix_ms();
                let mut summary = Self::run_own_rust_generation(&root, now, threads);
                summary.duration_ms = Some(started_at.elapsed().as_millis() as u64);
                summary
            });
            self.started_rust_generations()
                .insert(workspace.repository_id, run);
        }
    }

    pub(super) fn started_rust_generations(&self) -> MutexGuard<'_, StartedRustGenerations> {
        let started = self.runtime_state.started_rust_generations.lock();
        started.unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn run_own_rust_generation(
        root: &Path,
        generated_at_ms: u64,
        threads: usize,
    ) -> WorkspacePreciseGenerationSummary {
        match Self::write_own_rust_index(root, threads) {
            Ok(detail) => Self::precise_generation_succeeded_summary(
                generated_at_ms,
                &[Self::own_rust_index_path(root)],
                detail,
            ),
            Err(error) => Self::precise_failed_summary(generated_at_ms, None, error.to_string()),
        }
    }

    fn write_own_rust_index(root: &Path, threads: usize) -> FriggResult<String> {
        let directory = make_directory(root)?;
        let lock = open_lock(root)?;
        let _ = lock.lock();
        if Self::own_rust_index_is_current(root) {
            return Ok("already up to date".to_owned());
        }
        let mut written = Err(FriggError::Internal("there is no earlier index".to_owned()));
        if let Some(earlier) = EarlierIndex::open(&directory) {
            written = Self::continue_own_rust_index(root, threads, Some(earlier));
        }
        // What the last run left can be damaged.
        let written = written.or_else(|_| Self::continue_own_rust_index(root, threads, None));
        if written.is_err() {
            for name in [INDEX, STATE, SOURCES] {
                let _ = fs::remove_file(unfinished(root, name));
            }
        }
        written
    }

    fn continue_own_rust_index(
        root: &Path,
        threads: usize,
        mut earlier: Option<EarlierIndex>,
    ) -> FriggResult<String> {
        let directory = root.join(DIRECTORY);
        let (files, signature) = Self::own_rust_sources(root)?;
        let state = earlier
            .as_mut()
            .map(|earlier| std::mem::take(&mut earlier.state));

        let metadata = ScipMetadata {
            tool_name: OWN_RUST_TOOL,
            tool_version: env!("CARGO_PKG_VERSION"),
            project_root: &format!("file://{}", root.display()),
        };
        let mut start = Vec::new();
        ScipWriter::new(&mut start, &metadata)?.finish()?;
        let mut index = BufWriter::new(create_unfinished(root, INDEX)?);
        index.write_all(&start)?;
        let mut parts = Part::new("", &start).line();

        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .stack_size(STACK_BYTES)
            .build()
            .map_err(|error| FriggError::Internal(error.to_string()))?;
        let (state, summary) = pool.install(|| {
            frigg_scip_rust::update(
                &files,
                |path| fs::read_to_string(root.join(path)).ok(),
                state.as_deref(),
                |document| encode(&document),
                |path, document| {
                    let document = match (document, &mut earlier) {
                        (Some(document), _) => document,
                        (None, Some(earlier)) => earlier.document(path)?,
                        (None, None) => return Err(io::Error::other("there is no earlier index")),
                    };
                    parts.push_str(&Part::new(path, &document).line());
                    index.write_all(&document)
                },
            )
        })?;
        index.flush()?;
        drop(index);
        create_unfinished(root, STATE)?.write_all(&state)?;

        // Without its sources an index counts as outdated, so stopping in between is safe.
        Self::remove_file_if_exists(&directory.join(SOURCES)).map_err(FriggError::Internal)?;
        fs::rename(unfinished(root, INDEX), directory.join(INDEX))?;
        fs::rename(unfinished(root, STATE), directory.join(STATE))?;
        let mut sources = format!("{}\n{parts}", stamp(&directory, &signature)?);
        let hash = blake3::hash(sources.as_bytes()).to_hex();
        sources.push_str(&format!("{hash}\n"));
        create_unfinished(root, SOURCES)?.write_all(sources.as_bytes())?;
        fs::rename(unfinished(root, SOURCES), directory.join(SOURCES))?;
        Ok(format!(
            "files={} read={} resolved={}",
            summary.files, summary.read, summary.resolved
        ))
    }

    /// Writes the index again.
    ///
    /// Requests go on without it meanwhile. A run that failed is not repeated, and one that is
    /// still going looks at the sources again when it ends.
    fn refresh_outdated_own_rust_index(&self, repository_id: &str) {
        let mut specs = Self::precise_generator_specs().into_iter();
        let Some(spec) = specs.find(|spec| spec.language == SymbolLanguage::Rust) else {
            return;
        };
        let has_failed = self
            .scip_cached_workspace_precise_generation(repository_id, spec.generator_id)
            .is_some_and(|run| run.status != WorkspacePreciseGenerationStatus::Succeeded);
        if !has_failed && let Ok(workspace) = self.workspace_for_precise_generation(repository_id) {
            self.spawn_workspace_precise_generation(&workspace, vec![spec], &[], &[]);
        }
    }
}

/// Files appear next to the index only when they are complete.
fn unfinished(root: &Path, name: &str) -> PathBuf {
    root.join(".frigg").join(format!("rust-{name}.unfinished"))
}

fn encode(document: &Document) -> Vec<u8> {
    let symbol = |number: u32| document.symbols[number as usize].as_str();
    let occurrences = document
        .occurrences
        .iter()
        .map(|occurrence| ScipOccurrence {
            symbol: symbol(occurrence.symbol),
            range: ScipRange {
                start_line: occurrence.place.start_line,
                start_column: occurrence.place.start_column,
                end_line: occurrence.place.end_line,
                end_column: occurrence.place.end_column,
            },
            symbol_roles: match occurrence.is_definition {
                true => SCIP_SYMBOL_ROLE_DEFINITION,
                false => 0,
            },
        });
    let occurrences = occurrences.collect::<Vec<_>>();
    let relationships = document.declarations.iter().map(|declaration| {
        let implements = declaration.implements.map(|implemented| ScipRelationship {
            symbol: symbol(implemented),
            is_implementation: true,
            ..ScipRelationship::default()
        });
        let own_type = declaration.implemented_for.map(|own| ScipRelationship {
            symbol: symbol(own),
            is_type_definition: true,
            ..ScipRelationship::default()
        });
        implements.into_iter().chain(own_type).collect::<Vec<_>>()
    });
    let relationships = relationships.collect::<Vec<_>>();
    let symbols = document.declarations.iter().zip(&relationships);
    let symbols = symbols.map(|(declaration, relationships)| ScipSymbol {
        symbol: symbol(declaration.symbol),
        display_name: &declaration.name,
        kind: kind(declaration.kind),
        relationships,
    });
    let mut out = Vec::new();
    put_document(
        &mut out,
        &ScipDocument {
            language: "rust",
            relative_path: &document.path,
            occurrences: &occurrences,
            symbols: &symbols.collect::<Vec<_>>(),
        },
    );
    out
}

fn kind(kind: SymbolKind) -> ScipSymbolKind {
    match kind {
        SymbolKind::Module => ScipSymbolKind::Module,
        SymbolKind::Struct => ScipSymbolKind::Struct,
        SymbolKind::Enum => ScipSymbolKind::Enum,
        SymbolKind::Variant => ScipSymbolKind::EnumMember,
        SymbolKind::Field => ScipSymbolKind::Field,
        SymbolKind::Trait => ScipSymbolKind::Trait,
        SymbolKind::Impl => ScipSymbolKind::Instance,
        SymbolKind::Function => ScipSymbolKind::Function,
        SymbolKind::Method => ScipSymbolKind::Method,
        SymbolKind::AssociatedFunction => ScipSymbolKind::StaticMethod,
        SymbolKind::Constant => ScipSymbolKind::Constant,
        SymbolKind::Static => ScipSymbolKind::StaticVariable,
        SymbolKind::TypeAlias => ScipSymbolKind::TypeAlias,
        SymbolKind::AssociatedType => ScipSymbolKind::AssociatedType,
        SymbolKind::Macro => ScipSymbolKind::Macro,
        SymbolKind::TypeParameter => ScipSymbolKind::TypeParameter,
        SymbolKind::Variable => ScipSymbolKind::Variable,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A small repository that is removed at the end.
    struct Repository(PathBuf);

    impl Repository {
        fn new(name: &str) -> Self {
            let name = format!("frigg-own-rust-{name}-{}", std::process::id());
            let root = std::env::temp_dir().join(name);
            let _ = fs::remove_dir_all(&root);
            let repository = Self(root);
            repository.write("Cargo.toml", "[package]\nname = \"demo\"\n");
            repository.write(
                "src/lib.rs",
                "mod a;\nmod b;\nfn main() { a::one().two(); }\n",
            );
            repository.write("src/a.rs", "pub fn one() -> crate::b::Two { todo!() }\n");
            repository.write(
                "src/b.rs",
                "pub struct Two;\nimpl Two { pub fn two(&self) {} }\n",
            );
            repository
        }

        fn write(&self, path: &str, text: &str) {
            let path = self.0.join(path);
            fs::create_dir_all(path.parent().expect("the path has a parent")).expect("a directory");
            fs::write(path, text).expect("the file should be writable");
        }

        fn file(&self, name: &str) -> PathBuf {
            self.0.join(DIRECTORY).join(name)
        }

        fn run(&self) -> String {
            FriggMcpServer::write_own_rust_index(&self.0, 2).expect("the index is written")
        }

        fn index(&self) -> Vec<u8> {
            fs::read(self.file(INDEX)).expect("an index")
        }

        fn is_current(&self) -> bool {
            FriggMcpServer::own_rust_index_is_current(&self.0)
        }

        /// The index that a run without an earlier one writes.
        fn fresh_index(&self) -> Vec<u8> {
            fs::remove_dir_all(self.0.join(DIRECTORY)).expect("the directory exists");
            self.run();
            self.index()
        }
    }

    impl Drop for Repository {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn an_index_continues_from_the_last_one_and_is_the_same_as_a_new_one() {
        let repository = Repository::new("continue");
        // Line breaks in paths must not confuse the list of sources.
        #[cfg(unix)]
        repository.write("src/a\nb.rs", "fn loose() {}\n");
        let files = if cfg!(unix) { 4 } else { 3 };
        let all = format!("files={files} read={files} resolved={files}");

        assert!(!repository.is_current());
        assert_eq!(repository.run(), all);
        assert!(repository.is_current());
        assert_eq!(repository.run(), "already up to date");

        // A longer body in one file, which no other file can notice.
        repository.write(
            "src/a.rs",
            "pub fn one() -> crate::b::Two {\n    let two = 2;\n    todo!()\n}\n",
        );
        assert!(!repository.is_current());
        assert_eq!(repository.run(), format!("files={files} read=1 resolved=1"));
        assert!(repository.index() == repository.fresh_index());

        // An index without its other files is not used.
        fs::remove_file(repository.file(STATE)).expect("the state exists");
        assert!(!repository.is_current());
        assert_eq!(repository.run(), all);

        // A file that is too large is not read.
        let large = "// a comment\n".repeat(200_000);
        repository.write("src/a.rs", &large);
        let left = files - 1;
        assert_eq!(repository.run(), format!("files={left} read=0 resolved=1"));
    }

    #[test]
    fn a_damaged_index_is_noticed_and_written_again() {
        let repository = Repository::new("damaged");
        repository.run();
        let intact = [INDEX, STATE, SOURCES].map(|name| {
            let bytes = fs::read(repository.file(name)).expect("the file exists");
            (name, bytes)
        });
        for (name, bytes) in &intact {
            // The last document is the one that a later run copies.
            for at in [bytes.len() / 2, bytes.len() - 40] {
                let mut damaged = bytes.clone();
                damaged[at] ^= 1;
                for (name, bytes) in &intact {
                    fs::write(repository.file(name), bytes).expect("the file is writable");
                }
                fs::write(repository.file(name), damaged).expect("the file is writable");

                if *name == INDEX {
                    let mut index = fs::File::open(repository.file(INDEX)).expect("an index");
                    assert!(!FriggMcpServer::own_rust_index_is_intact(
                        &repository.0,
                        &mut index
                    ));
                }
                repository.write("src/a.rs", &format!("pub fn one{at}() {{}}\n"));
                repository.run();
                assert!(repository.index() == repository.fresh_index(), "{name}");
            }
        }

        let index = repository.index();
        fs::write(repository.file(INDEX), &index[..index.len() / 2]).expect("it is writable");
        assert!(!FriggMcpServer::own_rust_index_is_complete(&repository.0));
        repository.run();
        assert!(repository.index() == index);

        let mut damaged = index.clone();
        damaged[index.len() / 2] ^= 1;
        fs::write(repository.file(INDEX), damaged).expect("it is writable");
        FriggMcpServer::discard_damaged_own_rust_index(&repository.0).expect("it is discarded");
        assert!(!repository.is_current());
        repository.run();
        assert!(repository.index() == index);
    }

    #[cfg(unix)]
    #[test]
    fn only_regular_files_make_an_index() {
        use std::os::unix::fs::symlink;

        let repository = Repository::new("regular");
        let all = repository.run();
        let index = repository.index();
        for name in [INDEX, STATE, SOURCES] {
            // What the link leads to is right, so only the link itself can be the reason.
            let (path, copy) = (repository.file(name), repository.file("copy"));
            fs::rename(&path, &copy).expect("the file exists");
            symlink(&copy, &path).expect("a link");
            assert!(
                !FriggMcpServer::own_rust_index_is_complete(&repository.0),
                "{name}"
            );
            assert_eq!(repository.run(), all, "{name}");
            assert!(is_regular_file(&path), "{name}");
            assert!(repository.index() == index, "{name}");
        }

        repository.write(".frigg/scip/other", "");
        let other = repository.0.join(".frigg/scip/rust.scip");
        symlink("other", &other).expect("a link");
        assert!(!FriggMcpServer::has_other_rust_index(&repository.0));
        fs::remove_file(&other).expect("the link exists");
        fs::write(&other, "").expect("the file is writable");
        assert!(FriggMcpServer::has_other_rust_index(&repository.0));
    }

    #[cfg(unix)]
    #[test]
    fn links_in_a_repository_lead_to_no_writes_outside_of_it() {
        use std::os::unix::fs::symlink;

        let outside = Repository::new("outside");
        let victim = outside.0.join("victim");
        fs::write(&victim, "precious").expect("the file is writable");
        let missing = outside.0.join("missing");

        for target in [&victim, &missing] {
            let repository = Repository::new("links");
            fs::create_dir_all(repository.0.join(DIRECTORY)).expect("a directory");
            for name in ["lock", INDEX, STATE, SOURCES] {
                symlink(target, unfinished(&repository.0, name)).expect("a link");
            }
            for name in [INDEX, STATE, SOURCES] {
                symlink(target, repository.file(name)).expect("a link");
            }
            repository.run();
            assert!(repository.is_current());
        }
        for name in [".frigg", DIRECTORY] {
            let repository = Repository::new("linked-directory");
            if name == DIRECTORY {
                fs::create_dir(repository.0.join(".frigg")).expect("a directory");
            }
            let target = outside.0.join("target");
            fs::create_dir_all(&target).expect("a directory");
            symlink(&target, repository.0.join(name)).expect("a link");
            assert!(FriggMcpServer::write_own_rust_index(&repository.0, 2).is_err());
            let mut entries = fs::read_dir(&target).expect("a directory");
            assert!(entries.next().is_none());
        }
        let text = fs::read_to_string(&victim).expect("the file exists");
        assert_eq!(text, "precious");
        assert!(!missing.exists());
    }
}
