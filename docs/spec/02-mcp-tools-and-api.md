# `t3-swarm` — MCP Tools, SEP-1865 MCP App, REST & WebSocket API (`02-mcp-tools-and-api.md`)

> This document specifies the complete wire contract for the **`t3-swarm-server`** crate (and corresponding wire types in **`t3-swarm-core`** / **`ui/`**), conforming 100% to the single source of truth [`00-conventions.md`](./00-conventions.md).
>
> - **Spec version:** `1.0.0`
> - **Target toolchain:** Rust Edition `2024` (`rustc 1.99+`), `rmcp` (Streamable HTTP + `#[tool_router]` / `#[tool]` / `#[tool_handler]`), `axum`, `tokio`, `schemars`, `rust-embed`
> - **Scope:** 17 canonical MCP tools, SEP-1865 (`io.modelcontextprotocol/ui`) MCP App & JSON resources, 10 HTTP/WebSocket routes, and complete wire schemas for all 17 `EventType` values supporting deterministic Graph Replay.

---

## 1. Protocol Overview, Standard Envelope, Error Codes & Idempotency

### 1.1 Serving Architecture of `t3-swarm-server`

The `t3-swarm` daemon binds by default to `127.0.0.1:4731` (overridable via `T3_SWARM_PORT`, falling back to ephemeral port `0` recorded in `daemon.json`) and simultaneously serves:

- **`/mcp`** (`POST` / `GET` / `DELETE`): Streamable HTTP MCP endpoint handled by `rmcp::transport::streamable_http_server::StreamableHttpService`. The `t3-swarm mcp` proxy forwards `stdio` JSON-RPC 2.0 frames from agents to this endpoint with `Authorization: Bearer <token>`.
- **REST & WebSocket API** (`/healthz`, `/api/v1/swarms/**`): Handled by the `axum` Router, sharing the same `Arc<AppState>` (SQLite repository pool + per-swarm `broadcast::Sender<EventEnvelope>` + `@monitor` watchdog handle).
- **Embedded UI** (`/`, `/swarm/:swarm_id`, and `ui://t3-swarm/dashboard`): Built from `ui/dist/` and embedded directly into the binary via `rust-embed`.

### 1.2 Standard MCP `CallToolResult` Format

Every one of the 17 MCP tools uses a dual response format optimized for both LLMs and typed consumers such as the MCP App (`McpAppFrame`) and programmatic clients:

- **Success (`is_error: false`):**
  - `content`: array containing at least one `Content::text(...)` (concise Markdown/JSON summary easy for models to read; for `swarm_open_ui`, must include Preview Panel and `inline-html` fallback URLs).
  - `structured_content`: JSON object strictly matching the tool's Output JSON Schema.
- **Domain error (`is_error: true`):**
  - `content`: one `Content::text(...)` describing the error in `"[ERROR_CODE] <message>"` format.
  - `structured_content`: `ErrorEnvelope` object:
    ```json
    {
      "error": {
        "code": "CYCLE_DETECTED",
        "message": "Adding dependency tsk_03 -> tsk_01 introduces a cycle in the task DAG.",
        "retryable": false,
        "details": {
          "swarm_id": "swm_01jfk8x9m2ab",
          "cycle": ["tsk_01", "tsk_02", "tsk_03", "tsk_01"]
        }
      }
    }
    ```
- **JSON-RPC 2.0 protocol errors (returned as `Err(ErrorData)`):** Reserved strictly for MCP transport/protocol-layer errors:
  - `-32601` (`METHOD_NOT_FOUND`): unknown tool or method.
  - `-32602` (`INVALID_PARAMS`): JSON payload failed to deserialize into `Parameters<T>` or is missing a schema-required field.
  - `-32002` (`RESOURCE_NOT_FOUND`): URI does not match `ui://t3-swarm/dashboard`, `swarm://list`, or `swarm://<swarm_id>/snapshot`.
  - `-32603` (`INTERNAL_ERROR`): unexpected runtime/SQLite failure that cannot be mapped to a domain error.

### 1.3 Canonical Error Codes Table

| Error Code | HTTP Status | `retryable` | Meaning & Trigger Conditions |
| --- | :---: | :---: | --- |
| `INVALID_ARGUMENT` | `400` | `false` | Invalid ID/name regex, reserved name (`all`, `system`, `coordinator` with wrong role), combining `n` with `tasks`, out-of-bounds `limit`, missing `actor` |
| `UNAUTHORIZED` | `401` | `false` | Missing or invalid `Authorization: Bearer <token>` / loopback session cookie |
| `FORBIDDEN` | `403` | `false` | Non-loopback Origin, missing CSRF nonce, attempting to kill `coordinator`, member lacking permission for lifecycle tool |
| `SWARM_NOT_FOUND` | `404` | `false` | `swarm_id` does not exist in SQLite |
| `MEMBER_NOT_FOUND` | `404` | `false` | `member_id`, `name`, or `group_name` does not exist in the swarm |
| `TASK_NOT_FOUND` | `404` | `false` | `task_id` (or an entry in `depends_on`) does not exist in the swarm |
| `RESOURCE_NOT_FOUND` | `404` | `false` | MCP Resource URI or route does not exist |
| `MEMBER_NAME_CONFLICT` | `409` | `false` | Duplicate `(swarm_id, name)` (including any element inside a pool `n` or `tasks` batch) |
| `TASK_ID_CONFLICT` | `409` | `false` | Duplicate `(swarm_id, task_id)` when passing a custom `task_id` |
| `INVALID_STATE_TRANSITION` | `409` | `false` | Illegal state transition (editing a `killed` member, reopening a `closed` swarm, `expected_status` mismatch, task preconditions unmet) |
| `IDEMPOTENCY_CONFLICT` | `409` | `false` | Reusing the same `client_request_id` with a different canonical request payload hash |
| `CYCLE_DETECTED` | `422` | `false` | Self-loop (`from == to`) or cycle introduced into the Task DAG (`details.cycle` contains the cycle path) |
| `SWARM_PAUSED` | `423` | `true` | Mutation blocked while the swarm is `paused` (only `swarm_control(resume|close)`, `swarm_post(user|system|alert)`, and reads are allowed) |
| `BOUNCE_BUDGET_EXCEEDED` | `429` | `false` | Reserved error code for strict-reject mode (by default `swarm_post` still persists the post and auto-escalates instead of hard-rejecting; see Section 3.3) |
| `EVENT_SEQ_OUT_OF_RANGE` | `400` | `false` | `since_seq < 0` or `replay_at_seq < 0` |
| `INTERNAL_ERROR` | `500` | `true` | SQLite I/O error, busy timeout after retries, serialization panic, or internal system error |

### 1.4 Idempotency Rules (`client_request_id`)

To guarantee safety under transient loopback failures, `t3-swarm mcp` proxy retries, or agent retries after timeouts:

- **Format:** `^[A-Za-z0-9._:-]{8,128}$` (optional in input schema for ergonomic manual calls, recommended as required for automated clients / `t3-swarm` Skill).
- **Key Scope:** `(tool_name, scope_id, client_request_id)`, where `scope_id = swarm_id` (`swarm_init` uses `"_global_"`).
- **Canonical Request Fingerprint:** Lowercase hex `SHA-256` of the canonicalized JSON payload (recursively lexicographically sorted keys, excluding `client_request_id`).
- **Atomic Transaction:** The `idempotency_keys` table (DDL details in `01-architecture-and-schema.md`) is written in the **same SQLite transaction** as the state mutation and `events` rows.
- **Duplicate `client_request_id` Behavior:**
  1. If `request_hash` **matches**: return the stored `response_json` verbatim with `idempotent_replay: true` in the output (no `event_seq` bump, no `post_seq` bump, no extra events or wake targets emitted).
  2. If `request_hash` **differs**: roll back and return `IDEMPOTENCY_CONFLICT` (`409`).
- **Retention:** Kept for the lifetime of the swarm (or at least 7 days after the swarm is `closed`).

**Exact list of 10 mutating MCP tools + 1 REST endpoint supporting `client_request_id`:**
1. `swarm_init`
2. `swarm_update`
3. `swarm_control`
4. `swarm_add_member`
5. `swarm_update_member`
6. `swarm_kill_member`
7. `swarm_post`
8. `swarm_task_create`
9. `swarm_task_update`
10. `swarm_task_dep`
11. *(REST)* `POST /api/v1/swarms/:id/control`

*(The remaining 7 MCP tools are read-only or view openers: `swarm_get`, `swarm_list`, `swarm_status`, `swarm_board_read`, `swarm_task_list`, `swarm_task_ready`, `swarm_open_ui` — `swarm_board_read` may advance the read cursor in a naturally idempotent way without emitting a domain event.)*

---

## 2. Canonical Shared Data Schemas (`$defs`)

All JSON Schemas in Sections 3, 5, and 6 reference the shared `$defs` bundle below (Draft 2020-12). Every enum uses the exact `snake_case` strings defined in [`00-conventions.md`](./00-conventions.md).

```json
{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "$id": "https://t3-swarm.local/schemas/common.json",
  "$defs": {
    "SwarmId": {
      "type": "string",
      "pattern": "^swm_[a-z0-9]{12}$",
      "description": "UUIDv7/ULID-backed sortable swarm identifier."
    },
    "MemberId": {
      "type": "string",
      "pattern": "^mem_[a-z0-9]{12}$",
      "description": "Globally unique member identifier."
    },
    "MemberName": {
      "type": "string",
      "pattern": "^[a-z0-9][a-z0-9_-]{0,23}$",
      "not": { "enum": ["all", "system"] },
      "description": "Lowercase member or group name (1-24 chars). 'all' and 'system' are forbidden; 'coordinator' is reserved for role='coordinator'."
    },
    "GroupName": {
      "type": "string",
      "pattern": "^[a-z0-9][a-z0-9_-]{0,23}$",
      "not": { "enum": ["all", "system", "coordinator"] },
      "description": "Logical pool or shard group name."
    },
    "TaskId": {
      "type": "string",
      "pattern": "^tsk_[a-z0-9][a-z0-9_-]{1,27}$",
      "description": "Task identifier unique within a swarm (e.g. tsk_01, tsk_a1b2c3d4)."
    },
    "ClientRequestId": {
      "type": "string",
      "pattern": "^[A-Za-z0-9._:-]{8,128}$",
      "description": "Caller-generated idempotency key."
    },
    "TimestampRfc3339": {
      "type": "string",
      "format": "date-time",
      "description": "UTC RFC 3339 timestamp with Z suffix."
    },
    "SwarmStatus": {
      "type": "string",
      "enum": ["active", "paused", "completed", "closed"]
    },
    "MemberRole": {
      "type": "string",
      "enum": ["coordinator", "worker", "verifier", "monitor"]
    },
    "MemberState": {
      "type": "string",
      "enum": ["active", "waiting", "paused_quota", "killed"]
    },
    "WorkspaceMode": {
      "type": "string",
      "enum": ["shared", "worktree"]
    },
    "PostKind": {
      "type": "string",
      "enum": ["brief", "update", "question", "review", "verdict", "alert", "user", "system"]
    },
    "TaskStatus": {
      "type": "string",
      "enum": ["pending", "in_progress", "in_review", "blocked", "done", "cancelled"]
    },
    "EventType": {
      "type": "string",
      "enum": [
        "swarm.created",
        "swarm.updated",
        "swarm.paused",
        "swarm.resumed",
        "swarm.closed",
        "member.added",
        "member.updated",
        "member.state_changed",
        "member.model_switched",
        "member.killed",
        "board.posted",
        "task.created",
        "task.updated",
        "task.dep_added",
        "task.dep_removed",
        "monitor.nudged",
        "budget.exceeded"
      ]
    },
    "SwarmConfig": {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "max_bounce_budget",
        "bounce_window_secs",
        "stale_threshold_secs",
        "auto_monitor_enabled",
        "default_workspace_mode"
      ],
      "properties": {
        "max_bounce_budget": { "type": "integer", "minimum": 1, "maximum": 100, "default": 6 },
        "bounce_window_secs": { "type": "integer", "minimum": 30, "maximum": 86400, "default": 600 },
        "stale_threshold_secs": { "type": "integer", "minimum": 30, "maximum": 86400, "default": 180 },
        "auto_monitor_enabled": { "type": "boolean", "default": true },
        "default_workspace_mode": { "$ref": "#/$defs/WorkspaceMode", "default": "shared" }
      }
    },
    "SwarmConfigPatch": {
      "type": "object",
      "additionalProperties": false,
      "properties": {
        "max_bounce_budget": { "type": "integer", "minimum": 1, "maximum": 100 },
        "bounce_window_secs": { "type": "integer", "minimum": 30, "maximum": 86400 },
        "stale_threshold_secs": { "type": "integer", "minimum": 30, "maximum": 86400 },
        "auto_monitor_enabled": { "type": "boolean" },
        "default_workspace_mode": { "$ref": "#/$defs/WorkspaceMode" }
      }
    },
    "WorkGroup": {
      "type": "object",
      "additionalProperties": false,
      "required": ["name", "label"],
      "properties": {
        "name": { "$ref": "#/$defs/GroupName" },
        "label": { "type": "string", "minLength": 1, "maxLength": 120 },
        "description": { "type": ["string", "null"], "maxLength": 500 },
        "color": { "type": ["string", "null"], "pattern": "^#[0-9a-fA-F]{6}$" }
      }
    },
    "SwarmStats": {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "members_total",
        "members_active",
        "members_waiting",
        "members_paused_quota",
        "members_killed",
        "posts_total",
        "tasks_total",
        "tasks_done",
        "tasks_in_progress",
        "tasks_blocked",
        "latest_post_seq",
        "latest_event_seq"
      ],
      "properties": {
        "members_total": { "type": "integer", "minimum": 0 },
        "members_active": { "type": "integer", "minimum": 0 },
        "members_waiting": { "type": "integer", "minimum": 0 },
        "members_paused_quota": { "type": "integer", "minimum": 0 },
        "members_killed": { "type": "integer", "minimum": 0 },
        "posts_total": { "type": "integer", "minimum": 0 },
        "tasks_total": { "type": "integer", "minimum": 0 },
        "tasks_done": { "type": "integer", "minimum": 0 },
        "tasks_in_progress": { "type": "integer", "minimum": 0 },
        "tasks_blocked": { "type": "integer", "minimum": 0 },
        "latest_post_seq": { "type": "integer", "minimum": 0 },
        "latest_event_seq": { "type": "integer", "minimum": 0 }
      }
    },
    "SwarmSummary": {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "swarm_id",
        "title",
        "goal",
        "status",
        "repo_root",
        "base_branch",
        "coordinator_member_id",
        "latest_post_seq",
        "latest_event_seq",
        "created_at",
        "updated_at",
        "stats"
      ],
      "properties": {
        "swarm_id": { "$ref": "#/$defs/SwarmId" },
        "title": { "type": "string", "minLength": 1, "maxLength": 160 },
        "goal": { "type": "string", "minLength": 1, "maxLength": 4000 },
        "status": { "$ref": "#/$defs/SwarmStatus" },
        "repo_root": { "type": ["string", "null"], "maxLength": 1024 },
        "base_branch": { "type": ["string", "null"], "maxLength": 255 },
        "coordinator_member_id": { "$ref": "#/$defs/MemberId" },
        "latest_post_seq": { "type": "integer", "minimum": 0 },
        "latest_event_seq": { "type": "integer", "minimum": 0 },
        "created_at": { "$ref": "#/$defs/TimestampRfc3339" },
        "updated_at": { "$ref": "#/$defs/TimestampRfc3339" },
        "closed_at": { "type": ["string", "null"], "format": "date-time" },
        "stats": { "$ref": "#/$defs/SwarmStats" }
      }
    },
    "SwarmDetail": {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "swarm_id",
        "title",
        "goal",
        "status",
        "repo_root",
        "base_branch",
        "coordinator_member_id",
        "groups",
        "config",
        "metadata",
        "latest_post_seq",
        "latest_event_seq",
        "created_at",
        "updated_at",
        "closed_at"
      ],
      "properties": {
        "swarm_id": { "$ref": "#/$defs/SwarmId" },
        "title": { "type": "string", "minLength": 1, "maxLength": 160 },
        "goal": { "type": "string", "minLength": 1, "maxLength": 4000 },
        "status": { "$ref": "#/$defs/SwarmStatus" },
        "repo_root": { "type": ["string", "null"], "maxLength": 1024 },
        "base_branch": { "type": ["string", "null"], "maxLength": 255 },
        "coordinator_member_id": { "$ref": "#/$defs/MemberId" },
        "groups": { "type": "array", "items": { "$ref": "#/$defs/WorkGroup" } },
        "config": { "$ref": "#/$defs/SwarmConfig" },
        "metadata": { "type": "object", "additionalProperties": true },
        "latest_post_seq": { "type": "integer", "minimum": 0 },
        "latest_event_seq": { "type": "integer", "minimum": 0 },
        "created_at": { "$ref": "#/$defs/TimestampRfc3339" },
        "updated_at": { "$ref": "#/$defs/TimestampRfc3339" },
        "closed_at": { "type": ["string", "null"], "format": "date-time" }
      }
    },
    "MemberRecord": {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "member_id",
        "swarm_id",
        "name",
        "role",
        "state",
        "group_name",
        "provider",
        "model",
        "t3_thread_id",
        "workspace_mode",
        "worktree_path",
        "branch_name",
        "last_read_post_seq",
        "unread_count",
        "brief",
        "metadata",
        "created_at",
        "updated_at",
        "last_active_at",
        "killed_at"
      ],
      "properties": {
        "member_id": { "$ref": "#/$defs/MemberId" },
        "swarm_id": { "$ref": "#/$defs/SwarmId" },
        "name": { "$ref": "#/$defs/MemberName" },
        "role": { "$ref": "#/$defs/MemberRole" },
        "state": { "$ref": "#/$defs/MemberState" },
        "group_name": { "type": ["string", "null"], "pattern": "^[a-z0-9][a-z0-9_-]{0,23}$" },
        "provider": { "type": ["string", "null"], "maxLength": 64 },
        "model": { "type": ["string", "null"], "maxLength": 128 },
        "t3_thread_id": { "type": ["string", "null"], "maxLength": 128 },
        "workspace_mode": { "$ref": "#/$defs/WorkspaceMode" },
        "worktree_path": { "type": ["string", "null"], "maxLength": 1024 },
        "branch_name": { "type": ["string", "null"], "maxLength": 255 },
        "last_read_post_seq": { "type": "integer", "minimum": 0 },
        "unread_count": { "type": "integer", "minimum": 0 },
        "brief": { "type": ["string", "null"], "maxLength": 16000 },
        "metadata": { "type": "object", "additionalProperties": true },
        "created_at": { "$ref": "#/$defs/TimestampRfc3339" },
        "updated_at": { "$ref": "#/$defs/TimestampRfc3339" },
        "last_active_at": { "$ref": "#/$defs/TimestampRfc3339" },
        "killed_at": { "type": ["string", "null"], "format": "date-time" }
      }
    },
    "BoardArtifact": {
      "type": "object",
      "additionalProperties": false,
      "required": ["kind", "path_or_url"],
      "properties": {
        "kind": { "type": "string", "enum": ["file", "image", "diff", "commit", "url", "log"] },
        "path_or_url": { "type": "string", "minLength": 1, "maxLength": 2048 },
        "label": { "type": ["string", "null"], "maxLength": 160 },
        "sha256": { "type": ["string", "null"], "pattern": "^[0-9a-f]{64}$" }
      }
    },
    "BoardPostRecord": {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "post_seq",
        "swarm_id",
        "author_member_id",
        "author_name",
        "author_role",
        "kind",
        "body",
        "mentions",
        "resolved_member_ids",
        "reply_to_seq",
        "task_id",
        "artifacts",
        "metadata",
        "created_at"
      ],
      "properties": {
        "post_seq": { "type": "integer", "minimum": 1 },
        "swarm_id": { "$ref": "#/$defs/SwarmId" },
        "author_member_id": { "type": ["string", "null"], "description": "null for system/user pseudo-authors." },
        "author_name": { "type": "string", "minLength": 1, "maxLength": 64 },
        "author_role": { "type": ["string", "null"], "enum": ["coordinator", "worker", "verifier", "monitor", "user", "system", null] },
        "kind": { "$ref": "#/$defs/PostKind" },
        "body": { "type": "string", "minLength": 1, "maxLength": 32000 },
        "mentions": { "type": "array", "items": { "type": "string" } },
        "resolved_member_ids": { "type": "array", "items": { "$ref": "#/$defs/MemberId" } },
        "reply_to_seq": { "type": ["integer", "null"], "minimum": 1 },
        "task_id": { "type": ["string", "null"], "pattern": "^tsk_[a-z0-9][a-z0-9_-]{1,27}$" },
        "artifacts": { "type": "array", "items": { "$ref": "#/$defs/BoardArtifact" } },
        "metadata": { "type": "object", "additionalProperties": true },
        "created_at": { "$ref": "#/$defs/TimestampRfc3339" }
      }
    },
    "TaskRecord": {
      "type": "object",
      "additionalProperties": false,
      "required": [
        "task_id",
        "swarm_id",
        "title",
        "description",
        "status",
        "priority",
        "group_name",
        "owner_member_id",
        "owner_name",
        "depends_on",
        "blocked_by",
        "is_ready",
        "result_summary",
        "metadata",
        "created_at",
        "updated_at",
        "completed_at"
      ],
      "properties": {
        "task_id": { "$ref": "#/$defs/TaskId" },
        "swarm_id": { "$ref": "#/$defs/SwarmId" },
        "title": { "type": "string", "minLength": 1, "maxLength": 200 },
        "description": { "type": "string", "maxLength": 16000 },
        "status": { "$ref": "#/$defs/TaskStatus" },
        "priority": { "type": "integer", "minimum": 0, "maximum": 100, "default": 50 },
        "group_name": { "type": ["string", "null"], "pattern": "^[a-z0-9][a-z0-9_-]{0,23}$" },
        "owner_member_id": { "type": ["string", "null"], "pattern": "^mem_[a-z0-9]{12}$" },
        "owner_name": { "type": ["string", "null"], "pattern": "^[a-z0-9][a-z0-9_-]{0,23}$" },
        "depends_on": { "type": "array", "items": { "$ref": "#/$defs/TaskId" } },
        "blocked_by": { "type": "array", "items": { "$ref": "#/$defs/TaskId" } },
        "is_ready": { "type": "boolean" },
        "result_summary": { "type": ["string", "null"], "maxLength": 8000 },
        "metadata": { "type": "object", "additionalProperties": true },
        "created_at": { "$ref": "#/$defs/TimestampRfc3339" },
        "updated_at": { "$ref": "#/$defs/TimestampRfc3339" },
        "completed_at": { "type": ["string", "null"], "format": "date-time" }
      }
    },
    "TaskDepRecord": {
      "type": "object",
      "additionalProperties": false,
      "required": ["swarm_id", "task_id", "depends_on_task_id", "created_at"],
      "properties": {
        "swarm_id": { "$ref": "#/$defs/SwarmId" },
        "task_id": { "$ref": "#/$defs/TaskId" },
        "depends_on_task_id": { "$ref": "#/$defs/TaskId" },
        "created_at": { "$ref": "#/$defs/TimestampRfc3339" }
      }
    },
    "WakeTarget": {
      "type": "object",
      "additionalProperties": false,
      "required": ["member_id", "name", "role", "t3_thread_id", "state", "reason"],
      "properties": {
        "member_id": { "$ref": "#/$defs/MemberId" },
        "name": { "$ref": "#/$defs/MemberName" },
        "role": { "$ref": "#/$defs/MemberRole" },
        "t3_thread_id": { "type": ["string", "null"], "maxLength": 128 },
        "state": { "$ref": "#/$defs/MemberState" },
        "reason": {
          "type": "string",
          "enum": [
            "brief_assigned",
            "direct_mention",
            "group_mention",
            "all_mention",
            "role_mention",
            "reply_to_post",
            "mentioned_while_active",
            "target_paused_quota",
            "budget_exceeded_escalation",
            "manual_nudge",
            "user_post",
            "swarm_resumed"
          ]
        }
      }
    },
    "SkippedTarget": {
      "type": "object",
      "additionalProperties": false,
      "required": ["member_id", "name", "state", "reason"],
      "properties": {
        "member_id": { "$ref": "#/$defs/MemberId" },
        "name": { "$ref": "#/$defs/MemberName" },
        "state": { "$ref": "#/$defs/MemberState" },
        "reason": {
          "type": "string",
          "enum": ["self_author", "paused_quota", "killed", "budget_exceeded", "swarm_paused"]
        }
      }
    },
    "UnresolvedMention": {
      "type": "object",
      "additionalProperties": false,
      "required": ["token", "reason"],
      "properties": {
        "token": { "type": "string", "minLength": 1, "maxLength": 64 },
        "reason": { "type": "string", "enum": ["not_found", "member_killed", "group_empty"] }
      }
    },
    "ErrorEnvelope": {
      "type": "object",
      "additionalProperties": false,
      "required": ["error"],
      "properties": {
        "error": {
          "type": "object",
          "additionalProperties": false,
          "required": ["code", "message", "retryable", "details"],
          "properties": {
            "code": {
              "type": "string",
              "enum": [
                "INVALID_ARGUMENT",
                "UNAUTHORIZED",
                "FORBIDDEN",
                "SWARM_NOT_FOUND",
                "MEMBER_NOT_FOUND",
                "TASK_NOT_FOUND",
                "RESOURCE_NOT_FOUND",
                "MEMBER_NAME_CONFLICT",
                "TASK_ID_CONFLICT",
                "INVALID_STATE_TRANSITION",
                "IDEMPOTENCY_CONFLICT",
                "CYCLE_DETECTED",
                "SWARM_PAUSED",
                "BOUNCE_BUDGET_EXCEEDED",
                "EVENT_SEQ_OUT_OF_RANGE",
                "INTERNAL_ERROR"
              ]
            },
            "message": { "type": "string" },
            "retryable": { "type": "boolean" },
            "details": { "type": "object", "additionalProperties": true }
          }
        }
      }
    }
  }
}
```

