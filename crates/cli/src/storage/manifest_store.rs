//! Repository and manifest snapshot persistence.
//!
//! Persists repository roots and manifest snapshot rows that anchor retrieval projections,
//! semantic heads, and MCP freshness checks. The files of a snapshot are stored in blocks that
//! snapshots share, so an edit writes one of them again and not the whole list.

use crate::context_efficiency::{
    ManifestMetadataCacheKey, ManifestMetadataSummary, cached_manifest_metadata_summary,
    store_manifest_metadata_summary,
};
use rusqlite::{OptionalExtension, Transaction, TransactionBehavior};

use super::projection_store::{
    Block, FILES_OF_SNAPSHOT, delete_unused_blocks, encode_blocks, hash_of_list, load_listed_rows,
    store_blocks,
};
use super::*;

impl Storage {
    /// Registers or updates a repository root and display name in durable storage.
    pub fn upsert_repository(
        &self,
        repository_id: &str,
        root_path: &std::path::Path,
        display_name: &str,
    ) -> FriggResult<()> {
        let conn = self.open_current_schema_connection()?;
        upsert_repository_on_connection(&conn, repository_id, root_path, display_name)
    }

    /// Writes one manifest snapshot (file digests) that anchors projections and semantic heads.
    pub fn upsert_manifest(
        &self,
        repository_id: &str,
        snapshot_id: &str,
        entries: &[ManifestEntry],
    ) -> FriggResult<()> {
        let mut conn = self.open_current_schema_connection()?;
        upsert_manifest_on_connection(&mut conn, repository_id, snapshot_id, entries)
    }

    /// Loads the files of a snapshot, ordered by path.
    ///
    /// Returns `None` if there is no such snapshot, or its list is damaged. An index run then takes
    /// every file as new.
    pub fn load_manifest_for_snapshot(
        &self,
        snapshot_id: &str,
    ) -> FriggResult<Option<Vec<ManifestEntry>>> {
        let conn = self.open_current_schema_connection()?;
        load_manifest_for_snapshot_on_connection(&conn, snapshot_id)
    }

    /// Returns the newest manifest snapshot for a repository, unless there is none or its list is
    /// damaged.
    pub fn load_latest_manifest_for_repository(
        &self,
        repository_id: &str,
    ) -> FriggResult<Option<RepositoryManifestSnapshot>> {
        let conn = self.open_current_schema_connection()?;
        load_latest_manifest_snapshot_for_repository(&conn, repository_id)
    }

    /// Id of the latest manifest snapshot, without loading its files.
    pub(crate) fn load_latest_manifest_snapshot_id(
        &self,
        repository_id: &str,
    ) -> FriggResult<Option<String>> {
        let conn = self.open_current_schema_connection()?;
        load_latest_manifest_snapshot_id_for_repository(&conn, repository_id)
    }

    /// Cached metadata summary for context-efficiency accounting over the latest manifest.
    #[allow(dead_code)]
    pub(crate) fn load_latest_context_efficiency_manifest_summary_for_repository(
        &self,
        repository_id: &str,
    ) -> FriggResult<Option<ManifestMetadataSummary>> {
        let conn = self.open_current_schema_connection()?;
        let Some(snapshot_id) =
            load_latest_manifest_snapshot_id_for_repository(&conn, repository_id)?
        else {
            return Ok(None);
        };
        let cache_key = ManifestMetadataCacheKey::from_storage_path(
            self.db_path(),
            repository_id,
            &snapshot_id,
        );
        if let Some(summary) = cached_manifest_metadata_summary(&cache_key) {
            return Ok(Some(summary));
        }

        let Some(entries) = load_manifest_for_snapshot_on_connection(&conn, &snapshot_id)? else {
            return Ok(None);
        };
        let entries = entries.into_iter().map(|entry| ManifestMetadataEntry {
            path: entry.path,
            size_bytes: entry.size_bytes,
            mtime_ns: entry.mtime_ns,
        });
        let snapshot = RepositoryManifestMetadataSnapshot {
            repository_id: repository_id.to_owned(),
            snapshot_id,
            entries: entries.collect(),
        };
        let summary = ManifestMetadataSummary::from_snapshot(&snapshot);
        store_manifest_metadata_summary(cache_key, summary.clone());
        Ok(Some(summary))
    }

