//! Validation, ordering, and blob encoding of the embedding rows in `semantic_chunk_embedding`.

use super::*;

pub(super) fn validate_semantic_chunk_embedding_record(
    record: &SemanticChunkEmbeddingRecord,
    expected_repository_id: &str,
    expected_snapshot_id: &str,
) -> FriggResult<()> {
    if record.chunk_id.trim().is_empty() {
        return Err(FriggError::InvalidInput(
            "semantic chunk record chunk_id must not be empty".to_owned(),
        ));
    }
    if record.repository_id.trim().is_empty() {
        return Err(FriggError::InvalidInput(
            "semantic chunk record repository_id must not be empty".to_owned(),
        ));
    }
    if record.repository_id != expected_repository_id {
        return Err(FriggError::InvalidInput(format!(
            "semantic chunk record repository_id mismatch: expected '{expected_repository_id}' found '{}'",
            record.repository_id
        )));
    }
    if record.snapshot_id.trim().is_empty() {
        return Err(FriggError::InvalidInput(
            "semantic chunk record snapshot_id must not be empty".to_owned(),
        ));
    }
    if record.snapshot_id != expected_snapshot_id {
        return Err(FriggError::InvalidInput(format!(
            "semantic chunk record snapshot_id mismatch: expected '{expected_snapshot_id}' found '{}'",
            record.snapshot_id
        )));
    }
    if record.path.trim().is_empty() {
        return Err(FriggError::InvalidInput(
            "semantic chunk record path must not be empty".to_owned(),
        ));
    }
    if record.language.trim().is_empty() {
        return Err(FriggError::InvalidInput(
            "semantic chunk record language must not be empty".to_owned(),
        ));
    }
    if record.start_line == 0 || record.end_line == 0 {
        return Err(FriggError::InvalidInput(
            "semantic chunk record line numbers must be greater than zero".to_owned(),
        ));
    }
    if record.start_line > record.end_line {
        return Err(FriggError::InvalidInput(
            "semantic chunk record start_line must be <= end_line".to_owned(),
        ));
    }
    if record.provider.trim().is_empty() {
        return Err(FriggError::InvalidInput(
            "semantic chunk record provider must not be empty".to_owned(),
        ));
    }
    if record.model.trim().is_empty() {
        return Err(FriggError::InvalidInput(
            "semantic chunk record model must not be empty".to_owned(),
        ));
    }
    if record.content_hash_blake3.trim().is_empty() {
        return Err(FriggError::InvalidInput(
            "semantic chunk record content_hash_blake3 must not be empty".to_owned(),
        ));
    }
    if record.content_text.trim().is_empty() {
        return Err(FriggError::InvalidInput(
            "semantic chunk record content_text must not be empty".to_owned(),
        ));
    }
    validate_embedding(&record.embedding).map_err(|reason| {
        FriggError::InvalidInput(format!(
            "semantic chunk record embedding for chunk '{}' {reason}",
            record.chunk_id
        ))
    })
}

/// Checks that the vector scan can compute a cosine distance for `embedding`: it fits the maximum
/// width, and its squared length is neither zero nor infinite in `f32`.
pub(super) fn validate_embedding(embedding: &[f32]) -> Result<(), String> {
    if embedding.is_empty() {
        return Err("must not be empty".to_owned());
    }
    if embedding.len() > DEFAULT_VECTOR_DIMENSIONS {
        return Err(format!(
            "has {} dimensions, but at most {DEFAULT_VECTOR_DIMENSIONS} are supported",
            embedding.len()
        ));
    }
    if embedding.iter().any(|value| !value.is_finite()) {
        return Err("must contain only finite values".to_owned());
    }
    let squared_length = embedding
        .iter()
        .fold(0.0_f32, |sum, value| sum + value * value);
    if squared_length == 0.0 || squared_length.is_infinite() {
        return Err(
            "has no usable length, so its direction cannot be compared with a query".to_owned(),
        );
    }
    Ok(())
}

pub(super) fn semantic_chunk_embedding_record_order(
    left: &SemanticChunkEmbeddingRecord,
    right: &SemanticChunkEmbeddingRecord,
) -> std::cmp::Ordering {
    left.path
        .cmp(&right.path)
        .then(left.chunk_index.cmp(&right.chunk_index))
        .then(left.start_line.cmp(&right.start_line))
        .then(left.end_line.cmp(&right.end_line))
        .then(left.chunk_id.cmp(&right.chunk_id))
}

/// Encodes a float embedding as little-endian bytes for SQLite blob storage.
pub(crate) fn encode_f32_vector(values: &[f32]) -> Vec<u8> {
    let mut buffer = Vec::with_capacity(std::mem::size_of_val(values));
    for value in values {
        buffer.extend_from_slice(&value.to_le_bytes());
    }
    buffer
}

pub(super) fn decode_f32_vector(blob: &[u8]) -> Result<Vec<f32>, String> {
    if !blob.len().is_multiple_of(std::mem::size_of::<f32>()) {
        return Err(format!(
            "semantic embedding blob length {} is not divisible by {}",
            blob.len(),
            std::mem::size_of::<f32>()
        ));
    }

    let mut out = Vec::with_capacity(blob.len() / std::mem::size_of::<f32>());
    let (chunks, remainder) = blob.as_chunks::<{ std::mem::size_of::<f32>() }>();
    debug_assert!(remainder.is_empty());
    for chunk in chunks {
        out.push(f32::from_le_bytes(*chunk));
    }
    Ok(out)
}
