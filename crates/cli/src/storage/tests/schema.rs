//! Regression tests for current storage schema initialization and verification.

use super::support::*;

#[test]
fn initialize_applies_base_schema_and_version() -> FriggResult<()> {
    let db_path = temp_db_path("init-base-schema");
    let storage = Storage::new(&db_path);

    storage.initialize()?;

    assert_eq!(storage.schema_version()?, CURRENT_SCHEMA_VERSION);

    let conn = open_test_connection(&db_path)?;
    for table in REQUIRED_TABLES {
        assert!(
            table_exists(&conn, table)?,
            "expected table '{table}' to exist"
        );
    }

    cleanup_db(&db_path);
    Ok(())
}

#[test]
fn initialize_leaves_a_missing_database_and_its_journals_alone() -> FriggResult<()> {
    let db = temp_db_path("missing-database");
    let storage = Storage::new(&db);
    for extension in ["sqlite3-wal", "sqlite3-shm", "sqlite3-journal"] {
        let sidecar = db.with_extension(extension);
        fs::write(&sidecar, b"old contents")?;
        let err = storage
            .initialize()
            .expect_err("journal without a database");
        assert!(err.to_string().contains(extension), "{err}");
        assert!(!db.exists());
        assert_eq!(fs::read(&sidecar)?, b"old contents");
        fs::remove_file(sidecar)?;
    }
    storage.initialize()?;
    storage.require_current_schema()?;
    cleanup_db(&db);
    Ok(())
}

#[test]
fn storage_connections_install_busy_timeout() -> FriggResult<()> {
    let db_path = temp_db_path("connection-busy-timeout");
    let storage = Storage::new(&db_path);

    storage.initialize()?;

    let conn = open_connection(&db_path)?;
    let busy_timeout_ms: i64 = conn
        .query_row("PRAGMA busy_timeout", [], |row| row.get(0))
        .map_err(|err| {
            FriggError::Internal(format!("failed to read sqlite busy timeout: {err}"))
        })?;
    assert_eq!(busy_timeout_ms as u64, DEFAULT_SQLITE_BUSY_TIMEOUT_MS);

    cleanup_db(&db_path);
    Ok(())
}

fn count_repositories(storage: &Storage) -> FriggResult<i64> {
    count_rows(&*storage.open_current_schema_connection()?, "repository")
}

fn opened_connections() -> usize {
    snapshot_semantic_read_trace().open_connection_calls
}

#[test]
fn a_request_uses_one_connection_and_sees_every_change() -> FriggResult<()> {
    let root = temp_db_path("request-connection").with_extension("");
    let (folder, new_folder) = (root.join("index"), root.join("new-index"));
    for folder in [&folder, &new_folder] {
        fs::create_dir_all(folder).map_err(FriggError::Io)?;
    }
    let db_path = folder.join("storage.sqlite3");
    let wal_path = folder.join("storage.sqlite3-wal");
    let storage = Storage::new(&db_path);
    let new_storage = Storage::new(new_folder.join("storage.sqlite3"));
    storage.initialize()?;
    new_storage.initialize()?;
    for name in ["one", "two", "three"] {
        new_storage.upsert_repository(name, Path::new("/tmp/new"), name)?;
    }
    let other_program = open_test_connection(&db_path)?;
    let insert = "INSERT INTO repository (repository_id, root_path, display_name, created_at)
        VALUES ('mine', '/tmp/mine', 'mine', '')";

    reset_semantic_read_trace();
    with_open_connections(|| -> FriggResult<()> {
        assert_eq!(count_repositories(&storage)?, 0);
        other_program.execute(insert, []).expect("insert");
        assert_eq!(count_repositories(&storage)?, 1);
        assert_eq!(opened_connections(), 1);

        // A connection that still reads would keep the log from being emptied.
        let busy: i64 = other_program
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| row.get(0))
            .expect("checkpoint");
        assert_eq!(busy, 0);
        let wal = fs::metadata(&wal_path).map_err(FriggError::Io)?;
        assert_eq!(wal.len(), 0);

        let unfinished = storage.open_current_schema_connection()?;
        unfinished
            .execute_batch("BEGIN; DELETE FROM repository;")
            .expect("delete");
        drop(unfinished);
        assert_eq!(count_repositories(&storage)?, 1);
        assert_eq!(opened_connections(), 2);

        fs::rename(&folder, root.join("old-index")).map_err(FriggError::Io)?;
        assert!(count_repositories(&storage).is_err());
        fs::rename(&new_folder, &folder).map_err(FriggError::Io)?;
        assert_eq!(count_repositories(&storage)?, 3);
        Ok(())
    })?;

    let _ = fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn a_connection_of_a_request_ends_with_it_and_stays_on_its_thread() -> FriggResult<()> {
    let db_path = temp_db_path("request-connection-end");
    let storage = Storage::new(&db_path);
    storage.initialize()?;
    let read_twice = || {
        count_repositories(&storage).expect("first read");
        count_repositories(&storage).expect("second read");
    };

    reset_semantic_read_trace();
    read_twice();
    assert_eq!(opened_connections(), 2, "no request keeps them");
    with_open_connections(|| {
        read_twice();
        assert_eq!(opened_connections(), 3);
        std::thread::scope(|threads| {
            threads.spawn(|| {
                read_twice();
                assert_eq!(opened_connections(), 2, "a thread shares nothing");
            });
        });
        // The log exists for as long as a connection is open.
        assert!(db_path.with_extension("sqlite3-wal").exists());
    });
    assert!(!db_path.with_extension("sqlite3-wal").exists());

    let request = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        with_open_connections(|| {
            read_twice();
            assert!(db_path.with_extension("sqlite3-wal").exists());
            std::panic::resume_unwind(Box::new("a request that fails"));
        })
    }));
    assert!(request.is_err());
    assert!(!db_path.with_extension("sqlite3-wal").exists());
    reset_semantic_read_trace();
    read_twice();
    assert_eq!(opened_connections(), 2);

    cleanup_db(&db_path);
    Ok(())
}

