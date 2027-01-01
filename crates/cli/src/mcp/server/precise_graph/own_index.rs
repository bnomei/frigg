//! Incremental SCIP storage, freshness checks, and rebuilds for built-in [`RESOLVERS`].
//!
//! The `frigg-scip-codec` [`Resolver`] supplies encoded documents and incremental state.
//! This module commits them under `.frigg/<resolver>/`, outside `.frigg/scip` because
//! artifacts there also influence ranking.
//!
//! Treat repository paths as untrusted. Writes must not follow links outside the repository,
//! and reads require regular files because devices and pipes can block indefinitely.

use std::cell::OnceCell;
use std::collections::HashMap;
use std::io::{self, BufWriter, Read, Seek, SeekFrom, Write};
use std::ops::Range;
use std::panic::{AssertUnwindSafe, catch_unwind};

use frigg_scip::{Role, Summary};

use super::symbol_index::lock;
use super::*;
use crate::graph::scip::{ScipMetadata, ScipWriter};
use crate::graph::scip_index_covers;
use crate::languages::{RESOLVERS, Resolver, resolver_for};
use crate::manifest_validation::{
    LiveFiles, change_time, forget_file_checks, last_change, live_files,
};
use crate::settings::DEFAULT_MAX_FILE_BYTES;

/// Tool identifier for built-in generators.
pub(super) const OWN_TOOL: &str = "frigg";
const INDEX: &str = "index.scip";
/// Resolver state for the next incremental run.
const STATE: &str = "index.state";
/// Source signature and ordered list of index parts.
const SOURCES: &str = "index.sources";
/// Resolver panic message keyed by program version and source signature.
const PANIC: &str = "index.panic";
/// All processes must use the same limit regardless of CLI settings. Resolvers still see
/// oversized files as unreadable because they may contain missing declarations.
const MAX_SOURCE_BYTES: u64 = DEFAULT_MAX_FILE_BYTES as u64;
/// Per-resolver memory budget shared by generation and the previously loaded index.
const MAX_MEMORY: u64 = 1536 * 1024 * 1024;
/// Per-repository overrides for small memory-limit fixtures.
#[cfg(test)]
pub(in crate::mcp::server) static LOWER_LIMITS: Mutex<BTreeMap<PathBuf, u64>> =
    Mutex::new(BTreeMap::new());
/// Maximum wait for the filesystem clock to advance past the last source change.
const LONGEST_STEP: Duration = Duration::from_millis(20);

/// Per-repository checks keyed by resolver name.
pub(in crate::mcp::server) type OwnIndexChecks = BTreeMap<&'static str, OwnIndexCheck>;

/// Cache eligibility and freshness separately to avoid rescanning unchanged repositories.
#[derive(Default)]
pub(in crate::mcp::server) struct OwnIndexCheck {
    /// The config disables this generator or an external index covers its language.
    is_unwanted: Answered<ScipFileSet>,
    /// Keyed by corpus signature, index and hidden manifest metadata, and eligibility inputs.
    state: Answered<(String, Vec<FileMetadataDigest>, ScipFileSet), IndexState>,
    is_being_written: bool,
    /// The last estimate exceeded the memory budget.
    is_left_out: bool,
    /// Last corpus signature for which a request detected a stale index.
    outdated_since: Option<String>,
    /// The watcher already handled this edit, so a request must not retry a failed run.
    is_reported: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum IndexState {
    Current,
    Outdated,
    TooLarge,
}

type Answered<Q, A = bool> = Option<(Q, A)>;

fn remembered<Q: PartialEq, A: Copy>(
    last: &mut Answered<Q, A>,
    question: Q,
    find_out: impl FnOnce() -> A,
) -> A {
    match last {
        Some((asked, answer)) if *asked == question => *answer,
        _ => {
            let answer = find_out();
            *last = Some((question, answer));
            answer
        }
    }
}

/// One lazy file listing shared by all resolvers.
pub(in crate::mcp::server) struct RepositoryFiles<'a> {
    root: &'a Path,
    listed: OnceCell<Option<Arc<LiveFiles>>>,
    settings: OnceCell<Vec<FileMetadataDigest>>,
}

impl<'a> RepositoryFiles<'a> {
    pub(in crate::mcp::server) fn new(root: &'a Path) -> Self {
        Self {
            root,
            listed: OnceCell::new(),
            settings: OnceCell::new(),
        }
    }

    fn listed(&self) -> Option<&LiveFiles> {
        self.listed
            .get_or_init(|| live_files(self.root).ok())
            .as_deref()
    }

    fn all(&self) -> impl Iterator<Item = &FileMetadataDigest> {
        let listed = self
            .listed()
            .map_or(&[][..], |files| files.entries.as_slice());
        // Ignore rules can explicitly include hidden manifests in the regular listing.
        let settings = self.settings().iter();
        let settings = settings.filter(|file| listed.iter().all(|other| other.path != file.path));
        listed.iter().chain(settings)
    }

    /// Root-level resolver manifests such as `.luarc.json` are normally hidden from the listing.
    fn settings(&self) -> &[FileMetadataDigest] {
        self.settings.get_or_init(|| {
            let is_read = |path: &PathBuf| {
                let name = path.file_name().and_then(|name| name.to_str());
                name.is_some_and(|name| {
                    let mut resolvers = RESOLVERS.iter();
                    name.starts_with('.')
                        && resolvers.any(|(_, own)| own.role_of(name) == Some(Role::Manifest))
                })
            };
            let entries = fs::read_dir(self.root).into_iter().flatten().flatten();
            let paths = entries.map(|entry| entry.path()).filter(is_read);
            paths.filter_map(digest_of_regular_file).collect()
        })
    }
}

fn digest_of_regular_file(path: PathBuf) -> Option<FileMetadataDigest> {
    let found = fs::symlink_metadata(&path).ok()?;
    let modified = found.modified().ok();
    found.is_file().then(|| FileMetadataDigest {
        path,
        size_bytes: found.len(),
        mtime_ns: modified.and_then(FriggMcpServer::system_time_to_unix_nanos),
    })
}

struct Sources {
    files: Vec<frigg_scip::File>,
    /// Virtual manifest to repository-relative target. Never read source through a link.
    links: BTreeMap<String, String>,
    /// Digest of paths, sizes, and change times in path order.
    signature: String,
    latest_change: Option<(i64, i64)>,
}

/// A repository's built-in index for one resolver.
#[derive(Clone, Copy)]
pub(super) struct OwnIndex<'a> {
    root: &'a Path,
    resolver: &'static dyn Resolver,
}

/// Hash-checked SCIP header or source document. A zero-length document records a deletion.
struct Part {
    /// The empty path identifies the header.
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

    /// JSON escaping keeps paths with newlines on one line.
    fn line(&self) -> String {
        let path = serde_json::Value::from(self.path.as_str());
        format!("{} {} {path}\n", self.length, self.hash)
    }

    /// Verify the part at the reader's current offset before returning its bytes.
    fn read(&self, index: &mut impl Read) -> io::Result<Vec<u8>> {
        let mut bytes = Vec::new();
        index.take(self.length).read_to_end(&mut bytes)?;
        if Self::new(&self.path, &bytes).hash != self.hash {
            return Err(io::Error::other("the index is damaged"));
        }
        Ok(bytes)
    }
}

/// Append changed documents until obsolete bytes occupy a third of the index, then compact it.
pub(super) struct OpenIndex {
    file: fs::File,
    /// All part records, including superseded documents and deletions.
    list: String,
    /// Header and latest live document per path, with their physical offsets.
    parts: HashMap<String, (u64, Part)>,
    /// End of the last committed part. Any trailing bytes belong to an interrupted run.
    end: u64,
}

impl OpenIndex {
    /// An empty path reads the SCIP header.
    pub(super) fn document(&mut self, path: &str) -> io::Result<Vec<u8>> {
        let found = self.parts.get(path);
        let (offset, part) = found.ok_or_else(|| io::Error::other("a document is missing"))?;
        self.file.seek(SeekFrom::Start(*offset))?;
        part.read(&mut self.file)
    }

    pub(super) fn hashes(&self) -> HashMap<String, String> {
        let parts = self.parts.iter();
        let hashes = parts.map(|(path, (_, part))| (path.clone(), part.hash.clone()));
        hashes.collect()
    }

