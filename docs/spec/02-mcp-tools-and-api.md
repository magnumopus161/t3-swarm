# `t3-swarm` — MCP Tools, SEP-1865 MCP App, REST & WebSocket API (`02-mcp-tools-and-api.md`)

> Tài liệu này đặc tả đầy đủ hợp đồng giao tiếp cho crate **`t3-swarm-server`** (và các kiểu wire tương ứng trong **`t3-swarm-core`** / **`ui/`**), tuân thủ 100% nguồn sự thật duy nhất [`00-conventions.md`](./00-conventions.md).
>
> - **Phiên bản spec:** `1.0.0`
> - **Toolchain mục tiêu:** Rust Edition `2024` (`rustc 1.99+`), `rmcp` (Streamable HTTP + `#[tool_router]` / `#[tool]` / `#[tool_handler]`), `axum`, `tokio`, `schemars`, `rust-embed`
> - **Phạm vi:** 17 MCP tools chuẩn, SEP-1865 (`io.modelcontextprotocol/ui`) MCP App & JSON resources, 10 HTTP/WebSocket routes, và đầy đủ wire schema cho tất cả 17 `EventType` phục vụ deterministic Graph Replay.

---

## 1. Tổng quan Giao thức, Envelope chuẩn, Error Codes & Idempotency

### 1.1 Kiến trúc phục vụ của `t3-swarm-server`

Daemon `t3-swarm` bind mặc định trên `127.0.0.1:4731` (override qua `T3_SWARM_PORT`, fallback ephemeral port `0` và ghi vào `daemon.json`) và phục vụ đồng thời:

- **`/mcp`** (`POST` / `GET` / `DELETE`): Endpoint Streamable HTTP MCP do `rmcp::transport::streamable_http_server::StreamableHttpService` đảm nhiệm. Proxy `t3-swarm mcp` chuyển tiếp `stdio` JSON-RPC 2.0 từ agent vào endpoint này kèm header `Authorization: Bearer <token>`.
- **REST & WebSocket API** (`/healthz`, `/api/v1/swarms/**`): Do `axum` Router đảm nhiệm, chia sẻ cùng `Arc<AppState>` (SQLite repository pool + `broadcast::Sender<EventEnvelope>` per swarm + `@monitor` watchdog handle).
- **Embedded UI** (`/`, `/swarm/:swarm_id`, và `ui://t3-swarm/dashboard`): Bundle build từ `ui/dist/` nhúng trực tiếp vào binary qua `rust-embed`.

### 1.2 Chuẩn phản hồi MCP `CallToolResult`

Mọi tool trong 17 MCP tools tuân theo định dạng phản hồi kép để vừa tối ưu cho LLM vừa đảm bảo typed contract cho MCP App (`McpAppFrame`) và client lập trình:

- **Thành công (`is_error: false`):**
  - `content`: mảng chứa ít nhất 1 `Content::text(...)` (Markdown/JSON tóm tắt ngắn gọn, dễ đọc cho model; đối với `swarm_open_ui` phải kèm URL fallback Preview Panel và URL `inline-html`).
  - `structured_content`: JSON object khớp chính xác Output JSON Schema của tool đó.
- **Lỗi nghiệp vụ (`is_error: true`):**
  - `content`: 1 `Content::text(...)` mô tả lỗi có cấu trúc `"[ERROR_CODE] <message>"`.
  - `structured_content`: object `ErrorEnvelope`:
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
- **Lỗi giao thức JSON-RPC 2.0 (trả về `Err(ErrorData)`):** Chỉ dùng khi sai tầng giao thức MCP:
  - `-32601` (`METHOD_NOT_FOUND`): tool hoặc phương thức không tồn tại.
  - `-32602` (`INVALID_PARAMS`): JSON payload không deserialize được vào struct `Parameters<T>` hoặc thiếu trường bắt buộc cấp schema.
  - `-32002` (`RESOURCE_NOT_FOUND`): URI không khớp `ui://t3-swarm/dashboard`, `swarm://list`, hoặc `swarm://<swarm_id>/snapshot`.
  - `-32603` (`INTERNAL_ERROR`): lỗi không mong muốn ở tầng runtime/SQLite không ánh xạ được sang lỗi nghiệp vụ.

### 1.3 Bảng mã lỗi chuẩn (Canonical Error Codes)

| Error Code | HTTP Status | `retryable` | Ý nghĩa & tình huống phát sinh |
| --- | :---: | :---: | --- |
| `INVALID_ARGUMENT` | `400` | `false` | Sai regex ID/tên, tên reserved (`all`, `system`, `coordinator` sai role), kết hợp `n` với `tasks`, `limit` ngoài biên, thiếu `actor` |
| `UNAUTHORIZED` | `401` | `false` | Thiếu hoặc sai `Authorization: Bearer <token>` / session cookie loopback |
| `FORBIDDEN` | `403` | `false` | Origin không thuộc loopback, thiếu CSRF nonce, cố kill `coordinator`, member không đủ quyền gọi tool lifecycle |
| `SWARM_NOT_FOUND` | `404` | `false` | `swarm_id` không tồn tại trong SQLite |
| `MEMBER_NOT_FOUND` | `404` | `false` | `member_id`, `name`, hoặc `group_name` không tồn tại trong swarm |
| `TASK_NOT_FOUND` | `404` | `false` | `task_id` (hoặc một trong `depends_on`) không tồn tại trong swarm |
| `RESOURCE_NOT_FOUND` | `404` | `false` | MCP Resource URI hoặc route không tồn tại |
| `MEMBER_NAME_CONFLICT` | `409` | `false` | Trùng `(swarm_id, name)` (kể cả 1 phần tử trong batch pool `n` hoặc `tasks`) |
| `TASK_ID_CONFLICT` | `409` | `false` | Trùng `(swarm_id, task_id)` khi truyền `task_id` tùy chỉnh |
| `INVALID_STATE_TRANSITION` | `409` | `false` | Chuyển trạng thái không hợp lệ (sửa member `killed`, mở lại swarm `closed`, `expected_status` mismatch, task chưa đủ điều kiện) |
| `IDEMPOTENCY_CONFLICT` | `409` | `false` | Tái sử dụng cùng `client_request_id` với canonical request payload hash khác |
| `CYCLE_DETECTED` | `422` | `false` | Tự trỏ (`from == to`) hoặc tạo chu trình trong Task DAG (`details.cycle` chứa đường đi chu trình) |
| `SWARM_PAUSED` | `423` | `true` | Thao tác ghi bị chặn khi swarm đang ở trạng thái `paused` (chỉ `swarm_control(resume|close)`, `swarm_post(user|system|alert)`, và thao tác đọc được phép) |
| `BOUNCE_BUDGET_EXCEEDED` | `429` | `false` | Reserved error code cho chế độ strict reject (mặc định `swarm_post` vẫn lưu bài và tự escalate thay vì reject cứng; xem mục 3.3) |
| `EVENT_SEQ_OUT_OF_RANGE` | `400` | `false` | `since_seq < 0` hoặc `replay_at_seq < 0` |
| `INTERNAL_ERROR` | `500` | `true` | Lỗi SQLite I/O, busy timeout sau retry, serialization panic, hoặc lỗi hệ thống nội bộ |

### 1.4 Quy tắc Idempotency (`client_request_id`)

Để đảm bảo an toàn khi mạng loopback chập chờn, proxy `t3-swarm mcp` retry, hoặc agent gọi lại tool sau timeout:

- **Định dạng:** `^[A-Za-z0-9._:-]{8,128}$` (optional ở input schema để thuận tiện tương tác thủ công, nhưng khuyến nghị bắt buộc ở client tự động / `t3-swarm` Skill).
- **Phạm vi khóa (Scope):** `(tool_name, scope_id, client_request_id)`, trong đó `scope_id = swarm_id` (riêng `swarm_init` dùng `"_global_"`).
- **Canonical Request Fingerprint:** Tính `SHA-256` hex lowercase của JSON payload đã chuẩn hóa (sort key theo thứ tự từ điển đệ quy, loại bỏ trường `client_request_id`).
- **Transaction nguyên tử:** Bảng `idempotency_keys` (chi tiết DDL ở `01-architecture-and-schema.md`) được ghi **cùng SQLite transaction** với thay đổi trạng thái và bảng `events`.
- **Hành vi khi trùng `client_request_id`:**
  1. Nếu `request_hash` **khớp**: trả về nguyên văn `response_json` đã lưu trước đó, kèm `idempotent_replay: true` trong output (không tăng `event_seq`, không tăng `post_seq`, không phát thêm event hay wake target mới).
  2. Nếu `request_hash` **khác**: rollback và trả lỗi `IDEMPOTENCY_CONFLICT` (`409`).
- **Thời gian lưu giữ (Retention):** Giữ vĩnh viễn theo vòng đời swarm (hoặc tối thiểu 7 ngày sau khi swarm `closed`).