---

## 3. Detailed Specification of the 17 MCP Tools (`rmcp` `#[tool]`)

Allocation of exactly **17 MCP tools** per [`00-conventions.md`](./00-conventions.md):

- **3.1 Lifecycle (5):** `swarm_init`, `swarm_update`, `swarm_get`, `swarm_list`, `swarm_control`
- **3.2 Members (4):** `swarm_add_member`, `swarm_update_member`, `swarm_kill_member`, `swarm_status`
- **3.3 Shared Board (2):** `swarm_post`, `swarm_board_read`
- **3.4 Task List & DAG (5):** `swarm_task_create`, `swarm_task_update`, `swarm_task_list`, `swarm_task_dep`, `swarm_task_ready`
- **3.5 UI / MCP App (1):** `swarm_open_ui`

---

### 3.1 Lifecycle Group (5 tools)

#### Tool 1: `swarm_init`

- **Purpose:** Initializes a new swarm, automatically creates the `coordinator` member (`role: "coordinator"`, `name: "coordinator"`, `state: "active"`), and optionally posts an opening `brief` to the shared board.
- **Callers:** Coordinator agent (when the user invokes `/swarm`), CLI, or automation.
- **Idempotency:** Supports `client_request_id` (scope: `("swarm_init", "_global_", client_request_id)`).
- **`EventType` emitted (same SQLite transaction, in exact order):**
  1. `swarm.created`
  2. `member.added` (for `coordinator`)
  3. `board.posted` (only when `initial_brief` is non-empty)
- **Error codes:** `INVALID_ARGUMENT`, `IDEMPOTENCY_CONFLICT`, `INTERNAL_ERROR`.
- **Input JSON Schema:**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": ["title", "goal"],
  "properties": {
    "title": { "type": "string", "minLength": 1, "maxLength": 160 },
    "goal": { "type": "string", "minLength": 1, "maxLength": 4000 },
    "repo_root": { "type": ["string", "null"], "maxLength": 1024 },
    "base_branch": { "type": ["string", "null"], "maxLength": 255 },
    "coordinator_provider": { "type": ["string", "null"], "maxLength": 64 },
    "coordinator_model": { "type": ["string", "null"], "maxLength": 128 },
    "coordinator_t3_thread_id": { "type": ["string", "null"], "maxLength": 128 },
    "initial_brief": { "type": ["string", "null"], "maxLength": 16000 },
    "groups": { "type": "array", "maxItems": 32, "items": { "$ref": "#/$defs/WorkGroup" }, "default": [] },
    "config": { "$ref": "#/$defs/SwarmConfigPatch" },
    "metadata": { "type": "object", "additionalProperties": true, "default": {} },
    "client_request_id": { "$ref": "#/$defs/ClientRequestId" }
  }
}
```

- **Output JSON Schema:**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "swarm",
    "coordinator",
    "initial_post",
    "latest_event_seq",
    "ui_url",
    "inline_html_url",
    "idempotent_replay"
  ],
  "properties": {
    "swarm": { "$ref": "#/$defs/SwarmDetail" },
    "coordinator": { "$ref": "#/$defs/MemberRecord" },
    "initial_post": {
      "oneOf": [{ "$ref": "#/$defs/BoardPostRecord" }, { "type": "null" }]
    },
    "latest_event_seq": { "type": "integer", "minimum": 2 },
    "ui_url": { "type": "string", "format": "uri" },
    "inline_html_url": { "type": "string", "format": "uri" },
    "idempotent_replay": { "type": "boolean" }
  }
}
```

- **Business rules:**
  - `swarm_id` is generated as `swm_<12-char-lowercase-alnum>`; `coordinator_member_id` as `mem_<12-char-lowercase-alnum>`.
  - `config` overrides defaults (`max_bounce_budget: 6`, `bounce_window_secs: 600`, `stale_threshold_secs: 180`, `auto_monitor_enabled: true`, `default_workspace_mode: "shared"`).
  - If `initial_brief` is provided, the server inserts `post_seq = 1`, `kind = "brief"`, `author_name = "coordinator"`, and sets `coordinator.last_read_post_seq = 1`.
  - `ui_url` has the form `http://127.0.0.1:<port>/swarm/<swarm_id>`; `inline_html_url` has the form `http://127.0.0.1:<port>/api/v1/swarms/<swarm_id>/inline-html`.

---

#### Tool 2: `swarm_update`

- **Purpose:** Updates swarm-level metadata (`title`, `goal`, `groups`, `config`, `metadata`) or transitions status between `active` <-> `completed`. Do not use this tool to `pause`, `resume`, or `close` (use `swarm_control`).
- **Callers:** `coordinator` (swarm metadata read/write only).
- **Idempotency:** Supports `client_request_id` (scope: `("swarm_update", swarm_id, client_request_id)`).
- **`EventType` emitted:** `swarm.updated` (only emitted when at least one field actually changes).
- **Error codes:** `INVALID_ARGUMENT`, `SWARM_NOT_FOUND`, `INVALID_STATE_TRANSITION`, `IDEMPOTENCY_CONFLICT`, `INTERNAL_ERROR`.
- **Input JSON Schema:**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": ["swarm_id"],
  "properties": {
    "swarm_id": { "$ref": "#/$defs/SwarmId" },
    "title": { "type": "string", "minLength": 1, "maxLength": 160 },
    "goal": { "type": "string", "minLength": 1, "maxLength": 4000 },
    "status": {
      "type": "string",
      "enum": ["active", "completed"],
      "description": "Use swarm_control for paused/resumed/closed transitions."
    },
    "repo_root": { "type": ["string", "null"], "maxLength": 1024 },
    "base_branch": { "type": ["string", "null"], "maxLength": 255 },
    "groups": { "type": "array", "maxItems": 32, "items": { "$ref": "#/$defs/WorkGroup" } },
    "config": { "$ref": "#/$defs/SwarmConfigPatch" },
    "metadata_patch": { "type": "object", "additionalProperties": true },
    "client_request_id": { "$ref": "#/$defs/ClientRequestId" }
  }
}
```

- **Output JSON Schema:**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": ["swarm", "changed_fields", "latest_event_seq", "idempotent_replay"],
  "properties": {
    "swarm": { "$ref": "#/$defs/SwarmDetail" },
    "changed_fields": { "type": "array", "items": { "type": "string" } },
    "latest_event_seq": { "type": "integer", "minimum": 1 },
    "idempotent_replay": { "type": "boolean" }
  }
}
```

- **Business rules:**
  - Forbidden when `swarm.status == "closed"` (`INVALID_STATE_TRANSITION`).
  - `metadata_patch` applies JSON Merge Patch (RFC 7396): setting a key to `null` deletes that key.
  - `group.name` values must be unique within `groups` (`INVALID_ARGUMENT` on duplicates).

---

#### Tool 3: `swarm_get`

- **Purpose:** Fetches the full current state of a swarm (swarm details, members, tasks, dependencies, recent board posts, `latest_event_seq`).
- **Callers:** Coordinator, Worker, `@verifier`, `@monitor`, MCP App, CLI.
- **Idempotency:** Read-only (no mutations).
- **`EventType` emitted:** None.
- **Error codes:** `INVALID_ARGUMENT`, `SWARM_NOT_FOUND`, `INTERNAL_ERROR`.
- **Input JSON Schema:**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": ["swarm_id"],
  "properties": {
    "swarm_id": { "$ref": "#/$defs/SwarmId" },
    "include_killed_members": { "type": "boolean", "default": true },
    "include_posts": { "type": "boolean", "default": true },
    "recent_posts_limit": { "type": "integer", "minimum": 0, "maximum": 200, "default": 30 },
    "include_tasks": { "type": "boolean", "default": true }
  }
}
```

- **Output JSON Schema:**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "swarm",
    "stats",
    "members",
    "recent_posts",
    "tasks",
    "dependencies",
    "latest_event_seq",
    "ui_url"
  ],
  "properties": {
    "swarm": { "$ref": "#/$defs/SwarmDetail" },
    "stats": { "$ref": "#/$defs/SwarmStats" },
    "members": { "type": "array", "items": { "$ref": "#/$defs/MemberRecord" } },
    "recent_posts": { "type": "array", "items": { "$ref": "#/$defs/BoardPostRecord" } },
    "tasks": { "type": "array", "items": { "$ref": "#/$defs/TaskRecord" } },
    "dependencies": { "type": "array", "items": { "$ref": "#/$defs/TaskDepRecord" } },
    "latest_event_seq": { "type": "integer", "minimum": 1 },
    "ui_url": { "type": "string", "format": "uri" }
  }
}
```

- **Business rules:**
  - `recent_posts` is returned in `post_seq ASC` order (takes the latest `recent_posts_limit` posts and sorts ascending).
  - All queries run inside a single SQLite snapshot read transaction so `latest_event_seq`, `members`, `tasks`, and `recent_posts` are strictly consistent.

---

#### Tool 4: `swarm_list`

- **Purpose:** Lists swarms stored in `swarm.db` with filtering by status, `repo_root`, and keyset pagination.
- **Callers:** Coordinator, MCP App, CLI (`t3-swarm status`), user.
- **Idempotency:** Read-only.
- **`EventType` emitted:** None.
- **Error codes:** `INVALID_ARGUMENT`, `INTERNAL_ERROR`.
- **Input JSON Schema:**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "statuses": {
      "type": "array",
      "items": { "$ref": "#/$defs/SwarmStatus" },
      "description": "Empty or omitted returns all statuses."
    },
    "repo_root": { "type": ["string", "null"], "maxLength": 1024 },
    "limit": { "type": "integer", "minimum": 1, "maximum": 100, "default": 20 },
    "cursor": { "type": ["string", "null"], "maxLength": 256 }
  }
}
```

- **Output JSON Schema:**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": ["swarms", "next_cursor", "total_matching"],
  "properties": {
    "swarms": { "type": "array", "items": { "$ref": "#/$defs/SwarmSummary" } },
    "next_cursor": { "type": ["string", "null"] },
    "total_matching": { "type": "integer", "minimum": 0 }
  }
}
```

- **Business rules:**
  - Default sort order: `updated_at DESC, swarm_id DESC`.
  - `cursor` is an opaque base64url token encoding `(updated_at, swarm_id)` of the previous page's last item.

---

#### Tool 5: `swarm_control`

- **Purpose:** Executes lifecycle control commands (`pause`, `resume`, `close`, or manual `nudge` targeting a member or the swarm).
- **Callers:** `coordinator`, `@monitor` (restricted to `action = "nudge"`), or user via UI/CLI.
- **Idempotency:** Supports `client_request_id` (scope: `("swarm_control", swarm_id, client_request_id)`).
- **`EventType` emitted (per `action`, in the same transaction):**
  - `pause`: `swarm.paused` (+ optional `board.posted` when `post_notice: true`).
  - `resume`: `swarm.resumed` (+ optional `board.posted`).
  - `close`: `member.killed` for all remaining live members when `kill_remaining_members: true` -> `swarm.closed` (+ optional `board.posted`).
  - `nudge`: `monitor.nudged` (+ optional `board.posted` if `reason` is supplied).
- **Error codes:** `INVALID_ARGUMENT`, `FORBIDDEN`, `SWARM_NOT_FOUND`, `MEMBER_NOT_FOUND`, `INVALID_STATE_TRANSITION`, `IDEMPOTENCY_CONFLICT`, `INTERNAL_ERROR`.
- **Input JSON Schema:**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": ["swarm_id", "action"],
  "properties": {
    "swarm_id": { "$ref": "#/$defs/SwarmId" },
    "action": { "type": "string", "enum": ["pause", "resume", "close", "nudge"] },
    "reason": { "type": ["string", "null"], "maxLength": 1000 },
    "final_status": {
      "type": "string",
      "enum": ["closed", "completed"],
      "default": "closed",
      "description": "Only used when action='close'; 'completed' marks swarm.status='completed' while still recording closed_at and emitting swarm.closed."
    },
    "target_member_id": { "type": ["string", "null"], "pattern": "^mem_[a-z0-9]{12}$" },
    "target_name": { "type": ["string", "null"], "pattern": "^[a-z0-9][a-z0-9_-]{0,23}$" },
    "kill_remaining_members": { "type": "boolean", "default": true },
    "post_notice": { "type": "boolean", "default": true },
    "actor_member_id": { "type": ["string", "null"], "pattern": "^mem_[a-z0-9]{12}$" },
    "client_request_id": { "$ref": "#/$defs/ClientRequestId" }
  }
}
```

- **Output JSON Schema:**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "swarm",
    "action",
    "killed_member_ids",
    "notice_post",
    "wake_targets",
    "latest_event_seq",
    "idempotent_replay"
  ],
  "properties": {
    "swarm": { "$ref": "#/$defs/SwarmDetail" },
    "action": { "type": "string", "enum": ["pause", "resume", "close", "nudge"] },
    "killed_member_ids": { "type": "array", "items": { "$ref": "#/$defs/MemberId" } },
    "notice_post": {
      "oneOf": [{ "$ref": "#/$defs/BoardPostRecord" }, { "type": "null" }]
    },
    "wake_targets": { "type": "array", "items": { "$ref": "#/$defs/WakeTarget" } },
    "latest_event_seq": { "type": "integer", "minimum": 1 },
    "idempotent_replay": { "type": "boolean" }
  }
}
```

