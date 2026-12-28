//! Per-file extraction results, kept across snapshots.
//!
//! A row belongs to a path and carries the key of the content and extractor that produced it, so
//! readers compare that key with the current file and never depend on which snapshot wrote the row.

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

    /// Removes the facts of `outdated_paths`, then stores `records`, in one transaction.
    pub(crate) fn update_source_facts(
        &mut self,
        repository_id: &str,
        outdated_paths: &[String],
        records: &[SourceFactsRecord],
    ) -> FriggResult<()> {
        if outdated_paths.is_empty() && records.is_empty() {
            return Ok(());
        }
        let failed = |err: rusqlite::Error| {
            FriggError::Internal(format!(
                "failed to update source facts for repository '{repository_id}': {err}"
            ))
        };
        let tx = self.conn.transaction().map_err(failed)?;
        {
            let mut delete = tx
                .prepare("DELETE FROM source_facts WHERE repository_id = ?1 AND path = ?2")
                .map_err(failed)?;
            for path in outdated_paths {
                delete.execute((repository_id, path)).map_err(failed)?;
            }
            let mut insert = tx
                .prepare(
                    "INSERT OR REPLACE INTO source_facts (repository_id, path, content_key, facts)
                     VALUES (?1, ?2, ?3, ?4)",
                )
                .map_err(failed)?;
            for record in records {
                insert
                    .execute((
                        repository_id,
                        &record.path,
                        &record.content_key,
                        &record.facts,
                    ))
                    .map_err(failed)?;
            }
        }
        tx.commit().map_err(failed)
    }
}
