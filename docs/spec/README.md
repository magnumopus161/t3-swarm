# `t3-swarm` — Bộ Đặc tả Kỹ thuật (Rust + Embedded UI cho T3 Code)

> **Tóm tắt điều hành:** `t3-swarm` là plugin điều phối đa tác nhân (multi-agent) lấy cảm hứng từ chế độ `/swarm` của Google Antigravity, được thiết kế chuyên biệt cho **T3 Code** theo triết lý **Zero Core Coupling** (không fork, không sửa mã nguồn T3 Code). Toàn bộ lõi chạy bằng **1 file binary Rust duy nhất** (`t3-swarm` / `t3-swarm.exe`, Edition `2024`, `rustc 1.99+`) tích hợp mô hình **Auto-Daemon + Thin `stdio` Proxy**, cơ sở dữ liệu **SQLite WAL**, **MCP Server (`rmcp`)** hỗ trợ **MCP Apps (SEP-1865 `ui://`)**, máy chủ **HTTP/WebSocket (`axum`)**, bộ giám sát **`@monitor` (`tokio`)**, và giao diện **Vite + Preact + TypeScript + D3-force** nhúng thẳng vào binary qua `rust-embed`, kèm file **`skill/SKILL.md`**.

---

## 1. Mục lục bộ đặc tả

| Tài liệu | Chủ sở hữu | Quy mô | Nội dung chính |
| --- | --- | --- | --- |
| [00-conventions.md](./00-conventions.md) | Coordinator | ~10 KB | Hợp đồng chung (single source of truth): workspace layout, đường dẫn runtime, port `4731`, 10 HTTP/WS routes, 3 MCP URIs, IDs/naming, 6 enums, 17 MCP tools và 17 `EventType` |
| [01-architecture-and-schema.md](./01-architecture-and-schema.md) | Thread 1 | ~103 KB (2.105 dòng) | Kiến trúc Cargo workspace 3 crates, vòng đời Auto-Daemon + Thin `stdio` Proxy, bảo mật loopback (bearer/cookie/CSRF/DNS rebinding), SQL DDL hoàn chỉnh (`migrations/0001_init.sql`, 7 bảng WAL), Rust domain structs, state machines, `@mention` parser, Kahn/DFS cycle detector, anti-ping-pong bounce guard, concurrency & crash recovery |
| [02-mcp-tools-and-api.md](./02-mcp-tools-and-api.md) | Thread 2 | ~151 KB (3.436 dòng) | Đặc tả đầy đủ 17 MCP tools (`rmcp` `#[tool]`) kèm Input/Output JSON Schema, mã lỗi, idempotency; `swarm_add_member` (pool `n` & sharded `tasks`); `swarm_post` (`wake_targets` & bounce guard); MCP App SEP-1865 (`ui://t3-swarm/dashboard`, CSP, fallback) & resources `swarm://`; 10 HTTP REST/WS routes; wire payload schema cho đủ 17 `EventType` |
| [03-t3-integration-and-skill.md](./03-t3-integration-and-skill.md) | Thread 3 | ~82 KB (1.410 dòng) | Cài đặt end-to-end trên T3 Code (`t3_mcp_server_update` / Preview Panel / MCP App / `html_render`), điều phối multi-provider (`orchestrator_capabilities`, `delegate_task`, `t3_thread_send`), Wake-on-`@mention` Mode A (Coordinator-driven MVP) & Mode B (Direct Wake Bridge Phase 2), quy trình Git Worktree + `@verifier`, bộ máy `@monitor` (`tokio::time::interval`), quota-pause & hot model-switching, bản mẫu `skill/SKILL.md` sẵn dùng |
| [04-ui-and-graph-spec.md](./04-ui-and-graph-spec.md) | Thread 4 | ~91 KB (1.876 dòng) | Stack `ui/` (Vite + Preact + TypeScript + D3-force tree-shaken ~100–150 KB gzipped), tokens Dark/Light khớp T3 Code, Dual-surface Transport Adapter (Preview Panel WS / MCP App `postMessage` / Inline HTML), Global Header + 4 tabs (**Overview & Task List** 3 view, **Shared Board**, **Members**, **Graph Visualize + Deterministic Replay**), pure reducer `reduceEvents(events, targetSeq)` và chiến lược kiểm thử |

---

## 2. Kết quả kiểm tra tính nhất quán (Cross-Document Consistency Check)

Đã kiểm tra chéo tự động và đối chiếu chi tiết giữa `00-conventions.md` và `01`–`04`:

