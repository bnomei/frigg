//! Manifest freshness validation and watch-time reuse of validated digest snapshots.
//!
//! Rebuilds lightweight metadata digests for candidate paths and caches validated snapshots so
//! hybrid search can trust manifest-backed universes without repeating full content walks.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs::Metadata;
use std::hash::BuildHasher;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

use rayon::prelude::*;
use rustc_hash::FxBuildHasher;

use crate::domain::{FriggError, FriggResult};
use crate::embeddings::provider_factory::canonical_provider_model;
use crate::indexer::{
    FileMetadataDigest, FileState, IndexPlan, IndexSummary, ManifestBuildDiagnostic,
    ManifestBuilder, ManifestDiagnosticKind, stream_file_blake3_digest,
};
use crate::languages::semantic_chunk_language_for_path;
use crate::searcher::Moment;
use crate::settings::SemanticRuntimeConfig;
use crate::storage::{ManifestEntry, RepositoryManifestSnapshot, Storage, with_open_connections};
use crate::workspace_file;

#[cfg(test)]
pub(crate) fn system_time_to_unix_nanos(system_time: SystemTime) -> Option<u64> {
    system_time
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|duration| u64::try_from(duration.as_nanos()).ok())
}

/// The files of a repository as one walk found them.
#[derive(Debug)]
pub(crate) struct LiveFiles {
    pub entries: Arc<Vec<FileMetadataDigest>>,
    pub diagnostics: Vec<ManifestBuildDiagnostic>,
    /// The state in which the walk found each of `entries`. An index run does not know it.
    pub states: Option<Vec<Option<FileState>>>,
    /// From before the walk.
    pub listed_at: Moment,
    listed_at_seconds: i64,
    number: u64,
}

/// What one request has found out about the files of a repository. The rest is by repository id.
#[derive(Default)]
struct FileChecks {
    files: Option<Arc<LiveFiles>>,
    latest: BTreeMap<String, Arc<RepositoryManifestSnapshot>>,
    /// Whether the files have the names, sizes and dates of `latest`.
    matches_latest: BTreeMap<String, bool>,
    checked: BTreeMap<String, Option<Arc<CheckedManifest>>>,
}

impl LiveFiles {
    /// The files that an index run has just found in `root`.
    ///
    /// Returns `None` if its list is not the one that [`live_files`] would make: files that nobody
    /// could read are missing in it, and it can have another path for the same directory.
    pub(crate) fn of_index(plan: &IndexPlan, root: &Path) -> Option<Arc<Self>> {
        let files = &plan.current_manifest;
        if plan.diagnostics.count_by_kind(ManifestDiagnosticKind::Read) > 0
            || !files.iter().all(|file| file.path.starts_with(root))
        {
            return None;
        }
        let entries = files.iter().map(|file| FileMetadataDigest {
            path: file.path.clone(),
            size_bytes: file.size_bytes,
            mtime_ns: file.mtime_ns,
        });
        Some(Arc::new(Self {
            entries: Arc::new(entries.collect()),
            diagnostics: plan.diagnostics.entries.clone(),
            states: None,
            listed_at: Moment::now(),
            listed_at_seconds: seconds_now(),
            // Older than any other list.
            number: 0,
        }))
    }

    /// The state of a file, if every later change gives it another one. It does not if the last change
    /// is very recent.
    fn settled_state_of(&self, place: usize) -> Option<FileState> {
        let state = match &self.states {
            Some(states) => states[place],
            None => FileState::of(&self.entries[place].path.metadata().ok()?),
        };
        state.filter(|state| self.is_settled(state))
    }

    fn is_settled(&self, state: &FileState) -> bool {
        state.changed.0 < self.listed_at_seconds - 2
    }

    /// The files that can still change without getting another state.
    pub(crate) fn unsettled_files(&self) -> impl Iterator<Item = &Path> {
        let states = self.states.iter().flatten();
        let files = self.entries.iter().zip(states);
        files
            .filter(|(_, state)| state.as_ref().is_some_and(|state| !self.is_settled(state)))
            .map(|(file, _)| file.path.as_path())
    }

    /// Differs if a file changed, also one that kept its size and date.
    pub(crate) fn states_hash(&self) -> u64 {
        FxBuildHasher.hash_one(&self.states)
    }
}

type RequestChecks = Arc<Mutex<BTreeMap<PathBuf, FileChecks>>>;

tokio::task_local! {
    static REQUEST_CHECKS: RequestChecks;
}

/// Runs a request that lists and checks the files of each repository once. The next request does
/// it again, so it sees every edit made before it. Not for requests that index in the middle.
pub(crate) async fn sharing_file_checks<F: Future>(request: F) -> F::Output {
    REQUEST_CHECKS
        .scope(RequestChecks::default(), request)
        .await
}

/// Makes `task` share the checks of the current request on another thread too.
pub(crate) fn with_file_checks_of_request<T>(task: impl FnOnce() -> T) -> impl FnOnce() -> T {
    let checks = REQUEST_CHECKS.try_with(Arc::clone);
    move || match checks {
        Ok(checks) => REQUEST_CHECKS.sync_scope(checks, || with_open_connections(task)),
        Err(_) => task(),
    }
}

/// Runs a task that takes `files` for the files of `root`. Without them it lists them once itself.
pub(crate) fn with_listed_files<T>(
    root: &Path,
    files: Option<Arc<LiveFiles>>,
    task: impl FnOnce() -> T,
) -> T {
    let checks = FileChecks {
        files,
        ..FileChecks::default()
    };
    let checks = BTreeMap::from([(root.to_path_buf(), checks)]);
    REQUEST_CHECKS.sync_scope(Arc::new(Mutex::new(checks)), task)
}

/// Returns `None` outside of a request.
fn in_request<T>(root: &Path, use_checks: impl FnOnce(&mut FileChecks) -> T) -> Option<T> {
    let use_locked = |checks: &RequestChecks| {
        let mut checks = checks.lock().unwrap_or_else(PoisonError::into_inner);
        use_checks(checks.entry(root.to_path_buf()).or_default())
    };
    REQUEST_CHECKS.try_with(use_locked).ok()
}

/// Makes the current request list and check the files of `root` again.
pub(crate) fn forget_file_checks(root: &Path) {
    in_request(root, |checks| *checks = FileChecks::default());
}

/// Lists the files of `root`, unless the current request has done so before.
pub(crate) fn live_files(root: &Path) -> FriggResult<Arc<LiveFiles>> {
    in_request(root, |checks| match &checks.files {
        Some(files) => Ok(Arc::clone(files)),
        None => Ok(Arc::clone(checks.files.insert(walk_live_files(root)?))),
    })
    .unwrap_or_else(|| walk_live_files(root))
}

fn walk_live_files(root: &Path) -> FriggResult<Arc<LiveFiles>> {
    let number = next_list_number();
    let (listed_at, listed_at_seconds) = (Moment::now(), seconds_now());
    let (output, states) = ManifestBuilder::default().build_metadata_with_states(root)?;
    Ok(Arc::new(LiveFiles {
        entries: Arc::new(output.entries),
        diagnostics: output.diagnostics,
        states: Some(states),
        listed_at,
        listed_at_seconds,
        number,
    }))
}

/// The files of `root` as the current request listed them, if it has done so.
pub(crate) fn list_of_request(root: &Path) -> Option<Arc<LiveFiles>> {
    in_request(root, |checks| checks.files.clone()).flatten()
}

/// The list of the current request, if it has made one with the files of `files`: `files` comes from
/// that list, or the request has checked it against the list.
pub(crate) fn live_files_in_request(
    root: &Path,
    files: &Arc<Vec<FileMetadataDigest>>,
) -> Option<Arc<LiveFiles>> {
    in_request(root, |checks| {
        let live = checks.files.as_ref()?;
        let mut checked = checks.checked.values().flatten();
        let is_checked = checked.any(|checked| Arc::ptr_eq(&checked.files, files));
        (is_checked || Arc::ptr_eq(&live.entries, files)).then(|| Arc::clone(live))
    })
    .flatten()
}

/// Orders the lists of all requests. The list that [`live_files`] returns next has every edit made
/// before this number was given out for the first time.
pub(crate) fn live_files_number(root: &Path) -> u64 {
    in_request(root, |checks| Some(checks.files.as_ref()?.number))
        .flatten()
        .unwrap_or_else(next_list_number)
}

/// Loads the latest snapshot, unless the current request has done so before.
fn latest_manifest(
    storage: &Storage,
    repository_id: &str,
    root: &Path,
) -> FriggResult<Option<Arc<RepositoryManifestSnapshot>>> {
    let loaded = in_request(root, |checks| checks.latest.get(repository_id).cloned());
    if let Some(Some(snapshot)) = loaded {
        return Ok(Some(snapshot));
    }
    let snapshot = storage.load_latest_manifest_for_repository(repository_id)?;
    let snapshot = snapshot.map(Arc::new);
    if let Some(snapshot) = &snapshot {
        in_request(root, |checks| {
            let snapshot = Arc::clone(snapshot);
            checks.latest.insert(repository_id.to_owned(), snapshot)
        });
    }
    Ok(snapshot)
}

fn next_list_number() -> u64 {
    static LAST: AtomicU64 = AtomicU64::new(0);
    LAST.fetch_add(1, Ordering::Relaxed) + 1
}

/// Compares the live files of `root` and returns digests only when they still match the snapshot.
pub(crate) fn validate_manifest_digests_for_root(
    root: &Path,
    file_digests: &[FileMetadataDigest],
) -> Option<Vec<FileMetadataDigest>> {
    let live = live_files(root).ok()?;
    validate_manifest_digests_against_live_files(root, file_digests, &live)
}

