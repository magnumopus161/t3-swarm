-- t3-swarm schema v1 (0001_init.sql)
-- Canonical alignment: docs/spec/00-conventions.md + README.md decisions
-- Writer enables PRAGMA foreign_keys = ON before executing this migration.

CREATE TABLE IF NOT EXISTS kv_meta (
    key        TEXT PRIMARY KEY,
    value      TEXT NOT NULL,
    updated_at TEXT NOT NULL
) STRICT;

CREATE TABLE IF NOT EXISTS swarms (
    swarm_id               TEXT PRIMARY KEY
                           CHECK (length(swarm_id) = 16 AND swarm_id GLOB 'swm_[a-z0-9][a-z0-9][a-z0-9][a-z0-9][a-z0-9][a-z0-9][a-z0-9][a-z0-9][a-z0-9][a-z0-9][a-z0-9][a-z0-9]'),
    title                  TEXT NOT NULL CHECK (length(trim(title)) > 0),
    goal                   TEXT NOT NULL DEFAULT '',
    status                 TEXT NOT NULL DEFAULT 'active'
                           CHECK (status IN ('active', 'paused', 'completed', 'closed')),
    repo_root              TEXT,
    base_branch            TEXT,
    max_bounce_budget      INTEGER NOT NULL DEFAULT 6 CHECK (max_bounce_budget >= 1 AND max_bounce_budget <= 100),
    bounce_window_secs     INTEGER NOT NULL DEFAULT 600 CHECK (bounce_window_secs >= 30 AND bounce_window_secs <= 86400),
    monitor_idle_secs      INTEGER NOT NULL DEFAULT 180 CHECK (monitor_idle_secs >= 30 AND monitor_idle_secs <= 86400),
    auto_monitor_enabled   INTEGER NOT NULL DEFAULT 1 CHECK (auto_monitor_enabled IN (0, 1)),
    default_workspace_mode TEXT NOT NULL DEFAULT 'shared'
                           CHECK (default_workspace_mode IN ('shared', 'worktree')),
    next_post_seq          INTEGER NOT NULL DEFAULT 0 CHECK (next_post_seq >= 0),
    next_event_seq         INTEGER NOT NULL DEFAULT 0 CHECK (next_event_seq >= 0),
    next_task_num          INTEGER NOT NULL DEFAULT 0 CHECK (next_task_num >= 0),
    metadata_json          TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(metadata_json)),
    created_at             TEXT NOT NULL,
    updated_at             TEXT NOT NULL,
    closed_at              TEXT,
    CHECK ((status = 'closed') = (closed_at IS NOT NULL))
) STRICT;

CREATE INDEX IF NOT EXISTS idx_swarms_status_updated
    ON swarms (status, updated_at DESC);

CREATE TABLE IF NOT EXISTS members (
    member_id              TEXT PRIMARY KEY
                           CHECK (length(member_id) = 16 AND member_id GLOB 'mem_[a-z0-9][a-z0-9][a-z0-9][a-z0-9][a-z0-9][a-z0-9][a-z0-9][a-z0-9][a-z0-9][a-z0-9][a-z0-9][a-z0-9]'),
    swarm_id               TEXT NOT NULL,
    name                   TEXT NOT NULL
                           CHECK (
                               length(name) BETWEEN 1 AND 24
                               AND name NOT IN ('all', 'system')
                               AND name GLOB '[a-z0-9]*'
                               AND name NOT GLOB '*[^a-z0-9_-]*'
                           ),
    group_name             TEXT
                           CHECK (
                               group_name IS NULL
                               OR (
                                   length(group_name) BETWEEN 1 AND 24
                                   AND group_name NOT IN ('all', 'system', 'coordinator')
                                   AND group_name GLOB '[a-z0-9]*'
                                   AND group_name NOT GLOB '*[^a-z0-9_-]*'
                               )
                           ),
    role                   TEXT NOT NULL
                           CHECK (role IN ('coordinator', 'worker', 'verifier', 'monitor')),
    state                  TEXT NOT NULL DEFAULT 'active'
                           CHECK (state IN ('active', 'waiting', 'paused_quota', 'killed')),
    workspace_mode         TEXT NOT NULL DEFAULT 'shared'
                           CHECK (workspace_mode IN ('shared', 'worktree')),
    worktree_path          TEXT,
    worktree_branch        TEXT,
    has_unlanded_changes   INTEGER NOT NULL DEFAULT 0 CHECK (has_unlanded_changes IN (0, 1)),
    provider               TEXT,
    model                  TEXT,
    model_options_json     TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(model_options_json)),
    t3_thread_id           TEXT,
    t3_task_id             TEXT,
    brief                  TEXT NOT NULL DEFAULT '',
    brief_post_seq         INTEGER,
    last_read_post_seq     INTEGER NOT NULL DEFAULT 0 CHECK (last_read_post_seq >= 0),
    pending_approval_count INTEGER NOT NULL DEFAULT 0 CHECK (pending_approval_count >= 0),
    quota_reason           TEXT,
    metadata_json          TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(metadata_json)),
    last_active_at         TEXT NOT NULL,
    created_at             TEXT NOT NULL,
    updated_at             TEXT NOT NULL,
    killed_at              TEXT,
    UNIQUE (swarm_id, name),
    UNIQUE (swarm_id, member_id),
    CHECK (name != 'coordinator' OR role = 'coordinator'),
    CHECK ((state = 'killed') = (killed_at IS NOT NULL)),
    FOREIGN KEY (swarm_id) REFERENCES swarms (swarm_id) ON DELETE CASCADE
) STRICT;

