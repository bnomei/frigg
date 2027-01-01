//! Builds path-ordered manifests from parallel workspace walks and compares snapshots for indexing.

use super::*;
use crate::storage::ManifestEntry;
use crate::workspace_ignores::hard_excluded_runtime_path;
use ignore::WalkState;
use rayon::prelude::*;
use std::cmp::Ordering;
use std::collections::HashSet;
use std::fs::Metadata;
use std::iter::Peekable;
use std::sync::{Mutex, MutexGuard, PoisonError};

/// Allow for filesystem timestamps lagging the system clock before reusing a digest.
const FILE_CLOCK_TOLERANCE_NS: i64 = 2_000_000_000;

/// Unix device, inode and ctime detect replacements and edits that preserve size and mtime.
/// On macOS, memory-mapped writes may not update timestamps until sync or close.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct FileState {
    file: (u64, u64),
    pub(crate) size: u64,
    modified: (i64, i64),
    /// Seconds and nanoseconds.
    pub(crate) changed: (i64, i64),
}

impl FileState {
    #[cfg(unix)]
    pub(crate) fn of(metadata: &Metadata) -> Option<Self> {
        use std::os::unix::fs::MetadataExt;
        Some(Self {
            file: (metadata.dev(), metadata.ino()),
            size: metadata.size(),
            modified: (metadata.mtime(), metadata.mtime_nsec()),
            changed: (metadata.ctime(), metadata.ctime_nsec()),
        })
    }

    #[cfg(not(unix))]
    pub(crate) fn of(_metadata: &Metadata) -> Option<Self> {
        None
    }

    /// Whether ctime predates `time_ns` by more than the filesystem clock tolerance.
    pub(crate) fn is_unchanged_since(&self, time_ns: u64) -> bool {
        let (seconds, nanoseconds) = self.changed;
        let changed_ns = seconds
            .saturating_mul(1_000_000_000)
            .saturating_add(nanoseconds);
        let latest_ns = changed_ns.saturating_add(FILE_CLOCK_TOLERANCE_NS);
        i64::try_from(time_ns).is_ok_and(|time_ns| latest_ns < time_ns)
    }
}

impl ManifestBuilder {
    /// Returns path-ordered digests or fails on a hashing error. Walk diagnostics are
    /// discarded; use [`Self::build_with_diagnostics`] to see skipped paths.
    pub fn build(&self, root: &Path) -> FriggResult<Vec<FileDigest>> {
        if !root.exists() {
            return Err(FriggError::InvalidInput(format!(
                "index root does not exist: {}",
                root.display()
            )));
        }

        let (paths, _, _) = walk_manifest_files(root, self.follow_symlinks, false, Ok);
        let mut out = paths
            .into_par_iter()
            .map(|path| hash_manifest_path(root, path))
            .collect::<std::io::Result<Vec<_>>>()
            .map_err(FriggError::Io)?;
        out.sort_by(file_digest_order);
        out.dedup_by(|left, right| left.path == right.path);

        Ok(out)
    }

    /// Hashes all discovered files, omitting unreadable files with diagnostics.
    pub fn build_with_diagnostics(&self, root: &Path) -> FriggResult<ManifestBuildOutput> {
        if !root.exists() {
            return Err(FriggError::InvalidInput(format!(
                "index root does not exist: {}",
                root.display()
            )));
        }

        let started_at_ns = system_time_to_unix_nanos(SystemTime::now());
        let (paths, mut diagnostics, symlinks) =
            walk_manifest_files(root, self.follow_symlinks, false, Ok);
        let mut entries = Vec::new();
        for result in paths
            .into_par_iter()
            .map(|path| hash_manifest_path_with_diagnostic(root, path))
            .collect::<Vec<_>>()
        {
            match result {
                Ok(entry) => entries.push(entry),
                Err(diagnostic) => diagnostics.push(diagnostic),
            }
        }
        entries.sort_by(file_digest_order);
        entries.dedup_by(|left, right| left.path == right.path);
        diagnostics.sort_by(manifest_build_diagnostic_order);

        Ok(ManifestBuildOutput {
            entries,
            files_checked_at_ns: started_at_ns,
            diagnostics,
            symlinks,
        })
    }

