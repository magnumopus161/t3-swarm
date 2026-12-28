# `t3-swarm` — System Architecture, Auto-Daemon, SQLite Schema & Core Domain (`01-architecture-and-schema.md`)

> This document complies 100% with the shared contract in [00-conventions.md](./00-conventions.md) (`spec v1.0.0`, binary `t3-swarm` / `t3-swarm.exe`, Rust Edition `2024`, toolchain `1.99+`). All crate names, paths, IDs, enums, HTTP/WS routes, URIs, 17 MCP tools, and 17 `EventType` values match `00-conventions.md` verbatim so implementation can begin immediately.

---

## 1. Architecture Overview & Cargo Workspace Layout

### 1.1 High-Level Architecture Diagram

```mermaid
flowchart LR
    subgraph Hosts["Agent Processes (T3 Code / MCP Hosts)"]
        C["Coordinator"]
        W1["Worker 1"]
        W2["Worker 2"]
        V["@verifier"]
        M["@monitor"]
    end

    subgraph Proxies["Thin stdio Proxies (N processes)"]
        P0["t3-swarm mcp"]
        P1["t3-swarm mcp"]
        P2["t3-swarm mcp"]
        P3["t3-swarm mcp"]
        P4["t3-swarm mcp"]
    end

    subgraph Daemon["Single Auto-Daemon: t3-swarm serve --daemon (127.0.0.1:4731 | ephemeral)"]
        AX["axum HTTP/WS Server\n(Host/Origin/CSRF/Bearer Middleware)"]
        RMCP["rmcp Streamable HTTP /mcp\n(17 tools + ui:// + swarm://)"]
        UI["rust-embed UI Bundle\n(ui/dist/)"]
        WD["@monitor Watchdog\n(tokio task)"]
        BR["Optional T3 Wake Bridge\n(reqwest)"]
        BUS["tokio::sync::broadcast\n(per-swarm live events)"]
        CORE["t3-swarm-core\n(Domain, State Machine, @mention,\nDAG Cycle, Bounce Guard)"]
        WR["Single-Writer OS Thread\n(BEGIN IMMEDIATE)"]
        RD["Read-Only Connection Pool\n(4-8 SQLite readers)"]
    end

    subgraph Storage["T3_SWARM_HOME"]
        DB[("swarm.db\n+ -wal / -shm")]
        LK["daemon.lock\n(fd-lock)"]
        DJ["daemon.json\n(atomic discovery)"]
    end

    subgraph Viewers["UI Clients"]
        PV["T3 Preview Panel / Browser\n(/, /swarm/:id, WS)"]
        MA["McpAppFrame\n(ui://t3-swarm/dashboard)"]
    end

    C <-->|"stdio JSON-RPC"| P0
    W1 <-->|"stdio JSON-RPC"| P1
    W2 <-->|"stdio JSON-RPC"| P2
    V <-->|"stdio JSON-RPC"| P3
    M <-->|"stdio JSON-RPC"| P4

    P0 & P1 & P2 & P3 & P4 <-->|"HTTP /mcp + Bearer"| AX
    PV <-->|"HTTP/WS + UI Cookie/CSRF"| AX
    MA -.->|"SEP-1865 via Host"| RMCP

    AX --> RMCP
    AX --> UI
    AX --> BUS
    RMCP --> CORE
    WD --> CORE
    WD --> BR
    CORE --> WR
    CORE --> RD
    WR -->|"commit ok"| BUS
    WR --> DB
    RD --> DB
    Daemon --- LK
    Daemon --- DJ
```

**Core architectural principles:**
1. **Single-binary deployment:** The entire backend, thin `stdio` proxy, MCP server, and static UI bundle (`ui/dist/`) are packaged into a single executable (`t3-swarm` / `t3-swarm.exe`).
2. **Single-writer daemon:** Every MCP client process runs only the lightweight thin proxy `t3-swarm mcp`; all state, SQLite WAL transactions, `@monitor` watchdog, and WebSocket fan-out are centralized in the single daemon holding `daemon.lock`.
3. **Database as Single Source of Truth:** All runtime state (`swarms`, `members`, `board_posts`, `tasks`, `task_dependencies`, `events`, `kv_meta`) is durably persisted in `swarm.db`. Crashing or killing the daemon never loses committed events; restarting automatically hydrates from SQLite.
4. **Post-commit event publishing:** Every `EventType` event is pushed to `tokio::sync::broadcast` only **after** the SQLite transaction `COMMIT` succeeds, guaranteeing monotonically increasing `event_seq` order and consistency between the live stream and replay.

### 1.2 Directory & Module Tree of the 3 Crates

```text
t3-swarm/
├── Cargo.toml                         # Workspace root (resolver = "3", edition = "2024")
├── Cargo.lock
└── crates/
    ├── t3-swarm-core/
    │   ├── Cargo.toml
    │   ├── migrations/
    │   │   └── 0001_init.sql          # Base DDL (embedded via include_str!)
    │   └── src/
    │       ├── lib.rs                 # Public re-exports
    │       ├── error.rs               # CoreError (thiserror)
    │       ├── ids.rs                 # SwarmId, MemberId, MemberName, TaskId, PostSeq, EventSeq
    │       ├── domain.rs              # Canonical enums (all 17 EventType) & domain structs
    │       ├── state_machine.rs       # Swarm/Member/Task state transition invariants
    │       ├── mention.rs             # @mention parser & resolver (skips code blocks)
    │       ├── dag.rs                 # DFS cycle detector, Kahn topo sort, ready/auto-block
    │       ├── bounce.rs              # Anti-ping-pong bounce counter per (a, b, task_id)
    │       ├── config.rs              # RuntimePaths (T3_SWARM_HOME), DaemonConfig
    │       └── db/
    │           ├── mod.rs             # Database handle (writer actor + read pool)
    │           ├── pragmas.rs         # PRAGMA WAL init for every connection
    │           ├── migrations.rs      # Migration runner idempotent
    │           ├── writer.rs          # Dedicated OS writer thread + BEGIN IMMEDIATE + busy retry
    │           ├── reader.rs          # Read-only pool + spawn_blocking helpers
    │           └── repo.rs            # Repository queries & atomic sequence allocation
    ├── t3-swarm-server/
    │   ├── Cargo.toml
    │   └── src/
    │       ├── lib.rs                 # run_server() entrypoint
    │       ├── state.rs               # AppState (Database, EventHub, SessionRegistry, AuthState)
    │       ├── security.rs            # Middleware Host/Origin/Sec-Fetch-Site/Bearer/UI CSRF
    │       ├── event_hub.rs           # Per-swarm tokio::sync::broadcast + catch-up
    │       ├── mcp/
    │       │   ├── mod.rs             # rmcp StreamableHttpService mounted at /mcp
    │       │   ├── tools.rs           # 17 canonical MCP tools + schemars Input/Output
    │       │   └── resources.rs       # ui://t3-swarm/dashboard, swarm://list, swarm://<id>/snapshot
    │       ├── http/
    │       │   ├── mod.rs             # axum Router with all canonical routes + /_internal/shutdown
    │       │   ├── api.rs             # /healthz, /api/v1/swarms/**, inline-html
    │       │   ├── ws.rs              # WS /api/v1/swarms/:id/ws?since_seq=<n>
    │       │   └── assets.rs          # rust-embed handler for / and /swarm/:swarm_id
    │       ├── watchdog.rs            # @monitor tokio watchdog & idle auto-exit loop
    │       └── wake_bridge.rs         # Optional T3 local wake bridge (reqwest)
    └── t3-swarm-cli/
        ├── Cargo.toml
        └── src/
            ├── main.rs                # clap entrypoint: mcp | serve | status | open | stop
            ├── daemon.rs              # daemon.lock (fd-lock), stale check, spawn detached, daemon.json
            ├── proxy.rs               # Thin stdio <-> Streamable HTTP /mcp proxy
            └── commands.rs            # Impl serve, status, open, stop
```

### 1.3 Recommended Versions & Features for Key Crates

| Crate | Version | Key Features | Used By | Technical Notes |
| --- | --- | --- | --- | --- |
| `rmcp` | `"3.17"` | `server`, `macros`, `schemars`, `transport-streamable-http-server` | `t3-swarm-server` | Official Rust MCP SDK; supports Streamable HTTP (`/mcp`), `#[tool]` macros, and JSON Schema |
| `schemars` | `"1"` | `derive` | `t3-swarm-core`, `t3-swarm-server` | Requires the `1.x` line for compatibility with `rmcp 3.x` |
| `axum` | `"0.8"` | `ws`, `macros` | `t3-swarm-server` | HTTP/REST router, WebSocket (`/ws`), Tokio-integrated extractors |
| `tokio` | `"1"` | `rt-multi-thread`, `macros`, `sync`, `time`, `signal`, `io-std`, `io-util`, `net`, `process` | All | Avoid enabling `full` to keep binary size and compile times smaller |
| `tokio-util` | `"0.7"` | `sync` | `t3-swarm-server`, `t3-swarm-cli` | `CancellationToken` for structured graceful shutdown across task trees |
| `rusqlite` | `"0.38"` | `bundled`, `modern_sqlite` | `t3-swarm-core` | Statically embeds `libsqlite3` (no external DLL/so needed on Windows/macOS/Linux); supports `RETURNING` |
| `serde` | `"1"` | `derive` | All | JSON `snake_case` serialization per `00-conventions.md` |
| `serde_json` | `"1"` | *(default)* | All | Reads/writes `payload_json`, `mentions_json`, JSON-RPC frames |
| `rust-embed` | `"8"` | `compression`, `mime-guess` | `t3-swarm-server` | Embeds `../../ui/dist` into the binary (gzip/br compressed in release) |
| `clap` | `"4.6"` | `derive`, `env` | `t3-swarm-cli` | CLI `mcp \| serve \| status \| open \| stop`, automatically reads `T3_SWARM_*` env vars |
| `tracing` | `"0.1"` | *(default)* | All | Structured diagnostics |
| `tracing-subscriber` | `"0.3"` | `env-filter`, `fmt`, `json` | `t3-swarm-cli` | Always logs to `stderr` (never write logs to `stdout` in `mcp` mode) |
| `uuid` | `"1"` | `v7`, `v4` | `t3-swarm-core` | `Uuid::now_v7()` provides time-sortable ID backing for `swm_*`, `mem_*`, `tsk_*` |
| `fd-lock` | `"4.0"` | *(default)* | `t3-swarm-cli` | RAII OS advisory lock (`LockFileEx` on Windows, `flock` on Unix); safer than legacy `fs2` *(fulfills the `fs2`/`fd-lock` role described in `00-conventions.md`)* |
| `reqwest` | `"0.13"` | `json`, `stream`, `http2`, `rustls` (`default-features = false`) | `t3-swarm-server`, `t3-swarm-cli` | No system OpenSSL dependency; used by `/mcp` proxy, `/healthz`, `stop`, and wake bridge |
| `thiserror` | `"2.0"` | *(default)* | `t3-swarm-core`, `t3-swarm-server` | Typed error enum mapping directly to HTTP/JSON-RPC error codes |
| `chrono` | `"0.4"` | `clock`, `serde`, `std` (`default-features = false`) | `t3-swarm-core`, `t3-swarm-server` | RFC 3339 UTC timestamps (`DateTime<Utc>`). *Note:* due to maintenance advisory `RUSTSEC-2026-0543` for `chrono`, the team may consider migrating to `jiff` or `time` in v2.0; spec `1.0.0` retains `chrono` per `00-conventions.md`. |
| `regex` | `"1"` | *(default)* | `t3-swarm-core` | Validates `member.name` and boundary check helpers |
| `getrandom` | `"0.3"` | *(default)* | `t3-swarm-core`, `t3-swarm-cli` | CSPRNG 32 bytes for bearer token, UI session ID, CSRF token |
| `hex` | `"0.4"` | *(default)* | `t3-swarm-core`, `t3-swarm-cli` | Encodes 32-byte token -> 64 hex characters |
| `sha2` | `"0.10"` | *(default)* | `t3-swarm-core`, `t3-swarm-cli` | Computes `home_hash` (first 16 hex chars of SHA-256 of canonical `T3_SWARM_HOME`) |
| `subtle` | `"2"` | *(default)* | `t3-swarm-server` | Constant-time token comparison (`ct_eq`) against timing attacks |
| `dirs` | `"6"` | *(default)* | `t3-swarm-core` | Resolves `%LOCALAPPDATA%` / `$XDG_DATA_HOME` / `~/.local/share` |
| `mime_guess` | `"2"` | *(default)* | `t3-swarm-server` | Sets accurate `Content-Type` for assets served from `rust-embed` |
| `tower-http` | `"0.6"` | `trace`, `limit` | `t3-swarm-server` | Body size limits (`RequestBodyLimitLayer`) & tracing |