fn validate_manifest_digests_against_live_files(
    root: &Path,
    file_digests: &[FileMetadataDigest],
    live: &LiveFiles,
) -> Option<Vec<FileMetadataDigest>> {
    let snapshot_digests = normalized_manifest_digests_for_root(root, file_digests)?;
    places_in_live_files(root, &snapshot_digests, live)?;
    Some(snapshot_digests)
}

fn normalized_manifest_digests_for_root(
    root: &Path,
    file_digests: &[FileMetadataDigest],
) -> Option<Vec<FileMetadataDigest>> {
    let mut normalized = Vec::with_capacity(file_digests.len());
    for digest in file_digests {
        let path = normalize_manifest_path_for_root(root, &digest.path)?;
        normalized.push(FileMetadataDigest {
            path,
            size_bytes: digest.size_bytes,
            mtime_ns: digest.mtime_ns,
        });
    }
    normalized.sort_by(file_metadata_digest_order);
    Some(normalized)
}

type SharedFiles = Arc<Vec<FileMetadataDigest>>;

/// A manifest snapshot whose files have the recorded names, sizes, dates and contents.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct CheckedManifest {
    snapshot_id: String,
    digests: Arc<Vec<FileMetadataDigest>>,
    /// Content hash of each file of `digests`, and the state in which it was read.
    contents: Vec<(String, Option<FileState>)>,
    /// The files of `digests` and those that nobody can read. An index run leaves the latter out, but
    /// whoever searches has to know that they are there.
    files: SharedFiles,
}

impl CheckedManifest {
    /// Takes over the files of an index run that read all files which differ from `last`.
    fn from_index_run(root: &Path, run: &IndexSummary, last: Option<&Self>) -> Option<Self> {
        let digests = run
            .files
            .iter()
            .map(|file| {
                Some(FileMetadataDigest {
                    path: normalize_manifest_path_for_root(root, &file.path)?,
                    size_bytes: file.size_bytes,
                    mtime_ns: file.mtime_ns,
                })
            })
            .collect::<Option<Vec<_>>>()?;
        // The run does not have all files then, so the next question has to list them.
        let mut diagnostics = run.diagnostics.entries.iter();
        if diagnostics.any(|diagnostic| diagnostic.kind != ManifestDiagnosticKind::Parse) {
            return None;
        }
        let contents = digests
            .iter()
            .zip(run.files.iter())
            .map(|(digest, file)| {
                last.and_then(|last| last.contents_of(&digest.path))
                    .filter(|(hash, _)| *hash == file.hash_blake3_hex)
                    .cloned()
                    .unwrap_or_else(|| (file.hash_blake3_hex.clone(), None))
            })
            .collect();
        let digests = Arc::new(digests);
        Some(Self {
            snapshot_id: run.snapshot_id.clone(),
            files: Arc::clone(&digests),
            digests,
            contents,
        })
    }

    fn contents_of(&self, path: &Path) -> Option<&(String, Option<FileState>)> {
        let index = self
            .digests
            .binary_search_by(|checked| checked.path.as_path().cmp(path))
            .ok()?;
        Some(&self.contents[index])
    }

    fn covers(&self, digest: &FileMetadataDigest, contents: &(String, Option<FileState>)) -> bool {
        contents.1.is_some() && self.contents_of(&digest.path) == Some(contents)
    }
}

/// When a file last changed in any way, in seconds and nanoseconds. Programs can set a modification
/// time back, but not this one. Other systems than Unix only have the modification time.
pub(crate) fn last_change(path: &Path) -> Option<(i64, i64)> {
    change_time(&path.metadata().ok()?)
}

#[cfg(unix)]
pub(crate) fn change_time(found: &Metadata) -> Option<(i64, i64)> {
    use std::os::unix::fs::MetadataExt;
    Some((found.ctime(), found.ctime_nsec()))
}

#[cfg(not(unix))]
pub(crate) fn change_time(found: &Metadata) -> Option<(i64, i64)> {
    let modified = found.modified().ok()?;
    let modified = modified.duration_since(UNIX_EPOCH).ok()?;
    Some((modified.as_secs() as i64, modified.subsec_nanos().into()))
}

/// Checks the live files of `root` against a snapshot. Files are read only once their names, sizes
/// and dates all match, and only those that did not stay as they were since `checked` or since
/// `checked_at_ns`, the time of the hashes in the snapshot.
fn check_manifest_snapshot(
    root: &Path,
    snapshot: &RepositoryManifestSnapshot,
    checked: Option<&CheckedManifest>,
    checked_at_ns: Option<u64>,
) -> Option<CheckedManifest> {
    let mut stored = snapshot
        .entries
        .iter()
        .map(|entry| {
            let digest = FileMetadataDigest {
                path: normalize_manifest_path_for_root(root, Path::new(&entry.path))?,
                size_bytes: entry.size_bytes,
                mtime_ns: entry.mtime_ns,
            };
            Some((digest, entry.sha256.clone()))
        })
        .collect::<Option<Vec<_>>>()?;
    stored.sort_by(|left, right| file_metadata_digest_order(&left.0, &right.0));
    let (digests, hashes): (Vec<_>, Vec<_>) = stored.into_iter().unzip();
    let digests = Arc::new(digests);

    // Looked up before the contents, so a later write always shows up as another state.
    let (states, files) = settled_states_of_live_files(root, &digests)?;
    let contents = digests
        .par_iter()
        .zip(hashes)
        .zip(states)
        .map(|((digest, hash), state)| {
            let contents = (hash, state);
            let is_unchanged =
                |state: FileState| checked_at_ns.is_some_and(|time| state.is_unchanged_since(time));
            let current = contents.1.is_some_and(is_unchanged)
                || checked.is_some_and(|checked| checked.covers(digest, &contents))
                || stream_file_blake3_digest(root, &digest.path)
                    .is_ok_and(|(_, hash)| hash == contents.0);
            current.then_some(contents)
        })
        .collect::<Option<Vec<_>>>()?;
    Some(CheckedManifest {
        snapshot_id: snapshot.snapshot_id.clone(),
        digests,
        contents,
        files,
    })
}

/// Checks the live files of `root` against the snapshot that `last` has checked. Returns `last` itself
/// if no file has changed since, and the same files cannot be read.
fn check_manifest_again(root: &Path, last: &Arc<CheckedManifest>) -> Option<Arc<CheckedManifest>> {
    // Looked up before the contents, so a later write always shows up as another state.
    let (states, files) = settled_states_of_live_files(root, &last.digests)?;
    let checked = last.digests.par_iter().zip(&last.contents);
    let is_current = checked
        .zip(&states)
        .all(|((digest, (hash, known)), state)| {
            (state.is_some() && state == known)
                || stream_file_blake3_digest(root, &digest.path)
                    .is_ok_and(|(_, found)| found == *hash)
        });
    if !is_current {
        return None;
    }
    let contents = last.contents.iter().zip(states);
    if last.files == files && contents.clone().all(|((_, known), state)| *known == state) {
        return Some(Arc::clone(last));
    }
    Some(Arc::new(CheckedManifest {
        snapshot_id: last.snapshot_id.clone(),
        digests: Arc::clone(&last.digests),
        contents: contents
            .map(|((hash, _), state)| (hash.clone(), state))
            .collect(),
        files,
    }))
}

/// The state of each file of `digests`, and the files together with those that nobody can read. Index
/// runs skip the latter, so a snapshot can lack them.
///
/// Returns `None` if the other live files of `root` have other names, sizes or dates than `digests`.
fn settled_states_of_live_files(
    root: &Path,
    digests: &SharedFiles,
) -> Option<(Vec<Option<FileState>>, SharedFiles)> {
    let live = live_files(root).ok()?;
    let places = places_in_live_files(root, digests, &live)?;
    let has_all = places.len() == live.entries.len();
    let files = if has_all { digests } else { &live.entries };
    let state_of = |place| live.settled_state_of(place);
    let states = places.into_par_iter().map(state_of).collect();
    Some((states, Arc::clone(files)))
}

/// Where each file of `digests` is in the list of `live` files, or `None` if those have other names,
/// sizes or dates. Indexing leaves out new files that it cannot read, so a snapshot can lack those.
fn places_in_live_files(
    root: &Path,
    digests: &[FileMetadataDigest],
    live: &LiveFiles,
) -> Option<Vec<usize>> {
    let mut places = Vec::with_capacity(digests.len());
    for (place, file) in live.entries.iter().enumerate() {
        match digests.get(places.len()) {
            Some(digest) if digest == file => places.push(place),
            _ if can_be_read(root, &file.path) => return None,
            _ => {}
        }
    }
    let is_complete = places.len() == digests.len()
        && !manifest_diagnostics_invalidate_snapshot(root, digests, &live.diagnostics);
    is_complete.then_some(places)
}

fn can_be_read(root: &Path, path: &Path) -> bool {
    let file = workspace_file::open(root, path);
    file.and_then(|mut file| file.read(&mut [0])).is_ok()
}

fn seconds_now() -> i64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    now.map_or(0, |now| now.as_secs() as i64)
}

fn manifest_diagnostics_invalidate_snapshot(
    root: &Path,
    snapshot_digests: &[FileMetadataDigest],
    diagnostics: &[ManifestBuildDiagnostic],
) -> bool {
    if diagnostics.is_empty() {
        return false;
    }

    let snapshot_paths = snapshot_digests
        .iter()
        .map(|digest| digest.path.clone())
        .collect::<BTreeSet<_>>();
    diagnostics.iter().any(|diagnostic| {
        let Some(path) = diagnostic.path.as_deref() else {
            return true;
        };
        let Some(path) = normalize_manifest_path_for_root(root, path) else {
            return true;
        };
        snapshot_paths.contains(&path)
    })
}