    pub(super) fn bytes_of<'p>(&self, paths: impl IntoIterator<Item = &'p String>) -> u64 {
        let parts = paths.into_iter().filter_map(|path| self.parts.get(path));
        parts.map(|(_, part)| part.length).sum()
    }

    pub(super) fn bytes(&self) -> u64 {
        self.bytes_of(self.parts.keys())
    }

    fn in_order(&self) -> Vec<&(u64, Part)> {
        let mut parts = self.parts.values().collect::<Vec<_>>();
        parts.sort_by_key(|(offset, _)| *offset);
        parts
    }

    /// Only live parts must pass hash verification.
    fn is_intact(&self) -> bool {
        self.in_order().into_iter().all(|(offset, part)| {
            let mut file = &self.file;
            file.seek(SeekFrom::Start(*offset)).is_ok() && part.read(&mut file).is_ok()
        })
    }

    fn can_grow(&self) -> bool {
        let current = self.bytes();
        self.end - current < current / 2
    }

    /// Expose only live parts as a contiguous SCIP payload without rewriting the file.
    pub(super) fn into_payload(self) -> FileParts {
        let mut ranges = Vec::<Range<u64>>::new();
        for (offset, part) in self.in_order() {
            match ranges.last_mut() {
                Some(last) if last.end == *offset => last.end += part.length,
                _ => ranges.push(*offset..offset + part.length),
            }
        }
        FileParts::new(ranges, self.file)
    }
}

/// Seekable view of concatenated file ranges.
pub(super) struct FileParts {
    file: fs::File,
    /// Physical start offset and cumulative end offset in the logical payload.
    ranges: Vec<(u64, u64)>,
    at: u64,
}

impl FileParts {
    pub(super) fn new(ranges: impl IntoIterator<Item = Range<u64>>, file: fs::File) -> Self {
        let mut length = 0;
        let ranges = ranges.into_iter().map(|range| {
            length += range.end - range.start;
            (range.start, length)
        });
        let ranges = ranges.collect();
        Self {
            file,
            ranges,
            at: 0,
        }
    }

    pub(super) fn len(&self) -> u64 {
        self.ranges.last().map_or(0, |(_, end)| *end)
    }
}

impl Read for FileParts {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        let index = self.ranges.partition_point(|(_, end)| *end <= self.at);
        let Some((start, end)) = self.ranges.get(index) else {
            return Ok(0);
        };
        let begin = index.checked_sub(1).map_or(0, |last| self.ranges[last].1);
        self.file.seek(SeekFrom::Start(start + self.at - begin))?;
        let left = usize::try_from(end - self.at).unwrap_or(usize::MAX);
        let length = bytes.len().min(left);
        let read = self.file.read(&mut bytes[..length])?;
        self.at += read as u64;
        Ok(read)
    }
}

impl Seek for FileParts {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let at = match to {
            SeekFrom::Start(at) => Some(at),
            SeekFrom::End(distance) => self.len().checked_add_signed(distance),
            SeekFrom::Current(distance) => self.at.checked_add_signed(distance),
        };
        self.at = at.ok_or(io::ErrorKind::InvalidInput)?;
        Ok(self.at)
    }
}

fn is_regular_file(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|found| found.is_file())
}

fn remove_if_there(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        removed => removed,
    }
}

impl<'a> OwnIndex<'a> {
    /// Built-in fallback for a generator's language, if supported.
    pub(super) fn of(root: &'a Path, spec: &PreciseGeneratorSpec) -> Option<Self> {
        let resolver = resolver_for(spec.language)?;
        Some(Self { root, resolver })
    }

    fn all(root: &'a Path) -> impl Iterator<Item = Self> {
        let resolvers = RESOLVERS.iter();
        resolvers.map(move |(_, resolver)| Self {
            root,
            resolver: *resolver,
        })
    }

    pub(super) fn at(root: &'a Path, path: &Path) -> Option<Self> {
        Self::all(root).find(|own| own.path() == path)
    }

    fn directory(&self) -> PathBuf {
        self.root.join(".frigg").join(self.resolver.name())
    }

    pub(super) fn path(&self) -> PathBuf {
        self.directory().join(INDEX)
    }

    /// Records which missing indexes the watcher may restore. The registry keeps these names
    /// independently of graph eviction while the repository remains adopted.
    pub(super) fn set_active(&self, server: &FriggMcpServer, repository_id: &str, active: bool) {
        let mut registry = server
            .runtime_state
            .workspace_registry
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(resolvers) = registry.active_resolvers_mut(repository_id) {
            if active {
                resolvers.insert(self.resolver.name());
            } else {
                resolvers.remove(self.resolver.name());
            }
        }
    }

    fn was_active(&self, server: &FriggMcpServer, repository_id: &str) -> bool {
        server
            .runtime_state
            .workspace_registry
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .resolver_was_active(repository_id, self.resolver.name())
    }

    pub(super) fn needs_restore(&self, server: &FriggMcpServer, repository_id: &str) -> bool {
        !is_regular_file(&self.directory().join(SOURCES)) && self.was_active(server, repository_id)
    }

    fn unfinished(&self, name: &str) -> PathBuf {
        let name = format!("{}-{name}.unfinished", self.resolver.name());
        self.root.join(".frigg").join(name)
    }

