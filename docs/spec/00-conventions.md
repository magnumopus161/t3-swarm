# `t3-swarm` — Master Conventions & Shared Contract (`00-conventions.md`)

> Tài liệu này là **nguồn sự thật duy nhất (single source of truth)** cho toàn bộ bộ đặc tả kỹ thuật `t3-swarm`. Mọi tài liệu từ `01` đến `04` bắt buộc tuân thủ chính xác tên crate, đường dẫn, schema ID, enum, tên MCP tool, event type, và route HTTP/WebSocket định nghĩa tại đây.

---

## 1. Project Identity & Workspace Layout

- **Tên dự án / binary:** `t3-swarm` (`t3-swarm.exe` trên Windows)
- **Phiên bản spec:** `1.0.0`
- **Ngôn ngữ & Toolchain:** Rust Edition `2024` (tối thiểu `rustc 1.99+`), Node.js `24+` + `pnpm` cho bước build frontend tĩnh.
- **Triết lý đóng gói:** 1 binary duy nhất (`t3-swarm` / `t3-swarm.exe`) nhúng sẵn UI bundle qua `rust-embed`, kèm file `skill/SKILL.md` để tích hợp vào T3 Code mà không cần fork hay sửa core.

```text
t3-swarm/
├── Cargo.toml                         # Cargo workspace root
├── Cargo.lock
├── crates/
│   ├── t3-swarm-core/                 # Domain structs, ID types, state machine, @mention parser,
│   │                                  # DAG cycle detector, anti-ping-pong guard, SQLite WAL persistence
│   ├── t3-swarm-server/               # rmcp MCP server (17 tools + ui:// MCP App + swarm:// resources),
│   │                                  # axum HTTP/WS server, @monitor tokio watchdog,
│   │                                  # optional T3 local wake bridge, rust-embed UI assets
│   └── t3-swarm-cli/                  # CLI entrypoint: mcp | serve | status | open | stop
├── ui/                                # Vite + Preact + TypeScript (build -> ui/dist/, embedded via rust-embed)
│   ├── package.json
│   ├── vite.config.ts
│   └── src/
├── skill/
│   └── SKILL.md                       # Giao thức /swarm cho Coordinator, Worker, @verifier, @monitor
└── docs/
    └── spec/
        ├── README.md
        ├── 00-conventions.md          # Master contract (file này)
        ├── 01-architecture-and-schema.md
        ├── 02-mcp-tools-and-api.md
        ├── 03-t3-integration-and-skill.md
        └── 04-ui-and-graph-spec.md
```

### Trách nhiệm 3 crates
| Crate | Trách nhiệm | Phụ thuộc chính |
| --- | --- | --- |
| `t3-swarm-core` | Domain types, ID generators, state transitions, `@mention` parser, Kahn/DFS cycle detection, bounce budget guard, SQLite migrations & repository | `rusqlite` (`bundled`), `serde`, `serde_json`, `uuid`/`ulid`, `regex`, `thiserror`, `chrono` |
| `t3-swarm-server` | `rmcp` MCP Server (Streamable HTTP + `ui://` MCP App + `swarm://` resources), `axum` REST/WS server, `@monitor` watchdog (`tokio`), wake bridge, `rust-embed` UI | `t3-swarm-core`, `rmcp`, `axum`, `tokio`, `schemars`, `rust-embed`, `reqwest`, `tracing` |
| `t3-swarm-cli` | Binary `t3-swarm`: auto-daemon discovery/spawn, thin `stdio` proxy (`t3-swarm mcp`), `serve`, `status`, `open`, `stop` | `t3-swarm-server`, `clap`, `fs2`/`fd-lock`, `reqwest`, `tokio`, `tracing-subscriber` |

---

## 2. Runtime Paths, Daemon Discovery & Network Endpoints

