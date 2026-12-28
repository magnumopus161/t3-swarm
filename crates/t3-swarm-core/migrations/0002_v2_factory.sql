-- t3-swarm schema v2 (0002_v2_factory.sql)
-- Purely additive migration: preserves all v1 tables and CHECK constraints.
-- Do NOT toggle PRAGMA foreign_keys or rebuild board_posts / events.

-- 1. Swarm-level Software Factory & recursive spawning guardrails
ALTER TABLE swarms ADD COLUMN max_spawn_depth INTEGER NOT NULL DEFAULT 2 CHECK (max_spawn_depth >= 0 AND max_spawn_depth <= 6);
ALTER TABLE swarms ADD COLUMN max_active_members INTEGER NOT NULL DEFAULT 8 CHECK (max_active_members >= 1 AND max_active_members <= 64);
ALTER TABLE swarms ADD COLUMN cost_budget_usd REAL;
ALTER TABLE swarms ADD COLUMN token_budget INTEGER;
ALTER TABLE swarms ADD COLUMN quota_policy_json TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(quota_policy_json));
ALTER TABLE swarms ADD COLUMN pipeline_template TEXT;

-- 2. Member hierarchy, domain specialist profile & fork lineage
ALTER TABLE members ADD COLUMN parent_member_id TEXT;
ALTER TABLE members ADD COLUMN spawn_depth INTEGER NOT NULL DEFAULT 0 CHECK (spawn_depth >= 0);
ALTER TABLE members ADD COLUMN can_spawn_helpers INTEGER NOT NULL DEFAULT 0 CHECK (can_spawn_helpers IN (0, 1));
ALTER TABLE members ADD COLUMN profile_id TEXT;
ALTER TABLE members ADD COLUMN forked_from_member_id TEXT;

-- 3. Task Software Factory pipeline & merge queue metadata
ALTER TABLE tasks ADD COLUMN stage TEXT;
ALTER TABLE tasks ADD COLUMN merge_status TEXT NOT NULL DEFAULT 'none' CHECK (merge_status IN ('none', 'queued', 'rebasing', 'testing', 'merged', 'conflict', 'failed'));
ALTER TABLE tasks ADD COLUMN branch_name TEXT;
ALTER TABLE tasks ADD COLUMN head_sha TEXT;
ALTER TABLE tasks ADD COLUMN pr_url TEXT;

-- 4. Visual Screenshot Timeline & evidence artifacts
CREATE TABLE IF NOT EXISTS artifacts (
    artifact_id   TEXT PRIMARY KEY,
    swarm_id      TEXT NOT NULL,
    task_id       TEXT,
    member_id     TEXT,
    kind          TEXT NOT NULL CHECK (kind IN ('screenshot', 'diff', 'spec', 'test_report', 'proof_report', 'benchmark', 'pr', 'log', 'other')),
    title         TEXT NOT NULL CHECK (length(trim(title)) > 0),
    path_or_url   TEXT NOT NULL CHECK (length(trim(path_or_url)) > 0),
    mime_type     TEXT,
    caption       TEXT,
    metadata_json TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(metadata_json)),
    event_seq     INTEGER,
    created_at    TEXT NOT NULL,
    FOREIGN KEY (swarm_id) REFERENCES swarms (swarm_id) ON DELETE CASCADE
) STRICT;

CREATE INDEX IF NOT EXISTS idx_artifacts_swarm_kind_created
    ON artifacts (swarm_id, kind, created_at);

