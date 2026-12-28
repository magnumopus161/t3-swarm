# `t3-swarm` — Master Conventions & Shared Contract (`00-conventions.md`)

> This document is the **single source of truth** for the entire `t3-swarm` technical specification suite. Every document from `01` through `04` must strictly conform to the exact crate names, paths, schema IDs, enums, MCP tool names, event types, and HTTP/WebSocket routes defined here.

---

## 1. Project Identity & Workspace Layout

- **Project / binary name:** `t3-swarm` (`t3-swarm.exe` on Windows)
- **Spec version:** `1.0.0`
- **Language & Toolchain:** Rust Edition `2024` (minimum `rustc 1.99+`), Node.js `24+` + `pnpm` for building the static frontend bundle.
- **Packaging philosophy:** A single binary (`t3-swarm` / `t3-swarm.exe`) embedding the pre-built UI bundle via `rust-embed`, accompanied by `skill/SKILL.md` for integrating into T3 Code without forking or modifying core.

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
│   └── SKILL.md                       # /swarm protocol for Coordinator, Worker, @verifier, @monitor
└── docs/
    └── spec/
        ├── README.md
        ├── 00-conventions.md          # Master contract (this file)
        ├── 01-architecture-and-schema.md
        ├── 02-mcp-tools-and-api.md
        ├── 03-t3-integration-and-skill.md
        └── 04-ui-and-graph-spec.md
```

### Responsibilities of the 3 Crates
| Crate | Responsibilities | Key Dependencies |
| --- | --- | --- |
| `t3-swarm-core` | Domain types, ID generators, state transitions, `@mention` parser, Kahn/DFS cycle detection, bounce budget guard, SQLite migrations & repository | `rusqlite` (`bundled`), `serde`, `serde_json`, `uuid`/`ulid`, `regex`, `thiserror`, `chrono` |
| `t3-swarm-server` | `rmcp` MCP Server (Streamable HTTP + `ui://` MCP App + `swarm://` resources), `axum` REST/WS server, `@monitor` watchdog (`tokio`), wake bridge, `rust-embed` UI | `t3-swarm-core`, `rmcp`, `axum`, `tokio`, `schemars`, `rust-embed`, `reqwest`, `tracing` |
| `t3-swarm-cli` | Binary `t3-swarm`: auto-daemon discovery/spawn, thin `stdio` proxy (`t3-swarm mcp`), `serve`, `status`, `open`, `stop` | `t3-swarm-server`, `clap`, `fs2`/`fd-lock`, `reqwest`, `tokio`, `tracing-subscriber` |

---

## 2. Runtime Paths, Daemon Discovery & Network Endpoints

### Runtime Paths (`T3_SWARM_HOME`)
- **Env override:** `T3_SWARM_HOME`
- **Windows default:** `%LOCALAPPDATA%\t3-swarm\`
- **macOS / Linux default:** `$XDG_DATA_HOME/t3-swarm/` or `~/.local/share/t3-swarm/`

Files inside `T3_SWARM_HOME`:
- `swarm.db` (plus `swarm.db-wal`, `swarm.db-shm`): SQLite database (`journal_mode = WAL`, `synchronous = NORMAL`, `busy_timeout = 5000`, `foreign_keys = ON`)
- `daemon.lock`: OS advisory lock ensuring exactly one daemon runs per `T3_SWARM_HOME`
- `daemon.json`: discovery file written atomically (write temp + rename), schema:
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
- **Bind host:** `127.0.0.1` (default, loopback-only — never bind `0.0.0.0` unless explicitly configured)
- **Default port:** `4731` (override via `T3_SWARM_PORT`; if occupied by another application, fall back to ephemeral port `0` and write the actual port into `daemon.json`)
- **Token auth:** The daemon generates a random bearer token for internal mutation/MCP requests from the `t3-swarm mcp` proxy and control endpoints; detailed mechanisms for the Preview Panel / Browser UI are specified in `01` and `02`.

### Canonical HTTP / WebSocket Routes
| Method / Protocol | Path | Purpose |
| --- | --- | --- |
| `POST / GET / DELETE` | `/mcp` | Streamable HTTP MCP endpoint (`rmcp`) |
| `GET` | `/` | Embedded Dashboard UI (swarm list / auto-select most recent swarm) |
| `GET` | `/swarm/:swarm_id` | Embedded Dashboard UI for a specific swarm (T3 Preview Panel & browser) |
| `GET` | `/healthz` | Daemon health & version check |
| `GET` | `/api/v1/swarms` | List swarms |
| `GET` | `/api/v1/swarms/:id/snapshot` | Full snapshot (swarm, members, posts, tasks, dependencies, latest `event_seq`) |
| `GET` | `/api/v1/swarms/:id/events?since_seq=<n>` | Incremental event log for catch-up & deterministic replay |
| `POST` | `/api/v1/swarms/:id/control` | Control commands from UI/user (pause/resume/close/user post/kill/switch model) |
| `GET` | `/api/v1/swarms/:id/inline-html` | Static self-contained HTML snapshot compatible with T3 Code's `html_render` |
| `WS` | `/api/v1/swarms/:id/ws?since_seq=<n>` | WebSocket realtime stream (replays events from `since_seq`, then streams live events) |

### Canonical MCP App & Resource URIs
| URI | MIME Type | Notes |
| --- | --- | --- |
| `ui://t3-swarm/dashboard` | `text/html;profile=mcp-app` | SEP-1865 (`io.modelcontextprotocol/ui`) interactive dashboard embedded in `McpAppFrame` |
| `swarm://list` | `application/json` | List of existing swarms |
| `swarm://<swarm_id>/snapshot` | `application/json` | Full JSON snapshot of a single swarm |