    fn make_directory(&self) -> FriggResult<()> {
        for directory in [self.root.join(".frigg"), self.directory()] {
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
        Ok(())
    }

    /// Replace leftover paths without following symlinks.
    fn create_unfinished(&self, name: &str) -> io::Result<fs::File> {
        let path = self.unfinished(name);
        let _ = fs::remove_file(&path);
        fs::File::create_new(path)
    }

    /// Open the per-resolver lock file shared by CLI and server writers. Callers hold
    /// the file lock during updates where the filesystem supports locking.
    fn open_lock(&self) -> io::Result<fs::File> {
        let path = self.unfinished("lock");
        if fs::symlink_metadata(&path).is_ok_and(|found| !found.is_file()) {
            fs::remove_file(&path)?;
        }
        let mut options = fs::OpenOptions::new();
        options.write(true).create(true).truncate(false).open(path)
    }

    /// Require all three files. Callers use the first digest as the SCIP artifact.
    fn digests(&self) -> Option<Vec<FileMetadataDigest>> {
        let names = [INDEX, STATE, SOURCES].into_iter();
        let paths = names.map(|name| self.directory().join(name));
        paths.map(digest_of_regular_file).collect()
    }

    /// Require all index files and verify the trailing hash before returning the [`SOURCES`] body.
    fn read_sources(&self) -> Option<String> {
        let directory = self.directory();
        let mut files = [INDEX, STATE, SOURCES].into_iter();
        if !files.all(|name| is_regular_file(&directory.join(name))) {
            return None;
        }
        let mut text = workspace_file::read_to_string(self.root, &directory.join(SOURCES)).ok()?;
        let end = text.trim_end_matches('\n').rfind('\n')? + 1;
        let hash = blake3::hash(&text.as_bytes()[..end]).to_hex();
        let is_intact = text[end..].trim_end() == hash.as_str();
        text.truncate(end);
        is_intact.then_some(text)
    }

    /// Reconstruct live offsets without checking source freshness or reading document bytes.
    pub(super) fn open(&self) -> Option<OpenIndex> {
        let sources = self.read_sources()?;
        let (_, list) = sources.split_once('\n')?;
        let mut parts = HashMap::new();
        let mut end = 0u64;
        for line in list.lines() {
            let part = Part::parse(line)?;
            let offset = end;
            end = end.checked_add(part.length)?;
            match part.length {
                0 => parts.remove(&part.path),
                _ => parts.insert(part.path.clone(), (offset, part)),
            };
        }
        Some(OpenIndex {
            file: workspace_file::open(self.root, &self.path()).ok()?,
            list: list.to_owned(),
            parts,
            end,
        })
    }

    /// Verify live parts and invalidate a damaged index so the next request can rebuild it.
    pub(super) fn open_intact(&self) -> io::Result<OpenIndex> {
        let open = || self.open().filter(OpenIndex::is_intact);
        if let Some(index) = open() {
            return Ok(index);
        }
        let lock = self.open_lock()?;
        let _ = lock.lock();
        // Recheck under the writer lock to avoid invalidating another process's replacement.
        if open().is_none() {
            fs::remove_file(self.directory().join(SOURCES))?;
        }
        Err(io::Error::other("the index is damaged"))
    }

    fn program(&self) -> String {
        format!(
            "{} {:x}",
            env!("CARGO_PKG_VERSION"),
            self.resolver.version()
        )
    }

    /// Bind the source signature to the program and resolver versions and both file sizes.
    fn stamp(&self, signature: &str) -> io::Result<String> {
        let directory = self.directory();
        let length = |name: &str| fs::metadata(directory.join(name)).map(|found| found.len());
        Ok(format!(
            "{} {} {} {signature}",
            self.program(),
            length(INDEX)?,
            length(STATE)?,
        ))
    }

    fn complete_signature(&self) -> Option<String> {
        let sources = self.read_sources()?;
        let written = sources.lines().next()?;
        let (_, signature) = written.rsplit_once(' ')?;
        (self.stamp(signature).ok()? == written).then(|| signature.to_owned())
    }

    /// A complete index can still be stale or contain damaged documents.
    pub(super) fn is_complete(&self) -> bool {
        self.complete_signature().is_some()
    }

    pub(super) fn is_current(&self, files: &RepositoryFiles<'_>) -> bool {
        self.complete_signature()
            .is_some_and(|written| self.sources(files).signature == written)
    }

    /// Manifests and oversized files alone do not justify an index.
    pub(super) fn has_sources(&self, files: &RepositoryFiles<'_>) -> bool {
        let mut covered = self.covered(files);
        covered.any(|(path, file)| {
            file.size_bytes <= MAX_SOURCE_BYTES
                && self.resolver.role_of(&path) == Some(Role::Source)
        })
    }

    pub(super) fn is_too_large(&self, files: &RepositoryFiles<'_>) -> bool {
        self.peak_memory(files) > self.max_memory()
    }

    /// Estimate peak memory from listed sizes without reading source contents.
    fn peak_memory(&self, files: &RepositoryFiles<'_>) -> u64 {
        let covered = std::iter::once_with(|| self.covered(files)).flatten();
        let mut sizes = covered.map(|(_, file)| match file.size_bytes {
            read @ ..=MAX_SOURCE_BYTES => read,
            _ => 0,
        });
        self.resolver.peak_memory(&mut sizes)
    }

    fn max_memory(&self) -> u64 {
        #[cfg(test)]
        if let Some(lower) = lock(&LOWER_LIMITS).get(self.root) {
            return *lower;
        }
        MAX_MEMORY
    }

    pub(super) fn why_left_out(&self) -> String {
        let languages = match self.resolver.name() {
            "jvm" => "Java and Kotlin",
            name => name,
        };
        format!(
            "Frigg makes no precise index of {languages} here, because this repository is too large \
             for it, so navigation there stays heuristic unless `.frigg/scip/` has a SCIP file of \
             another tool."
        )
    }

    /// Explicit exclusions and external SCIP coverage take precedence over built-in indexes.
    pub(super) fn is_unwanted(&self) -> bool {
        let config = FriggMcpServer::load_workspace_precise_config(self.root);
        let mut specs = FriggMcpServer::precise_generator_specs().into_iter();
        let own = specs.find(|spec| self.is_for(spec));
        own.is_some_and(|spec| {
            FriggMcpServer::workspace_precise_generator_disabled(&config, spec.generator_id)
        }) || self.has_rival(&config)
    }

    fn is_for(&self, spec: &PreciseGeneratorSpec) -> bool {
        resolver_for(spec.language).is_some_and(|own| own.name() == self.resolver.name())
    }

    pub(super) fn has_rival(&self, config: &WorkspacePreciseConfig) -> bool {
        let Ok(entries) = fs::read_dir(self.root.join(".frigg/scip")) else {
            return false;
        };
        let excluded = FriggMcpServer::compile_workspace_precise_exclude_matcher(
            self.root,
            &config.ingest_excludes,
        );
        let canonical_root = self.root.canonicalize();
        let canonical_root = canonical_root.unwrap_or_else(|_| self.root.to_path_buf());
        let generators = FriggMcpServer::precise_generator_specs();
        entries.flatten().map(|entry| entry.path()).any(|path| {
            let Some(format) = ScipArtifactFormat::from_path(&path) else {
                return false;
            };
            if !is_regular_file(&path)
                || FriggMcpServer::workspace_precise_excludes_path(
                    self.root,
                    &path,
                    excluded.as_ref(),
                    false,
                )
                || !FriggMcpServer::scip_artifact_path_within_root(&canonical_root, &path)
            {
                return false;
            }
            // Known output names identify the generator. Inspect other artifacts for source paths.
            let name = path.file_name().unwrap_or_default();
            let mut generators = generators.iter();
            match generators.find(|generator| name == generator.output_artifact_name) {
                Some(generator) => self.is_for(generator),
                // An unreadable custom artifact must not suppress the built-in fallback.
                None => workspace_file::open(self.root, &path).is_ok_and(|payload| {
                    let is_meant = |path: &str| self.resolver.role_of(path) == Some(Role::Source);
                    scip_index_covers(format.encoding(), payload, is_meant).unwrap_or(false)
                }),
            }
        })
    }

    /// Sources and manifests after generation exclusions, with repository-relative paths.
    fn covered<'f>(
        &self,
        files: &'f RepositoryFiles<'_>,
    ) -> impl Iterator<Item = (String, &'f FileMetadataDigest)> {
        let own = *self;
        let config = FriggMcpServer::load_workspace_precise_config(self.root);
        let excluded = FriggMcpServer::compile_workspace_precise_exclude_matcher(
            self.root,
            &config.generation_excludes,
        );
        files.all().filter_map(move |file| {
            let relative = file.path.strip_prefix(own.root).ok()?;
            let path = relative.to_string_lossy().replace('\\', "/");
            let is_covered = own.resolver.role_of(&path).is_some()
                && !FriggMcpServer::workspace_precise_excludes_path(
                    own.root,
                    &file.path,
                    excluded.as_ref(),
                    false,
                );
            is_covered.then_some((path, file))
        })
    }

    /// A Rattle module may be a file link while its children are ordinary files beside
    /// the link. Only expose links to already listed, non-excluded Rattle sources.
    fn source_links(&self, files: &RepositoryFiles<'_>) -> BTreeMap<String, String> {
        if self.resolver.name() != "rattle" {
            return BTreeMap::new();
        }
        let Some(listed) = files.listed().filter(|files| !files.symlinks.is_empty()) else {
            return BTreeMap::new();
        };
        let Ok(root) = self.root.canonicalize() else {
            return BTreeMap::new();
        };
        let config = FriggMcpServer::load_workspace_precise_config(self.root);
        let excluded = FriggMcpServer::compile_workspace_precise_exclude_matcher(
            self.root,
            &config.generation_excludes,
        );
        let source = |path: &Path| {
            let relative = path.strip_prefix(self.root).ok()?.to_str()?;
            if cfg!(unix) && relative.contains('\\') {
                return None;
            }
            let name = relative.replace('\\', "/");
            if self.resolver.role_of(&name) != Some(Role::Source)
                || FriggMcpServer::workspace_precise_excludes_path(
                    self.root,
                    path,
                    excluded.as_ref(),
                    false,
                )
            {
                return None;
            }
            Some(name)
        };
        listed
            .symlinks
            .iter()
            .filter_map(|link| {
                let alias = source(link)?;
                let target = link.canonicalize().ok()?;
                let target = self.root.join(target.strip_prefix(&root).ok()?);
                listed
                    .entries
                    .binary_search_by(|file| file.path.cmp(&target))
                    .ok()?;
                Some((frigg_scip_rattle::source_link(&alias), source(&target)?))
            })
            .collect()
    }

    /// Use change time to detect edits and permission changes that preserve modification time.
    fn sources(&self, files: &RepositoryFiles<'_>) -> Sources {
        let mut sources = Vec::new();
        let mut latest = None;
        let signature_of = |state: &str| {
            let hash = blake3::hash(state.as_bytes());
            let (first, _) = hash
                .as_bytes()
                .split_first_chunk()
                .expect("a hash is longer");
            u64::from_le_bytes(*first)
        };
        for (path, file) in self.covered(files) {
            // A shared file listing may predate the latest edit.
            let found = file.path.metadata().ok();
            let bytes = found.as_ref().map_or(file.size_bytes, fs::Metadata::len);
            let changed = found.as_ref().and_then(change_time);
            latest = latest.max(changed);
            let state = format!("{bytes} {changed:?}");
            sources.push(frigg_scip::File {
                path,
                bytes,
                signature: signature_of(&state),
            });
        }
        let links = self.source_links(files);
        sources.extend(links.iter().map(|(link, target)| frigg_scip::File {
            path: link.clone(),
            bytes: target.len() as u64,
            signature: signature_of(target),
        }));
        sources.sort_by(|one, other| one.path.cmp(&other.path));
        let mut signature = DeterministicSignatureHasher::new();
        for file in &sources {
            signature.write_str(&file.path);
            signature.write_u64(file.signature);
        }
        Sources {
            files: sources,
            links,
            signature: signature.finish_hex(),
            latest_change: latest,
        }
    }