CREATE INDEX IF NOT EXISTS idx_members_swarm_state
    ON members (swarm_id, state);

CREATE INDEX IF NOT EXISTS idx_members_swarm_group
    ON members (swarm_id, group_name)
    WHERE group_name IS NOT NULL;

CREATE INDEX IF NOT EXISTS idx_members_t3_thread
    ON members (t3_thread_id)
    WHERE t3_thread_id IS NOT NULL;

CREATE TABLE IF NOT EXISTS tasks (
    swarm_id            TEXT NOT NULL,
    task_id             TEXT NOT NULL
                        CHECK (
                            length(task_id) BETWEEN 5 AND 32
                            AND task_id GLOB 'tsk_[a-z0-9]*'
                            AND task_id NOT GLOB 'tsk_*[^a-z0-9_-]*'
                        ),
    parent_task_id      TEXT,
    title               TEXT NOT NULL CHECK (length(trim(title)) > 0),
    description         TEXT NOT NULL DEFAULT '',
    status              TEXT NOT NULL DEFAULT 'pending'
                        CHECK (status IN ('pending', 'in_progress', 'in_review', 'blocked', 'done', 'cancelled')),
    priority            INTEGER NOT NULL DEFAULT 2 CHECK (priority BETWEEN 0 AND 4),
    owner_member_id     TEXT,
    reviewer_member_id  TEXT,
    owned_paths_json    TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(owned_paths_json)),
    verification_cmd    TEXT,
    attempt_count       INTEGER NOT NULL DEFAULT 0 CHECK (attempt_count >= 0),
    max_attempts        INTEGER NOT NULL DEFAULT 3 CHECK (max_attempts >= 1 AND max_attempts <= 20),
    blocked_reason      TEXT,
    auto_blocked_by_dep INTEGER NOT NULL DEFAULT 0 CHECK (auto_blocked_by_dep IN (0, 1)),
    result_summary      TEXT,
    metadata_json       TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(metadata_json)),
    created_at          TEXT NOT NULL,
    updated_at          TEXT NOT NULL,
    started_at          TEXT,
    completed_at        TEXT,
    PRIMARY KEY (swarm_id, task_id),
    CHECK ((status = 'done') = (completed_at IS NOT NULL)),
    FOREIGN KEY (swarm_id) REFERENCES swarms (swarm_id) ON DELETE CASCADE,
    FOREIGN KEY (swarm_id, parent_task_id)
        REFERENCES tasks (swarm_id, task_id)
        ON DELETE RESTRICT
        DEFERRABLE INITIALLY DEFERRED,
    FOREIGN KEY (swarm_id, owner_member_id)
        REFERENCES members (swarm_id, member_id)
        ON DELETE RESTRICT
        DEFERRABLE INITIALLY DEFERRED,
    FOREIGN KEY (swarm_id, reviewer_member_id)
        REFERENCES members (swarm_id, member_id)
        ON DELETE RESTRICT
        DEFERRABLE INITIALLY DEFERRED
) STRICT;

CREATE INDEX IF NOT EXISTS idx_tasks_swarm_status_priority
    ON tasks (swarm_id, status, priority, task_id);

CREATE INDEX IF NOT EXISTS idx_tasks_swarm_assignee
    ON tasks (swarm_id, owner_member_id, status)
    WHERE owner_member_id IS NOT NULL;

CREATE TABLE IF NOT EXISTS task_dependencies (
    swarm_id           TEXT NOT NULL,
    task_id            TEXT NOT NULL,
    depends_on_task_id TEXT NOT NULL,
    created_at         TEXT NOT NULL,
    PRIMARY KEY (swarm_id, task_id, depends_on_task_id),
    CHECK (task_id != depends_on_task_id),
    FOREIGN KEY (swarm_id, task_id)
        REFERENCES tasks (swarm_id, task_id) ON DELETE CASCADE,
    FOREIGN KEY (swarm_id, depends_on_task_id)
        REFERENCES tasks (swarm_id, task_id) ON DELETE CASCADE
) STRICT;

CREATE INDEX IF NOT EXISTS idx_task_deps_upstream
    ON task_dependencies (swarm_id, depends_on_task_id, task_id);

