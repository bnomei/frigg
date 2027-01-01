//! Content-addressed blocks shared by manifest snapshots and projection heads.
//! Each owner stores an ordered list of block IDs and a digest of the corresponding
//! hashes. A mismatch makes the rows unavailable for search or incremental reuse.

use crate::domain::{FriggError, FriggResult};
use crate::storage::{
    EntrypointSurfaceProjection, ManifestEntry, PathAnchorSketchProjection, PathRelationProjection,
    PathSurfaceTermProjection, PathWitnessProjection, RetrievalProjectionBundle, Storage,
    SubtreeCoverageProjection, TestSubjectProjection,
};
use std::borrow::Cow;
use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use rayon::prelude::*;
use rusqlite::{Connection, OptionalExtension, Params, Transaction, TransactionBehavior};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::common::normalize_repository_snapshot_ids;
use super::rows::{ProjectionRows, RowBlock};

/// Target paths per block. Smaller blocks reduce rewrites but lengthen each head's ID list.
const PATHS_PER_BLOCK: u8 = 64;

/// Manifest entries and projection rows serialize as positional JSON arrays.
pub(crate) trait ProjectionRow: Serialize + DeserializeOwned + Send + Sync {
    const FAMILY: &'static str;

    /// Rows with the same path must stay in one block.
    fn block_path(&self) -> &str;
}

macro_rules! projection_row {
    ($row:ident, $family:literal, $($column:ident),+; $path:ident) => {
        impl Serialize for $row {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                ($(&self.$column,)+).serialize(serializer)
            }
        }

        impl<'de> Deserialize<'de> for $row {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                let ($($column,)+) = Deserialize::deserialize(deserializer)?;
                Ok(Self { $($column),+ })
            }
        }

        impl ProjectionRow for $row {
            const FAMILY: &'static str = $family;

            fn block_path(&self) -> &str {
                &self.$path
            }
        }
    };
}

projection_row!(PathWitnessProjection, "path_witness",
    path, path_class, source_class, file_stem, path_terms, subtree_root, family_bits, flag_bits,
    heuristic_version; path);
projection_row!(TestSubjectProjection, "test_subject",
    test_path, subject_path, shared_terms, score_hint; test_path);
projection_row!(EntrypointSurfaceProjection, "entrypoint_surface",
    path, path_class, source_class, path_terms, surface_terms; path);
projection_row!(PathRelationProjection, "path_relation",
    src_path, dst_path, relation_kind, evidence_source, src_family_bits, dst_family_bits,
    shared_terms, score_hint; src_path);
projection_row!(SubtreeCoverageProjection, "subtree_coverage",
    subtree_root, family, path_count, exemplar_path, exemplar_score_hint; subtree_root);
projection_row!(PathSurfaceTermProjection, "path_surface_term",
    path, term_weights, exact_terms; path);
projection_row!(PathAnchorSketchProjection, "path_anchor_sketch",
    path, anchor_rank, line, anchor_kind, excerpt, terms, score_hint; path);
projection_row!(ManifestEntry, "file_manifest",
    path, sha256, size_bytes, mtime_ns; path);

/// Decoded rows can borrow strings from the block buffer.
pub(crate) fn rows_of_block<'a, R: Deserialize<'a>>(text: &'a [u8]) -> FriggResult<Vec<R>> {
    serde_json::from_slice(text)
        .map_err(|err| FriggError::Internal(format!("failed to decode stored rows: {err}")))
}

/// JSON strings borrow from the block unless they require unescaping.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
pub(crate) struct Text<'a>(#[serde(borrow)] pub(crate) Cow<'a, str>);

impl<'a> From<&'a String> for Text<'a> {
    fn from(text: &'a String) -> Self {
        Self(Cow::Borrowed(text))
    }
}

/// A block ID column paired with its `<column>_hash` digest.
pub(in crate::storage) struct BlockList {
    pub(in crate::storage) table: &'static str,
    pub(in crate::storage) column: &'static str,
}

pub(in crate::storage) const FILES_OF_SNAPSHOT: BlockList = BlockList {
    table: "snapshot",
    column: "files",
};
pub(in crate::storage) const ROWS_OF_HEAD: BlockList = BlockList {
    table: "retrieval_projection_head",
    column: "blocks",
};

