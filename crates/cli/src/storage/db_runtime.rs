//! SQLite connection helpers, manifest loaders, and schema compatibility checks.
//!
//! Opens connections with a shared busy-timeout policy; rejects stale schema versions so callers rebuild regenerable index state instead of migrating in place.

use std::cell::RefCell;
use std::ops::{Deref, DerefMut};
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::domain::{FriggError, FriggResult};
use rusqlite::{Connection, OpenFlags, OptionalExtension, Transaction, TransactionBehavior};

use super::SNAPSHOT_KIND_MANIFEST;

/// Environment variable override for SQLite `busy_timeout` in milliseconds.
pub(crate) const SQLITE_BUSY_TIMEOUT_ENV: &str = "FRIGG_SQLITE_BUSY_TIMEOUT_MS";
/// Default SQLite busy-timeout used when [`SQLITE_BUSY_TIMEOUT_ENV`] is unset.
pub(crate) const DEFAULT_SQLITE_BUSY_TIMEOUT_MS: u64 = 30_000;

/// Test-only counters for semantic read-path instrumentation.
#[cfg(test)]
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct SemanticReadTrace {
    pub open_connection_calls: usize,
    pub read_context_opens: usize,
    pub readiness_checks: usize,
    pub membership_probes: usize,
    pub payload_load_calls: usize,
    pub payload_rows_loaded: usize,
    pub payload_text_bytes_loaded: usize,
}

#[cfg(test)]
thread_local! {
    static SEMANTIC_READ_TRACE: RefCell<SemanticReadTrace> =
        RefCell::new(SemanticReadTrace::default());
}

#[cfg(test)]
pub(crate) fn reset_semantic_read_trace() {
    SEMANTIC_READ_TRACE.with(|trace| {
        *trace.borrow_mut() = SemanticReadTrace::default();
    });
}

#[cfg(test)]
pub(crate) fn snapshot_semantic_read_trace() -> SemanticReadTrace {
    SEMANTIC_READ_TRACE.with(|trace| trace.borrow().clone())
}

#[cfg(test)]
pub(crate) fn record_semantic_open_connection() {
    SEMANTIC_READ_TRACE.with(|trace| {
        trace.borrow_mut().open_connection_calls += 1;
    });
}

#[cfg(test)]
pub(crate) fn record_semantic_read_context_open() {
    SEMANTIC_READ_TRACE.with(|trace| {
        trace.borrow_mut().read_context_opens += 1;
    });
}

#[cfg(test)]
pub(crate) fn record_semantic_readiness_check() {
    SEMANTIC_READ_TRACE.with(|trace| {
        trace.borrow_mut().readiness_checks += 1;
    });
}

#[cfg(test)]
pub(crate) fn record_semantic_payload_load(payload_rows_loaded: usize, payload_text_bytes: usize) {
    SEMANTIC_READ_TRACE.with(|trace| {
        let mut trace = trace.borrow_mut();
        trace.payload_load_calls += 1;
        trace.payload_rows_loaded += payload_rows_loaded;
        trace.payload_text_bytes_loaded += payload_text_bytes;
    });
}

pub(super) fn load_snapshot_ids_for_repository_and_kind(
    conn: &Connection,
    repository_id: &str,
    kind: &str,
) -> FriggResult<Vec<String>> {
    let mut statement = conn
        .prepare(
            r#"
            SELECT snapshot_id
            FROM snapshot
            WHERE repository_id = ?1 AND kind = ?2
            ORDER BY created_at DESC, rowid DESC
            "#,
        )
        .map_err(|err| {
            FriggError::Internal(format!(
                "failed to prepare snapshot id lookup for repository '{repository_id}' and kind '{kind}': {err}"
            ))
        })?;

    statement
        .query_map((repository_id, kind), |row| row.get::<_, String>(0))
        .map_err(|err| {
            FriggError::Internal(format!(
                "failed to query snapshot ids for repository '{repository_id}' and kind '{kind}': {err}"
            ))
        })?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|err| {
            FriggError::Internal(format!(
                "failed to decode snapshot ids for repository '{repository_id}' and kind '{kind}': {err}"
            ))
        })
}

