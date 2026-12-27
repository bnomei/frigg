//! Internal semantic row writes, audits, and head bookkeeping.
//!
//! Keeps chunk rows, embedding rows, and semantic heads consistent during replace and advance; internal helpers stay below the public semantic-store API.

use crate::domain::{FriggError, FriggResult};
use rusqlite::{Connection, OptionalExtension, Transaction};

#[cfg(test)]
use super::super::db_runtime::record_semantic_readiness_check;
use crate::storage::vector_store::{decode_f32_vector, encode_f32_vector, validate_embedding};
use crate::storage::{
    SNAPSHOT_KIND_MANIFEST, SemanticChunkEmbeddingRecord, SemanticHeadRecord,
    count_snapshots_for_repository_and_kind, usize_to_i64,
};

pub(super) fn validate_semantic_target(
    record: &SemanticChunkEmbeddingRecord,
    expected_provider: &str,
    expected_model: &str,
) -> FriggResult<()> {
    if record.provider != expected_provider {
        return Err(FriggError::InvalidInput(format!(
            "semantic chunk record provider mismatch: expected '{expected_provider}' found '{}'",
            record.provider
        )));
    }
    if record.model != expected_model {
        return Err(FriggError::InvalidInput(format!(
            "semantic chunk record model mismatch: expected '{expected_model}' found '{}'",
            record.model
        )));
    }

    Ok(())
}

pub(super) fn load_semantic_head_for_repository_model_on_connection(
    conn: &Connection,
    repository_id: &str,
    provider: &str,
    model: &str,
) -> FriggResult<Option<SemanticHeadRecord>> {
    conn.query_row(
        r#"
        SELECT repository_id, provider, model, covered_snapshot_id, live_chunk_count, last_refresh_reason
        FROM semantic_head
        WHERE repository_id = ?1 AND provider = ?2 AND model = ?3
        "#,
        (repository_id, provider, model),
        |row| {
            let live_chunk_count = row.get::<_, i64>(4).and_then(|value| {
                usize::try_from(value).map_err(|_| {
                    rusqlite::Error::FromSqlConversionFailure(
                        4,
                        rusqlite::types::Type::Integer,
                        Box::new(std::io::Error::new(
                            std::io::ErrorKind::InvalidData,
                            format!(
                                "semantic head live_chunk_count is negative for repository '{repository_id}' provider '{provider}' model '{model}': {value}"
                            ),
                        )),
                    )
                })
            })?;
            Ok(SemanticHeadRecord {
                repository_id: row.get(0)?,
                provider: row.get(1)?,
                model: row.get(2)?,
                covered_snapshot_id: row.get(3)?,
                live_chunk_count,
                last_refresh_reason: row.get(5)?,
            })
        },
    )
    .optional()
    .map_err(|err| {
        FriggError::Internal(format!(
            "failed to query semantic head for repository '{repository_id}' provider '{provider}' model '{model}': {err}"
        ))
    })
}

pub(super) fn load_ready_semantic_head_for_repository_snapshot_model_on_connection(
    conn: &Connection,
    repository_id: &str,
    snapshot_id: &str,
    provider: &str,
    model: &str,
) -> FriggResult<Option<SemanticHeadRecord>> {
    #[cfg(test)]
    record_semantic_readiness_check();

    let Some(head) = load_semantic_head_for_repository_model_on_connection(
        conn,
        repository_id,
        provider,
        model,
    )?
    else {
        return Ok(None);
    };
    if head.covered_snapshot_id != snapshot_id || head.live_chunk_count == 0 {
        return Ok(None);
    }
    Ok(Some(head))
}