    /// Wait for the filesystem clock to advance before reading sources. Same-size edits
    /// within one tick can still go undetected if the tick exceeds [`LONGEST_STEP`].
    fn wait_for_later_times(
        &self,
        lock: &fs::File,
        latest_change: Option<(i64, i64)>,
    ) -> io::Result<()> {
        let start = Instant::now();
        loop {
            // Sample the filesystem's timestamp resolution through the lock file.
            lock.set_modified(SystemTime::now())?;
            let now = last_change(&self.unfinished("lock"));
            if now > latest_change || start.elapsed() > LONGEST_STEP {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// Remove an over-budget index so edits do not trigger repeated full scans.
    pub(super) fn remove(&self) -> io::Result<()> {
        let directory = self.directory();
        let mut directories = [self.root.join(".frigg"), directory.clone()].into_iter();
        let is_directory = |path| fs::symlink_metadata(path).is_ok_and(|found| found.is_dir());
        if !directories.all(is_directory) {
            return Ok(());
        }
        let lock = self.open_lock()?;
        let _ = lock.lock();
        for name in [SOURCES, STATE, INDEX, PANIC] {
            remove_if_there(&directory.join(name))?;
        }
        Ok(())
    }

    pub(super) fn run(
        &self,
        generated_at_ms: u64,
        threads: usize,
    ) -> WorkspacePreciseGenerationSummary {
        match self.write(threads) {
            Ok(detail) => FriggMcpServer::precise_generation_succeeded_summary(
                generated_at_ms,
                &[self.path()],
                detail,
            ),
            Err(error) => {
                FriggMcpServer::precise_failed_summary(generated_at_ms, None, error.to_string())
            }
        }
    }

    /// Retry failed incremental updates from scratch. Record a full rebuild panic on disk
    /// so other processes skip the same failing inputs until the program or sources change.
    fn write(&self, threads: usize) -> FriggResult<String> {
        self.make_directory()?;
        let lock = self.open_lock()?;
        if lock.try_lock().is_err() {
            let _ = lock.lock();
            // The previous writer may have indexed edits newer than our file listing.
            forget_file_checks(self.root);
        }
        // Stamp the pre-run snapshot so edits during generation remain detectable.
        let sources = self.sources(&RepositoryFiles::new(self.root));
        if self.complete_signature().as_ref() == Some(&sources.signature) {
            return Ok("already up to date".to_owned());
        }
        let panicked = self.directory().join(PANIC);
        let made_from = format!("{} {}\n", self.program(), sources.signature);
        if is_regular_file(&panicked)
            && let Ok(last) = fs::read_to_string(&panicked)
            && let Some(message) = last.strip_prefix(&made_from)
        {
            return Err(FriggError::Internal(message.to_owned()));
        }
        self.wait_for_later_times(&lock, sources.latest_change)?;
        let run = |earlier| {
            catch_unwind(AssertUnwindSafe(|| {
                self.continue_from(threads, &sources, earlier)
            }))
        };
        let earlier = self.is_complete().then(|| self.open()).flatten();
        let continued = earlier.map(|earlier| {
            let end = earlier.end;
            let continued = run(Some(earlier));
            if !matches!(continued, Ok(Ok(_))) {
                // Roll back partial appends to the last committed offset.
                let index = fs::OpenOptions::new().write(true).open(self.path());
                let _ = index.and_then(|index| index.set_len(end));
            }
            continued
        });
        let written = match continued {
            Some(Ok(Ok(detail))) => Ok(detail),
            _ => run(None).unwrap_or_else(|panic| {
                let text = panic.downcast_ref::<String>().map(String::as_str);
                let text = text.or_else(|| panic.downcast_ref().copied());
                let name = self.resolver.name();
                let message = format!("the {name} resolver panicked: {}", text.unwrap_or("?"));
                let written = self.create_unfinished(PANIC).and_then(|mut file| {
                    file.write_all((made_from + &message).as_bytes())?;
                    fs::rename(self.unfinished(PANIC), &panicked)
                });
                if let Err(error) = written {
                    warn!(%error, "failed to note that a resolver panicked");
                }
                Err(FriggError::Internal(message))
            }),
        };
        match written {
            Ok(_) => _ = fs::remove_file(&panicked),
            Err(_) => {
                for name in [INDEX, STATE, SOURCES, PANIC] {
                    let _ = fs::remove_file(self.unfinished(name));
                }
            }
        }
        written
    }

    fn continue_from(
        &self,
        threads: usize,
        sources: &Sources,
        mut earlier: Option<OpenIndex>,
    ) -> FriggResult<String> {
        let directory = self.directory();
        let state =
            (earlier.as_ref()).map(|_| workspace_file::read(self.root, &directory.join(STATE)));
        let state = state.transpose()?;

        let grown = earlier.as_ref().filter(|earlier| earlier.can_grow());
        let is_grown = grown.is_some();
        let (mut list, index) = match grown {
            Some(earlier) => {
                let index = fs::OpenOptions::new().append(true).open(self.path())?;
                (earlier.list.clone(), index)
            }
            None => {
                let mut index = self.create_unfinished(INDEX)?;
                let metadata = ScipMetadata {
                    tool_name: OWN_TOOL,
                    tool_version: env!("CARGO_PKG_VERSION"),
                    project_root: &format!("file://{}", self.root.display()),
                };
                let mut start = Vec::new();
                ScipWriter::new(&mut start, &metadata)?.finish()?;
                index.write_all(&start)?;
                (Part::new("", &start).line(), index)
            }
        };
        let mut index = BufWriter::new(index);
        let mut gone = BTreeSet::new();
        if let Some(earlier) = grown {
            let paths = earlier.parts.keys().filter(|path| !path.is_empty());
            gone.extend(paths.cloned());
        }

        // A callback with no bytes reuses a live document. Only paths omitted from a
        // changed run are deletions; an unchanged run makes no callbacks at all.
        let (state, summary) = self.resolver.update(
            threads,
            &sources.files,
            &|path| {
                if let Some(target) = sources.links.get(path) {
                    return Some(target.clone());
                }
                let path = self.root.join(path);
                let is_too_large = fs::metadata(&path).ok()?.len() > MAX_SOURCE_BYTES;
                (!is_too_large).then(|| read_text(self.root, &path))?
            },
            state.as_deref(),
            &mut |path, document| {
                gone.remove(path);
                let (line, document) = match (document, &mut earlier) {
                    (Some(document), earlier) => {
                        let part = Part::new(path, &document);
                        let last = earlier.as_ref().and_then(|earlier| earlier.parts.get(path));
                        // A dependency edit can trigger resolution without changing this document.
                        if is_grown && last.is_some_and(|(_, last)| last.hash == part.hash) {
                            return Ok(());
                        }
                        (part.line(), document)
                    }
                    (None, Some(_)) if is_grown => return Ok(()),
                    (None, Some(earlier)) => {
                        let document = earlier.document(path)?;
                        (earlier.parts[path].1.line(), document)
                    }
                    (None, None) => return Err(io::Error::other("there is no earlier index")),
                };
                list.push_str(&line);
                index.write_all(&document)
            },
        )?;
        index.flush()?;
        if summary.is_unchanged {
            let earlier = earlier.ok_or_else(|| io::Error::other("there is no earlier index"))?;
            list = earlier.list;
        } else if !gone.is_empty() {
            for path in gone {
                list.push_str(&Part::new(&path, &[]).line());
            }
            // Deletions add no payload bytes, so bump mtime to invalidate cached graphs.
            index.get_ref().set_modified(SystemTime::now())?;
        }
        drop(index);
        self.create_unfinished(STATE)?.write_all(&state)?;

        // Remove SOURCES first and publish it last so readers reject interrupted updates.
        // Removing the destinations also avoids ext4's flush on rename over an existing file.
        let replaced = match summary.is_unchanged || is_grown {
            true => &[STATE][..],
            false => &[STATE, INDEX],
        };
        for name in [SOURCES].iter().chain(replaced) {
            remove_if_there(&directory.join(name))?;
        }
        for name in replaced {
            fs::rename(self.unfinished(name), directory.join(name))?;
        }
        let _ = fs::remove_file(self.unfinished(INDEX));
        let mut sources = format!("{}\n{list}", self.stamp(&sources.signature)?);
        let hash = blake3::hash(sources.as_bytes()).to_hex();
        sources.push_str(&format!("{hash}\n"));
        self.create_unfinished(SOURCES)?
            .write_all(sources.as_bytes())?;
        fs::rename(self.unfinished(SOURCES), directory.join(SOURCES))?;
        let Summary {
            files,
            read,
            resolved,
            unfinished,
            ..
        } = summary;
        let mut detail = format!("files={files} read={read} resolved={resolved}");
        if unfinished > 0 {
            detail.push_str(&format!(" unfinished={unfinished}"));
        }
        Ok(detail)
    }
}

/// Read below `root`, preserving valid UTF-8 and decoding only invalid bytes as Latin-1.
pub(in crate::mcp::server) fn read_text(root: &Path, path: &Path) -> Option<String> {
    let bytes = match String::from_utf8(workspace_file::read(root, path).ok()?) {
        Ok(text) => return Some(text),
        Err(error) => error.into_bytes(),
    };
    let mut text = String::with_capacity(bytes.len() * 2);
    for chunk in bytes.utf8_chunks() {
        text.push_str(chunk.valid());
        text.extend(chunk.invalid().iter().copied().map(char::from));
    }
    Some(text)
}

impl FriggMcpServer {
    /// Return current built-in indexes and pending resolver names separately. Stale indexes
    /// can point to the wrong lines, so requests use fallback navigation during rebuilds.
    pub(super) fn usable_own_indexes(
        &self,
        repository_id: &str,
        root: &Path,
        lookup: ScipLookup<'_>,
        others: &ScipFileSet,
    ) -> (Vec<ScipFileSet>, Vec<&'static str>) {
        let is_question = matches!(lookup, ScipLookup::Question(_));
        let builds = self.symbol_corpus_builds(repository_id);
        let mut checks = lock(&builds.own_indexes);
        let files = RepositoryFiles::new(root);
        let mut usable = Vec::new();
        let mut outdated = Vec::new();
        let mut being_written = Vec::new();
        let mut is_edited = false;
        for own in OwnIndex::all(root) {
            let last = checks.entry(own.resolver.name()).or_default();
            if !is_regular_file(&own.path()) {
                being_written.extend(last.is_being_written.then(|| own.resolver.name()));
                continue;
            }
            if remembered(&mut last.is_unwanted, others.clone(), || own.is_unwanted()) {
                own.set_active(self, repository_id, false);
                continue;
            }
            // Missing companion files indicate an interrupted write or damaged index.
            let Some(mut digests) = own.digests() else {
                last.is_left_out = own.is_too_large(&files);
                if !last.is_left_out {
                    outdated.push(own);
                }
                continue;
            };
            let index = ScipArtifactDigest {
                path: digests[0].path.clone(),
                format: ScipArtifactFormat::Protobuf,
                size_bytes: digests[0].size_bytes,
                mtime_ns: digests[0].mtime_ns,
            };
            digests.extend_from_slice(files.settings());
            // A link-only edit leaves the regular-file corpus unchanged. Reuse the
            // request's walk when available; a watched root can rely on edit events.
            if own.resolver.name() == "rattle"
                && let Some(listed) = crate::manifest_validation::list_of_request(root)
            {
                digests.extend(listed.symlinks.iter().filter_map(|path| {
                    let found = fs::symlink_metadata(path).ok()?;
                    Some(FileMetadataDigest {
                        path: path.clone(),
                        size_bytes: found.len(),
                        mtime_ns: found
                            .modified()
                            .ok()
                            .and_then(Self::system_time_to_unix_nanos),
                    })
                }));
            }
            let check = || {
                if own.is_too_large(&files) {
                    own.set_active(self, repository_id, false);
                    IndexState::TooLarge
                } else if own.is_current(&files) {
                    own.set_active(self, repository_id, true);
                    IndexState::Current
                } else {
                    IndexState::Outdated
                }
            };
            let state = match lookup {
                ScipLookup::Question(signature) | ScipLookup::Ahead(signature) => {
                    let question = (signature.to_owned(), digests, others.clone());
                    remembered(&mut last.state, question, check)
                }
                ScipLookup::Status => check(),
            };
            let is_reported = is_question && std::mem::take(&mut last.is_reported);
            last.is_left_out = state == IndexState::TooLarge;
            match state {
                IndexState::TooLarge => {}
                IndexState::Current => usable.push(ScipFileSet {
                    resolver: Some(own.resolver.name()),
                    discovery: ScipArtifactDiscovery {
                        candidate_directories: vec![own.directory().display().to_string()],
                        artifact_digests: vec![index],
                    },
                    config_digest: others.config_digest,
                }),
                IndexState::Outdated => {
                    outdated.push(own);
                    if let ScipLookup::Question(signature) = lookup {
                        let last = last.outdated_since.replace(signature.to_owned());
                        is_edited |= !is_reported && last.as_deref() != Some(signature);
                    }
                }
            }
        }
        drop(checks);
        if is_edited {
            // An edit missed by the watcher makes a previously failed generation eligible again.
            self.scip_invalidate_repository_precise_generation_cache(repository_id);
        }
        if is_question {
            being_written.extend(self.refresh_own_indexes(repository_id, &outdated, &[]));
        } else {
            being_written.extend(outdated.iter().map(|own| own.resolver.name()));
        }
        (usable, being_written)
    }

    pub(super) fn note_whether_left_out(
        &self,
        repository_id: &str,
        own: &OwnIndex<'_>,
        is_left_out: bool,
    ) {
        if is_left_out {
            own.set_active(self, repository_id, false);
        }
        let builds = self.symbol_corpus_builds(repository_id);
        let mut checks = lock(&builds.own_indexes);
        checks.entry(own.resolver.name()).or_default().is_left_out = is_left_out;
    }

    /// Report over-budget languages only if enabled and not covered by external artifacts.
    pub(in crate::mcp::server) fn why_languages_are_left_out(
        &self,
        workspace: &AttachedWorkspace,
    ) -> Option<String> {
        let builds = self.symbol_corpus_builds(&workspace.repository_id);
        let checks = lock(&builds.own_indexes);
        let is_left_out = |own: &OwnIndex<'_>| {
            let last = checks.get(own.resolver.name());
            last.is_some_and(|last| last.is_left_out) && !own.is_unwanted()
        };
        let left_out = OwnIndex::all(&workspace.root).filter(is_left_out);
        let reasons = left_out.map(|own| own.why_left_out()).collect::<Vec<_>>();
        (!reasons.is_empty()).then(|| reasons.join(" "))
    }

    /// Mark generation as pending even before the first index exists on disk.
    pub(super) fn run_own_index(
        &self,
        repository_id: &str,
        own: &OwnIndex<'_>,
        generated_at_ms: u64,
        threads: usize,
    ) -> WorkspacePreciseGenerationSummary {
        let builds = self.symbol_corpus_builds(repository_id);
        // Graph loading can check freshness while holding `precise_graph_load`. Release
        // `own_indexes` before eviction takes that load lock to avoid the reverse order.
        let set_being_written = |is_being_written| {
            let mut checks = lock(&builds.own_indexes);
            checks
                .entry(own.resolver.name())
                .or_default()
                .is_being_written = is_being_written;
        };
        set_being_written(true);
        // Keep the previous graph for incremental loading only if it fits alongside generation.
        let peak = own.peak_memory(&RepositoryFiles::new(own.root));
        let room = own.max_memory().saturating_sub(peak);
        self.unload_own_index_above(repository_id, own.resolver.name(), room);
        let summary = own.run(generated_at_ms, threads);
        let succeeded = summary.status == WorkspacePreciseGenerationStatus::Succeeded;
        own.set_active(self, repository_id, succeeded);
        set_being_written(false);
        summary
    }

    /// Force a freshness check even if generation left artifact sizes and timestamps unchanged.
    pub(in crate::mcp::server) fn forget_whether_own_indexes_are_current(
        &self,
        repository_id: &str,
    ) {
        let builds = self.symbol_corpus_builds(repository_id);
        for last in lock(&builds.own_indexes).values_mut() {
            last.state = None;
        }
    }

    /// Check only watcher-reported paths. If `.frigg` disappeared, a source edit can restore
    /// previously active indexes even for other languages.
    pub(in crate::mcp::server) fn refresh_own_indexes_after_edit(
        &self,
        repository_id: &str,
        changed_paths: &[String],
        restore_missing: bool,
    ) {
        if changed_paths.is_empty() {
            return;
        }
        let Ok(workspace) = self.workspace_for_precise_generation(repository_id) else {
            return;
        };
        let root = workspace.root.as_path();
        let concerns = |own: &OwnIndex<'_>, path: &str| {
            let path = path.replace('\\', "/");
            own.resolver.role_of(&path).is_some()
        };
        // Directory and metadata events alone must not trigger recovery.
        let source_changed = std::cell::LazyCell::new(|| {
            changed_paths.iter().any(|path| {
                let path = path.replace('\\', "/");
                RESOLVERS
                    .iter()
                    .any(|(_, resolver)| resolver.role_of(&path) == Some(Role::Source))
                    && is_regular_file(&root.join(path))
            })
        });
        let is_outdated = |own: &OwnIndex<'_>| {
            let Some(written) = last_change(&own.directory().join(SOURCES)) else {
                return restore_missing
                    && own.was_active(self, &workspace.repository_id)
                    && *source_changed;
            };
            changed_paths.iter().any(|path| {
                concerns(own, path)
                    // A newly linked module can point to an older source.
                    && fs::symlink_metadata(root.join(path)).ok().as_ref().and_then(change_time).is_none_or(|changed| changed >= written)
            })
        };
        let mut outdated = OwnIndex::all(root).filter(is_outdated).collect::<Vec<_>>();
        if outdated.is_empty() {
            return;
        }
        let others = Self::other_scip_files(root);
        let builds = self.symbol_corpus_builds(&workspace.repository_id);
        let mut checks = lock(&builds.own_indexes);
        outdated.retain(|own| {
            let last = checks.entry(own.resolver.name()).or_default();
            // An edit can preserve the corpus signature.
            last.state = None;
            last.is_reported = true;
            let unwanted = remembered(&mut last.is_unwanted, others.clone(), || own.is_unwanted());
            if unwanted {
                own.set_active(self, &workspace.repository_id, false);
            }
            !unwanted
        });
        drop(checks);
        // Only relevant edits justify retrying a failed run.
        let mut paths = changed_paths.to_vec();
        paths.retain(|path| outdated.iter().any(|own| concerns(own, path)));
        self.refresh_own_indexes(&workspace.repository_id, &outdated, &paths);
    }