    /// Deletes a manifest snapshot and cascade-linked rows; used by retention prune and rollback.
    pub fn delete_snapshot(&self, snapshot_id: &str) -> FriggResult<()> {
        let snapshot_id = snapshot_id.trim();
        if snapshot_id.is_empty() {
            return Err(FriggError::InvalidInput(
                "snapshot_id must not be empty".to_owned(),
            ));
        }

        let mut conn = self.open_current_schema_connection()?;
        let tx = conn.transaction().map_err(|err| {
            FriggError::Internal(format!(
                "failed to start snapshot delete transaction for '{snapshot_id}': {err}"
            ))
        })?;

        delete_snapshot_rows_in_transaction(&tx, snapshot_id)?;

        tx.commit().map_err(|err| {
            FriggError::Internal(format!(
                "failed to commit snapshot delete for '{snapshot_id}': {err}"
            ))
        })?;

        Ok(())
    }
}

impl StorageSession {
    /// Session-scoped repository upsert reusing the open index connection.
    pub(crate) fn upsert_repository(
        &self,
        repository_id: &str,
        root_path: &std::path::Path,
        display_name: &str,
    ) -> FriggResult<()> {
        upsert_repository_on_connection(&self.conn, repository_id, root_path, display_name)
    }

    /// Session-scoped manifest snapshot write for multi-phase index commits.
    pub(crate) fn upsert_manifest(
        &mut self,
        repository_id: &str,
        snapshot_id: &str,
        entries: &[ManifestEntry],
    ) -> FriggResult<()> {
        upsert_manifest_on_connection(&mut self.conn, repository_id, snapshot_id, entries)
    }

    /// Id of the latest manifest snapshot, without loading its files.
    pub(crate) fn load_latest_manifest_snapshot_id(
        &self,
        repository_id: &str,
    ) -> FriggResult<Option<String>> {
        load_latest_manifest_snapshot_id_for_repository(&self.conn, repository_id)
    }

    /// Session-scoped load of file digests for one snapshot.
    pub(crate) fn load_manifest_for_snapshot(
        &self,
        snapshot_id: &str,
    ) -> FriggResult<Option<Vec<ManifestEntry>>> {
        load_manifest_for_snapshot_on_connection(&self.conn, snapshot_id)
    }

    /// Loads the Unix time in nanoseconds at which, or after which, the files of a snapshot had the
    /// hashes in its list.
    pub(crate) fn load_files_checked_at(&self, snapshot_id: &str) -> FriggResult<Option<u64>> {
        let time_ns = self.conn.query_row(
            "SELECT files_checked_at FROM snapshot WHERE snapshot_id = ?1",
            [snapshot_id],
            |row| row.get::<_, Option<i64>>(0),
        );
        let time_ns = time_ns.optional().map_err(|err| {
            FriggError::Internal(format!(
                "failed to load when the files of snapshot '{snapshot_id}' were checked: {err}"
            ))
        })?;
        Ok(time_ns
            .flatten()
            .and_then(|time_ns| u64::try_from(time_ns).ok()))
    }

    pub(crate) fn save_files_checked_at(&self, snapshot_id: &str, time_ns: u64) -> FriggResult<()> {
        self.conn
            .execute(
                "UPDATE snapshot SET files_checked_at = ?2 WHERE snapshot_id = ?1",
                (snapshot_id, i64::try_from(time_ns).ok()),
            )
            .map(|_| ())
            .map_err(|err| {
                FriggError::Internal(format!(
                    "failed to save when the files of snapshot '{snapshot_id}' were checked: {err}"
                ))
            })
    }

    /// Session-scoped latest-manifest lookup without reopening storage.
    pub(crate) fn load_latest_manifest_for_repository(
        &self,
        repository_id: &str,
    ) -> FriggResult<Option<RepositoryManifestSnapshot>> {
        load_latest_manifest_snapshot_for_repository(&self.conn, repository_id)
    }

    /// Session-scoped snapshot delete for prune and semantic-failure rollback.
    pub(crate) fn delete_snapshot(&mut self, snapshot_id: &str) -> FriggResult<()> {
        let snapshot_id = snapshot_id.trim();
        if snapshot_id.is_empty() {
            return Err(FriggError::InvalidInput(
                "snapshot_id must not be empty".to_owned(),
            ));
        }

        let tx = self.conn.transaction().map_err(|err| {
            FriggError::Internal(format!(
                "failed to start snapshot delete transaction for '{snapshot_id}': {err}"
            ))
        })?;
        delete_snapshot_rows_in_transaction(&tx, snapshot_id)?;
        tx.commit().map_err(|err| {
            FriggError::Internal(format!(
                "failed to commit snapshot delete for '{snapshot_id}': {err}"
            ))
        })?;
        Ok(())
    }
}