#[test]
fn an_outdated_schema_is_replaced_beside_the_connection_of_a_request() -> FriggResult<()> {
    let db_path = temp_db_path("request-connection-upgrade");
    let storage = Storage::new(&db_path);
    storage.initialize()?;
    storage.upsert_repository("old", Path::new("/tmp/old"), "old")?;

    with_open_connections(|| -> FriggResult<()> {
        assert_eq!(count_repositories(&storage)?, 1);
        std::thread::scope(|threads| {
            let upgrade = threads.spawn(|| -> FriggResult<()> {
                open_test_connection(&db_path)?
                    .execute("UPDATE schema_version SET version = version - 1", [])
                    .expect("downgrade");
                storage.initialize()
            });
            upgrade.join().expect("upgrade thread")
        })?;
        assert_eq!(count_repositories(&storage)?, 0);
        Ok(())
    })?;

    cleanup_db(&db_path);
    Ok(())
}

#[test]
fn storage_connections_use_wal_normal_synchronous() -> FriggResult<()> {
    let db_path = temp_db_path("connection-synchronous-normal");
    let storage = Storage::new(&db_path);

    storage.initialize()?;

    let conn = open_connection(&db_path)?;
    let synchronous: i64 = conn
        .query_row("PRAGMA synchronous", [], |row| row.get(0))
        .map_err(|err| {
            FriggError::Internal(format!("failed to read sqlite synchronous pragma: {err}"))
        })?;
    assert_eq!(synchronous, 1, "NORMAL synchronous mode should be active");

    cleanup_db(&db_path);
    Ok(())
}

#[test]
fn wal_checkpoint_truncate_does_not_wait_on_active_reader() -> FriggResult<()> {
    let db_path = temp_db_path("wal-checkpoint-active-reader");
    let storage = Storage::new(&db_path);

    storage.initialize()?;
    storage.upsert_repository(
        "repo-before-reader",
        Path::new("/tmp/repo-before"),
        "Before",
    )?;

    let mut reader_conn = open_connection(&db_path)?;
    let reader_tx = reader_conn
        .transaction_with_behavior(rusqlite::TransactionBehavior::Deferred)
        .map_err(|err| {
            FriggError::Internal(format!("failed to start reader transaction: {err}"))
        })?;
    let _count: i64 = reader_tx
        .query_row("SELECT COUNT(*) FROM repository", [], |row| row.get(0))
        .map_err(|err| {
            FriggError::Internal(format!("failed to pin reader transaction snapshot: {err}"))
        })?;

    storage.upsert_repository("repo-after-reader", Path::new("/tmp/repo-after"), "After")?;

    let session = storage.open_session()?;
    let started_at = std::time::Instant::now();
    let err = session
        .checkpoint_wal_truncate()
        .expect_err("active reader should make truncate checkpoint skip");
    assert!(
        started_at.elapsed() < std::time::Duration::from_millis(500),
        "nonblocking checkpoint should not wait on the normal busy timeout"
    );
    assert!(
        err.to_string().contains("busy"),
        "unexpected checkpoint error: {err}"
    );

    drop(reader_tx);
    cleanup_db(&db_path);
    Ok(())
}