    /// Checks manifest eligibility without descending into unrelated directories.
    pub(crate) fn lists_file(&self, root: &Path, path: &Path) -> bool {
        let file = path.to_path_buf();
        frigg_walk_builder(root, self.follow_symlinks, false)
            .filter_entry(move |entry| file.starts_with(entry.path()))
            .build()
            .flatten()
            .any(|entry| {
                entry.path() == path
                    && entry.file_type().is_some_and(|kind| kind.is_file())
                    && !hard_excluded_runtime_path(root, path)
            })
    }

    /// Collects size and mtime metadata without content hashing, plus walk diagnostics.
    pub fn build_metadata_with_diagnostics(
        &self,
        root: &Path,
    ) -> FriggResult<ManifestMetadataBuildOutput> {
        self.build_metadata_with_states(root, false)
            .map(|(output, _)| output)
    }

    /// File states are positionally aligned with the metadata entries from the same walk.
    pub(crate) fn build_metadata_with_states(
        &self,
        root: &Path,
        include_hidden: bool,
    ) -> FriggResult<(ManifestMetadataBuildOutput, Vec<Option<FileState>>)> {
        if !root.exists() {
            return Err(FriggError::InvalidInput(format!(
                "index root does not exist: {}",
                root.display()
            )));
        }

        let read = |path: PathBuf| match path.metadata() {
            Ok(metadata) => {
                let digest = FileMetadataDigest {
                    path,
                    size_bytes: metadata.len(),
                    mtime_ns: metadata.modified().ok().and_then(system_time_to_unix_nanos),
                };
                Ok((digest, FileState::of(&metadata)))
            }
            Err(err) => Err(ManifestBuildDiagnostic {
                path: Some(path),
                kind: ManifestDiagnosticKind::Read,
                message: err.to_string(),
            }),
        };
        let (mut entries, mut diagnostics, symlinks) =
            walk_manifest_files(root, self.follow_symlinks, include_hidden, read);
        entries.par_sort_by(|(left, _), (right, _)| file_metadata_digest_order(left, right));
        entries.dedup_by(|(left, _), (right, _)| left.path == right.path);
        diagnostics.sort_by(manifest_build_diagnostic_order);

        let (entries, states) = entries.into_iter().unzip();
        let output = ManifestMetadataBuildOutput {
            entries,
            diagnostics,
            symlinks,
        };
        Ok((output, states))
    }

    /// Checks the whole workspace without dirty hints. Supply the check time from
    /// the same snapshot as `previous_entries`, or `None` to force rehashing.
    pub fn build_changed_only_with_diagnostics(
        &self,
        root: &Path,
        previous_entries: &[FileDigest],
        previous_checked_at_ns: Option<u64>,
    ) -> FriggResult<ManifestBuildOutput> {
        self.build_changed_only_with_hints_and_diagnostics(
            root,
            previous_entries,
            previous_checked_at_ns,
            &[],
        )
    }

