//! Current SQLite schema for repository storage.
//!
//! Frigg treats `.frigg/storage.sqlite3` as regenerable local index state. Empty databases are
//! initialized with this schema, and a database with an older schema version is emptied and indexed
//! again instead of running migrations. A newer version is rejected.

/// Latest durable storage schema version written to empty SQLite databases.
pub(crate) const CURRENT_SCHEMA_VERSION: i64 = 21;

/// Full SQLite DDL for the current durable storage schema.
pub(crate) const CURRENT_SCHEMA_SQL: &str = r#"
    CREATE TABLE IF NOT EXISTS schema_version (
      id INTEGER PRIMARY KEY CHECK (id = 1),
      version INTEGER NOT NULL,
      updated_at TEXT NOT NULL
    );

    CREATE TABLE IF NOT EXISTS repository (
      repository_id TEXT PRIMARY KEY,
      root_path TEXT NOT NULL,
      display_name TEXT NOT NULL,
      created_at TEXT NOT NULL
    );

    CREATE TABLE IF NOT EXISTS snapshot (
      snapshot_id TEXT PRIMARY KEY,
      repository_id TEXT NOT NULL REFERENCES repository(repository_id) ON DELETE CASCADE,
      kind TEXT NOT NULL,
      revision TEXT,
      created_at TEXT NOT NULL,
      files TEXT NOT NULL DEFAULT '[]',
      files_hash BLOB NOT NULL DEFAULT x'',
      kept_facts TEXT,
      files_checked_at INTEGER
    );

    CREATE INDEX IF NOT EXISTS idx_snapshot_repository_created_snapshot
    ON snapshot (repository_id, created_at DESC, snapshot_id DESC);

    CREATE TABLE IF NOT EXISTS source_facts (
      id INTEGER PRIMARY KEY,
      repository_id TEXT NOT NULL REFERENCES repository(repository_id) ON DELETE CASCADE,
      path TEXT NOT NULL,
      content_key TEXT NOT NULL,
      declared_names BLOB NOT NULL DEFAULT x'',
      used_names BLOB NOT NULL DEFAULT x'',
      facts BLOB NOT NULL
    );

    CREATE TABLE IF NOT EXISTS current_facts (
      repository_id TEXT NOT NULL REFERENCES repository(repository_id) ON DELETE CASCADE,
      path TEXT NOT NULL,
      content_key TEXT NOT NULL,
      facts_id INTEGER NOT NULL,
      PRIMARY KEY (repository_id, path)
    ) WITHOUT ROWID;

    CREATE INDEX IF NOT EXISTS idx_source_facts_without_tree
    ON source_facts (repository_id, path) WHERE length(facts) = 0;

    CREATE TABLE IF NOT EXISTS semantic_head (
      repository_id TEXT NOT NULL,
      provider TEXT NOT NULL,
      model TEXT NOT NULL,
      covered_snapshot_id TEXT NOT NULL,
      live_chunk_count INTEGER NOT NULL DEFAULT 0,
      last_refresh_reason TEXT,
      created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
      updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
      PRIMARY KEY (repository_id, provider, model)
    );

    CREATE INDEX IF NOT EXISTS idx_semantic_head_repo_snapshot
    ON semantic_head (repository_id, covered_snapshot_id, provider, model);

    CREATE TABLE IF NOT EXISTS semantic_chunk (
      repository_id TEXT NOT NULL,
      provider TEXT NOT NULL,
      model TEXT NOT NULL,
      chunk_id TEXT NOT NULL,
      snapshot_id TEXT NOT NULL,
      path TEXT NOT NULL,
      language TEXT NOT NULL,
      chunk_index INTEGER NOT NULL,
      start_line INTEGER NOT NULL,
      end_line INTEGER NOT NULL,
      content_hash_blake3 TEXT NOT NULL,
      content_text TEXT NOT NULL,
      created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
      updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
      PRIMARY KEY (repository_id, provider, model, chunk_id)
    );

    CREATE INDEX IF NOT EXISTS idx_semantic_chunk_repo_model_snapshot_path_chunk
    ON semantic_chunk (repository_id, provider, model, snapshot_id, path, chunk_index, chunk_id);

    CREATE INDEX IF NOT EXISTS idx_semantic_chunk_repo_snapshot_path_model
    ON semantic_chunk (repository_id, snapshot_id, path, provider, model, chunk_id);

    CREATE TABLE IF NOT EXISTS semantic_chunk_embedding (
      repository_id TEXT NOT NULL,
      provider TEXT NOT NULL,
      model TEXT NOT NULL,
      chunk_id TEXT NOT NULL,
      snapshot_id TEXT NOT NULL,
      trace_id TEXT,
      embedding_blob BLOB NOT NULL,
      dimensions INTEGER NOT NULL,
      created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
      updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
      PRIMARY KEY (repository_id, provider, model, chunk_id)
    );

    CREATE TABLE IF NOT EXISTS row_block (
      id INTEGER PRIMARY KEY,
      hash BLOB NOT NULL UNIQUE,
      rows TEXT NOT NULL
    );

    CREATE TABLE IF NOT EXISTS retrieval_projection_head (
      repository_id TEXT NOT NULL REFERENCES repository(repository_id) ON DELETE CASCADE,
      snapshot_id TEXT NOT NULL REFERENCES snapshot(snapshot_id) ON DELETE CASCADE,
      family TEXT NOT NULL,
      heuristic_version INTEGER NOT NULL,
      row_count INTEGER NOT NULL,
      scip_key TEXT NOT NULL,
      outdated_paths TEXT NOT NULL,
      blocks TEXT NOT NULL,
      blocks_hash BLOB NOT NULL,
      created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
      updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
      PRIMARY KEY (snapshot_id, family)
    );

"#;

/// Tables that must exist before storage accepts an existing database file.
pub(crate) const REQUIRED_TABLES: &[&str] = &[
    "schema_version",
    "repository",
    "snapshot",
    "source_facts",
    "current_facts",
    "semantic_head",
    "semantic_chunk",
    "semantic_chunk_embedding",
    "row_block",
    "retrieval_projection_head",
];