---

## 3. Canonical IDs, Naming Rules & Monotonic Clocks

| Entity | Format | Constraints |
| --- | --- | --- |
| `swarm_id` | `swm_<12-char-lowercase-alnum>` | UUIDv7/ULID-backed (time-sortable), lowercase `[a-z0-9]` |
| `member_id` | `mem_<12-char-lowercase-alnum>` | Global primary key; pair `(swarm_id, name)` is `UNIQUE` |
| `member.name` | `^[a-z0-9][a-z0-9_-]{0,23}$` | Reserved: `all`, `system` (forbidden as member names). `coordinator` is reserved for role `coordinator`. Numbered pools use `<base>-1`..`<base>-k` (still must be <= 24 characters). |
| `task_id` | `tsk_<short>` | E.g., `tsk_01`, `tsk_02`, or `tsk_<8-char-lowercase-alnum>`; `UNIQUE` within `(swarm_id, task_id)` |
| `post_seq` | `i64` monotonically increasing per swarm | `1, 2, 3, ...` (never reused, never decreases) |
| `event_seq` | `i64` monotonically increasing per swarm | `1, 2, 3, ...` — **authoritative clock** for deterministic Graph Replay and WebSocket resume (`since_seq`) |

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

### `EventType` (exactly 17 canonical event types)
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

*(Note: There are exactly 17 event strings listed above — when defining `enum EventType` and payload tables in specs `01`, `02`, and `04`, all 17 values must be supported.)*

---

## 5. Canonical 17 MCP Tools

| Group | Count | Exact Tool Names |
| --- | --- | --- |
| Lifecycle | 5 | `swarm_init`, `swarm_update`, `swarm_get`, `swarm_list`, `swarm_control` |
| Members | 4 | `swarm_add_member`, `swarm_update_member`, `swarm_kill_member`, `swarm_status` |
| Shared Board | 2 | `swarm_post`, `swarm_board_read` |
| Task List & DAG | 5 | `swarm_task_create`, `swarm_task_update`, `swarm_task_list`, `swarm_task_dep`, `swarm_task_ready` |
| UI / MCP App | 1 | `swarm_open_ui` (attaches `_meta.ui.resourceUri = "ui://t3-swarm/dashboard"`) |

Total: **17 MCP tools**. Do not rename tools or add aliases outside this list without updating `00-conventions.md` first.

---

## 6. File Ownership Table

| File | Owner | Scope |
| --- | --- | --- |
| `docs/spec/00-conventions.md` | Coordinator | Master contract, naming, IDs, enums, routes, tool list |
| `docs/spec/01-architecture-and-schema.md` | Thread 1 | Cargo workspace, Auto-Daemon + stdio proxy, SQLite DDL & WAL, Rust core domain & invariants, concurrency/recovery |
| `docs/spec/02-mcp-tools-and-api.md` | Thread 2 | Details of 17 MCP tools, JSON Schemas, SEP-1865 MCP App & resources, REST/WS API, payload schema for all `EventType` values |
| `docs/spec/03-t3-integration-and-skill.md` | Thread 3 | T3 Code installation, multi-provider delegation, Wake Mode A & B, Worktree + `@verifier`, `@monitor`, quota-pause/model-switch, complete `skill/SKILL.md` |
| `docs/spec/04-ui-and-graph-spec.md` | Thread 4 | UI stack (`ui/`), dual-surface transport adapter, Header & 4 tabs, Graph Visualize + deterministic Replay engine, testing strategy |
| `docs/spec/README.md` | Coordinator | Summary index, consistency audit results, implementation roadmap |