#[test]
fn sqlite_busy_timeout_override_parses_positive_milliseconds() -> FriggResult<()> {
    assert_eq!(
        sqlite_busy_timeout_ms_from_raw(None)?,
        DEFAULT_SQLITE_BUSY_TIMEOUT_MS
    );
    assert_eq!(sqlite_busy_timeout_ms_from_raw(Some(" 45000 "))?, 45_000);

    let zero = sqlite_busy_timeout_ms_from_raw(Some("0"))
        .expect_err("zero busy timeout should be rejected");
    assert!(
        zero.to_string().contains("must be greater than 0"),
        "unexpected zero-timeout error: {zero}"
    );

    let invalid = sqlite_busy_timeout_ms_from_raw(Some("later"))
        .expect_err("non-numeric busy timeout should be rejected");
    assert!(
        invalid.to_string().contains("positive integer"),
        "unexpected invalid-timeout error: {invalid}"
    );

    Ok(())
}

#[test]
fn initialize_is_idempotent() -> FriggResult<()> {
    let db_path = temp_db_path("init-idempotent");
    let storage = Storage::new(&db_path);

    storage.initialize()?;
    {
        let conn = open_test_connection(&db_path)?;
        conn.execute(
            r#"
                INSERT INTO repository (repository_id, root_path, display_name, created_at)
                VALUES ('repo-1', '/tmp/repo-1', 'Repo 1', '2026-03-04T00:00:00Z')
                "#,
            [],
        )
        .map_err(|err| {
            FriggError::Internal(format!("failed to seed repository row for test: {err}"))
        })?;
    }

    storage.initialize()?;

    assert_eq!(storage.schema_version()?, CURRENT_SCHEMA_VERSION);

    let conn = open_test_connection(&db_path)?;
    let schema_version_rows: i64 = conn
        .query_row("SELECT COUNT(*) FROM schema_version", [], |row| row.get(0))
        .map_err(|err| {
            FriggError::Internal(format!("failed to count schema version rows: {err}"))
        })?;
    assert_eq!(schema_version_rows, 1);

    let repository_rows: i64 = conn
        .query_row("SELECT COUNT(*) FROM repository", [], |row| row.get(0))
        .map_err(|err| FriggError::Internal(format!("failed to count repository rows: {err}")))?;
    assert_eq!(repository_rows, 1);

    cleanup_db(&db_path);
    Ok(())
}

#[test]
fn initialize_replaces_the_schema_of_an_older_frigg() -> FriggResult<()> {
    let db_path = temp_db_path("init-outdated-schema");
    let conn = open_test_connection(&db_path)?;
    // As in version 11: `repository` had other columns, and a sqlite-vec table stood beside the
    // ordinary tables that hold its data.
    conn.execute_batch(
        r#"
        CREATE TABLE schema_version (
          id INTEGER PRIMARY KEY CHECK (id = 1),
          version INTEGER NOT NULL,
          updated_at TEXT NOT NULL
        );
        INSERT INTO schema_version (id, version, updated_at) VALUES (1, 11, CURRENT_TIMESTAMP);
        CREATE TABLE repository (old_id TEXT PRIMARY KEY);
        CREATE TABLE old_child (old_id TEXT REFERENCES repository (old_id));
        INSERT INTO repository VALUES ('repo-1');
        INSERT INTO old_child VALUES ('repo-1');
        CREATE TABLE embedding_vectors_chunks (chunk_id INTEGER PRIMARY KEY AUTOINCREMENT);
        INSERT INTO embedding_vectors_chunks DEFAULT VALUES;
        PRAGMA writable_schema = ON;
        INSERT INTO sqlite_schema (type, name, tbl_name, rootpage, sql)
        VALUES ('table', 'embedding_vectors', 'embedding_vectors', 0,
          'CREATE VIRTUAL TABLE embedding_vectors USING vec0(embedding float[3])');
        PRAGMA writable_schema = RESET;
        "#,
    )
    .map_err(|err| FriggError::Internal(format!("failed to seed outdated schema: {err}")))?;

    // The connection above stays open, as a running server's would.
    let storage = Storage::new(&db_path);
    storage.initialize()?;
    storage.verify_runtime_readiness()?;

    let old_tables: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_schema WHERE name LIKE 'old_%' OR name LIKE 'embedding_vectors%'",
            [],
            |row| row.get(0),
        )
        .map_err(|err| FriggError::Internal(format!("failed to count old tables: {err}")))?;
    assert_eq!(old_tables, 0);
    assert_eq!(storage.sole_repository_id()?, None);

    cleanup_db(&db_path);
    Ok(())
}