**Danh sách đúng 10 MCP tools mutating + 1 REST endpoint hỗ trợ `client_request_id`:**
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

*(7 MCP tools còn lại là read-only hoặc view opener: `swarm_get`, `swarm_list`, `swarm_status`, `swarm_board_read`, `swarm_task_list`, `swarm_task_ready`, `swarm_open_ui` — riêng `swarm_board_read` có thể tịnh tiến con trỏ đọc một cách idempotent tự nhiên mà không phát domain event.)*

---

## 2. Canonical Shared Data Schemas (`$defs`)

Mọi JSON Schema ở mục 3, 5 và 6 tham chiếu tới bộ `$defs` thống nhất dưới đây (Draft 2020-12). Tất cả enum dùng chính xác chuỗi `snake_case` của [`00-conventions.md`](./00-conventions.md).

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

## 3. Đặc tả chi tiết 17 MCP Tools (`rmcp` `#[tool]`)

Bảng phân bổ đúng **17 MCP tools** theo [`00-conventions.md`](./00-conventions.md):

- **3.1 Lifecycle (5):** `swarm_init`, `swarm_update`, `swarm_get`, `swarm_list`, `swarm_control`
- **3.2 Members (4):** `swarm_add_member`, `swarm_update_member`, `swarm_kill_member`, `swarm_status`
- **3.3 Shared Board (2):** `swarm_post`, `swarm_board_read`
- **3.4 Task List & DAG (5):** `swarm_task_create`, `swarm_task_update`, `swarm_task_list`, `swarm_task_dep`, `swarm_task_ready`
- **3.5 UI / MCP App (1):** `swarm_open_ui`

---

### 3.1 Nhóm Lifecycle (5 tools)

#### Tool 1: `swarm_init`

- **Mục đích:** Khởi tạo một swarm mới, tự động tạo thành viên `coordinator` (`role: "coordinator"`, `name: "coordinator"`, `state: "active"`), và tùy chọn đăng bài `brief` mở đầu lên shared board.
- **Ai gọi:** Coordinator agent (khi người dùng kích hoạt `/swarm`), CLI hoặc automation.
- **Idempotency:** Hỗ trợ `client_request_id` (scope: `("swarm_init", "_global_", client_request_id)`).
- **`EventType` phát ra (cùng 1 SQLite transaction, theo đúng thứ tự):**
  1. `swarm.created`
  2. `member.added` (cho `coordinator`)
  3. `board.posted` (chỉ khi `initial_brief` khác rỗng)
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

- **Quy tắc nghiệp vụ:**
  - `swarm_id` sinh dạng `swm_<12-char-lowercase-alnum>`; `coordinator_member_id` sinh dạng `mem_<12-char-lowercase-alnum>`.
  - `config` merge đè lên default (`max_bounce_budget: 6`, `bounce_window_secs: 600`, `stale_threshold_secs: 180`, `auto_monitor_enabled: true`, `default_workspace_mode: "shared"`).
  - Nếu có `initial_brief`, server chèn `post_seq = 1`, `kind = "brief"`, `author_name = "coordinator"`, và đặt `coordinator.last_read_post_seq = 1`.
  - `ui_url` có dạng `http://127.0.0.1:<port>/swarm/<swarm_id>`; `inline_html_url` có dạng `http://127.0.0.1:<port>/api/v1/swarms/<swarm_id>/inline-html`.

---

#### Tool 2: `swarm_update`

- **Mục đích:** Cập nhật metadata cấp swarm (`title`, `goal`, `groups`, `config`, `metadata`) hoặc chuyển trạng thái `active` <-> `completed`. Không dùng tool này để `pause`, `resume`, hoặc `close` (dùng `swarm_control`).
- **Ai gọi:** `coordinator` (chỉ đọc/ghi metadata swarm).
- **Idempotency:** Hỗ trợ `client_request_id` (scope: `("swarm_update", swarm_id, client_request_id)`).
- **`EventType` phát ra:** `swarm.updated` (chỉ phát khi thực sự có ít nhất 1 trường thay đổi).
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

- **Quy tắc nghiệp vụ:**
  - Cấm cập nhật khi `swarm.status == "closed"` (`INVALID_STATE_TRANSITION`).
  - `metadata_patch` áp dụng JSON Merge Patch (RFC 7396): gán giá trị `null` sẽ xóa key tương ứng.
  - Phải giữ unique `group.name` trong mảng `groups` (`INVALID_ARGUMENT` nếu trùng).

---

#### Tool 3: `swarm_get`

- **Mục đích:** Lấy trạng thái tổng thể của một swarm (chi tiết swarm, danh sách members, tasks, dependencies, các bài board gần đây, `latest_event_seq`).
- **Ai gọi:** Coordinator, Worker, `@verifier`, `@monitor`, MCP App, CLI.
- **Idempotency:** Read-only (không mutate).
- **`EventType` phát ra:** Không có.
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

- **Quy tắc nghiệp vụ:**
  - `recent_posts` trả về theo thứ tự `post_seq ASC` (lấy `recent_posts_limit` bài mới nhất rồi sắp tăng dần).
  - Toàn bộ truy vấn chạy trên 1 SQLite snapshot read transaction duy nhất để `latest_event_seq`, `members`, `tasks`, và `recent_posts` nhất quán tuyệt đối.

---

#### Tool 4: `swarm_list`

- **Mục đích:** Liệt kê danh sách các swarm đã lưu trong `swarm.db`, hỗ trợ lọc theo trạng thái, `repo_root`, và phân trang keyset.
- **Ai gọi:** Coordinator, MCP App, CLI (`t3-swarm status`), người dùng.
- **Idempotency:** Read-only.
- **`EventType` phát ra:** Không có.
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

- **Quy tắc nghiệp vụ:**
  - Sắp xếp mặc định `updated_at DESC, swarm_id DESC`.
  - `cursor` là opaque base64url chứa `(updated_at, swarm_id)` của phần tử cuối trang trước.

---

#### Tool 5: `swarm_control`

- **Mục đích:** Thực hiện lệnh điều khiển vòng đời (`pause`, `resume`, `close`, hoặc `nudge` thủ công cho một member/toàn swarm).
- **Ai gọi:** `coordinator`, `@monitor` (chỉ được phép `action = "nudge"`), hoặc người dùng thông qua UI/CLI.
- **Idempotency:** Hỗ trợ `client_request_id` (scope: `("swarm_control", swarm_id, client_request_id)`).
- **`EventType` phát ra (tùy `action`, cùng 1 transaction):**
  - `pause`: `swarm.paused` (+ optional `board.posted` nếu `post_notice: true`).
  - `resume`: `swarm.resumed` (+ optional `board.posted`).
  - `close`: `member.killed` cho mọi member còn sống khi `kill_remaining_members: true` -> `swarm.closed` (+ optional `board.posted`).
  - `nudge`: `monitor.nudged` (+ optional `board.posted` nếu có `reason`).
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

- **Quy tắc nghiệp vụ:**
  - `pause`: hợp lệ từ `active`; gọi trên swarm đã `paused` trả no-op (không phát lại event). Gọi trên `closed` trả `INVALID_STATE_TRANSITION`.
  - `resume`: hợp lệ từ `paused`; trả `wake_targets` chứa các member `waiting` có bài `unread_count > 0` với `reason = "swarm_resumed"`.
  - `close`: idempotent nếu đã `closed`; nếu `kill_remaining_members: true`, giữ `coordinator` nguyên trạng cuối và đặt `swarm.status = final_status` (`"closed"` hoặc `"completed"`), `closed_at = now`; toàn bộ `worker`/`verifier`/`monitor` còn sống được chuyển sang `killed` kèm `member.killed`.
  - `nudge`: kiểm tra `target_member_id` hoặc `target_name` (nếu bỏ trống thì mặc định nudge `coordinator`); phát `monitor.nudged` và trả `wake_targets` với `reason = "manual_nudge"`.

---

### 3.2 Nhóm Members (4 tools)

#### Tool 6: `swarm_add_member` — *(Deep Dive)*

- **Mục đích:** Thêm thành viên mới vào swarm theo **3 chế độ loại trừ lẫn nhau**:
  1. **Single named member:** chỉ truyền `name` (không có `n`, không có `tasks`).
  2. **Homogeneous pool (`n` workers):** truyền `name` làm `<base>` và số nguyên `n` (`2..=32`) -> tạo tự động `<base>-1`, `<base>-2`, ..., `<base>-<n>` dùng chung `brief` và `group_name = <base>`.
  3. **Sharded `tasks` list:** truyền `name` làm `<base>` và mảng `tasks` (`1..=32` phần tử) -> tạo tự động `<base>-1`, `<base>-2`, ..., `<base>-<k>` (với `k = tasks.len()`), mỗi worker nhận slice target riêng, `group_name = <base>`, và tùy chọn tự động tạo bản ghi task trên Task DAG.