pub(super) fn count_snapshots_for_repository_and_kind(
    conn: &Connection,
    repository_id: &str,
    kind: &str,
) -> FriggResult<usize> {
    let count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM snapshot WHERE repository_id = ?1 AND kind = ?2",
            (repository_id, kind),
            |row| row.get(0),
        )
        .map_err(|err| {
            FriggError::Internal(format!(
                "failed to count snapshots for repository '{repository_id}' and kind '{kind}': {err}"
            ))
        })?;
    usize::try_from(count).map_err(|err| {
        FriggError::Internal(format!(
            "snapshot count overflow for repository '{repository_id}' and kind '{kind}': {err}"
        ))
    })
}

pub(super) fn load_semantic_head_snapshot_ids_for_repository(
    conn: &Connection,
    repository_id: &str,
) -> FriggResult<Vec<String>> {
    let mut statement = conn
        .prepare(
            "SELECT covered_snapshot_id FROM semantic_head WHERE repository_id = ?1 ORDER BY covered_snapshot_id ASC",
        )
        .map_err(|err| {
            FriggError::Internal(format!(
                "failed to prepare semantic head snapshot lookup for repository '{repository_id}': {err}"
            ))
        })?;
    statement
        .query_map([repository_id], |row| row.get::<_, String>(0))
        .map_err(|err| {
            FriggError::Internal(format!(
                "failed to query semantic head snapshot ids for repository '{repository_id}': {err}"
            ))
        })?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|err| {
            FriggError::Internal(format!(
                "failed to decode semantic head snapshot ids for repository '{repository_id}': {err}"
            ))
        })
}

pub(super) fn open_connection(path: &Path) -> FriggResult<Connection> {
    open_connection_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE,
    )
}

/// A connection that the request on this thread uses again after it is dropped. To open one, SQLite
/// reads the whole schema, and closing the last one removes the files of the write-ahead log. A
/// question reads the database in about six places.
#[derive(Debug)]
pub(crate) struct RequestConnection(Option<OpenDatabase>);

#[derive(Debug)]
struct OpenDatabase {
    conn: Connection,
    path: PathBuf,
    /// An open connection keeps reading a file that was replaced since.
    file: Option<(u64, u64)>,
}

thread_local! {
    /// Connections that the request on this thread does not use right now. `None` when the thread
    /// answers no request, and then a connection closes as soon as it is dropped.
    static IDLE_CONNECTIONS: RefCell<Option<Vec<OpenDatabase>>> = const { RefCell::new(None) };
}

/// Runs a request that keeps its connections open until it ends.
pub(crate) fn with_open_connections<T>(request: impl FnOnce() -> T) -> T {
    struct Restore(Option<Vec<OpenDatabase>>);
    impl Drop for Restore {
        fn drop(&mut self) {
            IDLE_CONNECTIONS.replace(self.0.take());
        }
    }
    let _restore = Restore(IDLE_CONNECTIONS.replace(Some(Vec::new())));
    request()
}

impl Deref for RequestConnection {
    type Target = Connection;

    fn deref(&self) -> &Connection {
        &self.0.as_ref().expect("only drop takes it").conn
    }
}

impl DerefMut for RequestConnection {
    fn deref_mut(&mut self) -> &mut Connection {
        &mut self.0.as_mut().expect("only drop takes it").conn
    }
}

impl Drop for RequestConnection {
    fn drop(&mut self) {
        let database = self.0.take().filter(|open| open.conn.is_autocommit());
        IDLE_CONNECTIONS.with_borrow_mut(|idle| {
            if let (Some(idle), Some(database)) = (idle, database) {
                idle.push(database);
            }
        });
    }
}

pub(super) fn open_existing_connection(path: &Path) -> FriggResult<RequestConnection> {
    let file = file_id(&existing_db_file(path)?);
    let idle = IDLE_CONNECTIONS.with_borrow_mut(|idle| {
        let idle = idle.as_mut()?;
        let is_same = |open: &OpenDatabase| open.path == path && open.file == file;
        Some(idle.swap_remove(idle.iter().position(is_same)?))
    });
    let database = match idle {
        Some(database) => database,
        None => OpenDatabase {
            conn: open_connection_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?,
            path: path.to_owned(),
            file,
        },
    };
    Ok(RequestConnection(Some(database)))
}

