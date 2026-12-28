# `t3-swarm` — Kiến trúc Hệ thống, Auto-Daemon, SQLite Schema & Core Domain (`01-architecture-and-schema.md`)

> Tài liệu này tuân thủ 100% hợp đồng chung tại [00-conventions.md](./00-conventions.md) (`spec v1.0.0`, binary `t3-swarm` / `t3-swarm.exe`, Rust Edition `2024`, toolchain `1.99+`). Mọi tên crate, đường dẫn, ID, enum, route HTTP/WS, URI, 17 MCP tools và 17 `EventType` đều khớp tuyệt đối với `00-conventions.md` để có thể bắt tay triển khai ngay.

---

## 1. Tổng quan Kiến trúc & Cấu trúc Cargo Workspace

### 1.1 Sơ đồ kiến trúc tổng thể

```mermaid
flowchart LR
    subgraph Hosts["Agent Processes (T3 Code / MCP Hosts)"]
        C["Coordinator"]
        W1["Worker 1"]
        W2["Worker 2"]
        V["@verifier"]
        M["@monitor"]
    end

    subgraph Proxies["Thin stdio Proxies (N tiến trình)"]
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

**Nguyên tắc kiến trúc cốt lõi:**
1. **Single-binary deployment:** Toàn bộ backend, thin `stdio` proxy, MCP server và static UI bundle (`ui/dist/`) được đóng gói vào duy nhất 1 executable (`t3-swarm` / `t3-swarm.exe`).
2. **Single-writer daemon:** Mọi tiến trình MCP client chỉ chạy thin proxy `t3-swarm mcp` cực nhẹ; mọi trạng thái, transaction SQLite WAL, `@monitor` watchdog và fan-out WebSocket tập trung trong đúng 1 daemon sở hữu `daemon.lock`.
3. **Database là nguồn sự thật duy nhất (Single Source of Truth):** Mọi trạng thái runtime (`swarms`, `members`, `board_posts`, `tasks`, `task_dependencies`, `events`, `kv_meta`) đều lưu bền vững trong `swarm.db`. Crash/kill daemon không làm mất event đã commit; khởi động lại tự hydrate từ SQLite.
4. **Post-commit event publishing:** Mọi sự kiện `EventType` chỉ được đẩy vào `tokio::sync::broadcast` **sau khi** transaction SQLite `COMMIT` thành công, đảm bảo thứ tự `event_seq` đơn điệu tăng và nhất quán giữa live stream và replay.

### 1.2 Cây thư mục & module của 3 crates

```text
t3-swarm/
├── Cargo.toml                         # Workspace root (resolver = "3", edition = "2024")
├── Cargo.lock
└── crates/
    ├── t3-swarm-core/
    │   ├── Cargo.toml
    │   ├── migrations/
    │   │   └── 0001_init.sql          # DDL gốc (nhúng bằng include_str!)
    │   └── src/
    │       ├── lib.rs                 # Public re-exports
    │       ├── error.rs               # CoreError (thiserror)
    │       ├── ids.rs                 # SwarmId, MemberId, MemberName, TaskId, PostSeq, EventSeq
    │       ├── domain.rs              # Canonical enums (cả 17 EventType) & domain structs
    │       ├── state_machine.rs       # Invariants chuyển trạng thái Swarm/Member/Task
    │       ├── mention.rs             # @mention parser & resolver (bỏ qua code blocks)
    │       ├── dag.rs                 # DFS cycle detector, Kahn topo sort, ready/auto-block
    │       ├── bounce.rs              # Anti-ping-pong bounce counter per (a, b, task_id)
    │       ├── config.rs              # RuntimePaths (T3_SWARM_HOME), DaemonConfig
    │       └── db/
    │           ├── mod.rs             # Database handle (writer actor + read pool)
    │           ├── pragmas.rs         # PRAGMA WAL init cho mọi connection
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
    │       │   ├── mod.rs             # rmcp StreamableHttpService mount tại /mcp
    │       │   ├── tools.rs           # 17 canonical MCP tools + schemars Input/Output
    │       │   └── resources.rs       # ui://t3-swarm/dashboard, swarm://list, swarm://<id>/snapshot
    │       ├── http/
    │       │   ├── mod.rs             # axum Router đầy đủ canonical routes + /_internal/shutdown
    │       │   ├── api.rs             # /healthz, /api/v1/swarms/**, inline-html
    │       │   ├── ws.rs              # WS /api/v1/swarms/:id/ws?since_seq=<n>
    │       │   └── assets.rs          # rust-embed handler cho / và /swarm/:swarm_id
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

### 1.3 Bảng phiên bản & features đề xuất cho các crate chính

| Crate | Version | Features chính | Crate sử dụng | Ghi chú kỹ thuật |
| --- | --- | --- | --- | --- |
| `rmcp` | `"3.17"` | `server`, `macros`, `schemars`, `transport-streamable-http-server` | `t3-swarm-server` | Official Rust MCP SDK; hỗ trợ Streamable HTTP (`/mcp`), macros `#[tool]` và JSON Schema |
| `schemars` | `"1"` | `derive` | `t3-swarm-core`, `t3-swarm-server` | Bắt buộc nhánh `1.x` để tương thích với `rmcp 3.x` |
| `axum` | `"0.8"` | `ws`, `macros` | `t3-swarm-server` | Router HTTP/REST, WebSocket (`/ws`), extractor tích hợp Tokio |
| `tokio` | `"1"` | `rt-multi-thread`, `macros`, `sync`, `time`, `signal`, `io-std`, `io-util`, `net`, `process` | All | Không bật `full` để giảm kích thước binary & thời gian biên dịch |
| `tokio-util` | `"0.7"` | `sync` | `t3-swarm-server`, `t3-swarm-cli` | `CancellationToken` cho graceful shutdown theo cây task |
| `rusqlite` | `"0.38"` | `bundled`, `modern_sqlite` | `t3-swarm-core` | Nhúng tĩnh `libsqlite3` (không cần DLL/so ngoài trên Windows/macOS/Linux); hỗ trợ `RETURNING` |
| `serde` | `"1"` | `derive` | All | Serialization JSON `snake_case` theo `00-conventions.md` |
| `serde_json` | `"1"` | *(default)* | All | Lưu/đọc `payload_json`, `mentions_json`, JSON-RPC frames |
| `rust-embed` | `"8"` | `compression`, `mime-guess` | `t3-swarm-server` | Nhúng `../../ui/dist` vào binary (nén gzip/br khi release) |
| `clap` | `"4.6"` | `derive`, `env` | `t3-swarm-cli` | CLI `mcp \| serve \| status \| open \| stop`, tự đọc `T3_SWARM_*` env |
| `tracing` | `"0.1"` | *(default)* | All | Structured diagnostics |
| `tracing-subscriber` | `"0.3"` | `env-filter`, `fmt`, `json` | `t3-swarm-cli` | Luôn ghi log ra `stderr` (cấm tuyệt đối ghi ra `stdout` ở lệnh `mcp`) |
| `uuid` | `"1"` | `v7`, `v4` | `t3-swarm-core` | `Uuid::now_v7()` tạo nền ID time-sortable cho `swm_*`, `mem_*`, `tsk_*` |
| `fd-lock` | `"4.0"` | *(default)* | `t3-swarm-cli` | RAII OS advisory lock (`LockFileEx` trên Windows, `flock` trên Unix); an toàn hơn `fs2` cũ *(tương đương vai trò `fs2`/`fd-lock` nêu trong `00-conventions.md`)* |
| `reqwest` | `"0.13"` | `json`, `stream`, `http2`, `rustls` (`default-features = false`) | `t3-swarm-server`, `t3-swarm-cli` | Không phụ thuộc OpenSSL hệ thống; dùng cho proxy `/mcp`, `/healthz`, `stop` và wake bridge |
| `thiserror` | `"2.0"` | *(default)* | `t3-swarm-core`, `t3-swarm-server` | Typed error enum ánh xạ trực tiếp sang HTTP/JSON-RPC error codes |
| `chrono` | `"0.4"` | `clock`, `serde`, `std` (`default-features = false`) | `t3-swarm-core`, `t3-swarm-server` | RFC 3339 UTC timestamps (`DateTime<Utc>`). *Lưu ý:* do cảnh báo bảo trì `RUSTSEC-2026-0543` đối với `chrono`, team có thể cân nhắc chuyển sang `jiff` hoặc `time` ở v2.0; spec `1.0.0` giữ `chrono` theo đúng `00-conventions.md`. |
| `regex` | `"1"` | *(default)* | `t3-swarm-core` | Validate `member.name` và helper boundary checks |
| `getrandom` | `"0.3"` | *(default)* | `t3-swarm-core`, `t3-swarm-cli` | CSPRNG 32 bytes cho bearer token, UI session ID, CSRF token |
| `hex` | `"0.4"` | *(default)* | `t3-swarm-core`, `t3-swarm-cli` | Encode 32-byte token -> 64 ký tự hex |
| `sha2` | `"0.10"` | *(default)* | `t3-swarm-core`, `t3-swarm-cli` | Tính `home_hash` (16 hex đầu SHA-256 của canonical `T3_SWARM_HOME`) |
| `subtle` | `"2"` | *(default)* | `t3-swarm-server` | Constant-time token comparison (`ct_eq`) chống timing attack |
| `dirs` | `"6"` | *(default)* | `t3-swarm-core` | Resolve `%LOCALAPPDATA%` / `$XDG_DATA_HOME` / `~/.local/share` |
| `mime_guess` | `"2"` | *(default)* | `t3-swarm-server` | Thiết lập `Content-Type` chính xác cho asset từ `rust-embed` |
| `tower-http` | `"0.6"` | `trace`, `limit` | `t3-swarm-server` | Giới hạn kích thước body (`RequestBodyLimitLayer`) & tracing |

