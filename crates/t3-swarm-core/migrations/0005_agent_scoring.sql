-- t3-swarm schema v5 (0005_agent_scoring.sql)
-- Purely additive tables for anti-gaming Agent Scoring & Rating (TrueSkill/Elo with uncertainty,
-- Brier/Log calibration summaries, and immutable evidence-backed score events).
-- Preserves all v1-v4 tables and CHECK constraints.

-- 1. Per-(agent_key, domain, model_family) uncertainty-aware rating & metrics (canonical lowercase keys)
CREATE TABLE IF NOT EXISTS agent_ratings (
    agent_key         TEXT NOT NULL CHECK (length(trim(agent_key)) > 0 AND agent_key = lower(trim(agent_key))),
    domain            TEXT NOT NULL DEFAULT '_general_' CHECK (length(trim(domain)) > 0 AND domain = lower(trim(domain))),
    model_family      TEXT NOT NULL CHECK (length(trim(model_family)) > 0 AND model_family = lower(trim(model_family))),
    mu                REAL NOT NULL DEFAULT 1500.0 CHECK (mu >= 100.0 AND mu <= 3000.0),
    sigma             REAL NOT NULL DEFAULT 250.0 CHECK (sigma >= 50.0 AND sigma <= 500.0),
    brier_sum         REAL NOT NULL DEFAULT 0.0 CHECK (brier_sum >= 0.0),
    log_score_sum     REAL NOT NULL DEFAULT 0.0,
    calibration_count INTEGER NOT NULL DEFAULT 0 CHECK (calibration_count >= 0),
    tasks_passed      INTEGER NOT NULL DEFAULT 0 CHECK (tasks_passed >= 0),
    tasks_first_pass  INTEGER NOT NULL DEFAULT 0 CHECK (tasks_first_pass >= 0),
    tasks_failed      INTEGER NOT NULL DEFAULT 0 CHECK (tasks_failed >= 0),
    defects_caught    INTEGER NOT NULL DEFAULT 0 CHECK (defects_caught >= 0),
    false_positives   INTEGER NOT NULL DEFAULT 0 CHECK (false_positives >= 0),
    total_tokens      INTEGER NOT NULL DEFAULT 0 CHECK (total_tokens >= 0),
    total_cost_usd    REAL NOT NULL DEFAULT 0.0 CHECK (total_cost_usd >= 0.0 AND total_cost_usd < 1e308),
    sample_count      INTEGER NOT NULL DEFAULT 0 CHECK (sample_count >= 0),
    updated_at        TEXT NOT NULL,
    CHECK (tasks_first_pass <= tasks_passed),
    CHECK (calibration_count <= sample_count),
    PRIMARY KEY (agent_key, domain, model_family)
) STRICT;

CREATE INDEX IF NOT EXISTS idx_agent_ratings_domain_mu
    ON agent_ratings (domain, mu DESC, sigma ASC);

-- 2. Immutable evidence-backed audit log of scoring events (swarm-scoped idempotency)
CREATE TABLE IF NOT EXISTS agent_score_events (
    event_id     TEXT PRIMARY KEY CHECK (length(trim(event_id)) > 0),
    swarm_id     TEXT,
    task_id      TEXT,
    event_ref    TEXT NOT NULL CHECK (length(trim(event_ref)) > 0),
    agent_key    TEXT NOT NULL CHECK (length(trim(agent_key)) > 0 AND agent_key = lower(trim(agent_key))),
    scorer_key   TEXT NOT NULL CHECK (length(trim(scorer_key)) > 0 AND scorer_key = lower(trim(scorer_key))),
    domain       TEXT NOT NULL DEFAULT '_general_' CHECK (length(trim(domain)) > 0 AND domain = lower(trim(domain))),
    model_family TEXT NOT NULL CHECK (length(trim(model_family)) > 0 AND model_family = lower(trim(model_family))),
    kind         TEXT NOT NULL
                 CHECK (
                     kind IN (
                         'task_pass',
                         'task_first_pass',
                         'task_rework',
                         'defect_caught',
                         'false_positive',
                         'prediction_outcome'
                     )
                 ),
    outcome      INTEGER NOT NULL CHECK (outcome IN (0, 1)),
    confidence   REAL CHECK (confidence IS NULL OR (confidence >= 0.0 AND confidence <= 1.0)),
    severity     TEXT CHECK (severity IS NULL OR severity IN ('blocker', 'major', 'minor', 'info')),
    evidence_ref TEXT NOT NULL CHECK (length(trim(evidence_ref)) > 0),
    tokens_used  INTEGER NOT NULL DEFAULT 0 CHECK (tokens_used >= 0),
    cost_usd     REAL NOT NULL DEFAULT 0.0 CHECK (cost_usd >= 0.0 AND cost_usd < 1e308),
    mu_delta     REAL NOT NULL,
    sigma_after  REAL NOT NULL CHECK (sigma_after >= 50.0 AND sigma_after <= 500.0),
    brier_score  REAL CHECK (brier_score IS NULL OR (brier_score >= 0.0 AND brier_score <= 1.0)),
    log_score    REAL,
    created_at   TEXT NOT NULL,
    CHECK (scorer_key <> agent_key),
    CHECK (kind <> 'prediction_outcome' OR confidence IS NOT NULL),
    CHECK (
        (kind IN ('task_pass', 'task_first_pass', 'defect_caught') AND outcome = 1)
        OR (kind IN ('task_rework', 'false_positive') AND outcome = 0)
        OR (kind = 'prediction_outcome')
    )
) STRICT;

CREATE UNIQUE INDEX IF NOT EXISTS idx_agent_score_events_swarm_ref
    ON agent_score_events (COALESCE(swarm_id, ''), event_ref);

CREATE INDEX IF NOT EXISTS idx_agent_score_events_agent_domain
    ON agent_score_events (agent_key, domain, created_at DESC);

CREATE INDEX IF NOT EXISTS idx_agent_score_events_swarm
    ON agent_score_events (swarm_id, created_at DESC);
