//! Per-file extraction results, kept across snapshots.
//!
//! A row belongs to a path and carries the key of the content and extractor that produced it, so
//! readers compare that key with the current file and never depend on which snapshot wrote the row.
//!
//! `source_facts` can have several versions for a path, and `current_facts` names the one that the
//! last index run saw. The others belong to a snapshot that is kept, because the files may go back to
//! it, as when someone switches between two branches.

use std::collections::HashSet;

use rusqlite::{OptionalExtension, Statement, Transaction};
use rustc_hash::FxHashMap;

use super::*;

/// Ids of the facts that belong to a kept snapshot. A damaged list has none, so their files are parsed.
const KEPT_FACTS: &str =
    "json_each(iif(json_valid(snapshot.kept_facts), snapshot.kept_facts, '[]'))";

impl StorageSession {
    /// Loads the stored facts, current or not, of the files whose path satisfies `wanted`.
    pub(crate) fn load_source_facts(
        &self,
        repository_id: &str,
        wanted: impl Fn(&str) -> bool,
    ) -> FriggResult<Vec<SourceFactsRecord>> {
        let failed = |err: rusqlite::Error| {
            FriggError::Internal(format!(
                "failed to load source facts for repository '{repository_id}': {err}"
            ))
        };
        let mut stmt = self
            .conn
            .prepare(
                "SELECT file.path, file.content_key, version.facts
                 FROM current_facts AS file JOIN source_facts AS version ON version.id = file.facts_id
                 WHERE file.repository_id = ?1",
            )
            .map_err(failed)?;
        stmt.query_and_then([repository_id], |row| {
            let path = row.get::<_, String>(0)?;
            if !wanted(&path) {
                return Ok(None);
            }
            Ok(Some(SourceFactsRecord {
                path,
                content_key: row.get(1)?,
                facts: row.get(2)?,
            }))
        })
        .map_err(failed)?
        .filter_map(Result::transpose)
        .collect::<Result<_, _>>()
        .map_err(failed)
    }