- **Ai gọi:** `coordinator` (không cho phép `worker` tự spawn member khác trừ khi coordinator ủy quyền tường minh trong metadata — mặc định kiểm tra mềm qua caller role nếu có `actor_member_id`).
- **Idempotency:** Hỗ trợ `client_request_id` (scope: `("swarm_add_member", swarm_id, client_request_id)`).
- **`EventType` phát ra (cùng 1 transaction, theo đúng thứ tự):**
  1. `member.added` (1 event cho mỗi member mới tạo, theo thứ tự index `1..=k`)
  2. `task.created` (nếu `auto_create_tasks: true` trong chế độ `tasks` và `task_id` chưa tồn tại) hoặc `task.updated` (nếu `task_id` đã tồn tại và được gán `owner_member_id`)
  3. `board.posted` (1 bài nếu `post_mode = "grouped"`, hoặc `k` bài nếu `post_mode = "per_member"`, chỉ khi `post_brief: true`)
- **Error codes:** `INVALID_ARGUMENT`, `SWARM_NOT_FOUND`, `MEMBER_NAME_CONFLICT`, `TASK_ID_CONFLICT`, `INVALID_STATE_TRANSITION`, `SWARM_PAUSED`, `IDEMPOTENCY_CONFLICT`, `INTERNAL_ERROR`.

**Quy tắc validate tên & atomic batch:**
- Mọi tên (`name` gốc và mọi tên sinh ra `<base>-1`..`<base>-k`) bắt buộc khớp `^[a-z0-9][a-z0-9_-]{0,23}$` (tối đa **24 ký tự**). Ví dụ: nếu `base` dài 22 ký tự và `n = 12` thì `<base>-12` dài 25 ký tự -> trả `INVALID_ARGUMENT` trước khi ghi.
- Cấm dùng `all` hoặc `system` ở cả tên gốc lẫn tên sinh ra.
- Tên `coordinator` bị cấm (đã tạo duy nhất lúc `swarm_init` với `role = "coordinator"`).
- Không được truyền đồng thời cả `n` lẫn `tasks` (`INVALID_ARGUMENT`).
- `n` phải nằm trong `2..=32` (nếu muốn 1 member thì bỏ `n`). `tasks` phải có `1..=32` phần tử.
- Toàn bộ batch phải **all-or-nothing**: chỉ cần 1 tên `<base>-i` trùng trong `(swarm_id, name)` là rollback cả batch và trả `MEMBER_NAME_CONFLICT` kèm `details.conflicts`.

**Quy tắc đăng public `brief` tự động lên board:**
- Khi `post_brief: true` (mặc định):
  - Server khởi tạo `last_read_post_seq` của các member mới bằng giá trị `current_post_seq` **ngay trước** khi đăng bài `brief`. Nhờ đó bài `brief` luôn được tính là **unread** đối với chính member vừa được giao việc!
  - Nếu `post_mode == "grouped"` (mặc định cho pool `n` và `tasks`):
    - **Pool `n`:** Đăng 1 bài `kind: "brief"`, `author_name: "coordinator"`, nội dung mở đầu bằng `@<base> <brief>` (kèm danh sách thành viên `@<base>-1 ... @<base>-n`).
    - **Sharded `tasks`:** Đăng 1 bài `kind: "brief"`, nội dung mở đầu bằng `@<base> <brief>` kèm bảng Markdown ánh xạ từng shard: `| @<base>-i | slice_target | task_id |`.
  - Nếu `post_mode == "per_member"` (hoặc single member): đăng 1 bài `kind: "brief"` riêng cho từng member, mở đầu bằng `@<member_name>`.
  - `brief` hoàn chỉnh của từng shard (dùng cho `member.brief`) được ghép: `<base_brief>\n\nAssigned slice: <slice_target>\n<brief_suffix>`.
  - Kết quả trả về luôn bao gồm mảng `wake_targets` chứa toàn bộ member vừa tạo với `reason: "brief_assigned"` để coordinator lập tức gọi `delegate_task` hoặc Wake Bridge kích hoạt thread T3 tương ứng.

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

- **Ví dụ gọi Sharded `tasks` mode:**