fn normalize_manifest_path_for_root(root: &Path, path: &Path) -> Option<PathBuf> {
    let normalized = if path.is_absolute() {
        path.to_path_buf()
    } else {
        root.join(path)
    };
    normalized.starts_with(root).then_some(normalized)
}

fn file_metadata_digest_order(
    left: &FileMetadataDigest,
    right: &FileMetadataDigest,
) -> std::cmp::Ordering {
    left.path
        .cmp(&right.path)
        .then(left.size_bytes.cmp(&right.size_bytes))
        .then(left.mtime_ns.cmp(&right.mtime_ns))
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum ValidatedManifestCandidateCacheState {
    /// The live files must be checked again.
    #[default]
    Unchecked,
    Dirty,
    Ready,
}

#[derive(Debug, Default)]
struct ValidatedManifestCandidateCacheEntry {
    state: ValidatedManifestCandidateCacheState,
    /// Whether a watcher marks the root dirty when a file changes.
    watched: bool,
    /// Last check that succeeded. The next one reads only files that changed after it.
    checked: Option<Arc<CheckedManifest>>,
    /// Whether the watcher has reported every change since `checked`.
    changes_reported: bool,
    read_files: Arc<ReadFiles>,
}

/// State and content hash of the files that the last question read to compare them with a snapshot.
type ReadFiles = HashMap<PathBuf, (FileState, String)>;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct ValidatedManifestCandidateCacheKey {
    root: PathBuf,
}

/// Cache hit/miss counters for validated manifest digest reuse.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct ValidatedManifestCandidateCacheStats {
    pub hits: usize,
    pub misses: usize,
    pub dirty_bypasses: usize,
}

/// Outcome of a validated manifest digest cache lookup for a workspace root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ValidatedManifestCandidateCacheLookup {
    Hit(Arc<CheckedManifest>),
    Miss,
    Dirty,
    /// Nobody reports changes, so every lookup must check the live files.
    Unwatched,
}

/// In-memory cache of manifest digests validated against the live workspace root.
#[derive(Debug, Default)]
pub struct ValidatedManifestCandidateCache {
    entries: BTreeMap<ValidatedManifestCandidateCacheKey, ValidatedManifestCandidateCacheEntry>,
    stats: ValidatedManifestCandidateCacheStats,
}

impl ValidatedManifestCandidateCache {
    pub(crate) fn lookup(
        &mut self,
        root: &Path,
        snapshot_id: &str,
    ) -> ValidatedManifestCandidateCacheLookup {
        let entry = self.entries.get(&Self::cache_key(root));
        if !entry.is_some_and(|entry| entry.watched) {
            self.stats.misses += 1;
            return ValidatedManifestCandidateCacheLookup::Unwatched;
        }
        if let Some(checked) = self.trusted(root, snapshot_id) {
            self.stats.hits += 1;
            ValidatedManifestCandidateCacheLookup::Hit(checked)
        } else if self.bypass_if_dirty_root(root) {
            ValidatedManifestCandidateCacheLookup::Dirty
        } else {
            self.set_state(root, ValidatedManifestCandidateCacheState::Unchecked);
            self.stats.misses += 1;
            ValidatedManifestCandidateCacheLookup::Miss
        }
    }

    fn last_checked(&self, root: &Path) -> Option<Arc<CheckedManifest>> {
        self.entries.get(&Self::cache_key(root))?.checked.clone()
    }

    fn store_checked(&mut self, root: &Path, checked: Arc<CheckedManifest>) {
        let entry = self.entries.entry(Self::cache_key(root)).or_default();
        entry.checked = Some(checked);
        entry.changes_reported = false;
        entry.read_files = Arc::default();
    }

    fn read_files(&self, root: &Path) -> Arc<ReadFiles> {
        let entry = self.entries.get(&Self::cache_key(root));
        entry.map_or_else(Arc::default, |entry| Arc::clone(&entry.read_files))
    }

    fn store_read_files(&mut self, root: &Path, files: ReadFiles) {
        let entry = self.entries.entry(Self::cache_key(root)).or_default();
        entry.read_files = Arc::new(files);
    }

    /// Lets later lookups use the last check without looking at the live files.
    fn trust_checked(&mut self, root: &Path) {
        if !self.is_dirty_root(root) {
            let entry = self.entries.entry(Self::cache_key(root)).or_default();
            entry.state = ValidatedManifestCandidateCacheState::Ready;
            entry.changes_reported = true;
        }
    }

    /// Takes over the files that an index run of the watcher found. Later lookups use them without
    /// looking at the live files, unless some have `changed_since` the run began.
    pub(crate) fn end_index_run(&mut self, root: &Path, run: &IndexSummary, changed_since: bool) {
        self.set_state(
            root,
            if changed_since {
                ValidatedManifestCandidateCacheState::Dirty
            } else {
                ValidatedManifestCandidateCacheState::Unchecked
            },
        );
        let entry = self.entries.entry(Self::cache_key(root)).or_default();
        // The hashes of the new snapshot are newer.
        entry.read_files = Arc::default();
        // The run took over the files that nobody reported from the snapshot before it, without
        // reading them. So that one must have been checked, unless there was none.
        let previous = run.previous_snapshot_id.as_ref();
        let last = entry
            .checked
            .as_deref()
            .filter(|last| entry.changes_reported && Some(&last.snapshot_id) == previous);
        if previous.is_some() && last.is_none() {
            return;
        }
        if let Some(checked) = CheckedManifest::from_index_run(root, run, last) {
            entry.checked = Some(Arc::new(checked));
            entry.changes_reported = true;
            if !changed_since {
                entry.state = ValidatedManifestCandidateCacheState::Ready;
            }
        }
    }

    /// The last check, if it is one of `snapshot_id` and still counts.
    fn trusted(&self, root: &Path, snapshot_id: &str) -> Option<Arc<CheckedManifest>> {
        let entry = self.entries.get(&Self::cache_key(root))?;
        let ready = entry.watched && entry.state == ValidatedManifestCandidateCacheState::Ready;
        let checked = entry.checked.as_ref()?;
        (ready && checked.snapshot_id == snapshot_id).then(|| Arc::clone(checked))
    }

    /// Tells whether changes to the files of `root` mark it dirty from now on. What was checked
    /// before says nothing about changes that nobody reported.
    pub(crate) fn set_watched(&mut self, root: &Path, watched: bool) {
        let entry = self.entries.entry(Self::cache_key(root)).or_default();
        entry.watched = watched;
        entry.changes_reported = false;
        entry.state = ValidatedManifestCandidateCacheState::Unchecked;
    }

    pub(crate) fn invalidate_root(&mut self, root: &Path) {
        self.set_state(root, ValidatedManifestCandidateCacheState::Unchecked);
    }

    /// Forgets the last check. Only the watcher itself knows whether it still watches `root` and
    /// whether files have changed since the last index run.
    pub(crate) fn forget_root(&mut self, root: &Path) {
        if let Some(entry) = self.entries.get_mut(&Self::cache_key(root)) {
            entry.checked = None;
        }
    }

    pub(crate) fn mark_dirty_root(&mut self, root: &Path) {
        self.set_state(root, ValidatedManifestCandidateCacheState::Dirty);
    }

    /// Some changes were not reported. A file that the next index run takes for unchanged can be
    /// among them.
    pub(crate) fn mark_changes_lost(&mut self, root: &Path) {
        self.mark_dirty_root(root);
        let entry = self.entries.entry(Self::cache_key(root)).or_default();
        entry.changes_reported = false;
    }

    fn set_state(&mut self, root: &Path, state: ValidatedManifestCandidateCacheState) {
        self.entries.entry(Self::cache_key(root)).or_default().state = state;
    }

    pub(crate) fn is_dirty_root(&self, root: &Path) -> bool {
        self.entries
            .get(&Self::cache_key(root))
            .is_some_and(|entry| entry.state == ValidatedManifestCandidateCacheState::Dirty)
    }

    pub(crate) fn bypass_if_dirty_root(&mut self, root: &Path) -> bool {
        if self.is_dirty_root(root) {
            self.stats.dirty_bypasses += 1;
            true
        } else {
            false
        }
    }

    fn cache_key(root: &Path) -> ValidatedManifestCandidateCacheKey {
        ValidatedManifestCandidateCacheKey {
            root: root.to_path_buf(),
        }
    }

    #[cfg(test)]
    pub(crate) fn stats(&self) -> ValidatedManifestCandidateCacheStats {
        self.stats
    }

    #[cfg(test)]
    pub(crate) fn mark_ready_root(&mut self, root: &Path) {
        self.set_state(root, ValidatedManifestCandidateCacheState::Ready);
    }

    #[cfg(test)]
    pub(crate) fn is_ready_root(&self, root: &Path) -> bool {
        self.entries
            .get(&Self::cache_key(root))
            .is_some_and(|entry| entry.state == ValidatedManifestCandidateCacheState::Ready)
    }
}

/// Manifest snapshot whose digests were confirmed against the live workspace files.
#[derive(Debug, Clone)]
pub(crate) struct ValidatedManifestSnapshot {
    pub snapshot_id: String,
    /// Also has the files that nobody can read, which the snapshot lacks.
    pub files: SharedFiles,
}

impl From<&CheckedManifest> for ValidatedManifestSnapshot {
    fn from(checked: &CheckedManifest) -> Self {
        Self {
            snapshot_id: checked.snapshot_id.clone(),
            files: Arc::clone(&checked.files),
        }
    }
}

type SharedValidatedManifestCandidateCache = Arc<RwLock<ValidatedManifestCandidateCache>>;