fn upsert_repository_on_connection(
    conn: &Connection,
    repository_id: &str,
    root_path: &std::path::Path,
    display_name: &str,
) -> FriggResult<()> {
    let repository_id = repository_id.trim();
    if repository_id.is_empty() {
        return Err(FriggError::InvalidInput(
            "repository_id must not be empty".to_owned(),
        ));
    }

    let display_name = display_name.trim();
    if display_name.is_empty() {
        return Err(FriggError::InvalidInput(
            "display_name must not be empty".to_owned(),
        ));
    }

    conn.execute(
        r#"
        INSERT INTO repository (repository_id, root_path, display_name, created_at)
        VALUES (?1, ?2, ?3, STRFTIME('%Y-%m-%dT%H:%M:%fZ', 'now'))
        ON CONFLICT(repository_id) DO UPDATE SET
            root_path = excluded.root_path,
            display_name = excluded.display_name
        "#,
        (
            repository_id,
            root_path.to_string_lossy().into_owned(),
            display_name,
        ),
    )
    .map_err(|err| {
        FriggError::Internal(format!(
            "failed to upsert repository metadata for '{repository_id}': {err}"
        ))
    })?;

    Ok(())
}

fn upsert_manifest_on_connection(
    conn: &mut Connection,
    repository_id: &str,
    snapshot_id: &str,
    entries: &[ManifestEntry],
) -> FriggResult<()> {
    let (blocks, files_hash) = encode_files(entries)?;
    let failed = |step: &str, err: rusqlite::Error| {
        FriggError::Internal(format!(
            "failed to {step} snapshot '{snapshot_id}' in repository '{repository_id}': {err}"
        ))
    };
    // Blocks are looked up before they are written. Taking the write lock first keeps another
    // process from changing them in between.
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(|err| failed("start manifest upsert transaction for", err))?;
    tx.execute(
        r#"
        INSERT OR IGNORE INTO repository (repository_id, root_path, display_name, created_at)
        VALUES (?1, '/legacy-import', ?1, STRFTIME('%Y-%m-%dT%H:%M:%fZ', 'now'))
        "#,
        [repository_id],
    )
    .map_err(|err| failed("seed repository stub row for", err))?;
    // Files can come back as an earlier run saw them. The parse results are still those of the files in
    // between, so if this run is stopped, the next one must not find finished rows here.
    let newest = load_latest_manifest_snapshot_id_for_repository(&tx, repository_id)?;
    if newest.is_some_and(|newest| newest != snapshot_id) {
        tx.execute(
            "DELETE FROM retrieval_projection_head WHERE snapshot_id = ?1",
            [snapshot_id],
        )
        .map_err(|err| failed("delete the earlier rows of", err))?;
    }
    let files = store_blocks(&tx, &blocks).map_err(|err| failed("store the files of", err))?;
    tx.execute(
        r#"
        INSERT INTO snapshot (
            snapshot_id, repository_id, kind, revision, created_at, files, files_hash
        )
        VALUES (?1, ?2, 'manifest', NULL, STRFTIME('%Y-%m-%dT%H:%M:%fZ', 'now'), ?3, ?4)
        ON CONFLICT(snapshot_id) DO UPDATE SET
            repository_id = excluded.repository_id,
            created_at = excluded.created_at,
            files = excluded.files,
            files_hash = excluded.files_hash
        "#,
        (snapshot_id, repository_id, files, files_hash),
    )
    .map_err(|err| failed("upsert", err))?;
    tx.commit()
        .map_err(|err| failed("commit manifest upsert for", err))
}

/// Encodes the files of a snapshot, and returns their blocks and the hash of the list.
///
/// They are stored in the order that every index run lists them in: a folder and all that is in it
/// come before the names that only start like it.
fn encode_files(files: &[ManifestEntry]) -> FriggResult<(Vec<Block>, [u8; 32])> {
    let order = |left: &ManifestEntry, right: &ManifestEntry| {
        Path::new(&left.path).cmp(Path::new(&right.path))
    };
    let blocks = if files.is_sorted_by(|left, right| order(left, right).is_le()) {
        encode_blocks(files)?
    } else {
        let mut files = files.to_vec();
        files.sort_by(order);
        encode_blocks(&files)?
    };
    let files_hash = hash_of_list(blocks.iter().map(Block::hash));
    Ok((blocks, files_hash))
}

