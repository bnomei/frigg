//! Exact cosine nearest-neighbour scan over the embeddings in `semantic_chunk_embedding`.
//!
//! Reads every vector of one repository/provider/model partition in insertion order, keeps the
//! closest `limit` rows in a bounded heap, and holds only a few rows in memory at a time.
//!
//! Distances are reproducible to the bit, because ranking compares them and callers derive scores
//! from them. Each row's three sums run in `f32` in dimension order, and the final division runs in
//! `f64`. Eight rows are summed side by side, so the compiler can vectorize across rows without
//! changing the order of additions inside any row.

use std::cmp::Reverse;
use std::collections::BinaryHeap;

use rusqlite::Connection;

use super::DEFAULT_VECTOR_DIMENSIONS;
use crate::domain::{FriggError, FriggResult};

const LANES: usize = 8;

/// Rows per block in the tie rule: at the cut-off, equal distances are kept from the earliest block
/// first and, inside a block, from the latest row first. This reproduces what sqlite-vec returns
/// for a freshly built index.
const TIE_BLOCK_ROWS: usize = 1_024;

#[derive(Debug, Clone, Copy)]
struct Rank {
    distance: f32,
    block: usize,
    position: Reverse<usize>,
}

impl Ord for Rank {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.distance
            .total_cmp(&other.distance)
            .then(self.block.cmp(&other.block))
            .then(self.position.cmp(&other.position))
    }
}

impl PartialOrd for Rank {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for Rank {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}

impl Eq for Rank {}

/// Up to [`LANES`] vectors, one per lane. All of them are readable up to `width`, the longest one's
/// length.
struct RowBatch {
    values: Vec<[f32; DEFAULT_VECTOR_DIMENSIONS]>,
    chunk_ids: [String; LANES],
    rows: usize,
    width: usize,
}

impl RowBatch {
    fn new() -> Self {
        Self {
            values: vec![[0.0; DEFAULT_VECTOR_DIMENSIONS]; LANES],
            chunk_ids: Default::default(),
            rows: 0,
            width: 0,
        }
    }

    fn push(&mut self, chunk_id: &str, blob: &[u8]) -> FriggResult<()> {
        let (components, remainder) = blob.as_chunks::<4>();
        if components.is_empty()
            || !remainder.is_empty()
            || components.len() > DEFAULT_VECTOR_DIMENSIONS
        {
            return Err(FriggError::Internal(format!(
                "semantic vector scan found a {}-byte embedding for chunk '{chunk_id}', expected 1 to {DEFAULT_VECTOR_DIMENSIONS} f32 values",
                blob.len()
            )));
        }
        // Rows in one batch can differ in length. Shorter ones are zero-padded to the longest.
        let lane = self.rows;
        let length = components.len();
        for earlier in &mut self.values[..lane] {
            earlier[self.width.min(length)..length].fill(0.0);
        }
        self.width = self.width.max(length);
        let row = &mut self.values[lane][..self.width];
        for (value, bytes) in row.iter_mut().zip(components) {
            *value = f32::from_le_bytes(*bytes);
        }
        row[length..].fill(0.0);
        self.chunk_ids[lane].clear();
        self.chunk_ids[lane].push_str(chunk_id);
        self.rows += 1;
        Ok(())
    }