impl BlockList {
    /// Joins each `owner` to its block IDs as `entry`. Treat malformed lists as empty
    /// so `json_each` cannot abort a rebuild or prevent cleanup of unused blocks.
    pub(in crate::storage) fn entries(&self) -> String {
        let Self { table, column } = self;
        format!(
            "{table} AS owner
             LEFT JOIN json_each(CASE
                 WHEN NOT json_valid(owner.{column}) THEN '[]'
                 WHEN json_type(owner.{column}) = 'array' THEN owner.{column}
                 ELSE '[]'
             END) AS entry"
        )
    }
}

pub(in crate::storage) struct EncodedBlock {
    hash: [u8; 32],
    rows: String,
}

pub(in crate::storage) enum Block {
    /// Reuse the existing block ID without serializing its rows again.
    Stored(ListedBlock),
    New(EncodedBlock),
}

impl Block {
    pub(in crate::storage) fn hash(&self) -> [u8; 32] {
        match self {
            Self::Stored(block) => block.hash,
            Self::New(block) => block.hash,
        }
    }
}

/// Encodes the rows of one head of `bundle`, in the order they are read back.
pub(super) fn encode_family(
    bundle: &mut RetrievalProjectionBundle,
    family: &str,
) -> FriggResult<Vec<Block>> {
    match family {
        PathWitnessProjection::FAMILY => encode_blocks(&path_witness_in_order(bundle)),
        TestSubjectProjection::FAMILY => encode_blocks(&test_subjects_in_order(bundle)),
        EntrypointSurfaceProjection::FAMILY => encode_blocks(&entrypoints_in_order(bundle)),
        // Ranking breaks ties by row order, so relations keep the normalizer's order.
        PathRelationProjection::FAMILY => {
            encode_blocks(&std::mem::take(&mut bundle.path_relations))
        }
        SubtreeCoverageProjection::FAMILY => {
            let mut rows = std::mem::take(&mut bundle.subtree_coverage);
            rows.sort_by(|left, right| {
                (&left.subtree_root, &left.family, &left.exemplar_path).cmp(&(
                    &right.subtree_root,
                    &right.family,
                    &right.exemplar_path,
                ))
            });
            rows.dedup_by(|left, right| {
                left.subtree_root == right.subtree_root && left.family == right.family
            });
            encode_blocks(&rows)
        }
        PathSurfaceTermProjection::FAMILY => encode_blocks(&surface_terms_in_order(bundle)),
        PathAnchorSketchProjection::FAMILY => encode_blocks(&anchors_in_order(bundle)),
        family => Err(FriggError::Internal(format!(
            "unknown retrieval projection family '{family}'"
        ))),
    }
}

fn path_witness_in_order(bundle: &mut RetrievalProjectionBundle) -> Vec<PathWitnessProjection> {
    let mut rows = std::mem::take(&mut bundle.path_witness);
    rows.sort_by(|left, right| left.path.cmp(&right.path));
    rows.dedup_by(|left, right| left.path == right.path);
    rows
}

fn test_subjects_in_order(bundle: &mut RetrievalProjectionBundle) -> Vec<TestSubjectProjection> {
    let mut rows = std::mem::take(&mut bundle.test_subject);
    rows.sort_by(|left, right| {
        (&left.test_path, &left.subject_path).cmp(&(&right.test_path, &right.subject_path))
    });
    rows.dedup_by(|left, right| {
        left.test_path == right.test_path && left.subject_path == right.subject_path
    });
    rows
}

fn entrypoints_in_order(
    bundle: &mut RetrievalProjectionBundle,
) -> Vec<EntrypointSurfaceProjection> {
    let mut rows = std::mem::take(&mut bundle.entrypoint_surface);
    rows.sort_by(|left, right| left.path.cmp(&right.path));
    rows.dedup_by(|left, right| left.path == right.path);
    rows
}

fn surface_terms_in_order(
    bundle: &mut RetrievalProjectionBundle,
) -> Vec<PathSurfaceTermProjection> {
    let mut rows = std::mem::take(&mut bundle.path_surface_terms);
    rows.sort_by(|left, right| left.path.cmp(&right.path));
    rows.dedup_by(|left, right| left.path == right.path);
    rows
}

fn anchors_in_order(bundle: &mut RetrievalProjectionBundle) -> Vec<PathAnchorSketchProjection> {
    let mut rows = std::mem::take(&mut bundle.path_anchor_sketches);
    rows.sort_by(|left, right| {
        (&left.path, left.anchor_rank).cmp(&(&right.path, right.anchor_rank))
    });
    rows.dedup_by(|left, right| left.path == right.path && left.anchor_rank == right.anchor_rank);
    rows
}