- **Business rules:**
  - `pause`: valid from `active`; calling on an already `paused` swarm is a no-op (no duplicate event). Calling on `closed` returns `INVALID_STATE_TRANSITION`.
  - `resume`: valid from `paused`; returns `wake_targets` containing `waiting` members with `unread_count > 0` and `reason = "swarm_resumed"`.
  - `close`: idempotent if already `closed`; when `kill_remaining_members: true`, leaves `coordinator` intact in its final state, sets `swarm.status = final_status` (`"closed"` or `"completed"`) and `closed_at = now`, and marks all remaining live `worker`/`verifier`/`monitor` members `killed` with `member.killed`.
  - `nudge`: validates `target_member_id` or `target_name` (defaults to `coordinator` if omitted); emits `monitor.nudged` and returns `wake_targets` with `reason = "manual_nudge"`.

---

### 3.2 Members Group (4 tools)

#### Tool 6: `swarm_add_member` — *(Deep Dive)*

- **Purpose:** Adds new members to a swarm using **3 mutually exclusive modes**:
  1. **Single named member:** pass only `name` (neither `n` nor `tasks`).
  2. **Homogeneous pool (`n` workers):** pass `name` as `<base>` and integer `n` (`2..=32`) -> auto-creates `<base>-1`, `<base>-2`, ..., `<base>-<n>` sharing `brief` and `group_name = <base>`.
  3. **Sharded `tasks` list:** pass `name` as `<base>` and array `tasks` (`1..=32` items) -> auto-creates `<base>-1`, `<base>-2`, ..., `<base>-<k>` (where `k = tasks.len()`), each receiving its own slice target, `group_name = <base>`, and optional automatic Task DAG entries.
- **Callers:** `coordinator` (`worker` members may not spawn others unless explicitly delegated by the coordinator in metadata — soft-checked via caller role when `actor_member_id` is present).
- **Idempotency:** Supports `client_request_id` (scope: `("swarm_add_member", swarm_id, client_request_id)`).
- **`EventType` emitted (same transaction, exact order):**
  1. `member.added` (one event per newly created member, in index order `1..=k`)
  2. `task.created` (when `auto_create_tasks: true` in `tasks` mode and `task_id` does not yet exist) or `task.updated` (when `task_id` already exists and is assigned `owner_member_id`)
  3. `board.posted` (1 post when `post_mode = "grouped"`, or `k` posts when `post_mode = "per_member"`, only if `post_brief: true`)
- **Error codes:** `INVALID_ARGUMENT`, `SWARM_NOT_FOUND`, `MEMBER_NAME_CONFLICT`, `TASK_ID_CONFLICT`, `INVALID_STATE_TRANSITION`, `SWARM_PAUSED`, `IDEMPOTENCY_CONFLICT`, `INTERNAL_ERROR`.

**Name validation & atomic batch rules:**
- Every name (root `name` and every generated `<base>-1`..`<base>-k`) must match `^[a-z0-9][a-z0-9_-]{0,23}$` (max **24 characters**). For example, if `base` is 22 chars and `n = 12`, `<base>-12` is 25 chars -> returns `INVALID_ARGUMENT` before writing.
- `all` and `system` are forbidden for both root and generated names.
- `coordinator` is forbidden (created once during `swarm_init` with `role = "coordinator"`).
- `n` and `tasks` are mutually exclusive (`INVALID_ARGUMENT` if both supplied).
- `n` must be in `2..=32` (omit `n` for a single member). `tasks` must contain `1..=32` items.
- The entire batch is **all-or-nothing**: if even one `<base>-i` conflicts on `(swarm_id, name)`, the whole batch rolls back and returns `MEMBER_NAME_CONFLICT` with `details.conflicts`.

**Automatic public `brief` posting rules:**
- When `post_brief: true` (default):
  - The server initializes each new member's `last_read_post_seq` to `current_post_seq` **immediately before** posting the `brief`. Thus the `brief` is always counted as **unread** for the newly assigned member.
  - When `post_mode == "grouped"` (default for pool `n` and `tasks`):
    - **Pool `n`:** Posts 1 `kind: "brief"`, `author_name: "coordinator"`, starting with `@<base> <brief>` (listing members `@<base>-1 ... @<base>-n`).
    - **Sharded `tasks`:** Posts 1 `kind: "brief"`, starting with `@<base> <brief>` plus a Markdown mapping table per shard: `| @<base>-i | slice_target | task_id |`.
  - When `post_mode == "per_member"` (or single member): posts 1 separate `kind: "brief"` per member starting with `@<member_name>`.
  - Each shard's full `member.brief` is composed as: `<base_brief>\n\nAssigned slice: <slice_target>\n<brief_suffix>`.
  - The response always includes `wake_targets` listing every newly created member with `reason: "brief_assigned"` so the coordinator can immediately call `delegate_task` or let the Wake Bridge start the corresponding T3 thread.

- **Input JSON Schema:**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": ["swarm_id", "name", "brief"],
  "properties": {
    "swarm_id": { "$ref": "#/$defs/SwarmId" },
    "name": {
      "$ref": "#/$defs/MemberName",
      "not": { "enum": ["all", "system", "coordinator"] },
      "description": "Exact member name in single mode, or <base> prefix in pool/shard mode."
    },
    "role": {
      "type": "string",
      "enum": ["worker", "verifier", "monitor"],
      "default": "worker"
    },
    "brief": { "type": "string", "minLength": 1, "maxLength": 16000 },
    "group_name": {
      "type": ["string", "null"],
      "pattern": "^[a-z0-9][a-z0-9_-]{0,23}$",
      "description": "Optional in single mode; defaults to <base> in pool/shard mode."
    },
    "n": {
      "type": ["integer", "null"],
      "minimum": 2,
      "maximum": 32,
      "description": "Homogeneous pool count generating <base>-1..<base>-n. Mutually exclusive with tasks."
    },
    "tasks": {
      "type": ["array", "null"],
      "minItems": 1,
      "maxItems": 32,
      "description": "Sharded task definitions generating <base>-1..<base>-k. Mutually exclusive with n.",
      "items": {
        "type": "object",
        "additionalProperties": false,
        "required": ["slice_target"],
        "properties": {
          "slice_target": { "type": "string", "minLength": 1, "maxLength": 500 },
          "task_id": { "type": ["string", "null"], "pattern": "^tsk_[a-z0-9][a-z0-9_-]{1,27}$" },
          "title": { "type": ["string", "null"], "minLength": 1, "maxLength": 200 },
          "brief_suffix": { "type": ["string", "null"], "maxLength": 4000 },
          "priority": { "type": "integer", "minimum": 0, "maximum": 100, "default": 50 },
          "workspace_mode": { "$ref": "#/$defs/WorkspaceMode" },
          "provider": { "type": ["string", "null"], "maxLength": 64 },
          "model": { "type": ["string", "null"], "maxLength": 128 },
          "t3_thread_id": { "type": ["string", "null"], "maxLength": 128 },
          "worktree_path": { "type": ["string", "null"], "maxLength": 1024 },
          "branch_name": { "type": ["string", "null"], "maxLength": 255 }
        }
      }
    },
    "auto_create_tasks": {
      "type": "boolean",
      "default": true,
      "description": "In sharded tasks mode, automatically create or assign TaskRecord entries."
    },
    "workspace_mode": { "$ref": "#/$defs/WorkspaceMode" },
    "provider": { "type": ["string", "null"], "maxLength": 64 },
    "model": { "type": ["string", "null"], "maxLength": 128 },
    "t3_thread_id": { "type": ["string", "null"], "maxLength": 128 },
    "worktree_path": { "type": ["string", "null"], "maxLength": 1024 },
    "branch_name": { "type": ["string", "null"], "maxLength": 255 },
    "initial_state": {
      "type": "string",
      "enum": ["active", "waiting"],
      "default": "active"
    },
    "post_brief": { "type": "boolean", "default": true },
    "post_mode": {
      "type": "string",
      "enum": ["grouped", "per_member"],
      "default": "grouped"
    },
    "metadata": { "type": "object", "additionalProperties": true, "default": {} },
    "client_request_id": { "$ref": "#/$defs/ClientRequestId" }
  }
}
```

- **Output JSON Schema:**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "swarm_id",
    "mode",
    "group_name",
    "members",
    "created_tasks",
    "brief_posts",
    "wake_targets",
    "latest_event_seq",
    "idempotent_replay"
  ],
  "properties": {
    "swarm_id": { "$ref": "#/$defs/SwarmId" },
    "mode": { "type": "string", "enum": ["single", "pool", "sharded"] },
    "group_name": { "type": ["string", "null"] },
    "members": { "type": "array", "minItems": 1, "items": { "$ref": "#/$defs/MemberRecord" } },
    "created_tasks": { "type": "array", "items": { "$ref": "#/$defs/TaskRecord" } },
    "brief_posts": { "type": "array", "items": { "$ref": "#/$defs/BoardPostRecord" } },
    "wake_targets": { "type": "array", "items": { "$ref": "#/$defs/WakeTarget" } },
    "latest_event_seq": { "type": "integer", "minimum": 1 },
    "idempotent_replay": { "type": "boolean" }
  }
}
```

- **Example Sharded `tasks` mode call:**

```json
{
  "swarm_id": "swm_01jfk8x9m2ab",
  "name": "spec",
  "role": "worker",
  "brief": "Write technical specification docs for t3-swarm following 00-conventions.md.",
  "workspace_mode": "shared",
  "auto_create_tasks": true,
  "post_brief": true,
  "post_mode": "grouped",
  "tasks": [
    { "slice_target": "docs/spec/01-architecture-and-schema.md", "task_id": "tsk_01", "title": "Spec Architecture & DDL" },
    { "slice_target": "docs/spec/02-mcp-tools-and-api.md", "task_id": "tsk_02", "title": "Spec MCP Tools & API" }
  ],
  "client_request_id": "req-add-spec-shards-001"
}
```

-> Atomically creates 2 members `spec-1` and `spec-2` (both with `group_name: "spec"`), creates/assigns 2 tasks `tsk_01` and `tsk_02`, posts 1 public `brief` tagging `@spec`, and returns 2 `wake_targets` with `reason: "brief_assigned"`.

---

#### Tool 7: `swarm_update_member`

- **Purpose:** Updates member state (`active`, `waiting`, `paused_quota`), provider/model (supports model switching on quota exhaustion), `t3_thread_id` binding, worktree/branch metadata, `group_name`, or `metadata_patch`.
- **Callers:** `coordinator`, the member itself (self-transitioning `active` <-> `waiting` / `paused_quota`), or `@monitor`/UI.
- **Idempotency:** Supports `client_request_id` (scope: `("swarm_update_member", swarm_id, client_request_id)`).
- **`EventType` emitted (in deterministic order, only for fields that actually changed):**
  1. `member.model_switched` (if `provider` or `model` changed)
  2. `member.state_changed` (if `state` changed)
  3. `member.updated` (if `group_name`, `t3_thread_id`, `workspace_mode`, `worktree_path`, `branch_name`, `brief`, or `metadata_patch` changed)
- **Error codes:** `INVALID_ARGUMENT`, `SWARM_NOT_FOUND`, `MEMBER_NOT_FOUND`, `INVALID_STATE_TRANSITION`, `IDEMPOTENCY_CONFLICT`, `INTERNAL_ERROR`.
- **Input JSON Schema:**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": ["swarm_id"],
  "anyOf": [{ "required": ["member_id"] }, { "required": ["name"] }],
  "properties": {
    "swarm_id": { "$ref": "#/$defs/SwarmId" },
    "member_id": { "$ref": "#/$defs/MemberId" },
    "name": { "$ref": "#/$defs/MemberName" },
    "state": {
      "type": "string",
      "enum": ["active", "waiting", "paused_quota"],
      "description": "Cannot set 'killed'; use swarm_kill_member."
    },
    "group_name": { "type": ["string", "null"], "pattern": "^[a-z0-9][a-z0-9_-]{0,23}$" },
    "provider": { "type": ["string", "null"], "maxLength": 64 },
    "model": { "type": ["string", "null"], "maxLength": 128 },
    "t3_thread_id": { "type": ["string", "null"], "maxLength": 128 },
    "workspace_mode": { "$ref": "#/$defs/WorkspaceMode" },
    "worktree_path": { "type": ["string", "null"], "maxLength": 1024 },
    "branch_name": { "type": ["string", "null"], "maxLength": 255 },
    "brief": { "type": ["string", "null"], "maxLength": 16000 },
    "reason": { "type": ["string", "null"], "maxLength": 500 },
    "metadata_patch": { "type": "object", "additionalProperties": true },
    "client_request_id": { "$ref": "#/$defs/ClientRequestId" }
  }
}
```

- **Output JSON Schema:**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": ["member", "emitted_events", "latest_event_seq", "idempotent_replay"],
  "properties": {
    "member": { "$ref": "#/$defs/MemberRecord" },
    "emitted_events": { "type": "array", "items": { "$ref": "#/$defs/EventType" } },
    "latest_event_seq": { "type": "integer", "minimum": 1 },
    "idempotent_replay": { "type": "boolean" }
  }
}
```

- **Business rules:**
  - If the member is currently `state == "killed"` -> reject with `INVALID_STATE_TRANSITION` (`killed` is permanently terminal).
  - If transitioning `state` to `paused_quota` with a `reason`, store `reason` in the `member.state_changed` payload; do not reset `last_read_post_seq`.
  - When switching models out of `paused_quota`, the caller may pass the new `provider`/`model` and `state: "active"` (or `"waiting"`) in one call -> emits `member.model_switched` followed by `member.state_changed`.

---

#### Tool 8: `swarm_kill_member`

- **Purpose:** Permanently retires a single member (by `member_id` or `name`) or an entire group (`group_name`).
- **Callers:** `coordinator` or user via UI/CLI.
- **Idempotency:** Supports `client_request_id` (scope: `("swarm_kill_member", swarm_id, client_request_id)`).
- **`EventType` emitted (in order):**
  1. `member.killed` (for each member actually transitioned to `killed`)
  2. `task.updated` (for each `in_progress` task released when `unassign_incomplete_tasks: true`)
  3. `board.posted` (only when `post_notice: true`, `kind: "system"`)
- **Error codes:** `INVALID_ARGUMENT`, `FORBIDDEN`, `SWARM_NOT_FOUND`, `MEMBER_NOT_FOUND`, `IDEMPOTENCY_CONFLICT`, `INTERNAL_ERROR`.
- **Input JSON Schema:**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": ["swarm_id"],
  "oneOf": [
    { "required": ["member_id"] },
    { "required": ["name"] },
    { "required": ["group_name"] }
  ],
  "properties": {
    "swarm_id": { "$ref": "#/$defs/SwarmId" },
    "member_id": { "$ref": "#/$defs/MemberId" },
    "name": { "$ref": "#/$defs/MemberName" },
    "group_name": { "$ref": "#/$defs/GroupName" },
    "reason": { "type": ["string", "null"], "maxLength": 500 },
    "unassign_incomplete_tasks": { "type": "boolean", "default": true },
    "post_notice": { "type": "boolean", "default": true },
    "client_request_id": { "$ref": "#/$defs/ClientRequestId" }
  }
}
```

- **Output JSON Schema:**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "killed_members",
    "released_task_ids",
    "notice_post",
    "latest_event_seq",
    "idempotent_replay"
  ],
  "properties": {
    "killed_members": { "type": "array", "items": { "$ref": "#/$defs/MemberRecord" } },
    "released_task_ids": { "type": "array", "items": { "$ref": "#/$defs/TaskId" } },
    "notice_post": {
      "oneOf": [{ "$ref": "#/$defs/BoardPostRecord" }, { "type": "null" }]
    },
    "latest_event_seq": { "type": "integer", "minimum": 1 },
    "idempotent_replay": { "type": "boolean" }
  }
}
```

- **Business rules:**
  - Killing a member with `role == "coordinator"` is forbidden (`FORBIDDEN`). To end the swarm, use `swarm_control(action="close")`.
  - If the target member is already `killed`, returns an idempotent success with `killed_members: []` (no duplicate event).
  - When `unassign_incomplete_tasks: true`, tasks owned by killed members with `status` in `in_progress` or `blocked` are reset to `status: "pending"`, `owner_member_id: null`.

---

#### Tool 9: `swarm_status`

- **Purpose:** Provides a fast summary snapshot for Coordinator and `@monitor`: roster, `unread` counts, active tasks, potentially `stalled` members, and bounce budget alert counts.
- **Callers:** Coordinator, `@monitor`, Worker, CLI (`t3-swarm status`).
- **Idempotency:** Read-only.
- **`EventType` emitted:** None.
- **Error codes:** `INVALID_ARGUMENT`, `SWARM_NOT_FOUND`, `INTERNAL_ERROR`.
- **Input JSON Schema:**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": ["swarm_id"],
  "properties": {
    "swarm_id": { "$ref": "#/$defs/SwarmId" },
    "include_killed": { "type": "boolean", "default": false },
    "group_name": { "type": ["string", "null"], "pattern": "^[a-z0-9][a-z0-9_-]{0,23}$" }
  }
}
```

- **Output JSON Schema:**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "swarm_id",
    "status",
    "latest_post_seq",
    "latest_event_seq",
    "members",
    "task_counts_by_status",
    "stalled_member_names",
    "budget_alerts_count"
  ],
  "properties": {
    "swarm_id": { "$ref": "#/$defs/SwarmId" },
    "status": { "$ref": "#/$defs/SwarmStatus" },
    "latest_post_seq": { "type": "integer", "minimum": 0 },
    "latest_event_seq": { "type": "integer", "minimum": 1 },
    "members": {
      "type": "array",
      "items": {
        "type": "object",
        "additionalProperties": false,
        "required": [
          "member_id",
          "name",
          "role",
          "state",
          "group_name",
          "provider",
          "model",
          "t3_thread_id",
          "unread_count",
          "unread_mentions_count",
          "active_task_ids",
          "last_active_at",
          "idle_secs",
          "is_stalled"
        ],
        "properties": {
          "member_id": { "$ref": "#/$defs/MemberId" },
          "name": { "$ref": "#/$defs/MemberName" },
          "role": { "$ref": "#/$defs/MemberRole" },
          "state": { "$ref": "#/$defs/MemberState" },
          "group_name": { "type": ["string", "null"] },
          "provider": { "type": ["string", "null"] },
          "model": { "type": ["string", "null"] },
          "t3_thread_id": { "type": ["string", "null"] },
          "unread_count": { "type": "integer", "minimum": 0 },
          "unread_mentions_count": { "type": "integer", "minimum": 0 },
          "active_task_ids": { "type": "array", "items": { "$ref": "#/$defs/TaskId" } },
          "last_active_at": { "$ref": "#/$defs/TimestampRfc3339" },
          "idle_secs": { "type": "integer", "minimum": 0 },
          "is_stalled": { "type": "boolean" }
        }
      }
    },
    "task_counts_by_status": {
      "type": "object",
      "additionalProperties": false,
      "required": ["pending", "in_progress", "in_review", "blocked", "done", "cancelled"],
      "properties": {
        "pending": { "type": "integer", "minimum": 0 },
        "in_progress": { "type": "integer", "minimum": 0 },
        "in_review": { "type": "integer", "minimum": 0 },
        "blocked": { "type": "integer", "minimum": 0 },
        "done": { "type": "integer", "minimum": 0 },
        "cancelled": { "type": "integer", "minimum": 0 }
      }
    },
    "stalled_member_names": { "type": "array", "items": { "$ref": "#/$defs/MemberName" } },
    "budget_alerts_count": { "type": "integer", "minimum": 0 }
  }
}
```