### Đạt đồng bộ hoàn toàn (100%)
- **Workspace & crates:** `t3-swarm-core`, `t3-swarm-server`, `t3-swarm-cli`, `ui/` nhúng qua `rust-embed`, `skill/SKILL.md`.
- **Runtime & network:** `T3_SWARM_HOME`, `T3_SWARM_PORT`, port mặc định `4731` (fallback ephemeral `0`), `daemon.lock`, `daemon.json`, `swarm.db` (WAL).
- **17 MCP Tools:** đầy đủ trên `00`, `02`, `03`, `04` (`01` tập trung kiến trúc & SQLite schema nên không liệt kê lại 3 tên `swarm_update`, `swarm_update_member`, `swarm_open_ui`).
- **17 `EventType`:** đầy đủ cả 17 chuỗi sự kiện chuẩn trên **tất cả** `00`–`04` (0 thiếu sót).
- **10 HTTP/WS routes & 3 MCP URIs:** khớp hoàn toàn giữa `00`, `01`, `02`, `04` (`/mcp`, `/`, `/swarm/:swarm_id`, `/healthz`, `/api/v1/swarms`, `/snapshot`, `/events?since_seq=<n>`, `/control`, `/inline-html`, `WS /ws?since_seq=<n>`, `ui://t3-swarm/dashboard`, `swarm://list`, `swarm://<swarm_id>/snapshot`).
- **7 bảng SQLite:** `swarms`, `members`, `board_posts`, `tasks`, `task_dependencies`, `events`, `kv_meta` đặc tả đầy đủ trong `01`.

### 3 điểm nhỏ cần chốt thống nhất khi bắt đầu code Phase 1
1. **Tiêu đề `EventType` ở `00-conventions.md`:** trước đó ghi nhầm `"16 event types chuẩn"` dù liệt kê 17 giá trị — **đã sửa lại thành `"17 event types chuẩn"`** khớp với cả `01`–`04`.
2. **Tên & đơn vị cấu hình chống lặp (anti-ping-pong):**
   - `01` dùng cột `max_bounce_limit = 3` (số **vòng**, ngưỡng đảo chiều `2 * 3 = 6`).
   - `02` và `04` dùng field `max_bounce_budget = 6` (số **lần đảo chiều / tin nhắn đối đáp**).
   - **Khuyến nghị chốt ở Phase 1:** dùng **ngưỡng 6 lần đảo chiều** (`= 3` vòng trao đổi) và chuẩn hóa tên duy nhất trong DB/API (ví dụ `max_bounce_budget = 6`, hiển thị UI là `"3 vòng / 6 lượt"`).
3. **Tên cờ an toàn Git Worktree khi `swarm_kill_member`:**
   - `03` mô tả guard `worktree_landed: true`; `04` dùng `has_unlanded_changes` / `force_unlanded`.
   - **Khuyến nghị chốt ở Phase 1:** trên member entity giữ `has_unlanded_changes: bool` (tùy chọn), và trên input `swarm_kill_member` chuẩn hóa thành `worktree_landed: bool` (mặc định `false` -> cảnh báo/chặn khi `workspace_mode == "worktree"`) kèm `force: bool` cho thao tác cưỡng chế từ UI khẩn cấp.

---

## 3. Lộ trình triển khai đề xuất (Implementation Roadmap)

| Phase | Mục tiêu | Deliverables chính |
| --- | --- | --- |
| **Phase 1 — Rust Core & Daemon MVP** | Khởi tạo Cargo workspace, SQLite WAL, domain invariants, Auto-Daemon + Thin `stdio` Proxy, và 17 MCP tools qua Streamable HTTP | `crates/t3-swarm-core`, `crates/t3-swarm-server` (MCP + REST/WS cơ bản), `crates/t3-swarm-cli` (`mcp`, `serve`, `status`, `stop`), unit tests cho state machine, `@mention` parser, cycle detector, bounce guard và WAL concurrency |
| **Phase 2 — Embedded UI, Graph Replay & MCP App** | Dựng frontend nhẹ nhúng vào binary Rust và hỗ trợ song song Preview Panel + MCP App `ui://` | `ui/` (Vite + Preact + TS + D3-force), Global Header + 4 tabs (Task List 3 view, Board, Members, Graph + Replay scrubber), `reduceEvents` determinism tests, `rust-embed` pipeline, `GET /api/v1/swarms/:id/inline-html` |
| **Phase 3 — T3 Code Skill, `@monitor` & E2E** | Đóng gói `skill/SKILL.md`, hoàn thiện watchdog `@monitor` bằng `tokio` và kiểm thử swarm thực tế đa provider trên T3 Code | `skill/SKILL.md`, `@monitor` backoff engine, quy trình Worktree + `@verifier` end-to-end với Wake Mode A (Coordinator-driven) |
| **Phase 4 — Tối ưu nâng cao (Tùy chọn)** | Tự động đánh thức peer-to-peer và trải nghiệm sâu hơn trong UI | Wake Bridge Mode B (gọi local RPC / `T3_ACP_MCP_CALL` có debounce & loop guard), Custom Frontend gắn nút Swarm trực tiếp vào sidebar T3 Code |
