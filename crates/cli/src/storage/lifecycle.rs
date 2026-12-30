//! SQLite initialization, backup and readiness checks. Portable cache admission
//! additionally verifies SQLite integrity, foreign keys and all stored embeddings.

use std::time::Duration;

use super::*;

impl Storage {
    /// Creates a storage handle for the SQLite database at `db_path` without opening it yet.
    pub fn new(db_path: impl Into<PathBuf>) -> Self {
        Self {
            db_path: db_path.into(),
        }
    }

    /// Returns the configured path to `.frigg/storage.sqlite3` (or an override path).
    pub fn db_path(&self) -> &Path {
        &self.db_path
    }

    /// Initializes an empty database or discards an outdated index and recreates the schema.
    ///
    /// Rejects newer schemas and nonempty databases without a schema version.
    pub fn initialize(&self) -> FriggResult<()> {
        self.write_database(|conn| {
            conn.execute_batch("PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL;")
                .map_err(|err| {
                    FriggError::Internal(format!("failed to configure sqlite pragmas: {err}"))
                })?;
            self.ensure_current_schema(conn)
        })
    }

    /// Copies the database in a single SQLite backup step, so writes to the source don't restart
    /// the copy and readers of an existing destination can finish on their original snapshot.
    pub fn backup_to(&self, destination: &Path) -> FriggResult<()> {
        let source = open_existing_connection(&self.db_path)?;
        Storage::new(destination).write_database(|conn| {
            rusqlite::backup::Backup::new(&source, conn)
                .and_then(|backup| {
                    backup.run_to_completion(std::ffi::c_int::MAX, Duration::from_millis(10), None)
                })
                .map_err(|err| {
                    FriggError::Internal(format!("failed to copy sqlite database: {err}"))
                })?;
            // The copy is committed. Active readers may prevent WAL truncation without invalidating it.
            let _ = checkpoint_wal_truncate_on_connection(conn, destination);
            Ok(())
        })
    }