### 1.4 Manifest `Cargo.toml` mẫu (Copy-pasteable)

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

> **Lưu ý về `panic = "abort"`:** Áp dụng cho bản release gọn nhẹ; trong `t3-swarm-core`, mọi thao tác lỗi đều trả `Result<_, CoreError>` và không dùng `unwrap()` ở runtime path. Nếu cần bắt panic trong `tokio` task ở bản debug/test thì profile `dev`/`test` vẫn dùng mặc định `unwind`.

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

## 2. Vòng đời Auto-Daemon & Thin `stdio` Proxy (Windows / macOS / Linux)

### 2.1 Sơ đồ tuần tự Cold-Start Discovery & Proxy Forwarding

```mermaid
sequenceDiagram
    autonumber
    participant Host as MCP Host (T3 Code Agent)
    participant Proxy as t3-swarm mcp (stdio proxy)
    participant Lock as daemon.lock / daemon.json
    participant Daemon as t3-swarm serve --daemon
    participant DB as swarm.db (WAL)

    Host->>Proxy: Spawn `t3-swarm mcp` (stdio pipes)
    Proxy->>Lock: Fast path: đọc daemon.json
    alt daemon.json tồn tại
        Proxy->>Daemon: GET /healthz (timeout 500ms)
        Daemon-->>Proxy: 200 {status:"ok", pid, version, home_hash}
    end
    alt Chưa có daemon sống hoặc /healthz lỗi
        Proxy->>Lock: Slow path: fd_lock.try_write(daemon.lock)
        alt Acquire được lock (không có daemon sống)
            Proxy->>Lock: Xóa stale daemon.json (nếu có), release lock
            Proxy->>Daemon: Spawn detached (stdin/stdout/stderr = null)
            Daemon->>Lock: try_write(daemon.lock) (giữ suốt đời process)
            Note over Daemon: Nếu 2 proxy race spawn,<br/>daemon thua gặp WouldBlock -> exit(0)
            Daemon->>DB: Mở swarm.db, đặt PRAGMAs WAL, chạy migrations
            Daemon->>Daemon: Bind 127.0.0.1:4731 (AddrInUse -> fallback :0)
            Daemon->>Lock: Atomic write daemon.json.tmp.<pid> -> rename daemon.json
        end
        loop Poll backoff 50ms -> 500ms (deadline 5s)
            Proxy->>Lock: Đọc daemon.json
            Proxy->>Daemon: GET /healthz (verify home_hash + version)
        end
    end
    Host->>Proxy: stdin JSON-RPC `initialize`
    Proxy->>Daemon: POST /mcp (Authorization: Bearer <token>)
    Daemon-->>Proxy: 200 + Mcp-Session-Id + JSON/SSE
    Proxy-->>Host: stdout JSON-RPC response (single writer task)
    Proxy->>Daemon: GET /mcp (background SSE notification stream)
```

### 2.2 Đường dẫn runtime `T3_SWARM_HOME` & Quyền truy cập

Thứ tự resolve `RuntimePaths`:
1. Biến môi trường `T3_SWARM_HOME` (nếu non-empty; tự expand/canonicalize nếu tồn tại).
2. **Windows:** `%LOCALAPPDATA%\t3-swarm\` (`dirs::data_local_dir().map(|d| d.join("t3-swarm"))`).
3. **macOS / Linux:** `$XDG_DATA_HOME/t3-swarm/` hoặc mặc định `~/.local/share/t3-swarm/` (`dirs::data_dir()` / `dirs::home_dir()`).

Các file nằm trong `T3_SWARM_HOME`:
- `swarm.db`, `swarm.db-wal`, `swarm.db-shm`
- `daemon.lock`
- `daemon.json`
- *(tùy chọn chẩn đoán)* `daemon.log` khi chạy detached (xoay vòng đơn giản hoặc giới hạn size để tránh phình ổ đĩa).

**Quyền truy cập filesystem:**
- **macOS / Linux:** tạo thư mục với mode `0700`; tạo `daemon.json.tmp.<pid>` và `daemon.lock` với `OpenOptionsExt::mode(0o600)`.
- **Windows:** `%LOCALAPPDATA%` mặc định có ACL riêng theo user SID hiện tại; không đặt file trong `C:\ProgramData` hoặc `%TEMP%` dùng chung.

**Định nghĩa `home_hash`:**
- Chuẩn hóa đường dẫn `T3_SWARM_HOME` (trên Windows lowercase đường dẫn đã canonicalize trước khi băm; trên Unix giữ nguyên case-sensitive).
- `home_hash = hex::encode(&Sha256::digest(canonical_path.as_bytes())[..8])` (16 ký tự hex lowercase). Mục đích: ngăn proxy ở `T3_SWARM_HOME` A nhận nhầm daemon của `T3_SWARM_HOME` B khi cùng trỏ vào port `4731`.

### 2.3 Singleton Lock (`daemon.lock`), Stale PID & Detached Spawn

Sử dụng `fd-lock::RwLock<std::fs::File>`:
- **Windows:** map xuống `LockFileEx` (exclusive non-blocking).
- **macOS / Linux:** map xuống `flock` (`LOCK_EX | LOCK_NB`).
- **Ưu điểm sống còn:** kernel tự động giải phóng lock ngay lập tức khi tiến trình bị `SIGKILL`, crash segfault hoặc `TerminateProcess`. Điều này loại bỏ hoàn toàn bài toán đoán sai PID sống/chết khi OS tái sử dụng PID (PID reuse).

**Thuật toán discovery & race-free spawn:**
1. **Fast path:** đọc `daemon.json` → parse `{ pid, port, token, started_at, version }`. Gọi `GET http://127.0.0.1:<port>/healthz` với timeout `500ms`. Hợp lệ **chỉ khi**:
   - HTTP `200`, `body.status == "ok"`
   - `body.pid == daemon.json.pid`
   - `body.home_hash == expected_home_hash`
   - `semver_major_minor_compatible(body.version, env!("CARGO_PKG_VERSION"))`
2. **Slow / recovery path:** mở (hoặc tạo) `daemon.lock`, gọi `try_write()`:
   - Trả `WouldBlock` (tức là đã có daemon sống đang khởi tạo/khởi động hoặc một sibling proxy đang spawn) → chuyển sang bước 4 (poll).
   - Trả `Ok(guard)` (chắc chắn **không có** daemon sống cho `T3_SWARM_HOME` này) → nếu còn `daemon.json` cũ (stale sau crash/kill), xóa bỏ `daemon.json`, sau đó **drop `guard`** để giải phóng lock trước khi spawn child.