```json
{
  "swarm_id": "swm_01jfk8x9m2ab",
  "name": "spec",
  "role": "worker",
  "brief": "Viết tài liệu đặc tả kỹ thuật cho t3-swarm theo 00-conventions.md.",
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

→ Tạo atomic 2 members `spec-1` và `spec-2` (cùng `group_name: "spec"`), tạo/gán 2 tasks `tsk_01` và `tsk_02`, đăng 1 bài `brief` công khai gắn tag `@spec`, và trả về 2 `wake_targets` với `reason: "brief_assigned"`.

---

#### Tool 7: `swarm_update_member`

- **Mục đích:** Cập nhật trạng thái (`active`, `waiting`, `paused_quota`), provider/model (hỗ trợ model-switch khi hết quota), liên kết `t3_thread_id`, thông tin worktree/branch, `group_name`, hoặc `metadata_patch`.
- **Ai gọi:** `coordinator`, chính member đó (tự chuyển `active` <-> `waiting` / `paused_quota`), hoặc `@monitor`/UI.
- **Idempotency:** Hỗ trợ `client_request_id` (scope: `("swarm_update_member", swarm_id, client_request_id)`).
- **`EventType` phát ra (theo thứ tự tất định, chỉ phát event cho phần thực sự thay đổi):**
  1. `member.model_switched` (nếu `provider` hoặc `model` thay đổi)
  2. `member.state_changed` (nếu `state` thay đổi)
  3. `member.updated` (nếu `group_name`, `t3_thread_id`, `workspace_mode`, `worktree_path`, `branch_name`, `brief`, hoặc `metadata_patch` thay đổi)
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

- **Quy tắc nghiệp vụ:**
  - Nếu member hiện đang ở `state == "killed"` -> từ chối với `INVALID_STATE_TRANSITION` (killed là trạng thái kết thúc vĩnh viễn).
  - Nếu đổi `state` sang `paused_quota` mà có `reason`, lưu `reason` vào payload `member.state_changed`; không tự động reset `last_read_post_seq`.
  - Khi đổi model lúc đang `paused_quota`, caller có thể truyền đồng thời `provider`/`model` mới và `state: "active"` (hoặc `"waiting"`) trong cùng 1 lệnh -> phát `member.model_switched` trước rồi tới `member.state_changed`.

---

#### Tool 8: `swarm_kill_member`

- **Mục đích:** Kết thúc vĩnh viễn một member (theo `member_id` hoặc `name`) hoặc toàn bộ một nhóm (`group_name`).
- **Ai gọi:** `coordinator` hoặc người dùng qua UI/CLI.
- **Idempotency:** Hỗ trợ `client_request_id` (scope: `("swarm_kill_member", swarm_id, client_request_id)`).
- **`EventType` phát ra (theo thứ tự):**
  1. `member.killed` (cho từng member thực sự chuyển sang `killed`)
  2. `task.updated` (cho từng task `in_progress` bị giải phóng nếu `unassign_incomplete_tasks: true`)
  3. `board.posted` (chỉ khi `post_notice: true`, `kind: "system"`)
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

- **Quy tắc nghiệp vụ:**
  - Cấm kill thành viên có `role == "coordinator"` (`FORBIDDEN`). Muốn kết thúc swarm hãy dùng `swarm_control(action="close")`.
  - Nếu member đích đã `killed` trước đó, trả thành công idempotent với `killed_members: []` (không phát lại event).
  - Nếu `unassign_incomplete_tasks: true`, các task có `owner_member_id` thuộc member bị kill và `status` là `in_progress` hoặc `blocked` được chuyển về `status: "pending"`, `owner_member_id: null`.

---

#### Tool 9: `swarm_status`

- **Mục đích:** Cung cấp bức tranh tổng hợp nhanh cho Coordinator và `@monitor`: roster, số lượng `unread`, task đang giữ, member có dấu hiệu đứng yên (`stalled`), và số cảnh báo bounce budget.
- **Ai gọi:** Coordinator, `@monitor`, Worker, CLI (`t3-swarm status`).
- **Idempotency:** Read-only.
- **`EventType` phát ra:** Không có.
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

- **Quy tắc tính `is_stalled`:** Member có `state == "active"`, chưa `killed`, và `now - last_active_at >= swarm.config.stale_threshold_secs` (mặc định 180 giây). Member ở trạng thái `waiting` hoặc `paused_quota` không bao giờ bị đánh dấu `is_stalled`.

---

### 3.3 Nhóm Shared Board (2 tools)

#### Tool 10: `swarm_post` — *(Deep Dive)*

- **Mục đích:** Đăng một thông điệp công khai lên Shared Board của swarm, tự động phân giải `@name` / `@group` / `@all`, cập nhật read cursor/`unread`, chạy bộ bảo vệ **anti-ping-pong bounce budget**, và trả về danh sách `wake_targets` để Wake Bridge / Coordinator đánh thức đúng agent.
- **Ai gọi:** `coordinator`, `worker`, `verifier`, `monitor`, hoặc hệ thống thay mặt `user`/`system` (thông qua `POST /api/v1/swarms/:id/control`).
- **Idempotency:** Hỗ trợ `client_request_id` (scope: `("swarm_post", swarm_id, client_request_id)`).
- **`EventType` phát ra (cùng 1 transaction, theo đúng thứ tự):**
  1. `board.posted` (cho bài viết chính)
  2. `budget.exceeded` (chỉ khi phát hiện cặp peer vượt `max_bounce_budget`)
  3. `board.posted` (chỉ khi auto-post alert từ `system` tag `@coordinator` do vượt bounce budget hoặc target đang `paused_quota`)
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

##### Quy tắc xác thực tác giả & trạng thái swarm
- Nếu `kind == "user"` và không có `author_member_id`, gán `author_name = "user"`, `author_role = "user"`.
- Nếu `kind` là `"system"` hoặc `"alert"` và không có `author_member_id`, gán `author_name = "system"`, `author_role = "system"`.
- Các trường hợp còn lại bắt buộc truyền `author_member_id` hoặc `author_name` khớp member tồn tại (chưa `killed`).
- Nếu `swarm.status == "closed"` -> từ chối với `INVALID_STATE_TRANSITION`.
- Nếu `swarm.status == "paused"` -> chỉ cho phép `kind` thuộc `["user", "system", "alert"]`; các `kind` khác trả `SWARM_PAUSED` (`423`).

##### Thuật toán Parser & Phân giải `@mention`
1. **Tiền xử lý body (tránh false-positive):** Loại bỏ toàn bộ fenced code block (`` ```...``` ``) và inline code span (`` `...` ``) trước khi quét regex.
2. **Trích xuất token:** Áp dụng regex:
   ```text
   (?<![A-Za-z0-9_.-])@([a-z0-9][a-z0-9_-]{0,23})\b
   ```
   (Loại trừ địa chỉ email `foo@bar.com` hoặc import `@scope/pkg` vì có ký tự trước `@` hoặc `/` sau tên.) Lowercase toàn bộ, bỏ dấu `@` dẫn đầu, merge với mảng `mentions` tường minh và giữ thứ tự xuất hiện đầu tiên (deduplicated).
3. **Thứ tự ưu tiên phân giải (Resolution Precedence):**
   - **(1) `@all`:** Trỏ tới toàn bộ member trong swarm chưa `killed` (loại trừ `self_author`). Reason mặc định: `"all_mention"`.
   - **(2) Exact `member.name`:**
     - Nếu khớp member chưa `killed` -> chọn member đó (reason `"direct_mention"`).
     - Nếu khớp member đã `killed` -> ghi vào `unresolved_mentions` với `{ token, reason: "member_killed" }`.
   - **(3) `member.group_name`:** Trỏ tới tất cả member có `group_name == token` và chưa `killed` (loại trừ `self_author`). Nếu nhóm tồn tại nhưng mọi member đều đã `killed` -> ghi `{ token, reason: "group_empty" }`. Reason mặc định: `"group_mention"`.
   - **(4) Role fallback (`coordinator`, `verifier`, `monitor`):** Nếu `token` không khớp tên/nhóm trực tiếp mà trùng với 1 trong 3 role này -> chọn các member còn sống có `role == token`. Reason mặc định: `"role_mention"`.
   - **(5) Không khớp:** Ghi vào `unresolved_mentions` với `{ token, reason: "not_found" }`.
4. **Ngữ cảnh `reply_to_seq`:** Nếu bài đăng có `reply_to_seq` trỏ tới bài viết hợp lệ của một member sống (khác tác giả) và người đó chưa có mặt trong danh sách target, thêm vào ứng viên wake với `reason: "reply_to_post"`.
5. **Riêng `kind == "user"`:** Nếu bài `user` không `@mention` ai, tự động gắn target mặc định là `coordinator` với `reason: "user_post"`.

##### Theo dõi Read Cursor & `unread` per Member
- Mỗi member có con trỏ `last_read_post_seq` (kiểu `i64`, khởi tạo theo `current_post_seq` của swarm **ngay trước** bài `brief` được đăng lúc `swarm_add_member`).
- Khi member `M` đăng bài mới với `post_seq = P`:
  - `M.last_read_post_seq` tự động cập nhật thành `max(M.last_read_post_seq, P)` và `M.last_active_at = now`.
- **Công thức tính `unread`:**
  ```sql
  -- Tổng số bài chưa đọc (không tính bài do chính M đăng)
  SELECT COUNT(*) FROM board_posts
  WHERE swarm_id = ?1 AND post_seq > ?2
    AND (author_member_id IS NULL OR author_member_id != ?3);

  -- Số bài chưa đọc có tag trực tiếp/gián tiếp M
  SELECT COUNT(*) FROM board_posts p
  WHERE p.swarm_id = ?1 AND p.post_seq > ?2
    AND (p.author_member_id IS NULL OR p.author_member_id != ?3)
    AND EXISTS (
      SELECT 1 FROM json_each(p.resolved_member_ids) WHERE value = ?3
    );
  ```

##### Bộ bảo vệ Anti-Ping-Pong Bounce Budget Guard
- Mục đích: ngăn hai agent (ví dụ `worker-1` <-> `verifier-1`) rơi vào vòng lặp hỏi-đáp vô hạn đốt quota token.
- **Điều kiện áp dụng:** Chỉ đếm khi **cả hai** đầu (`author` và `target` trực tiếp qua `@name` / `reply_to_seq`) đều là member không thuộc `{coordinator, monitor}` và không phải pseudo-author `{user, system}`. Broadcast `@all` không cộng dồn bounce pair.
- **Khóa cặp không thứ tự:** `pair_key = (min(author.name, target.name), max(author.name, target.name))`.
- **Cửa sổ trượt:** `window_secs = swarm.config.bounce_window_secs` (mặc định `600s`).
- **Đếm lượt đổi chiều (alternating turns):** Trong cùng `window_secs`, khi hướng truyền đảo chiều (`A -> B` rồi `B -> A`), `bounce_count` tăng lên `+1`. (Gửi liên tiếp cùng chiều `A -> B`, `A -> B` không tăng bounce.)
- **Khi `bounce_count > swarm.config.max_bounce_budget` (mặc định `6`):**
  1. **Vẫn lưu bài viết chính** (`board.posted`) để không mất dấu lịch sử hội thoại.
  2. **Phát sự kiện `budget.exceeded`** với `{ pair, bounce_count, max_bounce_budget, window_secs, window_start_at, escalated_to: "coordinator" }`.
  3. **Tự động đăng 1 bài `alert` từ `system`** (`kind: "alert"`, `author_name: "system"`, tag `@coordinator`, phát thêm 1 `board.posted`) mô tả cặp ping-pong và khuyến nghị can thiệp.
  4. **Chặn đánh thức peer gây lặp:** Gỡ `target` khỏi `wake_targets` và đưa vào `suppressed_targets` với `reason: "budget_exceeded"`.
  5. **Escalate về `coordinator`:** Chèn `coordinator` vào `wake_targets` với `reason: "budget_exceeded_escalation"`.
- **Cơ chế reset:** Khi `coordinator` hoặc `user` đăng bất kỳ bài nào nhắc tới một trong hai member của cặp (hoặc gọi `swarm_control(action="resume")`), `bounce_count` của cặp đó reset về `0`.

##### Quy tắc sinh mảng `wake_targets`
Mỗi phần tử trong `wake_targets` có đúng 6 trường chuẩn:
`{ member_id, name, role, t3_thread_id, state, reason }`.

| Trạng thái target `M` | Đưa vào | Xử lý bổ sung |
| --- | --- | --- |
| `M.member_id == author.member_id` | `skipped_targets` (`"self_author"`) | Không tự đánh thức chính mình |
| `M.state == "killed"` | `skipped_targets` (`"killed"`) | Đồng thời ghi `unresolved_mentions` nếu tag bằng `@name` |
| Bị chặn bởi bounce budget | `suppressed_targets` (`"budget_exceeded"`) | Thêm `coordinator` vào `wake_targets` (`"budget_exceeded_escalation"`) |
| `M.state == "paused_quota"` | `skipped_targets` (`"paused_quota"`) | Tự động thêm `coordinator` vào `wake_targets` (`"target_paused_quota"`) để người điều phối quyết định switch model |
| `M.state == "waiting"` | `wake_targets` (reason gốc) | Đánh thức ngay qua Wake Mode A/B (`03-t3-integration-and-skill.md`) |
| `M.state == "active"` | `wake_targets` (`"mentioned_while_active"` hoặc `"brief_assigned"` nếu là brief mới) | Agent đang bận: đánh thức mềm/queue notification; worker đọc lại board trước khi kết thúc lượt |

---

#### Tool 11: `swarm_board_read`

- **Mục đích:** Đọc các bài đăng trên Shared Board theo con trỏ `since_seq` hoặc chỉ đọc `unread` / `@mentions` của riêng một member; mặc định tự động tịnh tiến `last_read_post_seq`.
- **Ai gọi:** Mọi member (`coordinator`, `worker`, `verifier`, `monitor`), UI, CLI.
- **Idempotency:** Read-mostly; thao tác `mark_read: true` chỉ cập nhật `last_read_post_seq = max(current, highest_returned_post_seq)` nên idempotent tự nhiên.
- **`EventType` phát ra:** Không có.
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

- **Quy tắc nghiệp vụ:**
  - Nếu `unread_only: true` hoặc `mentions_me_only: true`, bắt buộc truyền `reader_member_id` hoặc `reader_name` (`INVALID_ARGUMENT` nếu thiếu).
  - Nếu `mark_read: true` và không truyền `reader_*`, server bỏ qua bước cập nhật cursor và trả `new_read_cursor: null`.
  - Khi còn nhiều hơn `limit` bài (`has_more: true`), `new_read_cursor` chỉ tiến tới `post_seq` của bài **cuối cùng trong trang hiện tại**, bảo đảm không bị bỏ sót bài chưa đọc ở trang kế tiếp.

---

### 3.4 Nhóm Task List & DAG (5 tools)

#### Tool 12: `swarm_task_create`

- **Mục đích:** Tạo một task mới trong Task List của swarm và tùy chọn khai báo ngay các cạnh phụ thuộc `depends_on` (được kiểm tra chu trình nguyên tử).
- **Ai gọi:** `coordinator` hoặc `worker` (khi cần tách subtask con).
- **Idempotency:** Hỗ trợ `client_request_id` (scope: `("swarm_task_create", swarm_id, client_request_id)`).
- **`EventType` phát ra (cùng 1 transaction):**
  1. `task.created`
  2. `task.dep_added` (1 event cho mỗi phần tử duy nhất trong `depends_on`)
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

- **Quy tắc nghiệp vụ:** Mọi `task_id` trong `depends_on` phải tồn tại sẵn và không chứa chính `task_id` mới tạo (self-loop trả `CYCLE_DETECTED`).

---

#### Tool 13: `swarm_task_update`

- **Mục đích:** Cập nhật trạng thái, chủ sở hữu (claim/reassign), độ ưu tiên, nội dung hoặc `result_summary` của một task; hỗ trợ optimistic concurrency qua `expected_status` và tự tính danh sách `newly_ready_tasks` khi task chuyển sang `done`.
- **Ai gọi:** `coordinator`, `worker` (claim & hoàn tất task), `@verifier` (chuyển `in_review` -> `done` hoặc trả về `in_progress`/`blocked`).
- **Idempotency:** Hỗ trợ `client_request_id` (scope: `("swarm_task_update", swarm_id, client_request_id)`).
- **`EventType` phát ra:** `task.updated` (chỉ phát khi thực sự có thay đổi).
- **Error codes:** `INVALID_ARGUMENT`, `SWARM_NOT_FOUND`, `TASK_NOT_FOUND`, `MEMBER_NOT_FOUND`, `INVALID_STATE_TRANSITION`, `SWARM_PAUSED`, `IDEMPOTENCY_CONFLICT`, `INTERNAL_ERROR`.

##### Ma trận chuyển trạng thái `TaskStatus` hợp lệ

| Từ trạng thái | Được phép chuyển sang | Ghi chú |
| --- | --- | --- |
| `pending` | `in_progress`, `blocked`, `cancelled` | Chuyển `in_progress` yêu cầu mọi `depends_on` đều `done` (trừ khi `force: true`) |
| `in_progress` | `pending`, `in_review`, `blocked`, `done`, `cancelled` | Trả về `pending` khi unassign / nhả claim |
| `in_review` | `in_progress`, `blocked`, `done`, `cancelled` | `@verifier` trả về `in_progress` nếu cần sửa |
| `blocked` | `pending`, `in_progress`, `cancelled` | Mở chặn sau khi gỡ nguyên nhân |
| `done` | `in_progress` (chỉ khi `force: true`) | Mặc định terminal |
| `cancelled` | `pending` (chỉ khi `force: true`) | Mặc định terminal |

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

- **Quy tắc nghiệp vụ:** Khi `status` chuyển sang `"done"`, `completed_at = now` và server tính các task downstream đang `"pending"` nay đã có toàn bộ `depends_on` ở `"done"` để trả về trong `newly_ready_tasks`.

---

#### Tool 14: `swarm_task_list`

- **Mục đích:** Liệt kê task và toàn bộ cạnh phụ thuộc DAG của swarm với bộ lọc linh hoạt theo `statuses`, `owner`, `group_name`, hoặc `only_ready`.
- **Ai gọi:** Coordinator, Worker, `@verifier`, `@monitor`, MCP App, CLI.
- **Idempotency:** Read-only.
- **`EventType` phát ra:** Không có.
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

- **Mục đích:** Thêm (`add`) hoặc gỡ (`remove`) cạnh phụ thuộc `task_id` phụ thuộc vào `depends_on_task_id` trong Task DAG, kiểm tra chu trình bằng DFS/Kahn trước khi ghi.
- **Ai gọi:** `coordinator` (hoặc `worker` khi chia lại phụ thuộc subtask).
- **Idempotency:** Hỗ trợ `client_request_id` (scope: `("swarm_task_dep", swarm_id, client_request_id)`). Ngoài ra bản thân `add`/`remove` cạnh trùng/không tồn tại là idempotent (`changed: false`, không phát event trùng).
- **`EventType` phát ra:** `task.dep_added` (khi `action == "add"` và `changed == true`) hoặc `task.dep_removed` (khi `action == "remove"` và `changed == true`).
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

- **Thuật toán chống chu trình:** Trong transaction `IMMEDIATE`, kiểm tra `task_id == depends_on_task_id` (self-loop). Nếu khác, chạy DFS từ `depends_on_task_id` đi ngược theo các cạnh `depends_on`; nếu chạm tới `task_id`, hoàn tác và trả `CYCLE_DETECTED` (`422`) với `details.cycle` là đường đi cụ thể (ví dụ `["tsk_01", "tsk_02", "tsk_03", "tsk_01"]`).

---

#### Tool 16: `swarm_task_ready`

- **Mục đích:** Trả về tập biên các task sẵn sàng thực thi (**ready frontier**): `status == "pending"` và toàn bộ `depends_on` đều đã ở trạng thái `"done"`.
- **Ai gọi:** Coordinator, Worker (tìm task tiếp theo để claim bằng `swarm_task_update` kèm `expected_status: "pending"`).
- **Idempotency:** Read-only.
- **`EventType` phát ra:** Không có.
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

- **Thứ tự sắp xếp xác định:** `priority DESC, created_at ASC, task_id ASC`.

---

### 3.5 Nhóm UI / MCP App (1 tool)

#### Tool 17: `swarm_open_ui`

- **Mục đích:** Mở dashboard tương tác `t3-swarm` trực tiếp trong MCP App frame (host hỗ trợ **SEP-1865 `io.modelcontextprotocol/ui`**) thông qua metadata `_meta.ui.resourceUri = "ui://t3-swarm/dashboard"`, đồng thời trả về đường dẫn Preview Panel (`http://127.0.0.1:<port>/swarm/<swarm_id>`) và `inline-html` cho các host chỉ hỗ trợ text/browser.
- **Ai gọi:** Coordinator (sau khi khởi tạo swarm hoặc khi người dùng yêu cầu xem trực quan), người dùng, hoặc chính MCP App (khi đổi swarm đang focus).
- **Idempotency:** Read-only (không thay đổi DB, không phát event).
- **`EventType` phát ra:** Không có.
- **Tool Descriptor `_meta` (bắt buộc trong `tools/list`):**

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