### Đường dẫn runtime (`T3_SWARM_HOME`)
- **Env override:** `T3_SWARM_HOME`
- **Windows default:** `%LOCALAPPDATA%\t3-swarm\`
- **macOS / Linux default:** `$XDG_DATA_HOME/t3-swarm/` hoặc `~/.local/share/t3-swarm/`

Các file trong `T3_SWARM_HOME`:
- `swarm.db` (cùng `swarm.db-wal`, `swarm.db-shm`): SQLite database (`journal_mode = WAL`, `synchronous = NORMAL`, `busy_timeout = 5000`, `foreign_keys = ON`)
- `daemon.lock`: OS advisory lock đảm bảo chỉ có đúng 1 daemon đang chạy trên mỗi `T3_SWARM_HOME`
- `daemon.json`: file discovery ghi atomic (write temp + rename), schema:
  ```json
  {
    "pid": 12345,
    "port": 4731,
    "token": "<32-byte-hex-random-token>",
    "started_at": "2026-12-28T15:20:00Z",
    "version": "1.0.0"
  }
  ```

### Network Binding & Loopback Security
- **Bind host:** `127.0.0.1` (mặc định, chỉ loopback — không bind `0.0.0.0` trừ khi cấu hình tường minh)
- **Port mặc định:** `4731` (override qua `T3_SWARM_PORT`; nếu port bận bởi ứng dụng khác thì fallback sang ephemeral port `0` và ghi port thực tế vào `daemon.json`)
- **Token auth:** Daemon sinh bearer token ngẫu nhiên cho các mutation/MCP request nội bộ từ proxy `t3-swarm mcp` và các endpoint kiểm soát; cơ chế chi tiết cho Preview Panel / Browser UI được đặc tả tại `01` và `02`.

### Canonical HTTP / WebSocket Routes
| Method / Protocol | Path | Mục đích |
| --- | --- | --- |
| `POST / GET / DELETE` | `/mcp` | Streamable HTTP MCP endpoint (`rmcp`) |
| `GET` | `/` | Embedded Dashboard UI (danh sách swarms / auto-chọn swarm gần nhất) |
| `GET` | `/swarm/:swarm_id` | Embedded Dashboard UI cho một swarm cụ thể (T3 Preview Panel & browser) |
| `GET` | `/healthz` | Health & version check của daemon |
| `GET` | `/api/v1/swarms` | Liệt kê danh sách swarms |
| `GET` | `/api/v1/swarms/:id/snapshot` | Snapshot đầy đủ (swarm, members, posts, tasks, dependencies, latest `event_seq`) |
| `GET` | `/api/v1/swarms/:id/events?since_seq=<n>` | Incremental event log phục vụ catch-up & deterministic replay |
| `POST` | `/api/v1/swarms/:id/control` | Lệnh điều khiển từ UI/người dùng (pause/resume/close/user post/kill/switch model) |
| `GET` | `/api/v1/swarms/:id/inline-html` | Static self-contained HTML snapshot tương thích `html_render` của T3 Code |
| `WS` | `/api/v1/swarms/:id/ws?since_seq=<n>` | WebSocket realtime stream (gửi bù từ `since_seq` rồi stream event live) |

### Canonical MCP App & Resource URIs
| URI | MIME Type | Ghi chú |
| --- | --- | --- |
| `ui://t3-swarm/dashboard` | `text/html;profile=mcp-app` | SEP-1865 (`io.modelcontextprotocol/ui`) interactive dashboard nhúng trong `McpAppFrame` |
| `swarm://list` | `application/json` | Danh sách swarms hiện có |
| `swarm://<swarm_id>/snapshot` | `application/json` | Snapshot JSON đầy đủ của một swarm |

---

## 3. Canonical IDs, Naming Rules & Monotonic Clocks

| Thực thể | Format | Ràng buộc |
| --- | --- | --- |
| `swarm_id` | `swm_<12-char-lowercase-alnum>` | UUIDv7/ULID-backed (sắp xếp được theo thời gian), lowercase `[a-z0-9]` |
| `member_id` | `mem_<12-char-lowercase-alnum>` | Khóa chính toàn cục; cặp `(swarm_id, name)` là `UNIQUE` |
| `member.name` | `^[a-z0-9][a-z0-9_-]{0,23}$` | Reserved: `all`, `system` (cấm dùng làm tên member). `coordinator` dành riêng cho role `coordinator`. Pool đánh số dùng `<base>-1`..`<base>-k` (vẫn phải ≤ 24 ký tự). |
| `task_id` | `tsk_<short>` | Ví dụ `tsk_01`, `tsk_02` hoặc `tsk_<8-char-lowercase-alnum>`; `UNIQUE` trong phạm vi `(swarm_id, task_id)` |
| `post_seq` | `i64` đơn điệu tăng per swarm | `1, 2, 3, ...` (không tái sử dụng, không nhảy lùi) |
| `event_seq` | `i64` đơn điệu tăng per swarm | `1, 2, 3, ...` — **đồng hồ chuẩn (authoritative clock)** cho deterministic Graph Replay và WebSocket resume (`since_seq`) |