3. **Spawn detached daemon:** gọi `std::env::current_exe()` với args `["serve", "--daemon", "--home", <path>]`.
   - **QUY TẮC BẮT BUỘC (tránh treo MCP Host):** trên **mọi OS**, set `stdin(Stdio::null())`, `stdout(Stdio::null())`, `stderr(Stdio::null())`. Nếu daemon kế thừa pipe stdout/stderr từ `t3-swarm mcp`, host có thể chờ EOF mãi mãi khi proxy thoát.
   - **Windows:** `use std::os::windows::process::CommandExt;` và đặt:
     ```rust
     const CREATE_NO_WINDOW: u32 = 0x0800_0000;
     const DETACHED_PROCESS: u32 = 0x0000_0008;
     const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
     cmd.creation_flags(CREATE_NO_WINDOW | DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
     ```
   - **macOS / Linux:** `use std::os::unix::process::CommandExt;` và đặt `cmd.process_group(0);` (hoặc gọi `libc::setsid()` trong `pre_exec` để tách hẳn khỏi controlling terminal và tránh nhận `SIGHUP`/`SIGINT` từ session của host).
   - Bên trong `t3-swarm serve --daemon`: thao tác **đầu tiên** là `try_write()` trên `daemon.lock` và giữ `_lock_guard` trong suốt vòng đời process (drop sau cùng khi exit). Nếu 2 proxy cùng spawn 2 tiến trình daemon sát nhau, tiến trình thua nhận `WouldBlock` → ghi log info và `exit(0)` êm đẹp; mọi proxy đang poll sẽ hội tụ về `daemon.json` của tiến trình thắng.
4. **Poll readiness:** lặp đọc `daemon.json` + `GET /healthz` với backoff `50ms, 100ms, 200ms, 400ms, 500ms, ...` cho tới tổng deadline `5000ms`. Quá deadline mà vẫn fail thì trả lỗi rõ ràng ra `stderr` và thoát mã `1`.

> **Lưu ý về version mismatch:** Nếu `daemon.json` trỏ tới daemon cũ khác phiên bản incompatible (ví dụ nâng cấp binary), `t3-swarm mcp` in cảnh báo rõ lên `stderr` hướng dẫn chạy `t3-swarm stop` rồi thử lại (không tự ý kill daemon đang giữ swarm active nếu người dùng không yêu cầu).

### 2.4 Port Fallback (`4731 -> ephemeral 0`) & Ghi atomic `daemon.json`

1. Xác định `preferred_port` từ env `T3_SWARM_PORT` (hoặc flag `--port`), mặc định `4731`.
2. Gọi `TcpListener::bind(("127.0.0.1", preferred_port))`:
   - Nếu thành công: `bound_port = listener.local_addr()?.port()`.
   - Nếu lỗi `io::ErrorKind::AddrInUse` (và người dùng không ép `--strict-port`): ghi log `WARN` ("port 4731 busy, falling back to ephemeral port") rồi bind `("127.0.0.1", 0)` để lấy `ephemeral port` thực tế từ `local_addr()?.port()`.
3. Sinh `token`: 32 bytes ngẫu nhiên từ `getrandom::fill(&mut buf)` → `hex::encode(buf)` (64 ký tự hex lowercase).
4. **Thứ tự sẵn sàng nghiêm ngặt:** chỉ được phép ghi `daemon.json` **sau khi** cả 3 bước sau đều thành công:
   - Mở `swarm.db`, chạy WAL PRAGMAs & migrations.
   - Hydrate trạng thái swarms/watchdog.
   - Bind TCP socket trên `bound_port`.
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
   - Bước 1: Tạo `daemon.json.tmp.<pid>` cùng thư mục `T3_SWARM_HOME` (mode `0600` trên Unix).
   - Bước 2: `write_all()` + `file.sync_all()` + đóng file handle (`drop(file)`).
   - Bước 3: `std::fs::rename(&tmp_path, &daemon_json_path)`.
   - **Windows retry:** do một proxy khác có thể đang mở đọc `daemon.json` thoáng qua với sharing lock, retry `rename` tối đa `5` lần với độ trễ `20ms` + jitter nếu gặp lỗi `PermissionDenied` / `ERROR_ACCESS_DENIED` / `ERROR_SHARING_VIOLATION`.

### 2.5 Mô hình Bảo mật Loopback (Bearer Auth, UI Preview Panel, Anti-DNS Rebinding & Anti-CSRF)

Daemon chỉ bind `127.0.0.1` theo mặc định. Tuy nhiên, một trang web độc hại mở trong trình duyệt của user vẫn có thể tấn công `127.0.0.1:<port>` qua **DNS Rebinding**, **CSRF**, hoặc **Cross-Site WebSocket Hijacking (CSWSH)**. Do đó, server áp dụng phòng thủ 3 lớp:

#### Lớp 1 — Middleware kiểm tra `Host` (Chống DNS Rebinding)
- Chạy **trước** mọi route handler (kể cả `/healthz`).
- Chỉ chấp nhận `Host` header khớp chính xác (case-insensitive) một trong các giá trị:
  - `127.0.0.1`, `127.0.0.1:<bound_port>`
  - `localhost`, `localhost:<bound_port>`
  - `[::1]`, `[::1]:<bound_port>`
- Thiếu `Host` hoặc sai domain (ví dụ `attacker.rebind.test:4731`) → trả **`421 Misdirected Request`** ngay lập tức.

#### Lớp 2 — Middleware `Origin`, `Sec-Fetch-Site` & Security Headers (Chống CSRF / CSWSH)
- Nếu `Sec-Fetch-Site` có giá trị `cross-site` → trả **`403 Forbidden`** cho mọi API mutation và WebSocket upgrade.
- Nếu header `Origin` xuất hiện (mọi request browser POST/WS đều gửi): chỉ chấp nhận match chính xác `http://127.0.0.1:<bound_port>` hoặc `http://localhost:<bound_port>` (hoặc `http://[::1]:<bound_port>`). **Cấm** wildcard `Access-Control-Allow-Origin: *` và **cấm** `Origin: null` cho mọi thao tác mutation.
- Mọi response HTML/JSON luôn đính kèm:
  - `X-Content-Type-Options: nosniff`
  - `Referrer-Policy: no-referrer`
  - `Cache-Control: no-store` (cho `/api/**`, `/healthz`, `/mcp`, và HTML động)
  - Với HTML Dashboard: `Content-Security-Policy: default-src 'self'; connect-src 'self' ws://127.0.0.1:* ws://localhost:*; img-src 'self' data: blob:; style-src 'self' 'unsafe-inline'; frame-ancestors 'self'`. *(Ghi chú: T3 Preview Panel hoặc MCP App có thể cấu hình thêm policy riêng theo `04-ui-and-graph-spec.md`.)*

#### Lớp 3 — Ma trận xác thực theo từng nhóm route

| Route | Phương thức xác thực | Chi tiết bảo mật |
| --- | --- | --- |
| `POST / GET / DELETE /mcp` | **Bắt buộc** `Authorization: Bearer <daemon_token>` | So sánh hằng thời gian (`subtle::ConstantTimeEq`). Không bao giờ chấp nhận cookie hoặc query token. |
| `POST /_internal/shutdown` *(private CLI route)* | **Bắt buộc** `Authorization: Bearer <daemon_token>` | Chỉ phục vụ `t3-swarm stop` đa nền tảng; **không** thuộc canonical public API và **từ chối** UI cookie. |
| `GET /healthz` | Loopback-only (chỉ qua Lớp 1) | Trả `{ status, version, pid, started_at, home_hash }`. **Tuyệt đối không lộ `token`.** |
| `GET /`, `GET /swarm/:swarm_id` | Loopback + Lớp 1/2 (tùy chọn `T3_SWARM_UI_STRICT_AUTH=1`) | Khi trả HTML top-level, daemon cấp session UI ngắn hạn riêng qua cookie `t3_swarm_ui_sid` (`HttpOnly; SameSite=Strict; Path=/`) kèm CSRF token ngẫu nhiên gắn vào `<meta name="t3-swarm-csrf" content="...">`. **Master daemon `token` không bao giờ xuất hiện trong HTML, JS, cookie hay URL.** |
| `GET /api/v1/swarms`, `.../snapshot`, `.../events`, `.../inline-html` | Bearer token **hoặc** UI cookie `t3_swarm_ui_sid` (mặc định loopback-friendly cho Preview Panel; bắt buộc nếu bật `T3_SWARM_UI_STRICT_AUTH=1`) | Mọi read request vẫn phải vượt qua Lớp 1 (`Host`) và Lớp 2 (`Sec-Fetch-Site` / `Origin`). |
| `POST /api/v1/swarms/:id/control` | Bearer token **hoặc** (`t3_swarm_ui_sid` cookie + header `X-T3-Swarm-CSRF` khớp + `Origin` same-origin + `Content-Type: application/json`) | Đảm bảo T3 Preview Panel và browser UI gửi control command (pause/resume/close/user post/kill/switch model) an toàn mà không cần copy daemon token, đồng thời chặn đứng CSRF từ tab khác. |
| `WS /api/v1/swarms/:id/ws?since_seq=<n>` | Lớp 1 + `Origin` same-origin bắt buộc (hoặc Bearer token cho non-browser client) + cookie `t3_swarm_ui_sid` khi strict mode | Chống CSWSH từ website ngoài kết nối WS tới `127.0.0.1`. |