    /// Schedule rebuilds without blocking requests and return pending resolver names.
    /// Active runs recheck queued changes on completion. Failures wait for another edit.
    fn refresh_own_indexes(
        &self,
        repository_id: &str,
        outdated: &[OwnIndex<'_>],
        changed_paths: &[String],
    ) -> Vec<&'static str> {
        let repeat_failed = match changed_paths.is_empty() {
            true => RepeatFailed::No,
            false => RepeatFailed::Yes,
        };
        let mut specs = Self::precise_generator_specs();
        specs.retain(|spec| {
            outdated.iter().any(|own| own.is_for(spec))
                && (repeat_failed == RepeatFailed::Yes
                    || !self.has_failed_precise_generation(repository_id, spec))
        });
        if !specs.is_empty()
            && let Ok(workspace) = self.workspace_for_precise_generation(repository_id)
        {
            let resolvers = specs.iter().filter_map(|spec| resolver_for(spec.language));
            let names = resolvers.map(|resolver| resolver.name()).collect();
            let action = self.spawn_workspace_precise_generation(
                &workspace,
                specs,
                repeat_failed,
                changed_paths,
                &[],
            );
            if action != WorkspacePreciseGenerationAction::SkippedNoWork {
                return names;
            }
        }
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest_validation::with_listed_files;

    struct Repository(PathBuf);

    impl Repository {
        fn new(name: &str) -> Self {
            let name = format!("frigg-own-index-{name}-{}", std::process::id());
            let root = std::env::temp_dir().join(name);
            let _ = fs::remove_dir_all(&root);
            let repository = Self(root);
            repository.write("shop.project", "package shop\n");
            repository.write("app.toy", "use one\nstart() : One\n  do start().two\n");
            repository.write("one.toy", "type One\n  two : One\n");
            repository
        }

        fn write(&self, path: &str, text: &str) {
            let path = self.0.join(path);
            fs::create_dir_all(path.parent().expect("the path has a parent")).expect("a directory");
            fs::write(path, text).expect("the file should be writable");
        }

        fn own(&self) -> OwnIndex<'_> {
            OwnIndex {
                root: &self.0,
                resolver: resolver_for(SymbolLanguage::Blade).expect("the resolver for tests"),
            }
        }

        fn file(&self, name: &str) -> PathBuf {
            self.own().directory().join(name)
        }

        fn run(&self) -> String {
            self.own().write(2).expect("the index should be written")
        }

        fn is_current(&self) -> bool {
            self.own().is_current(&RepositoryFiles::new(&self.0))
        }

        fn index(&self) -> Vec<u8> {
            fs::read(self.own().path()).expect("there should be an index")
        }

        fn documents(&self) -> io::Result<BTreeMap<String, Vec<u8>>> {
            let mut index = self.own().open_intact()?;
            let paths = index.parts.keys().cloned().collect::<Vec<_>>();
            let documents = paths.into_iter().map(|path| {
                let document = index.document(&path)?;
                Ok((path, document))
            });
            documents.collect()
        }

        fn has_same_documents_as_a_new_index(&self) -> bool {
            let copy = Self(self.0.with_extension("copy"));
            let files = live_files(&self.0).expect("the files can be listed");
            for file in files.entries.iter() {
                let path = file.path.strip_prefix(&self.0).expect("it is inside");
                let text = fs::read_to_string(&file.path).expect("it is readable");
                copy.write(&path.to_string_lossy(), &text);
            }
            copy.run();
            let [mut own, mut new] = [self, &copy].map(|repository| {
                let documents = repository.documents();
                documents.expect("the index should be intact")
            });
            // The SCIP header embeds the repository path, which differs in the copy.
            assert!(own.remove("").is_some() && new.remove("").is_some());
            own == new
        }
    }