- **Fallback Text (`content[0].text`) cho host chưa hỗ trợ SEP-1865:**
  ```markdown
  ### t3-swarm Dashboard — <title> (`<swarm_id>`)
  - **Status:** `<status>` | **Members:** <active>/<total> active (<paused_quota> quota-paused) | **Tasks:** <done>/<total> done | **Events:** `seq=<latest_event_seq>`
  - **Preview Panel / Browser UI:** http://127.0.0.1:<port>/swarm/<swarm_id>?tab=<initial_tab>
  - **Static Inline HTML (T3 `html_render`):** http://127.0.0.1:<port>/api/v1/swarms/<swarm_id>/inline-html
  - **MCP App Resource:** `ui://t3-swarm/dashboard` (`text/html;profile=mcp-app`)
  ```

---

## 4. Triển khai MCP Apps (SEP-1865 `io.modelcontextprotocol/ui`) & Resources trong `rmcp`

### 4.1 Đàm phán Extension `io.modelcontextprotocol/ui`

Trong handshake MCP `initialize`, server khai báo hỗ trợ `tools` và `resources`, đồng thời advertise extension SEP-1865 nếu client cũng hỗ trợ (kiểm tra `capabilities.extensions["io.modelcontextprotocol/ui"]`):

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

- Host **có** `io.modelcontextprotocol/ui` -> render `ui://t3-swarm/dashboard` trong sandboxed `iframe` (`McpAppFrame`) và đẩy kết quả của `swarm_open_ui` qua thông báo JSON-RPC `ui/notifications/tool-result`.
- Host **không có** `io.modelcontextprotocol/ui` -> hiển thị trực tiếp `content[0].text` (Markdown fallback chứa URL `http://127.0.0.1:<port>/swarm/<swarm_id>` và `/api/v1/swarms/<swarm_id>/inline-html`).

