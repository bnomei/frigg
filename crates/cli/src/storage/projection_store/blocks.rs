//! Projection rows, stored as blocks that snapshots share.
//!
//! The rows of a family are cut into blocks, and each block is stored once under the hash of its
//! text. A head lists the blocks of its snapshot. An edit changes the rows of few files, so an index
//! run writes only the blocks around them and refers to the stored ones for the rest.

use crate::domain::{FriggError, FriggResult};
use crate::storage::{
    EntrypointSurfaceProjection, PathAnchorSketchProjection, PathRelationProjection,
    PathSurfaceTermProjection, PathWitnessProjection, RetrievalProjectionBundle, Storage,
    SubtreeCoverageProjection, TestSubjectProjection,
};
use std::sync::Arc;

use rayon::prelude::*;
use rusqlite::{OptionalExtension, Transaction};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::common::normalize_repository_snapshot_ids;
use super::rows::{ProjectionRows, RowBlock};

/// Average number of paths whose rows share a block. Smaller blocks repeat less after an edit but
/// make the lists longer that every head stores.
const PATHS_PER_BLOCK: u8 = 64;

/// A row of one projection family. Rows are stored as JSON arrays of their columns.
pub(crate) trait ProjectionRow: Serialize + DeserializeOwned + Send + Sync {
    const FAMILY: &'static str;

    /// Path that keeps the rows of one file together.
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
    src_path, dst_path, relation_kind, evidence_source, src_symbol_id, dst_symbol_id,
    src_family_bits, dst_family_bits, shared_terms, score_hint; src_path);
projection_row!(SubtreeCoverageProjection, "subtree_coverage",
    subtree_root, family, path_count, exemplar_path, exemplar_score_hint; subtree_root);
projection_row!(PathSurfaceTermProjection, "path_surface_term",
    path, term_weights, exact_terms; path);
projection_row!(PathAnchorSketchProjection, "path_anchor_sketch",
    path, anchor_rank, line, anchor_kind, excerpt, terms, score_hint; path);

/// Text of one block and the hash that names it.
pub(super) struct EncodedBlock {
    hash: [u8; 32],
    rows: String,
}

/// Encodes the rows of one head of `bundle`, in the order they are read back.
pub(super) fn encode_family(
    bundle: &mut RetrievalProjectionBundle,
    family: &str,
) -> FriggResult<Vec<EncodedBlock>> {
    match family {
        PathWitnessProjection::FAMILY => {
            let mut rows = std::mem::take(&mut bundle.path_witness);
            rows.sort_by(|left, right| left.path.cmp(&right.path));
            rows.dedup_by(|left, right| left.path == right.path);
            encode_blocks(&rows)
        }
        TestSubjectProjection::FAMILY => {
            let mut rows = std::mem::take(&mut bundle.test_subject);
            rows.sort_by(|left, right| {
                (&left.test_path, &left.subject_path).cmp(&(&right.test_path, &right.subject_path))
            });
            rows.dedup_by(|left, right| {
                left.test_path == right.test_path && left.subject_path == right.subject_path
            });
            encode_blocks(&rows)
        }
        EntrypointSurfaceProjection::FAMILY => {
            let mut rows = std::mem::take(&mut bundle.entrypoint_surface);
            rows.sort_by(|left, right| left.path.cmp(&right.path));
            rows.dedup_by(|left, right| left.path == right.path);
            encode_blocks(&rows)
        }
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
        PathSurfaceTermProjection::FAMILY => {
            let mut rows = std::mem::take(&mut bundle.path_surface_terms);
            rows.sort_by(|left, right| left.path.cmp(&right.path));
            rows.dedup_by(|left, right| left.path == right.path);
            encode_blocks(&rows)
        }
        PathAnchorSketchProjection::FAMILY => {
            let mut rows = std::mem::take(&mut bundle.path_anchor_sketches);
            rows.sort_by(|left, right| {
                (&left.path, left.anchor_rank).cmp(&(&right.path, right.anchor_rank))
            });
            rows.dedup_by(|left, right| {
                left.path == right.path && left.anchor_rank == right.anchor_rank
            });
            encode_blocks(&rows)
        }
        family => Err(FriggError::Internal(format!(
            "unknown retrieval projection family '{family}'"
        ))),
    }
}

