//! Converts between indexer file digests and SQLite manifest records.

use std::path::{Path, PathBuf};

use crate::domain::FriggResult;
use crate::storage::Storage;

use super::super::manifest::{file_digest_to_manifest_entry, file_digests};
use super::super::{FileDigest, RepositoryManifest};

#[derive(Debug, Clone)]
/// Snapshot persistence for callers that do not need a multi-phase index session.
pub struct ManifestStore {
    storage: Storage,
}

impl ManifestStore {
    /// Records the database path without opening it.
    pub fn new(db_path: impl Into<PathBuf>) -> Self {
        Self {
            storage: Storage::new(db_path),
        }
    }

    /// Initializes empty storage or rebuilds an older Frigg schema.
    pub fn initialize(&self) -> FriggResult<()> {
        self.storage.initialize()
    }

    /// Registers or updates repository metadata before snapshot writes.
    pub fn upsert_repository(
        &self,
        repository_id: &str,
        root_path: &Path,
        display_name: &str,
    ) -> FriggResult<()> {
        self.storage
            .upsert_repository(repository_id, root_path, display_name)
    }

    /// Inserts or replaces the file list under the supplied snapshot id. This does
    /// not verify file contents or advance the hash check time.
    pub fn persist_snapshot_manifest(
        &self,
        repository_id: &str,
        snapshot_id: &str,
        entries: &[FileDigest],
    ) -> FriggResult<()> {
        let manifest_entries = entries
            .iter()
            .map(file_digest_to_manifest_entry)
            .collect::<Vec<_>>();
        self.storage
            .upsert_manifest(repository_id, snapshot_id, &manifest_entries)
    }

    /// Missing or damaged file lists return `None`.
    pub fn load_snapshot_manifest(
        &self,
        snapshot_id: &str,
    ) -> FriggResult<Option<Vec<FileDigest>>> {
        self.storage
            .load_manifest_for_snapshot(snapshot_id)
            .map(|entries| entries.map(file_digests))
    }

    /// A damaged latest snapshot returns `None` rather than an older snapshot.
    pub fn load_latest_manifest_for_repository(
        &self,
        repository_id: &str,
    ) -> FriggResult<Option<RepositoryManifest>> {
        self.storage
            .load_latest_manifest_for_repository(repository_id)
            .map(|snapshot| {
                snapshot.map(|snapshot| RepositoryManifest {
                    repository_id: snapshot.repository_id,
                    snapshot_id: snapshot.snapshot_id,
                    entries: file_digests(snapshot.entries),
                })
            })
    }

    /// Also removes rows linked by cascading foreign keys.
    pub fn delete_snapshot(&self, snapshot_id: &str) -> FriggResult<()> {
        self.storage.delete_snapshot(snapshot_id)
    }
}