### 1.4 Sample `Cargo.toml` Manifests (Copy-Pasteable)

#### `Cargo.toml` (workspace root)
```toml
[workspace]
resolver = "3"
members = [
    "crates/t3-swarm-core",
    "crates/t3-swarm-server",
    "crates/t3-swarm-cli",
]

[workspace.package]
version = "1.0.0"
edition = "2024"
rust-version = "1.99"
license = "MIT"
publish = false

[workspace.dependencies]
# Internal crates
t3-swarm-core = { path = "crates/t3-swarm-core" }
t3-swarm-server = { path = "crates/t3-swarm-server" }

# Async & HTTP/MCP
tokio = { version = "1", features = ["rt-multi-thread", "macros", "sync", "time", "signal", "io-std", "io-util", "net", "process"] }
tokio-util = { version = "0.7", features = ["sync"] }
axum = { version = "0.8", features = ["ws", "macros"] }
tower-http = { version = "0.6", features = ["trace", "limit"] }
rmcp = { version = "3.17", features = ["server", "macros", "schemars", "transport-streamable-http-server"] }
reqwest = { version = "0.13", default-features = false, features = ["json", "stream", "http2", "rustls"] }

# Storage & Serialization
rusqlite = { version = "0.38", features = ["bundled", "modern_sqlite"] }
serde = { version = "1", features = ["derive"] }
serde_json = "1"
schemars = { version = "1", features = ["derive"] }

# Security, OS, IDs & Utils
fd-lock = "4.0"
uuid = { version = "1", features = ["v7", "v4"] }
chrono = { version = "0.4", default-features = false, features = ["clock", "serde", "std"] }
regex = "1"
thiserror = "2.0"
getrandom = "0.3"
hex = "0.4"
sha2 = "0.10"
subtle = "2"
dirs = "6"

# UI embedding, CLI & Observability
rust-embed = { version = "8", features = ["compression", "mime-guess"] }
mime_guess = "2"
clap = { version = "4.6", features = ["derive", "env"] }
tracing = "0.1"
tracing-subscriber = { version = "0.3", features = ["env-filter", "fmt", "json"] }

[profile.release]
lto = "thin"
codegen-units = 1
strip = "symbols"
panic = "abort"
```

> **Note on `panic = "abort"`:** Applies to lightweight release builds; inside `t3-swarm-core`, all fallible operations return `Result<_, CoreError>` and never call `unwrap()` on runtime paths. If catching panics in `tokio` tasks is needed during debug/test runs, the `dev`/`test` profiles still default to `unwind`.

#### `crates/t3-swarm-core/Cargo.toml`
```toml
[package]
name = "t3-swarm-core"
version.workspace = true
edition.workspace = true
rust-version.workspace = true
license.workspace = true

[dependencies]
rusqlite.workspace = true
serde.workspace = true
serde_json.workspace = true
schemars.workspace = true
uuid.workspace = true
chrono.workspace = true
regex.workspace = true
thiserror.workspace = true
getrandom.workspace = true
hex.workspace = true
sha2.workspace = true
dirs.workspace = true
tokio = { workspace = true, features = ["sync", "rt", "time"] }
tracing.workspace = true
```

#### `crates/t3-swarm-server/Cargo.toml`
```toml
[package]
name = "t3-swarm-server"
version.workspace = true
edition.workspace = true
rust-version.workspace = true
license.workspace = true

[dependencies]
t3-swarm-core.workspace = true
rmcp.workspace = true
axum.workspace = true
tower-http.workspace = true
tokio.workspace = true
tokio-util.workspace = true
serde.workspace = true
serde_json.workspace = true
schemars.workspace = true
rust-embed.workspace = true
mime_guess.workspace = true
reqwest.workspace = true
chrono.workspace = true
thiserror.workspace = true
subtle.workspace = true
getrandom.workspace = true
hex.workspace = true
tracing.workspace = true
```

#### `crates/t3-swarm-cli/Cargo.toml`
```toml
[package]
name = "t3-swarm-cli"
version.workspace = true
edition.workspace = true
rust-version.workspace = true
license.workspace = true

[[bin]]
name = "t3-swarm"
path = "src/main.rs"

[dependencies]
t3-swarm-core.workspace = true
t3-swarm-server.workspace = true
clap.workspace = true
fd-lock.workspace = true
reqwest.workspace = true
serde.workspace = true
serde_json.workspace = true
tokio.workspace = true
tokio-util.workspace = true
chrono.workspace = true
tracing.workspace = true
tracing-subscriber.workspace = true
```

---

## 2. Auto-Daemon Lifecycle & Thin `stdio` Proxy (Windows / macOS / Linux)

### 2.1 Cold-Start Discovery & Proxy Forwarding Sequence Diagram

```mermaid
sequenceDiagram
    autonumber
    participant Host as MCP Host (T3 Code Agent)
    participant Proxy as t3-swarm mcp (stdio proxy)
    participant Lock as daemon.lock / daemon.json
    participant Daemon as t3-swarm serve --daemon
    participant DB as swarm.db (WAL)

    Host->>Proxy: Spawn `t3-swarm mcp` (stdio pipes)
    Proxy->>Lock: Fast path: read daemon.json
    alt daemon.json exists
        Proxy->>Daemon: GET /healthz (timeout 500ms)
        Daemon-->>Proxy: 200 {status:"ok", pid, version, home_hash}
    end
    alt No live daemon or /healthz failed
        Proxy->>Lock: Slow path: fd_lock.try_write(daemon.lock)
        alt Lock acquired (no live daemon)
            Proxy->>Lock: Delete stale daemon.json (if any), release lock
            Proxy->>Daemon: Spawn detached (stdin/stdout/stderr = null)
            Daemon->>Lock: try_write(daemon.lock) (held for process lifetime)
            Note over Daemon: If 2 proxies race to spawn,<br/>losing daemon hits WouldBlock -> exit(0)
            Daemon->>DB: Open swarm.db, apply WAL PRAGMAs, run migrations
            Daemon->>Daemon: Bind 127.0.0.1:4731 (AddrInUse -> fallback :0)
            Daemon->>Lock: Atomic write daemon.json.tmp.<pid> -> rename daemon.json
        end
        loop Poll backoff 50ms -> 500ms (deadline 5s)
            Proxy->>Lock: Read daemon.json
            Proxy->>Daemon: GET /healthz (verify home_hash + version)
        end
    end
    Host->>Proxy: stdin JSON-RPC `initialize`
    Proxy->>Daemon: POST /mcp (Authorization: Bearer <token>)
    Daemon-->>Proxy: 200 + Mcp-Session-Id + JSON/SSE
    Proxy-->>Host: stdout JSON-RPC response (single writer task)
    Proxy->>Daemon: GET /mcp (background SSE notification stream)
```

### 2.2 Runtime Paths (`T3_SWARM_HOME`) & Permissions

Resolution order for `RuntimePaths`:
1. Environment variable `T3_SWARM_HOME` (if non-empty; expand/canonicalize if it exists).
2. **Windows:** `%LOCALAPPDATA%\t3-swarm\` (`dirs::data_local_dir().map(|d| d.join("t3-swarm"))`).
3. **macOS / Linux:** `$XDG_DATA_HOME/t3-swarm/` or default `~/.local/share/t3-swarm/` (`dirs::data_dir()` / `dirs::home_dir()`).

Files inside `T3_SWARM_HOME`:
- `swarm.db`, `swarm.db-wal`, `swarm.db-shm`
- `daemon.lock`
- `daemon.json`
- *(optional diagnostics)* `daemon.log` when running detached (simple rotation or size cap to avoid unbounded disk growth).

**Filesystem permissions:**
- **macOS / Linux:** create the directory with mode `0700`; create `daemon.json.tmp.<pid>` and `daemon.lock` with `OpenOptionsExt::mode(0o600)`.
- **Windows:** `%LOCALAPPDATA%` defaults to a per-user SID ACL; never place files in shared `C:\ProgramData` or `%TEMP%`.

**Definition of `home_hash`:**
- Normalize the `T3_SWARM_HOME` path (on Windows, lowercase the canonicalized path before hashing; on Unix, keep it case-sensitive).
- `home_hash = hex::encode(&Sha256::digest(canonical_path.as_bytes())[..8])` (16 lowercase hex characters). Purpose: prevents a proxy using `T3_SWARM_HOME` A from mistakenly attaching to a daemon belonging to `T3_SWARM_HOME` B when both probe port `4731`.

### 2.3 Singleton Lock (`daemon.lock`), Stale PID & Detached Spawn

Uses `fd-lock::RwLock<std::fs::File>`:
- **Windows:** maps to `LockFileEx` (exclusive non-blocking).
- **macOS / Linux:** maps to `flock` (`LOCK_EX | LOCK_NB`).
- **Critical advantage:** the kernel immediately releases the lock if the process receives `SIGKILL`, segfaults, or is killed via `TerminateProcess`. This completely eliminates stale-PID misclassification under OS PID reuse.

**Discovery & race-free spawn algorithm:**
1. **Fast path:** read `daemon.json` -> parse `{ pid, port, token, started_at, version }`. Call `GET http://127.0.0.1:<port>/healthz` with a `500ms` timeout. Valid **only when**:
   - HTTP `200`, `body.status == "ok"`
   - `body.pid == daemon.json.pid`
   - `body.home_hash == expected_home_hash`
   - `semver_major_minor_compatible(body.version, env!("CARGO_PKG_VERSION"))`
2. **Slow / recovery path:** open (or create) `daemon.lock` and call `try_write()`:
   - Returns `WouldBlock` (a live daemon is initializing/running or a sibling proxy is spawning one) -> proceed to step 4 (poll).
   - Returns `Ok(guard)` (guaranteed **no** live daemon exists for this `T3_SWARM_HOME`) -> if a stale `daemon.json` remains after a crash/kill, delete it, then **drop `guard`** to release the lock before spawning the child.
3. **Spawn detached daemon:** invoke `std::env::current_exe()` with args `["serve", "--daemon", "--home", <path>]`.
   - **MANDATORY RULE (prevents hanging the MCP Host):** on **every OS**, set `stdin(Stdio::null())`, `stdout(Stdio::null())`, and `stderr(Stdio::null())`. If the daemon inherits stdout/stderr pipes from `t3-swarm mcp`, the host may wait indefinitely for EOF when the proxy exits.
   - **Windows:** `use std::os::windows::process::CommandExt;` and set:
     ```rust
     const CREATE_NO_WINDOW: u32 = 0x0800_0000;
     const DETACHED_PROCESS: u32 = 0x0000_0008;
     const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
     cmd.creation_flags(CREATE_NO_WINDOW | DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
     ```
   - **macOS / Linux:** `use std::os::unix::process::CommandExt;` and set `cmd.process_group(0);` (or call `libc::setsid()` in `pre_exec` to fully detach from the controlling terminal and avoid receiving `SIGHUP`/`SIGINT` from the host session).
   - Inside `t3-swarm serve --daemon`: the **very first** action is `try_write()` on `daemon.lock`, holding `_lock_guard` for the entire lifetime of the process (dropped last on exit). If two proxies spawn daemons concurrently, the losing daemon hits `WouldBlock` -> logs info and exits cleanly with `exit(0)`; every polling proxy converges on the winner's `daemon.json`.
4. **Poll readiness:** repeatedly read `daemon.json` + `GET /healthz` with backoff `50ms, 100ms, 200ms, 400ms, 500ms, ...` up to a total deadline of `5000ms`. Exceeding the deadline writes a clear error to `stderr` and exits with code `1`.

> **Note on version mismatch:** If `daemon.json` points to an older daemon with an incompatible version (e.g., after upgrading the binary), `t3-swarm mcp` prints a clear warning to `stderr` instructing the user to run `t3-swarm stop` and retry (it does not forcibly kill a daemon holding active swarms without user action).

### 2.4 Port Fallback (`4731 -> ephemeral 0`) & Atomic `daemon.json` Write

1. Resolve `preferred_port` from `T3_SWARM_PORT` (or `--port`), defaulting to `4731`.
2. Call `TcpListener::bind(("127.0.0.1", preferred_port))`:
   - On success: `bound_port = listener.local_addr()?.port()`.
   - On `io::ErrorKind::AddrInUse` (unless `--strict-port` is set): log `WARN` ("port 4731 busy, falling back to ephemeral port") and bind `("127.0.0.1", 0)` to obtain the actual ephemeral port from `local_addr()?.port()`.
3. Generate `token`: 32 random bytes from `getrandom::fill(&mut buf)` -> `hex::encode(buf)` (64 lowercase hex characters).
4. **Strict readiness ordering:** `daemon.json` may be written **only after** all three steps succeed:
   - Open `swarm.db`, apply WAL PRAGMAs, and run migrations.
   - Hydrate swarms/watchdog state.
   - Bind the TCP socket on `bound_port`.