---

## 4. Canonical Enums (JSON `snake_case`)

### `SwarmStatus`
`active` | `paused` | `completed` | `closed`

### `MemberRole`
`coordinator` | `worker` | `verifier` | `monitor`

### `MemberState`
`active` | `waiting` | `paused_quota` | `killed`

### `WorkspaceMode`
`shared` | `worktree`

### `PostKind`
`brief` | `update` | `question` | `review` | `verdict` | `alert` | `user` | `system`

### `TaskStatus`
`pending` | `in_progress` | `in_review` | `blocked` | `done` | `cancelled`

### `EventType` (đúng 17 event types chuẩn)
1. `swarm.created`
2. `swarm.updated`
3. `swarm.paused`
4. `swarm.resumed`
5. `swarm.closed`
6. `member.added`
7. `member.updated`
8. `member.state_changed`
9. `member.model_switched`
10. `member.killed`
11. `board.posted`
12. `task.created`
13. `task.updated`
14. `task.dep_added`
15. `task.dep_removed`
16. `monitor.nudged`
17. `budget.exceeded`

*(Ghi chú: Tổng cộng 17 chuỗi sự kiện liệt kê ở trên — lưu ý khi định nghĩa `enum EventType` và bảng payload trong spec `01`, `02`, `04` phải hỗ trợ đầy đủ cả 17 giá trị này.)*

---

## 5. Canonical 17 MCP Tools

| Nhóm | Số lượng | Tên tool chính xác |
| --- | --- | --- |
| Lifecycle | 5 | `swarm_init`, `swarm_update`, `swarm_get`, `swarm_list`, `swarm_control` |
| Members | 4 | `swarm_add_member`, `swarm_update_member`, `swarm_kill_member`, `swarm_status` |
| Shared Board | 2 | `swarm_post`, `swarm_board_read` |
| Task List & DAG | 5 | `swarm_task_create`, `swarm_task_update`, `swarm_task_list`, `swarm_task_dep`, `swarm_task_ready` |
| UI / MCP App | 1 | `swarm_open_ui` (gắn `_meta.ui.resourceUri = "ui://t3-swarm/dashboard"`) |

Tổng cộng: **17 MCP tools**. Không tự ý đổi tên hoặc thêm alias ngoài danh sách này nếu không cập nhật `00-conventions.md` trước.

---

## 6. File Ownership Table

| File | Chủ sở hữu | Phạm vi |
| --- | --- | --- |
| `docs/spec/00-conventions.md` | Coordinator | Master contract, naming, IDs, enums, routes, tool list |
| `docs/spec/01-architecture-and-schema.md` | Thread 1 | Cargo workspace, Auto-Daemon + stdio proxy, SQLite DDL & WAL, Rust core domain & invariants, concurrency/recovery |
| `docs/spec/02-mcp-tools-and-api.md` | Thread 2 | Chi tiết 17 MCP tools, JSON Schemas, SEP-1865 MCP App & resources, REST/WS API, payload schema cho tất cả `EventType` |
| `docs/spec/03-t3-integration-and-skill.md` | Thread 3 | Cài đặt trên T3 Code, multi-provider delegation, Wake Mode A & B, Worktree + `@verifier`, `@monitor`, quota-pause/model-switch, `skill/SKILL.md` hoàn chỉnh |
| `docs/spec/04-ui-and-graph-spec.md` | Thread 4 | Stack UI (`ui/`), dual-surface transport adapter, Header & 4 tabs, Graph Visualize + deterministic Replay engine, testing strategy |
| `docs/spec/README.md` | Coordinator | Index tổng hợp, kết quả kiểm tra tính nhất quán, roadmap triển khai |