> **Chế độ máy trạm dùng chung (`T3_SWARM_UI_STRICT_AUTH=1`):** Khi bật biến này, `t3-swarm open` sẽ gọi CLI/endpoint nội bộ lấy one-time ticket (TTL 30 giây, dùng đúng 1 lần) gắn vào URL `?ticket=<one_time>`. Server đổi ticket thành cookie `t3_swarm_ui_sid` và redirect `303` về URL sạch không còn `?ticket=`, chặn truy cập từ process user khác trên cùng máy.

### 2.6 Luồng Forwarding `t3-swarm mcp` (`stdio` ↔ Streamable HTTP `/mcp`)

1. **Nguyên tắc `stdout` sạch:** toàn bộ `stdout` chỉ dành cho JSON-RPC 2.0 newline-delimited frames (`{...}\n`). Mọi log `tracing` của proxy bắt buộc ghi ra `stderr`.
2. **Đọc `stdin`:** đọc từng dòng bằng `BufReader::read_line` (chấp nhận cả `\n` và `\r\n` trên Windows), bỏ qua dòng trống.
3. **Gửi request tới daemon (`POST /mcp`):**
   - Headers:
     - `Authorization: Bearer <token>`
     - `Content-Type: application/json`
     - `Accept: application/json, text/event-stream`
     - `Mcp-Session-Id: <session_id>` (nếu đã nhận sau `initialize`)
     - `MCP-Protocol-Version: <version>` (nếu đã negotiate)
   - Xử lý response:
     - `200 OK` + `Content-Type: application/json` → ghi nguyên JSON payload thành 1 dòng ra `stdout`.
     - `200 OK` + `Content-Type: text/event-stream` → parse SSE `data:` frames (nối nhiều dòng `data:` theo chuẩn SSE), gửi từng JSON-RPC message ra `stdout`.
     - `202 Accepted` → notification đã được daemon tiếp nhận, không ghi gì ra `stdout`.
     - `404 Not Found` (session hết hạn do daemon vừa restart) hoặc connection reset → xem cơ chế phục hồi tại mục 5.3.
4. **Serial hóa `stdout`:** mọi response HTTP và SSE notification đều đẩy vào 1 `tokio::sync::mpsc::Sender<String>` duy nhất; 1 writer task đọc channel và gọi `stdout.write_all()` + `stdout.flush()`, ngăn chặn tuyệt đối hiện tượng xen kẽ (interleaving) byte giữa 2 request song song.
5. **Kênh SSE thông báo từ server (`GET /mcp`):** sau khi nhận `Mcp-Session-Id`, proxy mở background `GET /mcp` với `Accept: text/event-stream`, `Authorization: Bearer <token>`, `Mcp-Session-Id`, lưu `Last-Event-ID` để reconnect có nối tiếp (nhận `notifications/resources/updated`, v.v.).
6. **Cache handshake để re-init trong suốt:** proxy giữ bản sao JSON của request `initialize` và notification `notifications/initialized` trong RAM. Khi daemon bị kill và proxy auto-spawn daemon mới, proxy có thể tái lập `Mcp-Session-Id` mới mà không làm đứt tiến trình MCP host (áp dụng replay cẩn thận theo quy tắc `in_flight` ở mục 5.3).
7. **Đóng kết nối (`stdin` EOF):** hủy background SSE task → gửi best-effort `DELETE /mcp` (timeout `1000ms`) để daemon giải phóng session ngay → flush `stdout` → `exit(0)`.

### 2.7 Graceful Shutdown & Chính sách Idle Auto-Exit

#### Graceful Shutdown (tối đa 5 giây)
Kích hoạt bởi:
- `SIGINT` / `SIGTERM` (macOS / Linux)
- `tokio::signal::ctrl_c()` / Windows console close event
- `POST /_internal/shutdown` (từ lệnh `t3-swarm stop` — hoạt động đồng nhất trên Windows vốn không có `SIGTERM`)
- Idle auto-exit timer

Trình tự teardown:
1. Gọi `shutdown_token.cancel()` (dừng nhận connection mới, báo `@monitor` watchdog dừng vòng lặp).
2. Chờ drain các HTTP/MCP request đang chạy (`in_flight`) tối đa `3000ms`.
3. Đóng toàn bộ WebSocket clients (frame Close `1001 Going Away`) và chờ tối đa `500ms`.
4. Gửi lệnh shutdown tới single-writer thread → thực thi `PRAGMA wal_checkpoint(TRUNCATE);` → đóng SQLite connection & read pool.
5. Đọc lại `daemon.json`; **chỉ xóa `daemon.json` nếu `pid == std::process::id()`** (tránh xóa nhầm `daemon.json` của daemon mới).
6. Drop `fd-lock` guard trên `daemon.lock` → process thoát `0`.

#### Chính sách Idle Auto-Exit (mặc định khi chạy `--daemon`)
- Cấu hình: `T3_SWARM_IDLE_TIMEOUT_SECS` (mặc định `1800` = 30 phút; đặt `0` hoặc flag `--no-idle-exit` để tắt).
- Daemon **chỉ** tự thoát theo idle timeout khi đồng thời thỏa **tất cả** điều kiện sau:
  1. `active_mcp_sessions == 0`
  2. `active_ws_clients == 0`
  3. Số lượng swarm có `status = 'active'` trong SQLite `== 0`
  4. `now - last_activity_at >= idle_timeout` (mọi request HTTP/MCP/WS hoặc write DB đều cập nhật `last_activity_at`).
- **Chính sách phụ chống zombie (`T3_SWARM_ABANDONED_TIMEOUT_SECS`, mặc định `21600` = 6 giờ):** nếu trong 6 giờ liên tiếp `active_mcp_sessions == 0`, `active_ws_clients == 0`, và không có bất kỳ thao tác ghi DB hay HTTP request nào (ngay cả khi còn swarm bỏ quên ở trạng thái `active`), daemon vẫn graceful shutdown **mà không sửa `SwarmStatus` trong DB**. Lần gọi `t3-swarm mcp` hoặc `t3-swarm open` tiếp theo sẽ tự khởi động lại daemon và tiếp tục nguyên vẹn.

---

## 3. SQLite WAL & SQL DDL Hoàn chỉnh (`migrations/0001_init.sql`)

### 3.1 PRAGMAs khởi tạo kết nối

> **Lưu ý quan trọng:** Trong SQLite, `journal_mode = WAL` và `wal_autocheckpoint` gắn với file DB (sau lần bật đầu), nhưng `synchronous`, `busy_timeout`, `foreign_keys`, `temp_store`, và `cache_size` là thiết lập **per-connection**. Vì vậy `t3-swarm-core::db::pragmas::apply_common_pragmas()` **bắt buộc** chạy trên **mọi** connection mới mở (cả writer lẫn từng connection trong read pool).

| PRAGMA | Giá trị | Lý do |
| --- | --- | --- |
| `journal_mode` | `WAL` | Cho phép đọc song song không chặn ghi và ngược lại; crash-safe |
| `synchronous` | `NORMAL` | Cân bằng hiệu năng/an toàn cho WAL (mọi commit an toàn trước crash tiến trình/OS kill; tùy chọn `T3_SWARM_SQLITE_SYNC=FULL` nếu cần đảm bảo cả mất điện đột ngột) |
| `busy_timeout` | `5000` | Tự chờ tối đa 5 giây khi gặp khóa file thoáng qua từ reader/process khác (backup/CLI) |
| `foreign_keys` | `ON` | Bắt buộc SQLite thực thi toàn bộ ràng buộc khóa ngoại & composite FK |
| `temp_store` | `MEMORY` | Bảng tạm sorting/indexing chạy trong RAM |
| `cache_size` | `-16000` | ~16 MiB page cache per connection |
| `wal_autocheckpoint` | `1000` | Tự checkpoint khi file WAL vượt ~1000 pages (~4 MB) |

