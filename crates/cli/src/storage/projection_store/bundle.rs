//! Atomic retrieval projection bundle replace, load, and freshness checks.
//!
//! Replaces or loads the full projection family set atomically and verifies required families
//! before search serves a snapshot.

use crate::domain::{FriggError, FriggResult};
use crate::storage::{
    RetrievalProjectionBundle, RetrievalProjectionHeadRecord, Storage, StorageSession,
    db_runtime::{i64_to_u64, load_latest_manifest_snapshot_id_for_repository, usize_to_i64},
};
use rusqlite::{OptionalExtension, TransactionBehavior};
use std::collections::{BTreeMap, BTreeSet};

use super::blocks::{
    Block, ProjectionRow, ROWS_OF_HEAD, StoredHead, change_family, delete_unused_blocks,
    encode_family, hash_of_list, load_heads, load_listed_rows, store_blocks,
};
use super::common::normalize_repository_snapshot_ids;

const REQUIRED_RETRIEVAL_PROJECTION_FAMILIES: &[&str] = &[
    "path_witness",
    "test_subject",
    "entrypoint_surface",
    "path_relation",
    "subtree_coverage",
    "path_surface_term",
    "path_anchor_sketch",
];

/// A snapshot whose rows the next one can take over, except those of files that differ.
pub(crate) struct ProjectionBase {
    pub(crate) snapshot_id: String,
    /// Files whose rows are of another text than the one in the file list of the snapshot.
    pub(crate) outdated_paths: Vec<String>,
    heads: BTreeMap<String, StoredHead>,
}

impl ProjectionBase {
    pub(crate) fn has_scip_files(&self) -> bool {
        self.heads.values().any(|head| !head.scip_key.is_empty())
    }
}

impl Storage {
    /// Atomically replaces all retrieval projection families for a manifest snapshot.
    pub fn replace_retrieval_projection_bundle_for_repository_snapshot(
        &self,
        repository_id: &str,
        snapshot_id: &str,
        bundle: RetrievalProjectionBundle,
    ) -> FriggResult<()> {
        self.open_session()?
            .replace_retrieval_projection_bundle_for_repository_snapshot(
                repository_id,
                snapshot_id,
                bundle,
            )
    }

    /// Loads the projection-family head row for one family in a manifest snapshot.
    pub fn load_retrieval_projection_head_for_repository_snapshot_family(
        &self,
        repository_id: &str,
        snapshot_id: &str,
        family: &str,
    ) -> FriggResult<Option<RetrievalProjectionHeadRecord>> {
        let (repository_id, snapshot_id, family) =
            super::common::normalize_repository_snapshot_family_ids(
                repository_id,
                snapshot_id,
                family,
            )?;

        let conn = self.open_current_schema_connection()?;
        conn.query_row(
            r#"
            SELECT family, heuristic_version, row_count
            FROM retrieval_projection_head
            WHERE repository_id = ?1 AND snapshot_id = ?2 AND family = ?3
            "#,
            (repository_id.as_str(), snapshot_id.as_str(), family.as_str()),
            |row| {
                let row_count = row.get::<_, i64>(2)?;
                Ok(RetrievalProjectionHeadRecord {
                    family: row.get(0)?,
                    heuristic_version: row.get(1)?,
                    row_count: i64_to_u64(row_count, "row_count")? as usize,
                })
            },
        )
        .optional()
        .map_err(|err| {
            FriggError::Internal(format!(
                "failed to load retrieval projection head for repository '{repository_id}' snapshot '{snapshot_id}' family '{family}': {err}"
            ))
        })
    }

    /// Loads the key of the SCIP files that a snapshot's projections were built from.
    pub(crate) fn load_projection_scip_key(
        &self,
        repository_id: &str,
        snapshot_id: &str,
    ) -> FriggResult<Option<String>> {
        self.open_current_schema_connection()?
            .query_row(
                "SELECT scip_key FROM retrieval_projection_head
                 WHERE repository_id = ?1 AND snapshot_id = ?2 LIMIT 1",
                (repository_id, snapshot_id),
                |row| row.get(0),
            )
            .optional()
            .map_err(|err| {
                FriggError::Internal(format!(
                    "failed to load the SCIP key of the projections for repository '{repository_id}' snapshot '{snapshot_id}': {err}"
                ))
            })
    }

    /// Returns the newest snapshot that has search rows of the expected versions. The files of a
    /// snapshot are stored before its rows, so while an index run builds them this is the snapshot
    /// before it. Rows of other versions do not count, because each query would build them again.
    pub(crate) fn load_newest_searchable_snapshot_id(
        &self,
        repository_id: &str,
        expected_versions: &[(&str, i64)],
    ) -> FriggResult<Option<String>> {
        let conn = self.open_current_schema_connection()?;
        newest_searchable_snapshot_id(&conn, repository_id, None, expected_versions)
    }

