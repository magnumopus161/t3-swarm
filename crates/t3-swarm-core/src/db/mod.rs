pub mod migrations;
pub mod pragmas;
pub mod repo;
pub mod scoring_repo;
pub mod v2_repo;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rusqlite::{Connection, ErrorCode, OpenFlags, Transaction, TransactionBehavior};

use crate::error::CoreError;

#[derive(Clone)]
pub struct SwarmDb {
    path: PathBuf,
    writer: Arc<Mutex<Connection>>,
}

impl SwarmDb {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, CoreError> {
        let path = path.as_ref().to_path_buf();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut conn = Connection::open(&path)?;
        pragmas::apply_writer_pragmas(&conn)?;
        migrations::run_migrations(&mut conn)?;
        Ok(Self {
            path,
            writer: Arc::new(Mutex::new(conn)),
        })
    }

    pub fn open_in_memory() -> Result<Self, CoreError> {
        let mut conn = Connection::open_in_memory()?;
        conn.execute_batch(
            "PRAGMA foreign_keys = ON;
             PRAGMA temp_store = MEMORY;",
        )?;
        migrations::run_migrations(&mut conn)?;
        Ok(Self {
            path: PathBuf::from(":memory:"),
            writer: Arc::new(Mutex::new(conn)),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn journal_mode(&self) -> Result<String, CoreError> {
        self.read(|conn| {
            let mode: String = conn.query_row("PRAGMA journal_mode", [], |r| r.get(0))?;
            Ok(mode)
        })
    }

    /// Execute a read-only closure. Uses a fresh SQLite read connection for file-backed DBs
    /// so reads proceed concurrently with writes under WAL mode.
    pub fn read<T, F>(&self, f: F) -> Result<T, CoreError>
    where
        F: FnOnce(&Connection) -> Result<T, CoreError>,
    {
        if self.path.as_os_str() == ":memory:" {
            let guard = self.writer.lock().expect("writer mutex poisoned");
            return f(&guard);
        }
        let conn = Connection::open_with_flags(
            &self.path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        pragmas::apply_reader_pragmas(&conn)?;
        f(&conn)
    }

    /// Execute a write closure inside `BEGIN IMMEDIATE` with bounded `SQLITE_BUSY` retry.
    pub fn write<T, F>(&self, mut f: F) -> Result<T, CoreError>
    where
        F: FnMut(&Transaction<'_>) -> Result<T, CoreError>,
    {
        let mut guard = self.writer.lock().expect("writer mutex poisoned");
        let mut attempt = 0u32;
        loop {
            match guard.transaction_with_behavior(TransactionBehavior::Immediate) {
                Ok(tx) => {
                    let out = f(&tx)?;
                    tx.commit()?;
                    return Ok(out);
                }
                Err(rusqlite::Error::SqliteFailure(err, _))
                    if matches!(err.code, ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked)
                        && attempt < 8 =>
                {
                    attempt += 1;
                    std::thread::sleep(Duration::from_millis(25 * u64::from(attempt)));
                }
                Err(err) => return Err(CoreError::Sqlite(err)),
            }
        }
    }
}