/// Changes the stored files of all snapshots, such as their folder after a copy of the database.
/// The next index run hashes all files, because their change times can come from another computer.
///
/// A damaged list stays as it is, so the next index run still takes every file as new.
pub fn rewrite_snapshot_files(
    tx: &Transaction<'_>,
    rewrite: impl Fn(&mut ManifestEntry),
) -> FriggResult<()> {
    let failed = |err: rusqlite::Error| {
        FriggError::Internal(format!("failed to rewrite the files of snapshots: {err}"))
    };
    let snapshot_ids: Vec<String> = tx
        .prepare("SELECT snapshot_id FROM snapshot")
        .and_then(|mut ids| ids.query_map([], |row| row.get(0))?.collect())
        .map_err(failed)?;
    for snapshot_id in snapshot_ids {
        let Some(mut files) = load_manifest_for_snapshot_on_connection(tx, &snapshot_id)? else {
            continue;
        };
        files.iter_mut().for_each(&rewrite);
        let (blocks, files_hash) = encode_files(&files)?;
        let files = store_blocks(tx, &blocks).map_err(failed)?;
        tx.execute(
            "UPDATE snapshot SET files = ?2, files_hash = ?3, files_checked_at = NULL
             WHERE snapshot_id = ?1",
            (snapshot_id, files, files_hash),
        )
        .map_err(failed)?;
    }
    delete_unused_blocks(tx).map_err(failed)?;
    Ok(())
}

fn load_manifest_for_snapshot_on_connection(
    conn: &Connection,
    snapshot_id: &str,
) -> FriggResult<Option<Vec<ManifestEntry>>> {
    let snapshot = load_snapshot_with_files(conn, "?1", snapshot_id)?;
    Ok(snapshot.map(|(_, entries)| entries))
}

fn load_latest_manifest_snapshot_for_repository(
    conn: &Connection,
    repository_id: &str,
) -> FriggResult<Option<RepositoryManifestSnapshot>> {
    let latest = "SELECT snapshot_id FROM snapshot WHERE repository_id = ?1 AND kind = 'manifest'
                  ORDER BY created_at DESC, rowid DESC LIMIT 1";
    let snapshot = load_snapshot_with_files(conn, latest, repository_id)?;
    Ok(
        snapshot.map(|(snapshot_id, entries)| RepositoryManifestSnapshot {
            repository_id: repository_id.to_owned(),
            snapshot_id,
            entries,
        }),
    )
}

/// Loads the snapshot whose id the SQL expression `snapshot_id` finds for `id`.
///
/// Returns `None` if its files are damaged. With a wrong list, a run would miss changes or report
/// wrong ones.
fn load_snapshot_with_files(
    conn: &Connection,
    snapshot_id: &str,
    id: &str,
) -> FriggResult<Option<(String, Vec<ManifestEntry>)>> {
    let condition = format!("owner.snapshot_id = ({snapshot_id})");
    load_listed_rows(conn, &FILES_OF_SNAPSHOT, &condition, [id], |_| true)
}

pub(super) fn delete_snapshot_rows_in_transaction(
    tx: &Transaction<'_>,
    snapshot_id: &str,
) -> FriggResult<()> {
    let active_semantic_heads: i64 = tx
        .query_row(
            "SELECT COUNT(*) FROM semantic_head WHERE covered_snapshot_id = ?1",
            [snapshot_id],
            |row| row.get(0),
        )
        .map_err(|err| {
            FriggError::Internal(format!(
                "failed to query semantic head coverage for snapshot '{snapshot_id}': {err}"
            ))
        })?;
    if active_semantic_heads > 0 {
        return Err(FriggError::InvalidInput(format!(
            "cannot delete snapshot '{snapshot_id}' because it is still covered by the active live semantic corpus; refresh semantics to a newer snapshot or clear the semantic head first"
        )));
    }

    tx.execute(
        "DELETE FROM retrieval_projection_head WHERE snapshot_id = ?1",
        [snapshot_id],
    )
    .map_err(|err| {
        FriggError::Internal(format!(
            "failed to delete retrieval projection head rows for snapshot '{snapshot_id}': {err}"
        ))
    })?;

    tx.execute("DELETE FROM snapshot WHERE snapshot_id = ?1", [snapshot_id])
        .map_err(|err| {
            FriggError::Internal(format!(
                "failed to delete snapshot metadata for '{snapshot_id}': {err}"
            ))
        })?;

    delete_unused_blocks(tx).map_err(|err| {
        FriggError::Internal(format!(
            "failed to delete the blocks only snapshot '{snapshot_id}' used: {err}"
        ))
    })?;

    Ok(())
}