    impl Drop for Repository {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// Leaving a generator enabled would compare its results against themselves.
    #[test]
    fn the_proving_ground_can_switch_every_own_index_off() {
        let script = include_str!("../../../../../../scripts/proving_ground/stress.py");
        let list = script.split("\nOWN_GENERATORS = ").nth(1).expect("a list");
        let (list, _) = list.split_once(']').expect("a complete list");
        for spec in FriggMcpServer::precise_generator_specs() {
            let is_own = resolver_for(spec.language).is_some() && spec.generator_id != "toy";
            let is_listed = list.contains(&format!("\"{}\"", spec.generator_id));
            assert!(is_listed || !is_own, "{} is missing", spec.generator_id);
        }
    }

    #[test]
    fn an_index_continues_from_the_last_one_and_says_the_same_as_a_new_one() {
        let repository = Repository::new("continue");
        // Line breaks in paths must not confuse the list of sources.
        #[cfg(unix)]
        repository.write("a\nb.toy", "loose()\n");
        let files = if cfg!(unix) { 3 } else { 2 };
        // The manifest is read too, but has no document.
        let all = format!("files={files} read={} resolved={files}", files + 1);

        assert!(!repository.is_current());
        assert_eq!(repository.run(), all);
        assert!(repository.is_current());
        assert_eq!(repository.run(), "already up to date");

        // A local edit should not invalidate dependents.
        repository.write("one.toy", "type One\n  two : One\n  do missing\n");
        assert!(!repository.is_current());
        assert_eq!(repository.run(), format!("files={files} read=1 resolved=1"));
        assert!(repository.has_same_documents_as_a_new_index());

        // Timestamp-only edits update resolver state without invalidating the cached graph.
        let written = |name| {
            let metadata = fs::metadata(repository.file(name)).expect("the file exists");
            metadata.modified().expect("it has a date")
        };
        let (index, state) = (written(INDEX), written(STATE));
        for _ in 0..2 {
            repository.write("one.toy", "type One\n  two : One\n  do missing\n");
            assert!(!repository.is_current());
            assert_eq!(repository.run(), format!("files={files} read=0 resolved=0"));
            assert!(repository.is_current());
        }
        assert_eq!(written(INDEX), index);
        assert!(written(STATE) > state);
        repository.write("one.toy", "type One\n  two : One\n");
        assert_eq!(repository.run(), format!("files={files} read=1 resolved=1"));
        assert!(repository.has_same_documents_as_a_new_index());

        fs::remove_file(repository.file(STATE)).expect("the state exists");
        assert!(!repository.own().is_complete());
        assert_eq!(repository.run(), all);

        // The last file with this name shadows the first even when too large to read.
        // Its module's declarations must remain unresolved.
        let has_open_name = || {
            let documents = repository.documents().expect("the index is intact");
            let open = repository.own().resolver.open_symbol("One");
            let mut places = documents["app.toy"].windows(open.len());
            places.any(|place| place == open.as_bytes())
        };
        assert!(!has_open_name());
        repository.write("other/one.toy", &"loose()\n".repeat(300_000));
        let all = files + 1;
        let detail = format!("files={all} read=0 resolved=3 unfinished=1");
        assert_eq!(repository.run(), detail);
        assert!(repository.is_current(), "another run would find nothing");
        assert!(has_open_name());
        assert!(repository.has_same_documents_as_a_new_index());
        fs::remove_file(repository.0.join("other/one.toy")).expect("the file exists");
        repository.run();
        assert!(!has_open_name());
    }

    /// Same-size edits can share a filesystem timestamp.
    #[test]
    fn quick_edits_that_keep_the_size_are_all_seen() {
        let repository = Repository::new("quick");
        repository.run();
        for round in 0..30 {
            let name = ["six", "two"][round % 2];
            repository.write("one.toy", &format!("type One\n  {name} : One\n"));
            assert!(!repository.is_current(), "{round}");
            let detail = repository.run();
            assert!(detail.starts_with("files=2 read=1 "), "{round}: {detail}");
        }
        assert!(repository.has_same_documents_as_a_new_index());
    }

