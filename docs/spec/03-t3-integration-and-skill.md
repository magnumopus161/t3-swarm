# `t3-swarm` — T3 Code Integration & `skill/SKILL.md` Protocol (`03-t3-integration-and-skill.md`)

> This document specifies the integration layer between `t3-swarm` and **T3 Code** using a **zero core coupling** philosophy (no fork or changes to T3 Code core), conforming 100% to the shared contract in [00-conventions.md](./00-conventions.md).
>
> **Scope:** End-to-end setup, multi-provider orchestration using native T3 Code tools, Wake-on-`@mention` (Mode A & Mode B), Git Worktree + `@verifier` handoff workflow with anti-ping-pong budget, the Rust `@monitor` stall-detection engine (`tokio::time::interval`), the Quota-pause & Hot model-switching protocol, and a ready-to-use `skill/SKILL.md` template.

---

## 1. Overview & Zero Core Coupling Integration Boundary

The `t3-swarm` architecture separates 3 distinct layers to avoid hard coupling to T3 Code internals:

| Layer | Component | Primary Responsibilities |
| --- | --- | --- |
| **Execution Plane** | T3 Code (native orchestrator & runtime) | Provider/model discovery (`orchestrator_capabilities`), child agent & git worktree creation (`delegate_task`), inter-thread messaging (`t3_thread_send`, `t3_thread_read`, `task_cancel`), UI surfaces (`preview_open`, `McpAppFrame`, `html_render`). |
| **State & Coordination Plane** | `t3-swarm` (`t3-swarm-core`, `t3-swarm-server`, `t3-swarm-cli`) | Persistent source of truth on SQLite WAL (`swarm.db`), 17 MCP tools via `rmcp`, `@mention` parser & `wake_targets`, DAG cycle detection, anti-ping-pong budget guard, `@monitor` engine (`tokio`), optional wake bridge (Phase 2), HTTP/WS API, and embedded Dashboard UI (`ui/`). |
| **Protocol Glue** | `skill/SKILL.md` | Behavioral `/swarm` protocol for Coordinator, Worker, `@verifier`, and `@monitor` running across all pass-through providers (Claude, Codex, Antigravity, etc.). |

### 1.1 High-Level Integration Architecture Diagram

```mermaid
flowchart LR
    subgraph T3["T3 Code (Execution Plane)"]
        COORD["Coordinator Thread"]
        WORK["Worker Threads (shared / worktree)"]
        VER["Verifier Thread (cross-provider)"]
        PREV["Preview Panel"]
        APP["McpAppFrame (SEP-1865)"]
        HTML["html_render Inline Card"]
    end

    subgraph CLI["t3-swarm-cli"]
        PROXY["t3-swarm mcp (stdio proxy)"]
    end

    subgraph DAEMON["t3-swarm-server Daemon (127.0.0.1:4731)"]
        MCP["Streamable HTTP /mcp (rmcp, 17 tools)"]
        API["REST & WS API (/api/v1/swarms/*)"]
        MON["@monitor Watchdog (tokio::time::interval)"]
        BRIDGE["Optional WakeBridge (Mode B - Phase 2)"]
        UI["Embedded UI Assets (rust-embed)"]
    end

    subgraph CORE["t3-swarm-core + SQLite WAL"]
        DB["swarm.db (WAL + event_seq)"]
        LOGIC["@mention Parser / DAG / Bounce Guard"]
    end

    COORD -->|"stdio MCP"| PROXY
    WORK -->|"stdio MCP"| PROXY
    VER -->|"stdio MCP"| PROXY
    PROXY -->|"HTTP + Bearer token"| MCP
    COORD -.->|"delegate_task / t3_thread_send / task_cancel"| WORK
    COORD -.->|"delegate_task / t3_thread_send"| VER
    MCP --> LOGIC
    LOGIC --> DB
    API --> DB
    MON --> DB
    MON -->|"alert + monitor.nudged"| LOGIC
    BRIDGE -.->|"Phase 2: T3_ACP_MCP_CALL / RPC"| T3
    PREV -->|"GET /swarm/:swarm_id + WS"| API
    PREV --> UI
    APP -->|"ui://t3-swarm/dashboard"| MCP
    HTML -->|"GET /api/v1/swarms/:id/inline-html"| API
```

### 1.2 Mapping the 17 Canonical MCP Tools to T3 Code Integration Flows

This entire document and `skill/SKILL.md` use **only the exact 17 MCP tools** from the `00-conventions.md` contract (no extra tools or aliases):

| Group | MCP Tool | Role in T3 Code Flows |
| --- | --- | --- |
| Lifecycle (5) | `swarm_init` | Initializes a new swarm (`swm_<12-char-lowercase-alnum>`), records `swarm.created`, opens a coordination session |
| | `swarm_update` | Updates title, description, metadata/config (including timeout/backoff thresholds or wake mode) |
| | `swarm_get` | Fetches swarm metadata & summary to build rehydration context on model switch or resume |
| | `swarm_list` | Lists existing swarms (corresponds to resource `swarm://list`) |
| | `swarm_control` | Transitions swarm state: pause / resume / complete / close (emits `swarm.paused`, `swarm.resumed`, `swarm.closed`) |
| Members (4) | `swarm_add_member` | Registers `member_id` (`mem_<12-char-lowercase-alnum>`), `name`, `role`, `provider`, `model`, `workspace_mode` before `delegate_task` |
| | `swarm_update_member` | Binds `t3_thread_id`/`t3_task_id`, updates `state` (`active`/`waiting`/`paused_quota`), or performs hot model-switch (`provider`/`model`) |
| | `swarm_kill_member` | Marks `killed` with mandatory `worktree_landed: true` guard (or `discard_worktree: true` with reason) |
| | `swarm_status` | Reads full team status, detecting `waiting`, `paused_quota`, and in-flight `task_id` entries |
| Shared Board (2) | `swarm_post` | Posts (`brief`/`update`/`question`/`review`/`verdict`/`alert`/`user`/`system`), parses `@mention`, returns `post_seq` + `wake_targets` |
| | `swarm_board_read` | Incrementally reads by `since_seq` to coalesce context before calling `t3_thread_send` |
| Task List & DAG (5) | `swarm_task_create` | Creates task `tsk_<short>` in the DAG with acceptance criteria & assignee |
| | `swarm_task_update` | Transitions `TaskStatus` (`pending`/`in_progress`/`in_review`/`blocked`/`done`/`cancelled`), attaches branch/SHA/verdict |
| | `swarm_task_list` | Lists tasks and current review statuses |
| | `swarm_task_dep` | Adds/removes DAG dependencies (Kahn/DFS cycle check, emits `task.dep_added` / `task.dep_removed`) |
| | `swarm_task_ready` | Queries `pending` tasks whose dependencies are all satisfied to dispatch immediately to idle workers |
| UI / MCP App (1) | `swarm_open_ui` | Returns metadata with `_meta.ui.resourceUri = "ui://t3-swarm/dashboard"` alongside `dashboard_url` and `inline_html_url` |

### 1.3 Complete Catalog of 17 Canonical `EventType` Values (JSON `snake_case`)

All REST/WS integrations, `@monitor`, Replay, and the Wake Bridge emit/consume exactly these 17 `EventType` values:

| # | `EventType` | When Emitted in T3 Code Integration |
| --- | --- | --- |
| 1 | `swarm.created` | `swarm_init` creates a new swarm |
| 2 | `swarm.updated` | `swarm_update` modifies swarm config or description |
| 3 | `swarm.paused` | `swarm_control` or UI `POST /api/v1/swarms/:id/control` pauses the swarm |
| 4 | `swarm.resumed` | Resumes the swarm from `paused` |
| 5 | `swarm.closed` | Closes the swarm (`closed`) after tasks are finished/cancelled and worktrees are landed |
| 6 | `member.added` | `swarm_add_member` registers Coordinator/Worker/`@verifier`/`@monitor` |
| 7 | `member.updated` | `swarm_update_member` updates `t3_thread_id`, `t3_task_id`, `worktree_path`, `branch` |
| 8 | `member.state_changed` | Transitions `MemberState` (`active` <-> `waiting` <-> `paused_quota`) |
| 9 | `member.model_switched` | Hot model-switch via `swarm_update_member` changing `provider`/`model`/`options` |
| 10 | `member.killed` | `swarm_kill_member` retires a member after passing the `worktree_landed` guard |
| 11 | `board.posted` | `swarm_post` or user post via `POST /api/v1/swarms/:id/control` |
| 12 | `task.created` | `swarm_task_create` adds a new task node to the DAG |
| 13 | `task.updated` | `swarm_task_update` updates `TaskStatus`, assignee, or branch/verdict metadata |
| 14 | `task.dep_added` | `swarm_task_dep` adds a valid DAG dependency edge |
| 15 | `task.dep_removed` | `swarm_task_dep` removes a DAG dependency edge |
| 16 | `monitor.nudged` | `@monitor` engine (`tokio`) emits a nudge under exponential backoff |
| 17 | `budget.exceeded` | Anti-ping-pong budget (3 review rounds) or causal `wake_depth` limit exceeded |

---

## 2. End-to-End Installation & Setup on T3 Code

### 2.1 Build, Install `t3-swarm` Binary & Verify Daemon

Required toolchain: Rust Edition `2024` (`rustc 1.99+`), Node.js `24+`, and `pnpm`. The static frontend in `ui/` must be built **before** compiling `t3-swarm-cli` so `rust-embed` packs `ui/dist/` into the single binary.

```bash
# 1. Build static UI bundle (ui/dist/)
pnpm --dir ui install --frozen-lockfile
pnpm --dir ui build

# 2. Build release binary (t3-swarm / t3-swarm.exe)
cargo build --release -p t3-swarm-cli
```

Install the binary into a directory on `PATH`:

- **Windows (PowerShell):**
  ```powershell
  $dest = "$env:LOCALAPPDATA\Programs\t3-swarm"
  New-Item -ItemType Directory -Force -Path $dest | Out-Null
  Copy-Item -Force ".\target\release\t3-swarm.exe" "$dest\t3-swarm.exe"
  # Ensure $dest is on User PATH (run once)
  [Environment]::SetEnvironmentVariable(
    "Path",
    "$([Environment]::GetEnvironmentVariable('Path','User'));$dest",
    "User"
  )
  t3-swarm --version
  ```