/// Returns the latest snapshot when the live files still match it. While a watcher reports changes,
/// a snapshot in `cache` counts as checked until its root is marked dirty or a newer snapshot is
/// stored. Without a watcher, every call looks at the live files.
pub(crate) fn latest_validated_manifest_snapshot(
    storage: &Storage,
    repository_id: &str,
    root: &Path,
    cache: &SharedValidatedManifestCandidateCache,
) -> FriggResult<Option<ValidatedManifestSnapshot>> {
    if cache
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .bypass_if_dirty_root(root)
    {
        return Ok(None);
    }
    let Some(snapshot_id) = storage.load_latest_manifest_snapshot_id(repository_id)? else {
        return Ok(None);
    };
    let lookup = cache
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .lookup(root, &snapshot_id);
    let watched = match lookup {
        ValidatedManifestCandidateCacheLookup::Hit(checked) => return Ok(Some((&*checked).into())),
        ValidatedManifestCandidateCacheLookup::Dirty => return Ok(None),
        ValidatedManifestCandidateCacheLookup::Miss => true,
        ValidatedManifestCandidateCacheLookup::Unwatched => false,
    };

    let checked = check_latest_manifest(storage, repository_id, &snapshot_id, root, cache)?;
    if watched && checked.is_some() {
        cache
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .trust_checked(root);
    }
    Ok(checked.map(|checked| (&*checked).into()))
}

/// Like [`latest_validated_manifest_snapshot`], but looks at the live files of watched roots too.
pub(crate) fn recheck_latest_manifest_snapshot(
    storage: &Storage,
    repository_id: &str,
    root: &Path,
    cache: &SharedValidatedManifestCandidateCache,
) -> FriggResult<Option<ValidatedManifestSnapshot>> {
    let Some(snapshot_id) = storage.load_latest_manifest_snapshot_id(repository_id)? else {
        return Ok(None);
    };
    let checked = check_latest_manifest(storage, repository_id, &snapshot_id, root, cache)?;
    Ok(checked.map(|checked| (&*checked).into()))
}

/// `snapshot_id` is the latest one.
fn check_latest_manifest(
    storage: &Storage,
    repository_id: &str,
    snapshot_id: &str,
    root: &Path,
    cache: &SharedValidatedManifestCandidateCache,
) -> FriggResult<Option<Arc<CheckedManifest>>> {
    let checked = in_request(root, |checks| checks.checked.get(repository_id).cloned());
    if let Some(Some(checked)) = checked {
        return Ok(checked);
    }
    let last_checked = cache
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .last_checked(root);
    let checked = match last_checked {
        Some(last) if last.snapshot_id == snapshot_id => check_manifest_again(root, &last),
        last => {
            let Some(snapshot) = latest_manifest(storage, repository_id, root)? else {
                return Ok(None);
            };
            let session = storage.open_session()?;
            let checked_at_ns = session.load_files_checked_at(&snapshot.snapshot_id)?;
            check_manifest_snapshot(root, &snapshot, last.as_deref(), checked_at_ns).map(Arc::new)
        }
    };
    in_request(root, |checks| {
        let checked = checked.clone();
        checks.checked.insert(repository_id.to_owned(), checked)
    });
    if let Some(checked) = &checked {
        cache
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .store_checked(root, Arc::clone(checked));
    }
    Ok(checked)
}

/// The files of a repository as they are now and how they differ from a snapshot.
pub(crate) struct ChangesSinceSnapshot {
    /// Every file of the repository as it is now.
    pub files: SharedFiles,
    /// Which of `files` are new and cannot be read, by their place. Indexing leaves those out.
    pub not_readable: BTreeSet<usize>,
    /// New files and files with other content, with the hash of what they contain now. A file with
    /// a new date but the same bytes is not one.
    pub changed: Vec<(PathBuf, String)>,
    /// Whether files were added or removed, apart from those that are `not_readable`.
    pub other_files: bool,
}

impl ChangesSinceSnapshot {
    pub(crate) fn is_empty(&self) -> bool {
        self.changed.is_empty() && !self.other_files
    }
}

/// A file of a snapshot, its content hash, and the state in which this process read it.
type StoredFile<'a> = (&'a FileMetadataDigest, &'a str, Option<FileState>);

/// Compare a snapshot with the files on disk. Returns `None` when the files cannot all be listed, or
/// the snapshot has none, as after another process deleted it.
pub(crate) fn changes_since_snapshot(
    storage: &Storage,
    snapshot_id: &str,
    root: &Path,
    cache: &SharedValidatedManifestCandidateCache,
) -> FriggResult<Option<ChangesSinceSnapshot>> {
    let session = storage.open_session()?;
    let checked_at_ns = session.load_files_checked_at(snapshot_id)?;
    if let Some(checked) = last_check_of(cache, root, snapshot_id) {
        let stored = checked.digests.iter().zip(&checked.contents);
        let stored = stored.map(|(digest, (hash, state))| (digest, hash.as_str(), *state));
        return changes_since(root, stored, checked_at_ns, cache);
    }
    let known = in_request(root, |checks| {
        let mut latest = checks.latest.values();
        let known = latest.find(|latest| latest.snapshot_id == snapshot_id);
        known.cloned()
    })
    .flatten();
    let loaded;
    let entries = match &known {
        Some(latest) => &latest.entries,
        None => {
            loaded = session.load_manifest_for_snapshot(snapshot_id)?;
            let Some(loaded) = &loaded else {
                return Ok(None);
            };
            loaded
        }
    };
    let stored = entries.iter().filter_map(|entry| {
        let digest = FileMetadataDigest {
            path: normalize_manifest_path_for_root(root, Path::new(&entry.path))?,
            size_bytes: entry.size_bytes,
            mtime_ns: entry.mtime_ns,
        };
        Some((digest, entry.sha256.as_str()))
    });
    let mut stored = stored.collect::<Vec<_>>();
    stored.sort_by(|left, right| file_metadata_digest_order(&left.0, &right.0));
    let stored = stored.iter().map(|(digest, hash)| (digest, *hash, None));
    changes_since(root, stored, checked_at_ns, cache)
}

/// `stored` has the files of a snapshot in the order of their paths. A file can be replaced by another
/// one of the same size and date. So those that have changed in any way since `checked_at_ns` are read,
/// and `cache` keeps what they contain for the next question.
fn changes_since<'a>(
    root: &Path,
    stored: impl ExactSizeIterator<Item = StoredFile<'a>>,
    checked_at_ns: Option<u64>,
    cache: &SharedValidatedManifestCandidateCache,
) -> FriggResult<Option<ChangesSinceSnapshot>> {
    let live = live_files(root)?;
    let stored_count = stored.len();
    if stored_count == 0 || !live.diagnostics.is_empty() {
        return Ok(None);
    }
    let known = cache
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .read_files(root);
    let mut stored = stored.peekable();
    let stored_file_of = |file: &FileMetadataDigest| {
        while stored
            .next_if(|(digest, ..)| digest.path < file.path)
            .is_some()
        {}
        stored.next_if(|(digest, ..)| digest.path == file.path)
    };
    let stored = live.entries.iter().map(stored_file_of);
    let stored = stored.collect::<Vec<_>>();
    let files = live.entries.par_iter().enumerate();
    let read = files
        .zip(&stored)
        .filter_map(|((place, file), stored)| {
            let state = live.settled_state_of(place);
            let is_unchanged = |known| match state {
                Some(state) => {
                    known == Some(state)
                        || checked_at_ns.is_some_and(|time| state.is_unchanged_since(time))
                }
                None => cfg!(not(unix)),
            };
            if stored.is_some_and(|(digest, _, known)| {
                (digest.size_bytes, digest.mtime_ns) == (file.size_bytes, file.mtime_ns)
                    && is_unchanged(known)
            }) {
                return None;
            }
            let known = known.get(&file.path);
            let hash = match known.filter(|(known, _)| Some(*known) == state) {
                Some((_, hash)) => Cow::Borrowed(hash.as_str()),
                // A file that cannot be read has no hash, so it counts as changed.
                None => stream_file_blake3_digest(root, &file.path)
                    .map(|(_, hash)| Cow::Owned(hash))
                    .unwrap_or_default(),
            };
            Some((place, hash, state))
        })
        .collect::<Vec<_>>();
    let is_known = |hash: &Cow<'_, str>| matches!(hash, Cow::Borrowed(_));
    if read.len() != known.len() || !read.iter().all(|(_, hash, ..)| is_known(hash)) {
        let to_keep = read.iter().filter_map(|(place, hash, state)| {
            let state = (*state).filter(|_| !hash.is_empty())?;
            Some((live.entries[*place].path.clone(), (state, hash.to_string())))
        });
        cache
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .store_read_files(root, to_keep.collect());
    }
    let not_readable = read
        .iter()
        .filter(|(place, hash, _)| hash.is_empty() && stored[*place].is_none())
        .map(|(place, ..)| *place)
        .collect::<BTreeSet<_>>();
    let new_files = stored.iter().filter(|stored| stored.is_none()).count() - not_readable.len();
    let changed = read.into_iter().filter(|(place, hash, _)| {
        !not_readable.contains(place) && stored[*place].map(|(_, hash, _)| hash) != Some(&**hash)
    });
    Ok(Some(ChangesSinceSnapshot {
        other_files: new_files > 0 || live.entries.len() - not_readable.len() != stored_count,
        files: Arc::clone(&live.entries),
        changed: changed
            .map(|(place, hash, _)| (live.entries[place].path.clone(), hash.into_owned()))
            .collect(),
        not_readable,
    }))
}