5. **Atomic write schema (`daemon.json`):**
   ```json
   {
     "pid": 12345,
     "port": 4731,
     "token": "<32-byte-hex-random-token>",
     "started_at": "2026-12-28T15:20:00Z",
     "version": "1.0.0"
   }
   ```
   - Step 1: Create `daemon.json.tmp.<pid>` inside `T3_SWARM_HOME` (mode `0600` on Unix).
   - Step 2: `write_all()` + `file.sync_all()` + close the file handle (`drop(file)`).
   - Step 3: `std::fs::rename(&tmp_path, &daemon_json_path)`.
   - **Windows retry:** because another proxy may briefly hold a sharing lock while reading `daemon.json`, retry `rename` up to `5` times with a `20ms` delay + jitter on `PermissionDenied` / `ERROR_ACCESS_DENIED` / `ERROR_SHARING_VIOLATION`.

### 2.5 Loopback Security Model (Bearer Auth, UI Preview Panel, Anti-DNS Rebinding & Anti-CSRF)

The daemon binds only to `127.0.0.1` by default. However, a malicious webpage open in the user's browser could still attack `127.0.0.1:<port>` via **DNS Rebinding**, **CSRF**, or **Cross-Site WebSocket Hijacking (CSWSH)**. Therefore, the server enforces a 3-layer defense:

#### Layer 1 — `Host` Header Validation Middleware (Anti-DNS Rebinding)
- Runs **before** every route handler (including `/healthz`).
- Accepts only a `Host` header matching one of the following exactly (case-insensitive):
  - `127.0.0.1`, `127.0.0.1:<bound_port>`
  - `localhost`, `localhost:<bound_port>`
  - `[::1]`, `[::1]:<bound_port>`
- Missing `Host` or mismatched domain (e.g., `attacker.rebind.test:4731`) -> immediately returns **`421 Misdirected Request`**.

#### Layer 2 — `Origin`, `Sec-Fetch-Site` & Security Headers Middleware (Anti-CSRF / CSWSH)
- If `Sec-Fetch-Site` is `cross-site` -> return **`403 Forbidden`** for all API mutations and WebSocket upgrades.
- If the `Origin` header is present (sent on all browser POST/WS requests): accept only an exact match of `http://127.0.0.1:<bound_port>`, `http://localhost:<bound_port>`, or `http://[::1]:<bound_port>`. **Never** emit wildcard `Access-Control-Allow-Origin: *` and **reject** `Origin: null` for all mutations.
- Every HTML/JSON response always includes:
  - `X-Content-Type-Options: nosniff`
  - `Referrer-Policy: no-referrer`
  - `Cache-Control: no-store` (for `/api/**`, `/healthz`, `/mcp`, and dynamic HTML)
  - For the Dashboard HTML: `Content-Security-Policy: default-src 'self'; connect-src 'self' ws://127.0.0.1:* ws://localhost:*; img-src 'self' data: blob:; style-src 'self' 'unsafe-inline'; frame-ancestors 'self'`. *(Note: T3 Preview Panel or MCP App may configure additional policy rules per `04-ui-and-graph-spec.md`.)*

#### Layer 3 — Authentication Matrix by Route Group

| Route | Authentication Method | Security Details |
| --- | --- | --- |
| `POST / GET / DELETE /mcp` | **Requires** `Authorization: Bearer <daemon_token>` | Constant-time comparison (`subtle::ConstantTimeEq`). Never accepts cookies or query tokens. |
| `POST /_internal/shutdown` *(private CLI route)* | **Requires** `Authorization: Bearer <daemon_token>` | Strictly for cross-platform `t3-swarm stop`; **not** part of the canonical public API and **rejects** UI cookies. |
| `GET /healthz` | Loopback-only (Layer 1 only) | Returns `{ status, version, pid, started_at, home_hash }`. **Never exposes `token`.** |
| `GET /`, `GET /swarm/:swarm_id` | Loopback + Layers 1/2 (optional `T3_SWARM_UI_STRICT_AUTH=1`) | When returning top-level HTML, the daemon issues a short-lived UI session cookie `t3_swarm_ui_sid` (`HttpOnly; SameSite=Strict; Path=/`) paired with a random CSRF token embedded in `<meta name="t3-swarm-csrf" content="...">`. **The master daemon `token` never appears in HTML, JS, cookies, or URLs.** |
| `GET /api/v1/swarms`, `.../snapshot`, `.../events`, `.../inline-html` | Bearer token **or** UI cookie `t3_swarm_ui_sid` (loopback-friendly default for Preview Panel; mandatory when `T3_SWARM_UI_STRICT_AUTH=1`) | Every read request must still pass Layer 1 (`Host`) and Layer 2 (`Sec-Fetch-Site` / `Origin`). |
| `POST /api/v1/swarms/:id/control` | Bearer token **or** (`t3_swarm_ui_sid` cookie + matching `X-T3-Swarm-CSRF` header + same-origin `Origin` + `Content-Type: application/json`) | Lets T3 Preview Panel and browser UI send control commands (pause/resume/close/user post/kill/switch model) safely without copying the daemon token, while blocking CSRF from other tabs. |
| `WS /api/v1/swarms/:id/ws?since_seq=<n>` | Layer 1 + mandatory same-origin `Origin` (or Bearer token for non-browser clients) + `t3_swarm_ui_sid` cookie in strict mode | Prevents CSWSH from external websites opening WebSockets to `127.0.0.1`. |

> **Shared-workstation mode (`T3_SWARM_UI_STRICT_AUTH=1`):** When enabled, `t3-swarm open` requests a one-time ticket (30-second TTL, single-use) via an internal CLI/endpoint and appends `?ticket=<one_time>` to the URL. The server exchanges the ticket for the `t3_swarm_ui_sid` cookie and responds with a `303` redirect to the clean URL without `?ticket=`, preventing access by other user processes on the same host.

### 2.6 `t3-swarm mcp` Forwarding Flow (`stdio` <-> Streamable HTTP `/mcp`)

1. **Clean `stdout` invariant:** `stdout` is strictly reserved for newline-delimited JSON-RPC 2.0 frames (`{...}\n`). All proxy `tracing` logs must go to `stderr`.
2. **Reading `stdin`:** read line-by-line via `BufReader::read_line` (handling both `\n` and `\r\n` on Windows), ignoring blank lines.
3. **Forwarding requests to the daemon (`POST /mcp`):**
   - Headers:
     - `Authorization: Bearer <token>`
     - `Content-Type: application/json`
     - `Accept: application/json, text/event-stream`
     - `Mcp-Session-Id: <session_id>` (if already received after `initialize`)
     - `MCP-Protocol-Version: <version>` (if already negotiated)
   - Response handling:
     - `200 OK` + `Content-Type: application/json` -> write the JSON payload as a single line to `stdout`.
     - `200 OK` + `Content-Type: text/event-stream` -> parse SSE `data:` frames (joining multi-line `data:` per the SSE spec) and emit each JSON-RPC message to `stdout`.
     - `202 Accepted` -> notification accepted by the daemon; emit nothing to `stdout`.
     - `404 Not Found` (expired session after daemon restart) or connection reset -> see recovery rules in Section 5.3.
4. **Serialized `stdout`:** all HTTP responses and SSE notifications are pushed into a single `tokio::sync::mpsc::Sender<String>`; one writer task drains the channel and calls `stdout.write_all()` + `stdout.flush()`, completely preventing byte interleaving between concurrent requests.
5. **Server notification SSE stream (`GET /mcp`):** after receiving `Mcp-Session-Id`, the proxy opens a background `GET /mcp` with `Accept: text/event-stream`, `Authorization: Bearer <token>`, and `Mcp-Session-Id`, tracking `Last-Event-ID` for resumable reconnects (delivering `notifications/resources/updated`, etc.).
6. **Handshake cache for transparent re-initialization:** the proxy caches the JSON of the `initialize` request and `notifications/initialized` notification in memory. If the daemon is killed and auto-respawned, the proxy can re-establish a new `Mcp-Session-Id` without tearing down the MCP host (applying careful replay rules for `in_flight` requests per Section 5.3).
7. **Shutdown on `stdin` EOF:** cancel the background SSE task -> send best-effort `DELETE /mcp` (`1000ms` timeout) so the daemon frees the session immediately -> flush `stdout` -> `exit(0)`.

### 2.7 Graceful Shutdown & Idle Auto-Exit Policy

#### Graceful Shutdown (up to 5 seconds)
Triggered by:
- `SIGINT` / `SIGTERM` (macOS / Linux)
- `tokio::signal::ctrl_c()` / Windows console close event
- `POST /_internal/shutdown` (from `t3-swarm stop` — works uniformly on Windows, which lacks `SIGTERM`)
- Idle auto-exit timer

