//! Path relation projection load for graph-backed retrieval witnesses.
//!
//! Loads graph-backed path-relation witnesses derived from precise or heuristic symbol edges for
//! hybrid retrieval.

use crate::domain::{FriggError, FriggResult};
use crate::storage::{PathRelationProjection, Storage, db_runtime::i64_to_u64};

use super::common::normalize_repository_snapshot_ids;

impl Storage {
    /// Loads path-relation projections (graph or heuristic edges) in the order they were stored.
    pub fn load_path_relation_projections_for_repository_snapshot(
        &self,
        repository_id: &str,
        snapshot_id: &str,
    ) -> FriggResult<Vec<PathRelationProjection>> {
        self.load_path_relations(repository_id, snapshot_id, "")
    }

    /// Loads the relations that do not follow from file names alone.
    ///
    /// Returns `None` when the snapshot has no relations head, as after another process deleted it.
    pub(crate) fn load_path_relations_from_content(
        &self,
        repository_id: &str,
        snapshot_id: &str,
    ) -> FriggResult<Option<Vec<PathRelationProjection>>> {
        let relations =
            self.load_path_relations(repository_id, snapshot_id, "AND evidence_source <> 'path'")?;
        // Rows and heads are deleted together, so a head that is still there vouches for the rows.
        let head = self.load_retrieval_projection_head_for_repository_snapshot_family(
            repository_id,
            snapshot_id,
            "path_relation",
        )?;
        Ok(head.map(|_| relations))
    }

    fn load_path_relations(
        &self,
        repository_id: &str,
        snapshot_id: &str,
        condition: &str,
    ) -> FriggResult<Vec<PathRelationProjection>> {
        let (repository_id, snapshot_id) =
            normalize_repository_snapshot_ids(repository_id, snapshot_id)?;

        let conn = self.open_current_schema_connection()?;
        let mut stmt = conn.prepare(&format!(
            r#"
            SELECT src_path, dst_path, relation_kind, evidence_source, src_symbol_id, dst_symbol_id,
                   src_family_bits, dst_family_bits, shared_terms_json, score_hint
            FROM path_relation_projection
            WHERE repository_id = ?1 AND snapshot_id = ?2 {condition}
            ORDER BY ordinal ASC
            "#
        )).map_err(|err| {
            FriggError::Internal(format!(
                "failed to prepare path relation projection load query for repository '{repository_id}' snapshot '{snapshot_id}': {err}"
            ))
        })?;
        stmt.query_map((repository_id.as_str(), snapshot_id.as_str()), |row| {
            let shared_terms_json = row.get::<_, String>(8)?;
            Ok(PathRelationProjection {
                src_path: row.get(0)?,
                dst_path: row.get(1)?,
                relation_kind: row.get(2)?,
                evidence_source: row.get(3)?,
                src_symbol_id: row.get(4)?,
                dst_symbol_id: row.get(5)?,
                src_family_bits: i64_to_u64(row.get::<_, i64>(6)?, "src_family_bits")?,
                dst_family_bits: i64_to_u64(row.get::<_, i64>(7)?, "dst_family_bits")?,
                shared_terms: serde_json::from_str(&shared_terms_json).map_err(|err| {
                    rusqlite::Error::FromSqlConversionFailure(
                        8,
                        rusqlite::types::Type::Text,
                        Box::new(err),
                    )
                })?,
                score_hint: i64_to_u64(row.get::<_, i64>(9)?, "score_hint")? as usize,
            })
        }).map_err(|err| {
            FriggError::Internal(format!(
                "failed to query path relation projections for repository '{repository_id}' snapshot '{snapshot_id}': {err}"
            ))
        })?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|err| {
            FriggError::Internal(format!(
                "failed to decode path relation projections for repository '{repository_id}' snapshot '{snapshot_id}': {err}"
            ))
        })
    }
}