    /// Lists required projection families that have no head row for the snapshot.
    pub fn missing_retrieval_projection_families_for_repository_snapshot(
        &self,
        repository_id: &str,
        snapshot_id: &str,
    ) -> FriggResult<Vec<String>> {
        let (repository_id, snapshot_id) =
            normalize_repository_snapshot_ids(repository_id, snapshot_id)?;

        let conn = self.open_current_schema_connection()?;
        let mut stmt = conn
            .prepare(
                r#"
                SELECT family
                FROM retrieval_projection_head
                WHERE repository_id = ?1 AND snapshot_id = ?2
                "#,
            )
            .map_err(|err| {
                FriggError::Internal(format!(
                    "failed to prepare retrieval projection family presence query for repository '{repository_id}' snapshot '{snapshot_id}': {err}"
                ))
            })?;
        let present_families = stmt
            .query_map((repository_id.as_str(), snapshot_id.as_str()), |row| row.get::<_, String>(0))
            .map_err(|err| {
                FriggError::Internal(format!(
                    "failed to query retrieval projection family presence for repository '{repository_id}' snapshot '{snapshot_id}': {err}"
                ))
            })?
            .collect::<Result<std::collections::BTreeSet<_>, _>>()
            .map_err(|err| {
                FriggError::Internal(format!(
                    "failed to decode retrieval projection family presence for repository '{repository_id}' snapshot '{snapshot_id}': {err}"
                ))
            })?;

        Ok(REQUIRED_RETRIEVAL_PROJECTION_FAMILIES
            .iter()
            .filter(|family| !present_families.contains(**family))
            .map(|family| (*family).to_owned())
            .collect())
    }

    /// Returns projection families that are absent, behind the requested heuristic epoch, built from
    /// other SCIP files, or whose list of blocks is damaged.
    pub fn stale_or_missing_retrieval_projection_families_for_repository_snapshot(
        &self,
        repository_id: &str,
        snapshot_id: &str,
        expected_versions: &[(&str, i64)],
        scip_key: &str,
    ) -> FriggResult<Vec<String>> {
        let conn = self.open_current_schema_connection()?;
        stale_or_missing_retrieval_projection_families_on_connection(
            &conn,
            repository_id,
            snapshot_id,
            expected_versions,
            scip_key,
        )
    }
}

impl StorageSession {
    /// Session-scoped atomic replace of the full retrieval projection bundle for a snapshot.
    pub(crate) fn replace_retrieval_projection_bundle_for_repository_snapshot(
        &mut self,
        repository_id: &str,
        snapshot_id: &str,
        bundle: RetrievalProjectionBundle,
    ) -> FriggResult<()> {
        let (repository_id, snapshot_id) =
            normalize_repository_snapshot_ids(repository_id, snapshot_id)?;

        let bundle = encode_bundle(bundle)?;
        // Blocks are looked up before they are written. Taking the write lock first keeps another
        // process from changing them in between.
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|err| {
                FriggError::Internal(format!(
                    "failed to start retrieval projection replace transaction for repository '{repository_id}' snapshot '{snapshot_id}': {err}"
                ))
            })?;

        write_bundle(&tx, &repository_id, &snapshot_id, &bundle)?;
        tx.commit().map_err(|err| {
            FriggError::Internal(format!(
                "failed to commit retrieval projection bundle replace for repository '{repository_id}' snapshot '{snapshot_id}': {err}"
            ))
        })?;