/// Manifest snapshot freshness relative to the live workspace root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RepositoryManifestFreshness {
    MissingSnapshot,
    StaleSnapshot,
    Ready,
}

/// Semantic corpus freshness for the active provider-model partition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RepositorySemanticFreshness {
    Disabled,
    MissingManifestSnapshot,
    StaleManifestSnapshot,
    NoEligibleEntries,
    MissingForActiveModel,
    Ready,
}

/// Active semantic embedding provider and model for freshness checks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RepositorySemanticTarget {
    /// Canonical provider id matching the active semantic runtime partition.
    pub provider: String,
    /// Embedding model id for the active provider-model corpus.
    pub model: String,
}

/// Combined manifest and semantic freshness snapshot used by watch and MCP refresh.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RepositoryFreshnessStatus {
    pub snapshot_id: Option<String>,
    pub manifest_entry_count: Option<usize>,
    pub manifest: RepositoryManifestFreshness,
    pub semantic: RepositorySemanticFreshness,
    pub semantic_target: Option<RepositorySemanticTarget>,
}

impl RepositoryFreshnessStatus {
    pub(crate) fn should_refresh_watch(&self) -> bool {
        matches!(
            self.manifest,
            RepositoryManifestFreshness::MissingSnapshot
                | RepositoryManifestFreshness::StaleSnapshot
        ) || matches!(
            self.semantic,
            RepositorySemanticFreshness::MissingForActiveModel
        )
    }

    pub(crate) fn watch_reason(&self) -> &'static str {
        match self.manifest {
            RepositoryManifestFreshness::MissingSnapshot => "missing_manifest_snapshot",
            RepositoryManifestFreshness::StaleSnapshot => "stale_manifest_snapshot",
            RepositoryManifestFreshness::Ready => match self.semantic {
                RepositorySemanticFreshness::Disabled => "manifest_valid",
                RepositorySemanticFreshness::MissingManifestSnapshot => "missing_manifest_snapshot",
                RepositorySemanticFreshness::StaleManifestSnapshot => "stale_manifest_snapshot",
                RepositorySemanticFreshness::NoEligibleEntries => {
                    "manifest_valid_no_semantic_eligible_entries"
                }
                RepositorySemanticFreshness::MissingForActiveModel => {
                    "semantic_snapshot_missing_for_active_model"
                }
                RepositorySemanticFreshness::Ready => "manifest_and_semantic_snapshot_valid",
            },
        }
    }
}

pub(crate) fn manifest_digests_from_entries(entries: &[ManifestEntry]) -> Vec<FileMetadataDigest> {
    entries
        .iter()
        .map(|entry| FileMetadataDigest {
            path: entry.path.clone().into(),
            size_bytes: entry.size_bytes,
            mtime_ns: entry.mtime_ns,
        })
        .collect()
}

/// Validate a full repository manifest snapshot against live root metadata.
pub(crate) fn validate_manifest_snapshot_for_root(
    root: &Path,
    snapshot: &RepositoryManifestSnapshot,
) -> Option<Vec<FileMetadataDigest>> {
    let digests = manifest_digests_from_entries(&snapshot.entries);
    validate_manifest_digests_for_root(root, &digests)
}

/// What `cache` knows about a snapshot, even when files have changed since it was checked.
fn last_check_of(
    cache: &SharedValidatedManifestCandidateCache,
    root: &Path,
    snapshot_id: &str,
) -> Option<Arc<CheckedManifest>> {
    let cache = cache.read().unwrap_or_else(PoisonError::into_inner);
    let last = cache.last_checked(root);
    last.filter(|last| last.snapshot_id == snapshot_id)
}

