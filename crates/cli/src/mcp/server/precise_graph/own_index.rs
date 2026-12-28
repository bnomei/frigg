//! Indexes that Frigg makes itself, for the languages in [`RESOLVERS`].
//!
//! A [`Resolver`] finds out what the names refer to. This module decides which files it reads,
//! keeps the result as a SCIP file, tells whether that file still fits the sources, and starts to
//! write it again when it does not.
//!
//! Every language has a directory in `.frigg`. The indexes are not in `.frigg/scip`, because
//! everything there also counts in ranking.
//!
//! A cloned repository can bring anything with it in these places. Nothing outside of it is written
//! because of a link, and only regular files are read, because a device or a pipe may never end.

use std::cell::OnceCell;
use std::collections::HashMap;
use std::io::{self, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};

use frigg_scip::{Role, Summary};

use super::symbol_index::lock;
use super::*;
use crate::graph::scip::{ScipMetadata, ScipWriter};
use crate::graph::scip_index_covers;
use crate::languages::{RESOLVERS, Resolver, resolver_for};
use crate::manifest_validation::{LiveFiles, forget_file_checks, live_files};
use crate::settings::DEFAULT_MAX_FILE_BYTES;

/// Shown instead of an external tool.
pub(super) const OWN_TOOL: &str = "frigg";
const INDEX: &str = "index.scip";
/// What the next run continues from.
const STATE: &str = "index.state";
/// The sources that the index was made from, and the parts that it consists of.
const SOURCES: &str = "index.sources";
/// The sources with which the resolver panicked, and what it said.
const PANIC: &str = "index.panic";
/// Larger files are left out. This is not the limit of the command line, because all processes have
/// to agree on which files belong to the index.
const MAX_SOURCE_BYTES: u64 = DEFAULT_MAX_FILE_BYTES as u64;

/// What requests found out about the indexes of a repository, by the name of the resolver.
pub(in crate::mcp::server) type OwnIndexChecks = BTreeMap<&'static str, OwnIndexCheck>;

/// What requests found out about an index, and from what.
///
/// The answers stay true until that changes. So a request without a change since the last one only
/// looks at the dates of a few files, and not at the whole repository.
#[derive(Default)]
pub(in crate::mcp::server) struct OwnIndexCheck {
    /// Whether the index is not wanted, by the precise config and the SCIP files that there are.
    is_unwanted: Answered<ScipFileSet>,
    /// Whether the index fits the sources, by the signature of the symbol corpus, the files of the
    /// index and the hidden ones that it is made from, and what `is_unwanted` depends on.
    is_current: Answered<(String, Vec<FileMetadataDigest>, ScipFileSet)>,
    is_being_written: bool,
    /// The signature of the symbol corpus when a request last found the index outdated.
    outdated_since: Option<String>,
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

/// All files of a repository, which are listed at most once for all languages, and only if somebody
/// needs them.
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

    /// Without a list, there is nothing to make an index of, and none is current.
    fn all(&self) -> impl Iterator<Item = &FileMetadataDigest> {
        let listed = self.listed.get_or_init(|| live_files(self.root).ok());
        let listed = listed
            .as_ref()
            .map_or(&[][..], |files| files.entries.as_slice());
        // An ignore file can put them in the list too.
        let settings = self.settings().iter();
        let settings = settings.filter(|file| listed.iter().all(|other| other.path != file.path));
        listed.iter().chain(settings)
    }

    /// The hidden files at the top that a resolver reads, such as `.luarc.json`. The list has no
    /// hidden files, because nothing else in Frigg looks at them.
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

/// The index of a language in a repository.
#[derive(Clone, Copy)]
pub(super) struct OwnIndex<'a> {
    root: &'a Path,
    resolver: &'static dyn Resolver,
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
    fn document(&mut self, path: &str) -> io::Result<(&Part, Vec<u8>)> {
        let found = self.documents.get(path);
        let (offset, part) = found.ok_or_else(|| io::Error::other("a document is missing"))?;
        self.index.seek(SeekFrom::Start(*offset))?;
        Ok((part, part.read(&mut self.index)?))
    }
}

fn is_regular_file(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|found| found.is_file())
}

impl<'a> OwnIndex<'a> {
    /// The index that stands in for a generator, if Frigg resolves its language itself.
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