        Ok(())
    }

    /// Replaces the bundle of `snapshot_id`, unless the repository has a newer snapshot by now.
    /// Returns whether it was written.
    pub(crate) fn replace_retrieval_projection_bundle_if_latest_snapshot(
        &mut self,
        repository_id: &str,
        snapshot_id: &str,
        bundle: RetrievalProjectionBundle,
    ) -> FriggResult<bool> {
        let failed = |err: rusqlite::Error| {
            FriggError::Internal(format!(
                "failed to replace projections of the latest snapshot '{snapshot_id}' for repository '{repository_id}': {err}"
            ))
        };
        let bundle = encode_bundle(bundle)?;
        // Taking the write lock first keeps other processes from adding a snapshot after the check.
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(failed)?;
        let latest = load_latest_manifest_snapshot_id_for_repository(&tx, repository_id)?;
        if latest.as_deref() != Some(snapshot_id) {
            return Ok(false);
        }
        write_bundle(&tx, repository_id, snapshot_id, &bundle)?;
        tx.commit().map_err(failed)?;
        Ok(true)
    }

    /// Returns the newest snapshot with rows of the expected versions, if they were built from the
    /// SCIP files that `scip_key` names and no list of them is damaged. With `snapshot_id` it returns
    /// this one or none.
    pub(crate) fn load_projection_base(
        &self,
        repository_id: &str,
        snapshot_id: Option<&str>,
        expected_versions: &[(&str, i64)],
        scip_key: &str,
    ) -> FriggResult<Option<ProjectionBase>> {
        let newest = newest_searchable_snapshot_id(
            &self.conn,
            repository_id,
            snapshot_id,
            expected_versions,
        )?;
        let Some(snapshot_id) = newest else {
            return Ok(None);
        };
        let heads = load_heads(&self.conn, repository_id, &snapshot_id, None).map_err(|err| {
            FriggError::Internal(format!(
                "failed to load the projection heads of repository '{repository_id}' snapshot '{snapshot_id}': {err}"
            ))
        })?;
        let can_be_taken_over =
            |head: &StoredHead| head.scip_key == scip_key && head.blocks.is_some();
        if !heads.values().all(can_be_taken_over) {
            return Ok(None);
        }
        // Every head of a snapshot has the same.
        let outdated_paths = heads
            .values()
            .next()
            .map(|head| head.outdated_paths.as_str());
        let outdated_paths = outdated_paths.and_then(|paths| serde_json::from_str(paths).ok());
        Ok(outdated_paths.map(|outdated_paths| ProjectionBase {
            snapshot_id,
            outdated_paths,
            heads,
        }))
    }

    /// Stores the rows of a snapshot as those of `base` with some changes. Returns `false` without
    /// storing anything if rows of `base` are damaged, or another process replaced them.
    ///
    /// `bundle` has the heads and rows of the families that were built again, the search terms and
    /// anchors of `files`, and rows without a head of the files that it names for them. A removed file
    /// has none.
    pub(crate) fn change_retrieval_projections_of_snapshot(
        &mut self,
        repository_id: &str,
        base: &ProjectionBase,
        snapshot_id: &str,
        files: &BTreeSet<&str>,
        mut bundle: RetrievalProjectionBundle,
    ) -> FriggResult<bool> {
        let failed = |err: rusqlite::Error| {
            FriggError::Internal(format!(
                "failed to change projections of snapshot '{}' into those of '{snapshot_id}' for repository '{repository_id}': {err}",
                base.snapshot_id
            ))
        };
        let built_again = bundle.heads.iter().map(|head| head.family.clone());
        let built_again = built_again.collect::<BTreeSet<_>>();
        let mut taken_over = Vec::new();
        for (family, head) in &base.heads {
            if built_again.contains(family) {
                continue;
            }
            let blocks = head.blocks.as_deref().unwrap_or_default();
            let Ok(row_count) = usize::try_from(head.row_count) else {
                return Ok(false);
            };
            let changed = change_family(&self.conn, family, blocks, row_count, files, &mut bundle)?;
            let Some((blocks, row_count)) = changed else {
                return Ok(false);
            };
            let head = RetrievalProjectionHeadRecord {
                family: family.clone(),
                heuristic_version: head.heuristic_version,
                row_count,
            };
            taken_over.push((head, blocks));
        }
        let mut bundle = encode_bundle(bundle)?;
        bundle.families.extend(taken_over);

        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(failed)?;
        // Blocks stay as long as a head lists them, so those of the base are still there with it.
        let heads = load_heads(&tx, repository_id, &base.snapshot_id, None).map_err(failed)?;
        if heads != base.heads {
            return Ok(false);
        }
        write_bundle(&tx, repository_id, snapshot_id, &bundle)?;
        tx.commit().map_err(failed)?;
        Ok(true)
    }

    /// Loads the `wanted` rows of a family. Returns `None` if the rows of `base` are damaged, or another
    /// process deleted them.
    pub(crate) fn load_rows_of_base<R: ProjectionRow>(
        &self,
        base: &ProjectionBase,
        wanted: impl Fn(&R) -> bool + Sync,
    ) -> FriggResult<Option<Vec<R>>> {
        let rows = load_listed_rows(
            &self.conn,
            &ROWS_OF_HEAD,
            "owner.snapshot_id = ?1 AND owner.family = ?2",
            (&base.snapshot_id, R::FAMILY),
            wanted,
        )?;
        Ok(rows.map(|(_, rows)| rows))
    }

    /// Session-scoped freshness check against heuristic versions per family and the SCIP files.
    pub(crate) fn stale_or_missing_retrieval_projection_families_for_repository_snapshot(
        &self,
        repository_id: &str,
        snapshot_id: &str,
        expected_versions: &[(&str, i64)],
        scip_key: &str,
    ) -> FriggResult<Vec<String>> {
        stale_or_missing_retrieval_projection_families_on_connection(
            &self.conn,
            repository_id,
            snapshot_id,
            expected_versions,
            scip_key,
        )
    }
}