/// Compute manifest and semantic freshness for one repository. Looks at the live files, unless a
/// watcher reports changes and `cache` has a check of the latest snapshot.
pub(crate) fn repository_freshness_status<F>(
    storage: &Storage,
    repository_id: &str,
    root: &Path,
    semantic_runtime: &SemanticRuntimeConfig,
    cache: &SharedValidatedManifestCandidateCache,
    should_ignore_path: F,
) -> FriggResult<RepositoryFreshnessStatus>
where
    F: Fn(&Path) -> bool,
{
    let latest_id = storage.load_latest_manifest_snapshot_id(repository_id)?;
    let checked = latest_id
        .as_deref()
        .and_then(|latest_id| last_check_of(cache, root, latest_id));
    let loaded = match &checked {
        Some(_) => None,
        None => latest_manifest(storage, repository_id, root)?,
    };
    let can_be_embedded =
        |path: &Path| !should_ignore_path(path) && semantic_chunk_language_for_path(path).is_some();
    let matches_live_files = |compare: &dyn Fn() -> bool| {
        let known = in_request(root, |checks| {
            checks.matches_latest.get(repository_id).copied()
        });
        known.flatten().unwrap_or_else(|| {
            let matches = compare();
            in_request(root, |checks| {
                let matches_latest = &mut checks.matches_latest;
                matches_latest.insert(repository_id.to_owned(), matches)
            });
            matches
        })
    };
    let (snapshot_id, file_count, matches) = if let Some(checked) = &checked {
        let trusted = {
            let cache = cache.read().unwrap_or_else(PoisonError::into_inner);
            cache.trusted(root, &checked.snapshot_id).is_some()
        };
        let compare = || {
            live_files(root)
                .is_ok_and(|live| places_in_live_files(root, &checked.digests, &live).is_some())
        };
        (
            checked.snapshot_id.clone(),
            checked.digests.len(),
            trusted || matches_live_files(&compare),
        )
    } else if let Some(snapshot) = &loaded {
        (
            snapshot.snapshot_id.clone(),
            snapshot.entries.len(),
            matches_live_files(&|| validate_manifest_snapshot_for_root(root, snapshot).is_some()),
        )
    } else {
        return Ok(RepositoryFreshnessStatus {
            snapshot_id: None,
            manifest_entry_count: None,
            manifest: RepositoryManifestFreshness::MissingSnapshot,
            semantic: if semantic_runtime.enabled {
                RepositorySemanticFreshness::MissingManifestSnapshot
            } else {
                RepositorySemanticFreshness::Disabled
            },
            semantic_target: None,
        });
    };

    let manifest_entry_count = Some(file_count);
    if !matches {
        return Ok(RepositoryFreshnessStatus {
            snapshot_id: Some(snapshot_id),
            manifest_entry_count,
            manifest: RepositoryManifestFreshness::StaleSnapshot,
            semantic: if semantic_runtime.enabled {
                RepositorySemanticFreshness::StaleManifestSnapshot
            } else {
                RepositorySemanticFreshness::Disabled
            },
            semantic_target: None,
        });
    }

    if !semantic_runtime.enabled {
        return Ok(RepositoryFreshnessStatus {
            snapshot_id: Some(snapshot_id),
            manifest_entry_count,
            manifest: RepositoryManifestFreshness::Ready,
            semantic: RepositorySemanticFreshness::Disabled,
            semantic_target: None,
        });
    }

    semantic_runtime
        .validate()
        .map_err(|err| FriggError::InvalidInput(format!("{err}")))?;
    let provider = semantic_runtime.provider.ok_or_else(|| {
        FriggError::Internal("semantic runtime provider missing after validation".to_owned())
    })?;
    let model = semantic_runtime.normalized_model().ok_or_else(|| {
        FriggError::Internal("semantic runtime model missing after validation".to_owned())
    })?;
    let model = canonical_provider_model(provider, model).map_err(|err| {
        FriggError::InvalidInput(format!("semantic runtime model validation failed: {err}"))
    })?;
    let semantic_target = RepositorySemanticTarget {
        provider: provider.as_str().to_owned(),
        model,
    };

    let has_semantic_eligible_entries = match (&checked, &loaded) {
        (Some(checked), _) => (checked.digests.iter()).any(|file| can_be_embedded(&file.path)),
        (None, Some(snapshot)) => {
            (snapshot.entries.iter()).any(|entry| can_be_embedded(Path::new(&entry.path)))
        }
        (None, None) => false,
    };
    if !has_semantic_eligible_entries {
        return Ok(RepositoryFreshnessStatus {
            snapshot_id: Some(snapshot_id),
            manifest_entry_count,
            manifest: RepositoryManifestFreshness::Ready,
            semantic: RepositorySemanticFreshness::NoEligibleEntries,
            semantic_target: Some(semantic_target),
        });
    }

    let has_rows = storage.has_semantic_embeddings_for_repository_snapshot_model(
        repository_id,
        &snapshot_id,
        &semantic_target.provider,
        &semantic_target.model,
    )?;
    let semantic = if has_rows {
        RepositorySemanticFreshness::Ready
    } else if storage.semantic_index_covers_snapshot(
        repository_id,
        &snapshot_id,
        &semantic_target.provider,
        &semantic_target.model,
    )? {
        // Every eligible file is empty or not valid UTF-8, so another index run would add nothing.
        RepositorySemanticFreshness::NoEligibleEntries
    } else {
        RepositorySemanticFreshness::MissingForActiveModel
    };

    Ok(RepositoryFreshnessStatus {
        snapshot_id: Some(snapshot_id),
        manifest_entry_count,
        manifest: RepositoryManifestFreshness::Ready,
        semantic,
        semantic_target: Some(semantic_target),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::indexer::IndexMode;
    use crate::settings::{
        SemanticRuntimeConfig, SemanticRuntimeCredentials, SemanticRuntimeProvider,
    };
    use crate::storage::SemanticChunkEmbeddingRecord;
    use std::fs;

    fn temp_workspace_root(test_name: &str) -> PathBuf {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock should be after unix epoch")
            .as_nanos();
        std::env::temp_dir().join(format!("frigg-manifest-validation-{test_name}-{unique}"))
    }

    fn cleanup_workspace(path: &Path) {
        if path.exists() {
            fs::remove_dir_all(path).expect("temp manifest-validation workspace should remove");
        }
    }

    fn seed_manifest_snapshot(
        storage: &Storage,
        repository_id: &str,
        snapshot_id: &str,
        file_path: &Path,
    ) -> FriggResult<()> {
        let root = file_path.parent().ok_or_else(|| {
            FriggError::Internal(format!(
                "manifest-validation fixture '{}' has no parent",
                file_path.display()
            ))
        })?;
        let manifest = ManifestBuilder::default().build_with_diagnostics(root)?;
        let digest = manifest
            .entries
            .into_iter()
            .find(|entry| entry.path == file_path)
            .ok_or_else(|| {
                FriggError::Internal(format!(
                    "manifest-validation fixture '{}' was not discovered",
                    file_path.display()
                ))
            })?;
        storage.upsert_manifest(
            repository_id,
            snapshot_id,
            &[ManifestEntry {
                path: file_path.display().to_string(),
                sha256: digest.hash_blake3_hex,
                size_bytes: digest.size_bytes,
                mtime_ns: digest.mtime_ns,
            }],
        )
    }

    #[test]
    fn validate_manifest_digests_ignores_diagnostics_outside_snapshot() {
        let workspace_root = temp_workspace_root("diagnostic-outside-snapshot");
        let snapshot_digests = vec![FileMetadataDigest {
            path: PathBuf::from("src/lib.rs"),
            size_bytes: 10,
            mtime_ns: Some(100),
        }];
        let live_entries = Arc::new(vec![FileMetadataDigest {
            path: workspace_root.join("src/lib.rs"),
            ..snapshot_digests[0].clone()
        }]);

        let validated = validate_manifest_digests_against_live_files(
            &workspace_root,
            &snapshot_digests,
            &LiveFiles {
                number: 0,
                states: None,
                listed_at: Moment(0),
                listed_at_seconds: 0,
                entries: Arc::clone(&live_entries),
                diagnostics: vec![ManifestBuildDiagnostic {
                    path: Some(workspace_root.join("generated/unreadable.rs")),
                    kind: ManifestDiagnosticKind::Read,
                    message: "permission denied".to_owned(),
                }],
            },
        )
        .expect("unrelated diagnostics should not stale an otherwise matching snapshot");

        assert_eq!(validated.len(), 1);
        assert_eq!(validated[0].path, workspace_root.join("src/lib.rs"));

        assert!(
            validate_manifest_digests_against_live_files(
                &workspace_root,
                &snapshot_digests,
                &LiveFiles {
                    number: 0,
                    states: None,
                    listed_at: Moment(0),
                    listed_at_seconds: 0,
                    entries: Arc::clone(&live_entries),
                    diagnostics: vec![ManifestBuildDiagnostic {
                        path: Some(workspace_root.join("src/lib.rs")),
                        kind: ManifestDiagnosticKind::Read,
                        message: "permission denied".to_owned(),
                    }],
                },
            )
            .is_none(),
            "diagnostics touching indexed snapshot paths must stay conservative"
        );
        assert!(
            validate_manifest_digests_against_live_files(
                &workspace_root,
                &snapshot_digests,
                &LiveFiles {
                    number: 0,
                    states: None,
                    listed_at: Moment(0),
                    listed_at_seconds: 0,
                    entries: Arc::clone(&live_entries),
                    diagnostics: vec![ManifestBuildDiagnostic {
                        path: None,
                        kind: ManifestDiagnosticKind::Walk,
                        message: "walk failed".to_owned(),
                    }],
                },
            )
            .is_none(),
            "unscoped walk diagnostics must stay conservative"
        );
    }

    /// Frigg's own SCIP indexes keep a signature of the list, so with another one they would count as
    /// outdated.
    #[cfg(unix)]
    #[test]
    fn an_index_run_knows_the_same_files_as_a_new_list() {
        use std::os::unix::fs::PermissionsExt;

        let directory = temp_workspace_root("files-of-index");
        let root = directory.join("repository");
        fs::create_dir_all(root.join("a")).expect("workspace root should be creatable");
        for (path, text) in [("a.rs", "fn a() {}\n"), ("a/b.rs", ""), ("a-b", "x")] {
            fs::write(root.join(path), text).expect("source should be writable");
        }
        let files_of_index = |mode, root_of_list: &Path| {
            let mut files = None;
            let indexed = crate::indexer::index_repository_with_runtime_config_and_plan_callback(
                "repo-001",
                &root,
                &directory.join("storage.sqlite3"),
                mode,
                &SemanticRuntimeConfig::default(),
                &SemanticRuntimeCredentials::default(),
                |plan| {
                    files = LiveFiles::of_index(plan, root_of_list);
                    Ok(())
                },
            );
            indexed.expect("the index should be written");
            files.map(|files| Arc::clone(&files.entries))
        };
        let list = || live_files(&root).expect("files should be listed");

        assert_eq!(list().entries.len(), 3);
        for mode in [IndexMode::Full, IndexMode::ChangedOnly] {
            assert_eq!(files_of_index(mode, &root).as_ref(), Some(&list().entries));
            fs::write(root.join("a.rs"), "fn other() {}\n").expect("source should be writable");
        }
        // The generators know the directory by another path.
        let elsewhere = directory.join("link");
        assert_eq!(files_of_index(IndexMode::Full, &elsewhere), None);

        // The index leaves this file out. Without it, a name could seem to have one meaning only.
        let unreadable = root.join("a/b.rs");
        fs::set_permissions(&unreadable, fs::Permissions::from_mode(0o000))
            .expect("permissions should be changeable");
        if fs::read(&unreadable).is_err() {
            assert_eq!(files_of_index(IndexMode::Full, &root), None);
        }
        cleanup_workspace(&directory);
    }

    #[tokio::test]
    async fn checks_of_one_request_share_a_file_list_and_the_next_request_reads_its_own() {
        let root = temp_workspace_root("request-files");
        fs::create_dir_all(&root).expect("workspace root should be creatable");
        fs::write(root.join("a.rs"), "fn a() {}\n").expect("source should be writable");
        let list = || live_files(&root).expect("files should be listed");

        sharing_file_checks(async {
            let first = list();
            fs::write(root.join("b.rs"), "fn b() {}\n").expect("source should be writable");
            // Another request that starts now must not accept what this one builds from its list.
            let started_later = next_list_number();
            assert!(Arc::ptr_eq(&first, &list()));
            assert!(live_files_number(&root) < started_later);
            let on_a_thread = with_file_checks_of_request(list);
            std::thread::scope(|scope| {
                let listed = scope.spawn(on_a_thread).join().expect("thread should end");
                assert!(Arc::ptr_eq(&first, &listed));
            });

            forget_file_checks(&root);
            assert!(live_files_number(&root) > started_later);
            assert_eq!(list().entries.len(), 2);
        })
        .await;

        fs::write(root.join("c.rs"), "fn c() {}\n").expect("source should be writable");
        sharing_file_checks(async { assert_eq!(list().entries.len(), 3) }).await;
        fs::write(root.join("d.rs"), "fn d() {}\n").expect("source should be writable");
        assert_eq!(
            list().entries.len(),
            4,
            "nothing is kept outside of a request"
        );
        cleanup_workspace(&root);
    }

    #[test]
    fn latest_validated_manifest_snapshot_shared_reuses_cached_hash_checked_digests()
    -> FriggResult<()> {
        let workspace_root = temp_workspace_root("shared-cache-hit");
        fs::create_dir_all(&workspace_root)
            .expect("manifest-validation workspace root should be creatable");
        let file_path = workspace_root.join("src.rs");
        fs::write(&file_path, "fn alpha() {}\n")
            .expect("manifest-validation fixture file should be writable");

        let db_path = workspace_root.join(".frigg/provenance.db");
        fs::create_dir_all(
            db_path
                .parent()
                .expect("manifest-validation db path should have a parent"),
        )
        .expect("manifest-validation db parent should be creatable");
        let storage = Storage::new(&db_path);
        storage.initialize()?;
        seed_manifest_snapshot(&storage, "repo-001", "snapshot-001", &file_path)?;

        let cache = Arc::new(RwLock::new(ValidatedManifestCandidateCache::default()));
        cache
            .write()
            .expect("validated manifest candidate cache should not be poisoned")
            .set_watched(&workspace_root, true);
        let first =
            latest_validated_manifest_snapshot(&storage, "repo-001", &workspace_root, &cache)?
                .expect("first shared manifest validation should succeed");
        let second =
            latest_validated_manifest_snapshot(&storage, "repo-001", &workspace_root, &cache)?
                .expect("second shared manifest validation should hit cache");

        assert_eq!(first.files, second.files);
        let stats = cache
            .read()
            .expect("validated manifest candidate cache should not be poisoned")
            .stats();
        assert_eq!(stats.misses, 1);
        assert_eq!(stats.hits, 1);

        // Nobody reports the new file anymore, and the check from before does not know it.
        cache
            .write()
            .expect("validated manifest candidate cache should not be poisoned")
            .set_watched(&workspace_root, false);
        fs::write(workspace_root.join("new_file.rs"), "fn unreported() {}\n")
            .expect("new fixture file should be writable");
        assert!(
            latest_validated_manifest_snapshot(&storage, "repo-001", &workspace_root, &cache)?
                .is_none(),
            "without a watcher every lookup must look at the live files"
        );

        cleanup_workspace(&workspace_root);
        Ok(())
    }

    #[test]
    fn latest_validated_manifest_snapshot_shared_checks_storage_before_ready_cache()
    -> FriggResult<()> {
        let workspace_root = temp_workspace_root("shared-cache-storage-refresh");
        fs::create_dir_all(&workspace_root)
            .expect("manifest-validation workspace root should be creatable");
        let file_path = workspace_root.join("src.rs");
        fs::write(&file_path, "fn cached() {}\n")
            .expect("manifest-validation fixture file should be writable");

        let db_path = workspace_root.join(".frigg/provenance.db");
        fs::create_dir_all(
            db_path
                .parent()
                .expect("manifest-validation db path should have a parent"),
        )
        .expect("manifest-validation db parent should be creatable");
        let storage = Storage::new(&db_path);
        storage.initialize()?;
        seed_manifest_snapshot(&storage, "repo-001", "snapshot-001", &file_path)?;

        let cache = Arc::new(RwLock::new(ValidatedManifestCandidateCache::default()));
        cache
            .write()
            .expect("validated manifest candidate cache should not be poisoned")
            .set_watched(&workspace_root, true);
        let first =
            latest_validated_manifest_snapshot(&storage, "repo-001", &workspace_root, &cache)?
                .expect("initial shared manifest validation should populate cache");
        assert_eq!(first.snapshot_id, "snapshot-001");
        assert_eq!(first.files.len(), 1);

        fs::write(workspace_root.join("new_file.rs"), "fn refreshed() {}\n")
            .expect("new fixture file should be writable");
        let refreshed_manifest =
            ManifestBuilder::default().build_with_diagnostics(&workspace_root)?;
        let refreshed_entries = refreshed_manifest
            .entries
            .into_iter()
            .map(|digest| ManifestEntry {
                path: digest.path.display().to_string(),
                sha256: digest.hash_blake3_hex,
                size_bytes: digest.size_bytes,
                mtime_ns: digest.mtime_ns,
            })
            .collect::<Vec<_>>();
        storage.upsert_manifest("repo-001", "snapshot-002", &refreshed_entries)?;

        let second =
            latest_validated_manifest_snapshot(&storage, "repo-001", &workspace_root, &cache)?
                .expect("refreshed storage snapshot should validate and replace cache");

        assert_eq!(second.snapshot_id, "snapshot-002");
        assert_eq!(second.files.len(), 2);
        assert!(second.files.iter().any(|digest| {
            digest
                .path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name == "new_file.rs")
        }));

        cleanup_workspace(&workspace_root);
        Ok(())
    }

    #[test]
    fn latest_validated_manifest_snapshot_shared_rejects_cached_snapshot_missing_new_file()
    -> FriggResult<()> {
        let workspace_root = temp_workspace_root("shared-cache-detects-new-file");
        fs::create_dir_all(&workspace_root)
            .expect("manifest-validation workspace root should be creatable");
        let file_path = workspace_root.join("src.rs");
        fs::write(&file_path, "fn cached() {}\n")
            .expect("manifest-validation fixture file should be writable");

        let db_path = workspace_root.join(".frigg/provenance.db");
        fs::create_dir_all(
            db_path
                .parent()
                .expect("manifest-validation db path should have a parent"),
        )
        .expect("manifest-validation db parent should be creatable");
        let storage = Storage::new(&db_path);
        storage.initialize()?;
        seed_manifest_snapshot(&storage, "repo-001", "snapshot-001", &file_path)?;

        let cache = Arc::new(RwLock::new(ValidatedManifestCandidateCache::default()));
        cache
            .write()
            .expect("validated manifest candidate cache should not be poisoned")
            .set_watched(&workspace_root, true);
        assert!(
            latest_validated_manifest_snapshot(&storage, "repo-001", &workspace_root, &cache,)?
                .is_some(),
            "initial shared manifest validation should populate cache"
        );

        fs::write(workspace_root.join("new_file.rs"), "fn uncached() {}\n")
            .expect("new fixture file should be writable");
        cache
            .write()
            .expect("validated manifest candidate cache should not be poisoned")
            .mark_dirty_root(&workspace_root);

        assert!(
            latest_validated_manifest_snapshot(&storage, "repo-001", &workspace_root, &cache,)?
                .is_none(),
            "dirty roots must bypass Ready cache so callers fall back to walk/reindex"
        );
        assert!(
            cache
                .read()
                .expect("validated manifest candidate cache should not be poisoned")
                .is_dirty_root(&workspace_root),
            "dirty mark should remain until revalidation stores a fresh Ready entry"
        );

        cleanup_workspace(&workspace_root);
        Ok(())
    }

    #[test]
    fn latest_validated_manifest_snapshot_rejects_hash_mismatch_with_matching_metadata()
    -> FriggResult<()> {
        let workspace_root = temp_workspace_root("shared-rejects-hash-mismatch");
        fs::create_dir_all(&workspace_root)
            .expect("manifest-validation workspace root should be creatable");
        let file_path = workspace_root.join("src.rs");
        fs::write(&file_path, "fn hash_checked() {}\n")
            .expect("manifest-validation fixture file should be writable");
        let metadata =
            fs::metadata(&file_path).expect("manifest-validation fixture metadata should resolve");

        let db_path = workspace_root.join(".frigg/provenance.db");
        fs::create_dir_all(
            db_path
                .parent()
                .expect("manifest-validation db path should have a parent"),
        )
        .expect("manifest-validation db parent should be creatable");
        let storage = Storage::new(&db_path);
        storage.initialize()?;
        storage.upsert_manifest(
            "repo-001",
            "snapshot-001",
            &[ManifestEntry {
                path: file_path.display().to_string(),
                sha256: "wrong-content-hash".to_owned(),
                size_bytes: metadata.len(),
                mtime_ns: metadata.modified().ok().and_then(system_time_to_unix_nanos),
            }],
        )?;

        let cache = Arc::new(RwLock::new(ValidatedManifestCandidateCache::default()));
        assert!(
            latest_validated_manifest_snapshot(&storage, "repo-001", &workspace_root, &cache,)?
                .is_none(),
            "manifest snapshots with matching metadata but stale content hashes must be rejected"
        );

        cleanup_workspace(&workspace_root);
        Ok(())
    }

    #[test]
    fn latest_validated_manifest_snapshot_shared_respects_dirty_root_bypass() -> FriggResult<()> {
        let workspace_root = temp_workspace_root("shared-dirty-bypass");
        fs::create_dir_all(&workspace_root)
            .expect("manifest-validation workspace root should be creatable");
        let file_path = workspace_root.join("src.rs");
        fs::write(&file_path, "fn beta() {}\n")
            .expect("manifest-validation fixture file should be writable");

        let db_path = workspace_root.join(".frigg/provenance.db");
        fs::create_dir_all(
            db_path
                .parent()
                .expect("manifest-validation db path should have a parent"),
        )
        .expect("manifest-validation db parent should be creatable");
        let storage = Storage::new(&db_path);
        storage.initialize()?;
        seed_manifest_snapshot(&storage, "repo-001", "snapshot-001", &file_path)?;

        let cache = Arc::new(RwLock::new(ValidatedManifestCandidateCache::default()));
        cache
            .write()
            .expect("validated manifest candidate cache should not be poisoned")
            .set_watched(&workspace_root, true);
        assert!(
            latest_validated_manifest_snapshot(&storage, "repo-001", &workspace_root, &cache,)?
                .is_some(),
            "initial shared manifest validation should populate cache"
        );
        cache
            .write()
            .expect("validated manifest candidate cache should not be poisoned")
            .mark_dirty_root(&workspace_root);

        assert!(
            latest_validated_manifest_snapshot(&storage, "repo-001", &workspace_root, &cache,)?
                .is_none(),
            "dirty roots should bypass shared manifest snapshot reuse"
        );
        let stats = cache
            .read()
            .expect("validated manifest candidate cache should not be poisoned")
            .stats();
        assert_eq!(stats.dirty_bypasses, 1);

        cleanup_workspace(&workspace_root);
        Ok(())
    }

    #[test]
    fn questions_read_files_that_changed_after_the_snapshot_once() -> FriggResult<()> {
        // Nobody can set the time of the last change, so these are files that nobody has just written.
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/graph");
        let files = ManifestBuilder::default().build(&root)?;
        let entries = files.iter().map(|file| ManifestEntry {
            path: file.path.display().to_string(),
            sha256: file.hash_blake3_hex.clone(),
            size_bytes: file.size_bytes,
            mtime_ns: file.mtime_ns,
        });
        let mut entries = entries.collect::<Vec<_>>();
        let database_root = temp_workspace_root("read-files");
        fs::create_dir_all(&database_root).map_err(FriggError::Io)?;
        let storage = Storage::new(database_root.join("provenance.db"));
        storage.initialize()?;
        storage.upsert_manifest("repo-001", "snapshot-001", &entries)?;
        let cache = SharedValidatedManifestCandidateCache::default();
        let changed = || -> FriggResult<_> {
            let changes = changes_since_snapshot(&storage, "snapshot-001", &root, &cache)?;
            let read_files = cache.read().expect("cache").read_files(&root);
            Ok((
                changes.expect("the files can be listed").changed,
                read_files,
            ))
        };

        // Nobody knows when these hashes were made.
        let (none, read_files) = changed()?;
        assert_eq!((none, read_files.len()), (Vec::new(), files.len()));
        let mut other_files = (*read_files).clone();
        let (edited, other) = (&files[0].path, &files[1].path);
        let other_state = other_files[edited].0;
        other_files.get_mut(edited).expect("a file that was read").1 = "other".to_owned();
        // This one was read in another state than it has now.
        other_files.insert(other.clone(), (other_state, "other".to_owned()));
        cache
            .write()
            .expect("cache")
            .store_read_files(&root, other_files);
        assert_eq!(changed()?.0, [(edited.clone(), "other".to_owned())]);

        // This check reads all files too.
        assert!(latest_validated_manifest_snapshot(&storage, "repo-001", &root, &cache)?.is_some());
        assert_eq!(changed()?, (Vec::new(), Arc::default()));

        cache.write().expect("cache").forget_root(&root);
        let now = system_time_to_unix_nanos(SystemTime::now()).expect("time");
        let session = storage.open_session()?;
        session.save_files_checked_at("snapshot-001", now)?;
        assert_eq!(changed()?, (Vec::new(), Arc::default()));

        // A check does not read them either, so it cannot see that this hash is wrong.
        entries[0].sha256 = "other".to_owned();
        storage.upsert_manifest("repo-001", "snapshot-002", &entries)?;
        let is_current =
            || latest_validated_manifest_snapshot(&storage, "repo-001", &root, &Default::default());
        assert!(is_current()?.is_none());
        session.save_files_checked_at("snapshot-002", now)?;
        assert!(is_current()?.is_some());

        cleanup_workspace(&database_root);
        Ok(())
    }

    #[test]
    fn latest_validated_manifest_snapshot_shared_propagates_storage_errors() -> FriggResult<()> {
        let workspace_root = temp_workspace_root("shared-storage-error");
        fs::create_dir_all(workspace_root.join(".frigg"))
            .expect("manifest-validation db parent should be creatable");
        let db_path = workspace_root.join(".frigg/provenance.db");
        let conn = rusqlite::Connection::open(&db_path).map_err(|err| {
            FriggError::Internal(format!("failed to create incompatible fixture db: {err}"))
        })?;
        conn.execute_batch(
            r#"
            CREATE TABLE schema_version (
              id INTEGER PRIMARY KEY CHECK (id = 1),
              version INTEGER NOT NULL,
              updated_at TEXT NOT NULL
            );
            INSERT INTO schema_version (id, version, updated_at)
            VALUES (1, 0, CURRENT_TIMESTAMP);
            "#,
        )
        .map_err(|err| {
            FriggError::Internal(format!("failed to seed incompatible fixture db: {err}"))
        })?;
        drop(conn);

        let storage = Storage::new(&db_path);
        let err = latest_validated_manifest_snapshot(
            &storage,
            "repo-001",
            &workspace_root,
            &Default::default(),
        )
        .expect_err("schema-incompatible storage should be propagated");
        assert!(
            matches!(err, FriggError::StorageSchemaIncompatible { .. }),
            "expected typed storage schema error, got {err:?}"
        );

        cleanup_workspace(&workspace_root);
        Ok(())
    }

    fn semantic_embedding_record(
        chunk_id: &str,
        repository_id: &str,
        snapshot_id: &str,
        path: &str,
    ) -> SemanticChunkEmbeddingRecord {
        SemanticChunkEmbeddingRecord {
            chunk_id: chunk_id.to_owned(),
            repository_id: repository_id.to_owned(),
            snapshot_id: snapshot_id.to_owned(),
            path: path.to_owned(),
            language: "rust".to_owned(),
            chunk_index: 0,
            start_line: 1,
            end_line: 10,
            provider: "openai".to_owned(),
            model: "text-embedding-3-small".to_owned(),
            trace_id: Some("trace-001".to_owned()),
            content_hash_blake3: format!("hash-{chunk_id}"),
            content_text: format!("fn {chunk_id}() {{}}"),
            embedding: vec![1.0, 0.0],
        }
    }

    fn semantic_embedding_record_for_model(
        chunk_id: &str,
        repository_id: &str,
        snapshot_id: &str,
        path: &str,
        provider: &str,
        model: &str,
    ) -> SemanticChunkEmbeddingRecord {
        let mut record = semantic_embedding_record(chunk_id, repository_id, snapshot_id, path);
        record.provider = provider.to_owned();
        record.model = model.to_owned();
        record
    }

    #[cfg(feature = "local-embeddings")]
    #[test]
    fn repository_freshness_status_canonicalizes_local_model_alias() -> FriggResult<()> {
        let workspace_root = temp_workspace_root("repository-freshness-local-alias");
        fs::create_dir_all(&workspace_root)
            .expect("manifest-validation workspace root should be creatable");
        let file_path = workspace_root.join("src.rs");
        fs::write(&file_path, "fn local_alias() {}\n")
            .expect("manifest-validation fixture file should be writable");

        let db_path = workspace_root.join(".frigg/provenance.db");
        fs::create_dir_all(
            db_path
                .parent()
                .expect("manifest-validation db path should have a parent"),
        )
        .expect("manifest-validation db parent should be creatable");
        let storage = Storage::new(&db_path);
        storage.initialize()?;
        let repository_id = "repo-001";
        let snapshot_id = "snapshot-001";
        let canonical_model = "all-MiniLM-L6-v2";
        seed_manifest_snapshot(&storage, repository_id, snapshot_id, &file_path)?;
        storage.replace_semantic_embeddings_for_repository(
            repository_id,
            snapshot_id,
            "local",
            canonical_model,
            &[semantic_embedding_record_for_model(
                "chunk-local",
                repository_id,
                snapshot_id,
                "src.rs",
                "local",
                canonical_model,
            )],
        )?;

        let status = repository_freshness_status(
            &storage,
            repository_id,
            &workspace_root,
            &SemanticRuntimeConfig {
                enabled: true,
                provider: Some(SemanticRuntimeProvider::Local),
                model: Some("AllMiniLML6V2".to_owned()),
                strict_mode: false,
                openai_compat_endpoint: None,
            },
            &Default::default(),
            |_| false,
        )?;

        assert_eq!(status.manifest, RepositoryManifestFreshness::Ready);
        assert_eq!(
            status.semantic,
            RepositorySemanticFreshness::Ready,
            "local model aliases must resolve to the same storage key used by indexing"
        );
        let semantic_target = status
            .semantic_target
            .expect("semantic target should be present for enabled runtime");
        assert_eq!(semantic_target.provider, "local");
        assert_eq!(semantic_target.model, canonical_model);

        cleanup_workspace(&workspace_root);
        Ok(())
    }

    #[test]
    fn repository_freshness_status_does_not_audit_embeddings() -> FriggResult<()> {
        let workspace_root = temp_workspace_root("repository-freshness-missing-embedding");
        fs::create_dir_all(&workspace_root)
            .expect("manifest-validation workspace root should be creatable");
        let file_path = workspace_root.join("src.rs");
        fs::write(&file_path, "fn alpha() {}\n")
            .expect("manifest-validation fixture file should be writable");

        let db_path = workspace_root.join(".frigg/provenance.db");
        fs::create_dir_all(
            db_path
                .parent()
                .expect("manifest-validation db path should have a parent"),
        )
        .expect("manifest-validation db parent should be creatable");
        let storage = Storage::new(&db_path);
        storage.initialize()?;
        let repository_id = "repo-001";
        let snapshot_id = "snapshot-001";
        seed_manifest_snapshot(&storage, repository_id, snapshot_id, &file_path)?;
        storage.replace_semantic_embeddings_for_repository(
            repository_id,
            snapshot_id,
            "openai",
            "text-embedding-3-small",
            &[
                semantic_embedding_record("chunk-a", repository_id, snapshot_id, "src.rs"),
                semantic_embedding_record("chunk-b", repository_id, snapshot_id, "src.rs"),
            ],
        )?;

        let conn = rusqlite::Connection::open(&db_path).map_err(|err| {
            FriggError::Internal(format!(
                "failed to open missing-embedding fixture db: {err}"
            ))
        })?;
        conn.execute(
            "DELETE FROM semantic_chunk_embedding WHERE chunk_id = 'chunk-b'",
            [],
        )
        .map_err(|err| {
            FriggError::Internal(format!(
                "failed to delete an embedding for freshness test: {err}"
            ))
        })?;
        drop(conn);

        let health = storage.audit_semantic_embedding_partition(
            repository_id,
            "openai",
            "text-embedding-3-small",
        )?;
        assert!(!health.embeddings_valid);

        let status = repository_freshness_status(
            &storage,
            repository_id,
            &workspace_root,
            &SemanticRuntimeConfig {
                enabled: true,
                provider: Some(SemanticRuntimeProvider::OpenAi),
                model: None,
                strict_mode: false,
                openai_compat_endpoint: None,
            },
            &Default::default(),
            |_| false,
        )?;
        assert_eq!(status.manifest, RepositoryManifestFreshness::Ready);
        assert_eq!(
            status.semantic,
            RepositorySemanticFreshness::Ready,
            "runtime freshness must not run the explicit embedding audit"
        );
        assert!(!status.should_refresh_watch());

        cleanup_workspace(&workspace_root);
        Ok(())
    }

    #[test]
    fn store_checked_does_not_clobber_dirty_root() {
        let workspace_root = temp_workspace_root("dirty-store-not-clobbered");
        let mut cache = ValidatedManifestCandidateCache::default();
        cache.set_watched(&workspace_root, true);
        cache.mark_dirty_root(&workspace_root);

        cache.store_checked(
            &workspace_root,
            Arc::new(CheckedManifest {
                snapshot_id: "snapshot-001".to_owned(),
                digests: Arc::default(),
                contents: Vec::new(),
                files: Arc::default(),
            }),
        );
        cache.trust_checked(&workspace_root);
        // The caches of an unused repository go, but its files are still not indexed.
        cache.forget_root(&workspace_root);

        assert!(cache.is_dirty_root(&workspace_root));
        assert!(matches!(
            cache.lookup(&workspace_root, "snapshot-001"),
            ValidatedManifestCandidateCacheLookup::Dirty
        ));
    }
}