    /// The index with this file.
    pub(super) fn at(root: &'a Path, path: &Path) -> Option<Self> {
        Self::all(root).find(|own| own.path() == path)
    }

    fn directory(&self) -> PathBuf {
        self.root.join(".frigg").join(self.resolver.name())
    }

    /// The SCIP file.
    pub(super) fn path(&self) -> PathBuf {
        self.directory().join(INDEX)
    }

    /// Where a file is until it is complete.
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

    /// Makes a new file in the place of an unfinished one or of a link.
    fn create_unfinished(&self, name: &str) -> io::Result<fs::File> {
        let path = self.unfinished(name);
        let _ = fs::remove_file(&path);
        fs::File::create_new(path)
    }

    /// Opens the file that a process locks while it writes the index. The lock ends with the
    /// process. Some file systems have no locks.
    fn open_lock(&self) -> io::Result<fs::File> {
        let path = self.unfinished("lock");
        if fs::symlink_metadata(&path).is_ok_and(|found| !found.is_file()) {
            fs::remove_file(&path)?;
        }
        let mut options = fs::OpenOptions::new();
        options.write(true).create(true).truncate(false).open(path)
    }

    /// The files of the index as they are now, the SCIP file first. Without one of them there is no
    /// index.
    fn digests(&self) -> Option<Vec<FileMetadataDigest>> {
        let names = [INDEX, STATE, SOURCES].into_iter();
        let paths = names.map(|name| self.directory().join(name));
        paths.map(digest_of_regular_file).collect()
    }

    /// The text of [`SOURCES`] without its last line, which is the hash of the others. All that
    /// reads the index starts here, and without all of its files there is none.
    fn read_sources(&self) -> Option<String> {
        let directory = self.directory();
        let mut files = [INDEX, STATE, SOURCES].into_iter();
        if !files.all(|name| is_regular_file(&directory.join(name))) {
            return None;
        }
        let mut text = fs::read_to_string(directory.join(SOURCES)).ok()?;
        let end = text.trim_end_matches('\n').rfind('\n')? + 1;
        let hash = blake3::hash(&text.as_bytes()[..end]).to_hex();
        let is_intact = text[end..].trim_end() == hash.as_str();
        text.truncate(end);
        is_intact.then_some(text)
    }

    fn read_parts(&self) -> Option<Vec<Part>> {
        self.read_sources()?
            .lines()
            .skip(1)
            .map(Part::parse)
            .collect()
    }

    fn program(&self) -> String {
        format!(
            "{} {:x}",
            env!("CARGO_PKG_VERSION"),
            self.resolver.version()
        )
    }

    /// Tells with which program and from which sources the files of the index were made.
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

    /// The signature of the sources of the index, if this version of Frigg wrote it and nothing is
    /// missing.
    fn complete_signature(&self) -> Option<String> {
        let sources = self.read_sources()?;
        let written = sources.lines().next()?;
        let (_, signature) = written.rsplit_once(' ')?;
        (self.stamp(signature).ok()? == written).then(|| signature.to_owned())
    }

    /// Whether there is an index with all its files, from any state of the sources.
    pub(super) fn is_complete(&self) -> bool {
        self.complete_signature().is_some()
    }

    /// Whether the index was made from the files as they are now.
    pub(super) fn is_current(&self, files: &RepositoryFiles<'_>) -> bool {
        self.complete_signature()
            .is_some_and(|written| self.sources(files).1 == written)
    }

    /// Whether there is anything to make an index of.
    pub(super) fn has_sources(&self, files: &RepositoryFiles<'_>) -> bool {
        let mut covered = self.covered(files);
        covered.any(|(path, _)| self.resolver.role_of(&path) == Some(Role::Source))
    }

    /// Whether an opened index still says what was written.
    pub(super) fn is_intact(&self, index: &mut fs::File) -> bool {
        let Some(parts) = self.read_parts() else {
            return false;
        };
        let mut reader = BufReader::new(&mut *index);
        parts.iter().all(|part| part.read(&mut reader).is_ok()) && index.rewind().is_ok()
    }

    /// Makes a damaged index count as outdated, so that the next request writes it again.
    pub(super) fn discard_if_damaged(&self) -> io::Result<()> {
        let lock = self.open_lock()?;
        let _ = lock.lock();
        // Another process can have written it again since.
        let path = self.path();
        let is_intact = is_regular_file(&path) && self.is_intact(&mut fs::File::open(&path)?);
        match is_intact {
            true => Ok(()),
            false => fs::remove_file(self.directory().join(SOURCES)),
        }
    }

