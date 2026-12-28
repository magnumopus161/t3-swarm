# t3-swarm

Antigravity-style multi-agent `/swarm` orchestrator plugin for **T3 Code**, built as a single fast, self-contained **Rust binary** with an embedded dashboard UI (`Preact` + `TypeScript` + `React Flow` + `Inter`), **SQLite WAL** state, **MCP Server (`rmcp`)**, **SEP-1865 MCP App (`ui://`)**, and zero core coupling to T3 Code.

## Key Features

- **17 MCP Tools** covering swarm lifecycle, member management (including pools & sharded tasks), shared board messaging, task DAG operations, and UI opening (`ui://t3-swarm/dashboard`).
- **Shared Board** with `@mention`, `@all` broadcast expansion, group mentions, idempotency keys, and an anti-ping-pong bounce guard (`max_bounce_budget = 6` reversals = 3 rounds).
- **Task DAG & 3 Views** — Checklist (with quick detail & status controls), 6-column Kanban board, and Kahn/DFS Dependency DAG visualization with cycle detection and `owned_paths` overlap warnings.
- **Interactive Topology Graph & Deterministic Replay** — React Flow graph with pixel-art bee avatars per role/worker, curved mention arcs, broadcast ripple effects, inspector drawer, and deterministic event-sourced replay (`reduceEvents(events, targetSeq)`).
- **`@monitor` Zero-Token Watchdog** — background `tokio` stall detector with exponential backoff (quota-blocked tasks, stale pending approvals, all-waiting deadlock), optionally forwarding nudges directly into Mode B Wake Bridge.
- **Dual Wake Modes** — Mode A (Coordinator-driven via T3 Code tools, default) and Mode B (Direct Wake Bridge via `T3_SWARM_WAKE_RPC_URL` or `T3_ACP_MCP_CALL`/`T3_ACP_MCP_NODE` with debounce, cooldown, rate limit, depth limit, and circuit breaker).
- **Three UI Surfaces** — Live Preview Panel WebSocket dashboard (`/swarm/:id`), SEP-1865 MCP App (`ui://t3-swarm/dashboard`), and static inline HTML snapshot (`/api/v1/swarms/:id/inline-html`).
- **Single Self-Contained Binary** — embeds the web UI, MCP App bundle, fonts, and `SKILL.md` (`t3-swarm install-skill` and `t3-swarm doctor`).

## Architecture

```text
T3 Code Agent(s)
   │  stdio (JSON-RPC)
   ▼
t3-swarm mcp  ──(auto-spawn & bearer token reload)──▶  t3-swarm serve (127.0.0.1:4731)
                                                          ├─ Streamable HTTP MCP (/mcp)
                                                          ├─ REST & WS API (/api/v1/swarms/*)
                                                          ├─ Embedded UI (/, /swarm/:id)
                                                          ├─ Static Snapshot (/inline-html)
                                                          ├─ @monitor Watchdog + Wake Bridge
                                                          └─ SQLite WAL (swarm.db)
```

- **Workspace crates:**
  - `crates/t3-swarm-core`: SQLite WAL schema & repository, IDs, domain structs, state machines, `@mention` parser, DAG cycle detector, bounce guard.
  - `crates/t3-swarm-server`: `rmcp` MCP server & resources, `axum` REST/WS server, loopback security & CSRF checks, `@monitor` watchdog, Wake Bridge Mode B, `rust-embed` assets.
  - `crates/t3-swarm-cli`: `t3-swarm` binary (`mcp`, `serve`, `status`, `open`, `stop`, `install-skill`, `doctor`) with Windows detached daemon & handle-inheritance guards.
- **Frontend:** `ui/` (`Vite` + `Preact` + `TypeScript` + `@xyflow/react` + `lucide-preact` + embedded `Inter` Variable with Vietnamese subset).
- **Skill protocol:** `skill/SKILL.md` (`name: t3-swarm`).

## Quickstart & Installation

### Windows (PowerShell)

```powershell
.\scripts\install.ps1
```

Installs `t3-swarm.exe` to `%LOCALAPPDATA%\t3-swarm\bin\t3-swarm.exe` (safely renaming any running locked binary first), installs `SKILL.md` for Claude/Codex/Agents via `t3-swarm install-skill`, and prints the MCP registration command.

### macOS / Linux

```sh
./scripts/install.sh
```

Installs `t3-swarm` to `${XDG_DATA_HOME:-$HOME/.local/share}/t3-swarm/bin/t3-swarm` (override with `T3_SWARM_BIN_DIR`), runs `t3-swarm install-skill`, and prints the MCP registration command.

### Registering with T3 Code

Register `t3-swarm` in T3 Code using `t3_mcp_server_update` (do not edit `settings.json` manually):

- **Name:** `t3-swarm`
- **Command:** `<installed path to t3-swarm / t3-swarm.exe>`
- **Args:** `["mcp"]`

Then run diagnostics:

```sh
t3-swarm doctor
```

## CLI Commands

| Command | Description |
| --- | --- |
| `t3-swarm mcp` | Run thin `stdio` ↔ Streamable HTTP MCP proxy (auto-starts daemon if needed; reloads token on HTTP 401) |
| `t3-swarm serve [--daemon] [--port <port>] [--no-idle-exit]` | Run the HTTP/WS/MCP daemon on loopback |
| `t3-swarm status` | Print JSON status of the running daemon |
| `t3-swarm open [swarm_id] [--print-only]` | Ensure daemon is running and open/print dashboard URL |
| `t3-swarm stop` | Gracefully shut down the running daemon |
| `t3-swarm install-skill [--dir <path>] [--force]` | Write embedded `SKILL.md` to `~/.claude`, `~/.codex`, and `~/.agents` skill directories |
| `t3-swarm doctor` | Emit structured JSON health report (daemon, SQLite WAL, wake mode, installed skills) |

## Environment Variables

| Variable | Default | Purpose |
| --- | --- | --- |
| `T3_SWARM_HOME` | Platform local data dir + `/t3-swarm` | Directory storing `swarm.db`, `daemon.json`, and `daemon.lock` |
| `T3_SWARM_PORT` | `4731` | Preferred loopback port (falls back to ephemeral port `0` if busy) |
| `T3_SWARM_IDLE_TIMEOUT_SECS` | `1800` (in `--daemon` mode) | Auto-exit after idle period with no active swarms or WS clients (`0` disables) |
| `T3_SWARM_WAKE_MODE` | `coordinator` | `coordinator` (Mode A) or `bridge` (Mode B direct wakeups) |
| `T3_SWARM_WAKE_RPC_URL` | *(unset)* | Loopback JSON-RPC endpoint for Mode B (`127.0.0.1`, `localhost`, or `::1` only) |
| `T3_SWARM_WAKE_RPC_TOKEN` | *(unset)* | Optional bearer token for `T3_SWARM_WAKE_RPC_URL` |

## Development & Testing

### Frontend (`ui/`)

```sh
cd ui
pnpm install --frozen-lockfile
pnpm run typecheck
pnpm run test
pnpm run build
node scripts/check-size.mjs
```

### Rust Workspace

Build `ui/` first (embedded via `build.rs` and `rust-embed`), then run:

```sh
cargo test --workspace
cargo build --release
```

## Documentation

- Technical specs: [docs/spec/README.md](./docs/spec/README.md)
- Agent protocol skill: [skill/SKILL.md](./skill/SKILL.md)

## License

[MIT](./LICENSE) © 2026 magnumopus161