- **`is_stalled` calculation:** A member is marked `is_stalled: true` when `state == "active"`, not `killed`, and `now - last_active_at >= swarm.config.stale_threshold_secs` (default 180 seconds). Members in `waiting` or `paused_quota` are never marked `is_stalled`.

---

### 3.3 Shared Board Group (2 tools)

#### Tool 10: `swarm_post` — *(Deep Dive)*

- **Purpose:** Posts a public message to the swarm's Shared Board, automatically resolves `@name` / `@group` / `@all`, updates read cursor/`unread`, enforces the **anti-ping-pong bounce budget**, and returns `wake_targets` for the Wake Bridge / Coordinator to wake the right agents.
- **Callers:** `coordinator`, `worker`, `verifier`, `monitor`, or the system on behalf of `user`/`system` (via `POST /api/v1/swarms/:id/control`).
- **Idempotency:** Supports `client_request_id` (scope: `("swarm_post", swarm_id, client_request_id)`).
- **`EventType` emitted (same transaction, exact order):**
  1. `board.posted` (for the main post)
  2. `budget.exceeded` (only when a peer pair exceeds `max_bounce_budget`)
  3. `board.posted` (only when auto-posting a `system` alert tagging `@coordinator` due to exceeded bounce budget or a `paused_quota` target)
- **Error codes:** `INVALID_ARGUMENT`, `SWARM_NOT_FOUND`, `MEMBER_NOT_FOUND`, `TASK_NOT_FOUND`, `SWARM_PAUSED`, `INVALID_STATE_TRANSITION`, `IDEMPOTENCY_CONFLICT`, `INTERNAL_ERROR`.

##### Input JSON Schema

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": ["swarm_id", "kind", "body"],
  "properties": {
    "swarm_id": { "$ref": "#/$defs/SwarmId" },
    "author_member_id": { "type": ["string", "null"], "pattern": "^mem_[a-z0-9]{12}$" },
    "author_name": {
      "type": ["string", "null"],
      "pattern": "^[a-z0-9][a-z0-9_-]{0,23}$",
      "description": "Member name, 'user' (when kind='user'), or 'system' (when kind='system'|'alert')."
    },
    "kind": { "$ref": "#/$defs/PostKind" },
    "body": { "type": "string", "minLength": 1, "maxLength": 32000 },
    "mentions": {
      "type": "array",
      "maxItems": 32,
      "items": { "type": "string", "pattern": "^@?[a-z0-9][a-z0-9_-]{0,23}$" },
      "default": [],
      "description": "Explicit mention tokens merged and deduplicated with @tokens parsed from body."
    },
    "reply_to_seq": { "type": ["integer", "null"], "minimum": 1 },
    "task_id": { "type": ["string", "null"], "pattern": "^tsk_[a-z0-9][a-z0-9_-]{1,27}$" },
    "artifacts": {
      "type": "array",
      "maxItems": 32,
      "items": { "$ref": "#/$defs/BoardArtifact" },
      "default": []
    },
    "metadata": { "type": "object", "additionalProperties": true, "default": {} },
    "client_request_id": { "$ref": "#/$defs/ClientRequestId" }
  }
}
```

##### Output JSON Schema

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "post",
    "resolved_mentions",
    "unresolved_mentions",
    "wake_targets",
    "skipped_targets",
    "suppressed_targets",
    "budget_exceeded",
    "alert_post",
    "latest_event_seq",
    "idempotent_replay"
  ],
  "properties": {
    "post": { "$ref": "#/$defs/BoardPostRecord" },
    "resolved_mentions": { "type": "array", "items": { "type": "string" } },
    "unresolved_mentions": { "type": "array", "items": { "$ref": "#/$defs/UnresolvedMention" } },
    "wake_targets": { "type": "array", "items": { "$ref": "#/$defs/WakeTarget" } },
    "skipped_targets": { "type": "array", "items": { "$ref": "#/$defs/SkippedTarget" } },
    "suppressed_targets": { "type": "array", "items": { "$ref": "#/$defs/SkippedTarget" } },
    "budget_exceeded": {
      "oneOf": [
        { "type": "null" },
        {
          "type": "object",
          "additionalProperties": false,
          "required": [
            "pair",
            "bounce_count",
            "max_bounce_budget",
            "window_secs",
            "window_start_at",
            "escalated_to"
          ],
          "properties": {
            "pair": {
              "type": "array",
              "minItems": 2,
              "maxItems": 2,
              "items": { "$ref": "#/$defs/MemberName" }
            },
            "bounce_count": { "type": "integer", "minimum": 1 },
            "max_bounce_budget": { "type": "integer", "minimum": 1 },
            "window_secs": { "type": "integer", "minimum": 30 },
            "window_start_at": { "$ref": "#/$defs/TimestampRfc3339" },
            "escalated_to": { "$ref": "#/$defs/MemberName" }
          }
        }
      ]
    },
    "alert_post": {
      "oneOf": [{ "$ref": "#/$defs/BoardPostRecord" }, { "type": "null" }]
    },
    "latest_event_seq": { "type": "integer", "minimum": 1 },
    "idempotent_replay": { "type": "boolean" }
  }
}
```

##### Author Validation & Swarm State Rules
- When `kind == "user"` and `author_member_id` is omitted, set `author_name = "user"`, `author_role = "user"`.
- When `kind` is `"system"` or `"alert"` and `author_member_id` is omitted, set `author_name = "system"`, `author_role = "system"`.
- In all other cases, `author_member_id` or `author_name` must be supplied and match an existing non-`killed` member.
- If `swarm.status == "closed"` -> reject with `INVALID_STATE_TRANSITION`.
- If `swarm.status == "paused"` -> allow only `kind` in `["user", "system", "alert"]`; all other kinds return `SWARM_PAUSED` (`423`).

##### `@mention` Parser & Resolution Algorithm
1. **Body preprocessing (avoid false positives):** Strip all fenced code blocks (`` ```...``` ``) and inline code spans (`` `...` ``) before scanning with the regex.
2. **Token extraction:** Apply regex:
   ```text
   (?<![A-Za-z0-9_.-])@([a-z0-9][a-z0-9_-]{0,23})\b
   ```
   (Excludes email addresses like `foo@bar.com` or scoped imports like `@scope/pkg` because of characters before `@` or `/` after the name.) Lowercase all tokens, strip leading `@`, merge with the explicit `mentions` array, and preserve first-seen order (deduplicated).
3. **Resolution precedence:**
   - **(1) `@all`:** Targets every non-`killed` member in the swarm (excluding `self_author`). Default reason: `"all_mention"`.
   - **(2) Exact `member.name`:**
     - Matches a non-`killed` member -> select that member (reason `"direct_mention"`).
     - Matches a `killed` member -> record in `unresolved_mentions` as `{ token, reason: "member_killed" }`.
   - **(3) `member.group_name`:** Targets all non-`killed` members with `group_name == token` (excluding `self_author`). If the group exists but all members are `killed` -> record `{ token, reason: "group_empty" }`. Default reason: `"group_mention"`.
   - **(4) Role fallback (`coordinator`, `verifier`, `monitor`):** If `token` matches neither a direct name nor a group but matches one of these 3 roles -> select live members with `role == token`. Default reason: `"role_mention"`.
   - **(5) Unmatched:** Record in `unresolved_mentions` as `{ token, reason: "not_found" }`.
4. **`reply_to_seq` context:** If `reply_to_seq` points to a valid post by a live member (other than the author) not already in the target list, add that member as a wake candidate with `reason: "reply_to_post"`.
5. **Special rule for `kind == "user"`:** If a `user` post contains no `@mention`, automatically target `coordinator` with `reason: "user_post"`.

##### Read Cursor & `unread` Tracking per Member
- Each member maintains a `last_read_post_seq` cursor (`i64`, initialized to the swarm's `current_post_seq` **immediately before** the `brief` post created during `swarm_add_member`).
- When member `M` publishes a new post with `post_seq = P`:
  - `M.last_read_post_seq` automatically advances to `max(M.last_read_post_seq, P)` and `M.last_active_at = now`.
- **`unread` calculation formula:**
  ```sql
  -- Total unread posts (excluding posts authored by M)
  SELECT COUNT(*) FROM board_posts
  WHERE swarm_id = ?1 AND post_seq > ?2
    AND (author_member_id IS NULL OR author_member_id != ?3);

  -- Unread posts directly or indirectly tagging M
  SELECT COUNT(*) FROM board_posts p
  WHERE p.swarm_id = ?1 AND p.post_seq > ?2
    AND (p.author_member_id IS NULL OR p.author_member_id != ?3)
    AND EXISTS (
      SELECT 1 FROM json_each(p.resolved_member_ids) WHERE value = ?3
    );
  ```

##### Anti-Ping-Pong Bounce Budget Guard
- Purpose: prevents two agents (e.g., `worker-1` <-> `verifier-1`) from entering an infinite Q&A loop that burns token quota.
- **Applicability:** Counts only when **both** endpoints (`author` and direct `target` via `@name` / `reply_to_seq`) are members outside `{coordinator, monitor}` and not pseudo-authors `{user, system}`. `@all` broadcasts do not increment bounce pairs.
- **Unordered pair key:** `pair_key = (min(author.name, target.name), max(author.name, target.name))`.
- **Sliding window:** `window_secs = swarm.config.bounce_window_secs` (default `600s`).
- **Alternating turn count:** Within the same `window_secs`, when direction reverses (`A -> B` then `B -> A`), `bounce_count` increments by `+1`. (Consecutive messages in the same direction `A -> B`, `A -> B` do not increment bounce.)
- **When `bounce_count > swarm.config.max_bounce_budget` (default `6`):**
  1. **Still persists the main post** (`board.posted`) so conversation history is never lost.
  2. **Emits `budget.exceeded`** with `{ pair, bounce_count, max_bounce_budget, window_secs, window_start_at, escalated_to: "coordinator" }`.
  3. **Auto-posts one `system` alert** (`kind: "alert"`, `author_name: "system"`, tagging `@coordinator`, emitting one extra `board.posted`) describing the ping-pong pair and recommending intervention.
  4. **Suppresses peer wake:** Removes `target` from `wake_targets` and places it in `suppressed_targets` with `reason: "budget_exceeded"`.
  5. **Escalates to `coordinator`:** Inserts `coordinator` into `wake_targets` with `reason: "budget_exceeded_escalation"`.
- **Reset mechanism:** When `coordinator` or `user` posts any message mentioning either member of the pair (or calls `swarm_control(action="resume")`), that pair's `bounce_count` resets to `0`.

##### Rules for Building `wake_targets`
Every item in `wake_targets` has exactly 6 canonical fields:
`{ member_id, name, role, t3_thread_id, state, reason }`.

| Target `M` State | Placed Into | Additional Handling |
| --- | --- | --- |
| `M.member_id == author.member_id` | `skipped_targets` (`"self_author"`) | Never self-wake |
| `M.state == "killed"` | `skipped_targets` (`"killed"`) | Also recorded in `unresolved_mentions` if tagged by `@name` |
| Blocked by bounce budget | `suppressed_targets` (`"budget_exceeded"`) | Adds `coordinator` to `wake_targets` (`"budget_exceeded_escalation"`) |
| `M.state == "paused_quota"` | `skipped_targets` (`"paused_quota"`) | Automatically adds `coordinator` to `wake_targets` (`"target_paused_quota"`) so the coordinator can decide on a model switch |
| `M.state == "waiting"` | `wake_targets` (original reason) | Wake immediately via Wake Mode A/B (`03-t3-integration-and-skill.md`) |
| `M.state == "active"` | `wake_targets` (`"mentioned_while_active"` or `"brief_assigned"` for a new brief) | Busy agent: soft wake / queued notification; worker re-reads board before ending its turn |

---

#### Tool 11: `swarm_board_read`

- **Purpose:** Reads Shared Board posts starting after `since_seq`, or reads only `unread` / `@mentions` for a specific member; advances `last_read_post_seq` by default.
- **Callers:** All members (`coordinator`, `worker`, `verifier`, `monitor`), UI, CLI.
- **Idempotency:** Read-mostly; `mark_read: true` only sets `last_read_post_seq = max(current, highest_returned_post_seq)`, making it naturally idempotent.
- **`EventType` emitted:** None.
- **Error codes:** `INVALID_ARGUMENT`, `SWARM_NOT_FOUND`, `MEMBER_NOT_FOUND`, `EVENT_SEQ_OUT_OF_RANGE`, `INTERNAL_ERROR`.
- **Input JSON Schema:**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": ["swarm_id"],
  "properties": {
    "swarm_id": { "$ref": "#/$defs/SwarmId" },
    "reader_member_id": { "type": ["string", "null"], "pattern": "^mem_[a-z0-9]{12}$" },
    "reader_name": { "type": ["string", "null"], "pattern": "^[a-z0-9][a-z0-9_-]{0,23}$" },
    "since_seq": { "type": ["integer", "null"], "minimum": 0 },
    "unread_only": { "type": "boolean", "default": false },
    "mentions_me_only": { "type": "boolean", "default": false },
    "kinds": { "type": "array", "items": { "$ref": "#/$defs/PostKind" } },
    "task_id": { "type": ["string", "null"], "pattern": "^tsk_[a-z0-9][a-z0-9_-]{1,27}$" },
    "limit": { "type": "integer", "minimum": 1, "maximum": 200, "default": 50 },
    "mark_read": { "type": "boolean", "default": true }
  }
}
```

- **Output JSON Schema:**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "swarm_id",
    "posts",
    "latest_post_seq",
    "new_read_cursor",
    "remaining_unread_count",
    "has_more"
  ],
  "properties": {
    "swarm_id": { "$ref": "#/$defs/SwarmId" },
    "posts": { "type": "array", "items": { "$ref": "#/$defs/BoardPostRecord" } },
    "latest_post_seq": { "type": "integer", "minimum": 0 },
    "new_read_cursor": { "type": ["integer", "null"], "minimum": 0 },
    "remaining_unread_count": { "type": "integer", "minimum": 0 },
    "has_more": { "type": "boolean" }
  }
}
```

- **Business rules:**
  - If `unread_only: true` or `mentions_me_only: true`, either `reader_member_id` or `reader_name` must be supplied (`INVALID_ARGUMENT` if missing).
  - If `mark_read: true` and no `reader_*` is supplied, the server skips cursor updates and returns `new_read_cursor: null`.
  - When more than `limit` posts remain (`has_more: true`), `new_read_cursor` advances only to the `post_seq` of the **last post in the current page**, ensuring no unread posts on the next page are skipped.

---

### 3.4 Task List & DAG Group (5 tools)

#### Tool 12: `swarm_task_create`

- **Purpose:** Creates a new task in the swarm's Task List and optionally declares initial `depends_on` edges (atomically cycle-checked).
- **Callers:** `coordinator` or `worker` (when decomposing subtasks).
- **Idempotency:** Supports `client_request_id` (scope: `("swarm_task_create", swarm_id, client_request_id)`).
- **`EventType` emitted (same transaction):**
  1. `task.created`
  2. `task.dep_added` (one event per unique entry in `depends_on`)
- **Error codes:** `INVALID_ARGUMENT`, `SWARM_NOT_FOUND`, `MEMBER_NOT_FOUND`, `TASK_NOT_FOUND`, `TASK_ID_CONFLICT`, `CYCLE_DETECTED`, `SWARM_PAUSED`, `INVALID_STATE_TRANSITION`, `IDEMPOTENCY_CONFLICT`, `INTERNAL_ERROR`.
- **Input JSON Schema:**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": ["swarm_id", "title"],
  "properties": {
    "swarm_id": { "$ref": "#/$defs/SwarmId" },
    "task_id": {
      "type": ["string", "null"],
      "pattern": "^tsk_[a-z0-9][a-z0-9_-]{1,27}$",
      "description": "Optional custom ID; auto-generated as tsk_01, tsk_02... if omitted."
    },
    "title": { "type": "string", "minLength": 1, "maxLength": 200 },
    "description": { "type": "string", "maxLength": 16000, "default": "" },
    "priority": { "type": "integer", "minimum": 0, "maximum": 100, "default": 50 },
    "group_name": { "type": ["string", "null"], "pattern": "^[a-z0-9][a-z0-9_-]{0,23}$" },
    "owner_member_id": { "type": ["string", "null"], "pattern": "^mem_[a-z0-9]{12}$" },
    "owner_name": { "type": ["string", "null"], "pattern": "^[a-z0-9][a-z0-9_-]{0,23}$" },
    "depends_on": {
      "type": "array",
      "maxItems": 64,
      "items": { "$ref": "#/$defs/TaskId" },
      "default": []
    },
    "metadata": { "type": "object", "additionalProperties": true, "default": {} },
    "client_request_id": { "$ref": "#/$defs/ClientRequestId" }
  }
}
```

- **Output JSON Schema:**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": ["task", "added_dependencies", "latest_event_seq", "idempotent_replay"],
  "properties": {
    "task": { "$ref": "#/$defs/TaskRecord" },
    "added_dependencies": { "type": "array", "items": { "$ref": "#/$defs/TaskDepRecord" } },
    "latest_event_seq": { "type": "integer", "minimum": 1 },
    "idempotent_replay": { "type": "boolean" }
  }
}
```

- **Business rules:** Every `task_id` in `depends_on` must already exist and must not equal the newly created `task_id` (self-loops return `CYCLE_DETECTED`).

---

#### Tool 13: `swarm_task_update`

- **Purpose:** Updates status, owner (claim/reassign), priority, description, or `result_summary` of a task; supports optimistic concurrency via `expected_status` and computes `newly_ready_tasks` when a task becomes `done`.
- **Callers:** `coordinator`, `worker` (claiming & completing tasks), `@verifier` (moving `in_review` -> `done` or returning to `in_progress`/`blocked`).
- **Idempotency:** Supports `client_request_id` (scope: `("swarm_task_update", swarm_id, client_request_id)`).
- **`EventType` emitted:** `task.updated` (only emitted when something actually changed).
- **Error codes:** `INVALID_ARGUMENT`, `SWARM_NOT_FOUND`, `TASK_NOT_FOUND`, `MEMBER_NOT_FOUND`, `INVALID_STATE_TRANSITION`, `SWARM_PAUSED`, `IDEMPOTENCY_CONFLICT`, `INTERNAL_ERROR`.

##### Valid `TaskStatus` Transition Matrix

| From Status | Allowed Next Statuses | Notes |
| --- | --- | --- |
| `pending` | `in_progress`, `blocked`, `cancelled` | Entering `in_progress` requires all `depends_on` to be `done` (unless `force: true`) |
| `in_progress` | `pending`, `in_review`, `blocked`, `done`, `cancelled` | Returning to `pending` unassigns / releases claim |
| `in_review` | `in_progress`, `blocked`, `done`, `cancelled` | `@verifier` returns to `in_progress` when rework is needed |
| `blocked` | `pending`, `in_progress`, `cancelled` | Unblocked after resolving the blocker |
| `done` | `in_progress` (only with `force: true`) | Terminal by default |
| `cancelled` | `pending` (only with `force: true`) | Terminal by default |