pub(super) fn clear_live_semantic_corpus_for_repository_model(
    tx: &Transaction<'_>,
    repository_id: &str,
    provider: &str,
    model: &str,
) -> FriggResult<()> {
    tx.execute(
        r#"
        DELETE FROM semantic_chunk_embedding
        WHERE repository_id = ?1 AND provider = ?2 AND model = ?3
        "#,
        (repository_id, provider, model),
    )
    .map_err(|err| {
        FriggError::Internal(format!(
            "failed to clear semantic embeddings for repository '{repository_id}' provider '{provider}' model '{model}': {err}"
        ))
    })?;

    tx.execute(
        r#"
        DELETE FROM semantic_chunk
        WHERE repository_id = ?1 AND provider = ?2 AND model = ?3
        "#,
        (repository_id, provider, model),
    )
    .map_err(|err| {
        FriggError::Internal(format!(
            "failed to clear semantic chunks for repository '{repository_id}' provider '{provider}' model '{model}': {err}"
        ))
    })?;

    tx.execute(
        r#"
        DELETE FROM semantic_head
        WHERE repository_id = ?1 AND provider = ?2 AND model = ?3
        "#,
        (repository_id, provider, model),
    )
    .map_err(|err| {
        FriggError::Internal(format!(
            "failed to clear semantic head for repository '{repository_id}' provider '{provider}' model '{model}': {err}"
        ))
    })?;

    Ok(())
}