    /// Several kept branches can have different versions of the same path. Select by content
    /// without loading their parse results. A version shared by several snapshots occurs once.
    pub(crate) fn kept_source_facts_ids(
        &self,
        repository_id: &str,
        wanted: impl Fn(&str, &str) -> bool,
    ) -> rusqlite::Result<FxHashMap<String, i64>> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT path, content_key, id FROM source_facts
             WHERE repository_id = ?1 AND id IN (
                 SELECT kept.value FROM snapshot, {KEPT_FACTS} AS kept
                 WHERE snapshot.repository_id = ?1
             )"
        ))?;
        let mut rows = stmt.query([repository_id])?;
        let mut ids = FxHashMap::default();
        while let Some(row) = rows.next()? {
            let path = row.get_ref(0)?.as_str()?;
            if wanted(path, row.get_ref(1)?.as_str()?) {
                ids.insert(path.to_owned(), row.get(2)?);
            }
        }
        Ok(ids)
    }

    /// Ids can be reused after pruning. Return the actual path and key for the reader to check.
    pub(crate) fn load_kept_source_facts(
        &self,
        repository_id: &str,
        ids: &[i64],
    ) -> rusqlite::Result<Vec<SourceFactsRecord>> {
        let ids = serde_json::to_string(ids)
            .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
        self.conn
            .prepare(
                "SELECT path, content_key, facts FROM source_facts
                 WHERE repository_id = ?1 AND id IN (SELECT value FROM json_each(?2))",
            )?
            .query_map((repository_id, ids), |row| {
                Ok(SourceFactsRecord {
                    path: row.get(0)?,
                    content_key: row.get(1)?,
                    facts: row.get(2)?,
                })
            })?
            .collect()
    }

    /// Calls `read` with the path of each file that has facts, and with their content key.
    pub(crate) fn read_source_facts_keys(
        &self,
        repository_id: &str,
        mut read: impl FnMut(&str, &str),
    ) -> FriggResult<()> {
        self.conn
            .prepare("SELECT path, content_key FROM current_facts WHERE repository_id = ?1")
            .and_then(|mut stmt| {
                let mut rows = stmt.query([repository_id])?;
                while let Some(row) = rows.next()? {
                    read(row.get_ref(0)?.as_str()?, row.get_ref(1)?.as_str()?);
                }
                Ok(())
            })
            .map_err(|err| {
                FriggError::Internal(format!(
                    "failed to load the keys of source facts for repository '{repository_id}': {err}"
                ))
            })
    }

    /// Loads the names of the files that have any, by path.
    pub(crate) fn load_link_names(
        &self,
        repository_id: &str,
    ) -> FriggResult<Vec<(String, LinkNames)>> {
        let hashes = |bytes: &[u8]| {
            let hashes = bytes.as_chunks().0.iter();
            hashes.map(|hash| u32::from_le_bytes(*hash)).collect()
        };
        self.conn
            .prepare(
                "SELECT file.path, version.declared_names, version.used_names
                 FROM current_facts AS file JOIN source_facts AS version ON version.id = file.facts_id
                 WHERE file.repository_id = ?1
                     AND length(version.declared_names) + length(version.used_names) > 0",
            )
            .and_then(|mut stmt| {
                stmt.query_map([repository_id], |row| {
                    let names = LinkNames {
                        declared: hashes(row.get_ref(1)?.as_blob()?),
                        used: hashes(row.get_ref(2)?.as_blob()?),
                    };
                    Ok((row.get(0)?, names))
                })?
                .collect::<Result<_, _>>()
            })
            .map_err(|err| {
                FriggError::Internal(format!(
                    "failed to load the names of source facts for repository '{repository_id}': {err}"
                ))
            })
    }

    /// Lists the files on which the parser gave up. Their facts have no bytes.
    pub(crate) fn load_paths_without_tree(&self, repository_id: &str) -> FriggResult<Vec<String>> {
        let failed = |err: rusqlite::Error| {
            FriggError::Internal(format!(
                "failed to load files without a syntax tree for repository '{repository_id}': {err}"
            ))
        };
        self.conn
            .prepare(
                "SELECT path FROM source_facts AS version
                 WHERE repository_id = ?1 AND length(facts) = 0 AND EXISTS (
                     SELECT 1 FROM current_facts AS file
                     WHERE file.repository_id = version.repository_id AND file.path = version.path
                         AND file.facts_id = version.id
                 )
                 ORDER BY path",
            )
            .and_then(|mut stmt| {
                stmt.query_map([repository_id], |row| row.get(0))?
                    .collect::<Result<_, _>>()
            })
            .map_err(failed)
    }

    /// Loads the stored facts, current or not, of one file.
    pub(crate) fn load_file_source_facts(
        &self,
        repository_id: &str,
        path: &str,
    ) -> FriggResult<Option<SourceFactsRecord>> {
        self.conn
            .query_row(
                "SELECT file.content_key, version.facts
                 FROM current_facts AS file JOIN source_facts AS version ON version.id = file.facts_id
                 WHERE file.repository_id = ?1 AND file.path = ?2",
                (repository_id, path),
                |row| {
                    Ok(SourceFactsRecord {
                        path: path.to_owned(),
                        content_key: row.get(0)?,
                        facts: row.get(1)?,
                    })
                },
            )
            .optional()
            .map_err(|err| {
                FriggError::Internal(format!(
                    "failed to load source facts of '{path}' in repository '{repository_id}': {err}"
                ))
            })
    }

    /// Stores each of `batches` when it comes in, then removes the facts of those `outdated_paths`
    /// that got no new ones.
    ///
    /// Every row is right on its own, so other connections can use a batch at once, and a run that
    /// is stopped keeps what it has stored.
    pub(crate) fn update_source_facts(
        &mut self,
        repository_id: &str,
        mut outdated_paths: HashSet<String>,
        batches: impl IntoIterator<Item = Vec<(SourceFactsRecord, LinkNames)>>,
    ) -> FriggResult<()> {
        let failed = |err: rusqlite::Error| {
            FriggError::Internal(format!(
                "failed to update source facts for repository '{repository_id}': {err}"
            ))
        };
        let kept = self.load_kept_facts(repository_id).map_err(failed)?;
        for batch in batches {
            let tx = self.conn.transaction().map_err(failed)?;
            let mut writer = FactsWriter::new(&tx, repository_id, &kept).map_err(failed)?;
            for (record, names) in &batch {
                writer.replace(record, names).map_err(failed)?;
                outdated_paths.remove(&record.path);
            }
            drop(writer);
            tx.commit().map_err(failed)?;
        }
        if outdated_paths.is_empty() {
            return Ok(());
        }
        let tx = self.conn.transaction().map_err(failed)?;
        let mut writer = FactsWriter::new(&tx, repository_id, &kept).map_err(failed)?;
        for path in &outdated_paths {
            writer.delete(path).map_err(failed)?;
        }
        drop(writer);
        tx.commit().map_err(failed)
    }

    /// Ids of the facts that belong to kept snapshots.
    fn load_kept_facts(&self, repository_id: &str) -> rusqlite::Result<HashSet<i64>> {
        self.conn
            .prepare(&format!(
                "SELECT kept.value FROM snapshot, {KEPT_FACTS} AS kept
                 WHERE snapshot.repository_id = ?1"
            ))?
            .query_map([repository_id], |row| row.get(0))?
            .collect()
    }

    /// Keeps a snapshot and the facts of its files, which are the current ones, from being pruned. The
    /// files of the repository are about to become those of another snapshot.
    pub(crate) fn keep_snapshot(&self, repository_id: &str, snapshot_id: &str) -> FriggResult<()> {
        self.conn
            .execute(
                "UPDATE snapshot SET kept_facts = (
                     SELECT json_group_array(facts_id) FROM current_facts WHERE repository_id = ?1
                 )
                 WHERE snapshot_id = ?2 AND kept_facts IS NULL",
                (repository_id, snapshot_id),
            )
            .map(|_| ())
            .map_err(|err| {
                FriggError::Internal(format!(
                    "failed to keep snapshot '{snapshot_id}' of repository '{repository_id}': {err}"
                ))
            })
    }

    /// Kept snapshots of a repository, newest first.
    pub(crate) fn load_kept_snapshot_ids(&self, repository_id: &str) -> FriggResult<Vec<String>> {
        self.conn
            .prepare(
                "SELECT snapshot_id FROM snapshot
                 WHERE repository_id = ?1 AND kept_facts IS NOT NULL
                 ORDER BY created_at DESC, rowid DESC",
            )
            .and_then(|mut ids| {
                ids.query_map([repository_id], |row| row.get(0))?
                    .collect::<Result<_, _>>()
            })
            .map_err(|err| {
                FriggError::Internal(format!(
                    "failed to load the kept snapshots of repository '{repository_id}': {err}"
                ))
            })
    }

    /// Makes the facts of a kept snapshot the current ones again.
    pub(crate) fn take_back_facts(
        &mut self,
        repository_id: &str,
        snapshot_id: &str,
    ) -> FriggResult<()> {
        let failed = |err: rusqlite::Error| {
            FriggError::Internal(format!(
                "failed to take back the facts of snapshot '{snapshot_id}' of repository '{repository_id}': {err}"
            ))
        };
        let tx = self.conn.transaction().map_err(failed)?;
        // Current facts that no kept snapshot has come from a run that was stopped.
        tx.execute(
            &format!(
                "DELETE FROM source_facts WHERE id IN (
                     SELECT facts_id FROM current_facts WHERE repository_id = ?1
                     EXCEPT
                     SELECT kept.value FROM snapshot, {KEPT_FACTS} AS kept
                     WHERE snapshot.repository_id = ?1
                 )"
            ),
            [repository_id],
        )
        .map_err(failed)?;
        tx.execute(
            &format!(
                "DELETE FROM current_facts WHERE repository_id = ?1 AND facts_id NOT IN (
                     SELECT kept.value FROM snapshot, {KEPT_FACTS} AS kept
                     WHERE snapshot.snapshot_id = ?2
                 )"
            ),
            (repository_id, snapshot_id),
        )
        .map_err(failed)?;
        tx.execute(
            &format!(
                "INSERT OR REPLACE INTO current_facts (repository_id, path, content_key, facts_id)
                 SELECT repository_id, path, content_key, id FROM source_facts
                 WHERE repository_id = ?1 AND id IN (
                     SELECT kept.value FROM snapshot, {KEPT_FACTS} AS kept
                     WHERE snapshot.snapshot_id = ?2
                     EXCEPT SELECT facts_id FROM current_facts WHERE repository_id = ?1
                 )"
            ),
            (repository_id, snapshot_id),
        )
        .map_err(failed)?;
        tx.commit().map_err(failed)
    }

    /// Keeps only the `limit` newest kept snapshots, without `continued`, whose place a newer snapshot
    /// has taken. Facts that belong only to the others are deleted.
    pub(crate) fn release_kept_snapshots(
        &mut self,
        repository_id: &str,
        continued: Option<&str>,
        limit: usize,
    ) -> FriggResult<()> {
        release_kept_snapshots_on_connection(&mut self.conn, repository_id, continued, limit)
    }
}