    /// Later resolvers may start well after the shared file listing was captured.
    #[test]
    fn an_edit_after_the_files_were_listed_is_seen() {
        let repository = Repository::new("listed");
        repository.run();
        with_listed_files(&repository.0, None, || {
            assert!(repository.is_current());
            repository.write("one.toy", "type One\n  two : One\n  three : One\n");
            assert!(!repository.is_current());
            repository.run();
            assert!(repository.is_current());
        });
        assert!(repository.is_current(), "a new list says the same");
        assert!(repository.has_same_documents_as_a_new_index());
    }

    #[test]
    fn an_edit_adds_to_the_index_until_a_third_is_outdated() {
        let repository = Repository::new("grow");
        for number in 0..20 {
            let text = format!("type T{number}\n  next : T{number}\n");
            repository.write(&format!("t{number}.toy"), &text);
        }
        repository.run();

        // Resolving the dependent `app.toy` again must not append an identical document.
        let before = repository.index().len();
        repository.write("one.toy", "type One\n  two : Text\n");
        assert_eq!(repository.run(), "files=22 read=1 resolved=2");
        let mut index = repository.own().open().expect("there is an index");
        let added = index.document("one.toy").expect("it has a document").len();
        assert_eq!(repository.index().len(), before + added);

        let mut last = repository.index();
        let mut sizes = Vec::new();
        for edit in 0..40 {
            let lines = "\n".repeat(edit % 7 + 1);
            repository.write("t3.toy", &format!("{lines}type T3\n  next : T3\n"));
            if edit == 3 {
                fs::remove_file(repository.0.join("t4.toy")).expect("the file exists");
            }
            repository.run();
            let index = repository.index();
            sizes.push(index.len());
            if index.len() > last.len() {
                assert!(index.starts_with(&last), "edit {edit}");
            }
            assert!(
                repository.has_same_documents_as_a_new_index(),
                "edit {edit}"
            );
            last = index;
        }
        let smallest = sizes.iter().min().expect("there are sizes");
        let largest = sizes.iter().max().expect("there are sizes");
        assert!(
            *largest > smallest * 5 / 4 && *largest < smallest * 8 / 5,
            "{sizes:?}"
        );
        let shrunk = sizes.windows(2).filter(|pair| pair[1] < pair[0]).count();
        assert!((1..5).contains(&shrunk), "{sizes:?}");
    }

    /// Interrupted writes can leave truncated files or zero-filled ranges at the expected size.
    #[test]
    fn a_damaged_index_is_never_loaded_and_written_again() {
        let repository = Repository::new("damaged");
        repository.run();
        let whole = repository.index().len();
        repository.write("one.toy", "\ntype One\n  two : One\n");
        repository.run();
        let right = repository.documents().expect("the index is intact");
        let intact = [INDEX, STATE, SOURCES].map(|name| {
            let bytes = fs::read(repository.file(name)).expect("the file exists");
            (name, bytes)
        });
        assert!(intact[0].1.len() > whole, "the edit was added to the index");
        let zeros_from = |bytes: &[u8], start: usize| {
            let mut damaged = bytes.to_vec();
            damaged[start..].fill(0);
            damaged
        };
        for (name, bytes) in &intact {
            let flipped = |at: usize| {
                let mut damaged = bytes.clone();
                damaged[at] ^= 1;
                damaged
            };
            let mut cases = vec![
                ("truncated", bytes[..bytes.len() / 2].to_vec()),
                ("empty", Vec::new()),
                ("zeros", zeros_from(bytes, 0)),
                ("zeros at the end", zeros_from(bytes, bytes.len() / 2)),
                ("another byte", flipped(bytes.len() - 20)),
            ];
            if *name == INDEX {
                cases.push(("without what was added", bytes[..whole].to_vec()));
                cases.push(("zeros in what was added", zeros_from(bytes, whole)));
            }
            for (case, damaged) in cases {
                for with_an_edit in [false, true] {
                    let case = format!("{name}: {case}, edit: {with_an_edit}");
                    for (name, bytes) in &intact {
                        fs::write(repository.file(name), bytes).expect("the file is writable");
                    }
                    fs::write(repository.file(name), &damaged).expect("the file is writable");
                    if let Ok(documents) = repository.documents() {
                        // Only resolver state is unused when reading live documents.
                        assert!(*name == STATE && documents == right, "{case}");
                    }

                    // A failed load invalidates the index for the next rebuild.
                    if with_an_edit {
                        repository.write("app.toy", "use one\nstart() : One\n");
                    }
                    repository.run();
                    if repository.documents().is_err() {
                        assert!(!repository.is_current(), "{case}");
                        repository.run();
                    }
                    assert!(repository.is_current(), "{case}");
                    assert!(repository.has_same_documents_as_a_new_index(), "{case}");
                    let app = "use one\nstart() : One\n  do start().two\n";
                    repository.write("app.toy", app);
                    repository.run();
                }
            }
        }
    }

    #[test]
    fn a_resolver_that_panics_does_so_once_for_the_same_sources() {
        let repository = Repository::new("panic");
        repository.run();
        for (number, threads) in [1, 4].into_iter().enumerate() {
            let index = repository.index();
            let line = format!("other{number}()\n");
            repository.write("one.toy", &format!("type One\n  two : One\n{line}panic\n"));
            let failure = || {
                repository
                    .own()
                    .write(threads)
                    .map_err(|error| error.to_string())
            };
            let first = failure().expect_err("the resolver should panic");
            assert!(first.contains("the toy resolver panicked: "), "{first}");
            assert!(first.contains("a file says so"), "{first}");
            assert!(!repository.is_current());
            assert!(repository.index() == index, "the last index stays");
            let directory = fs::read_dir(repository.0.join(".frigg")).expect("a directory");
            let names = directory.flatten().map(|entry| entry.file_name());
            let mut names = names.collect::<Vec<_>>();
            names.sort();
            assert_eq!(names, ["toy", "toy-lock.unfinished"]);

            // Mark the stored failure to distinguish reuse from another panic.
            let note = repository.file(PANIC);
            let mut text = fs::read_to_string(&note).expect("there should be a note");
            text.push_str(" (from the note)");
            fs::write(&note, text).expect("the note is writable");
            assert_eq!(failure(), Err(format!("{first} (from the note)")));

            repository.write("one.toy", &format!("type One\n  two : One\n{line}"));
            repository.run();
            assert!(!note.exists());
            assert!(repository.has_same_documents_as_a_new_index());
            repository.write("one.toy", "type One\n  two : One\n");
            repository.run();
            assert!(repository.has_same_documents_as_a_new_index());
        }
    }