    /// Stage new databases until complete. Write existing ones in place to preserve SQLite locks.
    fn write_database(
        &self,
        write: impl Fn(&mut Connection) -> FriggResult<()>,
    ) -> FriggResult<()> {
        let db = &self.db_path;
        if db.try_exists()? {
            return write(&mut open_connection(db)?);
        }

        let mut builder = tempfile::Builder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            // Match SQLite's default permissions before the process umask.
            builder.permissions(fs::Permissions::from_mode(0o644));
        }
        let temporary = builder
            .prefix(".storage-")
            .tempfile_in(db.parent().unwrap_or_else(|| Path::new(".")))?
            .into_temp_path();
        // Do not lend this connection to a request. Closing it checkpoints the private database.
        write(&mut open_connection(&temporary)?)?;
        if let Some(path) = sqlite_sidecar(&temporary)? {
            return Err(FriggError::Internal(format!(
                "unfinished SQLite backup or initialization: '{}' remains",
                path.display()
            )));
        }
        // A reader can still have the deleted database open. Never replay its WAL or remove
        // a journal by name: another process may already be using that name for a new index.
        if let Some(path) = sqlite_sidecar(db)? {
            if !db.try_exists()? {
                return Err(FriggError::InvalidInput(format!(
                    "missing database '{}' still has '{}'; stop all processes using the index, move the remaining SQLite files aside, then run `frigg index`",
                    db.display(),
                    path.display()
                )));
            }
        } else {
            match temporary.persist_noclobber(db) {
                Ok(()) => return Ok(()),
                Err(err) if err.error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(err) => return Err(err.error.into()),
            }
        }
        // Another writer published its database first. Use SQLite's normal locking on it.
        write(&mut open_connection(db)?)
    }

    fn incompatible_schema_error(&self, found_version: i64) -> FriggError {
        FriggError::StorageSchemaIncompatible {
            found_version,
            expected_version: CURRENT_SCHEMA_VERSION,
            db_path: self.db_path.clone(),
        }
    }

    fn uninitialized_schema_error(&self) -> FriggError {
        FriggError::Internal(format!(
            "storage schema is uninitialized: '{}' has no Frigg schema_version row; run `frigg init` or `frigg index` to create current storage, or delete the file first if it is not a Frigg database",
            self.db_path.display()
        ))
    }

    /// Fails unless the on-disk schema matches this build's [`CURRENT_SCHEMA_VERSION`].
    ///
    /// Incompatible or uninitialized databases are rejected so callers rebuild regenerable
    /// index state rather than migrating in place.
    pub fn require_current_schema(&self) -> FriggResult<()> {
        let conn = open_existing_connection(&self.db_path)?;
        self.require_current_schema_on_connection(&conn)
    }

    /// Opens a writable connection after verifying the current storage schema.
    pub(crate) fn open_current_schema_connection(&self) -> FriggResult<RequestConnection> {
        let conn = open_existing_connection(&self.db_path)?;
        self.require_current_schema_on_connection(&conn)?;
        Ok(conn)
    }

    /// Opens a multi-phase [`StorageSession`] that reuses one schema-checked connection.
    pub(crate) fn open_session(&self) -> FriggResult<StorageSession> {
        let conn = self.open_current_schema_connection()?;
        Ok(StorageSession {
            db_path: self.db_path.clone(),
            conn,
        })
    }

    /// Distinguishes an empty database from an incompatible schema without changing either.
    pub(crate) fn require_current_schema_on_connection(
        &self,
        conn: &Connection,
    ) -> FriggResult<()> {
        if !table_exists(conn, "schema_version")? {
            if database_has_user_tables(conn)? {
                return Err(self.incompatible_schema_error(0));
            }
            return Err(self.uninitialized_schema_error());
        }

        let current_version = read_schema_version(conn)?;
        if current_version != CURRENT_SCHEMA_VERSION {
            return Err(self.incompatible_schema_error(current_version));
        }

        Ok(())
    }

    /// Replace tables in one transaction so concurrent readers never see a partial schema.
    fn replace_outdated_schema(&self, conn: &mut Connection) -> FriggResult<()> {
        let failed = |err: rusqlite::Error| {
            FriggError::Internal(format!(
                "failed to replace the outdated storage schema in '{}': {err}",
                self.db_path.display()
            ))
        };
        // Tables are dropped in any order. SQLite ignores this pragma inside a transaction.
        conn.execute_batch("PRAGMA foreign_keys = OFF;")
            .map_err(failed)?;
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(failed)?;

        // Another process may have replaced the schema while this one waited for the write lock.
        let found_version = read_schema_version(&tx)?;
        if found_version == CURRENT_SCHEMA_VERSION {
            return Ok(());
        }
        if found_version > CURRENT_SCHEMA_VERSION {
            return Err(self.incompatible_schema_error(found_version));
        }

        // SQLite cannot drop a sqlite-vec virtual table without the extension. Remove its
        // schema entry first, then drop its ordinary backing tables with the rest.
        tx.execute_batch(
            r#"
            PRAGMA writable_schema = ON;
            DELETE FROM sqlite_schema WHERE type = 'table' AND rootpage = 0;
            PRAGMA writable_schema = RESET;
            "#,
        )
        .map_err(failed)?;
        let tables = tx
            .prepare(
                "SELECT name FROM sqlite_schema WHERE type = 'table' AND name NOT LIKE 'sqlite_%'",
            )
            .and_then(|mut statement| {
                statement
                    .query_map([], |row| row.get::<_, String>(0))?
                    .collect::<Result<Vec<_>, _>>()
            })
            .map_err(failed)?;
        for table in tables {
            tx.execute_batch(&format!("DROP TABLE \"{}\"", table.replace('"', "\"\"")))
                .map_err(failed)?;
        }
        self.create_current_schema(tx)?;
        tracing::warn!(
            db = %self.db_path.display(),
            found_version,
            current_version = CURRENT_SCHEMA_VERSION,
            "replaced an outdated storage schema; the repository has to be indexed again"
        );
        Ok(())
    }

    fn create_current_schema(&self, tx: rusqlite::Transaction<'_>) -> FriggResult<()> {
        tx.execute_batch(CURRENT_SCHEMA_SQL).map_err(|err| {
            FriggError::Internal(format!(
                "failed to initialize current storage schema: {err}"
            ))
        })?;
        set_schema_version(&tx, CURRENT_SCHEMA_VERSION)?;
        tx.commit().map_err(|err| {
            FriggError::Internal(format!(
                "failed to commit current schema initialization transaction: {err}"
            ))
        })?;
        Ok(())
    }

    fn ensure_current_schema(&self, conn: &mut Connection) -> FriggResult<()> {
        if !table_exists(conn, "schema_version")? {
            if database_has_user_tables(conn)? {
                return Err(self.incompatible_schema_error(0));
            }
            let tx = conn.transaction().map_err(|err| {
                FriggError::Internal(format!(
                    "failed to start current schema initialization transaction: {err}"
                ))
            })?;
            return self.create_current_schema(tx);
        }

        let current_version = read_schema_version(conn)?;
        if current_version < CURRENT_SCHEMA_VERSION {
            return self.replace_outdated_schema(conn);
        }
        if current_version != CURRENT_SCHEMA_VERSION {
            return Err(self.incompatible_schema_error(current_version));
        }

        Ok(())
    }

    /// Reads the persisted schema version, or `0` when the schema_version table is absent.
    pub fn schema_version(&self) -> FriggResult<i64> {
        let conn = open_existing_connection(&self.db_path)?;
        if !table_exists(&conn, "schema_version")? {
            return Ok(0);
        }

        read_schema_version(&conn)
    }

    /// Inspects schema and manifest readiness through a strictly read-only SQLite connection.
    pub fn inspect_repository_read_only(
        &self,
        repository_id: &str,
    ) -> FriggResult<StorageRepositoryInspection> {
        let conn = open_existing_read_only_connection(&self.db_path)?;
        if !table_exists(&conn, "schema_version")? {
            return Ok(StorageRepositoryInspection {
                schema_version: 0,
                has_manifest: false,
            });
        }

        let schema_version = read_schema_version(&conn)?;
        let has_manifest = if schema_version == CURRENT_SCHEMA_VERSION {
            load_latest_manifest_snapshot_id_for_repository(&conn, repository_id)?.is_some()
        } else {
            false
        };
        Ok(StorageRepositoryInspection {
            schema_version,
            has_manifest,
        })
    }

    /// Checks the schema, repository writes and relational invariants without scanning vectors.
    pub fn verify_runtime_readiness(&self) -> FriggResult<()> {
        let mut conn = open_existing_connection(&self.db_path)?;
        self.require_current_schema_on_connection(&conn)?;
        self.verify_required_tables_on_connection(&conn)?;

        run_repository_roundtrip_probe(&mut conn)?;
        self.verify_relational_invariants_with_connection(&conn)?;
        Ok(())
    }

    /// Audits that every semantic chunk has an embedding the vector scan can compare.
    ///
    /// This reads every stored embedding and is intentionally reserved for
    /// `frigg index --validate-embeddings` and portable cache admission.
    pub fn validate_embeddings(&self) -> FriggResult<()> {
        self.verify_runtime_readiness()?;
        let conn = self.open_current_schema_connection()?;
        self.verify_embeddings_with_connection(&conn)
    }

    /// Applies the full admission gate for a staged portable cache database.
    ///
    /// Requires the current schema and tables, SQLite integrity and foreign-key checks, writable
    /// repository behavior, relational invariants, and a valid embedding for every semantic chunk.
    /// Callers may install the database only after this succeeds.
    pub fn verify_portable_cache(&self) -> FriggResult<()> {
        let mut conn = open_existing_connection(&self.db_path)?;
        self.require_current_schema_on_connection(&conn)?;
        self.verify_required_tables_on_connection(&conn)?;

        let integrity: String = conn
            .query_row("PRAGMA integrity_check", [], |row| row.get(0))
            .map_err(|err| {
                FriggError::Internal(format!(
                    "portable cache integrity check failed for '{}': {err}",
                    self.db_path.display()
                ))
            })?;
        if integrity != "ok" {
            return Err(FriggError::Internal(format!(
                "portable cache integrity check failed for '{}': {integrity}",
                self.db_path.display()
            )));
        }

        let foreign_key_violation = conn
            .prepare("PRAGMA foreign_key_check")
            .and_then(|mut statement| statement.exists([]))
            .map_err(|err| {
                FriggError::Internal(format!(
                    "portable cache foreign-key check failed for '{}': {err}",
                    self.db_path.display()
                ))
            })?;
        if foreign_key_violation {
            return Err(FriggError::Internal(format!(
                "portable cache contains foreign-key violations in '{}'",
                self.db_path.display()
            )));
        }

        run_repository_roundtrip_probe(&mut conn)?;
        self.verify_relational_invariants_with_connection(&conn)?;
        drop(conn);
        self.validate_embeddings()
    }

    /// Returns the durable repository partition when the database contains zero or one.
    ///
    /// Multiple partitions are rejected because portable storage and single-workspace command
    /// paths cannot safely infer which identity should receive subsequent reads and writes.
    pub fn sole_repository_id(&self) -> FriggResult<Option<String>> {
        let conn = open_existing_read_only_connection(&self.db_path)?;
        self.require_current_schema_on_connection(&conn)?;
        let mut statement = conn
            .prepare("SELECT repository_id FROM repository ORDER BY repository_id LIMIT 2")
            .map_err(|err| {
                FriggError::Internal(format!(
                    "failed to inspect repository identity in '{}': {err}",
                    self.db_path.display()
                ))
            })?;
        let repository_ids = statement
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(|err| {
                FriggError::Internal(format!(
                    "failed to query repository identity in '{}': {err}",
                    self.db_path.display()
                ))
            })?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|err| {
                FriggError::Internal(format!(
                    "failed to decode repository identity in '{}': {err}",
                    self.db_path.display()
                ))
            })?;
        match repository_ids.as_slice() {
            [] => Ok(None),
            [repository_id] => Ok(Some(repository_id.clone())),
            _ => Err(FriggError::Internal(format!(
                "portable storage requires one repository partition, found multiple in '{}'",
                self.db_path.display()
            ))),
        }
    }

    fn verify_required_tables_on_connection(&self, conn: &Connection) -> FriggResult<()> {
        for table in REQUIRED_TABLES {
            if !table_exists(conn, table)? {
                return Err(FriggError::Internal(format!(
                    "storage verification failed: missing required table '{table}' in '{}'; delete the storage DB and run `frigg index` to rebuild current storage",
                    self.db_path.display()
                )));
            }
        }

        let version = read_schema_version(conn)?;
        if version != CURRENT_SCHEMA_VERSION {
            return Err(FriggError::Internal(format!(
                "storage verification failed: schema version mismatch (found {version}, expected {CURRENT_SCHEMA_VERSION}); automatic schema migrations are disabled; delete '{}' and run `frigg index` to rebuild current storage",
                self.db_path.display()
            )));
        }
        Ok(())
    }

    /// Runtime readiness uses row counts rather than reading embedding blobs.
    fn verify_relational_invariants_with_connection(&self, conn: &Connection) -> FriggResult<()> {
        let invalid_manifest_rows: i64 = conn
            .query_row(
                r#"
                SELECT COUNT(*)
                FROM snapshot
                WHERE kind != ?1 AND files != '[]'
                "#,
                [SNAPSHOT_KIND_MANIFEST],
                |row| row.get(0),
            )
            .map_err(|err| {
                FriggError::Internal(format!(
                    "storage verification failed: invariant={} error=failed to count invalid manifest rows: {err}",
                    INVARIANT_MANIFEST_ROWS_REQUIRE_MANIFEST_SNAPSHOTS
                ))
            })?;
        if invalid_manifest_rows > 0 {
            return Err(FriggError::Internal(format!(
                "storage verification failed: invariant={} count={invalid_manifest_rows}",
                INVARIANT_MANIFEST_ROWS_REQUIRE_MANIFEST_SNAPSHOTS
            )));
        }

        let invalid_semantic_heads: i64 = conn
            .query_row(
                r#"
                SELECT COUNT(*)
                FROM semantic_head
                LEFT JOIN snapshot
                  ON snapshot.snapshot_id = semantic_head.covered_snapshot_id
                 AND snapshot.repository_id = semantic_head.repository_id
                WHERE snapshot.snapshot_id IS NULL OR snapshot.kind != ?1
                "#,
                [SNAPSHOT_KIND_MANIFEST],
                |row| row.get(0),
            )
            .map_err(|err| {
                FriggError::Internal(format!(
                    "storage verification failed: invariant={} error=failed to count invalid semantic heads: {err}",
                    INVARIANT_SEMANTIC_HEAD_REQUIRES_MANIFEST_SNAPSHOT
                ))
            })?;
        if invalid_semantic_heads > 0 {
            return Err(FriggError::Internal(format!(
                "storage verification failed: invariant={} count={invalid_semantic_heads}",
                INVARIANT_SEMANTIC_HEAD_REQUIRES_MANIFEST_SNAPSHOT
            )));
        }

        Ok(())
    }

    fn verify_embeddings_with_connection(&self, conn: &Connection) -> FriggResult<()> {
        let audit_error = |step: &str, err: rusqlite::Error| {
            FriggError::Internal(format!(
                "storage verification failed: invariant={INVARIANT_SEMANTIC_CHUNKS_HAVE_VALID_EMBEDDINGS} error=failed to {step} semantic partitions: {err}"
            ))
        };
        let partitions = conn
            .prepare(
                r#"
                SELECT repository_id, provider, model
                FROM semantic_head
                ORDER BY repository_id, provider, model
                "#,
            )
            .map_err(|err| audit_error("prepare", err))?
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })
            .map_err(|err| audit_error("query", err))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|err| audit_error("decode", err))?;

        let mut invalid_partitions = Vec::new();
        for (repository_id, provider, model) in partitions {
            let health =
                self.audit_semantic_embedding_partition(&repository_id, &provider, &model)?;
            if !health.embeddings_valid {
                invalid_partitions.push(format!("{repository_id}:{provider}:{model}"));
            }
        }
        if !invalid_partitions.is_empty() {
            return Err(FriggError::Internal(format!(
                "storage verification failed: invariant={INVARIANT_SEMANTIC_CHUNKS_HAVE_VALID_EMBEDDINGS} count={} partitions={}",
                invalid_partitions.len(),
                invalid_partitions.join(",")
            )));
        }

        Ok(())
    }
}

