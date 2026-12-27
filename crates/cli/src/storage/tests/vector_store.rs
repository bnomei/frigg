//! Tests for the embeddings that storage accepts and for the explicit embedding audit.

use super::support::*;

const PROVIDER: &str = "openai";
const MODEL: &str = "text-embedding-3-small";

fn record(chunk_id: &str, embedding: &[f32]) -> SemanticChunkEmbeddingRecord {
    semantic_record(
        chunk_id,
        "repo-1",
        "snapshot-001",
        &format!("src/{chunk_id}.rs"),
        "rust",
        0,
        1,
        10,
        PROVIDER,
        MODEL,
        None,
        "hash",
        "fn a() {}",
        embedding,
    )
}

fn storage_with_two_chunks(test_name: &str) -> FriggResult<(PathBuf, Storage)> {
    let db_path = temp_db_path(test_name);
    let storage = Storage::new(&db_path);
    storage.initialize()?;
    storage.upsert_manifest(
        "repo-1",
        "snapshot-001",
        &[manifest_entry("src/a.rs", "hash-a", 10, Some(100))],
    )?;
    replace_semantic_records(
        &storage,
        "repo-1",
        "snapshot-001",
        &[
            record("chunk-a", &[1.0, 0.0]),
            record("chunk-b", &[1.0; DEFAULT_VECTOR_DIMENSIONS]),
        ],
    )?;
    Ok((db_path, storage))
}

#[test]
fn refuses_embeddings_that_cannot_be_compared_and_keeps_the_stored_ones() -> FriggResult<()> {
    let (db_path, storage) = storage_with_two_chunks("embedding-refused")?;

    for (embedding, reason) in [
        (vec![], "must not be empty"),
        (vec![1.0; DEFAULT_VECTOR_DIMENSIONS + 1], "1537 dimensions"),
        (vec![1.0, f32::NAN], "finite"),
        (vec![0.0; 384], "no usable length"),
        // The squared length of both is out of range for f32.
        (vec![1.0e-30, 0.0], "no usable length"),
        (vec![1.0e30, 0.0], "no usable length"),
    ] {
        let records = [
            record("chunk-a", &[1.0, 0.0]),
            record("chunk-c", &embedding),
        ];
        for error in [
            replace_semantic_records(&storage, "repo-1", "snapshot-001", &records),
            storage.advance_semantic_embeddings_for_repository(
                "repo-1",
                Some("snapshot-001"),
                "snapshot-001",
                PROVIDER,
                MODEL,
                &["src/chunk-c.rs".to_owned()],
                &[],
                &records,
            ),
        ] {
            let message = error.expect_err("embedding is refused").to_string();
            assert!(
                message.contains("'chunk-c'") && message.contains(reason),
                "{message}"
            );
        }
    }

    let health = storage.audit_semantic_embedding_partition("repo-1", PROVIDER, MODEL)?;
    assert_eq!((health.live_chunk_rows, health.live_embedding_rows), (2, 2));
    storage.validate_embeddings()?;

    cleanup_db(&db_path);
    Ok(())
}

#[test]
fn embedding_audit_rejects_missing_orphaned_and_damaged_embeddings() -> FriggResult<()> {
    for (case, damage) in [
        (
            "missing",
            "DELETE FROM semantic_chunk_embedding WHERE chunk_id = 'chunk-b'",
        ),
        (
            "orphaned",
            "DELETE FROM semantic_chunk WHERE chunk_id = 'chunk-b'",
        ),
        (
            "zero",
            "UPDATE semantic_chunk_embedding SET embedding_blob = zeroblob(8) WHERE chunk_id = 'chunk-a'",
        ),
        (
            "truncated",
            "UPDATE semantic_chunk_embedding SET embedding_blob = substr(embedding_blob, 1, 4) WHERE chunk_id = 'chunk-a'",
        ),
        (
            "partial value",
            "UPDATE semantic_chunk_embedding SET embedding_blob = substr(embedding_blob, 1, 7) WHERE chunk_id = 'chunk-a'",
        ),
    ] {
        let (db_path, storage) = storage_with_two_chunks("embedding-audit")?;
        storage.validate_embeddings()?;
        open_connection(&db_path)?
            .execute(damage, [])
            .map_err(|err| FriggError::Internal(format!("failed to damage embeddings: {err}")))?;

        storage.verify_runtime_readiness()?;
        let message = storage
            .validate_embeddings()
            .expect_err("audit rejects the damage")
            .to_string();
        assert!(
            message.contains(
                "invariant=semantic_chunks_have_valid_embeddings count=1 partitions=repo-1:openai:text-embedding-3-small"
            ),
            "{case}: {message}"
        );
        cleanup_db(&db_path);
    }
    Ok(())
}