-- 5. Per-agent Token / Cache Hit / Cost Telemetry Ledger
CREATE TABLE IF NOT EXISTS usage_ledger (
    usage_id           INTEGER PRIMARY KEY AUTOINCREMENT,
    swarm_id           TEXT NOT NULL,
    member_id          TEXT,
    task_id            TEXT,
    provider           TEXT,
    model              TEXT,
    source             TEXT NOT NULL DEFAULT 'manual',
    turn_ref           TEXT,
    input_tokens       INTEGER NOT NULL DEFAULT 0 CHECK (input_tokens >= 0),
    cache_read_tokens  INTEGER NOT NULL DEFAULT 0 CHECK (cache_read_tokens >= 0),
    cache_write_tokens INTEGER NOT NULL DEFAULT 0 CHECK (cache_write_tokens >= 0),
    output_tokens      INTEGER NOT NULL DEFAULT 0 CHECK (output_tokens >= 0),
    reasoning_tokens   INTEGER NOT NULL DEFAULT 0 CHECK (reasoning_tokens >= 0),
    cost_usd           REAL NOT NULL DEFAULT 0.0,
    created_at         TEXT NOT NULL,
    FOREIGN KEY (swarm_id) REFERENCES swarms (swarm_id) ON DELETE CASCADE
);

CREATE UNIQUE INDEX IF NOT EXISTS idx_usage_ledger_turn_ref
    ON usage_ledger (swarm_id, member_id, turn_ref)
    WHERE turn_ref IS NOT NULL;

CREATE INDEX IF NOT EXISTS idx_usage_ledger_swarm_member
    ON usage_ledger (swarm_id, member_id);

-- 6. Adversarial Debate / Critique Protocol (mandatory evidence_ref)
CREATE TABLE IF NOT EXISTS critiques (
    critique_id        TEXT PRIMARY KEY,
    swarm_id           TEXT NOT NULL,
    task_id            TEXT,
    post_seq           INTEGER,
    author_member_id   TEXT,
    target_member_id   TEXT,
    stance             TEXT NOT NULL CHECK (stance IN ('critique', 'rebuttal', 'ruling')),
    severity           TEXT NOT NULL CHECK (severity IN ('blocker', 'major', 'minor', 'info')),
    evidence_ref       TEXT NOT NULL CHECK (length(trim(evidence_ref)) > 0),
    claim              TEXT NOT NULL CHECK (length(trim(claim)) > 0),
    repro_or_fix       TEXT,
    round              INTEGER NOT NULL DEFAULT 1 CHECK (round >= 1),
    status             TEXT NOT NULL DEFAULT 'open' CHECK (status IN ('open', 'accepted', 'rebutted', 'overruled', 'resolved')),
    parent_critique_id TEXT,
    created_at         TEXT NOT NULL,
    resolved_at        TEXT,
    FOREIGN KEY (swarm_id) REFERENCES swarms (swarm_id) ON DELETE CASCADE
) STRICT;

CREATE INDEX IF NOT EXISTS idx_critiques_swarm_status_created
    ON critiques (swarm_id, status, created_at);

-- 7. Compact Handoff Checkpoints (for freshContext: true / auto-compact / failover)
CREATE TABLE IF NOT EXISTS checkpoints (
    checkpoint_id      TEXT PRIMARY KEY,
    swarm_id           TEXT NOT NULL,
    member_id          TEXT,
    task_id            TEXT,
    reason             TEXT NOT NULL DEFAULT 'manual',
    summary            TEXT NOT NULL CHECK (length(trim(summary)) > 0),
    touched_files_json TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(touched_files_json)),
    verified_cmds_json TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(verified_cmds_json)),
    next_steps_json    TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(next_steps_json)),
    git_branch         TEXT,
    git_head_sha       TEXT,
    est_context_tokens INTEGER,
    created_at         TEXT NOT NULL,
    FOREIGN KEY (swarm_id) REFERENCES swarms (swarm_id) ON DELETE CASCADE
) STRICT;

CREATE INDEX IF NOT EXISTS idx_checkpoints_swarm_member_created
    ON checkpoints (swarm_id, member_id, created_at DESC);

-- 8. Persistent Long-Term Memory (Semantic / Episodic / Lesson / Decision) + FTS5
CREATE TABLE IF NOT EXISTS memories (
    memory_id          TEXT PRIMARY KEY,
    repo_scope         TEXT NOT NULL DEFAULT '_global_',
    tier               TEXT NOT NULL CHECK (tier IN ('semantic', 'episodic', 'lesson', 'decision')),
    title              TEXT NOT NULL CHECK (length(trim(title)) > 0),
    content            TEXT NOT NULL CHECK (length(trim(content)) > 0),
    tags_json          TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(tags_json)),
    touched_paths_json TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(touched_paths_json)),
    verified_commit    TEXT,
    confidence         REAL NOT NULL DEFAULT 0.8,
    hit_count          INTEGER NOT NULL DEFAULT 0 CHECK (hit_count >= 0),
    stale              INTEGER NOT NULL DEFAULT 0 CHECK (stale IN (0, 1)),
    source_swarm_id    TEXT,
    created_at         TEXT NOT NULL,
    updated_at         TEXT NOT NULL
) STRICT;

