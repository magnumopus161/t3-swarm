-- t3-swarm schema v3 (0003_reliability.sql)
-- Purely additive migration for the Mathematical Reliability Engine.
-- Preserves all v1 and v2 tables and CHECK constraints.
-- Do NOT toggle PRAGMA foreign_keys or rebuild existing tables.

-- 1. Beta-Binomial Dawid-Skene agent calibration posteriors
CREATE TABLE IF NOT EXISTS agent_calibration (
    agent_key    TEXT NOT NULL CHECK (length(trim(agent_key)) > 0),
    domain       TEXT NOT NULL DEFAULT '_general_' CHECK (length(trim(domain)) > 0),
    model_family TEXT NOT NULL CHECK (length(trim(model_family)) > 0),
    alpha_sens   REAL NOT NULL DEFAULT 2.0 CHECK (alpha_sens > 0.0),
    beta_sens    REAL NOT NULL DEFAULT 1.0 CHECK (beta_sens > 0.0),
    alpha_spec   REAL NOT NULL DEFAULT 2.0 CHECK (alpha_spec > 0.0),
    beta_spec    REAL NOT NULL DEFAULT 1.0 CHECK (beta_spec > 0.0),
    sample_count INTEGER NOT NULL DEFAULT 0 CHECK (sample_count >= 0),
    updated_at   TEXT NOT NULL,
    PRIMARY KEY (agent_key, domain, model_family)
) STRICT;

CREATE INDEX IF NOT EXISTS idx_agent_calibration_domain_family
    ON agent_calibration (domain, model_family);

-- 2. Blind Commit-Reveal voting rounds (SHA-256 commitment before reveal)
CREATE TABLE IF NOT EXISTS blind_votes (
    vote_id             TEXT PRIMARY KEY CHECK (length(trim(vote_id)) > 0),
    swarm_id            TEXT NOT NULL,
    target_id           TEXT NOT NULL CHECK (length(trim(target_id)) > 0),
    round               INTEGER NOT NULL DEFAULT 1 CHECK (round >= 1),
    voter_id            TEXT NOT NULL CHECK (length(trim(voter_id)) > 0),
    model_family        TEXT NOT NULL CHECK (length(trim(model_family)) > 0),
    commitment_hash     TEXT NOT NULL
                        CHECK (
                            length(commitment_hash) = 64
                            AND commitment_hash NOT GLOB '*[^0-9a-f]*'
                        ),
    revealed_vote       INTEGER CHECK (revealed_vote IS NULL OR revealed_vote IN (0, 1)),
    revealed_confidence REAL
                        CHECK (
                            revealed_confidence IS NULL
                            OR (revealed_confidence >= 0.0 AND revealed_confidence <= 1.0)
                        ),
    revealed_nonce      TEXT,
    revealed_at         TEXT,
    created_at          TEXT NOT NULL,
    UNIQUE (swarm_id, target_id, round, voter_id),
    CHECK (
        (
            revealed_vote IS NULL
            AND revealed_confidence IS NULL
            AND revealed_nonce IS NULL
            AND revealed_at IS NULL
        )
        OR (
            revealed_vote IS NOT NULL
            AND revealed_confidence IS NOT NULL
            AND revealed_nonce IS NOT NULL
            AND length(trim(revealed_nonce)) > 0
            AND revealed_at IS NOT NULL
        )
    ),
    FOREIGN KEY (swarm_id) REFERENCES swarms (swarm_id) ON DELETE CASCADE
) STRICT;

CREATE INDEX IF NOT EXISTS idx_blind_votes_swarm_target_round
    ON blind_votes (swarm_id, target_id, round);

CREATE INDEX IF NOT EXISTS idx_blind_votes_swarm_voter
    ON blind_votes (swarm_id, voter_id);

-- 3. Stored reliability evaluation snapshots (Dawid-Skene, SPRT, Conformal, DTMC)
CREATE TABLE IF NOT EXISTS reliability_evals (
    eval_id           TEXT PRIMARY KEY CHECK (length(trim(eval_id)) > 0),
    swarm_id          TEXT NOT NULL,
    target_id         TEXT NOT NULL CHECK (length(trim(target_id)) > 0),
    method            TEXT NOT NULL
                      CHECK (method IN ('dawid_skene', 'sprt', 'conformal', 'absorbing_dtmc', 'composite')),
    posterior_prob    REAL
                      CHECK (
                          posterior_prob IS NULL
                          OR (posterior_prob >= 0.0 AND posterior_prob <= 1.0)
                      ),
    n_eff             REAL CHECK (n_eff IS NULL OR n_eff >= 0.0),
    sprt_llr          REAL,
    sprt_decision     TEXT
                      CHECK (
                          sprt_decision IS NULL
                          OR sprt_decision IN ('accept', 'reject', 'continue')
                      ),
    conformal_abstain INTEGER NOT NULL DEFAULT 0 CHECK (conformal_abstain IN (0, 1)),
    absorption_prob   REAL
                      CHECK (
                          absorption_prob IS NULL
                          OR (absorption_prob >= 0.0 AND absorption_prob <= 1.0)
                      ),
    metadata_json     TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(metadata_json)),
    created_at        TEXT NOT NULL,
    FOREIGN KEY (swarm_id) REFERENCES swarms (swarm_id) ON DELETE CASCADE
) STRICT;

CREATE INDEX IF NOT EXISTS idx_reliability_evals_swarm_target_created
    ON reliability_evals (swarm_id, target_id, created_at DESC);

CREATE INDEX IF NOT EXISTS idx_reliability_evals_swarm_method
    ON reliability_evals (swarm_id, method, created_at DESC);