/// Applies per-file replacements to a family, reusing unaffected blocks. The resulting
/// blocks and row count must match a full [`encode_family`] of the updated rows.
/// Returns `None` if the base blocks cannot be verified.
pub(super) fn change_family(
    conn: &Connection,
    family: &str,
    blocks: &[ListedBlock],
    row_count: usize,
    files: &BTreeSet<&str>,
    bundle: &mut RetrievalProjectionBundle,
) -> FriggResult<Option<(Vec<Block>, usize)>> {
    let failed = |err: rusqlite::Error| {
        FriggError::Internal(format!("failed to take over stored {family} rows: {err}"))
    };
    match family {
        PathSurfaceTermProjection::FAMILY => {
            let rows = surface_terms_in_order(bundle);
            change_blocks(conn, blocks, row_count, files, rows)
        }
        PathAnchorSketchProjection::FAMILY => {
            let rows = anchors_in_order(bundle);
            change_blocks(conn, blocks, row_count, files, rows)
        }
        PathRelationProjection::FAMILY => {
            let rows = std::mem::take(&mut bundle.path_relations);
            let sources = bundle.relation_sources.iter().map(String::as_str);
            change_blocks(conn, blocks, row_count, &sources.collect(), rows)
        }
        TestSubjectProjection::FAMILY if !bundle.changed_paths.is_empty() => {
            let rows = test_subjects_in_order(bundle);
            let sources = bundle.relation_sources.iter().map(String::as_str);
            change_blocks(conn, blocks, row_count, &sources.collect(), rows)
        }
        PathWitnessProjection::FAMILY if !bundle.changed_paths.is_empty() => {
            let rows = path_witness_in_order(bundle);
            let paths = bundle.changed_paths.iter().map(String::as_str);
            change_blocks(conn, blocks, row_count, &paths.collect(), rows)
        }
        EntrypointSurfaceProjection::FAMILY if !bundle.changed_paths.is_empty() => {
            let rows = entrypoints_in_order(bundle);
            let paths = bundle.changed_paths.iter().map(String::as_str);
            change_blocks(conn, blocks, row_count, &paths.collect(), rows)
        }
        _ => {
            let checked = read_texts(conn, blocks, |_| Some(())).map_err(failed)?;
            let blocks = blocks.iter().copied().map(Block::Stored).collect();
            Ok(checked.map(|_| (blocks, row_count)))
        }
    }
}

fn change_blocks<R: ProjectionRow>(
    conn: &Connection,
    blocks: &[ListedBlock],
    row_count: usize,
    files: &BTreeSet<&str>,
    new_rows: Vec<R>,
) -> FriggResult<Option<(Vec<Block>, usize)>> {
    let failed = |err: &dyn std::fmt::Display| {
        FriggError::Internal(format!("failed to change stored {} rows: {err}", R::FAMILY))
    };
    if blocks.is_empty() {
        let row_count = new_rows.len();
        return Ok(Some((encode_blocks(&new_rows)?, row_count)));
    }
    let first_paths = read_texts(conn, blocks, first_path::<R>).map_err(|err| failed(&err))?;
    let Some(first_paths) = first_paths else {
        return Ok(None);
    };
    // A path belongs to the block with the greatest start path at or below it.
    let block_of = |path: &str| {
        first_paths
            .partition_point(|first| first.as_str() <= path)
            .saturating_sub(1)
    };
    let has_new_rows = |path: &str| {
        new_rows
            .binary_search_by(|row| row.block_path().cmp(path))
            .is_ok()
    };
    let mut changed = vec![false; blocks.len()];
    for path in files {
        let block = block_of(path);
        changed[block] = true;
        // Deleting a boundary path merges the remaining rows into the preceding block.
        if block > 0 && first_paths[block] == *path && !has_new_rows(path) {
            changed[block - 1] = true;
        }
    }

    let mut row_count = row_count + new_rows.len();
    let mut new_rows = new_rows.into_iter().peekable();
    let mut result = Vec::with_capacity(blocks.len());
    let mut next = 0;
    for run in changed.chunk_by(|left, right| left == right) {
        let blocks_of_run = &blocks[next..next + run.len()];
        next += run.len();
        if !run[0] {
            result.extend(blocks_of_run.iter().copied().map(Block::Stored));
            continue;
        }
        let texts = read_texts(conn, blocks_of_run, |text| Some(text.to_vec()))
            .map_err(|err| failed(&err))?;
        let Some(texts) = texts else {
            return Ok(None);
        };
        let decoded = texts
            .into_par_iter()
            .map(|text| {
                let mut rows = serde_json::from_slice::<Vec<R>>(&text)?;
                let stored = rows.len();
                rows.retain(|row| !files.contains(row.block_path()));
                Ok((stored - rows.len(), rows))
            })
            .collect::<serde_json::Result<Vec<_>>>()
            .map_err(|err| failed(&err))?;
        let mut rows = Vec::new();
        for (dropped, kept) in decoded {
            row_count -= dropped;
            rows.extend(kept);
        }
        let end = first_paths.get(next);
        while let Some(row) =
            new_rows.next_if(|row| end.is_none_or(|end| row.block_path() < end.as_str()))
        {
            rows.push(row);
        }
        // Stable sort preserves ranking order within a file.
        rows.sort_by(|left, right| left.block_path().cmp(right.block_path()));
        result.extend(encode_blocks(&rows)?);
    }
    Ok(Some((result, row_count)))
}