/// Device and inode.
#[cfg(unix)]
fn file_id(metadata: &std::fs::Metadata) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    Some((metadata.dev(), metadata.ino()))
}

/// Windows does not replace a file that is open.
#[cfg(not(unix))]
fn file_id(_metadata: &std::fs::Metadata) -> Option<(u64, u64)> {
    None
}

/// Opens an existing SQLite database without write capability or mutation-oriented pragmas.
pub(super) fn open_existing_read_only_connection(path: &Path) -> FriggResult<Connection> {
    existing_db_file(path)?;
    let conn =
        Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(|err| {
            FriggError::Internal(format!(
                "failed to open sqlite db read-only '{}': {err}",
                path.display()
            ))
        })?;
    let busy_timeout_ms = sqlite_busy_timeout_ms()?;
    conn.busy_timeout(Duration::from_millis(busy_timeout_ms))
        .map_err(|err| {
            FriggError::Internal(format!("failed to configure sqlite busy timeout: {err}"))
        })?;
    Ok(conn)
}

fn existing_db_file(path: &Path) -> FriggResult<std::fs::Metadata> {
    match path.metadata() {
        Ok(metadata) if metadata.is_file() => Ok(metadata),
        Ok(_) => Err(FriggError::InvalidInput(format!(
            "storage db path '{}' exists but is not a file; move or delete it, then run `frigg init` or `frigg index`",
            path.display()
        ))),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            Err(FriggError::NotFound(format!(
                "storage db file is missing at '{}'; run `frigg init` or `frigg index` to create it",
                path.display()
            )))
        }
        Err(err) => Err(FriggError::Io(err)),
    }
}

fn open_connection_with_flags(path: &Path, flags: OpenFlags) -> FriggResult<Connection> {
    #[cfg(test)]
    record_semantic_open_connection();
    let mut conn = Connection::open_with_flags(path, flags).map_err(|err| {
        FriggError::Internal(format!(
            "failed to open sqlite db '{}': {err}",
            path.display()
        ))
    })?;
    // A transaction that has read something and then wants to write does not wait for another writer:
    // SQLite fails at once, whatever the busy timeout is. So transactions take the write lock first.
    conn.set_transaction_behavior(TransactionBehavior::Immediate);
    let busy_timeout_ms = sqlite_busy_timeout_ms()?;
    conn.busy_timeout(Duration::from_millis(busy_timeout_ms))
        .map_err(|err| {
            FriggError::Internal(format!("failed to configure sqlite busy timeout: {err}"))
        })?;
    conn.execute_batch(
        r#"
        PRAGMA foreign_keys = ON;
        PRAGMA synchronous = NORMAL;
        "#,
    )
    .map_err(|err| {
        FriggError::Internal(format!(
            "failed to configure sqlite connection pragmas: {err}"
        ))
    })?;
    Ok(conn)
}

fn sqlite_busy_timeout_ms() -> FriggResult<u64> {
    match std::env::var(SQLITE_BUSY_TIMEOUT_ENV) {
        Ok(raw) => sqlite_busy_timeout_ms_from_raw(Some(&raw)),
        Err(std::env::VarError::NotPresent) => sqlite_busy_timeout_ms_from_raw(None),
        Err(std::env::VarError::NotUnicode(_)) => Err(FriggError::InvalidInput(format!(
            "{SQLITE_BUSY_TIMEOUT_ENV} must be a positive integer number of milliseconds"
        ))),
    }
}

/// Parses a SQLite busy-timeout override, defaulting to [`DEFAULT_SQLITE_BUSY_TIMEOUT_MS`].
pub(crate) fn sqlite_busy_timeout_ms_from_raw(raw: Option<&str>) -> FriggResult<u64> {
    let Some(raw) = raw else {
        return Ok(DEFAULT_SQLITE_BUSY_TIMEOUT_MS);
    };
    let trimmed = raw.trim();
    let timeout_ms = trimmed.parse::<u64>().map_err(|err| {
        FriggError::InvalidInput(format!(
            "{SQLITE_BUSY_TIMEOUT_ENV} must be a positive integer number of milliseconds, received '{trimmed}': {err}"
        ))
    })?;
    if timeout_ms == 0 {
        return Err(FriggError::InvalidInput(format!(
            "{SQLITE_BUSY_TIMEOUT_ENV} must be greater than 0 milliseconds"
        )));
    }
    Ok(timeout_ms)
}