*Lưu ý cho read-only connection:* không gọi `PRAGMA journal_mode = WAL` trên connection mở với `SQLITE_OPEN_READ_ONLY` (tránh lỗi readonly khi DB chưa ở WAL; writer luôn mở trước và đảm bảo WAL).

### 3.2 DDL gốc (`crates/t3-swarm-core/migrations/0001_init.sql`)

```sql
-- t3-swarm schema v1 (0001_init.sql)
-- Tuân thủ tuyệt đối docs/spec/00-conventions.md (v1.0.0)
-- Writer connection bật PRAGMA foreign_keys = ON trước khi chạy file này.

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

-- 3. Members (UNIQUE (swarm_id, name) và UNIQUE (swarm_id, member_id) cho composite FK)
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

-- 4. Tasks (composite PK (swarm_id, task_id) để nhiều swarm cùng dùng tsk_01,
--    đồng thời chặn tuyệt đối tham chiếu FK chéo giữa 2 swarm khác nhau)
--    LƯU Ý SQLITE: KHÔNG dùng ON DELETE SET NULL trên composite FK chứa NOT NULL swarm_id!
--    Member bị kill sẽ được soft-delete (state = 'killed'), không DELETE cứng dòng member.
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

-- 5. Task Dependencies (DAG edges: task_id phụ thuộc depends_on_task_id)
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

-- 6. Shared Board Posts (post_seq đơn điệu tăng per swarm)
CREATE TABLE IF NOT EXISTS board_posts (
    swarm_id                  TEXT NOT NULL,
    post_seq                  INTEGER NOT NULL CHECK (post_seq >= 1),
    author_member_id          TEXT, -- NULL chỉ hợp lệ với kind IN ('user', 'system')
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

-- 7. Authoritative Event Log (event_seq đơn điệu tăng per swarm — Graph Replay & WS resume)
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
    actor_member_id  TEXT, -- NULL cho thao tác từ user/system/daemon watchdog
    entity_id        TEXT, -- swarm_id | member_id | task_id | post_seq (dạng string)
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

> **Giải thích cạm bẫy composite FK trong SQLite:** Bảng `tasks`, `board_posts`, và `events` sử dụng khóa ngoại ghép `(swarm_id, member_id)` để bảo đảm toàn vẹn dữ liệu cấp độ DB (không thể trỏ member của swarm A sang task của swarm B). Nếu khai báo `ON DELETE SET NULL` trên khóa ngoại ghép mà `swarm_id` là `NOT NULL`, SQLite sẽ cố set **cả hai cột** thành `NULL` khi xóa dòng cha và gây lỗi `NOT NULL constraint failed`. Vì vậy schema dùng `ON DELETE RESTRICT DEFERRABLE INITIALLY DEFERRED`, kết hợp mô hình **soft-delete** (`members.state = 'killed'`, `killed_at IS NOT NULL`) và giữ nguyên lịch sử audit/replay.

### 3.3 Giải thích Composite Indexes theo Query Pattern

| Index | Query chính phục vụ |
| --- | --- |
| `idx_swarms_status_updated` | `GET /api/v1/swarms`, `swarm_list`, kiểm tra idle auto-exit (`status = 'active'`) |
| `idx_members_swarm_state` | `swarm_status`, `@monitor` quét member `active`/`waiting`, resolve `@all` |
| `idx_members_swarm_group` | Resolve `@group` mà không cần full scan bảng `members` |
| `idx_members_t3_thread` | Map `t3_thread_id` ngược về `member_id` từ wake bridge / callback |
| `idx_board_posts_swarm_kind_seq` | `swarm_board_read` lọc theo `kind` (`brief`, `review`, `alert`, ...) phân trang ngược |
| `idx_board_posts_swarm_task_seq` | Đọc luồng trao đổi theo task & tính anti-ping-pong bounce counter |
| `idx_board_posts_swarm_reply` | Render thread trả lời (`reply_to_seq`) trên Board tab |
| `idx_board_posts_idempotency` | Chống trùng lặp `swarm_post` khi proxy/client retry sau network blip |
| `idx_tasks_swarm_status_priority` | `swarm_task_list`, `swarm_task_ready` sắp theo độ ưu tiên |
| `idx_tasks_swarm_assignee` | Tìm tất cả task `in_progress`/`in_review` khi `member.killed` |
| `idx_task_deps_upstream` | Tìm nhanh tất cả task con bị ảnh hưởng khi upstream task chuyển sang `done` / `cancelled` |
| `idx_events_swarm_type_seq` | Filter event theo loại trong Graph Replay & audit (`budget.exceeded`, `monitor.nudged`) |

### 3.4 Transaction sinh `post_seq` và `event_seq` đơn điệu tăng

**Không** dùng `SELECT MAX(post_seq) + 1` (dễ race condition và tái sử dụng sequence nếu xóa dòng). Luôn tăng counter trực tiếp trên dòng `swarms` bên trong transaction **`BEGIN IMMEDIATE`**:

```rust
use rusqlite::{Connection, Transaction, TransactionBehavior, params};
use crate::domain::{EventType, SwarmId};
use crate::error::CoreError;
use crate::ids::{EventSeq, PostSeq};

/// Cấp phát post_seq mới đơn điệu tăng cho swarm (trong active BEGIN IMMEDIATE tx).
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

/// Cấp phát event_seq mới và ghi event log trong cùng 1 transaction nguyên tử.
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

/// Mẫu chạy thao tác ghi (ví dụ tạo post + phát board.posted + nếu vượt budget phát thêm budget.exceeded).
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
1. Danh sách tĩnh `const MIGRATIONS: &[(u32, &str)] = &[(1, include_str!("../../migrations/0001_init.sql"))];`.
2. Tạo bảng `kv_meta` nếu chưa có; đọc `schema_version` (mặc định `0`).
3. Với từng migration có `version > current_version` theo thứ tự tăng dần:
   - Mở `BEGIN IMMEDIATE`.
   - `tx.execute_batch(sql)` (không để lệnh `PRAGMA journal_mode` hoặc `BEGIN/COMMIT` nằm trong file `.sql`).
   - Cập nhật `kv_meta(key='schema_version', value=version, updated_at=now)`.
   - `tx.commit()`.
4. Nếu `current_version > MAX_SUPPORTED_VERSION` (binary cũ mở DB mới hơn) → từ chối khởi động với `CoreError::SchemaVersionTooNew`.

---

## 4. Domain Structs & State Machine Invariants (`t3-swarm-core`)

### 4.1 ID Types & Generators (`t3-swarm-core::ids`)

Quy tắc định dạng khớp `00-conventions.md`:
- `swarm_id`: `swm_<12-char-lowercase-alnum>` (UUIDv7-backed, sắp xếp được theo thời gian)
- `member_id`: `mem_<12-char-lowercase-alnum>` (UUIDv7-backed, sắp xếp được theo thời gian)
- `member.name`: `^[a-z0-9][a-z0-9_-]{0,23}$`, cấm `all` và `system`; `coordinator` chỉ hợp lệ cho role `coordinator`; pool `<base>-1`..`<base>-k` cũng phải ≤ 24 ký tự.
- `task_id`: `tsk_<short>` (mặc định auto-gen `tsk_01`, `tsk_02`, ... từ `swarms.next_task_num`, hoặc user truyền `tsk_<8-char-lowercase-alnum>` hợp lệ `^tsk_[a-z0-9][a-z0-9_-]{0,27}$`).
- `post_seq`, `event_seq`: `i64` đơn điệu tăng per swarm (`1, 2, 3, ...`).