### 4.2 Cấu hình `_meta.ui.csp` cho `ui://t3-swarm/dashboard`

Do sandbox `iframe` của SEP-1865 mặc định **chặn toàn bộ** network/resource bên ngoài (default-deny), resource `ui://t3-swarm/dashboard` trả về HTML single-file đã nhúng inline JS/CSS qua `rust-embed`, kèm `_meta.ui.csp` chỉ mở đúng loopback origin của daemon hiện tại:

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

*(Chú ý: port `4731` được thay động bằng `state.bound_port` thực tế tại runtime — kể cả khi fallback sang ephemeral port. Trường hợp một host chặt chẽ vẫn chặn `ws://127.0.0.1:<port>` dù đã khai báo `connectDomains`, MCP App UI tự động degrade sang cơ chế RPC bridge qua host `postMessage` gọi `tools/call` (`swarm_get`, `swarm_control`, `swarm_post`, `swarm_task_update`) và `resources/read` (`swarm://<swarm_id>/snapshot`).)*

### 4.3 Danh sách MCP Resources chuẩn

| URI | Loại | MIME Type | Nội dung |
| --- | --- | --- | --- |
| `ui://t3-swarm/dashboard` | Resource tĩnh | `text/html;profile=mcp-app` | Single-file Preact dashboard bundle từ `rust-embed` + `_meta.ui.csp` |
| `swarm://list` | Resource tĩnh | `application/json` | Kết quả JSON `{ swarms, next_cursor: null, total_matching }` (tối đa 100 swarm gần nhất) |
| `swarm://<swarm_id>/snapshot` | Resource template | `application/json` | Snapshot đầy đủ giống `GET /api/v1/swarms/:id/snapshot` |

### 4.4 Mẫu triển khai Rust `rmcp` (`crates/t3-swarm-server/src/mcp.rs`)

> Lưu ý: Tùy phiên bản minor của `rmcp` (`0.16+`), tên helper type (`Meta`, `JsonObject`, `RequestContext<RoleServer>`, `ServerInfo`) giữ nguyên cấu trúc như mẫu chuẩn bên dưới.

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
    // Mỗi tool ủy quyền thẳng xuống self.state.service.<method>(params).await
    // và chuyển SwarmError -> domain_err_result(err).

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

    // Hook list_tools để gắn chính xác _meta.ui.resourceUri lên tool swarm_open_ui
    // (không phụ thuộc macro #[tool] có hỗ trợ trường _meta hay chưa).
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
    // Auth middleware kiểm tra Authorization: Bearer <token> áp riêng cho /mcp
    base_router.nest_service("/mcp", mcp_service)
}
```

### 4.5 Chu trình thông điệp Host <-> MCP App (`postMessage` JSON-RPC 2.0)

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
    Note over Frame,Daemon: Nếu CSP host chặn loopback WS -> Frame fallback gọi host tools/call (swarm_get / swarm_control)
```

---
## 5. Hợp đồng HTTP REST API & WebSocket

### 5.1 Bảo mật Loopback, CORS & Xác thực

- **Bind address:** Mặc định chỉ lắng nghe `127.0.0.1:<port>` (không expose ra LAN).
- **Xác thực theo nhóm endpoint:**
  1. **`GET /healthz`:** Public loopback (không cần token) để `t3-swarm mcp` và health probe kiểm tra phiên bản.
  2. **`/mcp` (`POST`/`GET`/`DELETE`):** Bắt buộc header `Authorization: Bearer <token>` khớp `daemon.json.token` (so sánh constant-time).
  3. **Browser / T3 Preview Panel (`GET /`, `GET /swarm/:swarm_id`):** Không lộ `daemon.json.token` trên URL hay HTML. Khi server trả `index.html`, server cấp cookie `t3_swarm_session=<hmac_session>; HttpOnly; SameSite=Strict; Path=/` và nhúng meta tag `<meta name="t3-swarm-csrf" content="<csrf_nonce>">` vào DOM.
  4. **`GET /api/v1/swarms/**`, `GET /api/v1/swarms/:id/inline-html`, `WS /api/v1/swarms/:id/ws`:** Chấp nhận **hoặc** `Authorization: Bearer <token>` **hoặc** cookie `t3_swarm_session` hợp lệ. Riêng mutation `POST /api/v1/swarms/:id/control` khi xác thực bằng cookie bắt buộc kèm header `X-T3-Swarm-CSRF: <csrf_nonce>` để chống CSRF từ website khác trên máy.
- **Kiểm tra `Origin` (DNS Rebinding & CSWSH protection):** Từ chối mọi request HTTP/WS có header `Origin` không thuộc tập `http://127.0.0.1:<port>` hoặc `http://localhost:<port>` với `403 FORBIDDEN`. (Ngoại lệ: request từ `McpAppFrame` với `Origin: null` chỉ được phép khi mang token hợp lệ hoặc query `?app_ticket=<short_lived_signed_ticket>` — hoặc dùng fallback `postMessage` bridge.)
- **Mọi lỗi REST trả JSON `ErrorEnvelope`** (xem mục 1.2 & 1.3) kèm `Content-Type: application/json; charset=utf-8`.

---

### 5.2 Bảng tổng hợp & Chi tiết 10 HTTP/WebSocket Routes

Toàn bộ route khớp chính xác [`00-conventions.md`](./00-conventions.md):

#### Route 1: `POST / GET / DELETE /mcp`
- Streamable HTTP MCP endpoint (`rmcp::transport::streamable_http_server::StreamableHttpService`). Phục vụ 17 MCP tools, `ui://t3-swarm/dashboard`, `swarm://list`, và `swarm://<swarm_id>/snapshot`.

#### Route 2: `GET /` và Route 3: `GET /swarm/:swarm_id`
- Phục vụ SPA từ `rust-embed` (`ui/dist/index.html`) kèm `Cache-Control: no-store`, cookie `t3_swarm_session`, và thẻ `<meta name="t3-swarm-csrf" content="...">`.
- `GET /` mở danh sách swarms / tự chọn swarm cập nhật gần nhất; `GET /swarm/:swarm_id` mở thẳng swarm tương ứng (hỗ trợ query `?tab=board|roster|tasks|graph&seq=<n>`).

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
  - `status` (optional, lặp lại hoặc phân tách dấu phẩy, ví dụ `?status=active,paused`)
  - `repo_root` (optional)
  - `limit` (`1..=100`, mặc định `20`)
  - `cursor` (optional base64url keyset cursor)
- **HTTP Status:** `200 OK` | `400 INVALID_ARGUMENT` | `401 UNAUTHORIZED`
- **Response Schema:** Giống output của tool `swarm_list` (`swarms` là mảng `$defs/SwarmSummary`):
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
  - `include_killed` (`boolean`, mặc định `true`)
  - `posts_limit` (`0..=2000`, mặc định `500`; `0` để không trả bài)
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
  - `since_seq` (`integer >= 0`, mặc định `0`): trả về các event có `event_seq > since_seq`.
  - `to_seq` (optional `integer >= since_seq`): chặn trên phục vụ replay window.
  - `limit` (`1..=2000`, mặc định `500`).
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
*(Full payload schema cho tất cả 17 event xem mục 6.)*

#### Route 8: `POST /api/v1/swarms/:id/control`
- **Mục đích:** Điểm vào duy nhất cho mọi hành động điều khiển từ người dùng trên Dashboard UI / Preview Panel / CLI: `pause`, `resume`, `close`, `user_post`, `kill_member`, `switch_model`.
- **Headers:** `Content-Type: application/json`, plus (`Authorization: Bearer <token>` OR cookie `t3_swarm_session` + `X-T3-Swarm-CSRF`).
- **Idempotency:** Hỗ trợ `client_request_id` (scope: `("http_control", swarm_id, client_request_id)`).
- **HTTP Status:** `200 OK` | `400 INVALID_ARGUMENT` | `401 UNAUTHORIZED` | `403 FORBIDDEN` | `404 SWARM_NOT_FOUND` / `MEMBER_NOT_FOUND` | `409 INVALID_STATE_TRANSITION` / `IDEMPOTENCY_CONFLICT` | `500 INTERNAL_ERROR`
- **Request Body JSON Schema (discriminated union theo `action`):**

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
- **Mục đích:** Xuất file HTML tĩnh tự chứa (self-contained, inline CSS + SVG diagram của topology & DAG + bảng board/tasks, **không** chứa external script hay network call) tương thích trực tiếp với tool `html_render` / `html_preview` của T3 Code.
- **Query Params:**
  - `seq` (optional `integer >= 0`): dựng snapshot tại đúng `event_seq` chỉ định (phục vụ nhúng ảnh tĩnh một mốc replay).
  - `theme` (`dark` | `light`, mặc định `dark`).