fn stale_or_missing_retrieval_projection_families_on_connection(
    conn: &rusqlite::Connection,
    repository_id: &str,
    snapshot_id: &str,
    expected_versions: &[(&str, i64)],
    scip_key: &str,
) -> FriggResult<Vec<String>> {
    let (repository_id, snapshot_id) =
        normalize_repository_snapshot_ids(repository_id, snapshot_id)?;

    let heads = load_heads(conn, &repository_id, &snapshot_id, None).map_err(|err| {
        FriggError::Internal(format!(
            "failed to check the retrieval projections of repository '{repository_id}' snapshot '{snapshot_id}': {err}"
        ))
    })?;
    Ok(expected_versions
        .iter()
        .filter(|(family, version)| {
            heads.get(*family).is_none_or(|head| {
                head.heuristic_version != *version
                    || head.scip_key != scip_key
                    || head.blocks.is_none()
            })
        })
        .map(|(family, _)| (*family).to_owned())
        .collect())
}

fn newest_searchable_snapshot_id(
    conn: &rusqlite::Connection,
    repository_id: &str,
    snapshot_id: Option<&str>,
    expected_versions: &[(&str, i64)],
) -> FriggResult<Option<String>> {
    let versions = expected_versions
        .iter()
        .map(|(family, version)| format!("('{family}', {version})"))
        .collect::<Vec<_>>()
        .join(", ");
    conn.query_row(
        &format!(
            "SELECT snapshot_id FROM snapshot
             WHERE repository_id = ?1 AND kind = 'manifest' AND snapshot_id = coalesce(?3, snapshot_id)
                 AND ?2 = (
                 SELECT COUNT(*) FROM retrieval_projection_head AS head
                 WHERE head.repository_id = ?1 AND head.snapshot_id = snapshot.snapshot_id
                     AND (family, heuristic_version) IN (VALUES {versions})
             )
             ORDER BY created_at DESC, rowid DESC LIMIT 1"
        ),
        (
            repository_id,
            usize_to_i64(expected_versions.len(), "family count")?,
            snapshot_id,
        ),
        |row| row.get(0),
    )
    .optional()
    .map_err(|err| {
        FriggError::Internal(format!(
            "failed to find the newest searchable snapshot of repository '{repository_id}': {err}"
        ))
    })
}

/// Heads of a bundle with their encoded rows. Rows without a head are not stored.
struct EncodedBundle {
    scip_key: String,
    outdated_paths: String,
    families: Vec<(RetrievalProjectionHeadRecord, Vec<Block>)>,
}

/// Encodes a bundle before its transaction starts, so the write lock is not held for it.
fn encode_bundle(mut bundle: RetrievalProjectionBundle) -> FriggResult<EncodedBundle> {
    let mut heads = std::mem::take(&mut bundle.heads);
    heads.sort_by(|left, right| left.family.cmp(&right.family));
    heads.dedup_by(|left, right| left.family == right.family);
    Ok(EncodedBundle {
        families: heads
            .into_iter()
            .map(|head| {
                let blocks = encode_family(&mut bundle, &head.family)?;
                Ok((head, blocks))
            })
            .collect::<FriggResult<_>>()?,
        scip_key: bundle.scip_key,
        outdated_paths: serde_json::Value::from(bundle.outdated_paths).to_string(),
    })
}

/// Replaces the heads of a snapshot inside the caller's transaction and stores their new blocks.
fn write_bundle(
    tx: &rusqlite::Transaction<'_>,
    repository_id: &str,
    snapshot_id: &str,
    bundle: &EncodedBundle,
) -> FriggResult<()> {
    let failed = |err: rusqlite::Error| {
        FriggError::Internal(format!(
            "failed to store retrieval projections for repository '{repository_id}' snapshot '{snapshot_id}': {err}"
        ))
    };
    let replaced = tx
        .execute(
            "DELETE FROM retrieval_projection_head WHERE repository_id = ?1 AND snapshot_id = ?2",
            (repository_id, snapshot_id),
        )
        .map_err(failed)?;
    let mut insert_head = tx
        .prepare(
            "INSERT INTO retrieval_projection_head (
               repository_id, snapshot_id, family, heuristic_version, row_count, scip_key,
               outdated_paths, blocks, blocks_hash
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        )
        .map_err(failed)?;
    for (head, blocks) in &bundle.families {
        let list_hash = hash_of_list(blocks.iter().map(Block::hash));
        let blocks = store_blocks(tx, blocks).map_err(failed)?;
        insert_head
            .execute((
                repository_id,
                snapshot_id,
                &head.family,
                head.heuristic_version,
                usize_to_i64(head.row_count, "row_count")?,
                &bundle.scip_key,
                &bundle.outdated_paths,
                blocks,
                list_hash,
            ))
            .map_err(failed)?;
    }
    if replaced > 0 {
        delete_unused_blocks(tx).map_err(failed)?;
    }
    Ok(())
}