- **Input JSON Schema:**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": ["swarm_id", "task_id"],
  "properties": {
    "swarm_id": { "$ref": "#/$defs/SwarmId" },
    "task_id": { "$ref": "#/$defs/TaskId" },
    "expected_status": {
      "oneOf": [{ "$ref": "#/$defs/TaskStatus" }, { "type": "null" }],
      "description": "Optimistic concurrency guard; returns INVALID_STATE_TRANSITION if current status differs."
    },
    "status": { "$ref": "#/$defs/TaskStatus" },
    "title": { "type": "string", "minLength": 1, "maxLength": 200 },
    "description": { "type": "string", "maxLength": 16000 },
    "priority": { "type": "integer", "minimum": 0, "maximum": 100 },
    "group_name": { "type": ["string", "null"], "pattern": "^[a-z0-9][a-z0-9_-]{0,23}$" },
    "owner_member_id": { "type": ["string", "null"], "pattern": "^mem_[a-z0-9]{12}$" },
    "owner_name": { "type": ["string", "null"], "pattern": "^[a-z0-9][a-z0-9_-]{0,23}$" },
    "result_summary": { "type": ["string", "null"], "maxLength": 8000 },
    "metadata_patch": { "type": "object", "additionalProperties": true },
    "force": { "type": "boolean", "default": false },
    "client_request_id": { "$ref": "#/$defs/ClientRequestId" }
  }
}
```

- **Output JSON Schema:**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": ["task", "newly_ready_tasks", "latest_event_seq", "idempotent_replay"],
  "properties": {
    "task": { "$ref": "#/$defs/TaskRecord" },
    "newly_ready_tasks": { "type": "array", "items": { "$ref": "#/$defs/TaskRecord" } },
    "latest_event_seq": { "type": "integer", "minimum": 1 },
    "idempotent_replay": { "type": "boolean" }
  }
}
```

- **Business rules:** When `status` transitions to `"done"`, `completed_at = now` and the server returns any downstream `"pending"` tasks whose `depends_on` are now all `"done"` in `newly_ready_tasks`.

---

#### Tool 14: `swarm_task_list`

- **Purpose:** Lists tasks and all DAG dependency edges for a swarm with flexible filtering by `statuses`, `owner`, `group_name`, or `only_ready`.
- **Callers:** Coordinator, Worker, `@verifier`, `@monitor`, MCP App, CLI.
- **Idempotency:** Read-only.
- **`EventType` emitted:** None.
- **Error codes:** `INVALID_ARGUMENT`, `SWARM_NOT_FOUND`, `MEMBER_NOT_FOUND`, `INTERNAL_ERROR`.
- **Input JSON Schema:**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": ["swarm_id"],
  "properties": {
    "swarm_id": { "$ref": "#/$defs/SwarmId" },
    "statuses": { "type": "array", "items": { "$ref": "#/$defs/TaskStatus" } },
    "owner_member_id": { "type": ["string", "null"], "pattern": "^mem_[a-z0-9]{12}$" },
    "owner_name": { "type": ["string", "null"], "pattern": "^[a-z0-9][a-z0-9_-]{0,23}$" },
    "group_name": { "type": ["string", "null"], "pattern": "^[a-z0-9][a-z0-9_-]{0,23}$" },
    "only_ready": { "type": "boolean", "default": false },
    "include_dependencies": { "type": "boolean", "default": true }
  }
}
```

- **Output JSON Schema:**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": ["swarm_id", "tasks", "dependencies", "counts_by_status", "latest_event_seq"],
  "properties": {
    "swarm_id": { "$ref": "#/$defs/SwarmId" },
    "tasks": { "type": "array", "items": { "$ref": "#/$defs/TaskRecord" } },
    "dependencies": { "type": "array", "items": { "$ref": "#/$defs/TaskDepRecord" } },
    "counts_by_status": {
      "type": "object",
      "additionalProperties": false,
      "required": ["pending", "in_progress", "in_review", "blocked", "done", "cancelled"],
      "properties": {
        "pending": { "type": "integer", "minimum": 0 },
        "in_progress": { "type": "integer", "minimum": 0 },
        "in_review": { "type": "integer", "minimum": 0 },
        "blocked": { "type": "integer", "minimum": 0 },
        "done": { "type": "integer", "minimum": 0 },
        "cancelled": { "type": "integer", "minimum": 0 }
      }
    },
    "latest_event_seq": { "type": "integer", "minimum": 1 }
  }
}
```

---

#### Tool 15: `swarm_task_dep`

- **Purpose:** Adds (`add`) or removes (`remove`) a dependency edge where `task_id` depends on `depends_on_task_id` in the Task DAG, performing DFS/Kahn cycle detection before writing.
- **Callers:** `coordinator` (or `worker` when adjusting subtask dependencies).
- **Idempotency:** Supports `client_request_id` (scope: `("swarm_task_dep", swarm_id, client_request_id)`). In addition, adding an existing edge or removing a missing edge is naturally idempotent (`changed: false`, no duplicate event).
- **`EventType` emitted:** `task.dep_added` (when `action == "add"` and `changed == true`) or `task.dep_removed` (when `action == "remove"` and `changed == true`).
- **Error codes:** `INVALID_ARGUMENT`, `SWARM_NOT_FOUND`, `TASK_NOT_FOUND`, `CYCLE_DETECTED`, `SWARM_PAUSED`, `INVALID_STATE_TRANSITION`, `IDEMPOTENCY_CONFLICT`, `INTERNAL_ERROR`.
- **Input JSON Schema:**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": ["swarm_id", "action", "task_id", "depends_on_task_id"],
  "properties": {
    "swarm_id": { "$ref": "#/$defs/SwarmId" },
    "action": { "type": "string", "enum": ["add", "remove"] },
    "task_id": { "$ref": "#/$defs/TaskId", "description": "Downstream task that is blocked by depends_on_task_id." },
    "depends_on_task_id": { "$ref": "#/$defs/TaskId", "description": "Upstream prerequisite task." },
    "client_request_id": { "$ref": "#/$defs/ClientRequestId" }
  }
}
```

- **Output JSON Schema:**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": ["swarm_id", "action", "task_id", "depends_on_task_id", "changed", "task", "latest_event_seq", "idempotent_replay"],
  "properties": {
    "swarm_id": { "$ref": "#/$defs/SwarmId" },
    "action": { "type": "string", "enum": ["add", "remove"] },
    "task_id": { "$ref": "#/$defs/TaskId" },
    "depends_on_task_id": { "$ref": "#/$defs/TaskId" },
    "changed": { "type": "boolean" },
    "task": { "$ref": "#/$defs/TaskRecord" },
    "latest_event_seq": { "type": "integer", "minimum": 1 },
    "idempotent_replay": { "type": "boolean" }
  }
}
```

- **Cycle-prevention algorithm:** Inside an `IMMEDIATE` transaction, reject `task_id == depends_on_task_id` (self-loop). Otherwise, run DFS starting from `depends_on_task_id` traversing backward along `depends_on` edges; if `task_id` is reached, roll back and return `CYCLE_DETECTED` (`422`) with `details.cycle` containing the concrete path (e.g., `["tsk_01", "tsk_02", "tsk_03", "tsk_01"]`).

---

#### Tool 16: `swarm_task_ready`

- **Purpose:** Returns the ready frontier of executable tasks: `status == "pending"` and all `depends_on` tasks in `"done"`.
- **Callers:** Coordinator, Worker (finding the next task to claim via `swarm_task_update` with `expected_status: "pending"`).
- **Idempotency:** Read-only.
- **`EventType` emitted:** None.
- **Error codes:** `INVALID_ARGUMENT`, `SWARM_NOT_FOUND`, `INTERNAL_ERROR`.
- **Input JSON Schema:**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": ["swarm_id"],
  "properties": {
    "swarm_id": { "$ref": "#/$defs/SwarmId" },
    "group_name": { "type": ["string", "null"], "pattern": "^[a-z0-9][a-z0-9_-]{0,23}$" },
    "unassigned_only": { "type": "boolean", "default": true },
    "limit": { "type": "integer", "minimum": 1, "maximum": 100, "default": 20 }
  }
}
```

- **Output JSON Schema:**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": ["swarm_id", "ready_tasks", "latest_event_seq"],
  "properties": {
    "swarm_id": { "$ref": "#/$defs/SwarmId" },
    "ready_tasks": { "type": "array", "items": { "$ref": "#/$defs/TaskRecord" } },
    "latest_event_seq": { "type": "integer", "minimum": 1 }
  }
}
```

- **Deterministic sort order:** `priority DESC, created_at ASC, task_id ASC`.

---

### 3.5 UI / MCP App Group (1 tool)

#### Tool 17: `swarm_open_ui`

- **Purpose:** Opens the interactive `t3-swarm` dashboard directly inside an MCP App frame (on hosts supporting **SEP-1865 `io.modelcontextprotocol/ui`**) via `_meta.ui.resourceUri = "ui://t3-swarm/dashboard"`, while also returning the Preview Panel URL (`http://127.0.0.1:<port>/swarm/<swarm_id>`) and `inline-html` URL for text/browser-only hosts.
- **Callers:** Coordinator (after initializing a swarm or when the user asks for a visual view), user, or the MCP App itself (when switching the focused swarm).
- **Idempotency:** Read-only (no DB writes, no events emitted).
- **`EventType` emitted:** None.
- **Tool descriptor `_meta` (required in `tools/list`):**

```json
{
  "name": "swarm_open_ui",
  "title": "Open t3-swarm Dashboard",
  "description": "Open the interactive t3-swarm dashboard (Board, Roster, Tasks/DAG, and deterministic Graph Replay).",
  "_meta": {
    "ui": {
      "resourceUri": "ui://t3-swarm/dashboard",
      "visibility": ["model", "app"]
    }
  }
}
```

- **Error codes:** `INVALID_ARGUMENT`, `SWARM_NOT_FOUND`, `EVENT_SEQ_OUT_OF_RANGE`, `INTERNAL_ERROR`.
- **Input JSON Schema:**

```json
{
  "type": "object",
  "additionalProperties": false,
  "properties": {
    "swarm_id": {
      "type": ["string", "null"],
      "pattern": "^swm_[a-z0-9]{12}$",
      "description": "Omit to auto-select the most recently updated swarm."
    },
    "initial_tab": {
      "type": "string",
      "enum": ["board", "roster", "tasks", "graph"],
      "default": "board"
    },
    "focus_member": { "type": ["string", "null"], "pattern": "^[a-z0-9][a-z0-9_-]{0,23}$" },
    "focus_task_id": { "type": ["string", "null"], "pattern": "^tsk_[a-z0-9][a-z0-9_-]{1,27}$" },
    "replay_at_seq": { "type": ["integer", "null"], "minimum": 0 }
  }
}
```

- **Output JSON Schema (`structured_content`):**

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "swarm_id",
    "resource_uri",
    "ui_url",
    "inline_html_url",
    "initial_tab",
    "focus_member",
    "focus_task_id",
    "replay_at_seq",
    "latest_event_seq",
    "snapshot"
  ],
  "properties": {
    "swarm_id": { "$ref": "#/$defs/SwarmId" },
    "resource_uri": { "type": "string", "const": "ui://t3-swarm/dashboard" },
    "ui_url": { "type": "string", "format": "uri" },
    "inline_html_url": { "type": "string", "format": "uri" },
    "initial_tab": { "type": "string", "enum": ["board", "roster", "tasks", "graph"] },
    "focus_member": { "type": ["string", "null"] },
    "focus_task_id": { "type": ["string", "null"] },
    "replay_at_seq": { "type": ["integer", "null"], "minimum": 0 },
    "latest_event_seq": { "type": "integer", "minimum": 0 },
    "snapshot": { "type": "object", "additionalProperties": true }
  }
}
```

- **Fallback text (`content[0].text`) for hosts without SEP-1865 support:**
  ```markdown
  ### t3-swarm Dashboard — <title> (`<swarm_id>`)
  - **Status:** `<status>` | **Members:** <active>/<total> active (<paused_quota> quota-paused) | **Tasks:** <done>/<total> done | **Events:** `seq=<latest_event_seq>`
  - **Preview Panel / Browser UI:** http://127.0.0.1:<port>/swarm/<swarm_id>?tab=<initial_tab>
  - **Static Inline HTML (T3 `html_render`):** http://127.0.0.1:<port>/api/v1/swarms/<swarm_id>/inline-html
  - **MCP App Resource:** `ui://t3-swarm/dashboard` (`text/html;profile=mcp-app`)
  ```

---

## 4. MCP Apps Implementation (SEP-1865 `io.modelcontextprotocol/ui`) & Resources in `rmcp`

### 4.1 Negotiating the `io.modelcontextprotocol/ui` Extension

During the MCP `initialize` handshake, the server advertises `tools` and `resources`, along with the SEP-1865 extension when supported by the client (`capabilities.extensions["io.modelcontextprotocol/ui"]`):

```json
{
  "capabilities": {
    "tools": { "listChanged": false },
    "resources": { "subscribe": false, "listChanged": false },
    "extensions": {
      "io.modelcontextprotocol/ui": {
        "mimeTypes": ["text/html;profile=mcp-app"]
      }
    }
  }
}
```

- Hosts **with** `io.modelcontextprotocol/ui` -> render `ui://t3-swarm/dashboard` inside a sandboxed `iframe` (`McpAppFrame`) and push the result of `swarm_open_ui` via JSON-RPC `ui/notifications/tool-result`.
- Hosts **without** `io.modelcontextprotocol/ui` -> display `content[0].text` directly (Markdown fallback containing `http://127.0.0.1:<port>/swarm/<swarm_id>` and `/api/v1/swarms/<swarm_id>/inline-html`).

### 4.2 `_meta.ui.csp` Configuration for `ui://t3-swarm/dashboard`

Because SEP-1865's sandboxed `iframe` is **default-deny** for external network and resource access, `ui://t3-swarm/dashboard` returns a single-file HTML bundle with inline JS/CSS embedded via `rust-embed`, paired with `_meta.ui.csp` opening only the active daemon's loopback origin:

```json
{
  "ui": {
    "csp": {
      "connectDomains": ["http://127.0.0.1:4731", "ws://127.0.0.1:4731"],
      "resourceDomains": ["http://127.0.0.1:4731"],
      "frameDomains": [],
      "baseUriDomains": []
    },
    "prefersBorder": true
  }
}
```

*(Note: port `4731` is dynamically substituted with the runtime `state.bound_port` — including ephemeral fallback ports. If a strict host still blocks `ws://127.0.0.1:<port>` despite `connectDomains`, the MCP App UI automatically degrades to the host `postMessage` RPC bridge invoking `tools/call` (`swarm_get`, `swarm_control`, `swarm_post`, `swarm_task_update`) and `resources/read` (`swarm://<swarm_id>/snapshot`).)*

### 4.3 Canonical MCP Resources

| URI | Kind | MIME Type | Contents |
| --- | --- | --- | --- |
| `ui://t3-swarm/dashboard` | Static resource | `text/html;profile=mcp-app` | Single-file Preact dashboard bundle from `rust-embed` + `_meta.ui.csp` |
| `swarm://list` | Static resource | `application/json` | JSON payload `{ swarms, next_cursor: null, total_matching }` (up to 100 most recent swarms) |
| `swarm://<swarm_id>/snapshot` | Resource template | `application/json` | Full snapshot matching `GET /api/v1/swarms/:id/snapshot` |

### 4.4 Sample Rust `rmcp` Implementation (`crates/t3-swarm-server/src/mcp.rs`)

> Note: Depending on the minor version of `rmcp` (`0.16+`), helper types (`Meta`, `JsonObject`, `RequestContext<RoleServer>`, `ServerInfo`) follow the standard structure shown below.