    #[test]
    fn a_server_loads_only_the_documents_that_an_edit_changes() {
        let repository = Repository::new("reload");
        for number in 0..20 {
            let text = format!("use one\ntype T{number} : One\n  next : T{number}\n");
            repository.write(&format!("shapes/t{number}.toy"), &text);
        }
        let id = "repo-001";
        let budgets = FindReferencesResourceBudgets {
            scip_max_artifacts: usize::MAX,
            scip_max_artifact_bytes: usize::MAX,
            scip_max_total_bytes: usize::MAX,
            scip_max_documents_per_artifact: usize::MAX,
            scip_max_elapsed_ms: u64::MAX,
            source_max_files: 0,
            source_max_file_bytes: 0,
            source_max_total_bytes: 0,
            source_max_elapsed_ms: 0,
        };
        let files = || {
            let digests = repository.own().digests().expect("there is an index");
            ScipFileSet {
                resolver: Some(repository.own().resolver.name()),
                discovery: ScipArtifactDiscovery {
                    candidate_directories: Vec::new(),
                    artifact_digests: vec![ScipArtifactDigest {
                        path: digests[0].path.clone(),
                        format: ScipArtifactFormat::Protobuf,
                        size_bytes: digests[0].size_bytes,
                        mtime_ns: digests[0].mtime_ns,
                    }],
                },
                config_digest: None,
            }
        };
        let load = || {
            FriggMcpServer::load_scip_files(id, &repository.0, files(), budgets)
                .expect("the index should load")
        };
        let answers = |loaded: &LoadedScipFiles| {
            let graph = &loaded.graph;
            let symbols = graph.precise_symbols_for_repository(id);
            let places = symbols.iter().map(|symbol| {
                let from = graph.precise_relationships_from_symbol(id, &symbol.symbol);
                let places = graph.precise_occurrences_for_symbol(id, &symbol.symbol);
                format!("{symbol:?} {from:?} {places:?}")
            });
            let mut hashes = loaded.document_hashes.iter().collect::<Vec<_>>();
            hashes.sort();
            let bytes = loaded.ingest_stats.artifacts_ingested_bytes;
            format!("{:?} {hashes:?} {bytes}", places.collect::<Vec<_>>())
        };
        repository.run();
        let mut loaded = load();
        type Edit<'a> = (&'a str, Option<&'a str>);
        let edits: [Edit<'_>; 5] = [
            ("shapes/t3.toy", Some("\n\ntype T3\n  other : T3\n")),
            ("shapes/t30.toy", Some("type T30\n")),
            ("shapes/t4.toy", None),
            ("shapes/t30.toy", None),
            ("shapes/t30.toy", Some("type T30\n  back : T30\n")),
        ];
        for (path, text) in edits {
            match text {
                Some(text) => repository.write(path, text),
                None => fs::remove_file(repository.0.join(path)).expect("the file exists"),
            }
            repository.run();
            // Even a deletion must change the server's cache key.
            assert!(files() != loaded.files, "{path}");
            let last = Arc::new(loaded);
            let own = repository.own();
            loaded = FriggMcpServer::update_own_index(id, &own, &files(), last, budgets)
                .expect("the changed document should be all that is loaded");
            assert_eq!(answers(&loaded), answers(&load()), "{path}");
        }

        // Compaction bounds the memory retained by obsolete names.
        let mut loads = 0;
        for edit in 0..400 {
            let text = format!("type Renamed{edit}\n  member{edit} : Renamed{edit}\n");
            repository.write("shapes/t30.toy", &text);
            repository.run();
            let last = Arc::new(loaded);
            let own = repository.own();
            let updated = FriggMcpServer::update_own_index(id, &own, &files(), last, budgets);
            loads += usize::from(updated.is_none());
            loaded = updated.unwrap_or_else(load);
        }
        let bytes = [&loaded, &load()].map(|loaded| loaded.graph.estimated_heap_bytes());
        assert!(bytes[0] < bytes[1] * 2, "{bytes:?} after {loads} loads");
        assert!((1..100).contains(&loads), "{loads} of 400");

        // Large edits require a full reload.
        for number in 0..20 {
            repository.write(&format!("shapes/t{number}.toy"), "type Other\n");
        }
        repository.run();
        let own = repository.own();
        let last = Arc::new(loaded);
        assert!(FriggMcpServer::update_own_index(id, &own, &files(), last, budgets).is_none());
    }

    #[test]
    fn another_index_of_the_same_language_wins() {
        let repository = Repository::new("rival");
        let index_of = |path: &str| {
            serde_json::json!({"documents": [{"relative_path": path, "occurrences": []}]})
                .to_string()
        };
        assert!(!repository.own().is_unwanted());
        repository.write(".frigg/scip/other.json", &index_of("src/lib.rs"));
        assert!(!repository.own().is_unwanted());
        // A known generator filename identifies the language without inspecting the payload.
        repository.write(".frigg/scip/rust.scip", "");
        assert!(!repository.own().is_unwanted());
        // A manifest alone does not establish source coverage.
        repository.write(".frigg/scip/other.json", &index_of("shop.project"));
        assert!(!repository.own().is_unwanted());
        repository.write(".frigg/scip/other.json", &index_of("app.toy"));
        assert!(repository.own().is_unwanted());
    }

    #[cfg(unix)]
    #[test]
    fn a_file_that_could_not_be_read_is_read_as_soon_as_that_is_allowed() {
        use std::os::unix::fs::PermissionsExt;

        let repository = Repository::new("unread");
        let path = repository.0.join("one.toy");
        let allow = |mode| {
            let mode = fs::Permissions::from_mode(mode);
            fs::set_permissions(&path, mode).expect("it is our file");
        };
        allow(0);
        if fs::read(&path).is_ok() {
            // Privileged users may bypass permission checks.
            return;
        }
        assert_eq!(repository.run(), "files=2 read=2 resolved=2 unfinished=1");
        assert!(repository.is_current(), "another run would find nothing");
        repository.write("app.toy", "use one\nstart() : One\n");
        assert_eq!(repository.run(), "files=2 read=1 resolved=2 unfinished=1");
        assert!(repository.is_current());

        allow(0o644);
        assert!(!repository.is_current());
        assert_eq!(repository.run(), "files=2 read=1 resolved=2");
        assert!(repository.is_current());
        assert!(repository.has_same_documents_as_a_new_index());
    }

    #[cfg(unix)]
    #[test]
    fn rattle_module_links_require_a_listed_target_and_track_retargeting() {
        use std::os::unix::fs::symlink;

        let repo = Repository::new("rattle-module");
        let outside = Repository::new("rattle-outside");
        let own = OwnIndex {
            root: &repo.0,
            resolver: &frigg_scip_rattle::Rattle,
        };
        repo.write("src/lib.rt", "mod collect;");
        repo.write("src/collect/blocks.rt", "pub fn read() {}");
        repo.write("shared/first.rt", "pub mod blocks;");
        repo.write("shared/other.rt", "");
        repo.write(".ignore", "shared/hidden.rt\n");
        repo.write("shared/hidden.rt", "pub mod blocks;");
        outside.write("other.rt", "pub mod blocks;");
        let link = repo.0.join("src/collect.rt");
        let fresh = || RepositoryFiles::new(&repo.0);
        let sources = || own.sources(&fresh());
        let no_link = sources().signature;
        for target in [outside.0.join("other.rt"), repo.0.join("shared/hidden.rt")] {
            symlink(target, &link).expect("link to unlisted target");
            assert_eq!(sources().signature, no_link);
            fs::remove_file(&link).expect("unlink");
        }
        symlink("../shared/first.rt", &link).expect("module link");
        own.write(2).expect("Rattle index");
        assert!(own.is_current(&fresh()));
        let mut index = own.open_intact().expect("Rattle index");
        assert!(!index.parts.contains_key("src/collect.rt"));
        let read = b"frigg rattle root . lib/collect/blocks/read().";
        let doc = index.document("src/collect/blocks.rt").expect("child");
        assert!(doc.windows(read.len()).any(|part| part == read));
        fs::remove_file(&link).expect("unlink");
        symlink("../shared/other.rt", &link).expect("retarget");
        assert!(!own.is_current(&fresh()));
        own.write(2).expect("updated Rattle index");
        let mut index = own.open_intact().expect("updated Rattle index");
        let doc = index
            .document("src/collect/blocks.rt")
            .expect("unclaimed child");
        assert!(!doc.windows(read.len()).any(|part| part == read));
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
            fs::create_dir_all(repository.own().directory()).expect("a directory");
            for name in ["lock", INDEX, STATE, SOURCES] {
                symlink(target, repository.own().unfinished(name)).expect("a link");
            }
            for name in [INDEX, STATE, SOURCES] {
                symlink(target, repository.file(name)).expect("a link");
            }
            repository.run();
            assert!(repository.is_current());
        }
        for name in [".frigg", ".frigg/toy"] {
            let repository = Repository::new("linked-directory");
            if name != ".frigg" {
                fs::create_dir(repository.0.join(".frigg")).expect("a directory");
            }
            let target = outside.0.join("target");
            fs::create_dir_all(&target).expect("a directory");
            symlink(&target, repository.0.join(name)).expect("a link");
            assert!(repository.own().write(2).is_err());
            let mut entries = fs::read_dir(&target).expect("a directory");
            assert!(entries.next().is_none());
        }
        let text = fs::read_to_string(&victim).expect("the file exists");
        assert_eq!(text, "precious");
        assert!(!missing.exists());
    }

    #[cfg(unix)]
    #[test]
    fn only_regular_files_make_an_index() {
        use std::os::unix::fs::symlink;

        let repository = Repository::new("regular");
        let all = repository.run();
        let index = repository.index();
        for name in [INDEX, STATE, SOURCES] {
            // A valid target isolates the symlink rejection.
            let (path, copy) = (repository.file(name), repository.file("copy"));
            fs::rename(&path, &copy).expect("the file exists");
            symlink(&copy, &path).expect("a link");
            assert!(!repository.own().is_complete(), "{name}");
            assert_eq!(repository.run(), all, "{name}");
            assert!(is_regular_file(&path), "{name}");
            assert!(repository.index() == index, "{name}");
        }

        let rival =
            serde_json::json!({"documents": [{"relative_path": "app.toy", "occurrences": []}]});
        repository.write(".frigg/scip/other", &rival.to_string());
        let other = repository.0.join(".frigg/scip/other.json");
        symlink("other", &other).expect("a link");
        assert!(!repository.own().is_unwanted());
        fs::remove_file(&other).expect("the link exists");
        fs::write(&other, rival.to_string()).expect("the file is writable");
        assert!(repository.own().is_unwanted());
    }
}