/// Changes which facts are the current ones of a file.
struct FactsWriter<'a> {
    repository_id: &'a str,
    /// Facts that a kept snapshot has, which stay when they are no longer current.
    kept: &'a HashSet<i64>,
    delete_current: Statement<'a>,
    delete_version: Statement<'a>,
    insert_version: Statement<'a>,
    insert_current: Statement<'a>,
}

impl<'a> FactsWriter<'a> {
    fn new(
        tx: &'a Transaction<'_>,
        repository_id: &'a str,
        kept: &'a HashSet<i64>,
    ) -> rusqlite::Result<Self> {
        Ok(Self {
            repository_id,
            kept,
            delete_current: tx.prepare(
                "DELETE FROM current_facts WHERE repository_id = ?1 AND path = ?2
                 RETURNING facts_id",
            )?,
            delete_version: tx.prepare("DELETE FROM source_facts WHERE id = ?1")?,
            insert_version: tx.prepare(
                "INSERT INTO source_facts
                   (repository_id, path, content_key, declared_names, used_names, facts)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )?,
            insert_current: tx.prepare(
                "INSERT INTO current_facts (repository_id, path, content_key, facts_id)
                 VALUES (?1, ?2, ?3, last_insert_rowid())",
            )?,
        })
    }

    fn delete(&mut self, path: &str) -> rusqlite::Result<()> {
        let facts_id = self
            .delete_current
            .query_row((self.repository_id, path), |row| row.get(0))
            .optional()?;
        if let Some(facts_id) = facts_id.filter(|id| !self.kept.contains(id)) {
            self.delete_version.execute([facts_id])?;
        }
        Ok(())
    }

