# `t3-swarm` — Tích hợp T3 Code & Giao thức `skill/SKILL.md` (`03-t3-integration-and-skill.md`)

> Tài liệu này đặc tả tầng tích hợp giữa `t3-swarm` và **T3 Code** theo triết lý **zero core coupling** (không fork hay chỉnh sửa mã nguồn lõi T3 Code), tuân thủ 100% hợp đồng chung tại [00-conventions.md](file:///C:/Users/nguye/.t3/scratch/2026-12-28-cach-che-do-swarm-cua-9445138b/docs/spec/00-conventions.md).
>
> **Phạm vi:** Cài đặt end-to-end, điều phối multi-provider bằng tool gốc của T3 Code, cơ chế Wake-on-`@mention` (Mode A & Mode B), quy trình Git Worktree + `@verifier` handoff kèm anti-ping-pong budget, bộ máy `@monitor` stall-detection bằng Rust (`tokio::time::interval`), giao thức Quota-pause & Hot model-switching, và bản mẫu `skill/SKILL.md` dùng được ngay.

---

## 1. Tổng quan & Biên giới Tích hợp Zero Core Coupling

Kiến trúc `t3-swarm` tách biệt rõ 3 lớp để không tạo phụ thuộc cứng vào nội bộ T3 Code:

| Lớp | Thành phần | Trách nhiệm chính |
| --- | --- | --- |
| **Execution Plane** | T3 Code (orchestrator & runtime gốc) | Khám phá provider/model (`orchestrator_capabilities`), tạo child agent & git worktree (`delegate_task`), gửi/nhận tin nhắn giữa thread (`t3_thread_send`, `t3_thread_read`, `task_cancel`), hiển thị UI (`preview_open`, `McpAppFrame`, `html_render`). |
| **State & Coordination Plane** | `t3-swarm` (`t3-swarm-core`, `t3-swarm-server`, `t3-swarm-cli`) | Nguồn sự thật bền vững trên SQLite WAL (`swarm.db`), 17 MCP tools qua `rmcp`, `@mention` parser & `wake_targets`, DAG cycle detection, anti-ping-pong budget guard, bộ máy `@monitor` (`tokio`), optional wake bridge (Phase 2), HTTP/WS API và embedded Dashboard UI (`ui/`). |
| **Protocol Glue** | `skill/SKILL.md` | Hướng dẫn hành vi `/swarm` cho Coordinator, Worker, `@verifier`, và `@monitor` chạy trên mọi provider pass-through (Claude, Codex, Antigravity, ...). |

### 1.1 Sơ đồ Kiến trúc Tích hợp Tổng thể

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

### 1.2 Bảng Ánh xạ 17 MCP Tools Chuẩn với Luồng Tích hợp T3 Code

Toàn bộ tài liệu và `skill/SKILL.md` chỉ sử dụng **đúng 17 MCP tools** theo hợp đồng `00-conventions.md` (không có tool phụ hoặc alias):

| Nhóm | MCP Tool | Vai trò trong luồng T3 Code |
| --- | --- | --- |
| Lifecycle (5) | `swarm_init` | Khởi tạo swarm mới (`swm_<12-char-lowercase-alnum>`), ghi `swarm.created`, mở phiên điều phối |
| | `swarm_update` | Cập nhật tiêu đề, mô tả, metadata/config (bao gồm ngưỡng timeout/backoff hoặc chế độ wake) |
| | `swarm_get` | Lấy metadata & tóm tắt swarm để dựng context rehydration khi chuyển model hoặc resume |
| | `swarm_list` | Liệt kê các swarm hiện có (tương ứng resource `swarm://list`) |
| | `swarm_control` | Chuyển trạng thái swarm: pause / resume / complete / close (phát `swarm.paused`, `swarm.resumed`, `swarm.closed`) |
| Members (4) | `swarm_add_member` | Đăng ký `member_id` (`mem_<12-char-lowercase-alnum>`), `name`, `role`, `provider`, `model`, `workspace_mode` trước `delegate_task` |
| | `swarm_update_member` | Gắn `t3_thread_id`/`t3_task_id`, cập nhật `state` (`active`/`waiting`/`paused_quota`), hoặc hot model-switch (`provider`/`model`) |
| | `swarm_kill_member` | Đánh dấu `killed` kèm guard bắt buộc `worktree_landed: true` (hoặc `discard_worktree: true` có lý do) |
| | `swarm_status` | Đọc trạng thái toàn đội, phát hiện member `waiting`, `paused_quota`, `task_id` đang chạy |
| Shared Board (2) | `swarm_post` | Đăng bài (`brief`/`update`/`question`/`review`/`verdict`/`alert`/`user`/`system`), parse `@mention`, trả `post_seq` + `wake_targets` |
| | `swarm_board_read` | Đọc tăng dần theo `since_seq` để gom nhóm (coalesce) context trước khi gọi `t3_thread_send` |
| Task List & DAG (5) | `swarm_task_create` | Tạo task `tsk_<short>` trong DAG, gán tiêu chí nghiệm thu & assignee |
| | `swarm_task_update` | Chuyển `TaskStatus` (`pending`/`in_progress`/`in_review`/`blocked`/`done`/`cancelled`), gắn branch/SHA/verdict |
| | `swarm_task_list` | Xem danh sách task & trạng thái review hiện tại |
| | `swarm_task_dep` | Thêm/xóa phụ thuộc DAG (kiểm tra chu trình Kahn/DFS, phát `task.dep_added` / `task.dep_removed`) |
| | `swarm_task_ready` | Truy vấn các task `pending` đã thỏa mọi dependency để giao ngay cho worker rảnh |
| UI / MCP App (1) | `swarm_open_ui` | Trả metadata gắn `_meta.ui.resourceUri = "ui://t3-swarm/dashboard"` cùng `dashboard_url` và `inline_html_url` |

### 1.3 Danh mục Đầy đủ 17 `EventType` Chuẩn (JSON `snake_case`)

Mọi tích hợp REST/WS, `@monitor`, Replay và Wake Bridge đều phát/tiêu thụ đúng 17 giá trị `EventType`:

| # | `EventType` | Khi phát sinh trong tích hợp T3 Code |
| --- | --- | --- |
| 1 | `swarm.created` | `swarm_init` tạo swarm mới |
| 2 | `swarm.updated` | `swarm_update` thay đổi cấu hình/mô tả swarm |
| 3 | `swarm.paused` | `swarm_control` hoặc UI `POST /api/v1/swarms/:id/control` tạm dừng swarm |
| 4 | `swarm.resumed` | Tiếp tục swarm từ trạng thái `paused` |
| 5 | `swarm.closed` | Đóng swarm (`closed`) sau khi đã hoàn tất/hủy hết task và land worktree |
| 6 | `member.added` | `swarm_add_member` đăng ký Coordinator/Worker/`@verifier`/`@monitor` |
| 7 | `member.updated` | `swarm_update_member` cập nhật `t3_thread_id`, `t3_task_id`, `worktree_path`, `branch` |
| 8 | `member.state_changed` | Chuyển `MemberState` (`active` ↔ `waiting` ↔ `paused_quota`) |
| 9 | `member.model_switched` | Hot model-switch qua `swarm_update_member` đổi `provider`/`model`/`options` |
| 10 | `member.killed` | `swarm_kill_member` kết thúc member sau khi qua guard `worktree_landed` |
| 11 | `board.posted` | `swarm_post` hoặc user post qua `POST /api/v1/swarms/:id/control` |
| 12 | `task.created` | `swarm_task_create` thêm node task mới vào DAG |
| 13 | `task.updated` | `swarm_task_update` đổi `TaskStatus`, assignee, metadata branch/verdict |
| 14 | `task.dep_added` | `swarm_task_dep` thêm cạnh phụ thuộc DAG hợp lệ |
| 15 | `task.dep_removed` | `swarm_task_dep` gỡ cạnh phụ thuộc DAG |
| 16 | `monitor.nudged` | Bộ máy `@monitor` (`tokio`) phát nudge theo exponential backoff |
| 17 | `budget.exceeded` | Vượt anti-ping-pong budget (3 vòng review) hoặc causal `wake_depth` limit |

---

## 2. Cài đặt & Thiết lập End-to-End trên T3 Code

### 2.1 Build, cài đặt binary `t3-swarm` & kiểm tra daemon

Yêu cầu toolchain: Rust Edition `2024` (`rustc 1.99+`), Node.js `24+`, và `pnpm`. Frontend tĩnh trong `ui/` phải được build **trước** khi biên dịch `t3-swarm-cli` để `rust-embed` nhúng `ui/dist/` vào binary duy nhất.

```bash
# 1. Build static UI bundle (ui/dist/)
pnpm --dir ui install --frozen-lockfile
pnpm --dir ui build

# 2. Build release binary (t3-swarm / t3-swarm.exe)
cargo build --release -p t3-swarm-cli
```

Cài binary vào thư mục nằm trong `PATH`:

- **Windows (PowerShell):**
  ```powershell
  $dest = "$env:LOCALAPPDATA\Programs\t3-swarm"
  New-Item -ItemType Directory -Force -Path $dest | Out-Null
  Copy-Item -Force ".\target\release\t3-swarm.exe" "$dest\t3-swarm.exe"
  # Đảm bảo $dest có trong User PATH (chỉ cần chạy 1 lần)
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

Cơ chế **Auto-Daemon & Runtime Discovery** tại `T3_SWARM_HOME` (mặc định Windows `%LOCALAPPDATA%\t3-swarm\`, macOS/Linux `$XDG_DATA_HOME/t3-swarm/` hoặc `~/.local/share/t3-swarm/`):

1. Khi bất kỳ client nào chạy `t3-swarm mcp`, CLI giành OS advisory lock trên `daemon.lock`.
2. Nếu chưa có daemon sống, nó tự spawn nền `t3-swarm serve` trên `127.0.0.1:4731` (override bằng `T3_SWARM_PORT`; nếu port `4731` đang bị chiếm bởi tiến trình khác thì fallback sang ephemeral port `0`).
3. Daemon mở `swarm.db` (`journal_mode = WAL`, `synchronous = NORMAL`, `busy_timeout = 5000`, `foreign_keys = ON`) và ghi atomic file `daemon.json`:
   ```json
   {
     "pid": 12345,
     "port": 4731,
     "token": "<32-byte-hex-random-token>",
     "started_at": "2026-12-28T15:20:00Z",
     "version": "1.0.0"
   }
   ```
4. Proxy `t3-swarm mcp` chuyển tiếp JSON-RPC từ `stdio` sang `POST /mcp` kèm header `Authorization: Bearer <token>` đọc từ `daemon.json`.

Kiểm tra tình trạng sau cài đặt:

```bash
t3-swarm status
# hoặc gọi trực tiếp loopback health endpoint
curl -fsS http://127.0.0.1:4731/healthz
```

---

### 2.2 Đăng ký MCP Server trên T3 Code

T3 Code hỗ trợ quản lý MCP server bằng công cụ gốc `t3_mcp_server_update` (chỉ agent live `default` / `full-access` được phép gọi) hoặc cấu hình thủ công tại `Settings → Tools`. **Tuyệt đối không sửa tay file `settings.json` nội bộ của T3 Code.**

#### Chế độ A (Khuyến nghị mặc định) — `stdio` auto-daemon proxy (`t3-swarm mcp`)

Chế độ này không cần bật sẵn daemon, không phải quản lý bearer token thủ công, và tự sống sót qua mọi lần đổi port ephemeral.

**Gọi `t3_mcp_server_update` (áp dụng toàn môi trường):**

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

> **Lưu ý:**
> - Nếu muốn chỉ bật cho **một project cụ thể**, truyền thêm `"projectId": "<project_id>"` (hoặc dùng `"server": { "enabled": true }` với `projectId` để bật lại server cấp environment).
> - Trên Windows nếu `t3-swarm.exe` chưa có trong `PATH` của tiến trình T3 Code, thay `command` bằng đường dẫn tuyệt đối (ví dụ `C:\\Users\\<user>\\AppData\\Local\\Programs\\t3-swarm\\t3-swarm.exe`).
> - Chỉ truyền `T3_SWARM_HOME` / `T3_SWARM_PORT` trong `env` nếu muốn override đường dẫn hoặc port mặc định; nếu không có biến môi trường `T3_SWARM_HOME`, có thể bỏ hẳn khóa `env`.

**Thao tác tương đương qua UI `Settings → Tools`:**
1. Mở **Settings → Tools → MCP Servers → Add Server**.
2. Điền **Name:** `t3-swarm`.
3. Chọn Transport: **stdio**.
4. Điền **Command:** `t3-swarm`, **Args:** `mcp`.
5. Bật công tắc **Enabled**, lưu và kiểm tra danh sách hiện đủ **17 tools** (`swarm_init` … `swarm_open_ui`).

#### Chế độ B (Tùy chọn) — Streamable HTTP (`/mcp`)

Phù hợp khi chạy `t3-swarm serve` như service cố định (ví dụ daemon dùng chung nhiều phiên headless hoặc remote tunnel qua SSH loopback forward).

1. Khởi chạy daemon trước:
   ```bash
   T3_SWARM_PORT=4731 t3-swarm serve
   ```
2. Đọc token từ `daemon.json` và cung cấp an toàn cho T3 Code thông qua biến môi trường `T3_SWARM_TOKEN` **hoặc** công cụ `request_secret` (KHÔNG hardcode token thẳng vào cấu hình/chat):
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
   Nếu lưu secret qua `request_secret`, thay chuỗi header bằng tham chiếu `{ "secretRef": "<id_tu_request_secret>", "prefix": "Bearer " }` (hoặc `{ "stored": true }` khi cập nhật trường khác mà giữ nguyên token cũ).
3. Nếu port `4731` bận khiến daemon fallback sang ephemeral port `0`, đọc trường `"port"` thực tế trong `daemon.json` và cập nhật lại `url` trong `t3_mcp_server_update` (vì lý do này, chế độ `stdio` auto-daemon proxy vẫn là mặc định khuyến nghị).

---

### 2.3 Cài đặt `skill/SKILL.md` cho các Provider Pass-Through

T3 Code pass-through trực tiếp quy ước skill/agent instructions của từng provider. Sao chép cùng một file nguồn `skill/SKILL.md` (mẫu hoàn chỉnh ở Mục 8) vào vị trí chuẩn của các provider mà người dùng kích hoạt:

| Provider / Runtime | Project-level (khuyến nghị cho repo nhóm) | User-level (dùng chung mọi repo) |
| --- | --- | --- |
| **Chuẩn chung / Antigravity** | `.agents/skills/swarm/SKILL.md` | `~/.gemini/antigravity/skills/swarm/SKILL.md` *(hoặc thư mục global skills do Antigravity cấu hình)* |
| **Claude Code** | `.claude/skills/swarm/SKILL.md` | `~/.claude/skills/swarm/SKILL.md` |
| **OpenAI Codex** | `.codex/skills/swarm/SKILL.md` | `~/.codex/skills/swarm/SKILL.md` |

**Script cài/đồng bộ nhanh trên Windows (PowerShell):**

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

**Script cài/đồng bộ nhanh trên macOS / Linux (Bash):**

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

> **Gợi ý:** Khi spawn child thread qua `delegate_task`, child **không** nhận lịch sử parent và có thể chạy ở provider khác; do đó Coordinator vẫn phải nhúng phần hướng dẫn ngắn (role, `swarm_id`, `member.name`, đường dẫn skill hoặc rule cốt lõi) ngay trong `task` prompt thay vì giả định child tự nạp `/swarm`.

---

### 2.4 Mở Dashboard trên 3 Bề mặt của T3 Code

`t3-swarm` cung cấp ba bề mặt hiển thị dùng chung dữ liệu từ daemon cục bộ (`04-ui-and-graph-spec.md` đặc tả chi tiết giao diện):

#### Bề mặt 1 — Preview Panel (realtime đầy đủ, khuyến nghị khi giám sát phiên dài)

1. Gọi `swarm_open_ui({ "swarm_id": "<swm_...>" })` (hoặc đọc `daemon.json`) để lấy đúng `port` thực tế và `dashboard_url` (mặc định `http://127.0.0.1:4731/swarm/<swarm_id>`).
2. Gọi `preview_status` kiểm tra tab hiện có của thread.
3. Gọi `preview_open` dùng `target` kiểu `environment-port` (hoặc `url` tuyệt đối loopback):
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
   Trang được phục vụ trực tiếp từ embedded UI (`rust-embed`) và mở `WS /api/v1/swarms/:id/ws?since_seq=<n>` để stream live.
4. **Ràng buộc hành vi:** Chỉ gọi `preview_open` khi người dùng yêu cầu mở/xem dashboard hoặc khởi tạo `/swarm` interactive session; không tự mở tab browser để kiểm tra lại edit thông thường.

#### Bề mặt 2 — MCP App (`McpAppFrame`, chuẩn SEP-1865)

Tool `swarm_open_ui` gắn metadata `_meta.ui.resourceUri = "ui://t3-swarm/dashboard"` (MIME type `text/html;profile=mcp-app`):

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

Host T3 Code hỗ trợ `io.modelcontextprotocol/ui` sẽ đọc tài nguyên `ui://t3-swarm/dashboard`, render thẳng bảng điều khiển tương tác trong `McpAppFrame` ngay trong thread, và trao đổi qua RPC/host bridge. Host chưa bật MCP App sẽ rơi về đọc JSON text fallback chứa `dashboard_url` và `inline_html_url`.

#### Bề mặt 3 — Fallback tĩnh `html_render` (inline snapshot)

Khi host không hỗ trợ `McpAppFrame` và không muốn mở tab Preview Panel (hoặc cần nhúng báo cáo trạng thái cuối phiên vào hội thoại):

1. Fetch HTML tĩnh tự chứa từ daemon:
   ```bash
   curl -fsS "http://127.0.0.1:4731/api/v1/swarms/swm_01j9a2b3c4d5/inline-html" -o /tmp/swarm-snapshot.html
   ```
   Yêu cầu bắt buộc đối với output của `GET /api/v1/swarms/:id/inline-html`:
   - Self-contained (inline `<style>`/`<script>`, dung lượng **≤ 512 KB**).
   - **Không** đặt `background` trên `html`, `body`, hay outer wrapper; **không** dùng `vh` hoặc `height: 100%` trên `html`/`body`.
   - Sử dụng CSS variables của T3 theme: `--background`, `--foreground`, `--card`, `--border`, `--primary`, `--success`, `--warning`, `--destructive`, `--radius`, `--font-sans`, `--font-mono`.
   - Bọc bảng rộng trong `overflow-x: auto`; cho chart chiều cao pixel cố định.
2. Gọi `html_preview({ "path": "/tmp/swarm-snapshot.html", "width": 728 })` để nhận `{ contentHeight }` và kiểm tra console không lỗi.
3. Gọi `html_render({ "path": "/tmp/swarm-snapshot.html", "title": "Swarm swm_01j9a2b3c4d5", "height": clamp(contentHeight, 80, 2000) })` để hiển thị inline trong thread.

---

## 3. Giao thức Điều phối Multi-Provider bằng Tool Gốc của T3 Code

### 3.1 Khám phá provider & model với `orchestrator_capabilities`

Coordinator gọi `orchestrator_capabilities` **đúng 1 lần đầu thread** trước khi gọi `delegate_task` lần đầu tiên (chỉ gọi lại khi gặp lỗi target không hợp lệ hoặc người dùng đổi provider).

Chiến lược chọn `target` đa provider (cross-provider orchestration):

| Vai trò (`MemberRole`) | Chiến lược model khuyến nghị | Mục tiêu |
| --- | --- | --- |
| `coordinator` | Model lập kế hoạch mạnh nhất phiên hiện tại (thường chính thread gốc) | Chia DAG, gom wake, merge/land worktree, ra quyết định kiến trúc |
| `worker` (`implementation` / `test`) | Model coding nhanh/tiết kiệm chi phí (ví dụ flash/fast tier hoặc coding specialist) | Song song hóa nhiều worktree, tối ưu tốc độ & quota |
| `worker` (`research` / `design`) | Model context dài hoặc mạnh suy luận | Khảo sát codebase, thiết kế contract |
| `verifier` (`review`) | **Provider hoặc model khác họ** với worker đã viết code | Review chéo độc lập, giảm blind-spot đồng nhất giữa tác giả và người duyệt |
| `monitor` | Chạy native zero-token trong Rust (`t3-swarm-server`); chỉ spawn agent phụ nếu cần phân tích sâu | Theo dõi treo không tốn token nền |

> **Quy tắc cứng:** Nếu provider/model người dùng yêu cầu **không có** trong kết quả `orchestrator_capabilities`, Coordinator phải báo rõ cho người dùng và dừng lại hỏi — **không** tự ý đổi sang model khác hoặc rơi về CLI ngoài mà chưa được phép.

### 3.2 Two-Phase Member Spawn với `delegate_task`

Mỗi thành viên worker hoặc `@verifier` luôn được tạo qua 2 pha nguyên tử về mặt logic để tránh orphan thread/member:

1. **Pha 1 — Đăng ký vào `t3-swarm`:** Gọi `swarm_add_member` với `swarm_id`, `name` (khớp regex `^[a-z0-9][a-z0-9_-]{0,23}$`, cấm `all` và `system`, `coordinator` dành riêng cho role `coordinator`, pool dùng `<base>-1`..`<base>-k` ≤ 24 ký tự), `role`, `provider`, `model`, `workspace_mode` (`"shared"` hoặc `"worktree"`). Nhận về `member_id` (`mem_<12-char-lowercase-alnum>`).
2. **Pha 2 — Khởi chạy child agent qua `delegate_task`:**
   ```json
   {
     "title": "backend-1: implement auth middleware",
     "role": "implementation",
     "isolation": "worktree",
     "mode": "async",
     "clientRequestId": "swm_01j9a2b3c4d5-backend-1-spawn-1",
     "target": {
       "providerInstanceId": "<id_tu_orchestrator_capabilities>",
       "driverKind": "<driver_kind>",
       "model": "<model_id>",
       "options": {}
     },
     "task": "<Worker Brief đầy đủ - xem mẫu tại Mục 8>"
   }
   ```
   - Mapping vai trò: `swarm worker` → `role: "implementation" | "research" | "design" | "test" | "general"`, `@verifier` → `role: "review"`.
   - `isolation` **bắt buộc** khớp `workspace_mode` của member (`"shared"` ↔ `"shared"`, `"worktree"` ↔ `"worktree"`).
   - **Không** dùng `t3_thread_launch` để tạo worker/verifier (chỉ tạo top-level thread khi chính người dùng yêu cầu).
   - **Không** viết lệnh `git worktree add` thủ công vào prompt child — để T3 Code tự quản lý checkout của `isolation: "worktree"`.
   - **Không** đặt secret/token vào trường `task`.
3. **Pha 3 — Bind ID:** Ngay khi `delegate_task` trả về `taskId` (và `childThreadId` nếu có trong payload trả về), gọi `swarm_update_member` để lưu `t3_task_id`, `t3_thread_id`, và `state: "active"`.

### 3.3 Điều khiển thread bằng `t3_thread_send`, `t3_thread_read` và `task_cancel`

#### Bảng hành vi `t3_thread_send`

| `mode` | Hành vi trên thread đích | Khi nào dùng trong `t3-swarm` |
| --- | --- | --- |
| `"auto"` *(mặc định)* | Khởi động nếu thread đang idle, `steer` nếu đang chạy turn, hoặc xếp hàng nếu không steer được | Wake-on-`@mention` (Mode A & Mode B), gửi batch `@mention` gom nhóm |
| `"steer"` | Chèn tin nhắn đọc giữa các lần gọi tool của turn đang chạy | Cảnh báo khẩn cấp từ người dùng (`kind: "user"`), yêu cầu dừng hướng sai ngay |
| `"queue"` | Tạo turn mới sau khi turn hiện tại hoàn tất (kèm `freshContext: true` được phép để reset context) | Giao task kế tiếp, hot-reset session cùng model |
| `"restart"` | Ngắt turn hiện tại và chạy lại từ đầu với prompt mới | Khôi phục ngoại lệ khi turn treo/sai hoàn toàn sau khi đã đọc `t3_thread_read` |

> **Lưu ý quan trọng về `taskId`:** Gửi `t3_thread_send` tới một finished child thread sẽ **tạo một delegated task mới** và trả về `taskId` mới. Coordinator **bắt buộc** cập nhật lại `t3_task_id` qua `swarm_update_member` để `task_cancel` sau này nhắm đúng run đang sống. Luôn truyền `clientRequestId` tất định (deterministic) để an toàn khi retry.

#### `t3_thread_read` — Chỉ dùng để chẩn đoán ngoại lệ
- **Cấm** gọi `t3_thread_read` hoặc `task_status` theo vòng lặp polling định kỳ; hệ thống T3 Code tự đánh thức Coordinator khi delegate hoàn tất.
- Chỉ gọi `t3_thread_read({ "threadId": "<id>", "view": "messages" | "activity", "limit": 20 })` khi:
  - `@monitor` báo task `in_progress` quá timeout.
  - Cần xác minh lỗi quota/rate-limit từ output cuối của worker.
  - Điều tra conflict hoặc diff không rõ ràng sau khi worker thoát bất thường.

#### `task_cancel` — Hủy delegate an toàn
- Dùng `task_cancel({ "taskId": "<t3_task_id>", "reason": "..." })` để dừng toàn bộ lượt đang chạy/đang xếp hàng và PR watch của một delegate.
- **Tuyệt đối cấm** dùng `t3_thread_interrupt` trên `childThreadId` của một delegate.

### 3.4 Sơ đồ Sequence: Multi-Provider Orchestration

```mermaid
sequenceDiagram
    actor User
    participant Coord as Coordinator
    participant T3 as T3 Code Runtime
    participant Swarm as t3-swarm Daemon
    participant W1 as backend-1 (Provider A)
    participant V1 as verifier (Provider B)

    User->>Coord: /swarm "Triển khai tính năng X"
    Coord->>T3: orchestrator_capabilities()
    T3-->>Coord: Danh sách provider/model/options hợp lệ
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
    W1-->>T3: Kết thúc turn
    T3-->>Coord: Delegate completion wake (backend-1)
    Coord->>Swarm: swarm_board_read(since_seq)
    Coord->>T3: t3_thread_send(childThreadId_2, mode: "auto", wake brief)
    T3-->>Coord: taskId_3
    Coord->>Swarm: swarm_update_member(verifier, t3_task_id: taskId_3, state: "active")
    V1->>Swarm: swarm_post(kind: "verdict", "VERDICT: PASS @coordinator")
    V1-->>T3: Kết thúc turn
    T3-->>Coord: Delegate completion wake (verifier)
```

---

## 4. Thiết kế Cơ chế Wake-on-`@mention` (Mode A & Mode B)

### 4.1 Quy tắc Parse `@mention` trong `t3-swarm-core`

Khi nhận `swarm_post`, `t3-swarm-core` thực hiện parse tất định trước khi commit transaction SQLite:

1. **Làm sạch vùng bỏ qua:** Loại bỏ fenced code blocks (`` ```...``` `` / `` ````...```` ``), inline code (`` `...` ``), và mẫu email (`[a-zA-Z0-9._%+-]+@[a-zA-Z0-9.-]+`).
2. **Regex trích xuất:** Quét token-boundary với `(?<![a-zA-Z0-9._%+-])@([a-z0-9][a-z0-9_-]{0,23})(?![a-zA-Z0-9_-])`.
3. **Mở rộng & lọc:**
   - `@all`: mở rộng thành mọi member của swarm **trừ** tác giả bài viết, member có `state` là `paused_quota` hoặc `killed`.
   - `@system`: bỏ qua (không có thread thực thi).
   - Loại bỏ self-mention (`target == author.name`).
   - Ghi nhận mọi mention hợp lệ vào `mentions[]` của post, và **chỉ đưa vào `wake_targets[]`** những member còn đủ điều kiện nhận wake (`state` là `active` hoặc `waiting`, và chưa bị suppress bởi anti-ping-pong budget / pause swarm).
4. **Cấu trúc trả về trong `swarm_post`:**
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

### 4.2 Mode A — Coordinator-Driven Wake (Mặc định MVP, Zero Core Coupling)

Mode A hoạt động 100% qua các tool gốc hiện có của T3 Code mà không cần bất kỳ hook nội bộ hay tiến trình ngoài nào:

1. **Worker đăng bài & nhường lượt:**
   - Gọi `swarm_post` có `@verifier` (hoặc `@<worker>`, `@coordinator`, `@all`).
   - Nếu không còn việc độc lập, gọi `swarm_update_member(state: "waiting")` rồi kết thúc turn với một dòng tóm tắt ngắn chứa `post_seq` và `wake_targets`.
2. **T3 Code tự đánh thức Coordinator:**
   - Vì worker chạy dưới `delegate_task`, khi worker kết thúc turn, T3 Code tự gửi delegate completion event cho Coordinator (không polling).
3. **Coordinator gom nhóm (coalesce) & chuyển tiếp wake:**
   - Gọi `swarm_board_read({ "swarm_id": "...", "since_seq": last_dispatched_seq })`.
   - Gom tất cả bài mới có `wake_targets` trỏ tới cùng một member thành **1 tin nhắn duy nhất** (mẫu Wake Message ở Mục 8).
   - Bỏ qua member đang `paused_quota` hoặc `killed`.
   - Cập nhật `swarm_update_member(target, state: "active")`, gọi `t3_thread_send(t3_thread_id, mode: "auto", message, clientRequestId)`.
   - Cập nhật lại `t3_task_id` mới nếu `t3_thread_send` trả về `taskId` mới.
   - Ghi nhớ `last_dispatched_seq` = `post_seq` lớn nhất đã xử lý.
4. **Xử lý bài đăng từ người dùng trên Dashboard UI (`kind: "user"`):**
   - Trong Mode A thuần túy, bài `user` gửi qua `POST /api/v1/swarms/:id/control` được lưu vào SQLite (`event_seq` tăng, phát `board.posted`) và hiển thị trạng thái `pending_dispatch` trên UI.
   - Khi Coordinator hoàn tất turn kế tiếp (hoặc được người dùng ping một câu trong thread Coordinator), Coordinator đọc `swarm_board_read(since_seq)` và dispatch tất cả bài `user` còn tồn đọng bằng `t3_thread_send(..., mode: "steer" | "auto")`.

```mermaid
sequenceDiagram
    participant W1 as backend-1
    participant Swarm as t3-swarm Daemon
    participant T3 as T3 Code (Delegate Event)
    participant Coord as Coordinator
    participant V1 as verifier

    W1->>Swarm: swarm_post(kind: "review", "@verifier kiểm tra tsk_02")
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
    T3->>V1: Bắt đầu / steer lượt review
```

---

### 4.3 Mode B — Direct Wake Bridge (Tùy chọn Phase 2)

Mode B cho phép daemon `t3-swarm-server` tự đẩy wake trực tiếp xuống T3 Code ngay cả khi Coordinator đang idle hoặc khi người dùng đăng `kind: "user"` trên Dashboard UI. Chế độ này mặc định **tắt** (`T3_SWARM_WAKE_MODE=coordinator`); bật bằng `T3_SWARM_WAKE_MODE=bridge`.

#### Các Adapter cắm được qua trait `WakeBridge`

| Adapter | Khi dùng | Cơ chế |
| --- | --- | --- |
| `NoopWakeBridge` | Mode A mặc định | Không gọi ra ngoài; mọi wake chờ Coordinator đọc qua delegate completion |
| `T3AcpCliWakeBridge` | Host T3 Code cấp biến ACP fallback | Gọi `t3_thread_send` qua CLI: Windows pipe JSON qua stdin vào `$env:T3_ACP_MCP_CALL t3_thread_send -` (escape Unicode `\uXXXX`); POSIX gọi `ELECTRON_RUN_AS_NODE=1 "$T3_ACP_MCP_NODE" ${T3_ACP_MCP_ENTRYPOINT:+"$T3_ACP_MCP_ENTRYPOINT"} acp-mcp-call t3_thread_send '<json>'` |
| `LocalRpcWakeBridge` | Tích hợp nâng cao khi T3 mở local HTTP/IPC hook | Gửi signed JSON-RPC loopback tới `T3_SWARM_WAKE_RPC_URL` kèm bearer token từ env/secret |

#### 5 Lớp Bảo vệ Bắt buộc (Strict Loop Guards)

1. **Debounce / Coalesce Window (`2000ms` mặc định):** Nhiều bài mention liên tiếp cùng một member trong cửa sổ 2 giây được gộp thành đúng 1 lệnh `t3_thread_send` liệt kê dải `[from_seq..to_seq]`.
2. **State & Swarm Suppression:**
   - Bỏ qua hoàn toàn nếu `SwarmStatus != active`.
   - Bỏ qua hoàn toàn nếu `MemberState` là `paused_quota` hoặc `killed`.
   - Nếu member đang `active`, **không** spam `steer` với bài `update`/`review` thường (đẩy vào hàng chờ `queue` hoặc chờ chuyển `waiting`); chỉ được `steer` ngay cho `kind: "user"` hoặc `kind: "alert"` mức khẩn cấp.
3. **Cooldown & Rate Limit:**
   - Cooldown tối thiểu **15 giây** giữa hai lần wake liên tiếp vào cùng một `member_id` (ngoại trừ `kind: "user"`).
   - Giới hạn tối đa **10 lần wake / phút / swarm**.
4. **Causal `wake_depth` Limit & Anti-Ping-Pong:**
   - Mỗi chuỗi wake kế thừa `wake_depth` (bắt đầu từ `0` khi phát sinh từ `user` hoặc `coordinator` khởi tạo).
   - Khi `wake_depth >= 6` (cấu hình được) hoặc chạm anti-ping-pong budget 3 vòng review: chặn wake tự động giữa worker ↔ verifier, phát `EventType::BudgetExceeded` (`budget.exceeded`), và chuyển duy nhất 1 `alert` lên `@coordinator`.
5. **Idempotency & Circuit Breaker:**
   - `clientRequestId = "wake:{swarm_id}:{member_id}:{from_seq}-{to_seq}"` ngăn double-send khi retry.
   - Sau **3 lần gọi adapter thất bại liên tiếp**, circuit breaker chuyển sang `OPEN` trong 60 giây, tự fallback về Mode A, và đăng bài `kind: "alert"` lên board để Coordinator biết.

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

/// Escape toàn bộ ký tự non-ASCII thành \uXXXX để an toàn trên Windows pipe/PowerShell.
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

#### Sơ đồ Sequence: Mode B Direct Wake Bridge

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
    Note over Deb: Gom các post trong 2000ms
    Deb->>Guard: evaluate_guard(status, state, depth, cooldown, rate)
    alt Bị suppress (paused_quota / killed / cooldown)
        Guard-->>Swarm: Suppress (ghi log, không gửi)
    else Vượt wake_depth
        Guard-->>Swarm: Escalate -> emit budget.exceeded + alert @coordinator
    else Cho phép
        Guard-->>Bridge: Allow (clientRequestId)
        Bridge->>Target: T3_ACP_MCP_CALL t3_thread_send(mode: "auto")
        alt Thành công
            Target-->>Bridge: taskId mới
            Bridge-->>Swarm: cập nhật t3_task_id + reset breaker
        else Lỗi 3 lần liên tiếp
            Bridge-->>Swarm: Open circuit breaker (60s) + fallback Mode A + post alert
        end
    end
```

### 4.4 So sánh Mode A vs Mode B

| Tiêu chí | Mode A (Coordinator-driven, MVP) | Mode B (Direct Wake Bridge, Phase 2) |
| --- | --- | --- |
| Phụ thuộc T3 core / env nội bộ | **Zero** (chỉ dùng MCP tool công khai) | Cần `T3_ACP_MCP_CALL` / `T3_ACP_MCP_NODE` hoặc local RPC hook |
| Độ trễ wake worker → worker | Đợi worker kết thúc turn → Coordinator thức dậy gom nhóm | Near-realtime (~2s debounce) |
| User post từ Dashboard UI | Đợi Coordinator turn kế tiếp / user ping Coordinator | Đánh thức trực tiếp thread đích ngay lập tức |
| Rủi ro vòng lặp / spam token | Thấp (Coordinator kiểm soát trung tâm) | Trung bình — bắt buộc đủ 5 lớp `WakeGuard` + breaker |
| Fallback khi lỗi | Không cần | Tự rơi về Mode A khi circuit breaker `OPEN` |

---

## 5. Quy trình Git Worktree + `@verifier` Handoff & Anti-Ping-Pong Guard

### 5.1 Tiêu chí chọn `isolation: "shared"` vs `"worktree"`

| `WorkspaceMode` | Dùng cho | Ràng buộc |
| --- | --- | --- |
| `"shared"` | `@verifier` chỉ đọc/chạy test, worker `research`/`design`, hoặc 1 worker duy nhất không chạy song song với ai sửa cùng repo | Không để ≥ 2 worker `shared` cùng sửa file song song |
| `"worktree"` | Mọi worker sửa code/test song song (`implementation`, `test`) | T3 Code tạo checkout riêng từ parent commit; thay đổi chưa commit ở parent **không** được copy sang worktree |

### 5.2 Giao nộp từ Worker (`kind: "review"`)

Khi hoàn thành `tsk_<short>` trên `isolation: "worktree"`, worker có **2 hình thức giao nộp**:

1. **Cách chuẩn (Commit trên branch worktree — khuyến nghị):**
   - Chạy build/test cục bộ trên worktree.
   - Commit sạch thay đổi lên branch của worktree (không push nếu user chưa yêu cầu).
   - Gọi `swarm_task_update(task_id, status: "in_review", metadata: { branch, base_sha, head_sha, worktree_path })`.
   - Đăng `swarm_post(kind: "review")` mention `@verifier`, ghi rõ `branch`, `base_sha..head_sha`, `worktree_path`, file đã sửa, và kết quả lệnh test đã chạy.

2. **Cách dự phòng (Patch `git diff --binary` — bắt buộc khi `@verifier` không đọc trực tiếp commit chưa push hoặc chạy ở remote worktree khác):**
   ```bash
   # Đánh dấu file mới (nếu có file chưa commit) để xuất hiện trong diff
   git add -N .
   git diff --binary <base_sha> > /tmp/<task_id>.patch
   ```
   - Nếu patch **< 32 KB**: nhúng trực tiếp nội dung patch vào bài `swarm_post(kind: "review")`.
   - Nếu patch **≥ 32 KB**: lưu tại đường dẫn chia sẻ cục bộ (ví dụ trong thư mục scratch của repo hoặc `T3_SWARM_HOME/artifacts/<swarm_id>/<task_id>.patch`) và đăng đường dẫn + `sha256` + `git diff --stat <base_sha>` trong bài `review`.

### 5.3 Kiểm định độc lập bởi `@verifier` (`kind: "verdict"`)

1. `@verifier` đọc diff thực tế từ `base_sha..head_sha` (hoặc áp thử patch bằng `git apply --check` / inspect trên worktree tạm mà không sửa code nguồn của worker).
2. Chạy lại lệnh build/lint/test thực tế liên quan phạm vi thay đổi (không tin suông báo cáo của worker).
3. Đăng `swarm_post(kind: "verdict")` theo đúng cấu trúc chuẩn:
   - **Nếu đạt:** Bắt đầu bằng `VERDICT: PASS — <task_id>`, liệt kê lệnh đã chạy + kết quả, mention `@coordinator` để lên kế hoạch land/merge.
   - **Nếu chưa đạt:** Bắt đầu bằng `VERDICT: CHANGES_REQUESTED — <task_id> (round <n>/3)`, liệt kê rõ từng lỗi theo `file:line`, bước tái hiện, nguyên nhân, và điều kiện pass; mention `@<worker_name>`.

### 5.4 Anti-Ping-Pong Budget (Giới hạn 3 Vòng Review)

`t3-swarm-core` duy trì bộ đếm `review_round` bền vững trong SQLite theo khóa `(swarm_id, task_id, worker_member_id, verifier_member_id)`:

- Mỗi bài `kind: "verdict"` có `CHANGES_REQUESTED` tăng `review_round += 1`.
- **Vòng 1–2:** Cho phép phát `wake_targets` trả về `@<worker>` để sửa lỗi và nộp lại `kind: "review"`.
- **Vòng 3 vẫn `CHANGES_REQUESTED` (hoặc bất kỳ bài trả lại lần thứ 4):**
  1. `t3-swarm-core` **chặn** wake tự động trả về worker.
  2. Chuyển task sang `TaskStatus::Blocked`.
  3. Phát `EventType::BudgetExceeded` (`budget.exceeded`) với payload `{ task_id, worker, verifier, rounds: 3, max_rounds: 3 }`.
  4. Tự tạo bài `kind: "alert"` mention `@coordinator` (và chuyển `wake_targets` sang `@coordinator`) để con người hoặc Coordinator can thiệp: tách task, đổi model, tự sửa trực tiếp, hoặc yêu cầu người dùng chốt.

### 5.5 Quy tắc Bắt buộc Land/Merge trước khi `swarm_kill_member` (`worktree_landed: true` Guard)

Mọi worker có `workspace_mode: "worktree"` **không thể** bị kill nếu thay đổi chưa được tích hợp:

1. **Coordinator tích hợp code (land):** Merge/cherry-pick `head_sha` (hoặc áp `git diff --binary` patch) vào branch tích hợp chính, xử lý xung đột nếu có, chạy smoke test toàn bộ phạm vi liên quan.
2. **Đóng task:** Gọi `swarm_task_update(task_id, status: "done")` (hoặc `"cancelled"` nếu chủ động bỏ).
3. **Dừng delegate sống (nếu còn chạy):** Gọi `task_cancel(t3_task_id, reason)`.
4. **Kill member kèm xác nhận guard:**
   ```json
   {
     "swarm_id": "swm_01j9a2b3c4d5",
     "member_id": "mem_02k3m4n5p6q7",
     "worktree_landed": true,
     "reason": "Merged commit abc1234 into feat/auth and smoke tests passed"
   }
   ```
   - Nếu `workspace_mode == "worktree"` và **thiếu** `worktree_landed: true` (và cũng không truyền `discard_worktree: true` kèm `reason` tường minh khi cố ý hủy bỏ), server **bắt buộc từ chối** với mã lỗi `WORKTREE_NOT_LANDED` và giữ nguyên `MemberState`.
   - Khi hợp lệ, server đánh dấu `state: "killed"` và phát `EventType::MemberKilled` (`member.killed`).

### 5.6 Sơ đồ Sequence: Worktree → `@verifier` → Anti-Ping-Pong → Land → Kill

```mermaid
sequenceDiagram
    participant W1 as backend-1 (worktree)
    participant Swarm as t3-swarm Core
    participant V1 as verifier (shared)
    participant Coord as Coordinator

    W1->>W1: Sửa code + test + commit (hoặc git diff --binary)
    W1->>Swarm: swarm_task_update(tsk_02, in_review, branch, head_sha)
    W1->>Swarm: swarm_post(kind: "review", "@verifier ...")
    Coord->>V1: Wake verifier (Mode A / Mode B)
    V1->>V1: Kiểm tra diff + chạy test thực tế
    alt Round <= 2 & CHANGES_REQUESTED
        V1->>Swarm: swarm_post(kind: "verdict", "CHANGES_REQUESTED (round 1/3) @backend-1")
        Swarm-->>V1: review_round=1, wake_targets=[backend-1]
        Coord->>W1: Wake backend-1 sửa lỗi
    else Round == 3 & vẫn CHANGES_REQUESTED
        V1->>Swarm: swarm_post(kind: "verdict", "CHANGES_REQUESTED (round 3/3) @backend-1")
        Swarm->>Swarm: Chặn wake worker + task=blocked + emit budget.exceeded
        Swarm-->>Coord: alert @coordinator (cần can thiệp)
    else VERDICT: PASS
        V1->>Swarm: swarm_post(kind: "verdict", "VERDICT: PASS @coordinator")
        Coord->>Coord: Merge/cherry-pick/apply patch + smoke test
        Coord->>Swarm: swarm_task_update(tsk_02, done)
        Coord->>Swarm: swarm_kill_member(backend-1, worktree_landed: false)
        Swarm-->>Coord: ERROR WORKTREE_NOT_LANDED (guard chặn)
        Coord->>Swarm: swarm_kill_member(backend-1, worktree_landed: true)
        Swarm-->>Coord: OK -> emit member.killed
    end
```

---

## 6. Bộ máy `@monitor` Stall-Detection bằng Rust (`tokio::time::interval`)

`@monitor` là watchdog chạy nền **zero-token** trong `crates/t3-swarm-server/src/monitor.rs` — không gọi LLM định kỳ, chỉ quét SQLite snapshot mỗi `tick_interval` (mặc định `30s`) và chỉ phát nudge khi thật sự có bế tắc.

### 6.1 4 Điều kiện Phát hiện Treo (Stall Predicates)

| Mã điều kiện (`reason`) | Mô tả | Ngưỡng mặc định | Target nudge duy nhất |
| --- | --- | --- | --- |
| `all_waiting_with_open_tasks` | Mọi member sống (không kể `paused_quota`/`killed`/`monitor`) đều ở `waiting`, nhưng vẫn còn task `pending`/`in_progress`/`in_review` chưa hoàn tất | `idle_grace_secs = 90` | `@coordinator` |
| `pending_approval_timeout` | Có bài `kind: "question"` hoặc `kind: "alert"` chưa có bài trả lời sau đó quá N phút (ngâm pending approval / quyết định user) | `approval_timeout_secs = 300` | `@coordinator` (escalate user banner khi vượt `max_nudges`) |
| `member_paused_quota_blocking` | Có member đang `paused_quota` giữ task `in_progress`/`in_review` hoặc chặn task con trong DAG | `quota_alert_secs = 60` | `@coordinator` *(tuyệt đối **không** nudge member bị pause)* |
| `task_in_progress_timeout` | Task ở `in_progress` không có `task.updated` hay `board.posted` liên quan quá timeout | `task_timeout_secs = 900` | Lần 1: assignee (nếu `active`/`waiting`); từ lần 2: leo thang `@coordinator` |

### 6.2 Chính sách Exponential Backoff & Chống Spam

- **Bỏ qua khi swarm không hoạt động:** Nếu `SwarmStatus` là `paused`, `completed`, hoặc `closed` → bỏ qua tick.
- **Công thức backoff:** `delay(attempt) = min(base * 2^(attempt - 1), max) * jitter`, với mặc định `base = 120s`, `max = 1800s`, `jitter ∈ [0.9, 1.1]`.
- **Giới hạn `max_nudges = 4`:** Sau 4 lần nudge cho cùng một `(swarm_id, reason, fingerprint)` mà `event_seq` nghiệp vụ vẫn không tiến triển, `@monitor` ngừng nudge tự động và gắn cờ escalate trên Dashboard (chờ người dùng xem).
- **Reset tức thì:** Khi phát sinh bất kỳ event tiến triển thực sự nào (`board.posted` không phải của monitor, `task.updated`, `member.state_changed`, `member.model_switched`, `member.killed`), `NudgeTracker` xóa trạng thái backoff của fingerprint tương ứng.
- **Sự kiện & bài đăng:** Mỗi lần nudge tạo đúng 1 bài `PostKind::Alert` (tác giả `monitor`) và phát `EventType::MonitorNudged` (`monitor.nudged`) kèm payload:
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
  Nếu Mode B bật, nudge đi qua `WakeBridge` (tuân thủ đầy đủ `WakeGuard` ở Mục 4.3); ở Mode A, nudge nằm trên board + đẩy qua WebSocket lên Dashboard UI để người dùng/Coordinator thấy ngay.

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
                        // Đảm bảo không bao giờ nudge member đang paused_quota hoặc killed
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
    // 1. Member đang paused_quota chặn task / DAG -> ưu tiên báo coordinator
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

    // 2. Pending approval / question / alert bị ngâm > N phút
    if snap.oldest_unanswered_question_age().is_some_and(|d| d >= cfg.approval_timeout) {
        return Some(("pending_approval_timeout", "coordinator".into(), vec![]));
    }

    // 3. Task in_progress quá timeout không có cập nhật
    if let Some(task) = snap.oldest_stale_in_progress(cfg.task_timeout) {
        let target = snap
            .members
            .iter()
            .find(|m| Some(m.member_id.as_str()) == task.assignee_member_id.as_deref())
            .map(|m| m.name.clone())
            .unwrap_or_else(|| "coordinator".into());
        return Some(("task_in_progress_timeout", target, vec![task.task_id.clone()]));
    }

    // 4. Toàn bộ member (trừ monitor/paused_quota/killed) đều waiting nhưng còn task mở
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

## 7. Giao thức Quota-Pause & Hot Model-Switching

### 7.1 Phát hiện Lỗi Quota / Rate-Limit & Tạm dừng An toàn

Các mẫu lỗi nhận diện quota/rate-limit (áp dụng trong worker & chẩn đoán Coordinator qua `t3_thread_read`):

- HTTP status `429 Too Many Requests`
- Mã/chuỗi lỗi: `quota_exceeded`, `insufficient_quota`, `rate_limit_exceeded`, `usage_limit_reached`, `overloaded_error`, `billing_hard_limit_reached`, thông báo hết quota theo cửa sổ giờ/ngày của provider.

**Quy trình phản ứng tức thời (dừng retry mù):**
1. **Dừng retry ngay lập tức** — không lặp vòng gọi LLM gây khóa tài khoản hoặc spam board.
2. Gọi `swarm_update_member(member_id, state: "paused_quota", note: "<error_code>")` → phát `EventType::MemberStateChanged` (`member.state_changed`).
3. Đăng **đúng 1** bài `swarm_post(kind: "alert")` mention `@coordinator` nêu: `member`, `task_id` đang giữ, `provider/model` lỗi, thời gian reset dự kiến (nếu provider trả về), và trạng thái worktree hiện tại (`branch` / `head_sha` / có file chưa commit không).
4. Cả `wake_targets` (Mode A/B) lẫn `@monitor` tự động suppress mọi lượt gửi tới member có `state: "paused_quota"`.

### 7.2 Quy trình 6 Bước Hot Model-Switching (Giữ Nguyên Danh tính & Board History)

Hot model-switching giữ nguyên `member_id`, `member.name`, `role`, quyền sở hữu task, và toàn bộ lịch sử `post_seq` trên Shared Board — chỉ thay phần thực thi (model/thread T3 mới).

1. **Xác nhận trạng thái & năng lực provider:**
   - Đảm bảo member đang ở `waiting` hoặc `paused_quota` (nếu còn run treo, gọi `task_cancel(old_t3_task_id, "switching model")` trước).
   - Chọn `(providerInstanceId, driverKind, model, options)` hợp lệ từ `orchestrator_capabilities`. **Nếu chưa có fallback policy được người dùng duyệt sẵn, hỏi người dùng chọn model thay thế thay vì tự đổi ngầm.**
2. **Cập nhật model trên `t3-swarm`:**
   - Gọi `swarm_update_member` với `provider`, `model`, `model_options`, và `state: "active"`.
   - `t3-swarm-core` tự động ghi nhận model cũ → model mới và phát `EventType::MemberModelSwitched` (`member.model_switched`).
3. **Bảo toàn thay đổi worktree (chỉ khi `workspace_mode == "worktree"`):**
   - Vì gọi `delegate_task(..., isolation: "worktree")` mới sẽ tạo worktree mới từ **parent commit**, mọi commit hoặc file chưa commit ở worktree cũ sẽ không tự xuất hiện sang checkout mới.
   - Do đó, Coordinator trích xuất `old_branch`, `old_head_sha`, hoặc xuất patch `git diff --binary <base_sha>` từ worktree cũ (nếu còn truy cập được trên máy cục bộ) và ghi rõ trong rehydration brief để child mới `cherry-pick` hoặc `git apply` ngay đầu turn.
4. **Dựng Compact Board Rehydration Snapshot (≤ 1.500 token):**
   - Gom từ `swarm_get`, `swarm_task_list` (lọc task của member), và 5–10 bài liên quan gần nhất qua `swarm_board_read`.
   - Tuyệt đối không paste toàn bộ transcript dài của thread cũ.
5. **Khởi chạy execution mới:**
   - **Đổi model hoặc đổi provider:** Gọi `delegate_task` mới với `target` đích, `isolation` khớp `workspace_mode`, `role` tương ứng, và Rehydration Brief (mẫu tại Mục 8). Cập nhật `t3_thread_id` và `t3_task_id` mới qua `swarm_update_member`.
   - **Giữ nguyên model/provider (chỉ reset session tràn context hoặc hết cooldown):** Gọi `t3_thread_send(old_t3_thread_id, mode: "queue", freshContext: true, message: rehydration_brief, clientRequestId)` rồi cập nhật `t3_task_id` mới qua `swarm_update_member`.
6. **Ghi audit trail:** Đăng `swarm_post(kind: "system")` ghi rõ `<member> switched <old_provider/model> -> <new_provider/model> at post_seq=<n>` để Graph Replay & Dashboard hiển thị mốc chuyển model.

### 7.3 Sơ đồ Sequence: Quota-Pause & Hot Model-Switching

```mermaid
sequenceDiagram
    participant W1 as backend-1 (Provider A)
    participant Swarm as t3-swarm Daemon
    participant Mon as @monitor (tokio)
    participant Coord as Coordinator
    actor User
    participant W1New as backend-1 (Provider B)

    W1--xW1: 429 quota_exceeded (dừng retry ngay)
    W1->>Swarm: swarm_update_member(backend-1, state: "paused_quota")
    Swarm-->>Swarm: emit member.state_changed
    W1->>Swarm: swarm_post(kind: "alert", "@coordinator quota_exceeded tsk_02")
    W1-->>Coord: Delegate completion / alert
    Note over Mon: Phát hiện paused_quota giữ tsk_02 -> suppress wake backend-1, chỉ nudge @coordinator
    Coord->>User: Đề xuất model thay thế từ orchestrator_capabilities
    User-->>Coord: Chọn Provider B / model Y
    Coord->>Swarm: swarm_update_member(backend-1, provider: B, model: Y, state: "active")
    Swarm-->>Swarm: emit member.model_switched
    Coord->>Swarm: swarm_get + swarm_task_list + swarm_board_read (compact snapshot)
    Coord->>W1New: delegate_task(target: Provider B/Y, isolation: "worktree", rehydration brief)
    W1New-->>Coord: taskId_new, childThreadId_new
    Coord->>Swarm: swarm_update_member(backend-1, t3_task_id, t3_thread_id)
    Coord->>Swarm: swarm_post(kind: "system", "backend-1 switched A/X -> B/Y")
```

---

## 8. Bản mẫu `skill/SKILL.md` Hoàn Chỉnh (Copy-Paste Ready)

Sao chép nguyên vẹn khối dưới đây vào `skill/SKILL.md` (và đồng bộ sang các đường dẫn provider nêu tại Mục 2.3):

````markdown
---
name: swarm
description: Điều phối nhóm đa agent trên T3 Code với trạng thái bền vững, Shared Board, DAG task, worktree isolation, cross-provider @verifier và @monitor stall-detection qua MCP server `t3-swarm`.
---

# Giao thức `/swarm` cho T3 Code (`t3-swarm`)

Tuân thủ **zero core coupling**: `t3-swarm` giữ trạng thái (SQLite WAL, Shared Board, DAG, event clock `event_seq`), còn T3 Code thực thi agent (`orchestrator_capabilities`, `delegate_task`, `t3_thread_send`, `t3_thread_read`, `task_cancel`, `preview_open`, `html_render`).

## 1. Hợp đồng MCP Tools (chỉ dùng đúng 17 tools chuẩn)

- **Lifecycle (5):** `swarm_init`, `swarm_update`, `swarm_get`, `swarm_list`, `swarm_control`
- **Members (4):** `swarm_add_member`, `swarm_update_member`, `swarm_kill_member`, `swarm_status`
- **Shared Board (2):** `swarm_post`, `swarm_board_read`
- **Task List & DAG (5):** `swarm_task_create`, `swarm_task_update`, `swarm_task_list`, `swarm_task_dep`, `swarm_task_ready`
- **UI / MCP App (1):** `swarm_open_ui` (`_meta.ui.resourceUri = "ui://t3-swarm/dashboard"`)

## 2. Quy ước ID, Naming & Enum (`snake_case`)

- `swarm_id`: `swm_<12-char-lowercase-alnum>` | `member_id`: `mem_<12-char-lowercase-alnum>` | `task_id`: `tsk_<short>`
- `member.name`: khớp `^[a-z0-9][a-z0-9_-]{0,23}$`. Cấm dùng `all`, `system`. `coordinator` dành riêng cho role `coordinator`. Pool: `<base>-1`..`<base>-k` (≤ 24 ký tự).
- `MemberRole`: `coordinator` | `worker` | `verifier` | `monitor`
- `MemberState`: `active` | `waiting` | `paused_quota` | `killed`
- `WorkspaceMode`: `shared` | `worktree`
- `PostKind`: `brief` | `update` | `question` | `review` | `verdict` | `alert` | `user` | `system`
- `TaskStatus`: `pending` | `in_progress` | `in_review` | `blocked` | `done` | `cancelled`

## 3. Quy tắc cho Coordinator

1. **Khởi động & khám phá năng lực:**
   - Gọi `orchestrator_capabilities` **đúng 1 lần đầu thread** trước `delegate_task` đầu tiên.
   - Không tự đổi provider/model khi lựa chọn người dùng yêu cầu không sẵn có; báo rõ và dừng hỏi.
   - Gọi `swarm_init`, đăng ký bản thân với `swarm_add_member(name: "coordinator", role: "coordinator", workspace_mode: "shared")`.
   - Khi người dùng muốn xem dashboard: gọi `swarm_open_ui({ swarm_id })`, mở Preview Panel qua `preview_open` tới `http://127.0.0.1:<port>/swarm/<swarm_id>` (hoặc fallback `html_preview` + `html_render` từ `GET /api/v1/swarms/:id/inline-html`).
2. **Lập DAG & phân công multi-provider:**
   - Tạo tasks qua `swarm_task_create`, nối phụ thuộc bằng `swarm_task_dep`, gọi `swarm_task_ready` để lấy batch song song đầu tiên.
   - Chọn `target` theo vai trò: worker coding dùng model nhanh/chi phí tối ưu; `@verifier` ưu tiên **provider hoặc model khác họ** với worker để review chéo độc lập.
   - Spawn mỗi thành viên theo 2 pha: `swarm_add_member` → `delegate_task(mode: "async", isolation: workspace_mode, ...)` → `swarm_update_member` lưu `t3_task_id` & `t3_thread_id`.
   - Không dùng `t3_thread_launch` cho worker; không viết `git worktree add` trong prompt child; không đưa secret vào `task`.
3. **Wake-on-`@mention` (Mode A — mặc định):**
   - Không poll `task_status` hay `t3_thread_read` theo vòng lặp. Chờ delegate completion wake từ T3 Code.
   - Khi thức dậy: gọi `swarm_board_read(since_seq: last_dispatched_seq)`, gom nhóm tất cả `wake_targets` theo member thành **1 tin nhắn duy nhất**, bỏ qua `paused_quota`/`killed`.
   - Gọi `swarm_update_member(target, state: "active")`, gửi `t3_thread_send(target.t3_thread_id, mode: "auto", message, clientRequestId)`, và **cập nhật `t3_task_id` mới** nếu trả về.
   - Nếu gặp bài `kind: "user"` trên board từ UI, ưu tiên dispatch ngay (`mode: "steer"` khi khẩn cấp hoặc `"auto"`).
4. **Land worktree & Kill Guard:**
   - Khi `@verifier` trả `VERDICT: PASS`, tự merge/cherry-pick hoặc apply `git diff --binary` patch vào branch chính và chạy smoke test.
   - Chuyển task sang `done`, gọi `task_cancel(t3_task_id, reason)` nếu run còn sống, rồi gọi `swarm_kill_member` kèm **`worktree_landed: true`** (hoặc `discard_worktree: true` kèm `reason` khi cố ý bỏ).
5. **Quota-Pause & Hot Model-Switching:**
   - Khi member chuyển `paused_quota`, không gửi wake/nudge. Chờ chọn model thay thế (hoặc áp dụng fallback policy đã được duyệt).
   - Cập nhật `swarm_update_member` (model mới + `state: "active"`), trích xuất branch/SHA/patch của worktree cũ nếu có, dựng Compact Board Rehydration Snapshot (≤ 1.500 token), spawn `delegate_task` mới (hoặc `t3_thread_send` với `freshContext: true` nếu giữ nguyên model), bind `t3_thread_id`/`t3_task_id` mới, đăng `swarm_post(kind: "system")`.
6. **Xử lý `budget.exceeded` & kết thúc:**
   - Khi nhận `alert` do anti-ping-pong budget (3 vòng review), trực tiếp tháo gỡ (tách task, đổi model, tự sửa, hoặc hỏi user).
   - Khi mọi task đã `done`/`cancelled` và mọi worktree đã land, gọi `swarm_control` đóng swarm (`closed`) và báo cáo kết quả súc tích cho người dùng.

## 4. Quy tắc cho Worker

- Chỉ làm đúng phạm vi `task_id` được giao; không tự spawn subagent hoặc thread mới.
- Nếu chạy `isolation: "worktree"`, chỉ sửa file trong worktree hiện tại và commit sạch (hoặc chạy `git add -N . && git diff --binary <base_sha>` để lấy patch giao nộp).
- Bắt đầu: `swarm_task_update(task_id, status: "in_progress")` + `swarm_update_member(state: "active")`.
- Gặp mơ hồ chặn tiến độ: `swarm_post(kind: "question", "@coordinator ...")`, đặt `state: "waiting"` và kết thúc turn.
- Hoàn tất code & test: `swarm_task_update(task_id, status: "in_review", metadata: { branch, base_sha, head_sha, worktree_path })`, đăng `swarm_post(kind: "review", "@verifier ...")` kèm lệnh test đã chạy và kết quả thực tế (hoặc patch `< 32 KB` / đường dẫn patch).
- Sau khi post giao nộp và không còn việc độc lập: gọi `swarm_update_member(state: "waiting")` và kết thúc turn kèm 1 dòng tóm tắt `post_seq` + `wake_targets`.
- Gặp lỗi quota/rate-limit (`429`, `quota_exceeded`, `insufficient_quota`, `rate_limit_exceeded`): **dừng retry ngay**, gọi `swarm_update_member(state: "paused_quota")`, đăng 1 bài `swarm_post(kind: "alert", "@coordinator ...")` kèm trạng thái worktree, rồi kết thúc turn.

## 5. Quy tắc cho `@verifier`

- Kiểm tra độc lập — không sửa code nguồn của worker để "vá cho qua".
- Đọc đầy đủ diff (`base_sha..head_sha` hoặc `git diff --binary` patch), chạy lại build/lint/test thực tế.
- Luôn phản hồi bằng `swarm_post(kind: "verdict")`:
  - **Đạt:** `VERDICT: PASS — <task_id>` + bằng chứng lệnh test + `@coordinator`.
  - **Chưa đạt:** `VERDICT: CHANGES_REQUESTED — <task_id> (round <n>/3)` + danh sách lỗi `file:line`, repro, điều kiện pass + `@<worker>`.
- Tuân thủ anti-ping-pong budget 3 vòng: nếu hết vòng 3 vẫn fail, không lặp lại chỉ dẫn cũ — ghi rõ blocker để `t3-swarm-core` phát `budget.exceeded` chuyển `@coordinator`.
- Kết thúc turn sau khi gọi `swarm_update_member(state: "waiting")` và tóm tắt `post_seq` + `wake_targets`.

## 6. Quy tắc cho `@monitor`

- Giám sát stall mặc định chạy zero-token trong Rust (`tokio::time::interval`). Nếu được kích hoạt như agent chẩn đoán phụ:
  - Chỉ đọc (`swarm_status`, `swarm_task_list`, `swarm_board_read`), không sửa code, không tự kill/đổi model member.
  - Đánh giá đúng 4 điều kiện treo: (1) tất cả `waiting` nhưng còn task mở, (2) pending approval/`question`/`alert` bị ngâm > N phút, (3) member `paused_quota` chặn task/DAG, (4) task `in_progress` quá timeout.
  - **Tuyệt đối không** nudge member đang `paused_quota` hoặc `killed`.
  - Mỗi lần can thiệp chọn đúng **1 target duy nhất** (ưu tiên `@coordinator` khi leo thang hoặc quota-blocked), tôn trọng backoff và không spam.

## 7. Prompt Templates Thực chiến

### 7.1 Worker Brief (`delegate_task.task`)

```text
Swarm: <swarm_id> | Bạn là member: <member_name> (role: worker, member_id: <member_id>)
Workspace: <shared | worktree> | Task: <task_id> — <tiêu đề ngắn>
Mục tiêu & tiêu chí nghiệm thu:
- <tiêu chí 1>
- <tiêu chí 2>
Phạm vi file được phép sửa: <đường dẫn>
Lệnh kiểm thử bắt buộc: <lệnh build/test>

Giao thức bắt buộc:
1. Dùng MCP tools của `t3-swarm`. Không tạo subagent/thread mới.
2. Đặt task `in_progress` trước khi sửa code.
3. Khi xong: commit trên worktree (hoặc xuất `git diff --binary`), đặt task `in_review`, đăng `swarm_post(kind: "review")` mention `@verifier` kèm branch/SHA/kết quả test.
4. Gặp lỗi 429/quota: dừng retry, set `state: "paused_quota"`, đăng `kind: "alert"` mention `@coordinator` và kết thúc turn.
5. Khi nhường lượt: set `state: "waiting"` và kết thúc với tóm tắt `post_seq` + `wake_targets`.
```

### 7.2 `@verifier` Brief (`delegate_task.task`)

```text
Swarm: <swarm_id> | Bạn là member: verifier (role: verifier, member_id: <member_id>)
Workspace: shared (read/test only — không sửa code nguồn của worker)
Nhiệm vụ: Review độc lập các bài `kind: "review"` gửi `@verifier`.

Giao thức bắt buộc:
1. Đọc diff/commit/patch được nêu trong bài review và chạy lại lệnh build/lint/test thực tế.
2. Đăng `swarm_post(kind: "verdict")`:
   - PASS: `VERDICT: PASS — <task_id>` + mention `@coordinator`
   - FAIL: `VERDICT: CHANGES_REQUESTED — <task_id> (round <n>/3)` + `file:line`, repro, tiêu chí pass + mention `@<worker>`
3. Tôn trọng anti-ping-pong budget 3 vòng.
4. Set `state: "waiting"` và kết thúc turn kèm `post_seq` + `wake_targets`.
```

### 7.3 Wake Message (`t3_thread_send.message`)

```text
[t3-swarm wake] swarm=<swarm_id> target=@<member_name> posts=[<from_seq>..<to_seq>]
Mục liên quan:
- #<seq> (<kind>) từ @<author>: <tóm tắt 1 dòng>
Hành động: Gọi `swarm_board_read(swarm_id: "<swarm_id>", since_seq: <from_seq - 1>)` để đọc đầy đủ, xử lý nhiệm vụ của bạn, cập nhật task/board, rồi set `state: "waiting"` khi kết thúc turn.
```

### 7.4 Hot Model-Switch Rehydration Brief

```text
[t3-swarm model-switch rehydration]
Swarm: <swarm_id> | Giữ nguyên danh tính: <member_name> (<member_id>, role: <role>)
Model cũ -> mới: <old_provider/model> -> <new_provider/model>
Task đang giữ: <task_id> (<status>)
Trạng thái worktree cũ (bắt buộc kiểm tra/áp trước khi làm tiếp):
- old_branch: <branch hoặc N/A>
- old_head_sha: <sha hoặc N/A>
- patch_path: <đường dẫn git diff --binary hoặc none>
Tóm tắt board đến post_seq=<last_seq>:
- <3-5 gạch đầu dòng cô đọng <= 1500 tokens>
Bước đầu tiên: Đọc `swarm_board_read(swarm_id: "<swarm_id>", since_seq: <anchor_seq>)`, xác nhận đã khôi phục diff/commit (nếu worktree), rồi tiếp tục <task_id>.
```
````

---

## 9. Kiểm chứng Tích hợp E2E & Lưu ý Cạm bẫy (Pitfalls)

### 9.1 Ma trận Kiểm thử Tích hợp End-to-End

| # | Kịch bản | Bước thực hiện | Kết quả kỳ vọng |
| --- | --- | --- | --- |
| 1 | Auto-daemon & `stdio` proxy | Đăng ký `t3-swarm mcp` qua `t3_mcp_server_update` khi chưa chạy daemon | Daemon tự lên `127.0.0.1:4731` (hoặc ephemeral port), ghi `daemon.json`, T3 thấy đủ **17 MCP tools**, `GET /healthz` trả `200` |
| 2 | Streamable HTTP `/mcp` | Chạy `t3-swarm serve`, cấu hình `url` + `Bearer ${T3_SWARM_TOKEN}` | Gọi `swarm_list` thành công; thiếu/sai token trả `401 Unauthorized` |
| 3 | Triple-surface UI | Gọi `swarm_open_ui`, `preview_open`, fetch `GET /api/v1/swarms/:id/inline-html` → `html_preview` → `html_render` | Cả 3 bề mặt hiển thị đúng snapshot; Preview nhận live WS events; `inline-html` ≤ 512 KB, không lỗi console |
| 4 | Multi-provider delegation | `orchestrator_capabilities` → 1 worker Provider A (`worktree`) + 1 `@verifier` Provider B (`shared`) | `swarm_status` lưu đúng `provider`, `model`, `t3_thread_id`, `t3_task_id` khác nhau |
| 5 | Wake Mode A & coalescing | Worker gửi 2 bài `@verifier` liên tiếp rồi kết thúc turn | Coordinator wake qua delegate completion, gom thành **1** `t3_thread_send(mode: "auto")`, cập nhật `t3_task_id` mới |
| 6 | Wake Mode B loop guards | Bật `T3_SWARM_WAKE_MODE=bridge`, bắn 5 mention liên tiếp trong 1s & giả lập `wake_depth=6` | Debounce còn 1 wake; `paused_quota`/`killed` bị suppress; vượt `wake_depth` phát `budget.exceeded` + breaker fallback Mode A sau 3 lỗi |
| 7 | Worktree + `@verifier` + anti-ping-pong | Trả `CHANGES_REQUESTED` 3 lần liên tiếp trên cùng `tsk_02` | Vòng 3 bị chặn wake worker, task chuyển `blocked`, phát `budget.exceeded` + `alert @coordinator` |
| 8 | `worktree_landed` kill guard | Gọi `swarm_kill_member` không có `worktree_landed: true` rồi thử lại kèm `true` | Lần 1 bị từ chối `WORKTREE_NOT_LANDED`; lần 2 chuyển `killed` và phát `member.killed` |
| 9 | `@monitor` + Quota-pause + Hot switch | Đánh dấu worker `paused_quota` giữ `tsk_02`, đợi `quota_alert_secs`, sau đó đổi model | `@monitor` phát `monitor.nudged` nhắm **duy nhất** `@coordinator` (không nudge worker pause); đổi model phát `member.model_switched` và giữ nguyên `member_id`/history |

### 9.2 Các Cạm bẫy Phổ biến Cần Tránh

- **Windows PowerShell & Unicode trong `T3_ACP_MCP_CALL`:** Trên Windows, không truyền JSON trực tiếp làm argument CLI (dễ vỡ dấu ngoặc kép và ký tự tiếng Việt); luôn pipe qua `stdin` (`-`) và escape non-ASCII thành `\uXXXX` như hàm `to_ascii_safe_json` ở Mục 4.3.
- **File mới chưa commit khi xuất `git diff --binary`:** `git diff --binary` mặc định bỏ qua file untracked; luôn chạy `git add -N .` trước khi xuất patch.
- **Mất thay đổi worktree khi hot model-switch:** `delegate_task(..., isolation: "worktree")` mới luôn tách từ parent commit, không kế thừa worktree cũ — bắt buộc truyền `old_branch`/`old_head_sha`/patch vào Rehydration Brief.
- **Dùng sai công cụ dừng delegate:** Không bao giờ gọi `t3_thread_interrupt` trên `childThreadId` của một delegate — phải dùng `task_cancel(taskId)`.
- **Độ dài tên member pool & đường dẫn Windows:** Pool `<base>-<k>` vẫn phải ≤ 24 ký tự; tránh đặt tên quá dài làm tăng nguy cơ vượt MAX_PATH trên worktree Windows.
- **Đoán port cố định `4731`:** Luôn ưu tiên đọc `port` thực tế từ output của `swarm_open_ui` hoặc `daemon.json` vì daemon có thể fallback sang ephemeral port `0` nếu `4731` đang bận.
- **Mâu thuẫn `EventType` / MCP tools:** Không tạo thêm alias tool thứ 18 (ví dụ không có `swarm_switch_model` hay `swarm_pause`); chuyển model/state dùng `swarm_update_member`, điều khiển vòng đời dùng `swarm_control`.