Teardown sequence:
1. Call `shutdown_token.cancel()` (stop accepting new connections and signal the `@monitor` watchdog loop to exit).
2. Drain active `in_flight` HTTP/MCP requests for up to `3000ms`.
3. Close all WebSocket clients (Close frame `1001 Going Away`) and wait up to `500ms`.
4. Send shutdown command to the single-writer thread -> execute `PRAGMA wal_checkpoint(TRUNCATE);` -> close SQLite writer connection & read pool.
5. Re-read `daemon.json`; **delete `daemon.json` only if `pid == std::process::id()`** (avoids deleting a newer daemon's file).
6. Drop the `fd-lock` guard on `daemon.lock` -> exit with code `0`.

#### Idle Auto-Exit Policy (enabled by default under `--daemon`)
- Configured via `T3_SWARM_IDLE_TIMEOUT_SECS` (default `1800` = 30 minutes; set `0` or pass `--no-idle-exit` to disable).
- The daemon auto-exits on idle timeout **only** when **all** of the following hold simultaneously:
  1. `active_mcp_sessions == 0`
  2. `active_ws_clients == 0`
  3. Count of swarms with `status = 'active'` in SQLite `== 0`
  4. `now - last_activity_at >= idle_timeout` (every HTTP/MCP/WS request or DB write updates `last_activity_at`).
- **Anti-zombie secondary policy (`T3_SWARM_ABANDONED_TIMEOUT_SECS`, default `21600` = 6 hours):** if for 6 consecutive hours `active_mcp_sessions == 0`, `active_ws_clients == 0`, and zero DB writes or HTTP requests occur (even if an abandoned swarm remains `active`), the daemon still performs a graceful shutdown **without modifying `SwarmStatus` in the DB**. The next `t3-swarm mcp` or `t3-swarm open` call restarts the daemon and resumes seamlessly.

---

## 3. SQLite WAL & Complete SQL DDL (`migrations/0001_init.sql`)

### 3.1 Connection Initialization PRAGMAs

> **Important note:** In SQLite, `journal_mode = WAL` and `wal_autocheckpoint` persist on the DB file (after first enable), whereas `synchronous`, `busy_timeout`, `foreign_keys`, `temp_store`, and `cache_size` are **per-connection** settings. Therefore `t3-swarm-core::db::pragmas::apply_common_pragmas()` **must** run on **every** newly opened connection (both the writer and each reader in the read pool).

| PRAGMA | Value | Rationale |
| --- | --- | --- |
| `journal_mode` | `WAL` | Allows concurrent reads without blocking writes and vice versa; crash-safe |
| `synchronous` | `NORMAL` | Balances performance and durability under WAL (commits survive process crash / OS kill; set `T3_SWARM_SQLITE_SYNC=FULL` if power-loss durability is required) |
| `busy_timeout` | `5000` | Automatically waits up to 5 seconds on transient locks from readers or external processes (backup/CLI) |
| `foreign_keys` | `ON` | Forces SQLite to enforce all foreign key and composite FK constraints |
| `temp_store` | `MEMORY` | Runs temporary sorting/indexing tables in RAM |
| `cache_size` | `-16000` | ~16 MiB page cache per connection |
| `wal_autocheckpoint` | `1000` | Auto-checkpoints when the WAL exceeds ~1000 pages (~4 MB) |

*Note for read-only connections:* do not execute `PRAGMA journal_mode = WAL` on connections opened with `SQLITE_OPEN_READ_ONLY` (avoids readonly errors if the DB is not yet in WAL mode; the writer always opens first and enables WAL).

### 3.2 Base DDL (`crates/t3-swarm-core/migrations/0001_init.sql`)

```sql
-- t3-swarm schema v1 (0001_init.sql)
-- Strictly conforms to docs/spec/00-conventions.md (v1.0.0)
-- Writer connection enables PRAGMA foreign_keys = ON before running this file.

-- 1. Metadata & migration tracking
CREATE TABLE IF NOT EXISTS kv_meta (
    key        TEXT PRIMARY KEY,
    value      TEXT NOT NULL,
    updated_at TEXT NOT NULL
) STRICT;

-- 2. Swarms & monotonic per-swarm sequence counters
CREATE TABLE IF NOT EXISTS swarms (
    swarm_id          TEXT PRIMARY KEY
                      CHECK (length(swarm_id) = 16 AND swarm_id GLOB 'swm_[a-z0-9][a-z0-9][a-z0-9][a-z0-9][a-z0-9][a-z0-9][a-z0-9][a-z0-9][a-z0-9][a-z0-9][a-z0-9][a-z0-9]'),
    title             TEXT NOT NULL CHECK (length(trim(title)) > 0),
    goal              TEXT NOT NULL DEFAULT '',
    status            TEXT NOT NULL DEFAULT 'active'
                      CHECK (status IN ('active', 'paused', 'completed', 'closed')),
    repo_root         TEXT,
    base_branch       TEXT,
    max_bounce_limit  INTEGER NOT NULL DEFAULT 3 CHECK (max_bounce_limit >= 1 AND max_bounce_limit <= 20),
    monitor_idle_secs INTEGER NOT NULL DEFAULT 180 CHECK (monitor_idle_secs >= 30),
    next_post_seq     INTEGER NOT NULL DEFAULT 0 CHECK (next_post_seq >= 0),
    next_event_seq    INTEGER NOT NULL DEFAULT 0 CHECK (next_event_seq >= 0),
    next_task_num     INTEGER NOT NULL DEFAULT 0 CHECK (next_task_num >= 0),
    metadata_json     TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(metadata_json)),
    created_at        TEXT NOT NULL,
    updated_at        TEXT NOT NULL,
    closed_at         TEXT,
    CHECK ((status = 'closed') = (closed_at IS NOT NULL))
) STRICT;

CREATE INDEX IF NOT EXISTS idx_swarms_status_updated
    ON swarms (status, updated_at DESC);

-- 3. Members (UNIQUE (swarm_id, name) and UNIQUE (swarm_id, member_id) for composite FK)
CREATE TABLE IF NOT EXISTS members (
    member_id         TEXT PRIMARY KEY
                      CHECK (length(member_id) = 16 AND member_id GLOB 'mem_[a-z0-9][a-z0-9][a-z0-9][a-z0-9][a-z0-9][a-z0-9][a-z0-9][a-z0-9][a-z0-9][a-z0-9][a-z0-9][a-z0-9]'),
    swarm_id          TEXT NOT NULL,
    name              TEXT NOT NULL
                      CHECK (
                          length(name) BETWEEN 1 AND 24
                          AND name NOT IN ('all', 'system')
                          AND name GLOB '[a-z0-9]*'
                          AND name NOT GLOB '*[^a-z0-9_-]*'
                      ),
    group_name        TEXT
                      CHECK (
                          group_name IS NULL
                          OR (
                              length(group_name) BETWEEN 1 AND 24
                              AND group_name NOT IN ('all', 'system', 'coordinator')
                              AND group_name GLOB '[a-z0-9]*'
                              AND group_name NOT GLOB '*[^a-z0-9_-]*'
                          )
                      ),
    role              TEXT NOT NULL
                      CHECK (role IN ('coordinator', 'worker', 'verifier', 'monitor')),
    state             TEXT NOT NULL DEFAULT 'active'
                      CHECK (state IN ('active', 'waiting', 'paused_quota', 'killed')),
    workspace_mode    TEXT NOT NULL DEFAULT 'shared'
                      CHECK (workspace_mode IN ('shared', 'worktree')),
    worktree_path     TEXT,
    worktree_branch   TEXT,
    provider          TEXT,
    model             TEXT,
    t3_thread_id      TEXT,
    brief             TEXT NOT NULL DEFAULT '',
    quota_reason      TEXT,
    metadata_json     TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(metadata_json)),
    last_active_at    TEXT NOT NULL,
    created_at        TEXT NOT NULL,
    updated_at        TEXT NOT NULL,
    killed_at         TEXT,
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

-- 4. Tasks (composite PK (swarm_id, task_id) so multiple swarms can share tsk_01,
--    while strictly preventing cross-swarm FK references)
--    SQLITE NOTE: DO NOT use ON DELETE SET NULL on a composite FK containing NOT NULL swarm_id!
--    Killed members are soft-deleted (state = 'killed'), never hard-DELETEd.
CREATE TABLE IF NOT EXISTS tasks (
    swarm_id             TEXT NOT NULL,
    task_id              TEXT NOT NULL
                         CHECK (
                             length(task_id) BETWEEN 5 AND 32
                             AND task_id GLOB 'tsk_[a-z0-9]*'
                             AND task_id NOT GLOB 'tsk_*[^a-z0-9_-]*'
                         ),
    title                TEXT NOT NULL CHECK (length(trim(title)) > 0),
    description          TEXT NOT NULL DEFAULT '',
    status               TEXT NOT NULL DEFAULT 'pending'
                         CHECK (status IN ('pending', 'in_progress', 'in_review', 'blocked', 'done', 'cancelled')),
    priority             INTEGER NOT NULL DEFAULT 2 CHECK (priority BETWEEN 0 AND 4),
    owner_member_id      TEXT,
    reviewer_member_id   TEXT,
    owned_paths_json     TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(owned_paths_json)),
    blocked_reason       TEXT,
    auto_blocked_by_dep  INTEGER NOT NULL DEFAULT 0 CHECK (auto_blocked_by_dep IN (0, 1)),
    result_summary       TEXT,
    metadata_json        TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(metadata_json)),
    created_at           TEXT NOT NULL,
    updated_at           TEXT NOT NULL,
    started_at           TEXT,
    completed_at         TEXT,
    PRIMARY KEY (swarm_id, task_id),
    CHECK ((status = 'done') = (completed_at IS NOT NULL)),
    FOREIGN KEY (swarm_id) REFERENCES swarms (swarm_id) ON DELETE CASCADE,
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

-- 5. Task Dependencies (DAG edges: task_id depends on depends_on_task_id)
CREATE TABLE IF NOT EXISTS task_dependencies (
    swarm_id            TEXT NOT NULL,
    task_id             TEXT NOT NULL,
    depends_on_task_id  TEXT NOT NULL,
    created_at          TEXT NOT NULL,
    PRIMARY KEY (swarm_id, task_id, depends_on_task_id),
    CHECK (task_id != depends_on_task_id),
    FOREIGN KEY (swarm_id, task_id)
        REFERENCES tasks (swarm_id, task_id) ON DELETE CASCADE,
    FOREIGN KEY (swarm_id, depends_on_task_id)
        REFERENCES tasks (swarm_id, task_id) ON DELETE CASCADE
) STRICT;

CREATE INDEX IF NOT EXISTS idx_task_deps_upstream
    ON task_dependencies (swarm_id, depends_on_task_id, task_id);

-- 6. Shared Board Posts (monotonically increasing post_seq per swarm)
CREATE TABLE IF NOT EXISTS board_posts (
    swarm_id                  TEXT NOT NULL,
    post_seq                  INTEGER NOT NULL CHECK (post_seq >= 1),
    author_member_id          TEXT, -- NULL is valid only when kind IN ('user', 'system')
    author_label              TEXT NOT NULL CHECK (length(trim(author_label)) > 0),
    kind                      TEXT NOT NULL
                              CHECK (kind IN ('brief', 'update', 'question', 'review', 'verdict', 'alert', 'user', 'system')),
    body                      TEXT NOT NULL CHECK (length(body) > 0),
    task_id                   TEXT,
    reply_to_seq              INTEGER,
    mentions_json             TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(mentions_json)),
    resolved_member_ids_json  TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(resolved_member_ids_json)),
    bounce_exceeded           INTEGER NOT NULL DEFAULT 0 CHECK (bounce_exceeded IN (0, 1)),
    idempotency_key           TEXT,
    metadata_json             TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(metadata_json)),
    created_at                TEXT NOT NULL,
    PRIMARY KEY (swarm_id, post_seq),
    CHECK (reply_to_seq IS NULL OR reply_to_seq < post_seq),
    CHECK (author_member_id IS NOT NULL OR kind IN ('user', 'system')),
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

-- 7. Authoritative Event Log (monotonically increasing event_seq per swarm — Graph Replay & WS resume)
CREATE TABLE IF NOT EXISTS events (
    swarm_id         TEXT NOT NULL,
    event_seq        INTEGER NOT NULL CHECK (event_seq >= 1),
    event_type       TEXT NOT NULL CHECK (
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
    actor_member_id  TEXT, -- NULL for actions by user/system/daemon watchdog
    entity_id        TEXT, -- swarm_id | member_id | task_id | post_seq (as string)
    payload_json     TEXT NOT NULL DEFAULT '{}' CHECK (json_valid(payload_json)),
    created_at       TEXT NOT NULL,
    PRIMARY KEY (swarm_id, event_seq),
    FOREIGN KEY (swarm_id) REFERENCES swarms (swarm_id) ON DELETE CASCADE,
    FOREIGN KEY (swarm_id, actor_member_id)
        REFERENCES members (swarm_id, member_id)
        ON DELETE RESTRICT
        DEFERRABLE INITIALLY DEFERRED
) STRICT;

CREATE INDEX IF NOT EXISTS idx_events_swarm_type_seq
    ON events (swarm_id, event_type, event_seq);

INSERT OR IGNORE INTO kv_meta (key, value, updated_at)
VALUES ('schema_version', '1', strftime('%Y-%m-%dT%H:%M:%fZ', 'now'));
```

> **SQLite composite FK pitfall explained:** Tables `tasks`, `board_posts`, and `events` use the composite foreign key `(swarm_id, member_id)` to guarantee DB-level integrity (a member of swarm A can never be referenced by a task in swarm B). Declaring `ON DELETE SET NULL` on a composite FK where `swarm_id` is `NOT NULL` causes SQLite to attempt setting **both columns** to `NULL` on parent deletion, failing with `NOT NULL constraint failed`. Therefore the schema uses `ON DELETE RESTRICT DEFERRABLE INITIALLY DEFERRED`, paired with **soft-delete** (`members.state = 'killed'`, `killed_at IS NOT NULL`) to preserve full audit and replay history.

### 3.3 Composite Indexes Mapped to Query Patterns

| Index | Primary Query Served |
| --- | --- |
| `idx_swarms_status_updated` | `GET /api/v1/swarms`, `swarm_list`, idle auto-exit check (`status = 'active'`) |
| `idx_members_swarm_state` | `swarm_status`, `@monitor` scan for `active`/`waiting` members, `@all` resolution |
| `idx_members_swarm_group` | Resolves `@group` without a full scan of `members` |
| `idx_members_t3_thread` | Reverse-maps `t3_thread_id` to `member_id` from wake bridge / callbacks |
| `idx_board_posts_swarm_kind_seq` | `swarm_board_read` filtered by `kind` (`brief`, `review`, `alert`, ...) reverse-paginated |
| `idx_board_posts_swarm_task_seq` | Reads per-task threads & computes the anti-ping-pong bounce counter |
| `idx_board_posts_swarm_reply` | Renders reply threads (`reply_to_seq`) on the Board tab |
| `idx_board_posts_idempotency` | Deduplicates `swarm_post` on proxy/client retry after a network blip |
| `idx_tasks_swarm_status_priority` | `swarm_task_list`, `swarm_task_ready` ordered by priority |
| `idx_tasks_swarm_assignee` | Finds all `in_progress`/`in_review` tasks during `member.killed` |
| `idx_task_deps_upstream` | Quickly finds downstream tasks affected when an upstream task transitions to `done` / `cancelled` |
| `idx_events_swarm_type_seq` | Filters events by type during Graph Replay & audits (`budget.exceeded`, `monitor.nudged`) |

### 3.4 Atomic Monotonic `post_seq` and `event_seq` Allocation

**Never** use `SELECT MAX(post_seq) + 1` (race-prone and can reuse sequence numbers after row deletion). Always increment counters directly on the `swarms` row inside a **`BEGIN IMMEDIATE`** transaction:

```rust
use rusqlite::{Connection, Transaction, TransactionBehavior, params};
use crate::domain::{EventType, SwarmId};
use crate::error::CoreError;
use crate::ids::{EventSeq, PostSeq};

/// Allocates a new monotonically increasing post_seq for the swarm (inside an active BEGIN IMMEDIATE tx).
pub fn alloc_post_seq(tx: &Transaction<'_>, swarm_id: &SwarmId, now_rfc3339: &str) -> Result<PostSeq, CoreError> {
    let seq: i64 = tx
        .query_row(
            "UPDATE swarms
                SET next_post_seq = next_post_seq + 1,
                    updated_at    = ?2
              WHERE swarm_id = ?1
          RETURNING next_post_seq",
            params![swarm_id.as_str(), now_rfc3339],
            |row| row.get(0),
        )
        .map_err(|e| match e {
            rusqlite::Error::QueryReturnedNoRows => CoreError::SwarmNotFound(swarm_id.clone()),
            other => CoreError::from(other),
        })?;
    Ok(PostSeq(seq))
}

/// Allocates a new event_seq and appends to the event log inside the same atomic transaction.
pub fn append_event(
    tx: &Transaction<'_>,
    swarm_id: &SwarmId,
    event_type: EventType,
    actor_member_id: Option<&str>,
    entity_id: Option<&str>,
    payload: &serde_json::Value,
    now_rfc3339: &str,
) -> Result<EventSeq, CoreError> {
    let event_seq: i64 = tx.query_row(
        "UPDATE swarms
            SET next_event_seq = next_event_seq + 1,
                updated_at     = ?2
          WHERE swarm_id = ?1
      RETURNING next_event_seq",
        params![swarm_id.as_str(), now_rfc3339],
        |row| row.get(0),
    )?;

    tx.execute(
        "INSERT INTO events (
            swarm_id, event_seq, event_type, actor_member_id, entity_id, payload_json, created_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            swarm_id.as_str(),
            event_seq,
            event_type.as_str(),
            actor_member_id,
            entity_id,
            serde_json::to_string(payload)?,
            now_rfc3339,
        ],
    )?;

    Ok(EventSeq(event_seq))
}

/// Helper for write operations (e.g., create post + emit board.posted + emit budget.exceeded if over budget).
pub fn run_write_tx<T, F>(conn: &mut Connection, f: F) -> Result<T, CoreError>
where
    F: FnOnce(&Transaction<'_>) -> Result<T, CoreError>,
{
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let out = f(&tx)?;
    tx.commit()?;
    Ok(out)
}
```

### 3.5 Migration Runner (`db/migrations.rs`)
1. Static list: `const MIGRATIONS: &[(u32, &str)] = &[(1, include_str!("../../migrations/0001_init.sql"))];`.
2. Create `kv_meta` if missing; read `schema_version` (default `0`).
3. For each migration with `version > current_version` in ascending order:
   - Open `BEGIN IMMEDIATE`.
   - `tx.execute_batch(sql)` (do not include `PRAGMA journal_mode` or `BEGIN/COMMIT` inside `.sql` files).
   - Update `kv_meta(key='schema_version', value=version, updated_at=now)`.
   - `tx.commit()`.
4. If `current_version > MAX_SUPPORTED_VERSION` (older binary opening a newer DB) -> refuse to start with `CoreError::SchemaVersionTooNew`.

---

## 4. Domain Structs & State Machine Invariants (`t3-swarm-core`)

### 4.1 ID Types & Generators (`t3-swarm-core::ids`)

Format rules matching `00-conventions.md`:
- `swarm_id`: `swm_<12-char-lowercase-alnum>` (UUIDv7-backed, time-sortable)
- `member_id`: `mem_<12-char-lowercase-alnum>` (UUIDv7-backed, time-sortable)
- `member.name`: `^[a-z0-9][a-z0-9_-]{0,23}$`, forbidding `all` and `system`; `coordinator` is valid only for role `coordinator`; pools `<base>-1`..`<base>-k` must also be <= 24 chars.
- `task_id`: `tsk_<short>` (auto-generated as `tsk_01`, `tsk_02`, ... from `swarms.next_task_num`, or caller-supplied `tsk_<8-char-lowercase-alnum>` matching `^tsk_[a-z0-9][a-z0-9_-]{0,27}$`).
- `post_seq`, `event_seq`: monotonically increasing `i64` per swarm (`1, 2, 3, ...`).

```rust
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use uuid::Uuid;
use crate::domain::MemberRole;
use crate::error::CoreError;

const BASE36: &[u8; 36] = b"0123456789abcdefghijklmnopqrstuvwxyz";
/// Epoch anchor: 2025-01-01T00:00:00Z (ms).
/// 8 base36 chars hold 36^8 = 2.82e12 ms (~89.4 years, through 2114).
const EPOCH_2025_MS: u64 = 1_735_689_600_000;

fn encode_base36_padded(mut value: u64, width: usize) -> String {
    let mut buf = vec![b'0'; width];
    for i in (0..width).rev() {
        buf[i] = BASE36[(value % 36) as usize];
        value /= 36;
    }
    String::from_utf8(buf).expect("base36 is valid ASCII")
}

/// Generates a 12-char lowercase [a-z0-9] suffix from Uuid::now_v7() (lexicographically time-sortable).
fn uuidv7_alnum12() -> String {
    let id = Uuid::now_v7();
    let bytes = id.as_bytes();
    // 48-bit timestamp (ms) in the first 6 bytes of UUIDv7
    let ts_ms = u64::from_be_bytes([0, 0, bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5]]);
    let delta_ms = ts_ms.saturating_sub(EPOCH_2025_MS);
    // 20 random/counter bits fit in 4 base36 chars (36^4 = 1,679,616 > 2^20 = 1,048,576)
    let tail_raw = u32::from_be_bytes([0, bytes[8] & 0x0F, bytes[9], bytes[10]]) as u64;
    let tail = tail_raw % (36u64.pow(4));
    format!("{}{}", encode_base36_padded(delta_ms, 8), encode_base36_padded(tail, 4))
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema)]
#[serde(transparent)]
pub struct SwarmId(String);

impl SwarmId {
    pub fn generate() -> Self {
        Self(format!("swm_{}", uuidv7_alnum12()))
    }
    pub fn parse(raw: impl Into<String>) -> Result<Self, CoreError> {
        let s = raw.into();
        let valid = s.len() == 16
            && s.starts_with("swm_")
            && s[4..].bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit());
        if !valid {
            return Err(CoreError::InvalidId { kind: "swarm_id", value: s });
        }
        Ok(Self(s))
    }
    pub fn as_str(&self) -> &str { &self.0 }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema)]
#[serde(transparent)]
pub struct MemberId(String);

impl MemberId {
    pub fn generate() -> Self {
        Self(format!("mem_{}", uuidv7_alnum12()))
    }
    pub fn parse(raw: impl Into<String>) -> Result<Self, CoreError> {
        let s = raw.into();
        let valid = s.len() == 16
            && s.starts_with("mem_")
            && s[4..].bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit());
        if !valid {
            return Err(CoreError::InvalidId { kind: "member_id", value: s });
        }
        Ok(Self(s))
    }
    pub fn as_str(&self) -> &str { &self.0 }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema)]
#[serde(transparent)]
pub struct TaskId(String);

impl TaskId {
    pub fn from_seq(num: i64) -> Self {
        if num < 100 {
            Self(format!("tsk_{num:02}"))
        } else {
            Self(format!("tsk_{num}"))
        }
    }
    pub fn parse(raw: impl Into<String>) -> Result<Self, CoreError> {
        let s = raw.into();
        let body = s.strip_prefix("tsk_").unwrap_or("");
        let valid = (5..=32).contains(&s.len())
            && s.starts_with("tsk_")
            && body.bytes().next().is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
            && body.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-');
        if !valid {
            return Err(CoreError::InvalidId { kind: "task_id", value: s });
        }
        Ok(Self(s))
    }
    pub fn as_str(&self) -> &str { &self.0 }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema)]
#[serde(transparent)]
pub struct PostSeq(pub i64);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema)]
#[serde(transparent)]
pub struct EventSeq(pub i64);

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(transparent)]
pub struct MemberName(String);

pub const RESERVED_NAMES: &[&str] = &["all", "system"];

impl MemberName {
    pub fn parse_for_role(raw: &str, role: MemberRole) -> Result<Self, CoreError> {
        if raw.is_empty() || raw.len() > 24 {
            return Err(CoreError::InvalidMemberName {
                name: raw.to_owned(),
                reason: "must be 1..=24 characters",
            });
        }
        let bytes = raw.as_bytes();
        let starts_ok = bytes[0].is_ascii_lowercase() || bytes[0].is_ascii_digit();
        let rest_ok = bytes.iter().all(|&b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-'
        });
        if !starts_ok || !rest_ok {
            return Err(CoreError::InvalidMemberName {
                name: raw.to_owned(),
                reason: "must match ^[a-z0-9][a-z0-9_-]{0,23}$",
            });
        }
        if RESERVED_NAMES.contains(&raw) {
            return Err(CoreError::ReservedMemberName(raw.to_owned()));
        }
        if raw == "coordinator" && role != MemberRole::Coordinator {
            return Err(CoreError::InvalidMemberName {
                name: raw.to_owned(),
                reason: "'coordinator' is reserved for role 'coordinator'",
            });
        }
        Ok(Self(raw.to_owned()))
    }

    /// Generates pool names `<base>-1` .. `<base>-<count>` ensuring each is <= 24 chars.
    pub fn pool_names(base: &str, count: usize) -> Result<Vec<Self>, CoreError> {
        let mut out = Vec::with_capacity(count);
        for idx in 1..=count {
            let candidate = format!("{base}-{idx}");
            out.push(Self::parse_for_role(&candidate, MemberRole::Worker)?);
        }
        Ok(out)
    }

    pub fn as_str(&self) -> &str { &self.0 }
}
```

### 4.2 Canonical Enums (including all 17 `EventType` values), Domain Structs & `CoreError`

```rust
use std::collections::BTreeMap;
use chrono::{DateTime, Utc};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use crate::ids::{EventSeq, MemberId, MemberName, PostSeq, SwarmId, TaskId};

// ---- Canonical Enums (JSON snake_case) ----

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SwarmStatus {
    Active,
    Paused,
    Completed,
    Closed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MemberRole {
    Coordinator,
    Worker,
    Verifier,
    Monitor,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MemberState {
    Active,
    Waiting,
    PausedQuota,
    Killed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WorkspaceMode {
    Shared,
    Worktree,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PostKind {
    Brief,
    Update,
    Question,
    Review,
    Verdict,
    Alert,
    User,
    System,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    Pending,
    InProgress,
    InReview,
    Blocked,
    Done,
    Cancelled,
}

/// Exactly 17 canonical EventType values per docs/spec/00-conventions.md.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub enum EventType {
    #[serde(rename = "swarm.created")]
    SwarmCreated,
    #[serde(rename = "swarm.updated")]
    SwarmUpdated,
    #[serde(rename = "swarm.paused")]
    SwarmPaused,
    #[serde(rename = "swarm.resumed")]
    SwarmResumed,
    #[serde(rename = "swarm.closed")]
    SwarmClosed,
    #[serde(rename = "member.added")]
    MemberAdded,
    #[serde(rename = "member.updated")]
    MemberUpdated,
    #[serde(rename = "member.state_changed")]
    MemberStateChanged,
    #[serde(rename = "member.model_switched")]
    MemberModelSwitched,
    #[serde(rename = "member.killed")]
    MemberKilled,
    #[serde(rename = "board.posted")]
    BoardPosted,
    #[serde(rename = "task.created")]
    TaskCreated,
    #[serde(rename = "task.updated")]
    TaskUpdated,
    #[serde(rename = "task.dep_added")]
    TaskDepAdded,
    #[serde(rename = "task.dep_removed")]
    TaskDepRemoved,
    #[serde(rename = "monitor.nudged")]
    MonitorNudged,
    #[serde(rename = "budget.exceeded")]
    BudgetExceeded,
}

impl EventType {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SwarmCreated => "swarm.created",
            Self::SwarmUpdated => "swarm.updated",
            Self::SwarmPaused => "swarm.paused",
            Self::SwarmResumed => "swarm.resumed",
            Self::SwarmClosed => "swarm.closed",
            Self::MemberAdded => "member.added",
            Self::MemberUpdated => "member.updated",
            Self::MemberStateChanged => "member.state_changed",
            Self::MemberModelSwitched => "member.model_switched",
            Self::MemberKilled => "member.killed",
            Self::BoardPosted => "board.posted",
            Self::TaskCreated => "task.created",
            Self::TaskUpdated => "task.updated",
            Self::TaskDepAdded => "task.dep_added",
            Self::TaskDepRemoved => "task.dep_removed",
            Self::MonitorNudged => "monitor.nudged",
            Self::BudgetExceeded => "budget.exceeded",
        }
    }
}

// ---- Canonical Domain Structs ----

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Swarm {
    pub swarm_id: SwarmId,
    pub title: String,
    pub goal: String,
    pub status: SwarmStatus,
    pub repo_root: Option<String>,
    pub base_branch: Option<String>,
    pub max_bounce_limit: u32,
    pub monitor_idle_secs: u64,
    pub next_post_seq: i64,
    pub next_event_seq: i64,
    pub next_task_num: i64,
    pub metadata: serde_json::Value,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub closed_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Member {
    pub member_id: MemberId,
    pub swarm_id: SwarmId,
    pub name: MemberName,
    pub group_name: Option<String>,
    pub role: MemberRole,
    pub state: MemberState,
    pub workspace_mode: WorkspaceMode,
    pub worktree_path: Option<String>,
    pub worktree_branch: Option<String>,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub t3_thread_id: Option<String>,
    pub brief: String,
    pub quota_reason: Option<String>,
    pub metadata: serde_json::Value,
    pub last_active_at: DateTime<Utc>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub killed_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct BoardPost {
    pub swarm_id: SwarmId,
    pub post_seq: PostSeq,
    pub author_member_id: Option<MemberId>,
    pub author_label: String,
    pub kind: PostKind,
    pub body: String,
    pub task_id: Option<TaskId>,
    pub reply_to_seq: Option<PostSeq>,
    pub mentions: Vec<String>,
    pub resolved_member_ids: Vec<MemberId>,
    pub bounce_exceeded: bool,
    pub idempotency_key: Option<String>,
    pub metadata: serde_json::Value,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Task {
    pub swarm_id: SwarmId,
    pub task_id: TaskId,
    pub title: String,
    pub description: String,
    pub status: TaskStatus,
    pub priority: u8,
    pub owner_member_id: Option<MemberId>,
    pub reviewer_member_id: Option<MemberId>,
    pub owned_paths: Vec<String>,
    pub blocked_reason: Option<String>,
    pub auto_blocked_by_dep: bool,
    pub result_summary: Option<String>,
    pub metadata: serde_json::Value,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub started_at: Option<DateTime<Utc>>,
    pub completed_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct TaskDependency {
    pub swarm_id: SwarmId,
    pub task_id: TaskId,
    pub depends_on_task_id: TaskId,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SwarmEvent {
    pub swarm_id: SwarmId,
    pub event_seq: EventSeq,
    pub event_type: EventType,
    pub actor_member_id: Option<MemberId>,
    pub entity_id: Option<String>,
    pub payload: serde_json::Value,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SwarmSnapshot {
    pub swarm: Swarm,
    pub members: Vec<Member>,
    pub posts: Vec<BoardPost>,
    pub tasks: Vec<Task>,
    pub dependencies: Vec<TaskDependency>,
    pub latest_event_seq: EventSeq,
    pub ready_task_ids: Vec<TaskId>,
    pub task_depths: BTreeMap<TaskId, usize>,
}

// ---- Core Errors ----

#[derive(Debug, Error)]
pub enum CoreError {
    #[error("invalid {kind}: {value}")]
    InvalidId { kind: &'static str, value: String },

    #[error("invalid member name '{name}': {reason}")]
    InvalidMemberName { name: String, reason: &'static str },

    #[error("reserved member name: '{0}'")]
    ReservedMemberName(String),

    #[error("swarm not found: {0:?}")]
    SwarmNotFound(SwarmId),

    #[error("member not found: {0}")]
    MemberNotFound(String),

    #[error("task not found: {0:?}")]
    TaskNotFound(TaskId),

    #[error("invalid swarm transition: {from:?} -> {to:?}")]
    InvalidSwarmTransition { from: SwarmStatus, to: SwarmStatus },

    #[error("invalid member transition: {from:?} -> {to:?}")]
    InvalidMemberTransition { from: MemberState, to: MemberState },

    #[error("invalid task transition: {from:?} -> {to:?} ({reason})")]
    InvalidTaskTransition { from: TaskStatus, to: TaskStatus, reason: &'static str },

    #[error("swarm is {0:?}; worker mutation rejected")]
    SwarmNotActive(SwarmStatus),

    #[error("cannot kill coordinator while swarm is active")]
    CannotKillActiveCoordinator,

    #[error("task {task_id:?} already claimed by {owner:?}")]
    TaskAlreadyClaimed { task_id: TaskId, owner: MemberId },

    #[error("upstream dependencies not done for {task_id:?}: {unmet:?}")]
    UnmetDependencies { task_id: TaskId, unmet: Vec<TaskId> },

    #[error("dependency cycle detected: {path:?}")]
    CycleDetected { path: Vec<TaskId> },

    #[error("group_name '{0}' collides with existing member name")]
    GroupNameCollision(String),

    #[error("schema version {found} is newer than supported {supported}")]
    SchemaVersionTooNew { found: u32, supported: u32 },

    #[error("sqlite error: {0}")]
    Db(#[from] rusqlite::Error),

    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
}
```

### 4.3 State Machines & Invariants (`t3-swarm-core::state_machine`)

#### 1. `SwarmStatus`
```mermaid
stateDiagram-v2
    [*] --> active
    active --> paused : pause (user/coordinator)
    paused --> active : resume
    active --> completed : all tasks done/cancelled or verdict
    completed --> active : reopen
    active --> closed : close
    paused --> closed : close
    completed --> closed : close
    closed --> [*]
```

| From \ To | `active` | `paused` | `completed` | `closed` |
| --- | :---: | :---: | :---: | :---: |
| `active` | ✅ (no-op) | ✅ (`swarm.paused`) | ✅ (`swarm.updated`) | ✅ (`swarm.closed`) |
| `paused` | ✅ (`swarm.resumed`) | ✅ | ❌ | ✅ (`swarm.closed`) |
| `completed` | ✅ (`swarm.resumed` / reopen) | ❌ | ✅ | ✅ (`swarm.closed`) |
| `closed` | ❌ *(terminal)* | ❌ *(terminal)* | ❌ *(terminal)* | ✅ |

**Invariants:**
- `closed` is a terminal state; any further mutation on a `closed` swarm returns `CoreError::SwarmNotActive(Closed)`.
- While `paused`: `worker`/`verifier` members are blocked from `swarm_task_update` (claim/start) and regular `swarm_post`; only `coordinator`, `user` controls, and `resume`/`close`/`kill` are allowed.

#### 2. `MemberState`
```mermaid
stateDiagram-v2
    [*] --> active
    active --> waiting : idle/waiting on board
    waiting --> active : resumed/nudged
    active --> paused_quota : quota exhausted
    waiting --> paused_quota : quota exhausted
    paused_quota --> active : model switched / resumed
    paused_quota --> waiting : model switched (parked)
    active --> killed : swarm_kill_member
    waiting --> killed : swarm_kill_member
    paused_quota --> killed : swarm_kill_member
    killed --> [*]
```

| From \ To | `active` | `waiting` | `paused_quota` | `killed` |
| --- | :---: | :---: | :---: | :---: |
| `active` | ✅ | ✅ | ✅ | ✅ (`member.killed`) |
| `waiting` | ✅ | ✅ | ✅ | ✅ (`member.killed`) |
| `paused_quota` | ✅ | ✅ | ✅ | ✅ (`member.killed`) |
| `killed` | ❌ *(terminal)* | ❌ *(terminal)* | ❌ *(terminal)* | ✅ |

**Invariants:**
- `killed` is terminal; `killed_at = now` must be set.
- `swarm_kill_member` cannot kill the sole `coordinator` while `swarm.status == active` (`CannotKillActiveCoordinator`).
- **Side-effect on killing a member (same transaction):** any task owned by that member (`owner_member_id == member_id`) in `in_progress` or `in_review` automatically:
  - transitions `in_progress` -> `pending` (clears `owner_member_id = NULL`, preserves full history in `events`),
  - for `in_review`: clears `owner_member_id = NULL` or retains the reviewer for the coordinator to decide,
  - emits `task.updated` with `reason: "owner_killed"`.
- On model switch (`member.model_switched`) for a `paused_quota` member, `quota_reason` is cleared and the member may automatically transition to `active` (or `waiting` per caller request).

#### 3. `TaskStatus`
```mermaid
stateDiagram-v2
    [*] --> pending
    pending --> in_progress : claim/start (all deps done)
    pending --> blocked : manual or dep cancelled
    blocked --> pending : unblock / dep fixed
    in_progress --> in_review : submit for @verifier
    in_progress --> done : direct complete (no verifier)
    in_progress --> blocked : blocker hit
    in_progress --> pending : release / owner killed
    in_review --> done : verdict pass
    in_review --> in_progress : verdict changes_requested
    in_review --> blocked : external blocker
    done --> in_progress : reopen regression
    pending --> cancelled : cancel
    blocked --> cancelled : cancel
    in_progress --> cancelled : cancel
    in_review --> cancelled : cancel
    cancelled --> pending : restore
```

| From \ To | `pending` | `in_progress` | `in_review` | `blocked` | `done` | `cancelled` |
| --- | :---: | :---: | :---: | :---: | :---: | :---: |
| `pending` | ✅ | ✅ *(deps done)* | ❌ | ✅ | ❌ | ✅ |
| `in_progress` | ✅ *(release)* | ✅ | ✅ | ✅ | ✅ | ✅ |
| `in_review` | ❌ | ✅ *(rework)* | ✅ | ✅ | ✅ | ✅ |
| `blocked` | ✅ | ❌ | ❌ | ✅ | ❌ | ✅ |
| `done` | ❌ | ✅ *(reopen)* | ❌ | ❌ | ✅ | ❌ |
| `cancelled` | ✅ *(restore)* | ❌ | ❌ | ❌ | ❌ | ✅ |

**Invariants:**
- Every transition into `in_progress` **requires** all upstream deps (`task_dependencies.depends_on_task_id`) to have `status == done`; otherwise return `CoreError::UnmetDependencies`.
- On transitioning to `done`: set `completed_at = now`. On reopening `done -> in_progress`: clear `completed_at = NULL`.
- When an upstream task transitions to `cancelled`: every downstream task still in `pending` automatically transitions to `blocked` with `auto_blocked_by_dep = true` and `blocked_reason = "upstream <task_id> cancelled"`. When removing the dependency or restoring upstream to `pending`/`done`, auto-unblock only tasks with `auto_blocked_by_dep == true` (never overwrite manual user blocks).

```rust
pub fn can_transition_swarm(from: SwarmStatus, to: SwarmStatus) -> bool {
    use SwarmStatus::*;
    from == to
        || matches!(
            (from, to),
            (Active, Paused | Completed | Closed)
                | (Paused, Active | Closed)
                | (Completed, Active | Closed)
        )
}

pub fn can_transition_member(from: MemberState, to: MemberState) -> bool {
    use MemberState::*;
    from != Killed || to == Killed
}

pub fn can_transition_task(from: TaskStatus, to: TaskStatus) -> bool {
    use TaskStatus::*;
    from == to
        || matches!(
            (from, to),
            (Pending, InProgress | Blocked | Cancelled)
                | (Blocked, Pending | Cancelled)
                | (InProgress, Pending | InReview | Blocked | Done | Cancelled)
                | (InReview, InProgress | Blocked | Done | Cancelled)
                | (Done, InProgress)
                | (Cancelled, Pending)
        )
}
```

### 4.4 `@mention` Parser & Resolver (`t3-swarm-core::mention`)

Single-pass state-machine scanning rules (minimal CommonMark compatibility):
1. **Skip fenced code blocks:** a line starting (after at most 3 spaces) with >= 3 `` ` `` or >= 3 `~` enters fence mode; exit only on a closing line with the same fence char and length >= opening length.
2. **Skip inline code spans:** upon encountering a run of `k` backticks (`k >= 1`), skip all content until a matching run of exactly `k` backticks closes it (if no closing run exists in the remainder, treat the backticks as literal text).
3. **Left & right boundaries for `@token`:**
   - The character immediately before `@` must be start-of-string or **not** in `[a-zA-Z0-9._+-]` (so `user@example.com`, `foo_@bar`, and `path/@types` are not mistaken for mentions).
   - The token after `@` must start with `[a-z0-9]` and match `[a-z0-9][a-z0-9_-]{0,23}` (excluding uppercase `@Override`, `@TODO`).
   - The character immediately after the token must be end-of-string or not in `[a-zA-Z0-9_-]` (punctuation `, . : ; ! ? ) ]` is permitted).
   - Tokens longer than 24 characters or ending in a character violating the regex are skipped.

```rust
use std::collections::BTreeSet;
use crate::domain::{Member, MemberState};
use crate::ids::MemberId;