```rust
use std::sync::Arc;

use axum::Router;
use rmcp::{
    ErrorData as McpError, RoleServer, ServerHandler,
    handler::server::{router::tool::ToolRouter, wrapper::Parameters},
    model::{
        Annotated, CallToolResult, Content, Implementation, ListResourceTemplatesResult,
        ListResourcesResult, ListToolsResult, Meta, PaginatedRequestParam, ProtocolVersion,
        RawResource, RawResourceTemplate, ReadResourceRequestParam, ReadResourceResult,
        ResourceContents, ServerCapabilities, ServerInfo,
    },
    service::RequestContext,
    tool, tool_handler, tool_router,
    transport::streamable_http_server::{
        StreamableHttpService, session::local::LocalSessionManager,
    },
};
use rust_embed::RustEmbed;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use t3_swarm_core::{SwarmError, SwarmRepository, SwarmService};

pub const UI_DASHBOARD_URI: &str = "ui://t3-swarm/dashboard";
pub const UI_MIME_TYPE: &str = "text/html;profile=mcp-app";
pub const SWARM_LIST_URI: &str = "swarm://list";
pub const SWARM_SNAPSHOT_TEMPLATE: &str = "swarm://{swarm_id}/snapshot";

#[derive(RustEmbed)]
#[folder = "../../ui/dist"]
pub struct EmbeddedUiAssets;

#[derive(Clone)]
pub struct SwarmAppState {
    pub service: Arc<SwarmService>,
    pub bound_port: u16,
    pub bearer_token: Arc<str>,
}

#[derive(Clone)]
pub struct SwarmMcpServer {
    state: Arc<SwarmAppState>,
    tool_router: ToolRouter<Self>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct OpenUiParams {
    pub swarm_id: Option<String>,
    #[serde(default = "default_tab")]
    pub initial_tab: String,
    pub focus_member: Option<String>,
    pub focus_task_id: Option<String>,
    pub replay_at_seq: Option<i64>,
}

fn default_tab() -> String {
    "board".to_string()
}

fn ok_json_result<T: Serialize>(summary: String, payload: &T) -> Result<CallToolResult, McpError> {
    let value = serde_json::to_value(payload)
        .map_err(|e| McpError::internal_error(e.to_string(), None))?;
    Ok(CallToolResult {
        content: vec![Content::text(summary)],
        structured_content: Some(value),
        is_error: Some(false),
        meta: None,
    })
}

fn domain_err_result(err: SwarmError) -> CallToolResult {
    let envelope = err.to_error_envelope(); // { "error": { code, message, retryable, details } }
    let text = format!("[{}] {}", err.code(), err.message());
    CallToolResult {
        content: vec![Content::text(text)],
        structured_content: Some(envelope),
        is_error: Some(true),
        meta: None,
    }
}

#[tool_router]
impl SwarmMcpServer {
    pub fn new(state: Arc<SwarmAppState>) -> Self {
        Self {
            state,
            tool_router: Self::tool_router(),
        }
    }

    // 1..16: swarm_init, swarm_update, swarm_get, swarm_list, swarm_control,
    //        swarm_add_member, swarm_update_member, swarm_kill_member, swarm_status,
    //        swarm_post, swarm_board_read,
    //        swarm_task_create, swarm_task_update, swarm_task_list,
    //        swarm_task_dep, swarm_task_ready
    // Each tool delegates directly to self.state.service.<method>(params).await
    // and maps SwarmError -> domain_err_result(err).

    #[tool(
        name = "swarm_open_ui",
        description = "Open the interactive t3-swarm dashboard (Board, Roster, Tasks/DAG, Graph Replay)."
    )]
    async fn swarm_open_ui(
        &self,
        Parameters(params): Parameters<OpenUiParams>,
    ) -> Result<CallToolResult, McpError> {
        let snapshot = match self.state.service.resolve_snapshot_for_ui(params.swarm_id.as_deref()).await {
            Ok(snap) => snap,
            Err(err) => return Ok(domain_err_result(err)),
        };

        let port = self.state.bound_port;
        let sid = snapshot.swarm.swarm_id.as_str();
        let ui_url = format!("http://127.0.0.1:{port}/swarm/{sid}?tab={}", params.initial_tab);
        let inline_html_url = format!("http://127.0.0.1:{port}/api/v1/swarms/{sid}/inline-html");

        let structured = json!({
            "swarm_id": sid,
            "resource_uri": UI_DASHBOARD_URI,
            "ui_url": ui_url,
            "inline_html_url": inline_html_url,
            "initial_tab": params.initial_tab,
            "focus_member": params.focus_member,
            "focus_task_id": params.focus_task_id,
            "replay_at_seq": params.replay_at_seq,
            "latest_event_seq": snapshot.latest_event_seq,
            "snapshot": snapshot
        });

        let fallback_md = format!(
            "### t3-swarm Dashboard — {} (`{}`)\n\
             - **Status:** `{}` | **Members:** {}/{} active ({} quota-paused) | **Tasks:** {}/{} done | **Events:** `seq={}`\n\
             - **Preview Panel / Browser UI:** {}\n\
             - **Static Inline HTML (T3 `html_render`):** {}\n\
             - **MCP App Resource:** `{}` (`{}`)",
            snapshot.swarm.title,
            sid,
            snapshot.swarm.status,
            snapshot.stats.members_active,
            snapshot.stats.members_total,
            snapshot.stats.members_paused_quota,
            snapshot.stats.tasks_done,
            snapshot.stats.tasks_total,
            snapshot.latest_event_seq,
            ui_url,
            inline_html_url,
            UI_DASHBOARD_URI,
            UI_MIME_TYPE,
        );

        Ok(CallToolResult {
            content: vec![Content::text(fallback_md)],
            structured_content: Some(structured),
            is_error: Some(false),
            meta: None,
        })
    }
}

#[tool_handler(router = self.tool_router)]
impl ServerHandler for SwarmMcpServer {
    fn get_info(&self) -> ServerInfo {
        ServerInfo {
            protocol_version: ProtocolVersion::V_2025_11_25,
            capabilities: ServerCapabilities::builder()
                .enable_tools()
                .enable_resources()
                .build(),
            server_info: Implementation {
                name: "t3-swarm".to_string(),
                version: env!("CARGO_PKG_VERSION").to_string(),
                title: Some("t3-swarm Multi-Agent Orchestrator".to_string()),
                website_url: None,
                icons: None,
            },
            instructions: Some(
                "Use swarm_* tools to coordinate multi-agent swarms on a shared board with Task DAG and deterministic event replay. Call swarm_open_ui to display the interactive dashboard."
                    .to_string(),
            ),
        }
    }

    // Override list_tools to attach _meta.ui.resourceUri precisely to swarm_open_ui
    // (independent of whether the #[tool] macro supports the _meta field).
    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParam>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, McpError> {
        let mut tools = self.tool_router.list_all();
        for tool in &mut tools {
            if tool.name == "swarm_open_ui" {
                let mut meta_map = serde_json::Map::new();
                meta_map.insert(
                    "ui".to_string(),
                    json!({
                        "resourceUri": UI_DASHBOARD_URI,
                        "visibility": ["model", "app"]
                    }),
                );
                tool.meta = Some(Meta(meta_map));
            }
        }
        Ok(ListToolsResult {
            tools,
            next_cursor: None,
            meta: None,
        })
    }

    async fn list_resources(
        &self,
        _request: Option<PaginatedRequestParam>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListResourcesResult, McpError> {
        let mut ui_res = RawResource::new(UI_DASHBOARD_URI, "t3-swarm Dashboard");
        ui_res.description = Some("Interactive SEP-1865 MCP App dashboard for t3-swarm".into());
        ui_res.mime_type = Some(UI_MIME_TYPE.into());

        let mut list_res = RawResource::new(SWARM_LIST_URI, "Swarm List");
        list_res.description = Some("JSON list of swarms managed by this daemon".into());
        list_res.mime_type = Some("application/json".into());

        Ok(ListResourcesResult {
            resources: vec![
                Annotated::new(ui_res, None),
                Annotated::new(list_res, None),
            ],
            next_cursor: None,
            meta: None,
        })
    }

    async fn list_resource_templates(
        &self,
        _request: Option<PaginatedRequestParam>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListResourceTemplatesResult, McpError> {
        let mut tpl = RawResourceTemplate::new(SWARM_SNAPSHOT_TEMPLATE, "Swarm Snapshot");
        tpl.description = Some("Full JSON snapshot of a specific swarm".into());
        tpl.mime_type = Some("application/json".into());

        Ok(ListResourceTemplatesResult {
            resource_templates: vec![Annotated::new(tpl, None)],
            next_cursor: None,
            meta: None,
        })
    }

    async fn read_resource(
        &self,
        request: ReadResourceRequestParam,
        _context: RequestContext<RoleServer>,
    ) -> Result<ReadResourceResult, McpError> {
        match request.uri.as_str() {
            UI_DASHBOARD_URI => {
                let asset = EmbeddedUiAssets::get("mcp-app.html")
                    .ok_or_else(|| McpError::internal_error("Embedded mcp-app.html missing", None))?;
                let html = std::str::from_utf8(&asset.data)
                    .map_err(|e| McpError::internal_error(e.to_string(), None))?
                    .to_string();

                let port = self.state.bound_port;
                let mut meta_map = serde_json::Map::new();
                meta_map.insert(
                    "ui".to_string(),
                    json!({
                        "csp": {
                            "connectDomains": [
                                format!("http://127.0.0.1:{port}"),
                                format!("ws://127.0.0.1:{port}")
                            ],
                            "resourceDomains": [format!("http://127.0.0.1:{port}")],
                            "frameDomains": [],
                            "baseUriDomains": []
                        },
                        "prefersBorder": true
                    }),
                );

                Ok(ReadResourceResult {
                    contents: vec![ResourceContents::TextResourceContents {
                        uri: UI_DASHBOARD_URI.to_string(),
                        mime_type: Some(UI_MIME_TYPE.to_string()),
                        text: html,
                        meta: Some(Meta(meta_map)),
                    }],
                })
            }
            SWARM_LIST_URI => {
                let list = self
                    .state
                    .service
                    .list_swarms(Default::default())
                    .await
                    .map_err(|e| McpError::internal_error(e.message(), None))?;
                let json_text = serde_json::to_string_pretty(&list)
                    .map_err(|e| McpError::internal_error(e.to_string(), None))?;
                Ok(ReadResourceResult {
                    contents: vec![ResourceContents::TextResourceContents {
                        uri: SWARM_LIST_URI.to_string(),
                        mime_type: Some("application/json".to_string()),
                        text: json_text,
                        meta: None,
                    }],
                })
            }
            uri if uri.starts_with("swarm://") && uri.ends_with("/snapshot") => {
                let swarm_id = uri
                    .trim_start_matches("swarm://")
                    .trim_end_matches("/snapshot");
                let snap = self
                    .state
                    .service
                    .get_snapshot(swarm_id)
                    .await
                    .map_err(|e| McpError::resource_not_found(e.message(), None))?;
                let json_text = serde_json::to_string(&snap)
                    .map_err(|e| McpError::internal_error(e.to_string(), None))?;
                Ok(ReadResourceResult {
                    contents: vec![ResourceContents::TextResourceContents {
                        uri: uri.to_string(),
                        mime_type: Some("application/json".to_string()),
                        text: json_text,
                        meta: None,
                    }],
                })
            }
            other => Err(McpError::resource_not_found(
                format!("Unknown resource URI: {other}"),
                None,
            )),
        }
    }
}

pub fn mount_mcp_router(state: Arc<SwarmAppState>, base_router: Router) -> Router {
    let factory_state = Arc::clone(&state);
    let mcp_service = StreamableHttpService::new(
        move || Ok(SwarmMcpServer::new(Arc::clone(&factory_state))),
        LocalSessionManager::default().into(),
        Default::default(),
    );
    // Auth middleware enforcing Authorization: Bearer <token> scoped to /mcp
    base_router.nest_service("/mcp", mcp_service)
}
```

### 4.5 Host <-> MCP App Message Flow (`postMessage` JSON-RPC 2.0)

```mermaid
sequenceDiagram
    participant Model as AI Agent (Coordinator)
    participant Host as Host / T3 Code
    participant Daemon as t3-swarm-server (/mcp)
    participant Frame as McpAppFrame (ui://t3-swarm/dashboard)

    Model->>Host: tools/call swarm_open_ui({ swarm_id, initial_tab })
    Host->>Daemon: POST /mcp (tools/call)
    Daemon-->>Host: CallToolResult (fallback Markdown + structuredContent)
    Host->>Daemon: POST /mcp (resources/read "ui://t3-swarm/dashboard")
    Daemon-->>Host: text/html;profile=mcp-app + _meta.ui.csp
    Host->>Frame: Render sandboxed iframe (default-deny + CSP)
    Frame->>Host: ui/initialize (JSON-RPC postMessage)
    Host-->>Frame: ui/initialize result (hostContext, theme)
    Host->>Frame: ui/notifications/tool-result (structuredContent snapshot)
    Frame->>Daemon: WS /api/v1/swarms/:id/ws?since_seq=<latest_event_seq> (live)
    Note over Frame,Daemon: If host CSP blocks loopback WS -> Frame falls back to host tools/call (swarm_get / swarm_control)
```

---
## 5. HTTP REST API & WebSocket Contract

### 5.1 Loopback Security, CORS & Authentication

- **Bind address:** Listens only on `127.0.0.1:<port>` by default (never exposed to LAN).
- **Authentication by endpoint group:**
  1. **`GET /healthz`:** Public loopback (no token required) so `t3-swarm mcp` and health probes can check version.
  2. **`/mcp` (`POST`/`GET`/`DELETE`):** Requires `Authorization: Bearer <token>` matching `daemon.json.token` (constant-time compare).
  3. **Browser / T3 Preview Panel (`GET /`, `GET /swarm/:swarm_id`):** Never exposes `daemon.json.token` in URLs or HTML. When serving `index.html`, the server sets cookie `t3_swarm_session=<hmac_session>; HttpOnly; SameSite=Strict; Path=/` and embeds `<meta name="t3-swarm-csrf" content="<csrf_nonce>">` in the DOM.
  4. **`GET /api/v1/swarms/**`, `GET /api/v1/swarms/:id/inline-html`, `WS /api/v1/swarms/:id/ws`:** Accepts **either** `Authorization: Bearer <token>` **or** a valid `t3_swarm_session` cookie. For cookie-authenticated mutations on `POST /api/v1/swarms/:id/control`, header `X-T3-Swarm-CSRF: <csrf_nonce>` is mandatory to prevent CSRF from other local browser tabs.
- **`Origin` check (DNS Rebinding & CSWSH protection):** Rejects any HTTP/WS request carrying an `Origin` header outside `http://127.0.0.1:<port>` or `http://localhost:<port>` with `403 FORBIDDEN`. (Exception: `McpAppFrame` requests with `Origin: null` are allowed only with a valid token or `?app_ticket=<short_lived_signed_ticket>`, or via the `postMessage` bridge fallback.)
- **All REST errors return JSON `ErrorEnvelope`** (see Sections 1.2 & 1.3) with `Content-Type: application/json; charset=utf-8`.

---

### 5.2 Summary & Details of All 10 HTTP/WebSocket Routes

All routes match [`00-conventions.md`](./00-conventions.md) verbatim:

#### Route 1: `POST / GET / DELETE /mcp`
- Streamable HTTP MCP endpoint (`rmcp::transport::streamable_http_server::StreamableHttpService`). Serves all 17 MCP tools, `ui://t3-swarm/dashboard`, `swarm://list`, and `swarm://<swarm_id>/snapshot`.

#### Route 2: `GET /` and Route 3: `GET /swarm/:swarm_id`
- Serves the SPA from `rust-embed` (`ui/dist/index.html`) with `Cache-Control: no-store`, cookie `t3_swarm_session`, and `<meta name="t3-swarm-csrf" content="...">`.
- `GET /` shows the swarm list / auto-selects the most recently updated swarm; `GET /swarm/:swarm_id` opens that swarm directly (supports `?tab=board|roster|tasks|graph&seq=<n>`).

#### Route 4: `GET /healthz`
- **HTTP Status:** `200 OK`
- **Response Schema:**
```json
{
  "ok": true,
  "service": "t3-swarm",
  "version": "1.0.0",
  "pid": 12345,
  "port": 4731,
  "uptime_secs": 842,
  "db_ok": true,
  "active_swarms": 2,
  "ws_connections": 3
}
```

#### Route 5: `GET /api/v1/swarms`
- **Query Params:**
  - `status` (optional, repeated or comma-separated, e.g., `?status=active,paused`)
  - `repo_root` (optional)
  - `limit` (`1..=100`, default `20`)
  - `cursor` (optional base64url keyset cursor)
- **HTTP Status:** `200 OK` | `400 INVALID_ARGUMENT` | `401 UNAUTHORIZED`
- **Response Schema:** Identical to `swarm_list` output (`swarms` is an array of `$defs/SwarmSummary`):
```json
{
  "type": "object",
  "additionalProperties": false,
  "required": ["swarms", "next_cursor", "total_matching"],
  "properties": {
    "swarms": { "type": "array", "items": { "$ref": "#/$defs/SwarmSummary" } },
    "next_cursor": { "type": ["string", "null"] },
    "total_matching": { "type": "integer", "minimum": 0 }
  }
}
```

#### Route 6: `GET /api/v1/swarms/:id/snapshot`
- **Query Params:**
  - `include_killed` (`boolean`, default `true`)
  - `posts_limit` (`0..=2000`, default `500`; `0` omits posts)
- **HTTP Status:** `200 OK` | `401 UNAUTHORIZED` | `404 SWARM_NOT_FOUND`
- **Response Schema:**
```json
{
  "swarm": { "type": "object", "description": "$defs/SwarmDetail" },
  "stats": { "type": "object", "description": "$defs/SwarmStats" },
  "members": { "type": "array", "description": "MemberRecord[]" },
  "posts": { "type": "array", "description": "BoardPostRecord[] ordered by post_seq ASC" },
  "tasks": { "type": "array", "description": "TaskRecord[]" },
  "dependencies": { "type": "array", "description": "TaskDepRecord[]" },
  "latest_event_seq": 42,
  "generated_at": "2026-12-28T15:30:00Z"
}
```

#### Route 7: `GET /api/v1/swarms/:id/events?since_seq=<n>`
- **Query Params:**
  - `since_seq` (`integer >= 0`, default `0`): returns events with `event_seq > since_seq`.
  - `to_seq` (optional `integer >= since_seq`): upper bound for replay windows.
  - `limit` (`1..=2000`, default `500`).
- **HTTP Status:** `200 OK` | `400 EVENT_SEQ_OUT_OF_RANGE` | `401 UNAUTHORIZED` | `404 SWARM_NOT_FOUND`
- **Response Schema:**
```json
{
  "swarm_id": "swm_01jfk8x9m2ab",
  "since_seq": 40,
  "events": [
    {
      "event_seq": 41,
      "swarm_id": "swm_01jfk8x9m2ab",
      "event_type": "task.updated",
      "actor_member_id": "mem_01jfk8y22bbb",
      "actor_name": "spec-2",
      "occurred_at": "2026-12-28T15:31:05Z",
      "payload": {
        "task_id": "tsk_02",
        "changed_fields": ["status", "result_summary", "completed_at"],
        "previous": { "status": "in_progress", "result_summary": null, "completed_at": null },
        "patch": { "status": "done", "result_summary": "Completed 02-mcp-tools-and-api.md", "completed_at": "2026-12-28T15:31:05Z" },
        "newly_ready_task_ids": ["tsk_05"]
      }
    }
  ],
  "latest_event_seq": 42,
  "has_more": true
}
```
*(See Section 6 for full payload schemas of all 17 events.)*

#### Route 8: `POST /api/v1/swarms/:id/control`
- **Purpose:** Single entrypoint for all user-initiated control actions from the Dashboard UI / Preview Panel / CLI: `pause`, `resume`, `close`, `user_post`, `kill_member`, `switch_model`.
- **Headers:** `Content-Type: application/json`, plus (`Authorization: Bearer <token>` OR cookie `t3_swarm_session` + `X-T3-Swarm-CSRF`).
- **Idempotency:** Supports `client_request_id` (scope: `("http_control", swarm_id, client_request_id)`).
- **HTTP Status:** `200 OK` | `400 INVALID_ARGUMENT` | `401 UNAUTHORIZED` | `403 FORBIDDEN` | `404 SWARM_NOT_FOUND` / `MEMBER_NOT_FOUND` | `409 INVALID_STATE_TRANSITION` / `IDEMPOTENCY_CONFLICT` | `500 INTERNAL_ERROR`
- **Request Body JSON Schema (discriminated union by `action`):**

```json
{
  "type": "object",
  "required": ["action"],
  "oneOf": [
    {
      "additionalProperties": false,
      "required": ["action"],
      "properties": {
        "action": { "const": "pause" },
        "reason": { "type": ["string", "null"], "maxLength": 1000 },
        "client_request_id": { "$ref": "#/$defs/ClientRequestId" }
      }
    },
    {
      "additionalProperties": false,
      "required": ["action"],
      "properties": {
        "action": { "const": "resume" },
        "reason": { "type": ["string", "null"], "maxLength": 1000 },
        "client_request_id": { "$ref": "#/$defs/ClientRequestId" }
      }
    },
    {
      "additionalProperties": false,
      "required": ["action"],
      "properties": {
        "action": { "const": "close" },
        "final_status": { "type": "string", "enum": ["closed", "completed"], "default": "closed" },
        "reason": { "type": ["string", "null"], "maxLength": 1000 },
        "kill_remaining_members": { "type": "boolean", "default": true },
        "client_request_id": { "$ref": "#/$defs/ClientRequestId" }
      }
    },
    {
      "additionalProperties": false,
      "required": ["action", "body"],
      "properties": {
        "action": { "const": "user_post" },
        "body": { "type": "string", "minLength": 1, "maxLength": 32000 },
        "mentions": { "type": "array", "items": { "type": "string" }, "default": [] },
        "reply_to_seq": { "type": ["integer", "null"], "minimum": 1 },
        "task_id": { "type": ["string", "null"], "pattern": "^tsk_[a-z0-9][a-z0-9_-]{1,27}$" },
        "client_request_id": { "$ref": "#/$defs/ClientRequestId" }
      }
    },
    {
      "additionalProperties": false,
      "required": ["action"],
      "anyOf": [{ "required": ["member_id"] }, { "required": ["name"] }],
      "properties": {
        "action": { "const": "kill_member" },
        "member_id": { "$ref": "#/$defs/MemberId" },
        "name": { "$ref": "#/$defs/MemberName" },
        "reason": { "type": ["string", "null"], "maxLength": 500 },
        "unassign_incomplete_tasks": { "type": "boolean", "default": true },
        "client_request_id": { "$ref": "#/$defs/ClientRequestId" }
      }
    },
    {
      "additionalProperties": false,
      "required": ["action", "model"],
      "anyOf": [{ "required": ["member_id"] }, { "required": ["name"] }],
      "properties": {
        "action": { "const": "switch_model" },
        "member_id": { "$ref": "#/$defs/MemberId" },
        "name": { "$ref": "#/$defs/MemberName" },
        "provider": { "type": ["string", "null"], "maxLength": 64 },
        "model": { "type": "string", "minLength": 1, "maxLength": 128 },
        "resume_from_quota": { "type": "boolean", "default": true },
        "reason": { "type": ["string", "null"], "maxLength": 500 },
        "client_request_id": { "$ref": "#/$defs/ClientRequestId" }
      }
    }
  ]
}
```