#[test]
fn initialize_leaves_the_schema_of_a_newer_frigg_alone() -> FriggResult<()> {
    let db_path = temp_db_path("init-newer-schema");
    let newer_version = CURRENT_SCHEMA_VERSION + 1;
    {
        let conn = open_test_connection(&db_path)?;
        conn.execute_batch(&format!(
            r#"
            CREATE TABLE schema_version (
              id INTEGER PRIMARY KEY CHECK (id = 1),
              version INTEGER NOT NULL,
              updated_at TEXT NOT NULL
            );
            INSERT INTO schema_version (id, version, updated_at)
            VALUES (1, {newer_version}, CURRENT_TIMESTAMP);
            "#,
        ))
        .map_err(|err| FriggError::Internal(format!("failed to seed newer schema: {err}")))?;
    }

    let storage = Storage::new(&db_path);
    let err = storage
        .initialize()
        .expect_err("initialize should reject incompatible storage");
    assert!(
        matches!(&err, FriggError::StorageSchemaIncompatible { .. }),
        "incompatible schema should use a typed error variant, got: {err}"
    );
    let message = err.to_string();
    assert!(
        message.contains("storage schema is incompatible"),
        "unexpected incompatible-schema error: {message}"
    );
    assert!(
        message.contains("delete"),
        "incompatible-schema error should tell the user to delete and regenerate: {message}"
    );
    assert_eq!(storage.schema_version()?, newer_version);

    cleanup_db(&db_path);
    Ok(())
}

#[test]
fn read_paths_reject_incompatible_existing_schema() -> FriggResult<()> {
    let db_path = temp_db_path("read-incompatible-schema");
    {
        let conn = open_test_connection(&db_path)?;
        conn.execute_batch(
            r#"
            CREATE TABLE schema_version (
              id INTEGER PRIMARY KEY CHECK (id = 1),
              version INTEGER NOT NULL,
              updated_at TEXT NOT NULL
            );
            INSERT INTO schema_version (id, version, updated_at)
            VALUES (1, 10, CURRENT_TIMESTAMP);
            "#,
        )
        .map_err(|err| {
            FriggError::Internal(format!("failed to seed incompatible schema version: {err}"))
        })?;
    }

    let storage = Storage::new(&db_path);
    let err = storage
        .load_latest_manifest_for_repository("repo-1")
        .expect_err("manifest reads should reject incompatible storage");
    assert!(
        matches!(&err, FriggError::StorageSchemaIncompatible { .. }),
        "incompatible schema reads should use a typed error variant, got: {err}"
    );
    let message = err.to_string();
    assert!(
        message.contains("storage schema is incompatible"),
        "unexpected incompatible-schema read error: {message}"
    );

    cleanup_db(&db_path);
    Ok(())
}

#[test]
fn verify_succeeds_after_initialize() -> FriggResult<()> {
    let db_path = temp_db_path("verify-success");
    let storage = Storage::new(&db_path);

    storage.initialize()?;
    storage.validate_embeddings()?;

    cleanup_db(&db_path);
    Ok(())
}

#[test]
fn verify_missing_db_fails_without_creating_file() {
    let db_path = temp_db_path("verify-missing-db-no-create");
    let storage = Storage::new(&db_path);

    let err = storage
        .validate_embeddings()
        .expect_err("verify should fail when the storage db file is missing");
    let message = err.to_string();
    assert!(
        message.contains("storage db file is missing"),
        "unexpected missing-db verify error: {message}"
    );
    assert!(
        message.contains("frigg init") || message.contains("frigg index"),
        "missing-db verify error should tell the user how to create storage: {message}"
    );
    assert!(
        !db_path.exists(),
        "verify must not create an empty sqlite file for missing storage"
    );
}