pub(super) fn load_latest_manifest_snapshot_id_for_repository(
    conn: &Connection,
    repository_id: &str,
) -> FriggResult<Option<String>> {
    load_latest_snapshot_id_for_repository_and_kind(conn, repository_id, SNAPSHOT_KIND_MANIFEST)
}

pub(super) fn load_latest_snapshot_id_for_repository_and_kind(
    conn: &Connection,
    repository_id: &str,
    kind: &str,
) -> FriggResult<Option<String>> {
    conn.query_row(
        r#"
        SELECT snapshot_id
        FROM snapshot
        WHERE repository_id = ?1 AND kind = ?2
        ORDER BY created_at DESC, rowid DESC
        LIMIT 1
        "#,
        (repository_id, kind),
        |row| row.get(0),
    )
    .optional()
    .map_err(|err| {
        FriggError::Internal(format!(
            "failed to query latest snapshot id for repository '{repository_id}' and kind '{kind}': {err}"
        ))
    })
}

pub(super) fn usize_to_i64(value: usize, field_name: &str) -> FriggResult<i64> {
    i64::try_from(value).map_err(|_| {
        FriggError::Internal(format!(
            "failed to persist field '{field_name}': value {value} exceeds sqlite INTEGER range"
        ))
    })
}

pub(super) fn i64_to_u64(value: i64, field_name: &str) -> rusqlite::Result<u64> {
    u64::try_from(value).map_err(|_| {
        rusqlite::Error::FromSqlConversionFailure(
            0,
            rusqlite::types::Type::Integer,
            Box::new(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("manifest field '{field_name}' contains negative sqlite INTEGER: {value}"),
            )),
        )
    })
}

pub(super) fn read_schema_version(conn: &Connection) -> FriggResult<i64> {
    conn.query_row(
        "SELECT version FROM schema_version WHERE id = 1",
        [],
        |row| row.get(0),
    )
    .optional()
    .map_err(|err| FriggError::Internal(format!("failed to query schema version: {err}")))?
    .map_or(Ok(0), Ok)
}

pub(super) fn set_schema_version(tx: &Transaction<'_>, version: i64) -> FriggResult<()> {
    tx.execute(
        r#"
        INSERT INTO schema_version (id, version, updated_at)
        VALUES (1, ?1, CURRENT_TIMESTAMP)
        ON CONFLICT(id) DO UPDATE SET
            version = excluded.version,
            updated_at = excluded.updated_at
        "#,
        [version],
    )
    .map_err(|err| FriggError::Internal(format!("failed to update schema version: {err}")))?;

    Ok(())
}

pub(super) fn table_exists(conn: &Connection, table_name: &str) -> FriggResult<bool> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
        [table_name],
        |row| row.get::<_, i64>(0),
    )
    .map(|exists| exists != 0)
    .map_err(|err| {
        FriggError::Internal(format!(
            "failed to query sqlite table existence for '{table_name}': {err}"
        ))
    })
}

pub(super) fn database_has_user_tables(conn: &Connection) -> FriggResult<bool> {
    conn.query_row(
        r#"
        SELECT EXISTS(
          SELECT 1
          FROM sqlite_master
          WHERE type = 'table'
            AND name NOT LIKE 'sqlite_%'
        )
        "#,
        [],
        |row| row.get::<_, i64>(0),
    )
    .map(|exists| exists != 0)
    .map_err(|err| FriggError::Internal(format!("failed to inspect sqlite schema: {err}")))
}