```rust
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use uuid::Uuid;
use crate::domain::MemberRole;
use crate::error::CoreError;

const BASE36: &[u8; 36] = b"0123456789abcdefghijklmnopqrstuvwxyz";
/// Mốc epoch: 2025-01-01T00:00:00Z (ms).
/// 8 ký tự base36 chứa được 36^8 = 2.82e12 ms (~89.4 năm, tới năm 2114).
const EPOCH_2025_MS: u64 = 1_735_689_600_000;

fn encode_base36_padded(mut value: u64, width: usize) -> String {
    let mut buf = vec![b'0'; width];
    for i in (0..width).rev() {
        buf[i] = BASE36[(value % 36) as usize];
        value /= 36;
    }
    String::from_utf8(buf).expect("base36 is valid ASCII")
}

/// Tạo suffix 12 ký tự lowercase [a-z0-9] từ Uuid::now_v7() (lexicographically time-sortable).
fn uuidv7_alnum12() -> String {
    let id = Uuid::now_v7();
    let bytes = id.as_bytes();
    // 48-bit timestamp (ms) ở 6 byte đầu của UUIDv7
    let ts_ms = u64::from_be_bytes([0, 0, bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5]]);
    let delta_ms = ts_ms.saturating_sub(EPOCH_2025_MS);
    // 20 bit ngẫu nhiên/counter đủ 4 ký tự base36 (36^4 = 1,679,616 > 2^20 = 1,048,576)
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

    /// Sinh pool tên `<base>-1` .. `<base>-<count>` và đảm bảo mỗi tên ≤ 24 ký tự.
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

### 4.2 Enums chuẩn (bao gồm đầy đủ 17 `EventType`), Domain Structs & `CoreError`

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

/// Đúng 17 canonical EventType theo docs/spec/00-conventions.md.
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

| Từ \ Tới | `active` | `paused` | `completed` | `closed` |
| --- | :---: | :---: | :---: | :---: |
| `active` | ✅ (no-op) | ✅ (`swarm.paused`) | ✅ (`swarm.updated`) | ✅ (`swarm.closed`) |
| `paused` | ✅ (`swarm.resumed`) | ✅ | ❌ | ✅ (`swarm.closed`) |
| `completed` | ✅ (`swarm.resumed` / reopen) | ❌ | ✅ | ✅ (`swarm.closed`) |
| `closed` | ❌ *(terminal)* | ❌ *(terminal)* | ❌ *(terminal)* | ✅ |

**Invariants:**
- `closed` là trạng thái kết thúc (terminal); mọi mutation khác trên swarm đã `closed` trả `CoreError::SwarmNotActive(Closed)`.
- Khi `paused`: `worker`/`verifier` bị chặn gọi `swarm_task_update` (claim/start) và `swarm_post` thường; chỉ `coordinator`, `user` control và thao tác `resume`/`close`/`kill` được phép.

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

| Từ \ Tới | `active` | `waiting` | `paused_quota` | `killed` |
| --- | :---: | :---: | :---: | :---: |
| `active` | ✅ | ✅ | ✅ | ✅ (`member.killed`) |
| `waiting` | ✅ | ✅ | ✅ | ✅ (`member.killed`) |
| `paused_quota` | ✅ | ✅ | ✅ | ✅ (`member.killed`) |
| `killed` | ❌ *(terminal)* | ❌ *(terminal)* | ❌ *(terminal)* | ✅ |

**Invariants:**
- `killed` là terminal; bắt buộc set `killed_at = now`.
- Không cho phép `swarm_kill_member` giết `coordinator` đơn lẻ khi `swarm.status == active` (`CannotKillActiveCoordinator`).
- **Side-effect khi kill member (cùng 1 transaction):** mọi task đang do member đó sở hữu (`owner_member_id == member_id`) và ở trạng thái `in_progress` hoặc `in_review` tự động:
  - chuyển `in_progress` → `pending` (xóa `owner_member_id = NULL`, giữ nguyên lịch sử trong `events`),
  - với `in_review`: xóa `owner_member_id = NULL` hoặc giữ reviewer để coordinator quyết định,
  - phát sự kiện `task.updated` kèm `reason: "owner_killed"`.
- Khi đổi model (`member.model_switched`) trên member đang `paused_quota`, hệ thống xóa `quota_reason` và có thể tự chuyển sang `active` (hoặc `waiting` theo yêu cầu caller).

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

| Từ \ Tới | `pending` | `in_progress` | `in_review` | `blocked` | `done` | `cancelled` |
| --- | :---: | :---: | :---: | :---: | :---: | :---: |
| `pending` | ✅ | ✅ *(deps done)* | ❌ | ✅ | ❌ | ✅ |
| `in_progress` | ✅ *(release)* | ✅ | ✅ | ✅ | ✅ | ✅ |
| `in_review` | ❌ | ✅ *(rework)* | ✅ | ✅ | ✅ | ✅ |
| `blocked` | ✅ | ❌ | ❌ | ✅ | ❌ | ✅ |
| `done` | ❌ | ✅ *(reopen)* | ❌ | ❌ | ✅ | ❌ |
| `cancelled` | ✅ *(restore)* | ❌ | ❌ | ❌ | ❌ | ✅ |

**Invariants:**
- Mọi transition vào `in_progress` **bắt buộc** tất cả upstream deps (`task_dependencies.depends_on_task_id`) có `status == done`; nếu không, trả `CoreError::UnmetDependencies`.
- Khi chuyển `done`: set `completed_at = now`. Khi reopen `done -> in_progress`: xóa `completed_at = NULL`.
- Khi một upstream task chuyển sang `cancelled`: mọi downstream task đang `pending` (chưa chạy) tự động chuyển sang `blocked` với `auto_blocked_by_dep = true`, `blocked_reason = "upstream <task_id> cancelled"`. Khi gỡ dep hoặc restore upstream về `pending`/`done`, chỉ auto-unblock những task có `auto_blocked_by_dep == true` (không ghi đè block thủ công của người dùng).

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

Quy tắc quét văn bản single-pass theo state machine (tương thích CommonMark tối giản):
1. **Bỏ qua fenced code block:** dòng mở đầu (sau tối đa 3 dấu cách) bằng ≥ 3 dấu `` ` `` hoặc ≥ 3 dấu `~` → vào trạng thái fence; chỉ thoát khi gặp dòng đóng cùng ký tự với độ dài ≥ độ dài mở.
2. **Bỏ qua inline code span:** khi gặp chuỗi `k` dấu `` ` `` liên tiếp (`k >= 1`), bỏ qua toàn bộ nội dung bên trong cho tới khi gặp đúng chuỗi `k` dấu `` ` `` đóng (nếu không tìm thấy cặp đóng trên phần còn lại, xử lý ký tự `` ` `` như text thường).
3. **Boundary trái & phải cho `@token`:**
   - Ký tự ngay trước `@` phải là đầu chuỗi hoặc ký tự **không thuộc** `[a-zA-Z0-9._+-]` (nhờ vậy `user@example.com`, `foo_@bar`, `path/@types` không bị nhận nhầm là mention).
   - Token sau `@` phải bắt đầu bằng `[a-z0-9]` và khớp `[a-z0-9][a-z0-9_-]{0,23}` (loại trừ `@Override`, `@TODO` viết hoa).
   - Ký tự ngay sau token phải là cuối chuỗi hoặc không thuộc `[a-zA-Z0-9_-]` (dấu câu `, . : ; ! ? ) ]` được phép).
   - Token dài > 24 ký tự hoặc kết thúc bằng ký tự vi phạm regex sẽ bị bỏ qua.

```rust
use std::collections::BTreeSet;
use crate::domain::{Member, MemberState};
use crate::ids::MemberId;

#[derive(Debug, Clone, Default)]
pub struct ParsedMentions {
    /// Các token thô duy nhất (giữ thứ tự xuất hiện, không kèm ký tự '@').
    pub raw_tokens: Vec<String>,
    /// MemberId đích đã resolve (bỏ trùng, bỏ author, bỏ killed).
    pub resolved_member_ids: Vec<MemberId>,
    /// Token không khớp member/group hoặc là reserved '@system' (chỉ warning, không fail post).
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
        // 1. Fenced code block (``` hoặc ~~~) ở đầu dòng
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
                    // Nhảy hết dòng hiện tại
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