    /// Rehashes hinted files and directory descendants even when size and mtime match.
    /// Hints may be root-relative or absolute. Other files can skip hashing only with a
    /// check time for `previous_entries` and, on Unix, a ctime safely before that check.
    ///
    /// Omits unreadable new files and paths that disappear or leave the workspace.
    /// Other hashing failures on known files abort the build for dirty paths; otherwise
    /// the previous digest and check time are retained with a diagnostic.
    pub fn build_changed_only_with_hints_and_diagnostics(
        &self,
        root: &Path,
        previous_entries: &[FileDigest],
        previous_checked_at_ns: Option<u64>,
        dirty_path_hints: &[PathBuf],
    ) -> FriggResult<ManifestBuildOutput> {
        let started_at_ns = system_time_to_unix_nanos(SystemTime::now());
        let (metadata_output, states) = self.build_metadata_with_states(root, false)?;
        let is_unchanged = |state: Option<FileState>| {
            previous_checked_at_ns
                .is_some_and(|time| state.is_none_or(|state| state.is_unchanged_since(time)))
        };
        let hinted_paths = dirty_path_hints
            .iter()
            .filter_map(|path| normalize_dirty_hint_path(root, path))
            .collect::<HashSet<_>>();
        let hinted_directories = hinted_paths
            .iter()
            .map(PathBuf::as_path)
            .filter(|path| path.is_dir())
            .collect::<HashSet<_>>();
        let mut entries = Vec::with_capacity(metadata_output.entries.len());
        let mut diagnostics = metadata_output.diagnostics;
        let mut hash_jobs = Vec::new();

        let previous_entries = in_path_order(previous_entries);
        let mut previous_entries = previous_entries.into_iter().peekable();
        for (metadata, state) in metadata_output.entries.into_iter().zip(states) {
            let previous = next_with_path(
                &mut previous_entries,
                &metadata.path,
                |entry| &entry.path,
                |_| (),
            );
            let is_hinted = hinted_paths.contains(&metadata.path)
                || (!hinted_directories.is_empty()
                    && metadata
                        .path
                        .ancestors()
                        .any(|directory| hinted_directories.contains(directory)));
            if let Some(previous) = previous
                && !is_hinted
                && metadata_matches_previous_digest(&metadata, previous)
                && is_unchanged(state)
            {
                entries.push(FileDigest {
                    path: metadata.path,
                    size_bytes: metadata.size_bytes,
                    mtime_ns: metadata.mtime_ns,
                    hash_blake3_hex: previous.hash_blake3_hex.clone(),
                });
                continue;
            }

            // Reserve positions so parallel hashing preserves path order.
            hash_jobs.push((entries.len(), previous, is_hinted));
            entries.push(FileDigest {
                path: metadata.path,
                size_bytes: metadata.size_bytes,
                mtime_ns: metadata.mtime_ns,
                hash_blake3_hex: String::new(),
            });
        }

        // Preserve the stored check time on a no-op run to avoid a database write.
        let mut files_checked_at_ns = match hash_jobs.is_empty() {
            true => previous_checked_at_ns,
            false => started_at_ns,
        };
        let hashed = hash_jobs
            .into_par_iter()
            .map(|(index, previous, is_hinted)| {
                let hashed = stream_file_blake3_digest(root, &entries[index].path);
                (index, hashed, previous, is_hinted)
            })
            .collect::<Vec<_>>();
        for (index, hashed, previous, is_hinted) in hashed {
            let entry = &mut entries[index];
            match hashed {
                Ok((size_bytes, hash)) => {
                    entry.size_bytes = size_bytes;
                    entry.hash_blake3_hex = hash;
                }
                Err(err) => {
                    diagnostics.push(ManifestBuildDiagnostic {
                        path: Some(entry.path.clone()),
                        kind: ManifestDiagnosticKind::Read,
                        message: err.to_string(),
                    });
                    match previous {
                        // A path may disappear or leave the workspace after the walk.
                        Some(_) if workspace_file::is_not_inside(&err) => {}
                        Some(previous) if !is_hinted => {
                            entry.clone_from(previous);
                            files_checked_at_ns = previous_checked_at_ns;
                        }
                        Some(_) => return Err(FriggError::Io(err)),
                        None => {}
                    }
                }
            }
        }
        // Discard placeholders for deleted or unreadable new files.
        entries.retain(|entry| !entry.hash_blake3_hex.is_empty());
        diagnostics.sort_by(manifest_build_diagnostic_order);

        Ok(ManifestBuildOutput {
            entries,
            files_checked_at_ns,
            diagnostics,
            symlinks: metadata_output.symlinks,
        })
    }
}

fn hash_manifest_path(root: &Path, path: PathBuf) -> std::io::Result<FileDigest> {
    let mtime_ns = path
        .metadata()
        .ok()
        .and_then(|metadata| metadata.modified().ok())
        .and_then(system_time_to_unix_nanos);
    let (size_bytes, digest) = stream_file_blake3_digest(root, &path)?;

    Ok(FileDigest {
        path,
        size_bytes,
        mtime_ns,
        hash_blake3_hex: digest,
    })
}

/// Checks size and mtime of listed files only. This cannot detect additions or
/// edits that preserve both values.
pub(super) fn manifest_files_unchanged(entries: &[FileDigest]) -> bool {
    entries.par_iter().all(|entry| {
        entry.path.metadata().is_ok_and(|metadata| {
            metadata.len() == entry.size_bytes
                && metadata.modified().ok().and_then(system_time_to_unix_nanos) == entry.mtime_ns
        })
    })
}

fn hash_manifest_path_with_diagnostic(
    root: &Path,
    path: PathBuf,
) -> Result<FileDigest, ManifestBuildDiagnostic> {
    hash_manifest_path(root, path.clone()).map_err(|err| ManifestBuildDiagnostic {
        path: Some(path),
        kind: ManifestDiagnosticKind::Read,
        message: err.to_string(),
    })
}