- **Response Body (`200 OK`):**
```json
{
  "ok": true,
  "swarm_id": "swm_01jfk8x9m2ab",
  "action": "switch_model",
  "emitted_events": ["member.model_switched", "member.state_changed"],
  "latest_event_seq": 44,
  "post": null,
  "wake_targets": [
    {
      "member_id": "mem_01jfk8y22ccc",
      "name": "worker-1",
      "role": "worker",
      "t3_thread_id": "thr_abc123",
      "state": "waiting",
      "reason": "swarm_resumed"
    }
  ],
  "idempotent_replay": false
}
```

#### Route 9: `GET /api/v1/swarms/:id/inline-html`
- **Purpose:** Exports a self-contained static HTML snapshot (inline CSS + SVG topology & DAG diagrams + board/tasks tables, **no** external scripts or network calls) directly compatible with T3 Code's `html_render` / `html_preview` tools.
- **Query Params:**
  - `seq` (optional `integer >= 0`): renders snapshot at the specified `event_seq` (for embedding a static replay checkpoint).
  - `theme` (`dark` | `light`, default `dark`).
- **Response Headers:** `Content-Type: text/html; charset=utf-8`, `Content-Security-Policy: default-src 'none'; style-src 'unsafe-inline'; img-src data:;`, `Cache-Control: no-store`.
- **HTTP Status:** `200 OK` | `400 EVENT_SEQ_OUT_OF_RANGE` | `401 UNAUTHORIZED` | `404 SWARM_NOT_FOUND`

#### Route 10: `WS /api/v1/swarms/:id/ws?since_seq=<n>`
- Specified in detail in Section 5.3.

---

### 5.3 WebSocket Realtime Stream Specification (`WS /api/v1/swarms/:id/ws?since_seq=<n>`)

#### Subscribe-Before-Query Algorithm (prevents lost/duplicate events on connect)
1. Authenticate bearer token or session cookie + validate `Origin`.
2. Verify `swarm_id` exists and `since_seq >= 0` (return HTTP `404` / `400` before upgrade if invalid).
3. Subscribe `rx = broadcast_tx.subscribe()` **BEFORE** querying SQLite.
4. Query historical events from SQLite with `WHERE swarm_id = ? AND event_seq > since_seq ORDER BY event_seq ASC LIMIT 2000`.
5. Send `hello`, then stream historical events (paginating until exhausted if `> 2000`), set `synced_seq = max_sent_seq`, then send `catchup_complete`.
6. Transition into the live loop reading from `rx`:
   - Ignore any event with `event_seq <= synced_seq` (deduplicates the overlap window).
   - If `event.event_seq > synced_seq + 1` (sequence gap detected) -> emit `resync_required` with `{ expected_seq: synced_seq + 1, actual_seq: event.event_seq }` so the client calls `GET /api/v1/swarms/:id/events?since_seq=<synced_seq>`.
   - If `rx.recv()` returns `RecvError::Lagged(dropped)` -> emit `resync_required` with `{ expected_seq: synced_seq + 1, dropped_count: dropped }`.

#### Heartbeat & Ping/Pong
- **Server -> Client (every `25s`):** Sends an RFC 6455 `Ping` frame. If no `Pong` (or app frame) arrives within `10s`, closes the connection with close code `4008` (`HeartbeatTimeout`).
- **App-level JSON Ping/Pong:** Clients (especially inside webviews/iframes without control-frame access) send `{ "type": "ping", "ts": 1766935800000 }`, and the server replies immediately with `{ "type": "pong", "ts": 1766935800000, "latest_event_seq": 42 }`.

#### Wire Frame Definitions (TypeScript)

```ts
export interface WsHelloFrame {
  type: "hello";
  swarm_id: string;
  server_version: string;
  since_seq: number;
  latest_event_seq: number;
  heartbeat_interval_secs: number;
}

export interface WsEventFrame {
  type: "event";
  event: SwarmEvent; // EventEnvelope<Payload> — see Section 6
}

export interface WsCatchupCompleteFrame {
  type: "catchup_complete";
  synced_seq: number;
  replayed_count: number;
}

export interface WsPongFrame {
  type: "pong";
  ts: number;
  latest_event_seq: number;
}

export interface WsResyncRequiredFrame {
  type: "resync_required";
  expected_seq: number;
  actual_seq: number | null;
  dropped_count: number;
  recovery_url: string; // /api/v1/swarms/:id/events?since_seq=<expected_seq - 1>
}

export interface WsErrorFrame {
  type: "error";
  code: string;
  message: string;
  fatal: boolean;
}

export type WsServerFrame =
  | WsHelloFrame
  | WsEventFrame
  | WsCatchupCompleteFrame
  | WsPongFrame
  | WsResyncRequiredFrame
  | WsErrorFrame;

export type WsClientFrame =
  | { type: "ping"; ts: number }
  | { type: "ack"; last_event_seq: number };
```

#### Client Reconnect Strategy
- Track monotonically increasing `last_seen_event_seq` (accept only `event_seq == last_seen_event_seq + 1`).
- On disconnect, apply exponential backoff with jitter: `500ms -> 1s -> 2s -> 4s -> 8s -> 15s (max)`, reconnecting to `WS /api/v1/swarms/:id/ws?since_seq=<last_seen_event_seq>`.
- On `resync_required` or any sequence gap, pause applying the live buffer, paginate `GET /api/v1/swarms/:id/events?since_seq=<last_seen_event_seq>` until `has_more: false`, then drain the buffer.

#### WebSocket Close Codes Table
| Code | Name | Meaning | Client Should Reconnect? |
| :---: | --- | --- | :---: |
| `1000` | Normal Closure | Client closed cleanly on tab/swarm switch | No |
| `1001` | Going Away | Daemon shutting down / restarting | Yes (backoff) |
| `4000` | `InvalidMessage` | Client sent invalid JSON | No |
| `4001` | `Unauthorized` | Missing or expired token/session | Refresh session then retry |
| `4004` | `SwarmNotFound` | Swarm does not exist | No |
| `4008` | `HeartbeatTimeout` | No ping response within `10s` | Yes |
| `4009` | `SlowConsumer` | `broadcast` buffer overflowed repeatedly | Yes (catch up via REST first) |

---

## 6. Full JSON Wire Schema for ALL 17 `EventType` Values (Deterministic Graph Replay)

### 6.1 Standard `EventEnvelope` & Replay Invariants

Every event persisted in SQLite `events` and delivered over `GET /events` or `WS /ws` shares this immutable outer envelope:

```json
{
  "type": "object",
  "additionalProperties": false,
  "required": [
    "event_seq",
    "swarm_id",
    "event_type",
    "actor_member_id",
    "actor_name",
    "occurred_at",
    "payload"
  ],
  "properties": {
    "event_seq": { "type": "integer", "minimum": 1 },
    "swarm_id": { "$ref": "#/$defs/SwarmId" },
    "event_type": { "$ref": "#/$defs/EventType" },
    "actor_member_id": { "type": ["string", "null"], "pattern": "^mem_[a-z0-9]{12}$" },
    "actor_name": { "type": "string", "minLength": 1, "maxLength": 64 },
    "occurred_at": { "$ref": "#/$defs/TimestampRfc3339" },
    "payload": { "type": "object" }
  }
}
```

**Deterministic Graph Replay invariants:**
1. `event_seq` strictly increases monotonically (`1, 2, 3, ...`) per swarm — it is the **sole authoritative clock** (never order replay by `occurred_at`).
2. `reduce(empty_state, events[1..=k]) == snapshot_at(k)` for every `k` (the UI, `inline-html?seq=k`, and backend produce logically identical results).
3. Every state-mutating event (`swarm.updated`, `member.updated`, `member.state_changed`, `member.model_switched`, `task.updated`) carries both `previous` and `patch` (or a record snapshot) so the frontend can scrub **forward or backward** (`k -> k-1` and `k -> k+1`) in `O(1)` per step without rebuilding from scratch.

---

### 6.2 Payload Schema & JSON Examples for Each of the 17 `EventType` Values

#### 1. `swarm.created`
- **Emitted by:** `swarm_init`
- **Reducer effect:** Initializes `state.swarm` from `payload.swarm`, sets `latest_event_seq = event_seq`.
- **Payload Schema:**
  ```json
  {
    "type": "object",
    "additionalProperties": false,
    "required": ["swarm"],
    "properties": { "swarm": { "$ref": "#/$defs/SwarmDetail" } }
  }
  ```
- **Example:**
  ```json
  {
    "event_seq": 1,
    "swarm_id": "swm_01jfk8x9m2ab",
    "event_type": "swarm.created",
    "actor_member_id": "mem_01jfk8x9c001",
    "actor_name": "coordinator",
    "occurred_at": "2026-12-28T15:20:00Z",
    "payload": {
      "swarm": {
        "swarm_id": "swm_01jfk8x9m2ab",
        "title": "t3-swarm Spec Sprint",
        "goal": "Write complete modular specs for t3-swarm.",
        "status": "active",
        "repo_root": "C:/repo/t3-swarm",
        "base_branch": "main",
        "coordinator_member_id": "mem_01jfk8x9c001",
        "groups": [],
        "config": {
          "max_bounce_budget": 6,
          "bounce_window_secs": 600,
          "stale_threshold_secs": 180,
          "auto_monitor_enabled": true,
          "default_workspace_mode": "shared"
        },
        "metadata": {},
        "latest_post_seq": 0,
        "latest_event_seq": 1,
        "created_at": "2026-12-28T15:20:00Z",
        "updated_at": "2026-12-28T15:20:00Z",
        "closed_at": null
      }
    }
  }
  ```

#### 2. `swarm.updated`
- **Emitted by:** `swarm_update`
- **Reducer effect:** Applies `payload.patch` (forward) or `payload.previous` (backward) to `state.swarm`.
- **Payload Schema:**
  ```json
  {
    "type": "object",
    "additionalProperties": false,
    "required": ["changed_fields", "previous", "patch"],
    "properties": {
      "changed_fields": { "type": "array", "minItems": 1, "items": { "type": "string" } },
      "previous": { "type": "object", "additionalProperties": true },
      "patch": { "type": "object", "additionalProperties": true }
    }
  }
  ```
- **Example:**
  ```json
  {
    "changed_fields": ["config", "title"],
    "previous": { "title": "t3-swarm Spec Sprint", "config": { "max_bounce_budget": 6 } },
    "patch": { "title": "t3-swarm Spec Sprint v1", "config": { "max_bounce_budget": 4 } }
  }
  ```

#### 3. `swarm.paused`
- **Emitted by:** `swarm_control(action="pause")`, `POST /control(action="pause")`
- **Reducer effect:** Sets `state.swarm.status` -> `"paused"` (backward -> `previous_status`).
- **Payload Schema:**
  ```json
  {
    "type": "object",
    "additionalProperties": false,
    "required": ["previous_status", "reason"],
    "properties": {
      "previous_status": { "$ref": "#/$defs/SwarmStatus" },
      "reason": { "type": ["string", "null"] }
    }
  }
  ```
- **Example:** `{ "previous_status": "active", "reason": "Waiting for user approval on schema contract." }`

#### 4. `swarm.resumed`
- **Emitted by:** `swarm_control(action="resume")`, `POST /control(action="resume")`
- **Reducer effect:** Sets `state.swarm.status` -> `"active"` (backward -> `"paused"`).
- **Payload Schema:**
  ```json
  {
    "type": "object",
    "additionalProperties": false,
    "required": ["previous_status", "reason", "reset_bounce_pairs"],
    "properties": {
      "previous_status": { "$ref": "#/$defs/SwarmStatus" },
      "reason": { "type": ["string", "null"] },
      "reset_bounce_pairs": { "type": "integer", "minimum": 0 }
    }
  }
  ```
- **Example:** `{ "previous_status": "paused", "reason": "Contract approved, resume shards.", "reset_bounce_pairs": 1 }`

#### 5. `swarm.closed`
- **Emitted by:** `swarm_control(action="close")`, `POST /control(action="close")`
- **Reducer effect:** Sets `state.swarm.status = final_status` (`"closed"` or `"completed"`), `closed_at = occurred_at`.
- **Payload Schema:**
  ```json
  {
    "type": "object",
    "additionalProperties": false,
    "required": ["previous_status", "final_status", "reason", "killed_member_ids"],
    "properties": {
      "previous_status": { "$ref": "#/$defs/SwarmStatus" },
      "final_status": { "type": "string", "enum": ["closed", "completed"] },
      "reason": { "type": ["string", "null"] },
      "killed_member_ids": { "type": "array", "items": { "$ref": "#/$defs/MemberId" } }
    }
  }
  ```
- **Example:** `{ "previous_status": "active", "final_status": "completed", "reason": "All specs verified.", "killed_member_ids": ["mem_01jfk8y22aaa", "mem_01jfk8y22bbb"] }`

#### 6. `member.added`
- **Emitted by:** `swarm_init` (for `coordinator`), `swarm_add_member`
- **Reducer effect:** Inserts `payload.member` into `state.members[member_id]` (renders a new node on Graph Visualize; backward -> removes node).
- **Payload Schema:**
  ```json
  {
    "type": "object",
    "additionalProperties": false,
    "required": ["member", "spawn_mode"],
    "properties": {
      "member": { "$ref": "#/$defs/MemberRecord" },
      "spawn_mode": { "type": "string", "enum": ["init", "single", "pool", "sharded"] },
      "slice_target": { "type": ["string", "null"] }
    }
  }
  ```
- **Example:**
  ```json
  {
    "member": {
      "member_id": "mem_01jfk8y22bbb",
      "swarm_id": "swm_01jfk8x9m2ab",
      "name": "spec-2",
      "role": "worker",
      "state": "active",
      "group_name": "spec",
      "provider": "antigravity",
      "model": "gemini-pro-orchestrator-neon",
      "t3_thread_id": "thr_spec_02",
      "workspace_mode": "shared",
      "worktree_path": null,
      "branch_name": null,
      "last_read_post_seq": 1,
      "unread_count": 0,
      "brief": "Write docs/spec/02-mcp-tools-and-api.md",
      "metadata": {},
      "created_at": "2026-12-28T15:21:00Z",
      "updated_at": "2026-12-28T15:21:00Z",
      "last_active_at": "2026-12-28T15:21:00Z",
      "killed_at": null
    },
    "spawn_mode": "sharded",
    "slice_target": "docs/spec/02-mcp-tools-and-api.md"
  }
  ```

#### 7. `member.updated`
- **Emitted by:** `swarm_update_member` (when metadata/workspace/thread fields other than `state` and `provider`/`model` change).
- **Reducer effect:** Merges `payload.patch` (forward) or `payload.previous` (backward) into `state.members[member_id]`.
- **Payload Schema:**
  ```json
  {
    "type": "object",
    "additionalProperties": false,
    "required": ["member_id", "name", "changed_fields", "previous", "patch"],
    "properties": {
      "member_id": { "$ref": "#/$defs/MemberId" },
      "name": { "$ref": "#/$defs/MemberName" },
      "changed_fields": { "type": "array", "minItems": 1, "items": { "type": "string" } },
      "previous": { "type": "object", "additionalProperties": true },
      "patch": { "type": "object", "additionalProperties": true }
    }
  }
  ```
- **Example:**
  ```json
  {
    "member_id": "mem_01jfk8y22bbb",
    "name": "spec-2",
    "changed_fields": ["t3_thread_id", "worktree_path"],
    "previous": { "t3_thread_id": null, "worktree_path": null },
    "patch": { "t3_thread_id": "thr_spec_02", "worktree_path": "C:/wt/spec-2" }
  }
  ```

#### 8. `member.state_changed`
- **Emitted by:** `swarm_update_member`, `POST /control(action="switch_model", resume_from_quota=true)`
- **Reducer effect:** Updates `state.members[member_id].state = next_state` (backward -> `previous_state`).
- **Payload Schema:**
  ```json
  {
    "type": "object",
    "additionalProperties": false,
    "required": ["member_id", "name", "previous_state", "next_state", "reason"],
    "properties": {
      "member_id": { "$ref": "#/$defs/MemberId" },
      "name": { "$ref": "#/$defs/MemberName" },
      "previous_state": { "$ref": "#/$defs/MemberState" },
      "next_state": { "$ref": "#/$defs/MemberState" },
      "reason": { "type": ["string", "null"] }
    }
  }
  ```
- **Example:** `{ "member_id": "mem_01jfk8y22ccc", "name": "worker-1", "previous_state": "active", "next_state": "paused_quota", "reason": "HTTP 429 rate limit exhausted." }`

#### 9. `member.model_switched`
- **Emitted by:** `swarm_update_member`, `POST /control(action="switch_model")`
- **Reducer effect:** Updates `provider` & `model` on `state.members[member_id]` (renders a model-switch badge on the timeline/node).
- **Payload Schema:**
  ```json
  {
    "type": "object",
    "additionalProperties": false,
    "required": ["member_id", "name", "previous_provider", "previous_model", "next_provider", "next_model", "reason"],
    "properties": {
      "member_id": { "$ref": "#/$defs/MemberId" },
      "name": { "$ref": "#/$defs/MemberName" },
      "previous_provider": { "type": ["string", "null"] },
      "previous_model": { "type": ["string", "null"] },
      "next_provider": { "type": ["string", "null"] },
      "next_model": { "type": ["string", "null"] },
      "reason": { "type": ["string", "null"] }
    }
  }
  ```
- **Example:**
  ```json
  {
    "member_id": "mem_01jfk8y22ccc",
    "name": "worker-1",
    "previous_provider": "anthropic",
    "previous_model": "claude-opus-4-6",
    "next_provider": "openai",
    "next_model": "gpt-5.3-codex",
    "reason": "Quota paused; switched by user via UI."
  }
  ```

#### 10. `member.killed`
- **Emitted by:** `swarm_kill_member`, `swarm_control(action="close")`, `POST /control(action="kill_member"|"close")`
- **Reducer effect:** Sets `state.members[member_id].state = "killed"`, `killed_at = occurred_at` (backward -> `previous_state`, `killed_at = null`).
- **Payload Schema:**
  ```json
  {
    "type": "object",
    "additionalProperties": false,
    "required": ["member_id", "name", "previous_state", "reason", "released_task_ids"],
    "properties": {
      "member_id": { "$ref": "#/$defs/MemberId" },
      "name": { "$ref": "#/$defs/MemberName" },
      "previous_state": { "$ref": "#/$defs/MemberState" },
      "reason": { "type": ["string", "null"] },
      "released_task_ids": { "type": "array", "items": { "$ref": "#/$defs/TaskId" } }
    }
  }
  ```
- **Example:** `{ "member_id": "mem_01jfk8y22ddd", "name": "worker-2", "previous_state": "waiting", "reason": "Shard completed.", "released_task_ids": [] }`