        // 3. Quét @mention ngoài code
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

/// Resolve danh sách raw tokens thành MemberId dựa trên member list hiện tại.
/// Khi thêm member mới, server kiểm tra để tránh `group_name` trùng `member.name` (GroupNameCollision).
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
        // Ưu tiên 1: khớp chính xác member.name (ngăn group_name shadow)
        if let Some(m) = members.iter().find(|m| m.name.as_str() == token) {
            if m.state != MemberState::Killed && Some(&m.member_id) != author_member_id {
                resolved.insert(m.member_id.clone());
            }
            continue;
        }
        // Ưu tiên 2: khớp member.group_name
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

**Bảng test edge cases bắt buộc:**

| Input | Kết quả `raw_tokens` | Ghi chú |
| --- | --- | --- |
| `"Ping @worker-1, @verifier!"` | `["worker-1", "verifier"]` | Dấu câu hợp lệ sau token |
| `` "Use `@worker-1` in code" `` | `[]` | Inline code single backtick |
| `` "Check `` `@worker-1` `` done" `` | `[]` | Inline code multi-backtick |
| `` "```\n@all @worker-1\n```" `` | `[]` | Fenced code block |
| `"~~~\n@worker-1\n~~~"` | `[]` | Tilde fenced block |
| `"Email dev@company.com or @Override"` | `[]` | Email & chữ hoa bị loại |
| `"Notify @system and @ghost"` | `["system", "ghost"]` | Đưa vào `unresolved`, không fail post |
| `"@all"` (bởi `worker-1`) | `["all"]` | Resolve mọi member non-killed trừ `worker-1` |
| `"@backend"` (group của `api-1`, `api-2`) | `["backend"]` | Resolve cả 2 member non-killed trong group |

### 4.5 DAG Cycle Detector & Task `ready` Engine (`t3-swarm-core::dag`)

**Quy ước hướng cạnh:**
- Bản ghi `task_dependencies(task_id = B, depends_on_task_id = A)` mang nghĩa **B phụ thuộc A** (**A phải hoàn thành trước khi B bắt đầu**).
- Self-loop (`A == B`) bị chặn ở cả DB `CHECK` lẫn code.
- Để phát hiện chu trình khi định thêm cạnh `(task_id, depends_on_task_id)`: kiểm tra bằng **Iterative DFS** xem có đường đi từ `depends_on_task_id` quay ngược về `task_id` theo hướng `x -> dep(x)` hay không. Nếu có, trả `CoreError::CycleDetected { path }`.

```rust
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use crate::domain::{Task, TaskDependency, TaskStatus};
use crate::error::CoreError;
use crate::ids::TaskId;

/// Xây map: task_id -> danh sách depends_on_task_id (upstream prerequisites).
pub fn build_upstream_map(deps: &[TaskDependency]) -> BTreeMap<TaskId, Vec<TaskId>> {
    let mut map: BTreeMap<TaskId, Vec<TaskId>> = BTreeMap::new();
    for d in deps {
        map.entry(d.task_id.clone()).or_default().push(d.depends_on_task_id.clone());
    }
    map
}

/// Kiểm tra trước khi thêm cạnh `task_id -> depends_on_task_id`.
/// Iterative DFS tránh stack overflow với DAG lớn.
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

/// Kahn's topological sort từ upstream -> downstream, đồng thời tính DAG depth (layer) cho Graph UI.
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

/// Một task là `ready` khi và chỉ khi:
///   1. status == Pending
///   2. Mọi upstream dep (nếu có) đều có status == Done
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
- **Giới hạn mặc định:** `swarms.max_bounce_limit = 3` (cho phép tối đa **3 vòng trao đổi qua lại** giữa cặp `(A, B)` trên cùng `task_id` — tương đương **5 lần đảo chiều** `A→B, B→A, A→B, B→A, A→B, B→A`; tin nhắn thứ 7 gây lần đảo chiều thứ 6 sẽ kích hoạt `budget.exceeded`).
- **Quy tắc đếm:**
  - Chỉ tính các post có `kind IN ('brief', 'update', 'question', 'review')` mà `author` nằm trong `{A, B}` và `resolved_member_ids` chứa thành viên còn lại (để bỏ qua tin nhắn nội bộ không nhắm tới nhau).
  - Các post liên tiếp của **cùng một tác giả** không tăng bộ đếm đảo chiều (tránh phạt khi 1 worker gửi 2 đoạn bổ sung liên tiếp).
  - **Reset bộ đếm** ngay sau: (1) post `kind = 'user'`, hoặc (2) post `kind = 'verdict'` của `coordinator` trên cùng `task_id`, hoặc (3) task chuyển `done`/`cancelled` (khi reopen sẽ bắt đầu phiên đếm mới).
- **Lợi thế persistence:** tính trực tiếp trong `BEGIN IMMEDIATE` từ `board_posts` nhờ `idx_board_posts_swarm_task_seq` — **không cần thêm bảng trạng thái bounce** và luôn **chính xác 100% sau crash/restart**.

**Bảng trace minh họa (`max_bounce_limit = 3`, ngưỡng đảo chiều = `2 * max_bounce_limit = 6`):**

| # | Author → Target | `kind` | Đảo chiều (`reversals`) | Round-trip tương ứng | Kết quả |
| --- | --- | --- | :---: | :---: | --- |
| 1 | `worker-1` → `verifier` | `review` | `0` | Bắt đầu vòng 1 | OK |
| 2 | `verifier` → `worker-1` | `review` | `1` | Đóng vòng 1 (½→1) | OK |
| 3 | `worker-1` → `verifier` | `update` | `2` | Bắt đầu vòng 2 | OK |
| 4 | `verifier` → `worker-1` | `review` | `3` | Đóng vòng 2 | OK |
| 5 | `worker-1` → `verifier` | `update` | `4` | Bắt đầu vòng 3 | OK |
| 6 | `verifier` → `worker-1` | `review` | `5` | Đóng vòng 3 (đủ 3 vòng) | OK |
| 7 | `worker-1` → `verifier` | `question` | **`6` (`>= 6`)** | Vượt ngưỡng 3 vòng! | Lưu post với `bounce_exceeded=true`, phát **`budget.exceeded`**, ngắt auto-wake peer & leo thang `@coordinator` |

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

/// Kiểm tra số lần đảo chiều giữa `author` và từng `peer` trong `resolved_targets`
/// đối với `task_id` (lấy `history` đã sắp tăng dần theo `post_seq`, và chỉ từ sau reset gần nhất).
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
        // Reset khi có user post hoặc verdict từ coordinator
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

    // Cộng thêm lượt đảo chiều của tin nhắn mới chuẩn bị insert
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

> **Hành vi khi `exceeded == true`:** vẫn **ghi** post vào `board_posts` với `bounce_exceeded = true` (để không mất ngữ cảnh phân tích), đồng thời trong **cùng transaction** phát `EventType::BudgetExceeded` với payload `{ a, b, task_id, reversals, max_bounce_limit, post_seq }`. Lớp server (`wake_bridge` / `event_hub`) **chặn** tự động đánh thức peer đối diện và chuyển thông báo escalations cho `coordinator` hoặc người dùng.

---

## 5. Xử lý Đồng thời (Concurrency) & Phục hồi Lỗi (Crash Recovery)

### 5.1 Kiến trúc Single-Writer OS Thread + Read-Only Pool

```mermaid
flowchart TB
    T1["axum / rmcp Handlers\n(nhiều worker gọi song song)"]
    T2["@monitor Watchdog"]
    WRQ["Bounded mpsc Queue\n(cap = 256, kèm oneshot reply)"]
    WTH["Dedicated OS Writer Thread\n(1 conn RW, BEGIN IMMEDIATE)"]
    RPL["Read-Only Pool\n(4-8 conn RO via spawn_blocking)"]
    DB[("swarm.db (WAL)")]
    HUB["EventHub\n(per-swarm tokio::sync::broadcast)"]

