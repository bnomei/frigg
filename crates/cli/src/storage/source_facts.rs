//! Per-file extraction results, kept across snapshots.
//!
//! A row belongs to a path and carries the key of the content and extractor that produced it, so
//! readers compare that key with the current file and never depend on which snapshot wrote the row.

use std::collections::HashSet;

use rusqlite::OptionalExtension;

use super::*;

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
            .prepare("SELECT path, content_key, facts FROM source_facts WHERE repository_id = ?1")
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

    /// Calls `read` with the path of each file that has facts, and with their content key.
    pub(crate) fn read_source_facts_keys(
        &self,
        repository_id: &str,
        mut read: impl FnMut(&str, &str),
    ) -> FriggResult<()> {
        self.conn
            .prepare("SELECT path, content_key FROM source_facts WHERE repository_id = ?1")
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
                "SELECT path, declared_names, used_names FROM source_facts
                 WHERE repository_id = ?1 AND length(declared_names) + length(used_names) > 0",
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
                "SELECT path FROM source_facts
                 WHERE repository_id = ?1 AND length(facts) = 0 ORDER BY path",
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
                "SELECT content_key, facts FROM source_facts WHERE repository_id = ?1 AND path = ?2",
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
        let bytes = |hashes: &[u32]| {
            let bytes = hashes.iter().flat_map(|hash| hash.to_le_bytes());
            bytes.collect::<Vec<_>>()
        };
        for batch in batches {
            let tx = self.conn.transaction().map_err(failed)?;
            {
                let mut insert = tx
                    .prepare(
                        "INSERT OR REPLACE INTO source_facts
                           (repository_id, path, content_key, declared_names, used_names, facts)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    )
                    .map_err(failed)?;
                for (record, names) in &batch {
                    insert
                        .execute((
                            repository_id,
                            &record.path,
                            &record.content_key,
                            bytes(&names.declared),
                            bytes(&names.used),
                            &record.facts,
                        ))
                        .map_err(failed)?;
                    outdated_paths.remove(&record.path);
                }
            }
            tx.commit().map_err(failed)?;
        }
        if outdated_paths.is_empty() {
            return Ok(());
        }
        let tx = self.conn.transaction().map_err(failed)?;
        {
            let mut delete = tx
                .prepare("DELETE FROM source_facts WHERE repository_id = ?1 AND path = ?2")
                .map_err(failed)?;
            for path in &outdated_paths {
                delete.execute((repository_id, path)).map_err(failed)?;
            }
        }
        tx.commit().map_err(failed)
    }
}