/// Returns `None` for the entire list if any block is missing, mismatched or rejected by `read`.
fn read_texts<T>(
    conn: &Connection,
    blocks: &[ListedBlock],
    mut read: impl FnMut(&[u8]) -> Option<T>,
) -> rusqlite::Result<Option<Vec<T>>> {
    let mut find = conn.prepare("SELECT rows FROM row_block WHERE id = ?1")?;
    let mut read_text = |block: &ListedBlock| {
        let read = find.query_row([block.id], |row| {
            let text = row.get_ref(0)?.as_bytes()?;
            let is_intact = blake3::hash(text) == block.hash;
            Ok(is_intact.then(|| read(text)).flatten())
        });
        read.optional().map(Option::flatten)
    };
    blocks.iter().map(&mut read_text).collect()
}

fn first_path<R: ProjectionRow>(text: &[u8]) -> Option<String> {
    let after_bracket = text.get(1..)?;
    let mut rows = serde_json::Deserializer::from_slice(after_bracket).into_iter::<R>();
    Some(rows.next()?.ok()?.block_path().to_owned())
}

/// Path hashes determine boundaries so insertions and deletions do not shift distant blocks.
pub(in crate::storage) fn encode_blocks<R: ProjectionRow>(rows: &[R]) -> FriggResult<Vec<Block>> {
    let starts_block =
        |path: &str| blake3::hash(path.as_bytes()).as_bytes()[0].is_multiple_of(PATHS_PER_BLOCK);
    rows.chunk_by(|left, right| {
        left.block_path() == right.block_path() || !starts_block(right.block_path())
    })
    .collect::<Vec<_>>()
    .into_par_iter()
    .map(|rows| {
        let rows = serde_json::to_string(rows).map_err(|err| {
            FriggError::Internal(format!("failed to encode {} rows: {err}", R::FAMILY))
        })?;
        Ok(Block::New(EncodedBlock {
            hash: *blake3::hash(rows.as_bytes()).as_bytes(),
            rows,
        }))
    })
    .collect()
}

/// The digest covers both block identity and order, independent of SQLite row IDs.
pub(in crate::storage) fn hash_of_list(hashes: impl IntoIterator<Item = [u8; 32]>) -> [u8; 32] {
    let mut hasher = blake3::Hasher::new();
    for hash in hashes {
        hasher.update(&hash);
    }
    *hasher.finalize().as_bytes()
}

/// Returns ordered block IDs as JSON. Newly encoded rows repair stored content
/// that no longer matches its hash.
pub(in crate::storage) fn store_blocks(
    tx: &Transaction<'_>,
    blocks: &[Block],
) -> rusqlite::Result<String> {
    let mut find = tx.prepare("SELECT id FROM row_block WHERE hash = ?1 AND rows = ?2")?;
    let mut insert = tx.prepare(
        "INSERT INTO row_block (hash, rows) VALUES (?1, ?2)
         ON CONFLICT (hash) DO UPDATE SET rows = excluded.rows RETURNING id",
    )?;
    let mut ids = Vec::with_capacity(blocks.len());
    for block in blocks {
        ids.push(match block {
            Block::Stored(block) => block.id,
            Block::New(EncodedBlock { hash, rows }) => {
                match find.query_row((hash, rows), |row| row.get(0)).optional()? {
                    Some(id) => id,
                    None => insert.query_row((hash, rows), |row| row.get(0))?,
                }
            }
        });
    }
    Ok(serde_json::Value::from(ids).to_string())
}