#### 11. `board.posted`
- **Emitted by:** `swarm_init` (if `initial_brief` is set), `swarm_add_member` (auto-brief), `swarm_post`, `swarm_control`, `swarm_kill_member`, `POST /control(action="user_post")`, and system auto-alerts.
- **Reducer effect:** Appends `payload.post` to `state.posts` and triggers a message-pulse animation on each `author -> target` edge in Graph Replay (backward -> pops post by `post_seq`).
- **Payload Schema:**
  ```json
  {
    "type": "object",
    "additionalProperties": false,
    "required": ["post", "wake_target_ids", "suppressed_target_ids"],
    "properties": {
      "post": { "$ref": "#/$defs/BoardPostRecord" },
      "wake_target_ids": { "type": "array", "items": { "$ref": "#/$defs/MemberId" } },
      "suppressed_target_ids": { "type": "array", "items": { "$ref": "#/$defs/MemberId" } }
    }
  }
  ```
- **Example:**
  ```json
  {
    "post": {
      "post_seq": 5,
      "swarm_id": "swm_01jfk8x9m2ab",
      "author_member_id": "mem_01jfk8y22bbb",
      "author_name": "spec-2",
      "author_role": "worker",
      "kind": "review",
      "body": "@verifier Please check docs/spec/02-mcp-tools-and-api.md against 00-conventions.md.",
      "mentions": ["verifier"],
      "resolved_member_ids": ["mem_01jfk8y22ver"],
      "reply_to_seq": 2,
      "task_id": "tsk_02",
      "artifacts": [{ "kind": "file", "path_or_url": "docs/spec/02-mcp-tools-and-api.md", "label": "Spec 02", "sha256": null }],
      "metadata": {},
      "created_at": "2026-12-28T15:29:00Z"
    },
    "wake_target_ids": ["mem_01jfk8y22ver"],
    "suppressed_target_ids": []
  }
  ```

#### 12. `task.created`
- **Emitted by:** `swarm_task_create`, `swarm_add_member` (sharded `tasks` with `auto_create_tasks: true`)
- **Reducer effect:** Inserts `payload.task` into `state.tasks[task_id]` (backward -> removes task).
- **Payload Schema:**
  ```json
  {
    "type": "object",
    "additionalProperties": false,
    "required": ["task"],
    "properties": { "task": { "$ref": "#/$defs/TaskRecord" } }
  }
  ```
- **Example:**
  ```json
  {
    "task": {
      "task_id": "tsk_02",
      "swarm_id": "swm_01jfk8x9m2ab",
      "title": "Spec MCP Tools & API",
      "description": "Write docs/spec/02-mcp-tools-and-api.md",
      "status": "pending",
      "priority": 80,
      "group_name": "spec",
      "owner_member_id": "mem_01jfk8y22bbb",
      "owner_name": "spec-2",
      "depends_on": [],
      "blocked_by": [],
      "is_ready": true,
      "result_summary": null,
      "metadata": {},
      "created_at": "2026-12-28T15:21:00Z",
      "updated_at": "2026-12-28T15:21:00Z",
      "completed_at": null
    }
  }
  ```

#### 13. `task.updated`
- **Emitted by:** `swarm_task_update`, `swarm_add_member` (when assigning owner to an existing task), `swarm_kill_member` (when releasing tasks)
- **Reducer effect:** Applies `payload.patch` (forward) or `payload.previous` (backward) to `state.tasks[task_id]` and recomputes `is_ready` / `blocked_by` for downstream tasks.
- **Payload Schema:**
  ```json
  {
    "type": "object",
    "additionalProperties": false,
    "required": ["task_id", "changed_fields", "previous", "patch", "newly_ready_task_ids"],
    "properties": {
      "task_id": { "$ref": "#/$defs/TaskId" },
      "changed_fields": { "type": "array", "minItems": 1, "items": { "type": "string" } },
      "previous": { "type": "object", "additionalProperties": true },
      "patch": { "type": "object", "additionalProperties": true },
      "newly_ready_task_ids": { "type": "array", "items": { "$ref": "#/$defs/TaskId" } }
    }
  }
  ```
- **Example:**
  ```json
  {
    "task_id": "tsk_02",
    "changed_fields": ["status", "result_summary", "completed_at"],
    "previous": { "status": "in_review", "result_summary": null, "completed_at": null },
    "patch": { "status": "done", "result_summary": "Verified 17 tools & 17 events.", "completed_at": "2026-12-28T15:35:00Z" },
    "newly_ready_task_ids": ["tsk_05"]
  }
  ```

#### 14. `task.dep_added`
- **Emitted by:** `swarm_task_create` (when `depends_on` is supplied), `swarm_task_dep(action="add")`
- **Reducer effect:** Adds edge `(task_id, depends_on_task_id)` to `state.dependencies` and updates `depends_on`/`is_ready` (backward -> removes edge).
- **Payload Schema:**
  ```json
  {
    "type": "object",
    "additionalProperties": false,
    "required": ["task_id", "depends_on_task_id"],
    "properties": {
      "task_id": { "$ref": "#/$defs/TaskId" },
      "depends_on_task_id": { "$ref": "#/$defs/TaskId" }
    }
  }
  ```
- **Example:** `{ "task_id": "tsk_05", "depends_on_task_id": "tsk_02" }`

#### 15. `task.dep_removed`
- **Emitted by:** `swarm_task_dep(action="remove")`
- **Reducer effect:** Removes edge `(task_id, depends_on_task_id)` from `state.dependencies` and recomputes `is_ready` (backward -> re-adds edge).
- **Payload Schema:**
  ```json
  {
    "type": "object",
    "additionalProperties": false,
    "required": ["task_id", "depends_on_task_id"],
    "properties": {
      "task_id": { "$ref": "#/$defs/TaskId" },
      "depends_on_task_id": { "$ref": "#/$defs/TaskId" }
    }
  }
  ```
- **Example:** `{ "task_id": "tsk_05", "depends_on_task_id": "tsk_02" }`

#### 16. `monitor.nudged`
- **Emitted by:** `@monitor` watchdog (`tokio` interval in `t3-swarm-server`) or `swarm_control(action="nudge")`
- **Reducer effect:** Triggers an amber pulse indicator on node `target_member_id` and appends an entry to the event timeline (no CRUD state change).
- **Payload Schema:**
  ```json
  {
    "type": "object",
    "additionalProperties": false,
    "required": ["target_member_id", "target_name", "trigger", "idle_secs", "unread_count", "reason"],
    "properties": {
      "target_member_id": { "$ref": "#/$defs/MemberId" },
      "target_name": { "$ref": "#/$defs/MemberName" },
      "trigger": { "type": "string", "enum": ["stale_timeout", "unread_backlog", "manual_nudge"] },
      "idle_secs": { "type": "integer", "minimum": 0 },
      "unread_count": { "type": "integer", "minimum": 0 },
      "reason": { "type": ["string", "null"] }
    }
  }
  ```
- **Example:** `{ "target_member_id": "mem_01jfk8y22bbb", "target_name": "spec-2", "trigger": "stale_timeout", "idle_secs": 210, "unread_count": 2, "reason": "No activity for 210s while state=active." }`

#### 17. `budget.exceeded`
- **Emitted by:** Anti-ping-pong guard inside `swarm_post`
- **Reducer effect:** Increments `state.budget_alerts_count`, highlights the edge connecting `pair` in red in Graph Replay, and links to `alert_post_seq` so users can jump straight to the alert on the Board.
- **Payload Schema:**
  ```json
  {
    "type": "object",
    "additionalProperties": false,
    "required": [
      "pair",
      "bounce_count",
      "max_bounce_budget",
      "window_secs",
      "window_start_at",
      "trigger_post_seq",
      "alert_post_seq",
      "suppressed_member_id",
      "escalated_to"
    ],
    "properties": {
      "pair": {
        "type": "array",
        "minItems": 2,
        "maxItems": 2,
        "items": { "$ref": "#/$defs/MemberName" }
      },
      "bounce_count": { "type": "integer", "minimum": 1 },
      "max_bounce_budget": { "type": "integer", "minimum": 1 },
      "window_secs": { "type": "integer", "minimum": 30 },
      "window_start_at": { "$ref": "#/$defs/TimestampRfc3339" },
      "trigger_post_seq": { "type": "integer", "minimum": 1 },
      "alert_post_seq": { "type": ["integer", "null"], "minimum": 1 },
      "suppressed_member_id": { "$ref": "#/$defs/MemberId" },
      "escalated_to": { "$ref": "#/$defs/MemberName" }
    }
  }
  ```
- **Example:**
  ```json
  {
    "pair": ["verifier-1", "worker-1"],
    "bounce_count": 7,
    "max_bounce_budget": 6,
    "window_secs": 600,
    "window_start_at": "2026-12-28T15:24:10Z",
    "trigger_post_seq": 19,
    "alert_post_seq": 20,
    "suppressed_member_id": "mem_01jfk8y22ver",
    "escalated_to": "coordinator"
  }
  ```

---

### 6.3 Ready-to-Use Discriminated Union Types (TypeScript & Rust)

#### TypeScript (`ui/src/types/events.ts`)

```ts
export type SwarmStatus = "active" | "paused" | "completed" | "closed";
export type MemberRole = "coordinator" | "worker" | "verifier" | "monitor";
export type MemberState = "active" | "waiting" | "paused_quota" | "killed";
export type WorkspaceMode = "shared" | "worktree";
export type PostKind = "brief" | "update" | "question" | "review" | "verdict" | "alert" | "user" | "system";
export type TaskStatus = "pending" | "in_progress" | "in_review" | "blocked" | "done" | "cancelled";

export interface EventEnvelopeBase<TType extends string, TPayload> {
  event_seq: number;
  swarm_id: string;
  event_type: TType;
  actor_member_id: string | null;
  actor_name: string;
  occurred_at: string;
  payload: TPayload;
}

export type SwarmEvent =
  | EventEnvelopeBase<"swarm.created", { swarm: SwarmDetail }>
  | EventEnvelopeBase<"swarm.updated", { changed_fields: string[]; previous: Record<string, unknown>; patch: Record<string, unknown> }>
  | EventEnvelopeBase<"swarm.paused", { previous_status: SwarmStatus; reason: string | null }>
  | EventEnvelopeBase<"swarm.resumed", { previous_status: SwarmStatus; reason: string | null; reset_bounce_pairs: number }>
  | EventEnvelopeBase<"swarm.closed", { previous_status: SwarmStatus; final_status: "closed" | "completed"; reason: string | null; killed_member_ids: string[] }>
  | EventEnvelopeBase<"member.added", { member: MemberRecord; spawn_mode: "init" | "single" | "pool" | "sharded"; slice_target?: string | null }>
  | EventEnvelopeBase<"member.updated", { member_id: string; name: string; changed_fields: string[]; previous: Record<string, unknown>; patch: Record<string, unknown> }>
  | EventEnvelopeBase<"member.state_changed", { member_id: string; name: string; previous_state: MemberState; next_state: MemberState; reason: string | null }>
  | EventEnvelopeBase<"member.model_switched", { member_id: string; name: string; previous_provider: string | null; previous_model: string | null; next_provider: string | null; next_model: string | null; reason: string | null }>
  | EventEnvelopeBase<"member.killed", { member_id: string; name: string; previous_state: MemberState; reason: string | null; released_task_ids: string[] }>
  | EventEnvelopeBase<"board.posted", { post: BoardPostRecord; wake_target_ids: string[]; suppressed_target_ids: string[] }>
  | EventEnvelopeBase<"task.created", { task: TaskRecord }>
  | EventEnvelopeBase<"task.updated", { task_id: string; changed_fields: string[]; previous: Record<string, unknown>; patch: Record<string, unknown>; newly_ready_task_ids: string[] }>
  | EventEnvelopeBase<"task.dep_added", { task_id: string; depends_on_task_id: string }>
  | EventEnvelopeBase<"task.dep_removed", { task_id: string; depends_on_task_id: string }>
  | EventEnvelopeBase<"monitor.nudged", { target_member_id: string; target_name: string; trigger: "stale_timeout" | "unread_backlog" | "manual_nudge"; idle_secs: number; unread_count: number; reason: string | null }>
  | EventEnvelopeBase<"budget.exceeded", { pair: [string, string]; bounce_count: number; max_bounce_budget: number; window_secs: number; window_start_at: string; trigger_post_seq: number; alert_post_seq: number | null; suppressed_member_id: string; escalated_to: string }>;
```

#### Rust (`crates/t3-swarm-core/src/events.rs`)

```rust
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EventEnvelope {
    pub event_seq: i64,
    pub swarm_id: String,
    #[serde(flatten)]
    pub body: EventBody,
    pub actor_member_id: Option<String>,
    pub actor_name: String,
    pub occurred_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "event_type", content = "payload")]
pub enum EventBody {
    #[serde(rename = "swarm.created")]
    SwarmCreated { swarm: SwarmDetail },
    #[serde(rename = "swarm.updated")]
    SwarmUpdated {
        changed_fields: Vec<String>,
        previous: Map<String, Value>,
        patch: Map<String, Value>,
    },
    #[serde(rename = "swarm.paused")]
    SwarmPaused {
        previous_status: SwarmStatus,
        reason: Option<String>,
    },
    #[serde(rename = "swarm.resumed")]
    SwarmResumed {
        previous_status: SwarmStatus,
        reason: Option<String>,
        reset_bounce_pairs: u64,
    },
    #[serde(rename = "swarm.closed")]
    SwarmClosed {
        previous_status: SwarmStatus,
        final_status: SwarmStatus,
        reason: Option<String>,
        killed_member_ids: Vec<String>,
    },
    #[serde(rename = "member.added")]
    MemberAdded {
        member: MemberRecord,
        spawn_mode: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        slice_target: Option<String>,
    },
    #[serde(rename = "member.updated")]
    MemberUpdated {
        member_id: String,
        name: String,
        changed_fields: Vec<String>,
        previous: Map<String, Value>,
        patch: Map<String, Value>,
    },
    #[serde(rename = "member.state_changed")]
    MemberStateChanged {
        member_id: String,
        name: String,
        previous_state: MemberState,
        next_state: MemberState,
        reason: Option<String>,
    },
    #[serde(rename = "member.model_switched")]
    MemberModelSwitched {
        member_id: String,
        name: String,
        previous_provider: Option<String>,
        previous_model: Option<String>,
        next_provider: Option<String>,
        next_model: Option<String>,
        reason: Option<String>,
    },
    #[serde(rename = "member.killed")]
    MemberKilled {
        member_id: String,
        name: String,
        previous_state: MemberState,
        reason: Option<String>,
        released_task_ids: Vec<String>,
    },
    #[serde(rename = "board.posted")]
    BoardPosted {
        post: BoardPostRecord,
        wake_target_ids: Vec<String>,
        suppressed_target_ids: Vec<String>,
    },
    #[serde(rename = "task.created")]
    TaskCreated { task: TaskRecord },
    #[serde(rename = "task.updated")]
    TaskUpdated {
        task_id: String,
        changed_fields: Vec<String>,
        previous: Map<String, Value>,
        patch: Map<String, Value>,
        newly_ready_task_ids: Vec<String>,
    },
    #[serde(rename = "task.dep_added")]
    TaskDepAdded {
        task_id: String,
        depends_on_task_id: String,
    },
    #[serde(rename = "task.dep_removed")]
    TaskDepRemoved {
        task_id: String,
        depends_on_task_id: String,
    },
    #[serde(rename = "monitor.nudged")]
    MonitorNudged {
        target_member_id: String,
        target_name: String,
        trigger: String,
        idle_secs: u64,
        unread_count: u64,
        reason: Option<String>,
    },
    #[serde(rename = "budget.exceeded")]
    BudgetExceeded {
        pair: [String; 2],
        bounce_count: u64,
        max_bounce_budget: u64,
        window_secs: u64,
        window_start_at: String,
        trigger_post_seq: i64,
        alert_post_seq: Option<i64>,
        suppressed_member_id: String,
        escalated_to: String,
    },
}
```

---

## 7. Conformance Matrix

### 7.1 All 17 MCP Tools

| # | Group | Tool | Idempotent (`client_request_id`) | `EventType` Emitted | Primary Callers |
| :---: | --- | --- | :---: | --- | --- |
| 1 | Lifecycle | `swarm_init` | Yes | `swarm.created`, `member.added`, optional `board.posted` | Coordinator, CLI |
| 2 | Lifecycle | `swarm_update` | Yes | `swarm.updated` | Coordinator |
| 3 | Lifecycle | `swarm_get` | Read-only | — | All, UI, CLI |
| 4 | Lifecycle | `swarm_list` | Read-only | — | Coordinator, UI, CLI |
| 5 | Lifecycle | `swarm_control` | Yes | `swarm.paused` / `swarm.resumed` / `member.killed` + `swarm.closed` / `monitor.nudged`, optional `board.posted` | Coordinator, Monitor (`nudge`), UI/CLI |
| 6 | Members | `swarm_add_member` | Yes | `member.added`, optional `task.created`/`task.updated`, optional `board.posted` | Coordinator |
| 7 | Members | `swarm_update_member` | Yes | `member.model_switched`, `member.state_changed`, `member.updated` | Coordinator, Member, Monitor, UI |
| 8 | Members | `swarm_kill_member` | Yes | `member.killed`, optional `task.updated`, optional `board.posted` | Coordinator, UI |
| 9 | Members | `swarm_status` | Read-only | — | Coordinator, Monitor, Worker, CLI |
| 10 | Shared Board | `swarm_post` | Yes | `board.posted`, optional `budget.exceeded` + alert `board.posted` | All members, User/System |
| 11 | Shared Board | `swarm_board_read` | Natural (cursor max) | — | All members, UI, CLI |
| 12 | Task List & DAG | `swarm_task_create` | Yes | `task.created`, `task.dep_added` | Coordinator, Worker |
| 13 | Task List & DAG | `swarm_task_update` | Yes | `task.updated` | Coordinator, Worker, Verifier |
| 14 | Task List & DAG | `swarm_task_list` | Read-only | — | All members, UI, CLI |
| 15 | Task List & DAG | `swarm_task_dep` | Yes | `task.dep_added` / `task.dep_removed` | Coordinator, Worker |
| 16 | Task List & DAG | `swarm_task_ready` | Read-only | — | Coordinator, Worker |
| 17 | UI / MCP App | `swarm_open_ui` | Read-only | — | Coordinator, User, App |

### 7.2 Alignment Check with `00-conventions.md`

| Contract Item | Canonical Count | Status in `02-mcp-tools-and-api.md` |
| --- | :---: | --- |
| Crates (`t3-swarm-core`, `t3-swarm-server`, `t3-swarm-cli`) | 3 | 100% match |
| Canonical Enums (`SwarmStatus`, `MemberRole`, `MemberState`, `WorkspaceMode`, `PostKind`, `TaskStatus`) | 6 | 100% match |
| Canonical `EventType` (`swarm.created` through `budget.exceeded`) | 17 | 100% match (full schema + JSON + TS + Rust) |
| Canonical MCP Tools | 17 | 100% match (full input/output schemas, errors, idempotency, events) |
| Canonical HTTP/WS Routes (`/mcp`, `/`, `/swarm/:swarm_id`, `/healthz`, `/api/v1/swarms`, `snapshot`, `events`, `control`, `inline-html`, `ws`) | 10 | 100% match |
| Canonical MCP Resource URIs (`ui://t3-swarm/dashboard`, `swarm://list`, `swarm://<swarm_id>/snapshot`) | 3 | 100% match |