fn sqlite_sidecar(db: &Path) -> std::io::Result<Option<PathBuf>> {
    for suffix in ["-wal", "-shm", "-journal"] {
        let mut path = db.as_os_str().to_owned();
        path.push(suffix);
        match fs::symlink_metadata(&path) {
            Ok(_) => return Ok(Some(path.into())),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(err),
        }
    }
    Ok(None)
}

impl StorageSession {
    /// Attempts WAL truncation without waiting for busy connections.
    pub(crate) fn checkpoint_wal_truncate(&self) -> FriggResult<()> {
        checkpoint_wal_truncate_on_connection(&self.conn, &self.db_path)
    }
}

fn checkpoint_wal_truncate_on_connection(conn: &Connection, db_path: &Path) -> FriggResult<()> {
    let previous_busy_timeout_ms: i64 = conn
        .query_row("PRAGMA busy_timeout", [], |row| row.get(0))
        .map_err(|err| {
            FriggError::Internal(format!(
                "failed to read sqlite busy timeout before WAL checkpoint for '{}': {err}",
                db_path.display()
            ))
        })?;
    let previous_busy_timeout_ms = u64::try_from(previous_busy_timeout_ms).map_err(|err| {
        FriggError::Internal(format!(
            "invalid sqlite busy timeout before WAL checkpoint for '{}': {err}",
            db_path.display()
        ))
    })?;

    conn.busy_timeout(Duration::from_millis(0)).map_err(|err| {
        FriggError::Internal(format!(
            "failed to disable sqlite busy timeout for WAL checkpoint on '{}': {err}",
            db_path.display()
        ))
    })?;
    let checkpoint_result = conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| {
        Ok((
            row.get::<_, i64>(0)?,
            row.get::<_, i64>(1)?,
            row.get::<_, i64>(2)?,
        ))
    });
    let restore_result = conn.busy_timeout(Duration::from_millis(previous_busy_timeout_ms));

    restore_result.map_err(|err| {
        FriggError::Internal(format!(
            "failed to restore sqlite busy timeout after WAL checkpoint for '{}': {err}",
            db_path.display()
        ))
    })?;

    let (busy, _log_pages, _checkpointed_pages) = checkpoint_result.map_err(|err| {
        FriggError::Internal(format!(
            "failed to checkpoint sqlite WAL for '{}': {err}",
            db_path.display()
        ))
    })?;
    if busy > 0 {
        return Err(FriggError::Internal(format!(
            "sqlite WAL checkpoint for '{}' skipped because {busy} connection(s) were busy",
            db_path.display()
        )));
    }
    Ok(())
}