/// A block can be reclaimed only when neither a head nor a snapshot references it.
pub(in crate::storage) fn delete_unused_blocks(tx: &Transaction<'_>) -> rusqlite::Result<usize> {
    tx.execute(
        &format!(
            "DELETE FROM row_block WHERE id NOT IN (
                 SELECT entry.value FROM {} WHERE entry.value IS NOT NULL
                 UNION ALL
                 SELECT entry.value FROM {} WHERE entry.value IS NOT NULL
             )",
            ROWS_OF_HEAD.entries(),
            FILES_OF_SNAPSHOT.entries(),
        ),
        [],
    )
}

impl Storage {
    /// Loads path-witness projections used by lexical and hybrid witness-recall stages.
    pub fn load_path_witness_projections_for_repository_snapshot(
        &self,
        repository_id: &str,
        snapshot_id: &str,
    ) -> FriggResult<Vec<PathWitnessProjection>> {
        self.load_projection_rows(repository_id, snapshot_id)
    }

    /// Loads test-to-subject links used by test-witness recall.
    pub fn load_test_subject_projections_for_repository_snapshot(
        &self,
        repository_id: &str,
        snapshot_id: &str,
    ) -> FriggResult<Vec<TestSubjectProjection>> {
        self.load_projection_rows(repository_id, snapshot_id)
    }

    /// Loads entrypoint-surface projections for onboarding and build-flow diversification.
    pub fn load_entrypoint_surface_projections_for_repository_snapshot(
        &self,
        repository_id: &str,
        snapshot_id: &str,
    ) -> FriggResult<Vec<EntrypointSurfaceProjection>> {
        self.load_projection_rows(repository_id, snapshot_id)
    }

    /// Loads path-relation projections (graph or heuristic edges) in the order they were stored.
    pub fn load_path_relation_projections_for_repository_snapshot(
        &self,
        repository_id: &str,
        snapshot_id: &str,
    ) -> FriggResult<Vec<PathRelationProjection>> {
        self.load_projection_rows(repository_id, snapshot_id)
    }

    /// Loads subtree coverage summaries used to rank repository areas.
    pub fn load_subtree_coverage_projections_for_repository_snapshot(
        &self,
        repository_id: &str,
        snapshot_id: &str,
    ) -> FriggResult<Vec<SubtreeCoverageProjection>> {
        self.load_projection_rows(repository_id, snapshot_id)
    }

    /// Loads weighted path terms used by lexical witness recall.
    pub fn load_path_surface_term_projections_for_repository_snapshot(
        &self,
        repository_id: &str,
        snapshot_id: &str,
    ) -> FriggResult<Vec<PathSurfaceTermProjection>> {
        self.load_projection_rows(repository_id, snapshot_id)
    }

    /// Loads anchor sketches used by exact-anchor-biased retrieval.
    pub fn load_path_anchor_sketch_projections_for_repository_snapshot(
        &self,
        repository_id: &str,
        snapshot_id: &str,
    ) -> FriggResult<Vec<PathAnchorSketchProjection>> {
        self.load_projection_rows(repository_id, snapshot_id)
    }