CREATE INDEX IF NOT EXISTS idx_memories_repo_tier
    ON memories (repo_scope, tier, stale);

CREATE VIRTUAL TABLE IF NOT EXISTS memories_fts USING fts5(
    memory_id UNINDEXED,
    repo_scope UNINDEXED,
    title,
    content,
    tags
);

-- 9. Working Blackboard KV (O(1) shared contracts/schemas per swarm)
CREATE TABLE IF NOT EXISTS swarm_kv (
    swarm_id             TEXT NOT NULL,
    key                  TEXT NOT NULL CHECK (length(trim(key)) > 0),
    value_json           TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(value_json)),
    updated_by_member_id TEXT,
    updated_at           TEXT NOT NULL,
    PRIMARY KEY (swarm_id, key),
    FOREIGN KEY (swarm_id) REFERENCES swarms (swarm_id) ON DELETE CASCADE
) STRICT;

-- 10. Domain Specialist Profiles & Auto-Harvested Skills Catalog
CREATE TABLE IF NOT EXISTS skills_catalog (
    skill_id               TEXT PRIMARY KEY,
    domain                 TEXT NOT NULL,
    title                  TEXT NOT NULL CHECK (length(trim(title)) > 0),
    source_type            TEXT NOT NULL CHECK (source_type IN ('builtin_profile', 'local_skill', 'harvested', 'llms_txt', 'post_mortem')),
    source_uri             TEXT,
    content_md             TEXT NOT NULL,
    tags_json              TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(tags_json)),
    recommended_role       TEXT,
    recommended_model_tier TEXT,
    installed_path         TEXT,
    created_at             TEXT NOT NULL,
    updated_at             TEXT NOT NULL
) STRICT;

CREATE INDEX IF NOT EXISTS idx_skills_domain
    ON skills_catalog (domain, source_type);

-- 11. Provider Quota Health & Auto-Failover / Auto-Resume Tracker
CREATE TABLE IF NOT EXISTS provider_quotas (
    provider                 TEXT NOT NULL,
    model                    TEXT NOT NULL,
    status                   TEXT NOT NULL CHECK (status IN ('available', 'exhausted', 'degraded')),
    reason                   TEXT,
    reset_at                 TEXT,
    scheduled_resume_task_id TEXT,
    updated_at               TEXT NOT NULL,
    PRIMARY KEY (provider, model)
) STRICT;

-- 12. Software Factory Stage-Gate Pipeline
CREATE TABLE IF NOT EXISTS stage_gates (
    gate_id                 TEXT PRIMARY KEY,
    swarm_id                TEXT NOT NULL,
    stage                   TEXT NOT NULL,
    name                    TEXT NOT NULL CHECK (length(trim(name)) > 0),
    status                  TEXT NOT NULL DEFAULT 'pending' CHECK (status IN ('pending', 'running', 'passed', 'failed', 'waived')),
    requires_human_approval INTEGER NOT NULL DEFAULT 0 CHECK (requires_human_approval IN (0, 1)),
    approved_by_human       INTEGER NOT NULL DEFAULT 0 CHECK (approved_by_human IN (0, 1)),
    required_cmd            TEXT,
    evidence_artifact_id    TEXT,
    checked_by_member_id    TEXT,
    notes                   TEXT,
    updated_at              TEXT NOT NULL,
    FOREIGN KEY (swarm_id) REFERENCES swarms (swarm_id) ON DELETE CASCADE
) STRICT;

CREATE INDEX IF NOT EXISTS idx_stage_gates_swarm_stage
    ON stage_gates (swarm_id, stage);