/// Runs `read` on the walk's worker threads. Results and diagnostics are unordered.
fn walk_manifest_files<T: Send>(
    root: &Path,
    follow_symlinks: bool,
    include_hidden: bool,
    read: impl Fn(PathBuf) -> Result<T, ManifestBuildDiagnostic> + Sync,
) -> (Vec<T>, Vec<ManifestBuildDiagnostic>, Vec<PathBuf>) {
    let files = Mutex::new(Vec::new());
    let diagnostics = Mutex::new(Vec::new());
    let symlinks = Mutex::new(Vec::new());
    frigg_walk_builder(root, follow_symlinks, include_hidden)
        .build_parallel()
        .run(|| {
            Box::new(|entry| {
                let file = match entry {
                    Ok(entry) if !entry.file_type().is_some_and(|kind| kind.is_file()) => {
                        // Only Rattle looks up linked modules. Never index their contents twice.
                        if entry.file_type().is_some_and(|kind| kind.is_symlink())
                            && entry.path().extension().is_some_and(|ext| ext == "rt")
                            && !hard_excluded_runtime_path(root, entry.path())
                        {
                            lock(&symlinks).push(entry.into_path());
                        }
                        return WalkState::Continue;
                    }
                    Ok(entry) if hard_excluded_runtime_path(root, entry.path()) => {
                        return WalkState::Continue;
                    }
                    Ok(entry) => read(entry.into_path()),
                    Err(err) => Err(ManifestBuildDiagnostic {
                        path: None,
                        kind: ManifestDiagnosticKind::Walk,
                        message: err.to_string(),
                    }),
                };
                match file {
                    Ok(file) => lock(&files).push(file),
                    Err(diagnostic) => lock(&diagnostics).push(diagnostic),
                }
                WalkState::Continue
            })
        });
    let files = files.into_inner();
    let diagnostics = diagnostics.into_inner();
    let mut symlinks = symlinks
        .into_inner()
        .unwrap_or_else(PoisonError::into_inner);
    symlinks.sort_unstable();
    (
        files.unwrap_or_else(PoisonError::into_inner),
        diagnostics.unwrap_or_else(PoisonError::into_inner),
        symlinks,
    )
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(super) fn normalize_repository_relative_path(
    workspace_root: &Path,
    path: &Path,
) -> FriggResult<String> {
    if let Some(relative) = repository_relative_path_string(workspace_root, path) {
        return Ok(relative);
    }

    let root_canonical = workspace_root.canonicalize().map_err(|err| {
        FriggError::Internal(format!(
            "failed to canonicalize semantic workspace root '{}': {err}",
            workspace_root.display()
        ))
    })?;
    if let Some(relative) = repository_relative_path_string(&root_canonical, path) {
        return Ok(relative);
    }

    if path.is_relative()
        && let Some(relative) = repository_relative_path_string_from_relative(path)
    {
        return Ok(relative);
    }

    let path_canonical = path.canonicalize().map_err(|err| {
        FriggError::Internal(format!(
            "failed to canonicalize semantic source path '{}': {err}",
            path.display()
        ))
    })?;
    repository_relative_path_string(&root_canonical, &path_canonical).ok_or_else(|| {
        FriggError::Internal(format!(
            "semantic chunk path '{}' escapes workspace root '{}'",
            path.display(),
            workspace_root.display()
        ))
    })
}

pub(super) fn normalize_deleted_repository_relative_path(
    workspace_root: &Path,
    path: &Path,
) -> FriggResult<Option<String>> {
    if let Some(relative) = repository_relative_path_string(workspace_root, path) {
        return Ok(Some(relative));
    }

    let root_canonical = workspace_root.canonicalize().map_err(|err| {
        FriggError::Internal(format!(
            "failed to canonicalize semantic workspace root '{}': {err}",
            workspace_root.display()
        ))
    })?;
    if let Some(relative) = repository_relative_path_string(&root_canonical, path) {
        return Ok(Some(relative));
    }

    if path.is_relative()
        && let Some(relative) = repository_relative_path_string_from_relative(path)
    {
        return Ok(Some(relative));
    }

    let path_canonical = match path.canonicalize() {
        Ok(path_canonical) => path_canonical,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => {
            return Err(FriggError::Internal(format!(
                "failed to canonicalize semantic source path '{}': {err}",
                path.display()
            )));
        }
    };

    Ok(repository_relative_path_string(
        &root_canonical,
        &path_canonical,
    ))
}

fn repository_relative_path_string(base: &Path, path: &Path) -> Option<String> {
    // Only normalized slash-separated paths can bypass component validation.
    if let Some((base, path)) = base.to_str().zip(path.to_str())
        && let Some(relative) = path.strip_prefix(base)
        && let Some(relative) = relative.strip_prefix('/')
        && !relative.contains('\\')
        && relative
            .split('/')
            .all(|part| !matches!(part, "" | "." | ".."))
    {
        return Some(relative.to_owned());
    }
    let relative = path.strip_prefix(base).ok()?;
    repository_relative_path_string_from_relative(relative)
}

fn repository_relative_path_string_from_relative(relative: &Path) -> Option<String> {
    let mut normalized = PathBuf::new();
    for component in relative.components() {
        match component {
            std::path::Component::CurDir => {}
            std::path::Component::Normal(part) => normalized.push(part),
            std::path::Component::ParentDir
            | std::path::Component::RootDir
            | std::path::Component::Prefix(_) => return None,
        }
    }
    Some(normalized.to_string_lossy().replace('\\', "/"))
}

fn frigg_walk_builder(root: &Path, follow_symlinks: bool, include_hidden: bool) -> WalkBuilder {
    let mut builder = WalkBuilder::new(root);
    builder
        .standard_filters(true)
        // A separate checkout owns its ignores. A subdirectory still inherits the repository's.
        .parents(!root.join(".git").exists())
        .require_git(false)
        .follow_links(follow_symlinks);
    if include_hidden {
        // Keep ignore rules active and prune internal trees even in nested repositories.
        builder.hidden(false).filter_entry(|entry| {
            entry.depth() == 0 || !matches!(entry.file_name().to_str(), Some(".git" | ".frigg"))
        });
    }
    builder
}

/// Size and content hash of a file below `root`, as a manifest records them.
pub(crate) fn stream_file_blake3_digest(
    root: &Path,
    path: &Path,
) -> std::io::Result<(u64, String)> {
    let mut file = workspace_file::open(root, path)?;
    let mut hasher = Hasher::new();
    let mut buffer = [0_u8; 64 * 1024];
    let mut total_bytes = 0_u64;

    loop {
        let bytes_read = file.read(&mut buffer)?;
        if bytes_read == 0 {
            break;
        }
        hasher.update(&buffer[..bytes_read]);
        total_bytes = total_bytes.saturating_add(bytes_read as u64);
    }

    Ok((total_bytes, hasher.finalize().to_hex().to_string()))
}

/// Matches by path. Changes to size, mtime or content hash count as modifications.
pub fn diff(old: &[FileDigest], new: &[FileDigest]) -> ManifestDiff {
    let mut added = Vec::new();
    let mut modified = Vec::new();
    let mut deleted = Vec::new();

    let mut old = in_path_order(old).into_iter().peekable();
    for new_entry in in_path_order(new) {
        let old_entry = next_with_path(
            &mut old,
            &new_entry.path,
            |entry| &entry.path,
            |gone| deleted.push(gone.clone()),
        );
        match old_entry {
            None => added.push(new_entry.clone()),
            Some(old_entry) if !same_manifest_record(old_entry, new_entry) => {
                modified.push(new_entry.clone())
            }
            Some(_) => {}
        }
    }
    deleted.extend(old.cloned());

    ManifestDiff {
        added,
        modified,
        deleted,
    }
}

pub(super) fn file_digest_to_manifest_entry(entry: &FileDigest) -> ManifestEntry {
    ManifestEntry {
        path: entry.path.to_string_lossy().to_string(),
        sha256: entry.hash_blake3_hex.clone(),
        size_bytes: entry.size_bytes,
        mtime_ns: entry.mtime_ns,
    }
}

/// The storage field `sha256` contains the manifest's BLAKE3 digest.
pub(super) fn file_digests(entries: Vec<ManifestEntry>) -> Vec<FileDigest> {
    let entries = entries.into_iter().map(|entry| FileDigest {
        path: PathBuf::from(entry.path),
        size_bytes: entry.size_bytes,
        mtime_ns: entry.mtime_ns,
        hash_blake3_hex: entry.sha256,
    });
    entries.collect()
}

/// Snapshot identity includes the repository id and ordered file digests, including mtimes.
pub(super) fn deterministic_snapshot_id(repository_id: &str, entries: &[FileDigest]) -> String {
    const ENTRIES_PER_HASH: usize = 1024;
    let hash_entries = |entries: &[FileDigest]| {
        let mut hasher = Hasher::new();
        for entry in entries {
            hasher.update(entry.path.to_string_lossy().as_bytes());
            hasher.update(&[0]);
            hasher.update(&entry.size_bytes.to_le_bytes());
            hasher.update(&[u8::from(entry.mtime_ns.is_some())]);
            hasher.update(&entry.mtime_ns.unwrap_or_default().to_le_bytes());
            hasher.update(entry.hash_blake3_hex.as_bytes());
            hasher.update(&[0]);
        }
        hasher.finalize()
    };
    let hashes = entries.par_chunks(ENTRIES_PER_HASH).map(hash_entries);
    let hashes = hashes.collect::<Vec<_>>();

    let mut hasher = Hasher::new();
    hasher.update(repository_id.as_bytes());
    for hash in hashes {
        hasher.update(hash.as_bytes());
    }
    format!("snapshot-{}", hasher.finalize().to_hex())
}

fn same_manifest_record(left: &FileDigest, right: &FileDigest) -> bool {
    left.size_bytes == right.size_bytes
        && left.mtime_ns == right.mtime_ns
        && left.hash_blake3_hex == right.hash_blake3_hex
}

fn metadata_matches_previous_digest(left: &FileMetadataDigest, right: &FileDigest) -> bool {
    left.size_bytes == right.size_bytes && left.mtime_ns == right.mtime_ns
}

fn normalize_dirty_hint_path(root: &Path, path: &Path) -> Option<PathBuf> {
    let normalized = if path.is_absolute() {
        path.strip_prefix(root)
            .ok()
            .map(|relative| root.join(relative))?
    } else {
        root.join(path)
    };
    (!hard_excluded_runtime_path(root, &normalized)).then_some(normalized)
}

fn in_path_order(entries: &[FileDigest]) -> Vec<&FileDigest> {
    let mut entries = entries.iter().collect::<Vec<_>>();
    entries.sort_by(|left, right| left.path.cmp(&right.path));
    entries
}

/// Consumes a path-sorted iterator through the match, passing earlier entries to `skip`.
pub(super) fn next_with_path<T>(
    entries: &mut Peekable<impl Iterator<Item = T>>,
    path: &Path,
    path_of: impl Fn(&T) -> &Path,
    mut skip: impl FnMut(T),
) -> Option<T> {
    loop {
        match path_of(entries.peek()?).cmp(path) {
            Ordering::Less => entries.next().map(&mut skip)?,
            Ordering::Equal => return entries.next(),
            Ordering::Greater => return None,
        }
    }
}

/// Metadata and hash break ties before duplicate paths are removed.
pub(crate) fn file_digest_order(left: &FileDigest, right: &FileDigest) -> std::cmp::Ordering {
    left.path
        .cmp(&right.path)
        .then(left.size_bytes.cmp(&right.size_bytes))
        .then(left.mtime_ns.cmp(&right.mtime_ns))
        .then(left.hash_blake3_hex.cmp(&right.hash_blake3_hex))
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

fn manifest_build_diagnostic_order(
    left: &ManifestBuildDiagnostic,
    right: &ManifestBuildDiagnostic,
) -> std::cmp::Ordering {
    left.path
        .cmp(&right.path)
        .then(left.kind.cmp(&right.kind))
        .then(left.message.cmp(&right.message))
}

fn system_time_to_unix_nanos(system_time: SystemTime) -> Option<u64> {
    system_time
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|duration| u64::try_from(duration.as_nanos()).ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_repository_relative_path_handles_deleted_absolute_path_under_relative_root()
    -> FriggResult<()> {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let missing_name = format!(
            ".frigg-missing-semantic-source-{nonce}-{}",
            std::process::id()
        );
        let absolute_missing = std::env::current_dir()
            .map_err(FriggError::Io)?
            .join(&missing_name);
        assert!(
            !absolute_missing.exists(),
            "test fixture path must not exist: {}",
            absolute_missing.display()
        );

        let normalized = normalize_repository_relative_path(Path::new("."), &absolute_missing)?;

        assert_eq!(normalized, missing_name);
        Ok(())
    }

    #[test]
    fn normalize_deleted_repository_relative_path_skips_missing_path_outside_root()
    -> FriggResult<()> {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let root = std::env::current_dir().map_err(FriggError::Io)?;
        let missing_outside_root =
            std::env::temp_dir().join(format!("frigg-stale-deleted-source-{nonce}"));
        assert!(
            !missing_outside_root.exists(),
            "test fixture path must not exist: {}",
            missing_outside_root.display()
        );

        let normalized = normalize_deleted_repository_relative_path(&root, &missing_outside_root)?;

        assert_eq!(normalized, None);
        Ok(())
    }
}