    /// Reuses blocks from `earlier` by hash without rereading their bytes. Supply
    /// rows from the same family and decoder, since the hash covers only stored bytes.
    /// For new blocks, `decode` returns the stored count separately from transformed rows.
    /// A missing head or a version, hash or row-count mismatch returns `None`.
    pub(crate) fn load_projection_family<R: ProjectionRow, T: Send + Sync>(
        &self,
        repository_id: &str,
        snapshot_id: &str,
        heuristic_version: i64,
        earlier: &ProjectionRows<T>,
        decode: impl Fn(&[u8]) -> FriggResult<(usize, Vec<T>)> + Sync,
    ) -> FriggResult<Option<ProjectionRows<T>>> {
        enum Block<T> {
            Decoded(Arc<RowBlock<T>>),
            Stored { hash: [u8; 32], rows: Vec<u8> },
        }

        let (repository_id, snapshot_id) =
            normalize_repository_snapshot_ids(repository_id, snapshot_id)?;
        let failed = |err: &dyn std::fmt::Display| {
            FriggError::Internal(format!(
                "failed to load {} projections for repository '{repository_id}' snapshot '{snapshot_id}': {err}",
                R::FAMILY
            ))
        };

        // Keep one read snapshot across head and block lookups without acquiring a write lock.
        let mut conn = self.open_current_schema_connection()?;
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Deferred)
            .map_err(|err| failed(&err))?;
        let heads = load_heads(&tx, &repository_id, &snapshot_id, Some(R::FAMILY));
        let head = heads.map_err(|err| failed(&err))?.remove(R::FAMILY);
        let Some(head) = head.filter(|head| head.heuristic_version == heuristic_version) else {
            return Ok(None);
        };
        let damaged = || {
            warn_about_damage(R::FAMILY, &snapshot_id);
            Ok(None)
        };
        let Some(blocks) = head.blocks else {
            return damaged();
        };
        let mut read_rows = tx
            .prepare("SELECT rows FROM row_block WHERE id = ?1")
            .map_err(|err| failed(&err))?;
        let decoded = earlier.blocks_by_hash();
        let blocks = blocks
            .into_iter()
            .map(|block| match decoded.get(&block.hash) {
                Some(decoded) => Ok(Block::Decoded(Arc::clone(decoded))),
                None => read_rows.query_row([block.id], |row| {
                    let rows = row.get_ref(0)?.as_bytes()?.to_vec();
                    Ok(Block::Stored {
                        hash: block.hash,
                        rows,
                    })
                }),
            })
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|err| failed(&err))?;

        let blocks = blocks
            .into_par_iter()
            .map(|block| match block {
                Block::Decoded(block) => Ok(Some(block)),
                Block::Stored { hash, rows } if blake3::hash(&rows) == hash => {
                    let (stored_rows, rows) = decode(&rows).map_err(|err| failed(&err))?;
                    Ok(Some(Arc::new(RowBlock {
                        hash,
                        stored_rows,
                        rows,
                    })))
                }
                Block::Stored { .. } => Ok(None),
            })
            .collect::<FriggResult<Option<Vec<_>>>>()?;
        let rows = blocks.map(ProjectionRows::from_blocks);
        match rows.filter(|rows| rows.stored_rows() as i64 == head.row_count) {
            Some(rows) => Ok(Some(rows)),
            None => damaged(),
        }
    }

    fn load_projection_rows<R: ProjectionRow>(
        &self,
        repository_id: &str,
        snapshot_id: &str,
    ) -> FriggResult<Vec<R>> {
        let (repository_id, snapshot_id) =
            normalize_repository_snapshot_ids(repository_id, snapshot_id)?;
        let conn = self.open_current_schema_connection()?;
        let rows = load_listed_rows(
            &conn,
            &ROWS_OF_HEAD,
            "owner.repository_id = ?1 AND owner.snapshot_id = ?2 AND owner.family = ?3",
            (&repository_id, &snapshot_id, R::FAMILY),
            |_| true,
        )?;
        Ok(rows.map(|(_, rows)| rows).unwrap_or_default())
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct StoredHead {
    pub(super) heuristic_version: i64,
    pub(super) scip_key: String,
    pub(super) outdated_paths: String,
    pub(super) row_count: i64,
    /// Ordered block references, or `None` on a list digest mismatch.
    pub(super) blocks: Option<Vec<ListedBlock>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::storage) struct ListedBlock {
    id: i64,
    hash: [u8; 32],
}

/// Verifies the ordered list of block hashes. Row loaders verify block contents separately.
pub(super) fn load_heads(
    conn: &Connection,
    repository_id: &str,
    snapshot_id: &str,
    family: Option<&str>,
) -> rusqlite::Result<BTreeMap<String, StoredHead>> {
    let mut statement = conn.prepare(&format!(
        "SELECT owner.family, owner.heuristic_version, owner.scip_key, owner.outdated_paths,
                owner.row_count, owner.blocks_hash, entry.key, block.id, block.hash
         FROM {}
         LEFT JOIN row_block AS block ON block.id = entry.value
         WHERE owner.repository_id = ?1 AND owner.snapshot_id = ?2
           AND (?3 IS NULL OR owner.family = ?3)",
        ROWS_OF_HEAD.entries(),
    ))?;
    let mut rows = statement.query((repository_id, snapshot_id, family))?;
    let mut heads = BTreeMap::new();
    while let Some(row) = rows.next()? {
        let (_, _, blocks) = match heads.entry(row.get::<_, String>(0)?) {
            Entry::Occupied(head) => head.into_mut(),
            Entry::Vacant(head) => {
                let stored = StoredHead {
                    heuristic_version: row.get(1)?,
                    scip_key: row.get(2)?,
                    outdated_paths: row.get(3)?,
                    row_count: row.get(4)?,
                    blocks: None,
                };
                head.insert((stored, row.get::<_, Vec<u8>>(5)?, Vec::new()))
            }
        };
        // Omitting absent or invalid hashes exposes missing blocks in the list digest.
        if let Ok(hash) = row.get(8) {
            let id = row.get(7)?;
            blocks.push((row.get::<_, i64>(6)?, ListedBlock { id, hash }));
        }
    }
    let heads = heads
        .into_iter()
        .map(|(family, (head, list_hash, mut blocks))| {
            blocks.sort_unstable_by_key(|(position, _)| *position);
            let blocks = blocks
                .into_iter()
                .map(|(_, block)| block)
                .collect::<Vec<_>>();
            let hash = hash_of_list(blocks.iter().map(|block| block.hash));
            let blocks = (hash.as_slice() == list_hash).then_some(blocks);
            (family, StoredHead { blocks, ..head })
        });
    Ok(heads.collect())
}

/// Reads the owner and blocks in one statement so concurrent pruning cannot split the read.
/// Returns matching rows in stored order, or `None` for a missing list or digest mismatch.
pub(in crate::storage) fn load_listed_rows<R: ProjectionRow>(
    conn: &Connection,
    list: &BlockList,
    condition: &str,
    params: impl Params,
    is_wanted: impl Fn(&R) -> bool + Sync,
) -> FriggResult<Option<(String, Vec<R>)>> {
    let failed = |err: rusqlite::Error| {
        FriggError::Internal(format!("failed to load stored {} rows: {err}", R::FAMILY))
    };
    let mut statement = conn
        .prepare(&format!(
            "SELECT owner.snapshot_id, owner.{}_hash, entry.key, block.rows
             FROM {}
             LEFT JOIN row_block AS block ON block.id = entry.value
             WHERE {condition}",
            list.column,
            list.entries(),
        ))
        .map_err(failed)?;
    let mut found = statement.query(params).map_err(failed)?;
    let mut owner = None;
    let mut blocks = Vec::new();
    while let Some(row) = found.next().map_err(failed)? {
        if owner.is_none() {
            let list_hash = row.get::<_, Vec<u8>>(1).map_err(failed)?;
            owner = Some((row.get::<_, String>(0).map_err(failed)?, list_hash));
        }
        // Damaged text need not be UTF-8.
        let text = row.get_ref(3).map_err(failed)?.as_bytes_or_null();
        let text = text.map_err(|err| failed(err.into()))?;
        if let Some(text) = text {
            let position = row.get::<_, i64>(2).map_err(failed)?;
            blocks.push((position, text.to_vec()));
        }
    }
    let Some((snapshot_id, list_hash)) = owner else {
        return Ok(None);
    };
    blocks.sort_unstable_by_key(|(position, _)| *position);

    let decode = |(_, text): (i64, Vec<u8>)| {
        let mut rows = serde_json::from_slice::<Vec<R>>(&text).ok();
        rows.iter_mut().for_each(|rows| rows.retain(&is_wanted));
        (*blake3::hash(&text).as_bytes(), rows)
    };
    let (hashes, rows): (Vec<_>, Vec<_>) = blocks.into_par_iter().map(decode).unzip();
    let rows = rows.into_iter().collect::<Option<Vec<_>>>();
    let Some(rows) = rows.filter(|_| hash_of_list(hashes).as_slice() == list_hash) else {
        warn_about_damage(R::FAMILY, &snapshot_id);
        return Ok(None);
    };
    Ok(Some((snapshot_id, rows.into_iter().flatten().collect())))
}

fn warn_about_damage(family: &str, snapshot_id: &str) {
    tracing::warn!(
        family,
        snapshot_id,
        "stored rows are damaged and count as missing until an index run after the next edit"
    );
}
