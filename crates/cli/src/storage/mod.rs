//! SQLite storage for the manifests, source facts, projections and semantic state
//! shared by indexing, search and MCP processes.
//!
//! A manifest can commit before its projections or embeddings. Check the projection
//! and semantic heads for snapshot coverage rather than assuming the latest manifest is ready.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use crate::domain::{FriggError, FriggResult, PathClass, SourceClass};
use rusqlite::Connection;

mod db_runtime;
mod exact_vector_scan;
mod lifecycle;
mod manifest_store;
mod projection_store;
mod provenance_path;
mod schema;
mod semantic_store;
mod source_facts;
mod types;
mod vector_store;
#[cfg(test)]
pub(crate) use db_runtime::{
    DEFAULT_SQLITE_BUSY_TIMEOUT_MS, reset_semantic_read_trace, snapshot_semantic_read_trace,
    sqlite_busy_timeout_ms_from_raw,
};
pub(crate) use db_runtime::{RequestConnection, with_open_connections};
use db_runtime::{
    count_snapshots_for_repository_and_kind, database_has_user_tables, i64_to_u64,
    load_latest_manifest_snapshot_id_for_repository,
    load_semantic_head_snapshot_ids_for_repository, load_snapshot_ids_for_repository_and_kind,
    open_connection, open_existing_connection, open_existing_read_only_connection,
    read_schema_version, run_repository_roundtrip_probe, set_schema_version, table_exists,
    usize_to_i64,
};
pub use manifest_store::rewrite_snapshot_files;
pub(crate) use projection_store::{
    FileRow, ProjectionBase, ProjectionRow, ProjectionRows, RowsInOrder, Text, rows_of_block,
};
pub use provenance_path::{
    ensure_provenance_db_parent_dir, resolve_provenance_db_path,
    resolve_workspace_relative_write_path,
};
pub(crate) use schema::{CURRENT_SCHEMA_SQL, CURRENT_SCHEMA_VERSION, REQUIRED_TABLES};
pub use types::*;

pub(super) const SNAPSHOT_KIND_MANIFEST: &str = "manifest";

const INVARIANT_MANIFEST_ROWS_REQUIRE_MANIFEST_SNAPSHOTS: &str =
    "manifest_rows_require_manifest_snapshots";
const INVARIANT_SEMANTIC_HEAD_REQUIRES_MANIFEST_SNAPSHOT: &str =
    "semantic_head_requires_manifest_snapshot";
const INVARIANT_SEMANTIC_CHUNKS_HAVE_VALID_EMBEDDINGS: &str =
    "semantic_chunks_have_valid_embeddings";

/// Path-based handle. Cloning it does not open or duplicate a database connection.
#[derive(Debug, Clone)]
pub struct Storage {
    db_path: PathBuf,
}

/// Side-effect-free storage facts used by CLI and HTTP status surfaces.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StorageRepositoryInspection {
    pub schema_version: i64,
    pub has_manifest: bool,
}

/// Shares a schema-checked connection across index phases, not a single transaction.
#[derive(Debug)]
pub(crate) struct StorageSession {
    db_path: PathBuf,
    conn: RequestConnection,
}

/// Maximum width for stored and query vectors. Cosine search zero-pads shorter vectors.
pub const DEFAULT_VECTOR_DIMENSIONS: usize = 1_536;
/// Recent manifests kept per repository. Protected snapshots can outlive this window.
pub const DEFAULT_RETAINED_MANIFEST_SNAPSHOTS: usize = 8;
/// Maximum candidates retained by a vector scan before filtering.
pub(crate) const MAX_SEMANTIC_VECTOR_MATCHES: usize = 4_096;
/// Hidden workspace directory containing durable Frigg storage artifacts.
pub const PROVENANCE_STORAGE_DIR: &str = ".frigg";
/// SQLite database filename under [`PROVENANCE_STORAGE_DIR`].
pub const PROVENANCE_STORAGE_DB_FILE: &str = "storage.sqlite3";

/// Latest durable storage schema version expected by this build.
pub fn latest_storage_schema_version() -> i64 {
    CURRENT_SCHEMA_VERSION
}

#[cfg(test)]
mod tests;