    /// Whether the user switched the generator off, or there is another index of such files. One from
    /// an external tool or from the user always wins.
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

    fn has_rival(&self, config: &WorkspacePreciseConfig) -> bool {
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
            // Only files that no generator of Frigg writes can be about anything.
            let name = path.file_name().unwrap_or_default();
            let mut generators = generators.iter();
            match generators.find(|generator| name == generator.output_artifact_name) {
                Some(generator) => self.is_for(generator),
                // One that cannot be read is no help, so it does not stand in the way.
                None => fs::File::open(&path).is_ok_and(|payload| {
                    let is_meant = |path: &str| self.resolver.role_of(path) == Some(Role::Source);
                    scip_index_covers(format.encoding(), payload, is_meant).unwrap_or(false)
                }),
            }
        })
    }

    /// The files that the index covers, with their paths in the repository.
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
            let is_covered = file.size_bytes <= MAX_SOURCE_BYTES
                && own.resolver.role_of(&path).is_some()
                && !FriggMcpServer::workspace_precise_excludes_path(
                    own.root,
                    &file.path,
                    excluded.as_ref(),
                    false,
                );
            is_covered.then_some((path, file))
        })
    }

    /// The files that the index covers, and a signature of their paths, sizes and times.
    fn sources(&self, files: &RepositoryFiles<'_>) -> (Vec<frigg_scip::File>, String) {
        let mut sources = Vec::new();
        let mut entries = Vec::new();
        for (path, file) in self.covered(files) {
            let hash = blake3::hash(format!("{} {:?}", file.size_bytes, file.mtime_ns).as_bytes());
            let (first, _) = hash
                .as_bytes()
                .split_first_chunk()
                .expect("a hash is longer");
            entries.push(FileMetadataDigest {
                path: PathBuf::from(&path),
                ..file.clone()
            });
            sources.push(frigg_scip::File {
                path,
                bytes: file.size_bytes,
                signature: u64::from_le_bytes(*first),
            });
        }
        sources.sort_by(|one, other| one.path.cmp(&other.path));
        (sources, FriggMcpServer::root_signature(&entries))
    }

    /// The last index of this version of Frigg, if it is complete.
    fn earlier(&self) -> Option<EarlierIndex> {
        self.complete_signature()?;
        let directory = self.directory();
        let mut offset = 0u64;
        let mut documents = HashMap::new();
        for part in self.read_parts()? {
            let start = offset;
            offset = offset.checked_add(part.length)?;
            documents.insert(part.path.clone(), (start, part));
        }
        let index = fs::File::open(directory.join(INDEX)).ok()?;
        (index.metadata().ok()?.len() == offset).then_some(EarlierIndex {
            index,
            state: fs::read(directory.join(STATE)).ok()?,
            documents,
        })
    }

    /// Brings the index up to date.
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

    /// Brings the index up to date, and tells what that took.
    ///
    /// A defect in a resolver must not do more harm than a missing index, so a panic ends here. The
    /// same sources would only repeat it, in every process that is asked about them.
    fn write(&self, threads: usize) -> FriggResult<String> {
        self.make_directory()?;
        let lock = self.open_lock()?;
        if lock.try_lock().is_err() {
            let _ = lock.lock();
            // Whoever had it can know about later edits than this run.
            forget_file_checks(self.root);
        }
        let files = RepositoryFiles::new(self.root);
        if self.is_current(&files) {
            return Ok("already up to date".to_owned());
        }
        let panicked = self.directory().join(PANIC);
        let sources = || format!("{} {}\n", self.program(), self.sources(&files).1);
        if is_regular_file(&panicked)
            && let Ok(last) = fs::read_to_string(&panicked)
            && let Some(message) = last.strip_prefix(&sources())
        {
            return Err(FriggError::Internal(message.to_owned()));
        }
        let run = |earlier| {
            catch_unwind(AssertUnwindSafe(|| {
                self.continue_from(threads, &files, earlier)
            }))
        };
        // What the last run left can be damaged.
        let continued = self.earlier().map(|earlier| run(Some(earlier)));
        let written = match continued {
            Some(Ok(Ok(detail))) => Ok(detail),
            _ => run(None).unwrap_or_else(|panic| {
                let text = panic.downcast_ref::<String>().map(String::as_str);
                let text = text.or_else(|| panic.downcast_ref().copied());
                let name = self.resolver.name();
                let message = format!("the {name} resolver panicked: {}", text.unwrap_or("?"));
                let written = self.create_unfinished(PANIC).and_then(|mut file| {
                    file.write_all((sources() + &message).as_bytes())?;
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
        files: &RepositoryFiles<'_>,
        mut earlier: Option<EarlierIndex>,
    ) -> FriggResult<String> {
        let directory = self.directory();
        let (files, signature) = self.sources(files);
        let state = earlier
            .as_mut()
            .map(|earlier| std::mem::take(&mut earlier.state));

        let metadata = ScipMetadata {
            tool_name: OWN_TOOL,
            tool_version: env!("CARGO_PKG_VERSION"),
            project_root: &format!("file://{}", self.root.display()),
        };
        let mut start = Vec::new();
        ScipWriter::new(&mut start, &metadata)?.finish()?;
        let mut index = BufWriter::new(self.create_unfinished(INDEX)?);
        index.write_all(&start)?;
        let mut parts = Part::new("", &start).line();

        let (state, summary) = self.resolver.update(
            threads,
            &files,
            &|path| read_text(&self.root.join(path)),
            state.as_deref(),
            &mut |path, document| {
                let (part, document) = match (document, &mut earlier) {
                    (Some(document), _) => (&Part::new(path, &document), document),
                    (None, Some(earlier)) => earlier.document(path)?,
                    (None, None) => return Err(io::Error::other("there is no earlier index")),
                };
                parts.push_str(&part.line());
                index.write_all(&document)
            },
        )?;
        index.flush()?;
        drop(index);
        if summary.is_unchanged {
            // The index stays as it is, and so does what a server has loaded from it.
            let sources = self.read_sources();
            let sources = sources.ok_or_else(|| io::Error::other("there is no earlier index"))?;
            parts = sources
                .lines()
                .skip(1)
                .map(|line| format!("{line}\n"))
                .collect();
            fs::remove_file(self.unfinished(INDEX))?;
        }
        self.create_unfinished(STATE)?.write_all(&state)?;

        // Without its sources an index counts as outdated, so stopping in between is safe. To rename
        // a file over another one takes longer, because ext4 then writes it to the disk at once.
        let replaced = match summary.is_unchanged {
            true => &[STATE][..],
            false => &[STATE, INDEX],
        };
        for name in [SOURCES].iter().chain(replaced) {
            match fs::remove_file(directory.join(name)) {
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                removed => removed?,
            }
        }
        for name in replaced {
            fs::rename(self.unfinished(name), directory.join(name))?;
        }
        let mut sources = format!("{}\n{parts}", self.stamp(&signature)?);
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

/// Reads a source file. A file that is not UTF-8 is read as Latin-1 where it has to be, because its
/// other names are as good as those of any file.
fn read_text(path: &Path) -> Option<String> {
    let bytes = match String::from_utf8(fs::read(path).ok()?) {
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
    /// The indexes that Frigg made itself and that a request can use now.
    ///
    /// Without one Frigg still finds its way in the code, so an outdated one with the wrong line
    /// numbers would only do harm. A navigation request that finds one starts the run that replaces
    /// it. `others` are the SCIP files that Frigg did not make itself. Also returns the names of the
    /// resolvers whose index the request has to do without, but which will be ready shortly.
    pub(super) fn usable_own_indexes(
        &self,
        repository_id: &str,
        root: &Path,
        corpus_signature: Option<&str>,
        others: &ScipFileSet,
    ) -> (Vec<ScipFileSet>, Vec<&'static str>) {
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
                continue;
            }
            // Only a run that was stopped, or damage, leaves some of the files.
            let Some(mut digests) = own.digests() else {
                outdated.push(own);
                continue;
            };
            let index = ScipArtifactDigest {
                path: digests[0].path.clone(),
                format: ScipArtifactFormat::Protobuf,
                size_bytes: digests[0].size_bytes,
                mtime_ns: digests[0].mtime_ns,
            };
            digests.extend_from_slice(files.settings());
            let check = || own.is_current(&files);
            let is_current = match corpus_signature {
                Some(signature) => {
                    let question = (signature.to_owned(), digests, others.clone());
                    remembered(&mut last.is_current, question, check)
                }
                None => check(),
            };
            match is_current {
                true => usable.push(ScipFileSet {
                    resolver: Some(own.resolver.name()),
                    discovery: ScipArtifactDiscovery {
                        candidate_directories: vec![own.directory().display().to_string()],
                        artifact_digests: vec![index],
                    },
                    config_digest: others.config_digest,
                }),
                false => {
                    outdated.push(own);
                    if let Some(signature) = corpus_signature {
                        let last = last.outdated_since.replace(signature.to_owned());
                        is_edited |= last.as_deref() != Some(signature);
                    }
                }
            }
        }
        drop(checks);
        if is_edited {
            // Without a watcher only requests notice an edit. What failed can succeed now.
            self.scip_invalidate_repository_precise_generation_cache(repository_id);
        }
        if corpus_signature.is_some() {
            being_written.extend(self.refresh_own_indexes(repository_id, &outdated, &[]));
        }
        (usable, being_written)
    }

    /// Writes an index. As long as there is none, requests learn that it is coming.
    pub(super) fn run_own_index(
        &self,
        repository_id: &str,
        own: &OwnIndex<'_>,
        generated_at_ms: u64,
        threads: usize,
    ) -> WorkspacePreciseGenerationSummary {
        let builds = self.symbol_corpus_builds(repository_id);
        let set_being_written = |is_being_written| {
            let mut checks = lock(&builds.own_indexes);
            checks
                .entry(own.resolver.name())
                .or_default()
                .is_being_written = is_being_written;
        };
        set_being_written(true);
        let summary = own.run(generated_at_ms, threads);
        set_being_written(false);
        summary
    }

    /// Lets the next request look at the sources again, after a run that may have found an index up
    /// to date.
    pub(super) fn forget_whether_own_indexes_are_current(&self, repository_id: &str) {
        let builds = self.symbol_corpus_builds(repository_id);
        for last in lock(&builds.own_indexes).values_mut() {
            last.is_current = None;
        }
    }

    /// Starts to write indexes again as soon as their sources change, so that they can be ready for
    /// the next request. Without an index, nobody asked for one yet.
    ///
    /// The watcher calls this for every change, so it only looks at the files that changed.
    pub(in crate::mcp::server) fn refresh_own_indexes_after_edit(
        &self,
        repository_id: &str,
        changed_paths: &[String],
    ) {
        let Ok(workspace) = self.workspace_for_precise_generation(repository_id) else {
            return;
        };
        let root = workspace.root.as_path();
        let concerns = |own: &OwnIndex<'_>, path: &str| {
            let path = path.replace('\\', "/");
            own.resolver.role_of(&path).is_some()
        };
        let modified = |path: &Path| fs::metadata(path).and_then(|found| found.modified());
        let is_outdated = |own: &OwnIndex<'_>| {
            let Ok(written) = modified(&own.directory().join(SOURCES)) else {
                return false;
            };
            changed_paths.iter().any(|path| {
                concerns(own, path) && !modified(&root.join(path)).is_ok_and(|time| time <= written)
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
            !remembered(&mut last.is_unwanted, others.clone(), || own.is_unwanted())
        });
        drop(checks);
        // Other paths would start other generators when a run is still going.
        let mut paths = changed_paths.to_vec();
        paths.retain(|path| outdated.iter().any(|own| concerns(own, path)));
        self.refresh_own_indexes(&workspace.repository_id, &outdated, &paths);
    }

    /// Writes indexes again. Returns the names of the resolvers whose index will be ready shortly.
    ///
    /// Requests go on without them meanwhile. A run that failed is not repeated before the next
    /// edit, and one that is still going looks at the sources again when it ends.
    fn refresh_own_indexes(
        &self,
        repository_id: &str,
        outdated: &[OwnIndex<'_>],
        changed_paths: &[String],
    ) -> Vec<&'static str> {
        let mut specs = Self::precise_generator_specs();
        specs.retain(|spec| {
            let has_failed = || {
                self.scip_cached_workspace_precise_generation(repository_id, spec.generator_id)
                    .is_some_and(|run| run.status != WorkspacePreciseGenerationStatus::Succeeded)
            };
            outdated.iter().any(|own| own.is_for(spec)) && !has_failed()
        });
        if !specs.is_empty()
            && let Ok(workspace) = self.workspace_for_precise_generation(repository_id)
        {
            let resolvers = specs.iter().filter_map(|spec| resolver_for(spec.language));
            let names = resolvers.map(|resolver| resolver.name()).collect();
            self.spawn_workspace_precise_generation(&workspace, specs, changed_paths, &[]);
            return names;
        }
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A small repository that is removed at the end.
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

        fn fresh_index(&self) -> Vec<u8> {
            fs::remove_dir_all(self.own().directory()).expect("there should be a directory");
            self.run();
            self.index()
        }
    }

    impl Drop for Repository {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// Otherwise it compares answers of such an index with answers of the same index.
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
    fn an_index_continues_from_the_last_one_and_is_the_same_as_a_new_one() {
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

        // More code in one file, which no other file can notice.
        repository.write("one.toy", "type One\n  two : One\n  do missing\n");
        assert!(!repository.is_current());
        assert_eq!(repository.run(), format!("files={files} read=1 resolved=1"));
        assert!(repository.index() == repository.fresh_index());

        // The same text with a new date leaves the index in place, so nobody has to load it again.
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
        assert!(repository.index() == repository.fresh_index());

        // An index without its other files is not used.
        fs::remove_file(repository.file(STATE)).expect("the state exists");
        assert!(!repository.own().is_complete());
        assert_eq!(repository.run(), all);

        // A file that is too large is not read, and names from it are open.
        let large = "loose()\n".repeat(300_000);
        repository.write("one.toy", &large);
        let left = files - 1;
        assert_eq!(repository.run(), format!("files={left} read=0 resolved=1"));
        assert!(repository.index() == repository.fresh_index());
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
            for at in [bytes.len() / 2, bytes.len() - 20] {
                let mut damaged = bytes.clone();
                damaged[at] ^= 1;
                for (name, bytes) in &intact {
                    fs::write(repository.file(name), bytes).expect("the file is writable");
                }
                fs::write(repository.file(name), damaged).expect("the file is writable");

                if *name == INDEX {
                    let mut index = fs::File::open(repository.file(INDEX)).expect("an index");
                    assert!(!repository.own().is_intact(&mut index));
                }
                repository.write("app.toy", &format!("start{at}()\n"));
                repository.run();
                assert!(repository.index() == repository.fresh_index(), "{name}");
            }
        }

        let index = repository.index();
        fs::write(repository.file(INDEX), &index[..index.len() / 2]).expect("it is writable");
        assert!(!repository.own().is_complete());
        repository.run();
        assert!(repository.index() == index);

        let mut damaged = index.clone();
        damaged[index.len() / 2] ^= 1;
        fs::write(repository.file(INDEX), damaged).expect("it is writable");
        let discarded = repository.own().discard_if_damaged();
        discarded.expect("the index should be discarded");
        assert!(!repository.is_current());
        repository.run();
        assert!(repository.index() == index);
        let kept = repository.own().discard_if_damaged();
        kept.expect("the index should be looked at");
        assert!(repository.is_current());
    }

    #[test]
    fn a_resolver_that_panics_does_so_once_for_the_same_sources() {
        let repository = Repository::new("panic");
        repository.run();
        let index = repository.index();
        for (number, threads) in [1, 4].into_iter().enumerate() {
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

            // Nobody would find this if it panicked again.
            let note = repository.file(PANIC);
            let mut text = fs::read_to_string(&note).expect("there should be a note");
            text.push_str(" (from the note)");
            fs::write(&note, text).expect("the note is writable");
            assert_eq!(failure(), Err(format!("{first} (from the note)")));

            repository.write("one.toy", &format!("type One\n  two : One\n{line}"));
            repository.run();
            assert!(!note.exists());
            assert!(repository.index() == repository.fresh_index());
            repository.write("one.toy", "type One\n  two : One\n");
            repository.run();
            assert!(repository.index() == index);
        }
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
        // What a generator of Frigg writes is about its language, whatever it says.
        repository.write(".frigg/scip/rust.scip", "");
        assert!(!repository.own().is_unwanted());
        // It has no document for a manifest.
        repository.write(".frigg/scip/other.json", &index_of("shop.project"));
        assert!(!repository.own().is_unwanted());
        repository.write(".frigg/scip/other.json", &index_of("app.toy"));
        assert!(repository.own().is_unwanted());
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
            // What the link leads to is right, so only the link itself can be the reason.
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