#[test]
fn verify_fails_when_required_table_missing() -> FriggResult<()> {
    let db_path = temp_db_path("verify-missing-table");
    let storage = Storage::new(&db_path);

    storage.initialize()?;
    {
        let conn = open_test_connection(&db_path)?;
        conn.execute("DROP TABLE snapshot", []).map_err(|err| {
            FriggError::Internal(format!(
                "failed to drop snapshot table for verify test: {err}"
            ))
        })?;
    }

    let err = storage
        .validate_embeddings()
        .expect_err("verify should fail when schema table is missing");
    let err_message = err.to_string();
    assert!(
        err_message.contains("missing required table 'snapshot'"),
        "unexpected verify error: {err_message}"
    );

    cleanup_db(&db_path);
    Ok(())
}

#[test]
fn verify_fails_when_manifest_rows_reference_non_manifest_snapshots() -> FriggResult<()> {
    let db_path = temp_db_path("verify-non-manifest-manifest-row");
    let storage = Storage::new(&db_path);

    storage.initialize()?;
    {
        let conn = open_test_connection(&db_path)?;
        conn.execute(
            "INSERT INTO repository (repository_id, root_path, display_name, created_at) VALUES ('repo-1', '/tmp/repo-1', 'Repo 1', '2026-03-11T00:00:00Z')",
            [],
        )
        .map_err(|err| FriggError::Internal(format!("failed to seed repository row for manifest invariant test: {err}")))?;
        conn.execute(
            r#"
            INSERT INTO snapshot (snapshot_id, repository_id, kind, revision, created_at)
            VALUES ('snapshot-semantic', 'repo-1', 'semantic', NULL, '2026-03-11T00:00:00Z')
            "#,
            [],
        )
        .map_err(|err| {
            FriggError::Internal(format!(
                "failed to seed non-manifest snapshot for manifest invariant test: {err}"
            ))
        })?;
        conn.execute(
            "UPDATE snapshot SET files = '[1]' WHERE snapshot_id = 'snapshot-semantic'",
            [],
        )
        .map_err(|err| {
            FriggError::Internal(format!(
                "failed to seed drifted file list for manifest invariant test: {err}"
            ))
        })?;
    }

    let err = storage
        .validate_embeddings()
        .expect_err("verify should fail when a non-manifest snapshot has files");
    let err_message = err.to_string();
    assert!(
        err_message.contains("invariant=manifest_rows_require_manifest_snapshots"),
        "unexpected invariant error: {err_message}"
    );
    assert!(
        err_message.contains("count=1"),
        "unexpected manifest invariant count: {err_message}"
    );

    cleanup_db(&db_path);
    Ok(())
}

#[test]
fn initialize_creates_hotpath_indexes_for_snapshot_and_projection_queries() -> FriggResult<()> {
    let db_path = temp_db_path("hotpath-indexes");
    let storage = Storage::new(&db_path);
    storage.initialize()?;

    let conn = open_test_connection(&db_path)?;
    let prune_plan = explain_query_plan(
        &conn,
        "DELETE FROM retrieval_projection_head WHERE snapshot_id = 'snapshot-001'",
    )?;
    assert!(
        prune_plan.iter().any(|detail| detail.contains("SEARCH")),
        "expected pruning projection heads to use their key, got {prune_plan:?}"
    );

    let snapshot_plan = explain_query_plan(
        &conn,
        r#"
            SELECT snapshot_id
            FROM snapshot
            WHERE repository_id = 'repo-1'
            ORDER BY created_at DESC, rowid DESC
            LIMIT 1
            "#,
    )?;
    assert!(
        snapshot_plan
            .iter()
            .any(|detail| detail.contains("idx_snapshot_repository_created_snapshot")),
        "expected snapshot latest lookup plan to use hotpath index, got {snapshot_plan:?}"
    );

    cleanup_db(&db_path);
    Ok(())
}

#[test]
fn current_schema_enforces_snapshot_repository_references() -> FriggResult<()> {
    let db_path = temp_db_path("fk-manifest-references");
    let storage = Storage::new(&db_path);
    storage.initialize()?;

    let conn = open_test_connection(&db_path)?;
    conn.execute_batch("PRAGMA foreign_keys = ON;")
        .map_err(|err| {
            FriggError::Internal(format!("failed to enable foreign key checks: {err}"))
        })?;

    let snapshot_repo_err = conn
        .execute(
            r#"
            INSERT INTO snapshot (snapshot_id, repository_id, kind, revision, created_at)
            VALUES ('snapshot-orphan', 'repo-missing', 'manifest', NULL, '2026-03-11T00:00:00Z')
            "#,
            [],
        )
        .expect_err("snapshot with missing repository should fail under FK constraint");
    assert!(snapshot_repo_err.to_string().contains("FOREIGN KEY"));

    cleanup_db(&db_path);
    Ok(())
}