pub(super) fn insert_semantic_embeddings_for_records(
    tx: &Transaction<'_>,
    repository_id: &str,
    snapshot_id: &str,
    provider: &str,
    model: &str,
    records: &[SemanticChunkEmbeddingRecord],
) -> FriggResult<usize> {
    let mut insert_chunk_stmt = tx
        .prepare(
            r#"
            INSERT INTO semantic_chunk (
                repository_id,
                provider,
                model,
                chunk_id,
                snapshot_id,
                path,
                language,
                chunk_index,
                start_line,
                end_line,
                content_hash_blake3,
                content_text
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
            ON CONFLICT(repository_id, provider, model, chunk_id) DO UPDATE SET
                snapshot_id = excluded.snapshot_id,
                path = excluded.path,
                language = excluded.language,
                chunk_index = excluded.chunk_index,
                start_line = excluded.start_line,
                end_line = excluded.end_line,
                content_hash_blake3 = excluded.content_hash_blake3,
                content_text = excluded.content_text,
                updated_at = CURRENT_TIMESTAMP
            "#,
        )
        .map_err(|err| {
            FriggError::Internal(format!(
                "failed to prepare semantic chunk insert statement for repository '{repository_id}' provider '{provider}' model '{model}': {err}"
            ))
        })?;
    let mut insert_embedding_stmt = tx
        .prepare(
            r#"
            INSERT INTO semantic_chunk_embedding (
                repository_id,
                provider,
                model,
                chunk_id,
                snapshot_id,
                trace_id,
                embedding_blob,
                dimensions
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
            ON CONFLICT(repository_id, provider, model, chunk_id) DO UPDATE SET
                snapshot_id = excluded.snapshot_id,
                trace_id = excluded.trace_id,
                embedding_blob = excluded.embedding_blob,
                dimensions = excluded.dimensions,
                updated_at = CURRENT_TIMESTAMP
            "#,
        )
        .map_err(|err| {
            FriggError::Internal(format!(
                "failed to prepare semantic embedding insert statement for repository '{repository_id}' provider '{provider}' model '{model}': {err}"
            ))
        })?;

    let mut previous_chunk_record: Option<&SemanticChunkEmbeddingRecord> = None;
    let mut inserted_chunks = 0usize;
    for record in records {
        let duplicate_chunk_id = previous_chunk_record
            .map(|previous| previous.chunk_id == record.chunk_id)
            .unwrap_or(false);
        if duplicate_chunk_id {
            let previous =
                previous_chunk_record.expect("duplicate chunk rows require previous row");
            let shared_fields_match = previous.path == record.path
                && previous.language == record.language
                && previous.chunk_index == record.chunk_index
                && previous.start_line == record.start_line
                && previous.end_line == record.end_line
                && previous.content_hash_blake3 == record.content_hash_blake3
                && previous.content_text == record.content_text;
            if !shared_fields_match {
                return Err(FriggError::Internal(format!(
                    "semantic chunk record shared content mismatch for duplicate chunk_id '{}'",
                    record.chunk_id
                )));
            }
            previous_chunk_record = Some(record);
            continue;
        }

        insert_chunk_stmt
            .execute((
                repository_id,
                provider,
                model,
                record.chunk_id.as_str(),
                snapshot_id,
                record.path.as_str(),
                record.language.as_str(),
                usize_to_i64(record.chunk_index, "chunk_index")?,
                usize_to_i64(record.start_line, "start_line")?,
                usize_to_i64(record.end_line, "end_line")?,
                record.content_hash_blake3.as_str(),
                record.content_text.as_str(),
            ))
            .map_err(|err| {
                FriggError::Internal(format!(
                    "failed to insert semantic chunk for repository '{repository_id}' provider '{provider}' model '{model}': {err}"
                ))
            })?;
        let dimensions = record.embedding.len();
        let embedding_blob = encode_f32_vector(&record.embedding);
        insert_embedding_stmt
            .execute((
                repository_id,
                provider,
                model,
                record.chunk_id.as_str(),
                snapshot_id,
                record.trace_id.as_deref(),
                embedding_blob,
                usize_to_i64(dimensions, "dimensions")?,
            ))
            .map_err(|err| {
                FriggError::Internal(format!(
                    "failed to insert semantic embedding for repository '{repository_id}' provider '{provider}' model '{model}': {err}"
                ))
            })?;

        previous_chunk_record = Some(record);
        inserted_chunks = inserted_chunks.saturating_add(1);
    }

    drop(insert_embedding_stmt);
    drop(insert_chunk_stmt);
    Ok(inserted_chunks)
}

pub(super) fn upsert_semantic_head(
    tx: &Transaction<'_>,
    repository_id: &str,
    provider: &str,
    model: &str,
    covered_snapshot_id: &str,
    live_chunk_count: usize,
    last_refresh_reason: Option<&str>,
) -> FriggResult<()> {
    tx.execute(
        r#"
        INSERT INTO semantic_head (
            repository_id,
            provider,
            model,
            covered_snapshot_id,
            live_chunk_count,
            last_refresh_reason
        )
        VALUES (?1, ?2, ?3, ?4, ?5, ?6)
        ON CONFLICT(repository_id, provider, model) DO UPDATE SET
            covered_snapshot_id = excluded.covered_snapshot_id,
            live_chunk_count = excluded.live_chunk_count,
            last_refresh_reason = excluded.last_refresh_reason,
            updated_at = CURRENT_TIMESTAMP
        "#,
        (
            repository_id,
            provider,
            model,
            covered_snapshot_id,
            usize_to_i64(live_chunk_count, "live_chunk_count")?,
            last_refresh_reason,
        ),
    )
    .map_err(|err| {
        FriggError::Internal(format!(
            "failed to upsert semantic head for repository '{repository_id}' provider '{provider}' model '{model}': {err}"
        ))
    })?;

    Ok(())
}

pub(super) fn delete_live_semantic_rows_for_paths(
    tx: &Transaction<'_>,
    repository_id: &str,
    provider: &str,
    model: &str,
    paths: &[String],
) -> FriggResult<()> {
    for path in paths {
        tx.execute(
            r#"
            DELETE FROM semantic_chunk_embedding
            WHERE repository_id = ?1
              AND provider = ?2
              AND model = ?3
              AND chunk_id IN (
                SELECT chunk_id
                FROM semantic_chunk
                WHERE repository_id = ?1
                  AND provider = ?2
                  AND model = ?3
                  AND path = ?4
              )
            "#,
            (repository_id, provider, model, path),
        )
        .map_err(|err| {
            FriggError::Internal(format!(
                "failed to delete semantic embeddings for repository '{repository_id}' provider '{provider}' model '{model}' path '{path}': {err}"
            ))
        })?;
        tx.execute(
            r#"
            DELETE FROM semantic_chunk
            WHERE repository_id = ?1
              AND provider = ?2
              AND model = ?3
              AND path = ?4
            "#,
            (repository_id, provider, model, path),
        )
        .map_err(|err| {
            FriggError::Internal(format!(
                "failed to delete semantic chunks for repository '{repository_id}' provider '{provider}' model '{model}' path '{path}': {err}"
            ))
        })?;
    }

    Ok(())
}

pub(super) fn count_semantic_chunk_rows_for_repository_model(
    conn: &Connection,
    repository_id: &str,
    provider: &str,
    model: &str,
) -> FriggResult<usize> {
    let count: i64 = conn
        .query_row(
            r#"
            SELECT COUNT(*)
            FROM semantic_chunk
            WHERE repository_id = ?1 AND provider = ?2 AND model = ?3
            "#,
            (repository_id, provider, model),
            |row| row.get(0),
        )
        .map_err(|err| {
            FriggError::Internal(format!(
                "failed to count semantic chunk rows for repository '{repository_id}' provider '{provider}' model '{model}': {err}"
            ))
        })?;
    usize::try_from(count).map_err(|err| {
        FriggError::Internal(format!(
            "semantic chunk row count overflow for repository '{repository_id}' provider '{provider}' model '{model}': {err}"
        ))
    })
}

pub(super) fn count_semantic_embedding_rows_for_repository_model(
    conn: &Connection,
    repository_id: &str,
    provider: &str,
    model: &str,
) -> FriggResult<usize> {
    let count: i64 = conn
        .query_row(
            r#"
            SELECT COUNT(*)
            FROM semantic_chunk_embedding
            WHERE repository_id = ?1 AND provider = ?2 AND model = ?3
            "#,
            (repository_id, provider, model),
            |row| row.get(0),
        )
        .map_err(|err| {
            FriggError::Internal(format!(
                "failed to count semantic embedding rows for repository '{repository_id}' provider '{provider}' model '{model}': {err}"
            ))
        })?;
    usize::try_from(count).map_err(|err| {
        FriggError::Internal(format!(
            "semantic embedding row count overflow for repository '{repository_id}' provider '{provider}' model '{model}': {err}"
        ))
    })
}

/// Reads every embedding of the partition and checks that the vector scan can compare it.
pub(super) fn every_semantic_chunk_has_a_valid_embedding(
    conn: &Connection,
    repository_id: &str,
    provider: &str,
    model: &str,
) -> FriggResult<bool> {
    let audit_error = |err: rusqlite::Error| {
        FriggError::Internal(format!(
            "failed to audit semantic embeddings for repository '{repository_id}' provider '{provider}' model '{model}': {err}"
        ))
    };
    let mut statement = conn
        .prepare(
            r#"
            SELECT embedding.embedding_blob, embedding.dimensions
            FROM semantic_chunk AS chunk
            LEFT JOIN semantic_chunk_embedding AS embedding
              ON embedding.repository_id = chunk.repository_id
             AND embedding.provider = chunk.provider
             AND embedding.model = chunk.model
             AND embedding.chunk_id = chunk.chunk_id
            WHERE chunk.repository_id = ?1
              AND chunk.provider = ?2
              AND chunk.model = ?3
            "#,
        )
        .map_err(audit_error)?;
    let mut rows = statement
        .query((repository_id, provider, model))
        .map_err(audit_error)?;
    while let Some(row) = rows.next().map_err(audit_error)? {
        let blob = row.get::<_, Option<Vec<u8>>>(0).map_err(audit_error)?;
        let dimensions = row.get::<_, Option<i64>>(1).map_err(audit_error)?;
        let valid = blob
            .and_then(|blob| decode_f32_vector(&blob).ok())
            .is_some_and(|embedding| {
                dimensions == i64::try_from(embedding.len()).ok()
                    && validate_embedding(&embedding).is_ok()
            });
        if !valid {
            return Ok(false);
        }
    }
    Ok(true)
}

pub(super) fn count_manifest_snapshots_for_repository(
    conn: &Connection,
    repository_id: &str,
) -> FriggResult<usize> {
    count_snapshots_for_repository_and_kind(conn, repository_id, SNAPSHOT_KIND_MANIFEST)
}