- **Response Headers:** `Content-Type: text/html; charset=utf-8`, `Content-Security-Policy: default-src 'none'; style-src 'unsafe-inline'; img-src data:;`, `Cache-Control: no-store`.
- **HTTP Status:** `200 OK` | `400 EVENT_SEQ_OUT_OF_RANGE` | `401 UNAUTHORIZED` | `404 SWARM_NOT_FOUND`

#### Route 10: `WS /api/v1/swarms/:id/ws?since_seq=<n>`
- Đặc tả chi tiết tại mục 5.3.

---

### 5.3 Đặc tả WebSocket Realtime Stream (`WS /api/v1/swarms/:id/ws?since_seq=<n>`)

#### Thuật toán Subscribe-Before-Query (chống mất/lặp event lúc kết nối)
1. Xác thực bearer token hoặc session cookie + kiểm tra `Origin`.
2. Kiểm tra `swarm_id` tồn tại và `since_seq >= 0` (nếu sai trả HTTP `404` / `400` trước khi upgrade).
3. Đăng ký `rx = broadcast_tx.subscribe()` **TRƯỚC KHI** truy vấn SQLite.
4. Truy vấn toàn bộ event lịch sử từ SQLite với `WHERE swarm_id = ? AND event_seq > since_seq ORDER BY event_seq ASC LIMIT 2000`.
5. Gửi frame `hello`, tiếp theo lần lượt gửi các event lịch sử (nếu còn `> 2000`, lặp phân trang tới hết), đánh dấu `synced_seq = max_sent_seq`, rồi gửi `catchup_complete`.
6. Chuyển sang vòng lặp live đọc từ `rx`:
   - Bỏ qua mọi event có `event_seq <= synced_seq` (dedup vùng chồng lấp).
   - Nếu nhận được `event.event_seq > synced_seq + 1` (phát hiện hổng chuỗi) -> gửi `resync_required` với `{ expected_seq: synced_seq + 1, actual_seq: event.event_seq }` và client gọi `GET /api/v1/swarms/:id/events?since_seq=<synced_seq>`.
   - Nếu `rx.recv()` trả `RecvError::Lagged(dropped)` -> gửi `resync_required` với `{ expected_seq: synced_seq + 1, dropped_count: dropped }`.

#### Heartbeat & Ping/Pong
- **Server -> Client (mỗi `25s`):** Gửi RFC 6455 `Ping` frame. Nếu sau `10s` không nhận `Pong` (hoặc bất kỳ app frame nào), server đóng kết nối với close code `4008` (`HeartbeatTimeout`).
- **App-level JSON Ping/Pong:** Client (đặc biệt trong webview/iframe không can thiệp được control frame RFC 6455) gửi `{ "type": "ping", "ts": 1766935800000 }`, server trả ngay `{ "type": "pong", "ts": 1766935800000, "latest_event_seq": 42 }`.

#### Định dạng Wire Frame (TypeScript)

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
  event: SwarmEvent; // EventEnvelope<Payload> — xem mục 6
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

#### Chiến lược Reconnect phía Client
- Lưu `last_seen_event_seq` tăng dần (monotonic, chỉ nhận event có `event_seq == last_seen_event_seq + 1`).
- Khi đứt kết nối, backoff mũ kèm jitter: `500ms -> 1s -> 2s -> 4s -> 8s -> 15s (max)`, mở lại `WS /api/v1/swarms/:id/ws?since_seq=<last_seen_event_seq>`.
- Nếu nhận `resync_required` hoặc bị gap bất kỳ, client pause áp dụng live buffer, gọi `GET /api/v1/swarms/:id/events?since_seq=<last_seen_event_seq>` lặp tới `has_more: false`, sau đó xả tiếp buffer.

#### Bảng WebSocket Close Codes
| Code | Tên | Ý nghĩa | Client nên reconnect? |
| :---: | --- | --- | :---: |
| `1000` | Normal Closure | Client tự đóng khi đổi tab/swarm | Không |
| `1001` | Going Away | Daemon đang shutdown/restart | Có (backoff) |
| `4000` | `InvalidMessage` | Client gửi JSON không hợp lệ | Không |
| `4001` | `Unauthorized` | Token/session hết hạn hoặc thiếu | Tải lại session rồi retry |
| `4004` | `SwarmNotFound` | Swarm không tồn tại | Không |
| `4008` | `HeartbeatTimeout` | Quá `10s` không phản hồi ping | Có |
| `4009` | `SlowConsumer` | Bộ đệm `broadcast` tràn liên tiếp | Có (catch-up qua REST trước) |

---

## 6. Full JSON Wire Schema cho TẤT CẢ 17 `EventType` (Deterministic Graph Replay)

### 6.1 Khung `EventEnvelope` chuẩn & Bất biến Replay

Mỗi sự kiện ghi vào bảng `events` của SQLite và phát qua `GET /events` / `WS /ws` đều có khung ngoài bất biến:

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

**Bất biến Deterministic Graph Replay:**
1. `event_seq` tăng đơn điệu chặt (`1, 2, 3, ...`) trên mỗi swarm — là **đồng hồ chuẩn duy nhất** (không bao giờ sắp xếp replay theo `occurred_at`).
2. `reduce(empty_state, events[1..=k]) == snapshot_at(k)` với mọi `k` (kết quả trên UI, `inline-html?seq=k`, và backend luôn giống hệt nhau từng bit logic).
3. Mọi event đột biến trạng thái (`swarm.updated`, `member.updated`, `member.state_changed`, `member.model_switched`, `task.updated`) mang đủ cả `previous` lẫn `patch` (hoặc snapshot bản ghi) để frontend có thể tua **tới hoặc lùi** (scrubbing `k -> k-1` và `k -> k+1`) ở độ phức tạp `O(1)` mỗi bước mà không cần dựng lại từ đầu.

---

### 6.2 Payload Schema & Ví dụ JSON cho từng trong 17 `EventType`

#### 1. `swarm.created`
- **Phát ra từ:** `swarm_init`
- **Reducer effect:** Khởi tạo `state.swarm` từ `payload.swarm`, đặt `latest_event_seq = event_seq`.
- **Payload Schema:**
  ```json
  {
    "type": "object",
    "additionalProperties": false,
    "required": ["swarm"],
    "properties": { "swarm": { "$ref": "#/$defs/SwarmDetail" } }
  }
  ```
- **Ví dụ:**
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
- **Phát ra từ:** `swarm_update`
- **Reducer effect:** Áp dụng `payload.patch` (forward) hoặc `payload.previous` (backward) lên `state.swarm`.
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
- **Ví dụ:**
  ```json
  {
    "changed_fields": ["config", "title"],
    "previous": { "title": "t3-swarm Spec Sprint", "config": { "max_bounce_budget": 6 } },
    "patch": { "title": "t3-swarm Spec Sprint v1", "config": { "max_bounce_budget": 4 } }
  }
  ```

#### 3. `swarm.paused`
- **Phát ra từ:** `swarm_control(action="pause")`, `POST /control(action="pause")`
- **Reducer effect:** Chuyển `state.swarm.status` -> `"paused"` (backward -> `previous_status`).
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
- **Ví dụ:** `{ "previous_status": "active", "reason": "Waiting for user approval on schema contract." }`

#### 4. `swarm.resumed`
- **Phát ra từ:** `swarm_control(action="resume")`, `POST /control(action="resume")`
- **Reducer effect:** Chuyển `state.swarm.status` -> `"active"` (backward -> `"paused"`).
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
- **Ví dụ:** `{ "previous_status": "paused", "reason": "Contract approved, resume shards.", "reset_bounce_pairs": 1 }`

#### 5. `swarm.closed`
- **Phát ra từ:** `swarm_control(action="close")`, `POST /control(action="close")`
- **Reducer effect:** Đặt `state.swarm.status = final_status` (`"closed"` hoặc `"completed"`), `closed_at = occurred_at`.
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
- **Ví dụ:** `{ "previous_status": "active", "final_status": "completed", "reason": "All specs verified.", "killed_member_ids": ["mem_01jfk8y22aaa", "mem_01jfk8y22bbb"] }`

