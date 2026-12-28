use rusqlite::{params, Connection, TransactionBehavior};

use crate::domain::now_rfc3339;
use crate::error::CoreError;

const MIGRATIONS: &[(u32, &str)] = &[
    (1, include_str!("../../migrations/0001_init.sql")),
    (2, include_str!("../../migrations/0002_v2_factory.sql")),
];
const MAX_SUPPORTED_VERSION: u32 = 2;

pub fn run_migrations(conn: &mut Connection) -> Result<(), CoreError> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS kv_meta (
             key        TEXT PRIMARY KEY,
             value      TEXT NOT NULL,
             updated_at TEXT NOT NULL
         ) STRICT;",
    )?;

    let current: u32 = conn
        .query_row(
            "SELECT value FROM kv_meta WHERE key = 'schema_version'",
            [],
            |row| row.get::<_, String>(0),
        )
        .ok()
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(0);

    if current > MAX_SUPPORTED_VERSION {
        return Err(CoreError::SchemaVersionTooNew {
            found: current,
            supported: MAX_SUPPORTED_VERSION,
        });
    }

    for &(version, sql) in MIGRATIONS {
        if version > current {
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            tx.execute_batch(sql)?;
            tx.execute(
                "INSERT INTO kv_meta (key, value, updated_at)
                 VALUES ('schema_version', ?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
                params![version.to_string(), now_rfc3339()],
            )?;
            tx.commit()?;
        }
    }

    Ok(())
}