/// Cuts rows before some paths, chosen by the path alone. Adding or removing a file then moves the
/// cuts next to it and leaves every other block as it is.
fn encode_blocks<R: ProjectionRow>(rows: &[R]) -> FriggResult<Vec<EncodedBlock>> {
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
        Ok(EncodedBlock {
            hash: *blake3::hash(rows.as_bytes()).as_bytes(),
            rows,
        })
    })
    .collect()
}

/// Stores the blocks that are not stored yet and returns the ids of all of them as a JSON array.
pub(super) fn store_blocks(
    tx: &Transaction<'_>,
    blocks: &[EncodedBlock],
) -> rusqlite::Result<String> {
    let mut find = tx.prepare("SELECT id FROM projection_block WHERE hash = ?1")?;
    let mut insert = tx.prepare("INSERT INTO projection_block (hash, rows) VALUES (?1, ?2)")?;
    let mut ids = Vec::with_capacity(blocks.len());
    for block in blocks {
        let id = match find.query_row([block.hash], |row| row.get(0)).optional()? {
            Some(id) => id,
            None => insert.insert((block.hash, &block.rows))?,
        };
        ids.push(id);
    }
    Ok(serde_json::Value::from(ids).to_string())
}

/// Deletes the blocks that no head lists any more.
pub(in crate::storage) fn delete_unused_blocks(tx: &Transaction<'_>) -> rusqlite::Result<usize> {
    tx.execute(
        "DELETE FROM projection_block WHERE id NOT IN (
             SELECT block.value FROM retrieval_projection_head AS head, json_each(head.blocks) AS block
         )",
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

    /// Loads the relations that do not follow from file names alone.
    ///
    /// Returns `None` when the snapshot has no relations head, as after another process deleted it.
    pub(crate) fn load_path_relations_from_content(
        &self,
        repository_id: &str,
        snapshot_id: &str,
    ) -> FriggResult<Option<Vec<PathRelationProjection>>> {
        let relations = self.load_projection_rows_where(
            repository_id,
            snapshot_id,
            |relation: &PathRelationProjection| relation.evidence_source != "path",
        )?;
        // Rows and heads are deleted together, so a head that is still there vouches for the rows.
        let head = self.load_retrieval_projection_head_for_repository_snapshot_family(
            repository_id,
            snapshot_id,
            PathRelationProjection::FAMILY,
        )?;
        Ok(head.map(|_| relations))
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

    /// Loads the rows of a family, or `None` if the snapshot has no complete rows of this version.
    ///
    /// Reads and decodes only the blocks that `earlier` does not have yet.
    pub(crate) fn load_projection_family<R: ProjectionRow, T: Send + Sync>(
        &self,
        repository_id: &str,
        snapshot_id: &str,
        heuristic_version: i64,
        earlier: &ProjectionRows<T>,
        decode: impl Fn(Vec<R>) -> FriggResult<Vec<T>> + Sync,
    ) -> FriggResult<Option<ProjectionRows<T>>> {
        enum Block<T> {
            Decoded(Arc<RowBlock<T>>),
            Stored { hash: [u8; 32], rows: String },
        }

        let (repository_id, snapshot_id) =
            normalize_repository_snapshot_ids(repository_id, snapshot_id)?;
        let failed = |err: &dyn std::fmt::Display| {
            FriggError::Internal(format!(
                "failed to load {} projections for repository '{repository_id}' snapshot '{snapshot_id}': {err}",
                R::FAMILY
            ))
        };

        // One transaction, so an index run cannot delete blocks between the statements.
        let mut conn = self.open_current_schema_connection()?;
        let tx = conn.transaction().map_err(|err| failed(&err))?;
        let head = tx
            .query_row(
                "SELECT row_count, blocks FROM retrieval_projection_head
                 WHERE repository_id = ?1 AND snapshot_id = ?2 AND family = ?3
                   AND heuristic_version = ?4",
                (&repository_id, &snapshot_id, R::FAMILY, heuristic_version),
                |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)),
            )
            .optional()
            .map_err(|err| failed(&err))?;
        let Some((row_count, ids)) = head else {
            return Ok(None);
        };
        let ids = serde_json::from_str::<Vec<i64>>(&ids).map_err(|err| failed(&err))?;
        let mut find_hash = tx
            .prepare("SELECT hash FROM projection_block WHERE id = ?1")
            .map_err(|err| failed(&err))?;
        let mut read_rows = tx
            .prepare("SELECT rows FROM projection_block WHERE id = ?1")
            .map_err(|err| failed(&err))?;
        let decoded = earlier.blocks_by_hash();
        let blocks = ids
            .into_iter()
            .map(|id| {
                let hash = find_hash.query_row([id], |row| row.get::<_, [u8; 32]>(0))?;
                Ok(match decoded.get(&hash) {
                    Some(block) => Block::Decoded(Arc::clone(block)),
                    None => Block::Stored {
                        hash,
                        rows: read_rows.query_row([id], |row| row.get(0))?,
                    },
                })
            })
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|err| failed(&err))?;

        let blocks = blocks
            .into_par_iter()
            .map(|block| match block {
                Block::Decoded(block) => Ok(block),
                Block::Stored { hash, rows } => {
                    let rows = serde_json::from_str::<Vec<R>>(&rows).map_err(|err| failed(&err))?;
                    Ok(Arc::new(RowBlock {
                        hash,
                        stored_rows: rows.len(),
                        rows: decode(rows)?,
                    }))
                }
            })
            .collect::<FriggResult<Vec<_>>>()?;
        let rows = ProjectionRows::from_blocks(blocks);
        Ok((rows.stored_rows() as i64 == row_count).then_some(rows))
    }

    fn load_projection_rows<R: ProjectionRow>(
        &self,
        repository_id: &str,
        snapshot_id: &str,
    ) -> FriggResult<Vec<R>> {
        self.load_projection_rows_where(repository_id, snapshot_id, |_| true)
    }

    /// Reads the blocks of a family with one statement, so a concurrent index run cannot swap some
    /// of them.
    fn load_projection_rows_where<R: ProjectionRow>(
        &self,
        repository_id: &str,
        snapshot_id: &str,
        is_wanted: impl Fn(&R) -> bool + Sync,
    ) -> FriggResult<Vec<R>> {
        let (repository_id, snapshot_id) =
            normalize_repository_snapshot_ids(repository_id, snapshot_id)?;
        let failed = |err: &dyn std::fmt::Display| {
            FriggError::Internal(format!(
                "failed to load {} projections for repository '{repository_id}' snapshot '{snapshot_id}': {err}",
                R::FAMILY
            ))
        };

        let conn = self.open_current_schema_connection()?;
        let mut stmt = conn
            .prepare(
                "SELECT entry.key, block.rows
                 FROM retrieval_projection_head AS head, json_each(head.blocks) AS entry
                 JOIN projection_block AS block ON block.id = entry.value
                 WHERE head.repository_id = ?1 AND head.snapshot_id = ?2 AND head.family = ?3",
            )
            .map_err(|err| failed(&err))?;
        let mut blocks = stmt
            .query_map((&repository_id, &snapshot_id, R::FAMILY), |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(|err| failed(&err))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|err| failed(&err))?;
        blocks.sort_unstable_by_key(|(position, _)| *position);

        let rows = blocks
            .into_par_iter()
            .map(|(_, rows)| {
                let mut rows = serde_json::from_str::<Vec<R>>(&rows)?;
                rows.retain(&is_wanted);
                Ok(rows)
            })
            .collect::<Result<Vec<_>, serde_json::Error>>()
            .map_err(|err| failed(&err))?;
        Ok(rows.into_iter().flatten().collect())
    }
}