- **macOS / Linux (Bash):**
  ```bash
  mkdir -p "$HOME/.local/bin"
  install -m 0755 ./target/release/t3-swarm "$HOME/.local/bin/t3-swarm"
  export PATH="$HOME/.local/bin:$PATH"
  t3-swarm --version
  ```

**Auto-Daemon & Runtime Discovery** mechanism under `T3_SWARM_HOME` (defaults: Windows `%LOCALAPPDATA%\t3-swarm\`, macOS/Linux `$XDG_DATA_HOME/t3-swarm/` or `~/.local/share/t3-swarm/`):

1. When any client runs `t3-swarm mcp`, the CLI acquires the OS advisory lock on `daemon.lock`.
2. If no live daemon exists, it spawns `t3-swarm serve` in the background on `127.0.0.1:4731` (overridable via `T3_SWARM_PORT`; falls back to ephemeral port `0` if `4731` is occupied).
3. The daemon opens `swarm.db` (`journal_mode = WAL`, `synchronous = NORMAL`, `busy_timeout = 5000`, `foreign_keys = ON`) and atomically writes `daemon.json`:
   ```json
   {
     "pid": 12345,
     "port": 4731,
     "token": "<32-byte-hex-random-token>",
     "started_at": "2026-12-28T15:20:00Z",
     "version": "1.0.0"
   }
   ```
4. The `t3-swarm mcp` proxy forwards JSON-RPC from `stdio` to `POST /mcp` with `Authorization: Bearer <token>` read from `daemon.json`.

Verify health after installation:

```bash
t3-swarm status
# or query the loopback health endpoint directly
curl -fsS http://127.0.0.1:4731/healthz
```

---

### 2.2 Registering the MCP Server in T3 Code

T3 Code manages MCP servers via the native `t3_mcp_server_update` tool (callable only by live `default` / `full-access` agents) or manually under `Settings -> Tools`. **Never hand-edit T3 Code's internal `settings.json` file.**

#### Mode A (Recommended Default) — `stdio` auto-daemon proxy (`t3-swarm mcp`)

This mode requires no pre-started daemon, no manual bearer token handling, and automatically survives ephemeral port fallbacks.

**Call `t3_mcp_server_update` (environment-wide):**

```json
{
  "name": "t3-swarm",
  "server": {
    "enabled": true,
    "command": "t3-swarm",
    "args": ["mcp"],
    "env": {
      "T3_SWARM_HOME": "${T3_SWARM_HOME}"
    }
  }
}
```

> **Notes:**
> - To enable only for a **specific project**, pass `"projectId": "<project_id>"` (or `"server": { "enabled": true }` with `projectId` to re-enable an environment-level server).
> - On Windows, if `t3-swarm.exe` is not on the T3 Code process `PATH`, replace `command` with the absolute path (e.g., `C:\\Users\\<user>\\AppData\\Local\\Programs\\t3-swarm\\t3-swarm.exe`).
> - Only pass `T3_SWARM_HOME` / `T3_SWARM_PORT` in `env` if overriding the default path or port; if `T3_SWARM_HOME` is unset, omit `env` entirely.

**Equivalent setup via the `Settings -> Tools` UI:**
1. Open **Settings -> Tools -> MCP Servers -> Add Server**.
2. Set **Name:** `t3-swarm`.
3. Select Transport: **stdio**.
4. Set **Command:** `t3-swarm`, **Args:** `mcp`.
5. Toggle **Enabled**, save, and confirm all **17 tools** (`swarm_init` ... `swarm_open_ui`) appear.

#### Mode B (Optional) — Streamable HTTP (`/mcp`)

Suitable when running `t3-swarm serve` as a fixed service (e.g., shared across headless sessions or forwarded via SSH loopback tunnel).

1. Start the daemon first:
   ```bash
   T3_SWARM_PORT=4731 t3-swarm serve
   ```
2. Read the token from `daemon.json` and pass it securely to T3 Code via the `T3_SWARM_TOKEN` environment variable **or** `request_secret` (NEVER hardcode tokens directly in config or chat):
   ```json
   {
     "name": "t3-swarm",
     "server": {
       "enabled": true,
       "url": "http://127.0.0.1:4731/mcp",
       "headers": {
         "Authorization": "Bearer ${T3_SWARM_TOKEN}"
       }
     }
   }
   ```
   When stored via `request_secret`, replace the header string with `{ "secretRef": "<id_from_request_secret>", "prefix": "Bearer " }` (or `{ "stored": true }` when updating other fields while keeping the existing token).
3. If port `4731` is occupied and the daemon falls back to ephemeral port `0`, read the actual `"port"` from `daemon.json` and update `url` in `t3_mcp_server_update` (for this reason, the `stdio` auto-daemon proxy remains the recommended default).

---

### 2.3 Installing `skill/SKILL.md` for Pass-Through Providers

T3 Code passes provider-native skill/agent instruction conventions through directly. Copy the single source file `skill/SKILL.md` (complete template in Section 8) into each enabled provider's standard location:

| Provider / Runtime | Project-level (recommended for team repos) | User-level (shared across repos) |
| --- | --- | --- |
| **Shared / Antigravity** | `.agents/skills/swarm/SKILL.md` | `~/.gemini/antigravity/skills/swarm/SKILL.md` *(or Antigravity's configured global skills directory)* |
| **Claude Code** | `.claude/skills/swarm/SKILL.md` | `~/.claude/skills/swarm/SKILL.md` |
| **OpenAI Codex** | `.codex/skills/swarm/SKILL.md` | `~/.codex/skills/swarm/SKILL.md` |

**Quick install/sync script on Windows (PowerShell):**

```powershell
$src = ".\skill\SKILL.md"
$targets = @(
  ".\.agents\skills\swarm\SKILL.md",
  "$HOME\.claude\skills\swarm\SKILL.md",
  "$HOME\.codex\skills\swarm\SKILL.md"
)
foreach ($t in $targets) {
  $dir = Split-Path -Parent $t
  New-Item -ItemType Directory -Force -Path $dir | Out-Null
  Copy-Item -Force $src $t
}
```

**Quick install/sync script on macOS / Linux (Bash):**

```bash
src="./skill/SKILL.md"
for target in \
  "./.agents/skills/swarm/SKILL.md" \
  "$HOME/.claude/skills/swarm/SKILL.md" \
  "$HOME/.codex/skills/swarm/SKILL.md"; do
  mkdir -p "$(dirname "$target")"
  cp "$src" "$target"
done
```

> **Tip:** When spawning a child thread via `delegate_task`, the child receives **no** parent history and may run on a different provider; therefore the Coordinator must still embed a compact protocol block (role, `swarm_id`, `member.name`, skill path or core rules) directly inside the `task` prompt rather than assuming the child auto-loads `/swarm`.

---

### 2.4 Opening the Dashboard on T3 Code's 3 Surfaces

`t3-swarm` provides three display surfaces backed by the same local daemon (`04-ui-and-graph-spec.md` specifies the UI in full):

#### Surface 1 — Preview Panel (full realtime, recommended for long sessions)

1. Call `swarm_open_ui({ "swarm_id": "<swm_...>" })` (or read `daemon.json`) to obtain the actual `port` and `dashboard_url` (default `http://127.0.0.1:4731/swarm/<swarm_id>`).
2. Call `preview_status` to check existing tabs in the thread.
3. Call `preview_open` using an `environment-port` target (or an absolute loopback `url`):
   ```json
   {
     "target": {
       "kind": "environment-port",
       "port": 4731,
       "protocol": "http",
       "path": "/swarm/swm_01j9a2b3c4d5"
     },
     "open": true,
     "reuseExistingTab": true
   }
   ```
   The page is served directly from the embedded UI (`rust-embed`) and opens `WS /api/v1/swarms/:id/ws?since_seq=<n>` for live streaming.
4. **Behavioral constraint:** Call `preview_open` only when the user asks to open/view the dashboard or launches an interactive `/swarm` session; do not open browser tabs to verify routine edits.

#### Surface 2 — MCP App (`McpAppFrame`, SEP-1865)

The `swarm_open_ui` tool attaches `_meta.ui.resourceUri = "ui://t3-swarm/dashboard"` (MIME type `text/html;profile=mcp-app`):

```json
{
  "content": [
    {
      "type": "text",
      "text": "{\"swarm_id\":\"swm_01j9a2b3c4d5\",\"dashboard_url\":\"http://127.0.0.1:4731/swarm/swm_01j9a2b3c4d5\",\"inline_html_url\":\"http://127.0.0.1:4731/api/v1/swarms/swm_01j9a2b3c4d5/inline-html\"}"
    }
  ],
  "_meta": {
    "ui": {
      "resourceUri": "ui://t3-swarm/dashboard"
    }
  }
}
```

A T3 Code host supporting `io.modelcontextprotocol/ui` reads `ui://t3-swarm/dashboard`, renders the interactive dashboard directly inside `McpAppFrame` in the thread, and communicates over the RPC/host bridge. Hosts without MCP App support fall back to the JSON text containing `dashboard_url` and `inline_html_url`.

#### Surface 3 — Static Fallback `html_render` (inline snapshot)

When the host does not support `McpAppFrame` and opening a Preview Panel tab is undesirable (or when embedding an end-of-session status report inline in chat):

1. Fetch self-contained static HTML from the daemon:
   ```bash
   curl -fsS "http://127.0.0.1:4731/api/v1/swarms/swm_01j9a2b3c4d5/inline-html" -o /tmp/swarm-snapshot.html
   ```
   Mandatory requirements for `GET /api/v1/swarms/:id/inline-html`:
   - Self-contained (inline `<style>`/`<script>`, size **<= 512 KB**).
   - **No** `background` on `html`, `body`, or outer wrapper; **no** `vh` or `height: 100%` on `html`/`body`.
   - Uses T3 theme CSS variables: `--background`, `--foreground`, `--card`, `--border`, `--primary`, `--success`, `--warning`, `--destructive`, `--radius`, `--font-sans`, `--font-mono`.
   - Wraps wide tables in `overflow-x: auto`; gives charts fixed pixel heights.
2. Call `html_preview({ "path": "/tmp/swarm-snapshot.html", "width": 728 })` to get `{ contentHeight }` and confirm zero console errors.
3. Call `html_render({ "path": "/tmp/swarm-snapshot.html", "title": "Swarm swm_01j9a2b3c4d5", "height": clamp(contentHeight, 80, 2000) })` to display inline in the thread.

---

## 3. Multi-Provider Orchestration Protocol with Native T3 Code Tools

### 3.1 Provider & Model Discovery with `orchestrator_capabilities`

The Coordinator calls `orchestrator_capabilities` **once at the start of the thread** before its first `delegate_task` (only calling it again after an invalid target error or when the user changes providers).

Recommended cross-provider `target` selection strategy:

| Role (`MemberRole`) | Recommended Model Strategy | Objective |
| --- | --- | --- |
| `coordinator` | Strongest planning model in the current session (typically the root thread) | Builds the DAG, coalesces wakes, lands worktrees, makes architectural decisions |
| `worker` (`implementation` / `test`) | Fast / cost-efficient coding model (e.g., flash/fast tier or coding specialist) | Parallelizes across multiple worktrees, optimizes speed & quota |
| `worker` (`research` / `design`) | Long-context or strong reasoning model | Surveys the codebase and designs contracts |
| `verifier` (`review`) | **Different provider or model family** from the authoring worker | Independent cross-review reducing correlated blind spots |
| `monitor` | Runs natively at zero tokens in Rust (`t3-swarm-server`); spawn a helper agent only for deep analysis | Detects stalls with zero background token burn |

> **Hard rule:** If a user-requested provider/model is **absent** from `orchestrator_capabilities`, the Coordinator must report it clearly and ask the user — **never** silently substitute another model or fall back to an external CLI without approval.

### 3.2 Two-Phase Member Spawn with `delegate_task`

Every worker or `@verifier` is created in logically ordered phases to prevent orphaned threads or members:

1. **Phase 1 — Register in `t3-swarm`:** Call `swarm_add_member` with `swarm_id`, `name` (matching `^[a-z0-9][a-z0-9_-]{0,23}$`, forbidding `all` and `system`, reserving `coordinator` for role `coordinator`, pools `<base>-1`..`<base>-k` <= 24 chars), `role`, `provider`, `model`, and `workspace_mode` (`"shared"` or `"worktree"`). Receive `member_id` (`mem_<12-char-lowercase-alnum>`).
2. **Phase 2 — Launch child agent via `delegate_task`:**
   ```json
   {
     "title": "backend-1: implement auth middleware",
     "role": "implementation",
     "isolation": "worktree",
     "mode": "async",
     "clientRequestId": "swm_01j9a2b3c4d5-backend-1-spawn-1",
     "target": {
       "providerInstanceId": "<id_from_orchestrator_capabilities>",
       "driverKind": "<driver_kind>",
       "model": "<model_id>",
       "options": {}
     },
     "task": "<Complete Worker Brief - see template in Section 8>"
   }
   ```
   - Role mapping: `swarm worker` -> `role: "implementation" | "research" | "design" | "test" | "general"`, `@verifier` -> `role: "review"`.
   - `isolation` **must** match the member's `workspace_mode` (`"shared"` <-> `"shared"`, `"worktree"` <-> `"worktree"`).
   - **Never** use `t3_thread_launch` to create workers/verifiers (top-level threads are only created when explicitly requested by the user).
   - **Never** write manual `git worktree add` commands in the child prompt — let T3 Code manage `isolation: "worktree"` checkouts.
   - **Never** embed secrets or tokens in `task`.
3. **Phase 3 — Bind IDs:** As soon as `delegate_task` returns `taskId` (and `childThreadId` if present), call `swarm_update_member` to persist `t3_task_id`, `t3_thread_id`, and `state: "active"`.

### 3.3 Thread Control with `t3_thread_send`, `t3_thread_read` and `task_cancel`

#### `t3_thread_send` Behavior Table

| `mode` | Behavior on Target Thread | When to Use in `t3-swarm` |
| --- | --- | --- |
| `"auto"` *(default)* | Starts if idle, `steer`s if running a turn, or queues if steering is unavailable | Wake-on-`@mention` (Mode A & Mode B), coalesced `@mention` batches |
| `"steer"` | Injects a message read between tool calls in the active turn | Urgent user directives (`kind: "user"`), immediately halting a wrong path |
| `"queue"` | Starts a new turn after the current turn completes (allows `freshContext: true` to reset context) | Assigning the next task, hot-resetting a session on the same model |
| `"restart"` | Interrupts the active turn and restarts with a new prompt | Exception recovery when a turn is hung or derailed after inspecting via `t3_thread_read` |

> **Important note on `taskId`:** Calling `t3_thread_send` on a finished child thread **creates a new delegated task** and returns a new `taskId`. The Coordinator **must** update `t3_task_id` via `swarm_update_member` so subsequent `task_cancel` calls target the live run. Always pass a deterministic `clientRequestId` for safe retries.

#### `t3_thread_read` — Exception Diagnostics Only
- **Never** call `t3_thread_read` or `task_status` in a polling loop; T3 Code automatically wakes the Coordinator when a delegate completes.
- Call `t3_thread_read({ "threadId": "<id>", "view": "messages" | "activity", "limit": 20 })` only when:
  - `@monitor` reports an `in_progress` task past timeout.
  - Verifying a quota/rate-limit error from the worker's final output.
  - Investigating conflicts or unclear diffs after an abnormal worker exit.

#### `task_cancel` — Safe Delegate Cancellation
- Use `task_cancel({ "taskId": "<t3_task_id>", "reason": "..." })` to stop active/queued turns and PR watches for a delegate.
- **Never** call `t3_thread_interrupt` on a delegate's `childThreadId`.

### 3.4 Sequence Diagram: Multi-Provider Orchestration

```mermaid
sequenceDiagram
    actor User
    participant Coord as Coordinator
    participant T3 as T3 Code Runtime
    participant Swarm as t3-swarm Daemon
    participant W1 as backend-1 (Provider A)
    participant V1 as verifier (Provider B)

    User->>Coord: /swarm "Implement feature X"
    Coord->>T3: orchestrator_capabilities()
    T3-->>Coord: Valid provider/model/options list
    Coord->>Swarm: swarm_init + swarm_task_create + swarm_task_dep
    Swarm-->>Coord: swarm_id (swm_...) + DAG ready tasks
    Coord->>Swarm: swarm_add_member(backend-1, worker, worktree, Provider A)
    Coord->>T3: delegate_task(isolation: "worktree", mode: "async", target: Provider A)
    T3-->>Coord: taskId_1, childThreadId_1
    Coord->>Swarm: swarm_update_member(backend-1, t3_task_id, t3_thread_id, active)
    Coord->>Swarm: swarm_add_member(verifier, verifier, shared, Provider B)
    Coord->>T3: delegate_task(isolation: "shared", mode: "async", target: Provider B)
    T3-->>Coord: taskId_2, childThreadId_2
    Coord->>Swarm: swarm_update_member(verifier, t3_task_id, t3_thread_id, waiting)
    W1->>Swarm: swarm_post(kind: "review", "@verifier ...")
    W1->>Swarm: swarm_update_member(backend-1, state: "waiting")
    W1-->>T3: End turn
    T3-->>Coord: Delegate completion wake (backend-1)
    Coord->>Swarm: swarm_board_read(since_seq)
    Coord->>T3: t3_thread_send(childThreadId_2, mode: "auto", wake brief)
    T3-->>Coord: taskId_3
    Coord->>Swarm: swarm_update_member(verifier, t3_task_id: taskId_3, state: "active")
    V1->>Swarm: swarm_post(kind: "verdict", "VERDICT: PASS @coordinator")
    V1-->>T3: End turn
    T3-->>Coord: Delegate completion wake (verifier)
```

---

## 4. Wake-on-`@mention` Design (Mode A & Mode B)

### 4.1 `@mention` Parsing Rules in `t3-swarm-core`

Upon receiving `swarm_post`, `t3-swarm-core` runs deterministic parsing before committing the SQLite transaction:

1. **Strip ignored regions:** Remove fenced code blocks (`` ```...``` `` / `` ````...```` ``), inline code (`` `...` ``), and email patterns (`[a-zA-Z0-9._%+-]+@[a-zA-Z0-9.-]+`).
2. **Extraction regex:** Scan token boundaries with `(?<![a-zA-Z0-9._%+-])@([a-z0-9][a-z0-9_-]{0,23})(?![a-zA-Z0-9_-])`.
3. **Expand & filter:**
   - `@all`: expands to every member in the swarm **except** the post author and members in `paused_quota` or `killed`.
   - `@system`: ignored (no executable thread).
   - Drop self-mentions (`target == author.name`).
   - Record every valid mention in the post's `mentions[]`, and **include in `wake_targets[]` only** members eligible to receive a wake (`state` is `active` or `waiting`, and not suppressed by anti-ping-pong budget or swarm pause).
4. **Return payload structure in `swarm_post`:**
   ```json
   {
     "swarm_id": "swm_01j9a2b3c4d5",
     "post_seq": 14,
     "event_seq": 31,
     "mentions": ["verifier", "coordinator"],
     "wake_targets": [
       {
         "member_id": "mem_02k3m4n5p6q7",
         "name": "verifier",
         "role": "verifier",
         "state": "waiting",
         "t3_thread_id": "thr_abc123",
         "reason": "explicit_mention",
         "priority": "normal"
       }
     ],
     "suppressed_targets": [
       {
         "name": "backend-2",
         "reason": "paused_quota"
       }
     ]
   }
   ```

---

### 4.2 Mode A — Coordinator-Driven Wake (MVP Default, Zero Core Coupling)

Mode A operates 100% through T3 Code's existing native tools with no internal hooks or external daemons:

1. **Worker posts & yields:**
   - Calls `swarm_post` with `@verifier` (or `@<worker>`, `@coordinator`, `@all`).
   - If no independent work remains, calls `swarm_update_member(state: "waiting")` and ends its turn with a brief summary containing `post_seq` and `wake_targets`.
2. **T3 Code wakes the Coordinator automatically:**
   - Because workers run under `delegate_task`, T3 Code emits a delegate completion event to the Coordinator when the worker's turn ends (no polling).
3. **Coordinator coalesces & forwards wakes:**
   - Calls `swarm_board_read({ "swarm_id": "...", "since_seq": last_dispatched_seq })`.
   - Coalesces all new posts whose `wake_targets` point to the same member into **one single message** (Wake Message template in Section 8).
   - Skips members in `paused_quota` or `killed`.
   - Calls `swarm_update_member(target, state: "active")` and `t3_thread_send(t3_thread_id, mode: "auto", message, clientRequestId)`.
   - Updates `t3_task_id` if `t3_thread_send` returns a new `taskId`.
   - Advances `last_dispatched_seq` to the highest processed `post_seq`.
4. **Handling Dashboard UI user posts (`kind: "user"`):**
   - In pure Mode A, a `user` post sent via `POST /api/v1/swarms/:id/control` is persisted to SQLite (`event_seq` advances, `board.posted` emitted) and shown as `pending_dispatch` in the UI.
   - When the Coordinator finishes its next turn (or is pinged in its thread by the user), it reads `swarm_board_read(since_seq)` and dispatches all pending `user` posts via `t3_thread_send(..., mode: "steer" | "auto")`.

```mermaid
sequenceDiagram
    participant W1 as backend-1
    participant Swarm as t3-swarm Daemon
    participant T3 as T3 Code (Delegate Event)
    participant Coord as Coordinator
    participant V1 as verifier

    W1->>Swarm: swarm_post(kind: "review", "@verifier please review tsk_02")
    Swarm-->>W1: post_seq=14, wake_targets=[verifier]
    W1->>Swarm: swarm_update_member(backend-1, state: "waiting")
    W1-->>T3: End turn (summary: post_seq=14, wake=[verifier])
    T3-->>Coord: Delegate completion wake
    Coord->>Swarm: swarm_board_read(since_seq=10)
    Swarm-->>Coord: posts 11..14 (coalesced target: verifier)
    Coord->>Swarm: swarm_update_member(verifier, state: "active")
    Coord->>T3: t3_thread_send(verifier.t3_thread_id, mode: "auto", "Wake batch [11..14]")
    T3-->>Coord: taskId_new
    Coord->>Swarm: swarm_update_member(verifier, t3_task_id: taskId_new)
    T3->>V1: Start / steer review turn
```

---

### 4.3 Mode B — Direct Wake Bridge (Optional Phase 2)

Mode B lets the `t3-swarm-server` daemon push wakes directly into T3 Code even when the Coordinator is idle or when the user posts `kind: "user"` from the Dashboard UI. It is **disabled by default** (`T3_SWARM_WAKE_MODE=coordinator`); enable with `T3_SWARM_WAKE_MODE=bridge`.

#### Pluggable Adapters via `WakeBridge` Trait

| Adapter | When Used | Mechanism |
| --- | --- | --- |
| `NoopWakeBridge` | Mode A default | Performs no outbound calls; wakes wait for Coordinator delegate completion |
| `T3AcpCliWakeBridge` | T3 Code host exposing ACP fallback env vars | Invokes `t3_thread_send` via CLI: on Windows pipes JSON on stdin to `$env:T3_ACP_MCP_CALL t3_thread_send -` (`\uXXXX` escaped); on POSIX calls `ELECTRON_RUN_AS_NODE=1 "$T3_ACP_MCP_NODE" ${T3_ACP_MCP_ENTRYPOINT:+"$T3_ACP_MCP_ENTRYPOINT"} acp-mcp-call t3_thread_send '<json>'` |
| `LocalRpcWakeBridge` | Advanced integration when T3 exposes a local HTTP/IPC hook | Sends signed loopback JSON-RPC to `T3_SWARM_WAKE_RPC_URL` with a bearer token from env/secret |

#### 5 Mandatory Protection Layers (Strict Loop Guards)

1. **Debounce / Coalesce Window (`2000ms` default):** Multiple consecutive mentions of the same member within 2 seconds merge into exactly 1 `t3_thread_send` covering `[from_seq..to_seq]`.
2. **State & Swarm Suppression:**
   - Completely skipped when `SwarmStatus != active`.
   - Completely skipped when `MemberState` is `paused_quota` or `killed`.
   - When a member is `active`, **do not** spam `steer` for ordinary `update`/`review` posts (defer to `queue` or wait for `waiting`); immediate `steer` is allowed only for urgent `kind: "user"` or `kind: "alert"` posts.
3. **Cooldown & Rate Limit:**
   - Minimum **15 seconds** cooldown between consecutive wakes to the same `member_id` (excluding `kind: "user"`).
   - Hard cap of **10 wakes / minute / swarm**.
4. **Causal `wake_depth` Limit & Anti-Ping-Pong:**
   - Each wake chain inherits `wake_depth` (starting at `0` from `user` or `coordinator`).
   - When `wake_depth >= 6` (configurable) or the 3-round review anti-ping-pong budget is hit: block automatic worker <-> verifier wakes, emit `EventType::BudgetExceeded` (`budget.exceeded`), and send a single `alert` to `@coordinator`.
5. **Idempotency & Circuit Breaker:**
   - `clientRequestId = "wake:{swarm_id}:{member_id}:{from_seq}-{to_seq}"` prevents double-sends on retry.
   - After **3 consecutive adapter failures**, the circuit breaker trips `OPEN` for 60 seconds, falls back to Mode A, and posts a `kind: "alert"` to the board notifying the Coordinator.

#### Rust Sketch (`crates/t3-swarm-server/src/wake_bridge.rs`)

```rust
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};
use t3_swarm_core::{MemberState, PostKind, SwarmStatus};
use tokio::io::AsyncWriteExt;
use tokio::process::Command;
use tokio::sync::Mutex;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WakeRequest {
    pub swarm_id: String,
    pub member_id: String,
    pub member_name: String,
    pub t3_thread_id: String,
    pub from_post_seq: i64,
    pub to_post_seq: i64,
    pub post_kind: PostKind,
    pub wake_depth: u32,
    pub mode: WakeSendMode, // "auto" | "steer" | "queue"
    pub client_request_id: String,
    pub message: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WakeSendMode {
    Auto,
    Steer,
    Queue,
}

#[derive(Debug, Clone)]
pub enum GuardDecision {
    Allow,
    Suppress { reason: &'static str },
    EscalateBudgetExceeded { target_coordinator: String },
}

pub struct WakeGuardConfig {
    pub debounce: Duration,          // default: 2_000 ms
    pub member_cooldown: Duration,   // default: 15 s
    pub max_wakes_per_minute: usize, // default: 10
    pub max_wake_depth: u32,         // default: 6
    pub breaker_threshold: u32,      // default: 3 consecutive failures
    pub breaker_open_for: Duration,  // default: 60 s
}

pub struct WakeGuardState {
    last_wake_by_member: HashMap<String, Instant>,
    swarm_window: Vec<Instant>,
    consecutive_failures: u32,
    breaker_opened_at: Option<Instant>,
}

pub fn evaluate_guard(
    cfg: &WakeGuardConfig,
    state: &mut WakeGuardState,
    swarm_status: SwarmStatus,
    member_state: MemberState,
    req: &WakeRequest,
    now: Instant,
) -> GuardDecision {
    if swarm_status != SwarmStatus::Active {
        return GuardDecision::Suppress { reason: "swarm_not_active" };
    }
    match member_state {
        MemberState::PausedQuota => return GuardDecision::Suppress { reason: "paused_quota" },
        MemberState::Killed => return GuardDecision::Suppress { reason: "member_killed" },
        MemberState::Active if !matches!(req.post_kind, PostKind::User | PostKind::Alert) => {
            return GuardDecision::Suppress { reason: "member_busy_defer_to_queue" };
        }
        _ => {}
    }
    if let Some(opened_at) = state.breaker_opened_at {
        if now.duration_since(opened_at) < cfg.breaker_open_for {
            return GuardDecision::Suppress { reason: "circuit_breaker_open_fallback_mode_a" };
        }
        state.breaker_opened_at = None;
    }
    if req.wake_depth >= cfg.max_wake_depth {
        return GuardDecision::EscalateBudgetExceeded {
            target_coordinator: "coordinator".to_string(),
        };
    }
    if req.post_kind != PostKind::User {
        if let Some(last) = state.last_wake_by_member.get(&req.member_id) {
            if now.duration_since(*last) < cfg.member_cooldown {
                return GuardDecision::Suppress { reason: "cooldown_active" };
            }
        }
    }
    state.swarm_window.retain(|t| now.duration_since(*t) < Duration::from_secs(60));
    if state.swarm_window.len() >= cfg.max_wakes_per_minute {
        return GuardDecision::Suppress { reason: "swarm_rate_limit" };
    }
    state.last_wake_by_member.insert(req.member_id.clone(), now);
    state.swarm_window.push(now);
    GuardDecision::Allow
}

#[async_trait]
pub trait WakeBridge: Send + Sync {
    async fn send_wake(&self, req: &WakeRequest) -> anyhow::Result<Option<String>>;
}

/// Escapes all non-ASCII characters as \uXXXX for safe Windows pipe/PowerShell transport.
fn to_ascii_safe_json<T: Serialize>(value: &T) -> anyhow::Result<String> {
    let raw = serde_json::to_string(value)?;
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if ch.is_ascii() {
            out.push(ch);
        } else {
            for unit in ch.encode_utf16(&mut [0u16; 2]) {
                out.push_str(&format!("\\u{unit:04x}"));
            }
        }
    }
    Ok(out)
}

pub struct T3AcpCliWakeBridge {
    pub win_mcp_call_bin: Option<String>, // T3_ACP_MCP_CALL
    pub node_bin: Option<String>,         // T3_ACP_MCP_NODE
    pub entrypoint: Option<String>,       // T3_ACP_MCP_ENTRYPOINT
    pub guard_state: Arc<Mutex<WakeGuardState>>,
}

#[async_trait]
impl WakeBridge for T3AcpCliWakeBridge {
    async fn send_wake(&self, req: &WakeRequest) -> anyhow::Result<Option<String>> {
        let payload = serde_json::json!({
            "threadId": req.t3_thread_id,
            "mode": req.mode,
            "clientRequestId": req.client_request_id,
            "message": req.message,
        });
        let json = to_ascii_safe_json(&payload)?;

        #[cfg(windows)]
        let output = {
            let bin = self
                .win_mcp_call_bin
                .as_deref()
                .ok_or_else(|| anyhow::anyhow!("missing T3_ACP_MCP_CALL"))?;
            let mut child = Command::new(bin)
                .args(["t3_thread_send", "-"])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()?;
            if let Some(mut stdin) = child.stdin.take() {
                stdin.write_all(json.as_bytes()).await?;
            }
            child.wait_with_output().await?
        };

        #[cfg(not(windows))]
        let output = {
            let node = self
                .node_bin
                .as_deref()
                .ok_or_else(|| anyhow::anyhow!("missing T3_ACP_MCP_NODE"))?;
            let mut cmd = Command::new(node);
            cmd.env("ELECTRON_RUN_AS_NODE", "1");
            if let Some(ep) = &self.entrypoint {
                cmd.arg(ep);
            }
            cmd.args(["acp-mcp-call", "t3_thread_send", &json]);
            cmd.output().await?
        };

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            anyhow::bail!("wake bridge failed: {stderr}");
        }
        let parsed: serde_json::Value = serde_json::from_slice(&output.stdout)?;
        Ok(parsed.get("taskId").and_then(|v| v.as_str()).map(str::to_owned))
    }
}
```

#### Sequence Diagram: Mode B Direct Wake Bridge

```mermaid
sequenceDiagram
    participant UI as Dashboard / Worker
    participant Swarm as t3-swarm Daemon
    participant Deb as WakeDebouncer (2s)
    participant Guard as WakeGuard (5 layers)
    participant Bridge as T3AcpCliWakeBridge
    participant Target as Target T3 Thread

    UI->>Swarm: swarm_post / user control post
    Swarm->>Deb: enqueue(wake_target, post_seq, wake_depth)
    Note over Deb: Coalesce posts within 2000ms
    Deb->>Guard: evaluate_guard(status, state, depth, cooldown, rate)
    alt Suppressed (paused_quota / killed / cooldown)
        Guard-->>Swarm: Suppress (log only, do not send)
    else wake_depth exceeded
        Guard-->>Swarm: Escalate -> emit budget.exceeded + alert @coordinator
    else Allowed
        Guard-->>Bridge: Allow (clientRequestId)
        Bridge->>Target: T3_ACP_MCP_CALL t3_thread_send(mode: "auto")
        alt Success
            Target-->>Bridge: new taskId
            Bridge-->>Swarm: update t3_task_id + reset breaker
        else 3 consecutive failures
            Bridge-->>Swarm: Open circuit breaker (60s) + fallback Mode A + post alert
        end
    end
```

### 4.4 Comparison: Mode A vs Mode B

| Criterion | Mode A (Coordinator-driven, MVP) | Mode B (Direct Wake Bridge, Phase 2) |
| --- | --- | --- |
| Dependency on T3 core / internal env | **Zero** (uses public MCP tools only) | Requires `T3_ACP_MCP_CALL` / `T3_ACP_MCP_NODE` or local RPC hook |
| Worker -> worker wake latency | Waits for worker turn end -> Coordinator wakes & coalesces | Near-realtime (~2s debounce) |
| User post from Dashboard UI | Waits for Coordinator next turn / user ping | Wakes target thread directly and immediately |
| Loop / token-spam risk | Low (central Coordinator control) | Moderate — requires all 5 `WakeGuard` layers + breaker |
| Failure fallback | Not needed | Auto-falls back to Mode A when circuit breaker is `OPEN` |

---

## 5. Git Worktree + `@verifier` Handoff Workflow & Anti-Ping-Pong Guard

### 5.1 Criteria for `isolation: "shared"` vs `"worktree"`

| `WorkspaceMode` | Used For | Constraints |
| --- | --- | --- |
| `"shared"` | Read/test-only `@verifier`, `research`/`design` workers, or a single worker not editing the repo concurrently with anyone else | Never allow >= 2 `shared` workers to edit files concurrently |
| `"worktree"` | Every worker editing code/tests in parallel (`implementation`, `test`) | T3 Code creates an isolated checkout from the parent commit; uncommitted edits in the parent are **not** copied into the worktree |

### 5.2 Worker Handoff (`kind: "review"`)

When finishing `tsk_<short>` inside `isolation: "worktree"`, the worker has **2 handoff options**:

1. **Standard method (commit on worktree branch — recommended):**
   - Run build/tests locally inside the worktree.
   - Commit changes cleanly onto the worktree branch (do not push unless requested by the user).
   - Call `swarm_task_update(task_id, status: "in_review", metadata: { branch, base_sha, head_sha, worktree_path })`.
   - Call `swarm_post(kind: "review")` mentioning `@verifier`, specifying `branch`, `base_sha..head_sha`, `worktree_path`, modified files, and test commands + results.

2. **Fallback method (`git diff --binary` patch — required when `@verifier` cannot read unpushed commits or runs in a remote worktree):**
   ```bash
   # Stage intent-to-add for untracked files so they appear in the diff
   git add -N .
   git diff --binary <base_sha> > /tmp/<task_id>.patch
   ```
   - If the patch is **< 32 KB**: embed the patch directly in `swarm_post(kind: "review")`.
   - If the patch is **>= 32 KB**: write it to a shared local path (e.g., repo scratch directory or `T3_SWARM_HOME/artifacts/<swarm_id>/<task_id>.patch`) and post the path, `sha256`, and `git diff --stat <base_sha>` in the `review` post.

### 5.3 Independent Verification by `@verifier` (`kind: "verdict"`)

1. `@verifier` inspects the actual diff from `base_sha..head_sha` (or tests the patch via `git apply --check` / temporary worktree without modifying the worker's source tree).
2. Re-runs relevant build/lint/test commands directly (never trusts the worker's self-report blindly).
3. Posts `swarm_post(kind: "verdict")` using the canonical format:
   - **Pass:** Start with `VERDICT: PASS — <task_id>`, list commands run + outputs, mention `@coordinator` to schedule landing/merge.
   - **Needs rework:** Start with `VERDICT: CHANGES_REQUESTED — <task_id> (round <n>/3)`, list each issue by `file:line`, repro steps, root cause, and pass criteria; mention `@<worker_name>`.

### 5.4 Anti-Ping-Pong Budget (3-Round Review Limit)

`t3-swarm-core` maintains a durable `review_round` counter in SQLite keyed by `(swarm_id, task_id, worker_member_id, verifier_member_id)`:

- Each `kind: "verdict"` containing `CHANGES_REQUESTED` increments `review_round += 1`.
- **Rounds 1-2:** Emits `wake_targets` back to `@<worker>` to fix issues and resubmit `kind: "review"`.
- **Round 3 still `CHANGES_REQUESTED` (or any 4th rejection):**
  1. `t3-swarm-core` **blocks** automatic wakes back to the worker.
  2. Transitions the task to `TaskStatus::Blocked`.
  3. Emits `EventType::BudgetExceeded` (`budget.exceeded`) with payload `{ task_id, worker, verifier, rounds: 3, max_rounds: 3 }`.
  4. Auto-creates a `kind: "alert"` post mentioning `@coordinator` (routing `wake_targets` to `@coordinator`) so the Coordinator or human intervenes: split the task, switch models, fix directly, or ask the user.

### 5.5 Mandatory Land/Merge Before `swarm_kill_member` (`worktree_landed: true` Guard)

Any worker with `workspace_mode: "worktree"` **cannot** be killed until its changes are integrated:

1. **Coordinator lands the code:** Merge/cherry-pick `head_sha` (or apply the `git diff --binary` patch) into the integration branch, resolve any conflicts, and run smoke tests over the affected scope.
2. **Close the task:** Call `swarm_task_update(task_id, status: "done")` (or `"cancelled"` if intentionally discarded).
3. **Stop any live delegate:** Call `task_cancel(t3_task_id, reason)`.
4. **Kill member with guard confirmation:**
   ```json
   {
     "swarm_id": "swm_01j9a2b3c4d5",
     "member_id": "mem_02k3m4n5p6q7",
     "worktree_landed": true,
     "reason": "Merged commit abc1234 into feat/auth and smoke tests passed"
   }
   ```
   - If `workspace_mode == "worktree"` and `worktree_landed: true` is **missing** (and `discard_worktree: true` with an explicit `reason` is not supplied), the server **must reject** with error code `WORKTREE_NOT_LANDED` and leave `MemberState` unchanged.
   - When valid, the server marks `state: "killed"` and emits `EventType::MemberKilled` (`member.killed`).

### 5.6 Sequence Diagram: Worktree -> `@verifier` -> Anti-Ping-Pong -> Land -> Kill

```mermaid
sequenceDiagram
    participant W1 as backend-1 (worktree)
    participant Swarm as t3-swarm Core
    participant V1 as verifier (shared)
    participant Coord as Coordinator

    W1->>W1: Edit code + test + commit (or git diff --binary)
    W1->>Swarm: swarm_task_update(tsk_02, in_review, branch, head_sha)
    W1->>Swarm: swarm_post(kind: "review", "@verifier ...")
    Coord->>V1: Wake verifier (Mode A / Mode B)
    V1->>V1: Inspect diff + re-run tests
    alt Round <= 2 & CHANGES_REQUESTED
        V1->>Swarm: swarm_post(kind: "verdict", "CHANGES_REQUESTED (round 1/3) @backend-1")
        Swarm-->>V1: review_round=1, wake_targets=[backend-1]
        Coord->>W1: Wake backend-1 to fix findings
    else Round == 3 & still CHANGES_REQUESTED
        V1->>Swarm: swarm_post(kind: "verdict", "CHANGES_REQUESTED (round 3/3) @backend-1")
        Swarm->>Swarm: Block worker wake + task=blocked + emit budget.exceeded
        Swarm-->>Coord: alert @coordinator (intervention required)
    else VERDICT: PASS
        V1->>Swarm: swarm_post(kind: "verdict", "VERDICT: PASS @coordinator")
        Coord->>Coord: Merge/cherry-pick/apply patch + smoke test
        Coord->>Swarm: swarm_task_update(tsk_02, done)
        Coord->>Swarm: swarm_kill_member(backend-1, worktree_landed: false)
        Swarm-->>Coord: ERROR WORKTREE_NOT_LANDED (guard blocked)
        Coord->>Swarm: swarm_kill_member(backend-1, worktree_landed: true)
        Swarm-->>Coord: OK -> emit member.killed
    end
```

---

## 6. Rust `@monitor` Stall-Detection Engine (`tokio::time::interval`)

`@monitor` is a **zero-token** background watchdog inside `crates/t3-swarm-server/src/monitor.rs` — it never invokes an LLM on a timer, instead scanning the SQLite snapshot every `tick_interval` (default `30s`) and nudging only when genuinely stalled.

### 6.1 4 Stall-Detection Predicates

| Predicate (`reason`) | Description | Default Threshold | Single Nudge Target |
| --- | --- | --- | --- |
| `all_waiting_with_open_tasks` | Every live member (excluding `paused_quota`/`killed`/`monitor`) is `waiting`, yet `pending`/`in_progress`/`in_review` tasks remain open | `idle_grace_secs = 90` | `@coordinator` |
| `pending_approval_timeout` | A `kind: "question"` or `kind: "alert"` post has gone unanswered for longer than N minutes (stale pending approval / user decision) | `approval_timeout_secs = 300` | `@coordinator` (escalates to user banner after `max_nudges`) |
| `member_paused_quota_blocking` | A `paused_quota` member holds an `in_progress`/`in_review` task or blocks downstream DAG tasks | `quota_alert_secs = 60` | `@coordinator` *(**never** nudge a paused member)* |
| `task_in_progress_timeout` | An `in_progress` task has seen no related `task.updated` or `board.posted` past timeout | `task_timeout_secs = 900` | Attempt 1: assignee (if `active`/`waiting`); attempt 2+: escalate to `@coordinator` |

### 6.2 Exponential Backoff & Anti-Spam Policy

- **Skip inactive swarms:** If `SwarmStatus` is `paused`, `completed`, or `closed` -> skip the tick.
- **Backoff formula:** `delay(attempt) = min(base * 2^(attempt - 1), max) * jitter`, with defaults `base = 120s`, `max = 1800s`, `jitter in [0.9, 1.1]`.
- **`max_nudges = 4` cap:** After 4 nudges for the same `(swarm_id, reason, fingerprint)` with no advancing business `event_seq`, `@monitor` stops auto-nudging and raises an escalation flag on the Dashboard for human review.
- **Instant reset:** Any genuine progress event (non-monitor `board.posted`, `task.updated`, `member.state_changed`, `member.model_switched`, `member.killed`) clears the backoff state for that fingerprint.
- **Event & post:** Each nudge inserts exactly one `PostKind::Alert` post (author `monitor`) and emits `EventType::MonitorNudged` (`monitor.nudged`) with payload:
  ```json
  {
    "reason": "task_in_progress_timeout",
    "target_member": "backend-1",
    "attempt": 1,
    "next_backoff_secs": 124,
    "stalled_task_ids": ["tsk_02"],
    "last_progress_event_seq": 27
  }
  ```
  When Mode B is enabled, nudges route through `WakeBridge` (enforcing all `WakeGuard` layers in Section 4.3); in Mode A, nudges persist on the board and stream over WebSocket to the Dashboard UI immediately.

### 6.3 Rust Sketch (`crates/t3-swarm-server/src/monitor.rs`)

```rust
use rand::Rng;
use serde::Serialize;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use t3_swarm_core::{MemberRole, MemberState, PostKind, SwarmStatus, TaskStatus};
use tokio::time::{interval, MissedTickBehavior};
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone)]
pub struct MonitorConfig {
    pub tick_interval: Duration,         // default: 30s
    pub idle_grace: Duration,            // default: 90s
    pub approval_timeout: Duration,      // default: 300s
    pub quota_alert_after: Duration,     // default: 60s
    pub task_timeout: Duration,          // default: 900s
    pub backoff_base: Duration,          // default: 120s
    pub backoff_max: Duration,           // default: 1800s
    pub max_nudges: u32,                 // default: 4
}

impl Default for MonitorConfig {
    fn default() -> Self {
        Self {
            tick_interval: Duration::from_secs(30),
            idle_grace: Duration::from_secs(90),
            approval_timeout: Duration::from_secs(300),
            quota_alert_after: Duration::from_secs(60),
            task_timeout: Duration::from_secs(900),
            backoff_base: Duration::from_secs(120),
            backoff_max: Duration::from_secs(1800),
            max_nudges: 4,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct MonitorNudgePayload {
    pub reason: &'static str,
    pub target_member: String,
    pub attempt: u32,
    pub next_backoff_secs: u64,
    pub stalled_task_ids: Vec<String>,
    pub last_progress_event_seq: i64,
}

#[derive(Debug, Clone, Hash, PartialEq, Eq)]
struct StallKey {
    swarm_id: String,
    reason: &'static str,
    fingerprint: String,
}

struct NudgeEntry {
    attempts: u32,
    last_progress_seq: i64,
    next_allowed_at: Instant,
}

#[derive(Default)]
struct NudgeTracker {
    entries: HashMap<StallKey, NudgeEntry>,
}

impl NudgeTracker {
    fn next_backoff(cfg: &MonitorConfig, attempt: u32) -> Duration {
        let shift = attempt.saturating_sub(1).min(10);
        let raw_secs = cfg.backoff_base.as_secs().saturating_mul(1u64 << shift);
        let capped = raw_secs.min(cfg.backoff_max.as_secs()) as f64;
        let jitter: f64 = rand::rng().random_range(0.9..=1.1);
        Duration::from_secs((capped * jitter).round().max(1.0) as u64)
    }

    fn should_nudge(
        &mut self,
        cfg: &MonitorConfig,
        key: StallKey,
        progress_seq: i64,
        now: Instant,
    ) -> Option<(u32, Duration)> {
        let entry = self.entries.entry(key).or_insert(NudgeEntry {
            attempts: 0,
            last_progress_seq: progress_seq,
            next_allowed_at: now,
        });
        if progress_seq > entry.last_progress_seq {
            entry.attempts = 0;
            entry.last_progress_seq = progress_seq;
            entry.next_allowed_at = now;
        }
        if entry.attempts >= cfg.max_nudges || now < entry.next_allowed_at {
            return None;
        }
        entry.attempts += 1;
        let backoff = Self::next_backoff(cfg, entry.attempts);
        entry.next_allowed_at = now + backoff;
        Some((entry.attempts, backoff))
    }
}

pub async fn run_monitor_loop(
    repo: Arc<crate::AppState>,
    cfg: MonitorConfig,
    shutdown: CancellationToken,
) {
    let mut ticker = interval(cfg.tick_interval);
    ticker.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let mut tracker = NudgeTracker::default();

    loop {
        tokio::select! {
            _ = shutdown.cancelled() => {
                tracing::info!("@monitor watchdog shutting down");
                break;
            }
            _ = ticker.tick() => {
                let now = Instant::now();
                let Ok(swarms) = repo.list_active_swarm_snapshots().await else {
                    continue;
                };
                for snap in swarms {
                    if snap.swarm.status != SwarmStatus::Active {
                        continue;
                    }
                    if let Some((reason, target, stalled_ids)) = detect_stall(&snap, &cfg) {
                        // Guarantee we never nudge a paused_quota or killed member
                        let target_ok = snap.members.iter().any(|m| {
                            m.name == target
                                && !matches!(m.state, MemberState::PausedQuota | MemberState::Killed)
                        });
                        let final_target = if target_ok { target } else { "coordinator".to_string() };
                        let fp = format!("{final_target}:{}", stalled_ids.join(","));
                        let key = StallKey {
                            swarm_id: snap.swarm.swarm_id.clone(),
                            reason,
                            fingerprint: fp,
                        };
                        if let Some((attempt, backoff)) =
                            tracker.should_nudge(&cfg, key, snap.latest_business_event_seq, now)
                        {
                            let payload = MonitorNudgePayload {
                                reason,
                                target_member: final_target.clone(),
                                attempt,
                                next_backoff_secs: backoff.as_secs(),
                                stalled_task_ids: stalled_ids,
                                last_progress_event_seq: snap.latest_business_event_seq,
                            };
                            if let Err(err) = repo
                                .emit_monitor_nudge(&snap.swarm.swarm_id, PostKind::Alert, payload)
                                .await
                            {
                                tracing::warn!(?err, "failed to emit monitor.nudged");
                            }
                        }
                    }
                }
            }
        }
    }
}

fn detect_stall(
    snap: &crate::SwarmSnapshot,
    cfg: &MonitorConfig,
) -> Option<(&'static str, String, Vec<String>)> {
    // 1. A paused_quota member blocking a task / DAG -> prioritize alerting coordinator
    let quota_blocked: Vec<String> = snap
        .tasks
        .iter()
        .filter(|t| matches!(t.status, TaskStatus::InProgress | TaskStatus::InReview))
        .filter(|t| {
            snap.members.iter().any(|m| {
                Some(m.member_id.as_str()) == t.assignee_member_id.as_deref()
                    && m.state == MemberState::PausedQuota
            })
        })
        .map(|t| t.task_id.clone())
        .collect();
    if !quota_blocked.is_empty() && snap.quota_pause_age() >= cfg.quota_alert_after {
        return Some(("member_paused_quota_blocking", "coordinator".into(), quota_blocked));
    }

    // 2. Pending approval / question / alert unanswered past threshold
    if snap.oldest_unanswered_question_age().is_some_and(|d| d >= cfg.approval_timeout) {
        return Some(("pending_approval_timeout", "coordinator".into(), vec![]));
    }

    // 3. An in_progress task past timeout with no updates
    if let Some(task) = snap.oldest_stale_in_progress(cfg.task_timeout) {
        let target = snap
            .members
            .iter()
            .find(|m| Some(m.member_id.as_str()) == task.assignee_member_id.as_deref())
            .map(|m| m.name.clone())
            .unwrap_or_else(|| "coordinator".into());
        return Some(("task_in_progress_timeout", target, vec![task.task_id.clone()]));
    }

    // 4. All members (excluding monitor/paused_quota/killed) are waiting with open tasks remaining
    let has_open_tasks = snap
        .tasks
        .iter()
        .any(|t| matches!(t.status, TaskStatus::Pending | TaskStatus::InProgress | TaskStatus::InReview));
    let active_members: Vec<_> = snap
        .members
        .iter()
        .filter(|m| m.role != MemberRole::Monitor)
        .filter(|m| !matches!(m.state, MemberState::PausedQuota | MemberState::Killed))
        .collect();
    if has_open_tasks
        && !active_members.is_empty()
        && active_members.iter().all(|m| m.state == MemberState::Waiting)
        && snap.time_since_last_business_event() >= cfg.idle_grace
    {
        return Some(("all_waiting_with_open_tasks", "coordinator".into(), vec![]));
    }

    None
}
```

---

## 7. Quota-Pause & Hot Model-Switching Protocol

### 7.1 Detecting Quota / Rate-Limit Errors & Safe Pausing

Quota/rate-limit error patterns (matched by workers and Coordinator diagnostics via `t3_thread_read`):

- HTTP status `429 Too Many Requests`
- Error codes/strings: `quota_exceeded`, `insufficient_quota`, `rate_limit_exceeded`, `usage_limit_reached`, `overloaded_error`, `billing_hard_limit_reached`, and provider hourly/daily quota exhaustion notices.

**Immediate response procedure (stop blind retries):**
1. **Stop retrying immediately** — never loop LLM calls and risk account throttling or board spam.
2. Call `swarm_update_member(member_id, state: "paused_quota", note: "<error_code>")` -> emits `EventType::MemberStateChanged` (`member.state_changed`).
3. Post **exactly one** `swarm_post(kind: "alert")` mentioning `@coordinator` containing: `member`, active `task_id`, failing `provider/model`, expected reset time (if returned), and current worktree state (`branch` / `head_sha` / uncommitted changes).
4. Both `wake_targets` (Mode A/B) and `@monitor` automatically suppress all outbound messages to members with `state: "paused_quota"`.

### 7.2 6-Step Hot Model-Switching Procedure (Preserves Identity & Board History)

Hot model-switching preserves `member_id`, `member.name`, `role`, task ownership, and full `post_seq` history on the Shared Board — swapping only the execution backend (new model / T3 thread).

1. **Verify state & provider capability:**
   - Ensure the member is in `waiting` or `paused_quota` (if a run is still hung, call `task_cancel(old_t3_task_id, "switching model")` first).
   - Pick a valid `(providerInstanceId, driverKind, model, options)` tuple from `orchestrator_capabilities`. **Without a pre-approved fallback policy, ask the user to choose the replacement model instead of switching silently.**
2. **Update model in `t3-swarm`:**
   - Call `swarm_update_member` with the new `provider`, `model`, `model_options`, and `state: "active"`.
   - `t3-swarm-core` records old model -> new model and emits `EventType::MemberModelSwitched` (`member.model_switched`).
3. **Preserve worktree edits (when `workspace_mode == "worktree"`):**
   - Because a new `delegate_task(..., isolation: "worktree")` creates a fresh checkout from the **parent commit**, commits and uncommitted edits in the old worktree do not carry over automatically.
   - Therefore the Coordinator captures `old_branch`, `old_head_sha`, or exports a `git diff --binary <base_sha>` patch from the old worktree (when locally accessible) and includes it in the rehydration brief so the new child can `cherry-pick` or `git apply` immediately.
4. **Build a Compact Board Rehydration Snapshot (<= 1,500 tokens):**
   - Gather `swarm_get`, `swarm_task_list` (filtered to the member's tasks), and the latest 5-10 relevant posts from `swarm_board_read`.
   - Never paste the entire raw transcript of the old thread.
5. **Launch the new execution:**
   - **Changing model or provider:** Call a new `delegate_task` with the target tuple, matching `isolation`, matching `role`, and the Rehydration Brief (template in Section 8). Bind the new `t3_thread_id` and `t3_task_id` via `swarm_update_member`.
   - **Keeping the same model/provider (context-overflow reset or post-cooldown resume):** Call `t3_thread_send(old_t3_thread_id, mode: "queue", freshContext: true, message: rehydration_brief, clientRequestId)` and update `t3_task_id` via `swarm_update_member`.
6. **Record audit trail:** Call `swarm_post(kind: "system")` logging `<member> switched <old_provider/model> -> <new_provider/model> at post_seq=<n>` so Graph Replay and the Dashboard mark the model switch.

### 7.3 Sequence Diagram: Quota-Pause & Hot Model-Switching

```mermaid
sequenceDiagram
    participant W1 as backend-1 (Provider A)
    participant Swarm as t3-swarm Daemon
    participant Mon as @monitor (tokio)
    participant Coord as Coordinator
    actor User
    participant W1New as backend-1 (Provider B)

    W1--xW1: 429 quota_exceeded (stop retrying immediately)
    W1->>Swarm: swarm_update_member(backend-1, state: "paused_quota")
    Swarm-->>Swarm: emit member.state_changed
    W1->>Swarm: swarm_post(kind: "alert", "@coordinator quota_exceeded tsk_02")
    W1-->>Coord: Delegate completion / alert
    Note over Mon: Detects paused_quota holding tsk_02 -> suppress wake backend-1, nudge @coordinator only
    Coord->>User: Propose replacement model from orchestrator_capabilities
    User-->>Coord: Select Provider B / model Y
    Coord->>Swarm: swarm_update_member(backend-1, provider: B, model: Y, state: "active")
    Swarm-->>Swarm: emit member.model_switched
    Coord->>Swarm: swarm_get + swarm_task_list + swarm_board_read (compact snapshot)
    Coord->>W1New: delegate_task(target: Provider B/Y, isolation: "worktree", rehydration brief)
    W1New-->>Coord: taskId_new, childThreadId_new
    Coord->>Swarm: swarm_update_member(backend-1, t3_task_id, t3_thread_id)
    Coord->>Swarm: swarm_post(kind: "system", "backend-1 switched A/X -> B/Y")
```

---

## 8. Complete `skill/SKILL.md` Template (Copy-Paste Ready)

Copy the block below verbatim into `skill/SKILL.md` (and sync to the provider paths listed in Section 2.3):

````markdown
---
name: swarm
description: Coordinate multi-agent teams on T3 Code with durable state, Shared Board, Task DAG, worktree isolation, cross-provider @verifier, and @monitor stall detection via the `t3-swarm` MCP server.
---

# `/swarm` Protocol for T3 Code (`t3-swarm`)

Follow **zero core coupling**: `t3-swarm` owns state (SQLite WAL, Shared Board, DAG, authoritative `event_seq` clock), while T3 Code executes agents (`orchestrator_capabilities`, `delegate_task`, `t3_thread_send`, `t3_thread_read`, `task_cancel`, `preview_open`, `html_render`).

## 1. MCP Tool Contract (use only these exact 17 tools)

- **Lifecycle (5):** `swarm_init`, `swarm_update`, `swarm_get`, `swarm_list`, `swarm_control`
- **Members (4):** `swarm_add_member`, `swarm_update_member`, `swarm_kill_member`, `swarm_status`
- **Shared Board (2):** `swarm_post`, `swarm_board_read`
- **Task List & DAG (5):** `swarm_task_create`, `swarm_task_update`, `swarm_task_list`, `swarm_task_dep`, `swarm_task_ready`
- **UI / MCP App (1):** `swarm_open_ui` (`_meta.ui.resourceUri = "ui://t3-swarm/dashboard"`)

## 2. ID, Naming & Enum Conventions (`snake_case`)

- `swarm_id`: `swm_<12-char-lowercase-alnum>` | `member_id`: `mem_<12-char-lowercase-alnum>` | `task_id`: `tsk_<short>`
- `member.name`: matches `^[a-z0-9][a-z0-9_-]{0,23}$`. Forbidden: `all`, `system`. `coordinator` is reserved for role `coordinator`. Pools: `<base>-1`..`<base>-k` (<= 24 chars).
- `MemberRole`: `coordinator` | `worker` | `verifier` | `monitor`
- `MemberState`: `active` | `waiting` | `paused_quota` | `killed`
- `WorkspaceMode`: `shared` | `worktree`
- `PostKind`: `brief` | `update` | `question` | `review` | `verdict` | `alert` | `user` | `system`
- `TaskStatus`: `pending` | `in_progress` | `in_review` | `blocked` | `done` | `cancelled`

## 3. Rules for Coordinator

1. **Startup & capability discovery:**
   - Call `orchestrator_capabilities` **exactly once at the start of the thread** before the first `delegate_task`.
   - Never silently swap providers/models when a user-requested choice is unavailable; report clearly and ask.
   - Call `swarm_init`, then register yourself with `swarm_add_member(name: "coordinator", role: "coordinator", workspace_mode: "shared")`.
   - When the user wants the dashboard: call `swarm_open_ui({ swarm_id })`, open Preview Panel via `preview_open` to `http://127.0.0.1:<port>/swarm/<swarm_id>` (or fall back to `html_preview` + `html_render` using `GET /api/v1/swarms/:id/inline-html`).
2. **DAG planning & multi-provider assignment:**
   - Create tasks with `swarm_task_create`, link dependencies with `swarm_task_dep`, and call `swarm_task_ready` to fetch the first parallel batch.
   - Pick `target` by role: fast/cost-efficient coding models for workers; prefer a **different provider or model family** for `@verifier` to ensure independent cross-review.
   - Spawn each member in 2 phases: `swarm_add_member` -> `delegate_task(mode: "async", isolation: workspace_mode, ...)` -> `swarm_update_member` storing `t3_task_id` & `t3_thread_id`.
   - Never use `t3_thread_launch` for workers; never put `git worktree add` in child prompts; never embed secrets in `task`.
3. **Wake-on-`@mention` (Mode A — default):**
   - Never poll `task_status` or `t3_thread_read` in a loop. Wait for T3 Code delegate completion wakes.
   - On wake: call `swarm_board_read(since_seq: last_dispatched_seq)`, coalesce all `wake_targets` per member into **one single message**, skipping `paused_quota`/`killed`.
   - Call `swarm_update_member(target, state: "active")`, send `t3_thread_send(target.t3_thread_id, mode: "auto", message, clientRequestId)`, and **update `t3_task_id`** whenever a new one is returned.
   - Prioritize UI-originated `kind: "user"` posts (`mode: "steer"` if urgent, otherwise `"auto"`).
4. **Land worktree & Kill Guard:**
   - Once `@verifier` returns `VERDICT: PASS`, merge/cherry-pick or apply the `git diff --binary` patch onto the integration branch and run smoke tests.
   - Mark the task `done`, call `task_cancel(t3_task_id, reason)` if still running, then call `swarm_kill_member` with **`worktree_landed: true`** (or `discard_worktree: true` with `reason` when intentionally discarding).
5. **Quota-Pause & Hot Model-Switching:**
   - Never wake or nudge a `paused_quota` member. Await replacement model selection (or apply an approved fallback policy).
   - Call `swarm_update_member` (new model + `state: "active"`), capture old worktree branch/SHA/patch if applicable, build a Compact Board Rehydration Snapshot (<= 1,500 tokens), spawn a new `delegate_task` (or `t3_thread_send` with `freshContext: true` when keeping the same model), bind the new `t3_thread_id`/`t3_task_id`, and post `swarm_post(kind: "system")`.
6. **Handling `budget.exceeded` & completion:**
   - On an anti-ping-pong `alert` (3 review rounds), intervene directly (split task, switch model, fix directly, or escalate to user).
   - When all tasks are `done`/`cancelled` and all worktrees are landed, call `swarm_control` to close the swarm (`closed`) and report a concise summary.

## 4. Rules for Worker

- Stay strictly within your assigned `task_id`; never spawn subagents or new threads.
- Under `isolation: "worktree"`, edit files only inside your worktree and commit cleanly (or run `git add -N . && git diff --binary <base_sha>` to generate a handoff patch).
- On start: `swarm_task_update(task_id, status: "in_progress")` + `swarm_update_member(state: "active")`.
- On blocking ambiguity: `swarm_post(kind: "question", "@coordinator ...")`, set `state: "waiting"`, and end your turn.
- On completion: `swarm_task_update(task_id, status: "in_review", metadata: { branch, base_sha, head_sha, worktree_path })`, post `swarm_post(kind: "review", "@verifier ...")` with test commands and actual outputs (plus patch `< 32 KB` or patch path).
- After posting handoff with no independent work left: call `swarm_update_member(state: "waiting")` and end your turn with a 1-line summary of `post_seq` + `wake_targets`.
- On quota/rate-limit errors (`429`, `quota_exceeded`, `insufficient_quota`, `rate_limit_exceeded`): **stop retrying immediately**, call `swarm_update_member(state: "paused_quota")`, post one `swarm_post(kind: "alert", "@coordinator ...")` including worktree state, and end your turn.

## 5. Rules for `@verifier`

- Verify independently — never patch the worker's source code to make tests pass.
- Read the full diff (`base_sha..head_sha` or `git diff --binary` patch) and re-run actual build/lint/test commands.
- Always respond via `swarm_post(kind: "verdict")`:
  - **Pass:** `VERDICT: PASS — <task_id>` + test command evidence + `@coordinator`.
  - **Needs rework:** `VERDICT: CHANGES_REQUESTED — <task_id> (round <n>/3)` + `file:line` findings, repro steps, pass criteria + `@<worker>`.
- Respect the 3-round anti-ping-pong budget: if round 3 still fails, do not repeat prior guidance — state the blocker clearly so `t3-swarm-core` emits `budget.exceeded` to `@coordinator`.
- End your turn after `swarm_update_member(state: "waiting")` with a summary of `post_seq` + `wake_targets`.

## 6. Rules for `@monitor`

- Stall monitoring runs zero-token by default in Rust (`tokio::time::interval`). If invoked as a diagnostic helper agent:
  - Read-only (`swarm_status`, `swarm_task_list`, `swarm_board_read`); never edit code, kill members, or switch models.
  - Evaluate exactly 4 stall predicates: (1) all members `waiting` with open tasks remaining, (2) pending approval/`question`/`alert` unanswered > N minutes, (3) `paused_quota` member blocking tasks/DAG, (4) `in_progress` task past timeout.
  - **Never** nudge a `paused_quota` or `killed` member.
  - Select exactly **one target** per intervention (prefer `@coordinator` for escalations or quota blocks), honor backoff, and avoid spam.

## 7. Practical Prompt Templates

### 7.1 Worker Brief (`delegate_task.task`)

```text
Swarm: <swarm_id> | You are member: <member_name> (role: worker, member_id: <member_id>)
Workspace: <shared | worktree> | Task: <task_id> — <short title>
Goal & acceptance criteria:
- <criterion 1>
- <criterion 2>
Allowed file scope: <paths>
Required verification commands: <build/test commands>

Mandatory protocol:
1. Use `t3-swarm` MCP tools. Do not spawn subagents or new threads.
2. Mark the task `in_progress` before editing files.
3. When done: commit on your worktree (or export `git diff --binary`), mark task `in_review`, and call `swarm_post(kind: "review")` mentioning `@verifier` with branch/SHA/test results.
4. On 429/quota errors: stop retrying, set `state: "paused_quota"`, post `kind: "alert"` mentioning `@coordinator`, and end your turn.
5. When yielding: set `state: "waiting"` and end with a summary of `post_seq` + `wake_targets`.
```

### 7.2 `@verifier` Brief (`delegate_task.task`)

```text
Swarm: <swarm_id> | You are member: verifier (role: verifier, member_id: <member_id>)
Workspace: shared (read/test only — never edit worker source code)
Mission: Independently review `kind: "review"` posts addressed to `@verifier`.

Mandatory protocol:
1. Read the diff/commit/patch referenced in the review post and re-run actual build/lint/test commands.
2. Post `swarm_post(kind: "verdict")`:
   - PASS: `VERDICT: PASS — <task_id>` + mention `@coordinator`
   - FAIL: `VERDICT: CHANGES_REQUESTED — <task_id> (round <n>/3)` + `file:line`, repro, pass criteria + mention `@<worker>`
3. Honor the 3-round anti-ping-pong budget.
4. Set `state: "waiting"` and end your turn with `post_seq` + `wake_targets`.
```

### 7.3 Wake Message (`t3_thread_send.message`)

```text
[t3-swarm wake] swarm=<swarm_id> target=@<member_name> posts=[<from_seq>..<to_seq>]
Relevant items:
- #<seq> (<kind>) from @<author>: <1-line summary>
Action: Call `swarm_board_read(swarm_id: "<swarm_id>", since_seq: <from_seq - 1>)` to read in full, handle your assignment, update tasks/board, then set `state: "waiting"` when ending your turn.
```

### 7.4 Hot Model-Switch Rehydration Brief

```text
[t3-swarm model-switch rehydration]
Swarm: <swarm_id> | Preserved identity: <member_name> (<member_id>, role: <role>)
Model old -> new: <old_provider/model> -> <new_provider/model>
Held task: <task_id> (<status>)
Old worktree state (must verify/apply before continuing):
- old_branch: <branch or N/A>
- old_head_sha: <sha or N/A>
- patch_path: <git diff --binary path or none>
Board summary through post_seq=<last_seq>:
- <3-5 concise bullets <= 1500 tokens>
First step: Call `swarm_board_read(swarm_id: "<swarm_id>", since_seq: <anchor_seq>)`, confirm diff/commit restoration (if worktree), then resume <task_id>.
```
````

---

## 9. E2E Integration Verification & Common Pitfalls

### 9.1 End-to-End Integration Test Matrix

| # | Scenario | Steps | Expected Result |
| --- | --- | --- | --- |
| 1 | Auto-daemon & `stdio` proxy | Register `t3-swarm mcp` via `t3_mcp_server_update` with no daemon running | Daemon auto-starts on `127.0.0.1:4731` (or ephemeral port), writes `daemon.json`, T3 lists all **17 MCP tools**, `GET /healthz` returns `200` |
| 2 | Streamable HTTP `/mcp` | Run `t3-swarm serve`, configure `url` + `Bearer ${T3_SWARM_TOKEN}` | `swarm_list` succeeds; missing/invalid token returns `401 Unauthorized` |
| 3 | Triple-surface UI | Call `swarm_open_ui`, `preview_open`, fetch `GET /api/v1/swarms/:id/inline-html` -> `html_preview` -> `html_render` | All 3 surfaces show identical snapshot; Preview receives live WS events; `inline-html` <= 512 KB, zero console errors |
| 4 | Multi-provider delegation | `orchestrator_capabilities` -> 1 worker on Provider A (`worktree`) + 1 `@verifier` on Provider B (`shared`) | `swarm_status` stores distinct `provider`, `model`, `t3_thread_id`, and `t3_task_id` |
| 5 | Wake Mode A & coalescing | Worker posts 2 `@verifier` messages consecutively then ends turn | Coordinator wakes via delegate completion, coalesces into **1** `t3_thread_send(mode: "auto")`, updates `t3_task_id` |
| 6 | Wake Mode B loop guards | Enable `T3_SWARM_WAKE_MODE=bridge`, fire 5 mentions in 1s & simulate `wake_depth=6` | Debounced to 1 wake; `paused_quota`/`killed` suppressed; exceeding `wake_depth` emits `budget.exceeded` + breaker falls back to Mode A after 3 failures |
| 7 | Worktree + `@verifier` + anti-ping-pong | Return `CHANGES_REQUESTED` 3 times consecutively on `tsk_02` | Round 3 blocks worker wake, task moves to `blocked`, emits `budget.exceeded` + `alert @coordinator` |
| 8 | `worktree_landed` kill guard | Call `swarm_kill_member` without `worktree_landed: true`, then retry with `true` | First call fails with `WORKTREE_NOT_LANDED`; second transitions to `killed` and emits `member.killed` |
| 9 | `@monitor` + Quota-pause + Hot switch | Mark worker `paused_quota` holding `tsk_02`, wait `quota_alert_secs`, then switch model | `@monitor` emits `monitor.nudged` targeting **only** `@coordinator` (never the paused worker); model switch emits `member.model_switched` and keeps `member_id`/history |

### 9.2 Common Pitfalls to Avoid

- **Windows PowerShell & Unicode in `T3_ACP_MCP_CALL`:** On Windows, do not pass raw JSON as a CLI argument (quotes and non-ASCII characters easily break); always pipe over `stdin` (`-`) and escape non-ASCII as `\uXXXX` like `to_ascii_safe_json` in Section 4.3.
- **Uncommitted new files in `git diff --binary`:** `git diff --binary` skips untracked files by default; always run `git add -N .` before generating a patch.
- **Lost worktree edits on hot model-switch:** A new `delegate_task(..., isolation: "worktree")` always branches from the parent commit, not the old worktree — always pass `old_branch`/`old_head_sha`/patch in the Rehydration Brief.
- **Wrong tool to stop a delegate:** Never call `t3_thread_interrupt` on a delegate's `childThreadId` — always use `task_cancel(taskId)`.
- **Member pool name length & Windows paths:** Pool names `<base>-<k>` must still be <= 24 chars; avoid overly long names that increase `MAX_PATH` risk on Windows worktrees.
- **Assuming fixed port `4731`:** Always read the actual `port` from `swarm_open_ui` output or `daemon.json`, since the daemon can fall back to ephemeral port `0` if `4731` is occupied.
- **`EventType` / MCP tool drift:** Do not add an 18th alias tool (e.g., there is no `swarm_switch_model` or `swarm_pause`); use `swarm_update_member` for model/state changes and `swarm_control` for lifecycle transitions.