    T1 & T2 -->|"write cmd"| WRQ --> WTH
    WTH -->|"tx.commit() == Ok"| DB
    WTH -->|"sau commit: emit SwarmEvent"| HUB
    T1 -->|"read query"| RPL --> DB
```

- **Tránh block Tokio runtime:** mọi lời gọi `rusqlite` ghi đều chạy trên dedicated OS thread (`std::thread::spawn`), mọi lời gọi đọc chạy trên `tokio::task::spawn_blocking` với pool 4–8 connection mở ở chế độ `SQLITE_OPEN_READ_ONLY`.
- **Triệt tiêu tranh chấp nội bộ:** vì chỉ có **1 writer thread duy nhất**, hàng chục worker gọi `swarm_post` / `swarm_task_update` đồng thời trong cùng daemon sẽ xếp hàng tuần tự tại bounded `mpsc` mà **gần như không bao giờ** gây `SQLITE_BUSY` nội bộ.
- **Strict Post-Commit Broadcast:** `EventHub::publish(event)` chỉ được gọi **sau khi** `tx.commit()` trả về `Ok(())`. Nếu `tx` rollback, không có event ma nào lọt ra WebSocket/UI.
- **Xử lý client WebSocket lag:** `broadcast::channel(1024)` per swarm; nếu 1 client chậm nhận `RecvError::Lagged`, server tự động đọc bù các event còn thiếu từ SQLite (`SELECT ... FROM events WHERE swarm_id = ? AND event_seq > ? ORDER BY event_seq`) trước khi tiếp tục stream live.

### 5.2 Retry `SQLITE_BUSY` & Chống Race khi Claim Task Song song

Dù đã có single-writer thread, tiến trình ngoài (ví dụ tool backup `sqlite3`, debug CLI) vẫn có thể gây `SQLITE_BUSY` / `SQLITE_LOCKED` ngắn hạn. Mọi writer transaction đều bọc qua helper retry:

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
                // Jitter nhỏ ±20% dựa trên subsec nanos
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

**Kịch bản 2 worker claim cùng 1 task đồng thời (`swarm_task_update`):**
1. `worker-1` và `worker-2` đồng thời gửi `status: "in_progress"` cho `tsk_01` (đang `pending`, `owner_member_id: NULL`).
2. Writer thread xử lý tuần tự trong `BEGIN IMMEDIATE`:
   - Giao dịch của `worker-1` chạy trước → thấy `status == Pending` & `owner == None` & mọi deps `done` → cập nhật `owner = worker-1, status = in_progress`, phát `task.updated`, `COMMIT`.
   - Giao dịch của `worker-2` chạy ngay sau → đọc thấy `owner == worker-1, status == in_progress` → từ chối ngay với `CoreError::TaskAlreadyClaimed { task_id: tsk_01, owner: worker-1 }` (trả HTTP/MCP error rõ ràng để `worker-2` gọi `swarm_task_ready` chọn task khác).

### 5.3 Phục hồi sau Daemon Crash / Kill & Xử lý `in_flight` Requests

#### Trình tự phục hồi khi daemon bị `SIGKILL` / `TerminateProcess`
1. Kernel lập tức thu hồi OS lock trên `daemon.lock`.
2. Lần request tiếp theo trên `t3-swarm mcp` thấy `/healthz` thất bại → lấy `daemon.lock` xác nhận không có daemon sống → xóa `daemon.json` cũ → spawn daemon mới.
3. Daemon mới khởi động:
   - Mở `swarm.db` ở chế độ RW → SQLite tự động **WAL recovery** (replay các frame đã commit trong `swarm.db-wal`, bỏ qua mọi frame dở dang của transaction chưa commit).
   - Chạy kiểm tra nhanh `PRAGMA quick_check(1);` (từ chối khởi động an toàn kèm log chi tiết nếu phát hiện corruption nghiêm trọng).
   - Kiểm tra sanity cho sequence counters trên mỗi swarm: `next_post_seq >= COALESCE(MAX(post_seq), 0)` và `next_event_seq >= COALESCE(MAX(event_seq), 0)`; nếu lệch (chỉ xảy ra nếu restore thủ công), nâng counter lên bằng `MAX` để bảo toàn tính đơn điệu tăng.
   - Hydrate danh sách `active`/`paused` swarms, tạo `EventHub` broadcast channels, và khởi động lại `@monitor` watchdog dựa trên `members.last_active_at` kèm **15 giây startup grace period** (ngăn bắn bão `monitor.nudged` giả ngay sau restart).
   - Ghi atomic `daemon.json` mới.

> **Lưu ý durability:** `synchronous = NORMAL` trong chế độ WAL an toàn hoàn toàn trước crash ứng dụng / `SIGKILL` / `TerminateProcess`. Nếu môi trường cần đảm bảo bền vững cả khi mất điện phần cứng đột ngột (power loss), người dùng đặt `T3_SWARM_SQLITE_SYNC=FULL`.

#### Ma trận xử lý `in_flight` request khi daemon chết giữa chừng

| Loại request đang bay (`in_flight`) | Trạng thái có thể xảy ra ở DB | Chiến lược xử lý của proxy / client |
| --- | --- | --- |
| Read-only MCP tool (`swarm_get`, `swarm_list`, `swarm_status`, `swarm_board_read`, `swarm_task_list`, `swarm_task_ready`) & HTTP `GET` | Không thay đổi trạng thái | Proxy tự phát hiện daemon mới, replay `initialize` + `notifications/initialized` ngầm, **retry đúng 1 lần** trong suốt |
| `swarm_post` có `idempotency_key` (hoặc header `X-Idempotency-Key` do proxy/caller cung cấp) | Có thể đã commit hoặc chưa | Safe retry: nếu đã commit, unique partial index `idx_board_posts_idempotency` trả lại đúng `BoardPost` đã tạo trước đó (không tạo post trùng, không tăng `post_seq` thêm) |
| `swarm_task_dep` (`add` / `remove`) | Naturally idempotent | Safe retry: `add` cạnh đã tồn tại hoặc `remove` cạnh đã mất trả trạng thái hiện tại thành công |
| Mutation không có idempotency key (`swarm_init`, `swarm_task_create`, `swarm_add_member`, `swarm_task_update`, `swarm_control`, v.v.) | **Không chắc chắn** đã commit hay chưa | Proxy **KHÔNG** tự động retry mù; trả lỗi JSON-RPC `-32001` (`DAEMON_RECONNECTED_UNCERTAIN_COMMIT`) để agent kiểm tra lại bằng `swarm_get`/`swarm_status`/`swarm_task_list` trước khi quyết định gửi lại |
| WebSocket `/api/v1/swarms/:id/ws` | Mất kết nối giữa stream | UI client backoff reconnect kèm `?since_seq=<last_applied_event_seq>`; server gửi bù toàn bộ event `> since_seq` từ SQLite rồi nối vào live broadcast |
| `Mcp-Session-Id` cũ (`404 Not Found`) | Session ephemeral trong RAM biến mất sau restart | Proxy phát lại cặp `initialize` + `notifications/initialized` đã cache để nhận `Mcp-Session-Id` mới rồi xử lý tiếp theo 4 dòng trên |

---

## 6. Checklist Kiểm chứng Đồng bộ Hợp đồng (`00-conventions.md`)

- **3 crates:** `t3-swarm-core`, `t3-swarm-server`, `t3-swarm-cli` (Rust Edition `2024`, `rust-version = "1.99"`).
- **Binary & Runtime Home:** `t3-swarm` (`t3-swarm.exe`), `T3_SWARM_HOME`, `swarm.db` (+ `-wal`, `-shm`), `daemon.lock`, `daemon.json` (`pid`, `port`, `token`, `started_at`, `version`).
- **Network & Routes:** bind `127.0.0.1`, port `4731` (`T3_SWARM_PORT`) fallback `0`; đầy đủ `POST/GET/DELETE /mcp`, `GET /`, `GET /swarm/:swarm_id`, `GET /healthz`, `GET /api/v1/swarms`, `GET /api/v1/swarms/:id/snapshot`, `GET /api/v1/swarms/:id/events?since_seq=<n>`, `POST /api/v1/swarms/:id/control`, `GET /api/v1/swarms/:id/inline-html`, `WS /api/v1/swarms/:id/ws?since_seq=<n>` (+ private CLI route `POST /_internal/shutdown` tách biệt rõ).
- **7 bảng SQLite DDL (`0001_init.sql`):** `kv_meta`, `swarms`, `members`, `tasks`, `task_dependencies`, `board_posts`, `events`.
- **6 canonical enums:** `SwarmStatus`, `MemberRole`, `MemberState`, `WorkspaceMode`, `PostKind`, `TaskStatus`.
- **17 `EventType` strings (khớp từng ký tự trong cả SQL `CHECK` và Rust `enum EventType`):** `swarm.created`, `swarm.updated`, `swarm.paused`, `swarm.resumed`, `swarm.closed`, `member.added`, `member.updated`, `member.state_changed`, `member.model_switched`, `member.killed`, `board.posted`, `task.created`, `task.updated`, `task.dep_added`, `task.dep_removed`, `monitor.nudged`, `budget.exceeded`.
- **URIs:** `ui://t3-swarm/dashboard` (`text/html;profile=mcp-app`), `swarm://list`, `swarm://<swarm_id>/snapshot`.