#### 6. `member.added`
- **Phát ra từ:** `swarm_init` (cho `coordinator`), `swarm_add_member`
- **Reducer effect:** Chèn `payload.member` vào `state.members[member_id]` (vẽ node mới trên Graph Visualize; backward -> xóa node).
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
- **Ví dụ:**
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
- **Phát ra từ:** `swarm_update_member` (khi thay đổi các trường metadata/workspace/thread ngoài `state` và `provider`/`model`).
- **Reducer effect:** Merge `payload.patch` (forward) hoặc `payload.previous` (backward) vào `state.members[member_id]`.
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
- **Ví dụ:**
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
- **Phát ra từ:** `swarm_update_member`, `POST /control(action="switch_model", resume_from_quota=true)`
- **Reducer effect:** Cập nhật `state.members[member_id].state = next_state` (backward -> `previous_state`).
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
- **Ví dụ:** `{ "member_id": "mem_01jfk8y22ccc", "name": "worker-1", "previous_state": "active", "next_state": "paused_quota", "reason": "HTTP 429 rate limit exhausted." }`

#### 9. `member.model_switched`
- **Phát ra từ:** `swarm_update_member`, `POST /control(action="switch_model")`
- **Reducer effect:** Cập nhật `provider` & `model` của `state.members[member_id]` (vẽ badge đổi model trên timeline/node).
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
- **Ví dụ:**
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
- **Phát ra từ:** `swarm_kill_member`, `swarm_control(action="close")`, `POST /control(action="kill_member"|"close")`
- **Reducer effect:** Đặt `state.members[member_id].state = "killed"`, `killed_at = occurred_at` (backward -> `previous_state`, `killed_at = null`).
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
- **Ví dụ:** `{ "member_id": "mem_01jfk8y22ddd", "name": "worker-2", "previous_state": "waiting", "reason": "Shard completed.", "released_task_ids": [] }`

#### 11. `board.posted`
- **Phát ra từ:** `swarm_init` (nếu có `initial_brief`), `swarm_add_member` (auto-brief), `swarm_post`, `swarm_control`, `swarm_kill_member`, `POST /control(action="user_post")`, và auto-alert hệ thống.
- **Reducer effect:** Thêm `payload.post` vào `state.posts`, tạo animation message pulse trên cạnh `author -> target` của Graph Replay (backward -> pop bài theo `post_seq`).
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
- **Ví dụ:**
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
- **Phát ra từ:** `swarm_task_create`, `swarm_add_member` (sharded `tasks` khi `auto_create_tasks: true`)
- **Reducer effect:** Chèn `payload.task` vào `state.tasks[task_id]` (backward -> xóa task).
- **Payload Schema:**
  ```json
  {
    "type": "object",
    "additionalProperties": false,
    "required": ["task"],
    "properties": { "task": { "$ref": "#/$defs/TaskRecord" } }
  }
  ```
- **Ví dụ:**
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
- **Phát ra từ:** `swarm_task_update`, `swarm_add_member` (khi gán owner cho task sẵn có), `swarm_kill_member` (khi giải phóng task)
- **Reducer effect:** Áp dụng `payload.patch` (forward) hoặc `payload.previous` (backward) lên `state.tasks[task_id]` và tính lại `is_ready` / `blocked_by` của các task downstream.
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
- **Ví dụ:**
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
- **Phát ra từ:** `swarm_task_create` (khi có `depends_on`), `swarm_task_dep(action="add")`
- **Reducer effect:** Thêm cạnh `(task_id, depends_on_task_id)` vào `state.dependencies` và cập nhật `depends_on`/`is_ready` (backward -> gỡ cạnh).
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
- **Ví dụ:** `{ "task_id": "tsk_05", "depends_on_task_id": "tsk_02" }`

#### 15. `task.dep_removed`
- **Phát ra từ:** `swarm_task_dep(action="remove")`
- **Reducer effect:** Gỡ cạnh `(task_id, depends_on_task_id)` khỏi `state.dependencies` và tính lại `is_ready` (backward -> thêm lại cạnh).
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
- **Ví dụ:** `{ "task_id": "tsk_05", "depends_on_task_id": "tsk_02" }`

#### 16. `monitor.nudged`
- **Phát ra từ:** `@monitor` watchdog (`tokio` interval trong `t3-swarm-server`) hoặc `swarm_control(action="nudge")`
- **Reducer effect:** Ghi nhận dấu hiệu pulse màu vàng trên node `target_member_id` và thêm entry vào event timeline (không thay đổi state CRUD).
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
- **Ví dụ:** `{ "target_member_id": "mem_01jfk8y22bbb", "target_name": "spec-2", "trigger": "stale_timeout", "idle_secs": 210, "unread_count": 2, "reason": "No activity for 210s while state=active." }`

#### 17. `budget.exceeded`
- **Phát ra từ:** Anti-ping-pong guard trong `swarm_post`
- **Reducer effect:** Tăng `state.budget_alerts_count`, tô cảnh báo đỏ trên cạnh nối cặp `pair` trong Graph Replay, liên kết với `alert_post_seq` để người dùng nhảy nhanh tới bài cảnh báo trên Board.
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
- **Ví dụ:**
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

### 6.3 Kiểu Discriminated Union sẵn dùng (TypeScript & Rust)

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

## 7. Ma trận đối chiếu chuẩn hóa (Conformance Matrix)

### 7.1 Toàn bộ 17 MCP Tools

| # | Nhóm | Tool | Idempotent (`client_request_id`) | `EventType` phát ra | Người gọi chính |
| :---: | --- | --- | :---: | --- | --- |
| 1 | Lifecycle | `swarm_init` | Có | `swarm.created`, `member.added`, optional `board.posted` | Coordinator, CLI |
| 2 | Lifecycle | `swarm_update` | Có | `swarm.updated` | Coordinator |
| 3 | Lifecycle | `swarm_get` | Read-only | — | All, UI, CLI |
| 4 | Lifecycle | `swarm_list` | Read-only | — | Coordinator, UI, CLI |
| 5 | Lifecycle | `swarm_control` | Có | `swarm.paused` / `swarm.resumed` / `member.killed` + `swarm.closed` / `monitor.nudged`, optional `board.posted` | Coordinator, Monitor (`nudge`), UI/CLI |
| 6 | Members | `swarm_add_member` | Có | `member.added`, optional `task.created`/`task.updated`, optional `board.posted` | Coordinator |
| 7 | Members | `swarm_update_member` | Có | `member.model_switched`, `member.state_changed`, `member.updated` | Coordinator, Member, Monitor, UI |
| 8 | Members | `swarm_kill_member` | Có | `member.killed`, optional `task.updated`, optional `board.posted` | Coordinator, UI |
| 9 | Members | `swarm_status` | Read-only | — | Coordinator, Monitor, Worker, CLI |
| 10 | Shared Board | `swarm_post` | Có | `board.posted`, optional `budget.exceeded` + alert `board.posted` | All members, User/System |
| 11 | Shared Board | `swarm_board_read` | Natural (cursor max) | — | All members, UI, CLI |
| 12 | Task List & DAG | `swarm_task_create` | Có | `task.created`, `task.dep_added` | Coordinator, Worker |
| 13 | Task List & DAG | `swarm_task_update` | Có | `task.updated` | Coordinator, Worker, Verifier |
| 14 | Task List & DAG | `swarm_task_list` | Read-only | — | All members, UI, CLI |
| 15 | Task List & DAG | `swarm_task_dep` | Có | `task.dep_added` / `task.dep_removed` | Coordinator, Worker |
| 16 | Task List & DAG | `swarm_task_ready` | Read-only | — | Coordinator, Worker |
| 17 | UI / MCP App | `swarm_open_ui` | Read-only | — | Coordinator, User, App |

### 7.2 Kiểm tra khớp `00-conventions.md`

| Hạng mục hợp đồng | Số lượng chuẩn | Trạng thái khớp trong `02-mcp-tools-and-api.md` |
| --- | :---: | --- |
| Crates (`t3-swarm-core`, `t3-swarm-server`, `t3-swarm-cli`) | 3 | Khớp 100% |
| Canonical Enums (`SwarmStatus`, `MemberRole`, `MemberState`, `WorkspaceMode`, `PostKind`, `TaskStatus`) | 6 | Khớp 100% |
| Canonical `EventType` (từ `swarm.created` đến `budget.exceeded`) | 17 | Khớp 100% (đủ schema + JSON + TS + Rust) |
| Canonical MCP Tools | 17 | Khớp 100% (đủ input/output schema, error, idempotency, events) |
| Canonical HTTP/WS Routes (`/mcp`, `/`, `/swarm/:swarm_id`, `/healthz`, `/api/v1/swarms`, `snapshot`, `events`, `control`, `inline-html`, `ws`) | 10 | Khớp 100% |
| Canonical MCP Resource URIs (`ui://t3-swarm/dashboard`, `swarm://list`, `swarm://<swarm_id>/snapshot`) | 3 | Khớp 100% |