    fn distances(&self, query: &[f32], query_norm: f64) -> [f32; LANES] {
        let rows: [&[f32]; LANES] = std::array::from_fn(|lane| &self.values[lane][..self.width]);
        let mut dot = [0.0_f32; LANES];
        let mut norm = [0.0_f32; LANES];
        for (dimension, query) in query[..self.width].iter().enumerate() {
            let values: [f32; LANES] = std::array::from_fn(|lane| rows[lane][dimension]);
            for lane in 0..LANES {
                dot[lane] += values[lane] * query;
                norm[lane] += values[lane] * values[lane];
            }
        }
        std::array::from_fn(|lane| {
            (1.0 - f64::from(dot[lane]) / (f64::from(norm[lane]).sqrt() * query_norm)) as f32
        })
    }
}

/// Returns the `limit` stored chunks closest to `query` by cosine distance, ordered by distance and
/// then chunk id. Vectors shorter than the query count as zero-padded.
pub(super) fn nearest_chunks(
    conn: &Connection,
    repository_id: &str,
    provider: &str,
    model: &str,
    query: &[f32],
    limit: usize,
) -> FriggResult<Vec<(String, f32)>> {
    if limit == 0 {
        return Ok(Vec::new());
    }
    if query.is_empty() || query.len() > DEFAULT_VECTOR_DIMENSIONS {
        return Err(FriggError::Internal(format!(
            "semantic vector scan got a {}-dimension query, expected 1 to {DEFAULT_VECTOR_DIMENSIONS}",
            query.len()
        )));
    }
    let mut query = query.to_vec();
    query.resize(DEFAULT_VECTOR_DIMENSIONS, 0.0);
    let query_norm = f64::from(query.iter().fold(0.0_f32, |sum, value| sum + value * value)).sqrt();
    let scan_error = |err: rusqlite::Error| {
        FriggError::Internal(format!(
            "failed to scan semantic embeddings for repository '{repository_id}' provider '{provider}' model '{model}': {err}"
        ))
    };

    // Rowid order reads the table front to back. Any index would visit it in chunk-id order.
    let mut statement = conn
        .prepare(
            r#"
            SELECT chunk_id, embedding_blob
            FROM semantic_chunk_embedding NOT INDEXED
            WHERE repository_id = ?1 AND provider = ?2 AND model = ?3
            ORDER BY rowid
            "#,
        )
        .map_err(scan_error)?;
    let mut rows = statement
        .query((repository_id, provider, model))
        .map_err(scan_error)?;

    let mut nearest = BinaryHeap::<(Rank, String)>::new();
    let mut batch = RowBatch::new();
    let mut scanned = 0;
    loop {
        let row = rows.next().map_err(scan_error)?;
        let finished = row.is_none();
        if let Some(row) = row {
            let chunk_id = row.get_ref(0).map_err(scan_error)?;
            let blob = row.get_ref(1).map_err(scan_error)?;
            batch.push(
                chunk_id.as_str().map_err(|err| scan_error(err.into()))?,
                blob.as_blob().map_err(|err| scan_error(err.into()))?,
            )?;
        }
        if batch.rows == LANES || finished {
            let distances = batch.distances(&query, query_norm);
            for (chunk_id, distance) in batch.chunk_ids[..batch.rows].iter().zip(distances) {
                if distance.is_nan() {
                    return Err(FriggError::Internal(format!(
                        "semantic vector scan has no cosine distance for chunk '{chunk_id}': the stored or query embedding has no usable length"
                    )));
                }
                let rank = Rank {
                    distance,
                    block: scanned / TIE_BLOCK_ROWS,
                    position: Reverse(scanned),
                };
                scanned += 1;
                if nearest.len() < limit {
                    nearest.push((rank, chunk_id.clone()));
                } else if let Some(mut farthest) = nearest.peek_mut()
                    && rank < farthest.0
                {
                    farthest.0 = rank;
                    farthest.1.clone_from(chunk_id);
                }
            }
            batch.rows = 0;
            batch.width = 0;
        }
        if finished {
            break;
        }
    }

    let mut nearest = nearest
        .into_iter()
        .map(|(rank, chunk_id)| (chunk_id, rank.distance))
        .collect::<Vec<_>>();
    nearest.sort_by(|left, right| {
        left.1
            .total_cmp(&right.1)
            .then_with(|| left.0.cmp(&right.0))
    });
    Ok(nearest)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::super::{Storage, VECTOR_TABLE_NAME, open_connection};
    use super::*;

    struct TestDb {
        path: PathBuf,
        conn: Connection,
    }

    impl TestDb {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "frigg-exact-vector-scan-{}.sqlite3",
                uuid::Uuid::now_v7()
            ));
            Storage::new(&path)
                .initialize()
                .expect("storage initializes");
            let conn = open_connection(&path).expect("storage opens");
            Self { path, conn }
        }

        fn insert(&self, repository_id: &str, chunk_id: &str, embedding: &[f32]) {
            let blob = embedding
                .iter()
                .flat_map(|value| value.to_le_bytes())
                .collect::<Vec<_>>();
            self.conn
                .execute(
                    "INSERT INTO semantic_chunk_embedding (repository_id, provider, model, chunk_id, snapshot_id, embedding_blob, dimensions) VALUES (?1, 'p', 'm', ?2, 's', ?3, ?4)",
                    (repository_id, chunk_id, blob, embedding.len() as i64),
                )
                .expect("embedding row inserts");
        }

        fn nearest(&self, query: &[f32], limit: usize) -> FriggResult<Vec<(String, f32)>> {
            nearest_chunks(&self.conn, "repo", "p", "m", query, limit)
        }
    }

    impl Drop for TestDb {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.path);
        }
    }

    fn chunk_ids(matches: &[(String, f32)]) -> Vec<&str> {
        matches.iter().map(|(id, _)| id.as_str()).collect()
    }

    #[test]
    fn orders_by_angle_and_ignores_length_and_other_repositories() {
        let db = TestDb::new();
        db.insert("repo", "opposite", &[-2.0, 0.0]);
        db.insert("repo", "three-four-five", &[3.0, 4.0]);
        db.insert("other", "elsewhere", &[1.0, 0.0]);
        db.insert("repo", "orthogonal", &[0.0, 7.0]);
        db.insert("repo", "same-direction", &[250.0, 0.0]);
        // A longer vector is compared against a zero-padded query.
        db.insert("repo", "longer", &[4.0, 0.0, 3.0]);

        let matches = db.nearest(&[0.5, 0.0], 10).expect("scan succeeds");

        assert_eq!(
            matches,
            [
                ("same-direction".to_owned(), 0.0),
                ("longer".to_owned(), 0.2),
                ("three-four-five".to_owned(), 0.4),
                ("orthogonal".to_owned(), 1.0),
                ("opposite".to_owned(), 2.0),
            ]
        );
        assert_eq!(
            chunk_ids(&db.nearest(&[0.5, 0.0], 2).expect("scan succeeds")),
            ["same-direction", "longer"]
        );
        assert!(
            db.nearest(&[0.5, 0.0], 0)
                .expect("scan succeeds")
                .is_empty()
        );
    }

    #[test]
    fn rows_of_different_lengths_scanned_together_do_not_leak_values() {
        let db = TestDb::new();
        // Runs of three over batches of eight put long and short rows in every lane.
        for index in 0..48 {
            if (index / 3) % 2 == 0 {
                db.insert("repo", &format!("long-{index:02}"), &[3.0, 0.0, 4.0]);
            } else {
                db.insert("repo", &format!("short-{index:02}"), &[5.0]);
            }
        }
        for (chunk_id, distance) in db.nearest(&[1.0, 0.0, 0.0], 48).expect("scan succeeds") {
            let expected = if chunk_id.starts_with("long") {
                0.4
            } else {
                0.0
            };
            assert_eq!(distance, expected, "{chunk_id}");
        }
    }

    #[test]
    fn ties_at_the_limit_keep_the_latest_rows_of_the_earliest_block() {
        let db = TestDb::new();
        let row = |index: usize| format!("{:04}", (index * 1_709) % 2_000);
        for index in 0..2_000 {
            db.insert("repo", &row(index), &[1.0, 1.0]);
        }
        db.insert("repo", "near", &[1.0, 0.0]);

        let mut expected = [1_021, 1_022, 1_023].map(row);
        expected.sort();
        let matches = db.nearest(&[1.0, 0.0], 4).expect("scan succeeds");
        assert_eq!(matches[0].0, "near");
        assert_eq!(chunk_ids(&matches[1..]), expected);

        let mut expected = (0..1_024).chain(1_999..2_000).map(row).collect::<Vec<_>>();
        expected.sort();
        let matches = db.nearest(&[1.0, 0.0], 1_026).expect("scan succeeds");
        assert_eq!(chunk_ids(&matches[1..]), expected);
    }

    #[test]
    fn rejects_vectors_without_a_cosine_distance() {
        let db = TestDb::new();
        db.insert("repo", "fine", &[1.0, 0.0]);
        assert!(db.nearest(&[0.0, 0.0], 1).is_err());
        assert!(db.nearest(&[], 1).is_err());
        db.insert("repo", "zero", &[0.0, 0.0]);
        let error = db.nearest(&[1.0, 0.0], 1).expect_err("zero vector fails");
        assert!(error.to_string().contains("'zero'"), "{error}");
    }

    /// Goes away together with sqlite-vec.
    #[test]
    fn returns_the_rows_and_distance_bits_of_the_vec0_table() {
        let db = TestDb::new();
        let mut state = 0x9E37_79B9_7F4A_7C15_u64;
        let mut random = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let mut vector = |dimensions: usize, scale: f32| {
            (0..dimensions)
                .map(|_| ((random() >> 40) as f32 / (1_u64 << 23) as f32 - 1.0) * scale)
                .collect::<Vec<_>>()
        };
        let duplicated = vector(384, 1.0);
        for index in 0..2_600_usize {
            let embedding = match index % 5 {
                0 | 1 => duplicated.clone(),
                2 => vector(1_536, 40.0),
                _ => vector(384, 0.01),
            };
            let chunk_id = format!("chunk-{:04}", (index * 1_709) % 2_600);
            db.insert("repo", &chunk_id, &embedding);
            let mut padded = embedding;
            padded.resize(DEFAULT_VECTOR_DIMENSIONS, 0.0);
            db.conn
                .execute(
                    &format!("INSERT INTO {VECTOR_TABLE_NAME} (embedding, repository_id, provider, model, language, chunk_id) VALUES (?1, 'repo', 'p', 'm', 'rust', ?2)"),
                    (super::super::vector_store::encode_f32_vector(&padded), chunk_id),
                )
                .expect("vec0 row inserts");
        }

        for (query, limit) in [
            (vector(384, 1.0), 96),
            (vector(1_536, 1.0), 2_304),
            (vector(384, 9.0), 4_096),
            (duplicated.clone(), 7),
            (duplicated.clone(), 700),
        ] {
            let mut padded = query.clone();
            padded.resize(DEFAULT_VECTOR_DIMENSIONS, 0.0);
            let mut expected = db
                .conn
                .prepare(&format!("SELECT chunk_id, distance FROM {VECTOR_TABLE_NAME} WHERE k = ?1 AND repository_id = 'repo' AND provider = 'p' AND model = 'm' AND embedding MATCH ?2"))
                .expect("vec0 query prepares")
                .query_map(
                    (limit as i64, super::super::vector_store::encode_f32_vector(&padded)),
                    |row| Ok((row.get::<_, String>(0)?, row.get::<_, f32>(1)?)),
                )
                .expect("vec0 query runs")
                .collect::<Result<Vec<_>, _>>()
                .expect("vec0 rows decode");
            expected.sort_by(|left, right| {
                left.1
                    .total_cmp(&right.1)
                    .then_with(|| left.0.cmp(&right.0))
            });
            let bits = |rows: Vec<(String, f32)>| {
                rows.into_iter()
                    .map(|(id, distance)| (id, distance.to_bits()))
                    .collect::<Vec<_>>()
            };
            assert_eq!(
                bits(db.nearest(&query, limit).expect("scan succeeds")),
                bits(expected),
                "limit {limit}"
            );
        }
    }
}