CREATE TABLE IF NOT EXISTS board_posts (
    swarm_id                 TEXT NOT NULL,
    post_seq                 INTEGER NOT NULL CHECK (post_seq >= 1),
    author_member_id         TEXT,
    author_label             TEXT NOT NULL CHECK (length(trim(author_label)) > 0),
    kind                     TEXT NOT NULL
                             CHECK (kind IN ('brief', 'update', 'question', 'review', 'verdict', 'alert', 'user', 'system')),
    body                     TEXT NOT NULL CHECK (length(body) > 0),
    task_id                  TEXT,
    reply_to_seq             INTEGER,
    mentions_json            TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(mentions_json)),
    resolved_member_ids_json TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(resolved_member_ids_json)),
    bounce_exceeded          INTEGER NOT NULL DEFAULT 0 CHECK (bounce_exceeded IN (0, 1)),
    idempotency_key          TEXT,
    metadata_json            TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(metadata_json)),
    created_at               TEXT NOT NULL,
    PRIMARY KEY (swarm_id, post_seq),
    CHECK (reply_to_seq IS NULL OR reply_to_seq < post_seq),
    CHECK (author_member_id IS NOT NULL OR kind IN ('user', 'system', 'alert')),
    FOREIGN KEY (swarm_id) REFERENCES swarms (swarm_id) ON DELETE CASCADE,
    FOREIGN KEY (swarm_id, author_member_id)
        REFERENCES members (swarm_id, member_id)
        ON DELETE RESTRICT
        DEFERRABLE INITIALLY DEFERRED,
    FOREIGN KEY (swarm_id, task_id)
        REFERENCES tasks (swarm_id, task_id)
        ON DELETE RESTRICT
        DEFERRABLE INITIALLY DEFERRED,
    FOREIGN KEY (swarm_id, reply_to_seq)
        REFERENCES board_posts (swarm_id, post_seq)
        ON DELETE RESTRICT
        DEFERRABLE INITIALLY DEFERRED
) STRICT;

CREATE INDEX IF NOT EXISTS idx_board_posts_swarm_kind_seq
    ON board_posts (swarm_id, kind, post_seq DESC);

CREATE INDEX IF NOT EXISTS idx_board_posts_swarm_task_seq
    ON board_posts (swarm_id, task_id, post_seq)
    WHERE task_id IS NOT NULL;

CREATE INDEX IF NOT EXISTS idx_board_posts_swarm_reply
    ON board_posts (swarm_id, reply_to_seq, post_seq)
    WHERE reply_to_seq IS NOT NULL;

CREATE UNIQUE INDEX IF NOT EXISTS idx_board_posts_idempotency
    ON board_posts (swarm_id, idempotency_key)
    WHERE idempotency_key IS NOT NULL;

CREATE TABLE IF NOT EXISTS events (
    swarm_id        TEXT NOT NULL,
    event_seq       INTEGER NOT NULL CHECK (event_seq >= 1),
    event_type      TEXT NOT NULL CHECK (
                        event_type IN (
                            'swarm.created',
                            'swarm.updated',
                            'swarm.paused',
                            'swarm.resumed',
                            'swarm.closed',
                            'member.added',
                            'member.updated',
                            'member.state_changed',
                            'member.model_switched',
                            'member.killed',
                            'board.posted',
                            'task.created',
                            'task.updated',
                            'task.dep_added',
                            'task.dep_removed',
                            'monitor.nudged',
                            'budget.exceeded'
                        )
                    ),
    actor_member_id TEXT,
    entity_id       TEXT,
    payload_json    TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(payload_json)),
    created_at      TEXT NOT NULL,
    PRIMARY KEY (swarm_id, event_seq),
    FOREIGN KEY (swarm_id) REFERENCES swarms (swarm_id) ON DELETE CASCADE,
    FOREIGN KEY (swarm_id, actor_member_id)
        REFERENCES members (swarm_id, member_id)
        ON DELETE RESTRICT
        DEFERRABLE INITIALLY DEFERRED
) STRICT;

CREATE INDEX IF NOT EXISTS idx_events_swarm_type_seq
    ON events (swarm_id, event_type, event_seq);

CREATE TABLE IF NOT EXISTS idempotency_keys (
    tool_name         TEXT NOT NULL,
    scope_id          TEXT NOT NULL,
    client_request_id TEXT NOT NULL,
    request_hash      TEXT NOT NULL,
    response_json     TEXT NOT NULL CHECK (json_valid(response_json)),
    created_at        TEXT NOT NULL,
    PRIMARY KEY (tool_name, scope_id, client_request_id)
) STRICT;

INSERT OR IGNORE INTO kv_meta (key, value, updated_at)
VALUES ('schema_version', '1', strftime('%Y-%m-%dT%H:%M:%fZ', 'now'));