#[derive(Debug, Clone, Default)]
pub struct ParsedMentions {
    /// Unique raw tokens (preserving first-seen order, without leading '@').
    pub raw_tokens: Vec<String>,
    /// Resolved target MemberIds (deduplicated, excluding author and killed members).
    pub resolved_member_ids: Vec<MemberId>,
    /// Tokens matching no member/group or reserved '@system' (warning only, does not fail post).
    pub unresolved: Vec<String>,
    pub mentions_all: bool,
}

pub fn extract_mentions(body: &str) -> Vec<String> {
    let bytes = body.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    let mut at_line_start = true;
    let mut fence: Option<(u8, usize)> = None;
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();

    while i < len {
        // 1. Fenced code block (``` or ~~~) at start of line
        if at_line_start {
            let mut ws = 0;
            while i + ws < len && bytes[i + ws] == b' ' && ws < 3 {
                ws += 1;
            }
            let p = i + ws;
            if p < len && (bytes[p] == b'`' || bytes[p] == b'~') {
                let ch = bytes[p];
                let mut run = 0;
                while p + run < len && bytes[p + run] == ch {
                    run += 1;
                }
                if run >= 3 {
                    match fence {
                        None => fence = Some((ch, run)),
                        Some((fch, frun)) if fch == ch && run >= frun => fence = None,
                        _ => {}
                    }
                    // Skip to end of current line
                    i = p + run;
                    while i < len && bytes[i] != b'\n' {
                        i += 1;
                    }
                    if i < len {
                        i += 1;
                    }
                    at_line_start = true;
                    continue;
                }
            }
        }

        if fence.is_some() {
            at_line_start = bytes[i] == b'\n';
            i += 1;
            continue;
        }

        // 2. Inline code span (`...`, ``...``, ...)
        if bytes[i] == b'`' {
            let mut run = 0;
            while i + run < len && bytes[i + run] == b'`' {
                run += 1;
            }
            if let Some(end) = find_closing_ticks(bytes, i + run, run) {
                i = end;
                at_line_start = false;
                continue;
            } else {
                i += run;
                at_line_start = false;
                continue;
            }
        }

        // 3. Scan @mention outside code spans/blocks
        if bytes[i] == b'@' {
            let left_ok = i == 0
                || !matches!(
                    bytes[i - 1],
                    b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'.' | b'_' | b'+' | b'-'
                );
            let start = i + 1;
            if left_ok && start < len && (bytes[start].is_ascii_lowercase() || bytes[start].is_ascii_digit()) {
                let mut end = start;
                while end < len
                    && (bytes[end].is_ascii_lowercase()
                        || bytes[end].is_ascii_digit()
                        || bytes[end] == b'_'
                        || bytes[end] == b'-')
                {
                    end += 1;
                }
                let tok_len = end - start;
                let right_ok = end == len
                    || !(bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_' || bytes[end] == b'-');
                if right_ok && (1..=24).contains(&tok_len) {
                    let token = &body[start..end];
                    if seen.insert(token.to_owned()) {
                        out.push(token.to_owned());
                    }
                    i = end;
                    at_line_start = false;
                    continue;
                }
            }
        }

        at_line_start = bytes[i] == b'\n';
        i += 1;
    }

    out
}

fn find_closing_ticks(bytes: &[u8], from: usize, run: usize) -> Option<usize> {
    let mut j = from;
    while j < bytes.len() {
        if bytes[j] == b'`' {
            let mut k = 0;
            while j + k < bytes.len() && bytes[j + k] == b'`' {
                k += 1;
            }
            if k == run {
                return Some(j + k);
            }
            j += k;
        } else {
            j += 1;
        }
    }
    None
}

/// Resolves raw mention tokens to MemberIds against the current member list.
/// When adding new members, the server rejects `group_name` colliding with `member.name` (GroupNameCollision).
pub fn resolve_mentions(
    body: &str,
    author_member_id: Option<&MemberId>,
    members: &[Member],
) -> ParsedMentions {
    let raw_tokens = extract_mentions(body);
    let mut resolved = BTreeSet::new();
    let mut unresolved = Vec::new();
    let mut mentions_all = false;

    for token in &raw_tokens {
        if token == "all" {
            mentions_all = true;
            for m in members {
                if m.state != MemberState::Killed && Some(&m.member_id) != author_member_id {
                    resolved.insert(m.member_id.clone());
                }
            }
            continue;
        }
        if token == "system" {
            unresolved.push(token.clone());
            continue;
        }
        // Priority 1: exact member.name match (prevents group_name shadowing)
        if let Some(m) = members.iter().find(|m| m.name.as_str() == token) {
            if m.state != MemberState::Killed && Some(&m.member_id) != author_member_id {
                resolved.insert(m.member_id.clone());
            }
            continue;
        }
        // Priority 2: member.group_name match
        let group_matches: Vec<&Member> = members
            .iter()
            .filter(|m| m.group_name.as_deref() == Some(token.as_str()) && m.state != MemberState::Killed)
            .collect();
        if !group_matches.is_empty() {
            for m in group_matches {
                if Some(&m.member_id) != author_member_id {
                    resolved.insert(m.member_id.clone());
                }
            }
        } else {
            unresolved.push(token.clone());
        }
    }

    ParsedMentions {
        raw_tokens,
        resolved_member_ids: resolved.into_iter().collect(),
        unresolved,
        mentions_all,
    }
}
```

**Mandatory edge-case test matrix:**

| Input | `raw_tokens` Result | Notes |
| --- | --- | --- |
| `"Ping @worker-1, @verifier!"` | `["worker-1", "verifier"]` | Trailing punctuation is valid |
| `` "Use `@worker-1` in code" `` | `[]` | Single-backtick inline code |
| `` "Check `` `@worker-1` `` done" `` | `[]` | Multi-backtick inline code |
| `` "```\n@all @worker-1\n```" `` | `[]` | Fenced code block |
| `"~~~\n@worker-1\n~~~"` | `[]` | Tilde fenced block |
| `"Email dev@company.com or @Override"` | `[]` | Email & uppercase rejected |
| `"Notify @system and @ghost"` | `["system", "ghost"]` | Added to `unresolved`, post still succeeds |
| `"@all"` (by `worker-1`) | `["all"]` | Resolves all non-killed members except `worker-1` |
| `"@backend"` (group of `api-1`, `api-2`) | `["backend"]` | Resolves both non-killed members in the group |

### 4.5 DAG Cycle Detector & Task `ready` Engine (`t3-swarm-core::dag`)

**Edge direction convention:**
- A row `task_dependencies(task_id = B, depends_on_task_id = A)` means **B depends on A** (**A must complete before B starts**).
- Self-loops (`A == B`) are blocked by both DB `CHECK` and domain code.
- To detect cycles when inserting edge `(task_id, depends_on_task_id)`: run **Iterative DFS** from `depends_on_task_id` following `x -> dep(x)` to check whether `task_id` is reachable. If so, return `CoreError::CycleDetected { path }`.

```rust
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use crate::domain::{Task, TaskDependency, TaskStatus};
use crate::error::CoreError;
use crate::ids::TaskId;

/// Builds map: task_id -> list of depends_on_task_id (upstream prerequisites).
pub fn build_upstream_map(deps: &[TaskDependency]) -> BTreeMap<TaskId, Vec<TaskId>> {
    let mut map: BTreeMap<TaskId, Vec<TaskId>> = BTreeMap::new();
    for d in deps {
        map.entry(d.task_id.clone()).or_default().push(d.depends_on_task_id.clone());
    }
    map
}

/// Validates before inserting edge `task_id -> depends_on_task_id`.
/// Iterative DFS prevents stack overflow on large DAGs.
pub fn validate_new_edge(
    existing_deps: &[TaskDependency],
    task_id: &TaskId,
    depends_on: &TaskId,
) -> Result<(), CoreError> {
    if task_id == depends_on {
        return Err(CoreError::CycleDetected {
            path: vec![task_id.clone(), depends_on.clone()],
        });
    }
    let upstream = build_upstream_map(existing_deps);
    let mut stack: Vec<(TaskId, Vec<TaskId>)> = vec![(depends_on.clone(), vec![task_id.clone(), depends_on.clone()])];
    let mut visited = BTreeSet::new();

    while let Some((cur, path)) = stack.pop() {
        if !visited.insert(cur.clone()) {
            continue;
        }
        if let Some(nexts) = upstream.get(&cur) {
            for nxt in nexts {
                let mut next_path = path.clone();
                next_path.push(nxt.clone());
                if nxt == task_id {
                    return Err(CoreError::CycleDetected { path: next_path });
                }
                if !visited.contains(nxt) {
                    stack.push((nxt.clone(), next_path));
                }
            }
        }
    }
    Ok(())
}

/// Kahn's topological sort from upstream -> downstream, also computing DAG depth (layer) for the Graph UI.
pub fn topo_sort_and_depths(
    task_ids: &[TaskId],
    deps: &[TaskDependency],
) -> Result<(Vec<TaskId>, BTreeMap<TaskId, usize>), CoreError> {
    let mut in_degree: BTreeMap<TaskId, usize> = task_ids.iter().map(|id| (id.clone(), 0)).collect();
    let mut downstream: BTreeMap<TaskId, Vec<TaskId>> = BTreeMap::new();
    let mut depths: BTreeMap<TaskId, usize> = task_ids.iter().map(|id| (id.clone(), 0)).collect();

    for d in deps {
        *in_degree.entry(d.task_id.clone()).or_default() += 1;
        downstream.entry(d.depends_on_task_id.clone()).or_default().push(d.task_id.clone());
    }

    let mut queue: VecDeque<TaskId> = in_degree
        .iter()
        .filter(|(_, deg)| **deg == 0)
        .map(|(id, _)| id.clone())
        .collect();
    let mut order = Vec::with_capacity(task_ids.len());

    while let Some(u) = queue.pop_front() {
        let u_depth = *depths.get(&u).unwrap_or(&0);
        order.push(u.clone());
        if let Some(children) = downstream.get(&u) {
            for v in children {
                let entry = depths.entry(v.clone()).or_default();
                *entry = (*entry).max(u_depth + 1);
                if let Some(deg) = in_degree.get_mut(v) {
                    *deg -= 1;
                    if *deg == 0 {
                        queue.push_back(v.clone());
                    }
                }
            }
        }
    }

    if order.len() != in_degree.len() {
        let remaining: Vec<TaskId> = in_degree
            .into_iter()
            .filter(|(_, deg)| *deg > 0)
            .map(|(id, _)| id)
            .collect();
        return Err(CoreError::CycleDetected { path: remaining });
    }

    Ok((order, depths))
}

/// A task is `ready` if and only if:
///   1. status == Pending
///   2. All upstream deps (if any) have status == Done
pub fn compute_ready_tasks(tasks: &[Task], deps: &[TaskDependency]) -> Vec<TaskId> {
    let status_map: BTreeMap<&TaskId, TaskStatus> =
        tasks.iter().map(|t| (&t.task_id, t.status)).collect();
    let upstream = build_upstream_map(deps);

    tasks
        .iter()
        .filter(|t| t.status == TaskStatus::Pending)
        .filter(|t| {
            upstream.get(&t.task_id).is_none_or(|reqs| {
                reqs.iter()
                    .all(|req_id| status_map.get(req_id) == Some(&TaskStatus::Done))
            })
        })
        .map(|t| t.task_id.clone())
        .collect()
}
```

### 4.6 Anti-Ping-Pong Bounce Counter (`t3-swarm-core::bounce`)

- **Canonical key:** `BounceKey { a: min(member_1, member_2), b: max(member_1, member_2), task_id: Option<TaskId> }`.
- **Default limit:** `swarms.max_bounce_limit = 3` (allows up to **3 back-and-forth round-trips** between `(A, B)` on the same `task_id` — equivalent to **5 direction reversals**: `A->B, B->A, A->B, B->A, A->B, B->A`; the 7th message triggers the 6th reversal and emits `budget.exceeded`).
- **Counting rules:**
  - Counts only posts with `kind IN ('brief', 'update', 'question', 'review')` where `author` is in `{A, B}` and `resolved_member_ids` includes the other peer (ignoring unrelated internal posts).
  - Consecutive posts by the **same author** do not increment the reversal counter (avoids penalizing a worker sending two follow-up chunks in a row).
  - **Counter reset** occurs immediately after: (1) a `kind = 'user'` post, (2) a `coordinator` `kind = 'verdict'` post on the same `task_id`, or (3) the task reaching `done`/`cancelled` (reopening starts a fresh counter).
- **Persistence advantage:** computed directly inside `BEGIN IMMEDIATE` from `board_posts` using `idx_board_posts_swarm_task_seq` — **no extra bounce state table needed**, and always **100% accurate after crash/restart**.

**Illustrative trace table (`max_bounce_limit = 3`, reversal threshold = `2 * max_bounce_limit = 6`):**

| # | Author -> Target | `kind` | Reversals (`reversals`) | Round-trip | Outcome |
| --- | --- | --- | :---: | :---: | --- |
| 1 | `worker-1` -> `verifier` | `review` | `0` | Start round 1 | OK |
| 2 | `verifier` -> `worker-1` | `review` | `1` | Close round 1 (1/2 -> 1) | OK |
| 3 | `worker-1` -> `verifier` | `update` | `2` | Start round 2 | OK |
| 4 | `verifier` -> `worker-1` | `review` | `3` | Close round 2 | OK |
| 5 | `worker-1` -> `verifier` | `update` | `4` | Start round 3 | OK |
| 6 | `verifier` -> `worker-1` | `review` | `5` | Close round 3 (full 3 rounds) | OK |
| 7 | `worker-1` -> `verifier` | `question` | **`6` (`>= 6`)** | Exceeds 3-round limit! | Store post with `bounce_exceeded=true`, emit **`budget.exceeded`**, suppress peer auto-wake & escalate to `@coordinator` |

```rust
use crate::domain::{BoardPost, PostKind};
use crate::ids::{MemberId, TaskId};

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct BounceKey {
    pub a: MemberId,
    pub b: MemberId,
    pub task_id: Option<TaskId>,
}

impl BounceKey {
    pub fn canonical(m1: &MemberId, m2: &MemberId, task_id: Option<TaskId>) -> Self {
        if m1 <= m2 {
            Self { a: m1.clone(), b: m2.clone(), task_id }
        } else {
            Self { a: m2.clone(), b: m1.clone(), task_id }
        }
    }
}

#[derive(Debug, Clone)]
pub struct BounceCheck {
    pub key: BounceKey,
    pub reversals: u32,
    pub limit: u32,
    pub exceeded: bool,
}

fn is_counted_kind(kind: PostKind) -> bool {
    matches!(kind, PostKind::Brief | PostKind::Update | PostKind::Question | PostKind::Review)
}

/// Counts direction reversals between `author` and `peer` for `task_id`
/// (expects `history` sorted ascending by `post_seq` since the most recent reset).
pub fn evaluate_bounce(
    history: &[BoardPost],
    author: &MemberId,
    peer: &MemberId,
    task_id: Option<&TaskId>,
    coordinator_member_id: Option<&MemberId>,
    max_bounce_limit: u32,
) -> BounceCheck {
    let key = BounceKey::canonical(author, peer, task_id.cloned());
    let mut last_sender: Option<&MemberId> = None;
    let mut reversals: u32 = 0;

    for p in history {
        if p.task_id.as_ref() != task_id {
            continue;
        }
        // Reset on user post or coordinator verdict
        let is_reset = p.kind == PostKind::User
            || (p.kind == PostKind::Verdict
                && coordinator_member_id.is_some()
                && p.author_member_id.as_ref() == coordinator_member_id);
        if is_reset {
            last_sender = None;
            reversals = 0;
            continue;
        }
        if !is_counted_kind(p.kind) {
            continue;
        }
        let Some(ref p_author) = p.author_member_id else { continue };
        let other = if p_author == author {
            peer
        } else if p_author == peer {
            author
        } else {
            continue;
        };
        if !p.resolved_member_ids.contains(other) {
            continue;
        }
        if let Some(prev) = last_sender {
            if prev != p_author {
                reversals = reversals.saturating_add(1);
            }
        }
        last_sender = Some(p_author);
    }

    // Include the reversal caused by the new message about to be inserted
    if let Some(prev) = last_sender {
        if prev != author {
            reversals = reversals.saturating_add(1);
        }
    }

    BounceCheck {
        key,
        reversals,
        limit: max_bounce_limit,
        exceeded: reversals >= max_bounce_limit.saturating_mul(2),
    }
}
```

> **Behavior when `exceeded == true`:** the post is **still stored** in `board_posts` with `bounce_exceeded = true` (preserving analysis context), while emitting `EventType::BudgetExceeded` in the **same transaction** with payload `{ a, b, task_id, reversals, max_bounce_limit, post_seq }`. The server layer (`wake_bridge` / `event_hub`) **suppresses** automatic waking of the peer and escalates to `coordinator` or the user.

---

## 5. Concurrency Handling & Crash Recovery

### 5.1 Single-Writer OS Thread + Read-Only Pool Architecture

```mermaid
flowchart TB
    T1["axum / rmcp Handlers\n(multiple concurrent workers)"]
    T2["@monitor Watchdog"]
    WRQ["Bounded mpsc Queue\n(cap = 256, with oneshot reply)"]
    WTH["Dedicated OS Writer Thread\n(1 RW conn, BEGIN IMMEDIATE)"]
    RPL["Read-Only Pool\n(4-8 RO conns via spawn_blocking)"]
    DB[("swarm.db (WAL)")]
    HUB["EventHub\n(per-swarm tokio::sync::broadcast)"]

    T1 & T2 -->|"write cmd"| WRQ --> WTH
    WTH -->|"tx.commit() == Ok"| DB
    WTH -->|"post-commit: emit SwarmEvent"| HUB
    T1 -->|"read query"| RPL --> DB
```

- **Avoid blocking the Tokio runtime:** all `rusqlite` writes run on a dedicated OS thread (`std::thread::spawn`), and all reads run via `tokio::task::spawn_blocking` across a pool of 4-8 connections opened with `SQLITE_OPEN_READ_ONLY`.
- **Eliminate internal write contention:** because there is **exactly one writer thread**, dozens of workers calling `swarm_post` / `swarm_task_update` concurrently serialize neatly through the bounded `mpsc` queue and **almost never** hit internal `SQLITE_BUSY`.
- **Strict post-commit broadcast:** `EventHub::publish(event)` runs only **after** `tx.commit()` returns `Ok(())`. If `tx` rolls back, zero phantom events reach WebSockets or the UI.
- **Handling slow WebSocket clients:** `broadcast::channel(1024)` per swarm; if a slow client hits `RecvError::Lagged`, the server automatically backfills missing events from SQLite (`SELECT ... FROM events WHERE swarm_id = ? AND event_seq > ? ORDER BY event_seq`) before resuming the live stream.

### 5.2 `SQLITE_BUSY` Retry & Concurrent Task-Claim Race Prevention

Even with a single writer thread, external processes (e.g., `sqlite3` backup tool or debug CLI) can cause brief `SQLITE_BUSY` / `SQLITE_LOCKED` errors. All writer transactions are wrapped in a retry helper:

```rust
use std::time::Duration;
use rusqlite::{Error as SqlError, ErrorCode};
use crate::error::CoreError;

pub fn is_busy_error(err: &CoreError) -> bool {
    matches!(
        err,
        CoreError::Db(SqlError::SqliteFailure(ffi, _))
            if matches!(ffi.code, ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked)
    )
}

pub fn with_busy_retry<T, F>(mut op: F) -> Result<T, CoreError>
where
    F: FnMut() -> Result<T, CoreError>,
{
    const BACKOFF_MS: [u64; 5] = [25, 50, 100, 200, 400];
    for (attempt, delay_ms) in BACKOFF_MS.iter().enumerate() {
        match op() {
            Ok(val) => return Ok(val),
            Err(err) if is_busy_error(&err) && attempt + 1 < BACKOFF_MS.len() => {
                // Small +/-20% jitter derived from subsec nanos
                let jitter = (std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .subsec_nanos() as u64)
                    % (delay_ms / 5 + 1);
                std::thread::sleep(Duration::from_millis(delay_ms + jitter));
            }
            Err(err) => return Err(err),
        }
    }
    op()
}
```

**Scenario: two workers claim the same task concurrently (`swarm_task_update`):**
1. `worker-1` and `worker-2` simultaneously send `status: "in_progress"` for `tsk_01` (currently `pending`, `owner_member_id: NULL`).
2. The writer thread executes both sequentially in `BEGIN IMMEDIATE`:
   - `worker-1`'s transaction runs first -> observes `status == Pending`, `owner == None`, and all deps `done` -> sets `owner = worker-1, status = in_progress`, emits `task.updated`, `COMMIT`.
   - `worker-2`'s transaction runs immediately after -> observes `owner == worker-1, status == in_progress` -> rejects immediately with `CoreError::TaskAlreadyClaimed { task_id: tsk_01, owner: worker-1 }` (returning a clear HTTP/MCP error so `worker-2` can call `swarm_task_ready` to pick another task).

### 5.3 Recovery After Daemon Crash / Kill & Handling `in_flight` Requests

#### Recovery Sequence After `SIGKILL` / `TerminateProcess`
1. The kernel immediately releases the OS lock on `daemon.lock`.
2. The next request through `t3-swarm mcp` sees `/healthz` fail -> acquires `daemon.lock` confirming no live daemon -> deletes stale `daemon.json` -> spawns a new daemon.
3. The new daemon starts up:
   - Opens `swarm.db` RW -> SQLite automatically performs **WAL recovery** (replays committed frames in `swarm.db-wal`, discards uncommitted partial frames).
   - Runs a quick check `PRAGMA quick_check(1);` (refuses to start safely with detailed logging if severe corruption is detected).
   - Sanity-checks sequence counters for each swarm: `next_post_seq >= COALESCE(MAX(post_seq), 0)` and `next_event_seq >= COALESCE(MAX(event_seq), 0)`; if behind (possible only after manual restore), bumps counters to `MAX` to preserve monotonicity.
   - Hydrates `active`/`paused` swarms, initializes `EventHub` broadcast channels, and restarts the `@monitor` watchdog based on `members.last_active_at` with a **15-second startup grace period** (preventing spurious `monitor.nudged` bursts immediately after restart).
   - Atomically writes the new `daemon.json`.

> **Durability note:** `synchronous = NORMAL` under WAL mode is fully safe against application crashes, `SIGKILL`, and `TerminateProcess`. If your environment requires durability against sudden hardware power loss, set `T3_SWARM_SQLITE_SYNC=FULL`.

#### Handling Matrix for `in_flight` Requests When the Daemon Dies Mid-Flight

| In-Flight Request Type | Possible DB State | Proxy / Client Recovery Strategy |
| --- | --- | --- |
| Read-only MCP tool (`swarm_get`, `swarm_list`, `swarm_status`, `swarm_board_read`, `swarm_task_list`, `swarm_task_ready`) & HTTP `GET` | No state mutated | Proxy detects new daemon, silently replays `initialize` + `notifications/initialized`, **retries once** transparently |
| `swarm_post` with `idempotency_key` (or `X-Idempotency-Key` header provided by proxy/caller) | May or may not have committed | Safe retry: if committed, unique partial index `idx_board_posts_idempotency` returns the original `BoardPost` (no duplicate post, no extra `post_seq`) |
| `swarm_task_dep` (`add` / `remove`) | Naturally idempotent | Safe retry: `add` on an existing edge or `remove` on an absent edge returns current state cleanly |
| Mutation without an idempotency key (`swarm_init`, `swarm_task_create`, `swarm_add_member`, `swarm_task_update`, `swarm_control`, etc.) | **Uncertain** whether committed | Proxy **MUST NOT** blindly retry; returns JSON-RPC `-32001` (`DAEMON_RECONNECTED_UNCERTAIN_COMMIT`) so the agent inspects state via `swarm_get`/`swarm_status`/`swarm_task_list` before deciding to resend |
| WebSocket `/api/v1/swarms/:id/ws` | Stream disconnected mid-flight | UI client reconnects with backoff passing `?since_seq=<last_applied_event_seq>`; server replays all events `> since_seq` from SQLite then attaches to the live broadcast |
| Stale `Mcp-Session-Id` (`404 Not Found`) | Ephemeral in-RAM session vanished on restart | Proxy replays the cached `initialize` + `notifications/initialized` pair to obtain a new `Mcp-Session-Id`, then follows the 4 rows above |

---

## 6. Contract Alignment Verification Checklist (`00-conventions.md`)

- **3 crates:** `t3-swarm-core`, `t3-swarm-server`, `t3-swarm-cli` (Rust Edition `2024`, `rust-version = "1.99"`).
- **Binary & Runtime Home:** `t3-swarm` (`t3-swarm.exe`), `T3_SWARM_HOME`, `swarm.db` (+ `-wal`, `-shm`), `daemon.lock`, `daemon.json` (`pid`, `port`, `token`, `started_at`, `version`).
- **Network & Routes:** bind `127.0.0.1`, port `4731` (`T3_SWARM_PORT`) fallback `0`; includes `POST/GET/DELETE /mcp`, `GET /`, `GET /swarm/:swarm_id`, `GET /healthz`, `GET /api/v1/swarms`, `GET /api/v1/swarms/:id/snapshot`, `GET /api/v1/swarms/:id/events?since_seq=<n>`, `POST /api/v1/swarms/:id/control`, `GET /api/v1/swarms/:id/inline-html`, `WS /api/v1/swarms/:id/ws?since_seq=<n>` (+ clearly separated private CLI route `POST /_internal/shutdown`).
- **7 SQLite DDL tables (`0001_init.sql`):** `kv_meta`, `swarms`, `members`, `tasks`, `task_dependencies`, `board_posts`, `events`.
- **6 canonical enums:** `SwarmStatus`, `MemberRole`, `MemberState`, `WorkspaceMode`, `PostKind`, `TaskStatus`.
- **17 `EventType` strings (character-for-character match in both SQL `CHECK` and Rust `enum EventType`):** `swarm.created`, `swarm.updated`, `swarm.paused`, `swarm.resumed`, `swarm.closed`, `member.added`, `member.updated`, `member.state_changed`, `member.model_switched`, `member.killed`, `board.posted`, `task.created`, `task.updated`, `task.dep_added`, `task.dep_removed`, `monitor.nudged`, `budget.exceeded`.
- **URIs:** `ui://t3-swarm/dashboard` (`text/html;profile=mcp-app`), `swarm://list`, `swarm://<swarm_id>/snapshot`.
