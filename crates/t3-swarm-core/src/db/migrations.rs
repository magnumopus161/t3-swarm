use rusqlite::{params, Connection, TransactionBehavior};

use crate::domain::now_rfc3339;
use crate::error::CoreError;

const MIGRATIONS: &[(u32, &str)] = &[
    (1, include_str!("../../migrations/0001_init.sql")),
    (2, include_str!("../../migrations/0002_v2_factory.sql")),
    (3, include_str!("../../migrations/0003_reliability.sql")),
];
const MAX_SUPPORTED_VERSION: u32 = 3;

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

#[cfg(test)]
mod tests {
    use super::*;

    fn schema_version(conn: &Connection) -> String {
        conn.query_row(
            "SELECT value FROM kv_meta WHERE key = 'schema_version'",
            [],
            |row| row.get(0),
        )
        .unwrap()
    }

    fn table_exists(conn: &Connection, table: &str) -> bool {
        let count: i64 = conn
            .query_row(
                "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
                params![table],
                |row| row.get(0),
            )
            .unwrap();
        count == 1
    }

    #[test]
    fn fresh_migration_reaches_v3_and_is_idempotent() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();

        run_migrations(&mut conn).unwrap();
        assert_eq!(schema_version(&conn), "3");
        assert!(table_exists(&conn, "agent_calibration"));
        assert!(table_exists(&conn, "blind_votes"));
        assert!(table_exists(&conn, "reliability_evals"));

        // Re-running migrations must be a no-op.
        run_migrations(&mut conn).unwrap();
        assert_eq!(schema_version(&conn), "3");
    }

    #[test]
    fn upgrades_from_v2_to_v3_with_foreign_keys_enabled() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS kv_meta (
                 key        TEXT PRIMARY KEY,
                 value      TEXT NOT NULL,
                 updated_at TEXT NOT NULL
             ) STRICT;",
        )
        .unwrap();
        conn.execute_batch(MIGRATIONS[0].1).unwrap();
        conn.execute_batch(MIGRATIONS[1].1).unwrap();
        conn.execute(
            "INSERT INTO kv_meta (key, value, updated_at) VALUES ('schema_version', '2', '2026-01-01T00:00:00Z')
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
            [],
        )
        .unwrap();

        run_migrations(&mut conn).unwrap();
        assert_eq!(schema_version(&conn), "3");
        assert!(table_exists(&conn, "agent_calibration"));
        assert!(table_exists(&conn, "blind_votes"));
        assert!(table_exists(&conn, "reliability_evals"));
    }

    #[test]
    fn rejects_newer_schema_version() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS kv_meta (
                 key        TEXT PRIMARY KEY,
                 value      TEXT NOT NULL,
                 updated_at TEXT NOT NULL
             ) STRICT;",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO kv_meta (key, value, updated_at) VALUES ('schema_version', '4', '2026-01-01T00:00:00Z')",
            [],
        )
        .unwrap();

        let err = run_migrations(&mut conn).unwrap_err();
        assert!(matches!(
            err,
            CoreError::SchemaVersionTooNew {
                found: 4,
                supported: 3
            }
        ));
    }

    #[test]
    fn v3_tables_enforce_check_constraints() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        run_migrations(&mut conn).unwrap();

        conn.execute(
            "INSERT INTO swarms (swarm_id, title, created_at, updated_at)
             VALUES ('swm_000000000001', 'Reliability Test', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
            [],
        )
        .unwrap();

        // Valid agent_calibration row.
        conn.execute(
            "INSERT INTO agent_calibration (agent_key, domain, model_family, alpha_sens, beta_sens, alpha_spec, beta_spec, sample_count, updated_at)
             VALUES ('verifier', 'rust', 'anthropic', 8.0, 2.0, 7.0, 3.0, 16, '2026-01-01T00:00:00Z')",
            [],
        )
        .unwrap();
        // Reject non-positive Beta parameter.
        assert!(conn
            .execute(
                "INSERT INTO agent_calibration (agent_key, domain, model_family, alpha_sens, beta_sens, alpha_spec, beta_spec, sample_count, updated_at)
                 VALUES ('bad', 'rust', 'anthropic', 0.0, 1.0, 2.0, 1.0, 0, '2026-01-01T00:00:00Z')",
                [],
            )
            .is_err());

        let valid_hash = "0".repeat(64);
        // Valid unrevealed blind_votes row.
        conn.execute(
            "INSERT INTO blind_votes (vote_id, swarm_id, target_id, round, voter_id, model_family, commitment_hash, created_at)
             VALUES ('vot_1', 'swm_000000000001', 'tsk_1', 1, 'judge_a', 'openai', ?1, '2026-01-01T00:00:00Z')",
            params![valid_hash],
        )
        .unwrap();
        // Reject partial reveal (violates atomic reveal invariant).
        assert!(conn
            .execute(
                "INSERT INTO blind_votes (vote_id, swarm_id, target_id, round, voter_id, model_family, commitment_hash, revealed_vote, created_at)
                 VALUES ('vot_2', 'swm_000000000001', 'tsk_1', 1, 'judge_b', 'openai', ?1, 1, '2026-01-01T00:00:00Z')",
                params![valid_hash],
            )
            .is_err());
        // Reject uppercase / malformed commitment hash.
        assert!(conn
            .execute(
                "INSERT INTO blind_votes (vote_id, swarm_id, target_id, round, voter_id, model_family, commitment_hash, created_at)
                 VALUES ('vot_3', 'swm_000000000001', 'tsk_1', 1, 'judge_c', 'openai', ?1, '2026-01-01T00:00:00Z')",
                params!["A".repeat(64)],
            )
            .is_err());

        // Valid reliability_evals row.
        conn.execute(
            "INSERT INTO reliability_evals (eval_id, swarm_id, target_id, method, posterior_prob, n_eff, sprt_llr, sprt_decision, conformal_abstain, absorption_prob, metadata_json, created_at)
             VALUES ('evl_1', 'swm_000000000001', 'tsk_1', 'composite', 0.92, 2.18, 2.95, 'accept', 0, 0.87, '{\"ok\":true}', '2026-01-01T00:00:00Z')",
            [],
        )
        .unwrap();
        // Reject invalid method enum.
        assert!(conn
            .execute(
                "INSERT INTO reliability_evals (eval_id, swarm_id, target_id, method, created_at)
                 VALUES ('evl_2', 'swm_000000000001', 'tsk_1', 'unknown', '2026-01-01T00:00:00Z')",
                [],
            )
            .is_err());
        // Reject out-of-range posterior_prob.
        assert!(conn
            .execute(
                "INSERT INTO reliability_evals (eval_id, swarm_id, target_id, method, posterior_prob, created_at)
                 VALUES ('evl_3', 'swm_000000000001', 'tsk_1', 'dawid_skene', 1.2, '2026-01-01T00:00:00Z')",
                [],
            )
            .is_err());
        // Reject invalid JSON metadata.
        assert!(conn
            .execute(
                "INSERT INTO reliability_evals (eval_id, swarm_id, target_id, method, metadata_json, created_at)
                 VALUES ('evl_4', 'swm_000000000001', 'tsk_1', 'sprt', '{not json', '2026-01-01T00:00:00Z')",
                [],
            )
            .is_err());
    }
}