    fn replace(&mut self, record: &SourceFactsRecord, names: &LinkNames) -> rusqlite::Result<()> {
        let bytes = |hashes: &[u32]| {
            let bytes = hashes.iter().flat_map(|hash| hash.to_le_bytes());
            bytes.collect::<Vec<_>>()
        };
        self.delete(&record.path)?;
        self.insert_version.execute((
            self.repository_id,
            &record.path,
            &record.content_key,
            bytes(&names.declared),
            bytes(&names.used),
            &record.facts,
        ))?;
        self.insert_current
            .execute((self.repository_id, &record.path, &record.content_key))?;
        Ok(())
    }
}

pub(super) fn release_kept_snapshots_on_connection(
    conn: &mut Connection,
    repository_id: &str,
    continued: Option<&str>,
    limit: usize,
) -> FriggResult<()> {
    let failed = |err: rusqlite::Error| {
        FriggError::Internal(format!(
            "failed to release kept snapshots of repository '{repository_id}': {err}"
        ))
    };
    let tx = conn.transaction().map_err(failed)?;
    let released = tx
        .execute(
            "UPDATE snapshot SET kept_facts = NULL
             WHERE repository_id = ?1 AND kept_facts IS NOT NULL AND snapshot_id NOT IN (
                 SELECT snapshot_id FROM snapshot
                 WHERE repository_id = ?1 AND kept_facts IS NOT NULL AND snapshot_id IS NOT ?2
                 ORDER BY created_at DESC, rowid DESC LIMIT ?3
             )",
            (
                repository_id,
                continued,
                usize_to_i64(limit, "kept snapshots")?,
            ),
        )
        .map_err(failed)?;
    if released > 0 {
        tx.execute(
            &format!(
                "DELETE FROM source_facts WHERE repository_id = ?1 AND id NOT IN (
                     SELECT facts_id FROM current_facts WHERE repository_id = ?1
                     UNION ALL
                     SELECT kept.value FROM snapshot, {KEPT_FACTS} AS kept
                     WHERE snapshot.repository_id = ?1
                 )"
            ),
            [repository_id],
        )
        .map_err(failed)?;
    }
    tx.commit().map_err(failed)
}