pub(super) fn run_repository_roundtrip_probe(conn: &mut Connection) -> FriggResult<()> {
    let tx = conn.transaction().map_err(|err| {
        FriggError::Internal(format!(
            "storage verification failed: unable to open probe transaction: {err}"
        ))
    })?;
    let probe_repository_id = format!("verify-probe-{}", uuid::Uuid::now_v7());

    tx.execute(
        r#"
        INSERT INTO repository (repository_id, root_path, display_name, created_at)
        VALUES (?1, '/verify/probe', 'verify-probe', CURRENT_TIMESTAMP)
        "#,
        [&probe_repository_id],
    )
    .map_err(|err| {
        FriggError::Internal(format!(
            "storage verification failed: repository write probe failed: {err}"
        ))
    })?;

    let exists: i64 = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM repository WHERE repository_id = ?1)",
            [&probe_repository_id],
            |row| row.get(0),
        )
        .map_err(|err| {
            FriggError::Internal(format!(
                "storage verification failed: repository read probe failed: {err}"
            ))
        })?;

    if exists != 1 {
        return Err(FriggError::Internal(
            "storage verification failed: repository probe row not readable after insert"
                .to_owned(),
        ));
    }

    tx.rollback().map_err(|err| {
        FriggError::Internal(format!(
            "storage verification failed: probe rollback failed: {err}"
        ))
    })?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::FriggError;
    use rusqlite::Connection;
    use std::env;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_db_path(test_name: &str) -> PathBuf {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        env::temp_dir().join(format!("frigg-db-runtime-{test_name}-{nonce}.sqlite3"))
    }

    #[test]
    fn number_conversion_helpers_cover_bounds_and_negatives() {
        assert_eq!(
            usize_to_i64(12, "test").expect("usize_to_i64 should support small values"),
            12
        );

        let positive = i64_to_u64(17, "size_bytes").expect("positive conversion should work");
        assert_eq!(positive, 17);
        assert!(i64_to_u64(-5, "size_bytes").is_err());
    }

    #[test]
    fn read_schema_version_errors_when_table_is_missing() -> FriggResult<()> {
        let db_path = temp_db_path("schema-version-missing");
        let conn = Connection::open(&db_path).map_err(|err| {
            FriggError::Internal(format!(
                "failed to open db for schema version missing test: {err}"
            ))
        })?;

        let err =
            read_schema_version(&conn).expect_err("schema version query should fail without table");
        assert!(
            matches!(err, FriggError::Internal(_)),
            "expected internal error when schema_version table is missing, got: {err}"
        );
        let FriggError::Internal(message) = err else {
            unreachable!("asserted above");
        };
        assert!(
            message.contains("no such table: schema_version"),
            "unexpected schema version error: {message}"
        );

        let _ = std::fs::remove_file(&db_path);
        Ok(())
    }

    #[test]
    fn read_schema_version_returns_last_version_when_seeded() -> FriggResult<()> {
        let db_path = temp_db_path("schema-version-seeded");
        let conn = Connection::open(&db_path).map_err(|err| {
            FriggError::Internal(format!(
                "failed to open db for schema version seeded test: {err}"
            ))
        })?;
        conn.execute_batch(
            "CREATE TABLE schema_version (id INTEGER PRIMARY KEY CHECK (id = 1), version INTEGER NOT NULL, updated_at TEXT NOT NULL);",
        )
        .map_err(|err| {
            FriggError::Internal(format!("failed to create schema_version table for test: {err}"))
        })?;
        conn.execute(
            "INSERT INTO schema_version (id, version, updated_at) VALUES (1, 3, CURRENT_TIMESTAMP)",
            [],
        )
        .map_err(|err| FriggError::Internal(format!("failed to seed schema version: {err}")))?;

        assert_eq!(read_schema_version(&conn)?, 3);

        let _ = std::fs::remove_file(&db_path);
        Ok(())
    }

    #[test]
    fn table_exists_reflects_current_schema_tables() -> FriggResult<()> {
        let db_path = temp_db_path("table-exists");
        let conn = Connection::open(&db_path).map_err(|err| {
            FriggError::Internal(format!("failed to open db for table_exists test: {err}"))
        })?;

        assert!(!table_exists(&conn, "repository").expect("table_exists should return false"));
        conn.execute("CREATE TABLE repository (repository_id TEXT)", [])
            .map_err(|err| FriggError::Internal(format!("failed to create test table: {err}")))?;
        assert!(table_exists(&conn, "repository").expect("table_exists should return true"));

        let _ = std::fs::remove_file(&db_path);
        Ok(())
    }
}
