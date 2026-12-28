# `t3-swarm` — Đặc tả UI, Dual-Surface Transport, Graph Visualize & Deterministic Replay (`04-ui-and-graph-spec.md`)

> Tài liệu này tuân thủ 100% hợp đồng chung tại [00-conventions.md](./00-conventions.md). Mọi tên crate, đường dẫn, ID, enum, 17 `EventType`, 17 MCP tools, 10 HTTP/WS routes và 3 MCP URIs đều giữ nguyên chính xác theo nguồn sự thật duy nhất đó.

---

## 1. Tổng quan Kiến trúc Frontend, Stack & Chiến lược Bundle (`ui/` + `rust-embed`)

### 1.1 Tech Stack

| Thành phần | Lựa chọn | Phiên bản tối thiểu | Lý do |
| --- | --- | --- | --- |
| Package manager & Runtime | `pnpm` + Node.js | Node `24+`, `pnpm 9+` | Khớp [00-conventions.md](./00-conventions.md), cài đặt nhanh, lockfile xác định |
| Bundler | Vite | `6.x` | HMR cực nhanh, hỗ trợ dual-config (`SPA` + `singlefile` MCP App), tree-shaking tốt |
| UI Library | Preact + `@preact/signals` | Preact `10.x` | ~4 KB gzipped (nhỏ hơn ~10x so với React), state reactivity dạng fine-grained không re-render toàn cây khi stream `board.posted` |
| Ngôn ngữ | TypeScript | `5.8+` (`strict: true`) | Đảm bảo type-safety cho cả 17 `EventType` (exhaustive `never` check trong reducer) |
| Graph Layout | `d3-force`, `d3-zoom`, `d3-drag`, `d3-selection` (ESM tree-shaken) | `d3-force 3.x` | Không import toàn bộ `d3`; chỉ lấy đúng 4 module (~18–22 KB gzipped) kết hợp Preact SVG |
| Styling | CSS Modules + CSS Custom Properties (`tokens.css`) | CSS native | Zero runtime CSS-in-JS, đồng bộ tức thời Dark/Light mode và SEP-1865 `HostContext` |
| Icons | Inline SVG sprite tối giản (20–30 icon `16x16`) | Custom (~2 KB) | Không kéo cả thư viện icon lớn |
| Test stack | Vitest + `@testing-library/preact` + `happy-dom` + Playwright | Vitest `3.x` | Chạy nhanh trong CI, hỗ trợ unit reducer, mock `postMessage`, và responsive viewport check |

### 1.2 Ngân sách Bundle (Mục tiêu ~100–150 KB gzipped)

Tổng kích thước **gzipped** cho lần tải đầu của Dashboard SPA (`ui/dist/`):

| Hạng mục | Ngân sách mục tiêu (gzip) | Trần cứng CI (`check:size`) |
| --- | --- | --- |
| Preact + `@preact/signals` + runtime | ~7 KB | 12 KB |
| `d3-force` + `d3-zoom` + `d3-drag` + `d3-selection` | ~20 KB | 28 KB |
| Application code (Header, 4 Tabs, Replay Engine, Transport) | ~55–75 KB | 85 KB |
| CSS (`tokens.css` + CSS Modules) | ~8–12 KB | 15 KB |
| Inline SVG icon sprite & helpers | ~4–6 KB | 10 KB |
| **Tổng cộng (SPA `ui/dist/`)** | **~94–120 KB** | **≤ 150 KB** |

> **Dual-build cho MCP App:** Ngoài bundle SPA chuẩn (`ui/dist/index.html` + `/assets/*`), bước `build:mcp-app` dùng `vite-plugin-singlefile` xuất **1 file HTML self-contained** tại `ui/dist/mcp-app.html` (CSS + JS inline hoàn toàn, không tham chiếu tài nguyên ngoài) phục vụ MCP resource `ui://t3-swarm/dashboard` (`text/html;profile=mcp-app`). Ngân sách trần của `ui/dist/mcp-app.html` là **≤ 155 KB gzipped**.

### 1.3 Cấu trúc thư mục `ui/`

```text
ui/
├── package.json
├── pnpm-lock.yaml
├── tsconfig.json
├── vite.config.ts                     # Build 1: SPA -> ui/dist/index.html + assets/
├── vite.mcp-app.config.ts             # Build 2: Single-file -> ui/dist/mcp-app.html
├── index.html                         # Entry HTML cho Browser / T3 Preview Panel
├── mcp-app.html                       # Entry HTML cho SEP-1865 McpAppFrame
├── scripts/
│   └── check-size.mjs                 # Kiểm tra trần gzip SPA & mcp-app.html trong CI
├── src/
│   ├── main.tsx                       # Bootstrap SPA (WebTransport)
│   ├── mcp-app-main.tsx               # Bootstrap MCP App (McpAppTransport)
│   ├── app.tsx                        # Root AppShell, theme sync, tab router
│   ├── styles/
│   │   ├── tokens.css                 # CSS custom properties khớp T3 Code (Light/Dark)
│   │   ├── reset.css                  # Minimal reset, typography, scrollbar
│   │   └── app.module.css             # Layout shell & responsive grid
│   ├── types/
│   │   ├── domain.ts                  # IDs, 6 canonical enums, entities, 17 EventType union
│   │   ├── api.ts                     # REST/WS wire contracts & ControlAction
│   │   └── mcp-app.ts                 # SEP-1865 JSON-RPC 2.0 & HostContext types
│   ├── transport/
│   │   ├── interface.ts               # SwarmTransport, ConnectionState, TransportError
│   │   ├── detect.ts                  # Auto-detect surface (MCP App iframe vs Web)
│   │   ├── web-transport.ts           # REST snapshot + WS live + backoff + catch-up
│   │   └── mcp-app-transport.ts       # SEP-1865 postMessage bridge (sandbox-safe)
│   ├── state/
│   │   ├── store.ts                   # Preact signals store (activeSwarm, tab, filters, theme)
│   │   ├── replay-engine.ts           # Pure reduceEvents(events, targetSeq) + checkpoint cache
│   │   ├── replay-controller.ts       # Playback timer (1x/2x/5x), step, scrub, live toggle
│   │   └── dag-layout.ts              # Kahn layering + barycenter ordering cho Task DAG
│   ├── components/
│   │   ├── Shared/
│   │   │   ├── Icons.tsx              # 16x16 inline SVG icons
│   │   │   ├── Badges.tsx             # RoleBadge, StateBadge, KindPill, ProviderChip
│   │   │   ├── MentionChip.tsx        # Clickable @mention chip (filter board / focus graph)
│   │   │   └── ConfirmModal.tsx       # Accessible modal dialog (trap focus, Esc close)
│   │   ├── Header/
│   │   │   ├── GlobalHeader.tsx
│   │   │   ├── SwarmSwitcher.tsx
│   │   │   ├── StatusCounters.tsx
│   │   │   └── EmergencyControls.tsx
│   │   ├── Overview/
│   │   │   ├── OverviewTab.tsx
│   │   │   ├── GoalCard.tsx
│   │   │   ├── TaskChecklistView.tsx
│   │   │   ├── TaskKanbanView.tsx
│   │   │   └── TaskDagMiniGraph.tsx
│   │   ├── Board/
│   │   │   ├── BoardTab.tsx
│   │   │   ├── BoardFilterBar.tsx
│   │   │   ├── VirtualPostList.tsx
│   │   │   ├── PostCard.tsx
│   │   │   ├── CollapsibleDiff.tsx
│   │   │   └── QuickSteerComposer.tsx
│   │   ├── Members/
│   │   │   ├── MembersTab.tsx
│   │   │   ├── MemberCard.tsx
│   │   │   ├── SwitchModelModal.tsx
│   │   │   └── KillMemberModal.tsx
│   │   └── Graph/
│   │       ├── GraphTab.tsx
│   │       ├── SwarmGraphCanvas.tsx   # D3-force simulation + Preact SVG nodes/edges/pulses
│   │       ├── NodeGlyph.tsx          # 4 shapes theo MemberRole + 4 state rings
│   │       ├── DirectedEdge.tsx       # Quadratic Bézier + weight + badge + packet pulse
│   │       ├── ReplayScrubber.tsx     # Play/Pause/Step/Speed/Live + event markers
│   │       └── GraphInspectorDrawer.tsx
│   └── utils/
│       ├── mentions.ts                # Highlight & parse @mention tokens matching core regex
│       ├── format.ts                  # Relative time, seq formatting, path truncation
│       └── theme.ts                   # Theme precedence resolver (HostContext > query > system)
└── tests/
    ├── replay-engine.test.ts          # Unit tests determinism cho cả 17 EventType
    ├── task-views.test.tsx            # Smoke tests Checklist / Kanban / DAG
    ├── board-and-members.test.tsx     # Filter, virtualizer, diff, KillMemberModal guard
    ├── mcp-app-transport.test.ts      # Mock window.postMessage harness (zero fetch/WS)
    ├── web-transport.test.ts          # Gap catch-up, dedup, reconnect backoff
    ├── inline-html.test.ts            # Contract test cho HTML tĩnh html_render
    └── responsive.spec.ts             # Playwright viewports 360/420/520/1280/1440px
```

### 1.4 Scripts `ui/package.json`

```json
{
  "name": "t3-swarm-ui",
  "private": true,
  "type": "module",
  "engines": { "node": ">=24.0.0", "pnpm": ">=9.0.0" },
  "scripts": {
    "dev": "vite --host 127.0.0.1 --port 5173",
    "build": "pnpm run build:spa && pnpm run build:mcp-app",
    "build:spa": "vite build --config vite.config.ts",
    "build:mcp-app": "vite build --config vite.mcp-app.config.ts",
    "typecheck": "tsc --noEmit",
    "test": "vitest run",
    "test:e2e": "playwright test",
    "check:size": "node scripts/check-size.mjs"
  }
}
```

### 1.5 Quy trình `build.rs` & Nhúng qua `rust-embed` vào `t3-swarm-server`

Cả hai bản build (`ui/dist/index.html` + `assets/*` và `ui/dist/mcp-app.html`) được nhúng trực tiếp vào binary `t3-swarm` thông qua crate `rust-embed` trong `crates/t3-swarm-server`.

#### Thiết kế `crates/t3-swarm-server/build.rs`

```rust
use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let ui_dir = manifest_dir.join("../../ui");
    let dist_dir = ui_dir.join("dist");
    let spa_index = dist_dir.join("index.html");
    let mcp_app_html = dist_dir.join("mcp-app.html");

    // Theo dõi thay đổi UI khi cargo build lại
    println!("cargo:rerun-if-changed={}", ui_dir.join("src").display());
    println!("cargo:rerun-if-changed={}", ui_dir.join("index.html").display());
    println!("cargo:rerun-if-changed={}", ui_dir.join("mcp-app.html").display());
    println!("cargo:rerun-if-changed={}", ui_dir.join("package.json").display());
    println!("cargo:rerun-if-changed={}", ui_dir.join("vite.config.ts").display());
    println!("cargo:rerun-if-changed={}", ui_dir.join("vite.mcp-app.config.ts").display());
    println!("cargo:rerun-if-env-changed=T3_SWARM_SKIP_UI_BUILD");
    println!("cargo:rerun-if-env-changed=T3_SWARM_BUILD_UI");

    let skip = env::var("T3_SWARM_SKIP_UI_BUILD").as_deref() == Ok("1");
    let force = env::var("T3_SWARM_BUILD_UI").as_deref() == Ok("1");
    let is_release = env::var("PROFILE").as_deref() == Ok("release");
    let artifacts_exist = spa_index.is_file() && mcp_app_html.is_file();

    if !skip && (force || !artifacts_exist || is_release) {
        let pnpm = if cfg!(windows) { "pnpm.cmd" } else { "pnpm" };
        let status = Command::new(pnpm)
            .args(["run", "build"])
            .current_dir(&ui_dir)
            .status()
            .expect("Không tìm thấy pnpm. Cài đặt Node 24+ và pnpm hoặc đặt T3_SWARM_SKIP_UI_BUILD=1");
        if !status.success() {
            panic!("Build UI frontend thất bại (exit: {:?})", status.code());
        }
    }

    if is_release && (!spa_index.is_file() || !mcp_app_html.is_file()) {
        panic!("Release build yêu cầu đủ ui/dist/index.html và ui/dist/mcp-app.html");
    }
}
```

> **Lưu ý dev mode:** Khi phát triển UI, lập trình viên chạy `pnpm dev` trong `ui/` và đặt biến môi trường `T3_SWARM_UI_DEV_URL=http://127.0.0.1:5173` cùng `T3_SWARM_SKIP_UI_BUILD=1` khi chạy `cargo run -p t3-swarm-cli -- serve`. Khi `T3_SWARM_UI_DEV_URL` được đặt, `ui_assets.rs` chuyển hướng/proxy yêu cầu HTML/asset sang Vite dev server để có HMR.

#### Thiết kế `crates/t3-swarm-server/src/ui_assets.rs`

```rust
use axum::http::{header, HeaderValue, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use rust_embed::RustEmbed;

#[derive(RustEmbed)]
#[folder = "../../ui/dist"]
struct UiAssets;

pub const MCP_APP_MIME: &str = "text/html;profile=mcp-app";
pub const MCP_APP_URI: &str = "ui://t3-swarm/dashboard";

/// Phục vụ asset tĩnh; mọi route không khớp file (như `/` và `/swarm/:swarm_id`) fallback về `index.html`.
pub async fn serve_spa_or_asset(uri: Uri) -> Response {
    let raw = uri.path().trim_start_matches('/');
    let is_asset = raw.starts_with("assets/") || raw.contains('.');
    let key = if raw.is_empty() || !is_asset { "index.html" } else { raw };

    if key == "mcp-app.html" {
        return StatusCode::NOT_FOUND.into_response(); // Chỉ expose qua MCP resource ui://t3-swarm/dashboard
    }

    match UiAssets::get(key) {
        Some(file) => {
            let mime = mime_guess::from_path(key).first_or_octet_stream();
            let cache = if raw.starts_with("assets/") {
                "public, max-age=31536000, immutable"
            } else {
                "no-cache"
            };
            let etag = format!("\"{}\"", hex::encode(file.metadata.sha256_hash()));
            (
                StatusCode::OK,
                [
                    (header::CONTENT_TYPE, HeaderValue::from_str(mime.as_ref()).unwrap()),
                    (header::CACHE_CONTROL, HeaderValue::from_static(cache)),
                    (header::ETAG, HeaderValue::from_str(&etag).unwrap()),
                ],
                file.data,
            )
                .into_response()
        }
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

/// Trả nội dung HTML self-contained cho MCP resource `ui://t3-swarm/dashboard`.
pub fn get_mcp_app_html() -> Option<String> {
    UiAssets::get("mcp-app.html")
        .and_then(|f| std::str::from_utf8(&f.data).ok().map(str::to_owned))
}
```

**Thứ tự ưu tiên route trong Axum Router (`t3-swarm-server`):**
1. `/mcp` (`POST / GET / DELETE`)
2. `/healthz` (`GET`)
3. `/api/v1/swarms` (`GET`)
4. `/api/v1/swarms/:id/snapshot` (`GET`)
5. `/api/v1/swarms/:id/events` (`GET`, query `since_seq=<n>`)
6. `/api/v1/swarms/:id/control` (`POST`)
7. `/api/v1/swarms/:id/inline-html` (`GET`)
8. `/api/v1/swarms/:id/ws` (`WS`, query `since_seq=<n>`)
9. `/` và `/swarm/:swarm_id` (`GET` → `serve_spa_or_asset`)
10. Fallback `/assets/*` (`GET` → `serve_spa_or_asset`)

---

## 2. Hệ thống Design Tokens & Dark/Light Theme (Khớp T3 Code)

### 2.1 `ui/src/styles/tokens.css`

Toàn bộ component và SVG node/edge **bắt buộc** dùng CSS custom properties bên dưới (không hard-code mã hex trong component TSX) để tự động thích ứng Light/Dark mode và kế thừa theme từ T3 Code khi chạy trong `McpAppFrame`.

```css
/* ===== Light Mode (mặc định khi prefers-color-scheme: light) ===== */
:root,
[data-theme="light"] {
  color-scheme: light;

  /* Core surfaces & typography */
  --background: #ffffff;
  --foreground: #0f172a;
  --card: #f8fafc;
  --card-foreground: #0f172a;
  --muted: #f1f5f9;
  --muted-foreground: #64748b;
  --border: #e2e8f0;

  /* Brand & interactive states */
  --primary: #2563eb;
  --primary-foreground: #f8fafc;
  --accent: #eff6ff;
  --accent-foreground: #1d4ed8;

  /* Semantic statuses */
  --success: #16a34a;
  --success-foreground: #ffffff;
  --warning: #d97706;
  --warning-foreground: #ffffff;
  --destructive: #dc2626;
  --destructive-foreground: #ffffff;

  /* Data visualization palette (6 màu tách biệt tương phản cao) */
  --chart-1: #2563eb; /* coordinator / blue */
  --chart-2: #0d9488; /* worker / teal */
  --chart-3: #7c3aed; /* verifier / violet */
  --chart-4: #d97706; /* monitor / amber */
  --chart-5: #0891b2; /* edge / mention / cyan */
  --chart-6: #db2777; /* user / steer / rose */

  /* Shape & Typography */
  --radius: 0.5rem;
  --font-sans: ui-sans-serif, system-ui, -apple-system, "Segoe UI", Roboto, "Helvetica Neue", Arial, sans-serif;
  --font-mono: ui-monospace, SFMono-Regular, "Cascadia Code", "JetBrains Mono", Menlo, Consolas, monospace;

  /* Elevation & subtle motion */
  --shadow-popover: 0 8px 24px rgba(15, 23, 42, 0.12);
  --surface-overlay: rgba(15, 23, 42, 0.45);
}

/* ===== Dark Mode (tự động hoặc [data-theme="dark"]) ===== */
@media (prefers-color-scheme: dark) {
  :root:not([data-theme="light"]) {
    color-scheme: dark;
    --background: #0b0d12;
    --foreground: #f1f5f9;
    --card: #121620;
    --card-foreground: #f1f5f9;
    --muted: #1b2130;
    --muted-foreground: #94a3b8;
    --border: #262e40;

    --primary: #3b82f6;
    --primary-foreground: #0b0d12;
    --accent: #172554;
    --accent-foreground: #bfdbfe;

    --success: #22c55e;
    --success-foreground: #052e16;
    --warning: #f59e0b;
    --warning-foreground: #451a03;
    --destructive: #ef4444;
    --destructive-foreground: #450a0a;

    --chart-1: #60a5fa;
    --chart-2: #2dd4bf;
    --chart-3: #a78bfa;
    --chart-4: #fbbf24;
    --chart-5: #22d3ee;
    --chart-6: #f472b6;

    --shadow-popover: 0 10px 28px rgba(0, 0, 0, 0.55);
    --surface-overlay: rgba(2, 6, 23, 0.7);
  }
}

[data-theme="dark"] {
  color-scheme: dark;
  --background: #0b0d12;
  --foreground: #f1f5f9;
  --card: #121620;
  --card-foreground: #f1f5f9;
  --muted: #1b2130;
  --muted-foreground: #94a3b8;
  --border: #262e40;

  --primary: #3b82f6;
  --primary-foreground: #0b0d12;
  --accent: #172554;
  --accent-foreground: #bfdbfe;

  --success: #22c55e;
  --success-foreground: #052e16;
  --warning: #f59e0b;
  --warning-foreground: #451a03;
  --destructive: #ef4444;
  --destructive-foreground: #450a0a;

  --chart-1: #60a5fa;
  --chart-2: #2dd4bf;
  --chart-3: #a78bfa;
  --chart-4: #fbbf24;
  --chart-5: #22d3ee;
  --chart-6: #f472b6;

  --shadow-popover: 0 10px 28px rgba(0, 0, 0, 0.55);
  --surface-overlay: rgba(2, 6, 23, 0.7);
}
```

### 2.2 Thứ tự ưu tiên đồng bộ Theme (3 tầng)

1. **SEP-1865 `HostContext` (chỉ trong MCP App):** Khi nhận `ui/initialize` response hoặc `ui/notifications/host-context-changed`, áp dụng `hostContext.theme` lên `document.documentElement.dataset.theme` và ghi đè trực tiếp các biến CSS tồn tại trong `hostContext.styles.variables` (allowlist chỉ các token hợp lệ bắt đầu bằng `--` ở mục 2.1 để chặn injection).
2. **Override người dùng (Preview Panel / Browser):** Query param `?theme=dark|light` (ưu tiên cho link mở từ T3 Code), sau đó `localStorage.getItem("t3-swarm:theme")`.
3. **Hệ điều hành:** `window.matchMedia("(prefers-color-scheme: dark)")` (lắng nghe event `change` khi ở chế độ `system`).

### 2.3 Bảng ánh xạ Semantic màu sắc

| Enum / Khái niệm | Giá trị | Token màu |
| --- | --- | --- |
| `MemberRole` | `coordinator` | `--chart-1` |
| `MemberRole` | `worker` | `--chart-2` |
| `MemberRole` | `verifier` | `--chart-3` |
| `MemberRole` | `monitor` | `--chart-4` |
| `MemberState` | `active` | `--success` |
| `MemberState` | `waiting` | `--muted-foreground` |
| `MemberState` | `paused_quota` | `--warning` |
| `MemberState` | `killed` | `--destructive` (kèm opacity `0.45` & nét đứt) |
| `TaskStatus` | `pending` | `--muted-foreground` |
| `TaskStatus` | `in_progress` | `--primary` |
| `TaskStatus` | `in_review` | `--chart-3` |
| `TaskStatus` | `blocked` | `--warning` |
| `TaskStatus` | `done` | `--success` |
| `TaskStatus` | `cancelled` | `--destructive` |
| `PostKind` | `brief` | `--chart-1` |
| `PostKind` | `update` | `--chart-2` |
| `PostKind` | `question` | `--chart-5` |
| `PostKind` | `review` | `--chart-3` |
| `PostKind` | `verdict` | `--success` / `--destructive` (tùy nội dung pass/fail) |
| `PostKind` | `alert` | `--warning` |
| `PostKind` | `user` | `--chart-6` |
| `PostKind` | `system` | `--muted-foreground` |

---

## 3. Canonical Frontend Domain & Wire Contracts

### 3.1 `ui/src/types/domain.ts`

```ts
// Branded IDs & Monotonic Clocks (khớp 00-conventions.md Mục 3)
export type SwarmId = `swm_${string}`;   // swm_<12-char-lowercase-alnum>
export type MemberId = `mem_${string}`;  // mem_<12-char-lowercase-alnum>
export type MemberName = string;         // ^[a-z0-9][a-z0-9_-]{0,23}$ (reserved: all, system)
export type TaskId = `tsk_${string}`;    // tsk_<short>
export type PostSeq = number;            // i64 đơn điệu tăng per swarm (1, 2, 3, ...)
export type EventSeq = number;           // i64 đơn điệu tăng per swarm — authoritative clock
export type IsoTimestamp = string;       // RFC3339 UTC

// 6 Canonical Enums (JSON snake_case — khớp 00-conventions.md Mục 4)
export type SwarmStatus = 'active' | 'paused' | 'completed' | 'closed';
export type MemberRole = 'coordinator' | 'worker' | 'verifier' | 'monitor';
export type MemberState = 'active' | 'waiting' | 'paused_quota' | 'killed';
export type WorkspaceMode = 'shared' | 'worktree';
export type PostKind =
  | 'brief'
  | 'update'
  | 'question'
  | 'review'
  | 'verdict'
  | 'alert'
  | 'user'
  | 'system';
export type TaskStatus =
  | 'pending'
  | 'in_progress'
  | 'in_review'
  | 'blocked'
  | 'done'
  | 'cancelled';

// Domain Records
export interface SwarmRecord {
  swarm_id: SwarmId;
  title: string;
  goal: string;
  status: SwarmStatus;
  repo_path?: string;
  default_branch?: string;
  max_bounce_budget?: number;
  bounce_count?: number;
  created_at: IsoTimestamp;
  updated_at: IsoTimestamp;
  closed_at?: IsoTimestamp | null;
}

export interface MemberRecord {
  member_id: MemberId;
  swarm_id: SwarmId;
  name: MemberName;
  role: MemberRole;
  state: MemberState;
  provider: string;            // vd: "openai", "anthropic", "google"
  model: string;               // vd: "gpt-5", "claude-sonnet-4", "gemini-2.5-pro"
  workspace_mode: WorkspaceMode;
  worktree_path?: string | null;
  branch?: string | null;
  has_unlanded_changes?: boolean; // phục vụ cảnh báo khi kill member
  t3_thread_id?: string | null;
  t3_thread_link?: string | null; // verbatim link từ T3 Code
  current_task_id?: TaskId | null;
  last_post_seq: PostSeq;
  pending_approvals: number;
  quota_reason?: string | null;
  created_at: IsoTimestamp;
  updated_at: IsoTimestamp;
  killed_at?: IsoTimestamp | null;
}

export interface BoardPostRecord {
  post_seq: PostSeq;
  swarm_id: SwarmId;
  author_name: MemberName | 'user' | 'system';
  author_role?: MemberRole | null;
  author_provider?: string | null;
  author_model?: string | null;
  kind: PostKind;
  body: string;
  mentions: MemberName[];      // đã parse ở core, có thể chứa 'all'
  task_id?: TaskId | null;
  diff_patch?: string | null;  // unified diff hoặc code block tùy chọn
  reply_to_seq?: PostSeq | null;
  created_at: IsoTimestamp;
}

export interface TaskRecord {
  task_id: TaskId;
  swarm_id: SwarmId;
  title: string;
  description?: string | null;
  status: TaskStatus;
  owner?: MemberName | null;
  verifier?: MemberName | null;
  owned_files: string[];
  attempt: number;
  max_attempts: number;
  last_post_seq?: PostSeq | null;
  created_at: IsoTimestamp;
  updated_at: IsoTimestamp;
}

export interface TaskDependency {
  swarm_id: SwarmId;
  task_id: TaskId;             // task bị phụ thuộc (downstream)
  depends_on_task_id: TaskId;  // task tiên quyết (upstream)
  created_at?: IsoTimestamp;
}

export interface SwarmSnapshot {
  swarm: SwarmRecord;
  members: MemberRecord[];
  posts: BoardPostRecord[];
  tasks: TaskRecord[];
  dependencies: TaskDependency[];
  latest_post_seq: PostSeq;
  latest_event_seq: EventSeq;
  server_time: IsoTimestamp;
}

// 17 Canonical EventType (khớp 00-conventions.md Mục 4)
export type EventType =
  | 'swarm.created'
  | 'swarm.updated'
  | 'swarm.paused'
  | 'swarm.resumed'
  | 'swarm.closed'
  | 'member.added'
  | 'member.updated'
  | 'member.state_changed'
  | 'member.model_switched'
  | 'member.killed'
  | 'board.posted'
  | 'task.created'
  | 'task.updated'
  | 'task.dep_added'
  | 'task.dep_removed'
  | 'monitor.nudged'
  | 'budget.exceeded';

interface EventEnvelope<T extends EventType, P> {
  event_seq: EventSeq;
  swarm_id: SwarmId;
  type: T;
  actor: MemberName | 'user' | 'system';
  payload: P;
  ts: IsoTimestamp;
}

export type SwarmEvent =
  | EventEnvelope<'swarm.created', { swarm: SwarmRecord }>
  | EventEnvelope<'swarm.updated', { patch: Partial<SwarmRecord> }>
  | EventEnvelope<'swarm.paused', { reason?: string }>
  | EventEnvelope<'swarm.resumed', { reason?: string }>
  | EventEnvelope<'swarm.closed', { status: 'completed' | 'closed'; summary?: string }>
  | EventEnvelope<'member.added', { member: MemberRecord }>
  | EventEnvelope<'member.updated', { member_id: MemberId; name: MemberName; patch: Partial<MemberRecord> }>
  | EventEnvelope<'member.state_changed', {
      member_id: MemberId;
      name: MemberName;
      from_state: MemberState;
      to_state: MemberState;
      reason?: string;
    }>
  | EventEnvelope<'member.model_switched', {
      member_id: MemberId;
      name: MemberName;
      from_provider: string;
      from_model: string;
      to_provider: string;
      to_model: string;
      reason?: string;
    }>
  | EventEnvelope<'member.killed', {
      member_id: MemberId;
      name: MemberName;
      reason?: string;
      had_unlanded_changes?: boolean;
    }>
  | EventEnvelope<'board.posted', { post: BoardPostRecord }>
  | EventEnvelope<'task.created', { task: TaskRecord }>
  | EventEnvelope<'task.updated', { task_id: TaskId; patch: Partial<TaskRecord> }>
  | EventEnvelope<'task.dep_added', { task_id: TaskId; depends_on_task_id: TaskId }>
  | EventEnvelope<'task.dep_removed', { task_id: TaskId; depends_on_task_id: TaskId }>
  | EventEnvelope<'monitor.nudged', {
      monitor_name: MemberName;
      target_names: MemberName[];
      reason: string;
      stalled_since_seq?: EventSeq;
      post_seq?: PostSeq;
    }>
  | EventEnvelope<'budget.exceeded', {
      scope: 'swarm' | 'pair' | 'task';
      target?: string;
      limit: number;
      current: number;
      task_id?: TaskId;
    }>;
```

### 3.2 `ui/src/types/api.ts`

```ts
import type {
  EventSeq,
  MemberName,
  PostKind,
  SwarmEvent,
  SwarmId,
  SwarmRecord,
  TaskId,
} from './domain';

export interface SwarmListItem {
  swarm_id: SwarmId;
  title: string;
  status: SwarmRecord['status'];
  active_members: number;
  total_members: number;
  done_tasks: number;
  total_tasks: number;
  pending_approvals: number;
  latest_event_seq: EventSeq;
  updated_at: string;
}

export interface EventsPageResponse {
  swarm_id: SwarmId;
  since_seq: EventSeq;
  latest_event_seq: EventSeq;
  events: SwarmEvent[];
  has_more: boolean;
}

// Payload gửi tới POST /api/v1/swarms/:id/control (và ánh xạ sang MCP tool swarm_control)
export type ControlAction =
  | { action: 'pause_all'; reason?: string }
  | { action: 'resume_all'; reason?: string }
  | { action: 'close'; status?: 'completed' | 'closed'; summary?: string }
  | {
      action: 'user_post';
      body: string;
      mentions?: MemberName[];
      kind?: Extract<PostKind, 'user' | 'alert' | 'brief'>;
      task_id?: TaskId;
    }
  | { action: 'kill_member'; name: MemberName; reason?: string; force_unlanded?: boolean }
  | {
      action: 'switch_model';
      name: MemberName;
      provider: string;
      model: string;
      reason?: string;
    };

export interface ControlResponse {
  ok: boolean;
  latest_event_seq: EventSeq;
  message?: string;
}

// WebSocket server -> client frames trên WS /api/v1/swarms/:id/ws?since_seq=<n>
export type WsServerFrame =
  | { type: 'event'; event: SwarmEvent }
  | { type: 'batch'; events: SwarmEvent[]; latest_event_seq: EventSeq }
  | { type: 'ping'; ts: string }
  | { type: 'resync_required'; reason: string; latest_event_seq: EventSeq }
  | { type: 'error'; code: string; message: string };

// WebSocket client -> server frames
export type WsClientFrame =
  | { type: 'pong' }
  | { type: 'ack'; seq: EventSeq };
```

---

## 4. Dual-Surface Transport Adapter (`src/transport/`) & Inline Chat Snapshot

### 4.1 Interface thống nhất (`src/transport/interface.ts`) & Auto-Detect (`src/transport/detect.ts`)

Mọi component UI chỉ tương tác với interface `SwarmTransport`, không bao giờ gọi `fetch`, `WebSocket`, hay `postMessage` trực tiếp.

```ts
export type TransportSurface = 'web' | 'mcp-app';

export type ConnectionState =
  | 'connecting'
  | 'connected'
  | 'catching_up'
  | 'reconnecting'
  | 'degraded_polling'
  | 'disconnected';

export interface SwarmTransport {
  readonly surface: TransportSurface;
  listSwarms(): Promise<SwarmListItem[]>;
  getSnapshot(swarmId: SwarmId): Promise<SwarmSnapshot>;
  getEvents(swarmId: SwarmId, sinceSeq: EventSeq): Promise<EventsPageResponse>;
  sendControl(swarmId: SwarmId, command: ControlAction): Promise<ControlResponse>;
  subscribe(swarmId: SwarmId, sinceSeq: EventSeq, handlers: TransportHandlers): Unsubscribe;
  openExternalLink(url: string): Promise<void>;
  notifySizeChanged?(heightPx: number): void; // chỉ dùng trong MCP App
  dispose(): void;
}

export interface TransportHandlers {
  onStateChange(state: ConnectionState, detail?: string): void;
  onEvents(events: SwarmEvent[]): void;
  onSnapshotRefreshRequired(reason: string): void;
  onHostContextChange?(ctx: McpHostContext): void; // MCP App theme/viewport
  onInitialToolResult?(swarmId: SwarmId, snapshot?: SwarmSnapshot): void;
  onError(err: TransportError): void;
}
```

Quy tắc `detectSurface()` trong `src/transport/detect.ts`:
1. Nếu entrypoint là `mcp-app-main.tsx` (build flag `__T3_SWARM_SURFACE__ === 'mcp-app'`), luôn chọn `McpAppTransport`.
2. Nếu build SPA chuẩn nhưng đang nằm trong iframe sandboxed không cùng origin (`window.parent !== window` và `?surface=mcp-app`), fallback sang `McpAppTransport`.
3. Ngược lại chọn `WebTransport`.

```mermaid
sequenceDiagram
    participant UI as Preact App / Signals Store
    participant WT as WebTransport (Preview/Browser)
    participant MT as McpAppTransport (SEP-1865 Iframe)
    participant Srv as t3-swarm-server (axum + rmcp)
    participant Host as T3 Code Host (McpAppFrame)

    Note over UI,Srv: Chế độ 1 — Preview Panel / Browser
    UI->>WT: getSnapshot(swarmId)
    WT->>Srv: GET /api/v1/swarms/:id/snapshot
    Srv-->>WT: SwarmSnapshot (latest_event_seq = N)
    WT->>Srv: WS /api/v1/swarms/:id/ws?since_seq=N
    Srv-->>WT: event (N+1), event (N+3) [gap!]
    WT->>Srv: GET /api/v1/swarms/:id/events?since_seq=N
    Srv-->>WT: [N+1, N+2, N+3] (dedup & apply in order)
    UI->>WT: sendControl(cmd)
    WT->>Srv: POST /api/v1/swarms/:id/control

    Note over UI,Host: Chế độ 2 — MCP App (ui://t3-swarm/dashboard)
    MT->>Host: postMessage ui/initialize (JSON-RPC 2.0)
    Host-->>MT: HostContext (theme, styles.variables)
    MT->>Host: postMessage ui/notifications/initialized
    Host-->>MT: ui/notifications/tool-result (swarm_open_ui)
    MT->>Host: tools/call swarm_get / swarm_board_read / swarm_task_list
    Host->>Srv: MCP /mcp (Streamable HTTP)
    Srv-->>Host: JSON tool result
    Host-->>MT: JSON-RPC result
    UI->>MT: sendControl(cmd)
    MT->>Host: tools/call swarm_control
```

### 4.2 Chế độ 1 — Preview Panel / Browser (`src/transport/web-transport.ts`)

1. **Hydration ban đầu:**
   - Gọi song song `GET /api/v1/swarms` (nạp Swarm Switcher) và `GET /api/v1/swarms/:id/snapshot` (nếu route là `/swarm/:swarm_id`; nếu `/` thì tự chọn swarm `active` cập nhật gần nhất).
   - Nạp nền toàn bộ lịch sử sự kiện qua `GET /api/v1/swarms/:id/events?since_seq=0` (phân trang theo `has_more`) để sẵn sàng cho **Deterministic Replay** mà không chặn lần render đầu của Live view.
2. **Realtime WebSocket:**
   - Mở `ws://127.0.0.1:<port>/api/v1/swarms/:id/ws?since_seq=<latest_event_seq>` (tự đổi `wss:` nếu trang chạy qua `https:`).
   - Bảo mật loopback: khi server phát hành phiên URL chứa token ngắn hạn (`?token=...`) hoặc `HttpOnly; SameSite=Strict` session cookie trên loopback, `WebTransport` đính kèm `Authorization: Bearer <token>` (hoặc cookie mặc định) cho `POST /api/v1/swarms/:id/control` và WS handshake; không lưu bearer token dài hạn vào `localStorage`.
3. **Thuật toán phát hiện gap, buffering & catch-up (bắt buộc):**
   - Duy trì `lastAppliedSeq` (khởi tạo từ `snapshot.latest_event_seq`) và `gapBuffer: SwarmEvent[]`.
   - Khi nhận `event` với `e.event_seq`:
     - Nếu `e.event_seq <= lastAppliedSeq`: **bỏ qua** (idempotent deduplication).
     - Nếu `e.event_seq === lastAppliedSeq + 1`: apply ngay, tăng `lastAppliedSeq`, rồi xả liên tiếp các phần tử kế tiếp nếu có sẵn trong `gapBuffer`.
     - Nếu `e.event_seq > lastAppliedSeq + 1`: đẩy `e` vào `gapBuffer`, chuyển trạng thái sang `catching_up`, và (nếu chưa có request catch-up đang chạy) gọi `GET /api/v1/swarms/:id/events?since_seq=<lastAppliedSeq>`. Khi về, gộp kết quả + `gapBuffer`, sắp xếp theo `event_seq`, deduplicate, apply tuần tự.
   - Nếu nhận frame `resync_required` (vd event log quá cũ/bị trim), gọi lại `getSnapshot(swarmId)` và đặt lại `lastAppliedSeq`.
4. **Auto-reconnect với Exponential Backoff + Jitter:**
   - Công thức: `delay = min(15_000, 500 * 2^attempt) * (0.8 + random() * 0.4)` (tức ~`0.5s`, `1s`, `2s`, `4s`, `8s`, trần `15s` với jitter ±20%).
   - Reset `attempt = 0` khi nhận được message hợp lệ đầu tiên sau kết nối.
   - Lắng nghe `window.addEventListener('online')` và `document.addEventListener('visibilitychange')`: khi quay lại foreground hoặc có mạng, hủy timer backoff và reconnect ngay kèm `since_seq=<lastAppliedSeq>`.
   - Sau 5 lần reconnect liên tiếp thất bại, tạm chuyển indicator sang `degraded_polling` (poll `events?since_seq=` mỗi 5s) trong khi vẫn tiếp tục thử WS mỗi 15s.

### 4.3 Chế độ 2 — MCP App (`src/transport/mcp-app-transport.ts`, `ui://t3-swarm/dashboard`)

Hoạt động hoàn toàn an toàn bên trong `McpAppFrame` sandboxed iframe với CSP nghiêm ngặt:

```http
Content-Security-Policy: default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data:; connect-src 'none'; frame-ancestors *
```

- **Tuyệt đối không** gọi `fetch()`, `XMLHttpRequest`, hay `new WebSocket()` tới `127.0.0.1` trong chế độ này (tránh lỗi bị sandbox/CSP chặn và không rò rỉ yêu cầu mạng).
- Giao tiếp duy nhất: `window.parent.postMessage(jsonRpcMessage, hostOrigin)` (chỉ chấp nhận message từ `event.source === window.parent`; khóa `hostOrigin` ngay sau response `ui/initialize` hợp lệ đầu tiên).

#### Bắt tay & Notification chuẩn SEP-1865 (`io.modelcontextprotocol/ui`)

| Chiều | Method | Mục đích |
| --- | --- | --- |
| App → Host | `ui/initialize` | Khai báo `appInfo: { name: "t3-swarm-dashboard", version: "1.0.0" }`, `protocolVersion`, `capabilities: {}` |
| Host → App | *(response)* | Trả `hostContext` (`theme`, `styles.variables`, `viewport`, `platform`) |
| App → Host | `ui/notifications/initialized` | Báo app đã sẵn sàng nhận dữ liệu |
| Host → App | `ui/notifications/tool-input` | Nhận tham số gọi `swarm_open_ui` (vd `{ swarm_id }`) |
| Host → App | `ui/notifications/tool-result` | Nhận structuredContent ban đầu từ `swarm_open_ui` (render tức thì, 0 round-trip thêm) |
| Host → App | `ui/notifications/host-context-changed` | Cập nhật live Dark/Light theme, CSS variables, kích thước container |
| App → Host | `ui/notifications/size-changed` | Báo chiều cao nội dung (debounce `120ms`, giới hạn tối đa để tránh layout thrash) |
| App → Host | `ui/open-link` | Yêu cầu T3 Code mở liên kết ngoài hoặc deep-link thread T3 an toàn |

#### Bảng ánh xạ thao tác UI ↔ MCP Tool Calls (`tools/call`) / Resource Read (`resources/read`)

| Thao tác trên `SwarmTransport` | Lệnh gửi qua JSON-RPC `postMessage` | Ghi chú |
| --- | --- | --- |
| `listSwarms()` | `tools/call` → `swarm_list` | Dùng cho Swarm Switcher |
| `getSnapshot(swarmId)` | `resources/read` → `swarm://<swarm_id>/snapshot` *(fallback: gọi song song `swarm_get` + `swarm_board_read` + `swarm_task_list`)* | Đảm bảo tương thích host chỉ hỗ trợ `tools/call` |
| `getEvents(swarmId, sinceSeq)` | `tools/call` → `swarm_get` với `{ swarm_id, include_events: true, since_seq }` *(nếu server trả events trong `_meta` hoặc field `events`)* | Khi không có delta event riêng, dùng `swarm_board_read(since_seq)` + `swarm_task_list` để tạo event tổng hợp cục bộ; hiển thị badge `"Replay (snapshot)"` nếu thiếu event log chi tiết |
| `sendControl(swarmId, { action: 'pause_all' \| 'resume_all' \| 'close' \| 'kill_member' \| 'switch_model' \| 'user_post' })` | `tools/call` → `swarm_control` *(riêng `user_post` có thể dùng trực tiếp `swarm_control` với `action: "user_post"` để đồng nhất)* | Luôn gửi qua host để kế thừa cơ chế xác nhận/approval của T3 Code |
| Refresh nhanh trạng thái | `tools/call` → `swarm_status` + `swarm_board_read` + `swarm_task_list` | Adaptive polling |

**Chính sách Adaptive Polling & Circuit Breaker (trong MCP App):**
- Khi swarm `active` và tab iframe visible (`document.visibilityState === 'visible'`): poll mỗi `2_000 ms`.
- Khi tab hidden hoặc swarm ở trạng thái `paused`: giãn lên `10_000 ms`.
- Khi swarm `completed` hoặc `closed`: **dừng polling**, chỉ refresh thủ công hoặc khi host gửi notification mới.
- **In-flight guard:** không phát request poll mới nếu request cùng loại trước đó chưa hoàn tất.
- **Timeout & Circuit breaker:** mỗi JSON-RPC request timeout sau `8_000 ms`; nếu 3 chu kỳ poll liên tiếp lỗi thì chuyển sang `disconnected` và hiển thị nút `Retry`.

### 4.4 Chế độ 3 — Inline Chat Snapshot (`GET /api/v1/swarms/:id/inline-html` cho `html_render`)

Endpoint `GET /api/v1/swarms/:id/inline-html` do `t3-swarm-server` render server-side thành **HTML tĩnh self-contained** tương thích trực tiếp với tool `html_render` của T3 Code.

**Ràng buộc bắt buộc của `html_render`:**
- **Không external assets:** zero `<script src>`, `<link href>`, webfont, hay ảnh remote; inline toàn bộ CSS trong `<style>`.
- **Zero JS required:** hiển thị đầy đủ chỉ bằng HTML + CSS + inline `<svg>`.
- **Không background ngoài:** `html, body { background: transparent; margin: 0; padding: 0; }`.
- **Fluid width & không overflow ngang:** `.swarm-card { width: 100%; max-width: 100%; box-sizing: border-box; }` hoạt động đẹp từ `360px` đến `900px+`.
- **Chiều cao tự giãn:** tuyệt đối không dùng `height: 100vh`, `max-height` kèm `overflow-y: auto` tạo scroll trap trong khung chat.
- **Dark/Light tự động:** nhúng `@media (prefers-color-scheme: dark)` dùng đúng tên CSS tokens ở Mục 2.1.
- **Escaping XSS nghiêm ngặt:** escape HTML toàn bộ `title`, `goal`, `body`, `owned_files`, `branch`.

```text
+------------------------------------------------------------------------+
| [HEX] Auth Refactor Swarm   ● ACTIVE    evt #142   3/5 done (60%)      |
| Active: 2  |  Waiting: 1  |  Paused: 0  |  Killed: 0  |  ! 1 approval  |
+------------------------------------------------------------------------+
| [████████████████████████░░░░░░░░░░░░░░░░]  3 done · 1 review · 1 prog |
+-----------------------------------+------------------------------------+
| Topology (static inline SVG)      | Tasks (top 5, compact)             |
|        [coordinator]              | ✓ tsk_01 Schema migration  @db     |
|        /     |      \             | ◉ tsk_02 Auth API    @api [2/3]    |
|    (api)━━(verifier) (monitor)    | ◎ tsk_03 UI guard    @ui  [1/3]    |
|       \     /                     | ◌ tsk_04 E2E tests   @qa  [0/3]    |
+-----------------------------------+------------------------------------+
| Recent Board Posts (latest 3–5)                                        |
| #42 [verdict]  @verifier -> @api: LGTM sau khi sửa nil check.          |
| #41 [review]   @api -> @verifier: Đã push patch trên branch feat/auth. |
| #40 [update]   @coordinator -> @all: Hoàn tất Phase 1, chuyển Phase 2. |
+------------------------------------------------------------------------+
| Snapshot at 2026-12-28T15:20:00Z · Mở Dashboard: http://127.0.0.1:4731 |
+------------------------------------------------------------------------+
```

---

## 5. Đặc tả UI/UX & TypeScript Component Interfaces (Layout, Global Header, Tab 1–3)

### 5.1 Responsive Breakpoints & Wireframe Tổng thể

| Breakpoint | Chiều rộng | Bối cảnh sử dụng | Bố cục |
| --- | --- | --- | --- |
| `narrow` | `< 560px` | T3 Preview Panel hẹp (`360–520px`), inline iframe | Header xếp 2 hàng gọn; 4 tab dạng underline cuộn ngang; Kanban xếp dọc/swipe; Graph Inspector mở thành bottom sheet |
| `medium` | `560–959px` | Split pane vừa | Header 1–2 hàng linh hoạt; Kanban 2 cột; Inspector dạng drawer chồng cạnh phải |
| `wide` | `>= 960px` | Browser / Desktop rộng (`1280px+`) | Header 1 hàng đầy đủ; Kanban 6 cột (hoặc ẩn cột rỗng có toggle); Graph 70% + Inspector Drawer 30% |

#### Wireframe — Desktop rộng (`>= 960px`)

```text
+---------------------------------------------------------------------------------------------------+
| [Swarm: Auth Refactor v]  [● LIVE]  |  A:2  W:1  Q:0  K:0  | [! 1 approval]  | [Pause] [Close]    |
+---------------------------------------------------------------------------------------------------+
|  [Overview & Tasks]   [Shared Board (3)]   [Members (5)]   [Graph & Replay]                       |
+---------------------------------------------------------------------------------------------------+
|  (Nội dung Tab đang chọn — chiếm toàn bộ chiều rộng, cuộn độc lập trong vùng main)                |
+---------------------------------------------------------------------------------------------------+
```

#### Wireframe — T3 Preview Panel hẹp (`360–520px`)

```text
+--------------------------------------------------+
| [Auth Refactor v]      [● LIVE]   [Pause] [•••]  |
| A:2  W:1  Q:0  K:0     [! 1 approval]            |
+--------------------------------------------------+
| Overview | Board (3) | Members | Graph           |
+--------------------------------------------------+
| (Nội dung xếp 1 cột, font compact, touch >=36px) |
| (Inspector Graph & modal mở dạng Bottom Sheet)   |
+--------------------------------------------------+
```

### 5.2 Global Header (`src/components/Header/`)

**Yêu cầu chức năng:**
- **Swarm Switcher:** dropdown liệt kê mọi swarm từ `listSwarms()`, hiển thị badge `SwarmStatus`, `done/total` tasks và số `pending_approvals`. Chuyển swarm cập nhật URL `/swarm/:swarm_id` (trên Web) hoặc state + re-subscribe (trên MCP App).
- **Mode Pill (`Live` / `Replay (#seq)`):**
  - Ở live mode: chấm xanh `--success` nhấp nháy nhẹ (tôn trọng `prefers-reduced-motion`) + chữ `Live`.
  - Khi user đang scrub trên Tab 4 hoặc xem sự kiện quá khứ: pill chuyển sang màu `--warning` hiển thị `Replay (#<seq>)` kèm nút bấm `Go Live` ngay bên cạnh để tránh hiểu nhầm trạng thái cũ là live.
- **Status Counters:** hiển thị 4 pill đếm `active`, `waiting`, `paused_quota`, `killed` (desktop hiện nhãn đầy đủ; `narrow` hiện dạng `A:2 W:1 Q:0 K:0` kèm `title` tooltip). Bấm vào pill bất kỳ sẽ nhảy sang Tab 3 và lọc nhóm tương ứng.
- **Pending Approvals Badge:** chỉ nổi bật (màu `--warning`, icon `!`) khi tổng `sum(member.pending_approvals) > 0`; bấm vào mở Tab 3 lọc member có approval đang chờ.
- **Emergency Controls:**
  - Nếu `swarm.status === 'active'`: nút **Pause All** (gửi `pause_all`).
  - Nếu `swarm.status === 'paused'`: nút **Resume** (gửi `resume_all`).
  - Nút **Close**: luôn mở `ConfirmModal` cho chọn `completed` hoặc `closed` kèm ghi chú tóm tắt tùy chọn; cảnh báo nếu còn member có `has_unlanded_changes === true`.
  - Trên `narrow`, gộp `Close` vào menu `•••` để giữ header gọn.

```ts
export interface GlobalHeaderProps {
  swarms: SwarmListItem[];
  activeSwarm: SwarmRecord | null;
  mode: 'live' | 'replay';
  replaySeq: EventSeq | null;
  latestEventSeq: EventSeq;
  connectionState: ConnectionState;
  counts: {
    active: number;
    waiting: number;
    paused_quota: number;
    killed: number;
  };
  totalPendingApprovals: number;
  onSelectSwarm(swarmId: SwarmId): void;
  onExitReplay(): void;
  onJumpToMembersFilter(filter: 'active' | 'waiting' | 'paused_quota' | 'killed' | 'approvals'): void;
  onControlAction(action: ControlAction): Promise<void>;
}

export interface SwarmSwitcherProps {
  swarms: SwarmListItem[];
  selectedSwarmId: SwarmId | null;
  onSelect(swarmId: SwarmId): void;
}

export interface StatusCountersProps {
  counts: GlobalHeaderProps['counts'];
  compact: boolean;
  onSelectState(state: MemberState): void;
}

export interface EmergencyControlsProps {
  status: SwarmStatus;
  hasUnlandedMembers: boolean;
  busy: boolean;
  compact: boolean;
  onPauseAll(): Promise<void>;
  onResumeAll(): Promise<void>;
  onClose(finalStatus: 'completed' | 'closed', summary?: string): Promise<void>;
}
```

### 5.3 Tab 1 — Overview & Task List (`src/components/Overview/`)

**Thành phần chính:**
1. **Goal Card (`GoalCard.tsx`):** hiển thị `swarm.goal`, `repo_path` + `default_branch`, đồng hồ `bounce_count / max_bounce_budget` (chuyển `--warning`/`--destructive` khi đạt ≥ 80% / 100%), và thời gian cập nhật gần nhất.
2. **Overall Progress Bar:** thanh tiến độ phân đoạn (segmented) hiển thị tỉ lệ `done` (`--success`), `in_review` (`--chart-3`), `in_progress` (`--primary`), `blocked` (`--warning`), `cancelled` (`--destructive`), `pending` (`--muted`).
3. **Segmented Switcher cho 3 chế độ xem (`TaskViewMode = 'checklist' | 'kanban' | 'dag'`):**
   - **Checklist:** danh sách phẳng sắp theo `task_id` hoặc nhóm theo `TaskStatus`. Mỗi dòng hiển thị: status icon, `task_id`, title, chips `owner` & `verifier` (bấm để focus node trên Tab 4 Graph), tags `owned_files` (rút gọn đường dẫn + cảnh báo `overlap` nếu 2 task chưa `done`/`cancelled` có chung file/glob), bộ đếm `attempt / max_attempts` (highlight `--warning` khi `attempt === max_attempts`), và nút liên kết chéo `Board` (nhảy sang Tab 2 lọc theo `task_id`).
   - **Kanban:** chia cột theo đúng 6 giá trị `TaskStatus` (`pending`, `in_progress`, `in_review`, `blocked`, `done`, `cancelled`). Cột `cancelled` có thể thu gọn mặc định khi rỗng. Trên `wide`: cuộn ngang nếu cần; trên `narrow`: hiện thanh pill chọn cột hoặc danh sách accordion theo trạng thái. Hỗ trợ read-only phản ánh chuẩn xác trạng thái từ sự kiện (không drag-drop giả lạc quan khi chưa có MCP mutation tool cho UI ngoài `swarm_control`).
   - **Dependency DAG (mini-graph):** layout phân tầng tĩnh từ `src/state/dag-layout.ts` bằng **thuật toán Kahn layering** (gán `layer = max(layer(dep)) + 1`) + **barycenter heuristic** sắp xếp thứ tự nút trong mỗi layer để giảm cắt cạnh. Vẽ bằng SVG (`<rect>` bo góc `--radius`, cạnh Bézier có mũi tên từ `depends_on_task_id` → `task_id`), đánh dấu nổi bật chuỗi phụ thuộc của task đang hover/chọn, và cảnh báo đỏ nếu dữ liệu chứa cycle.

#### Wireframe 3 chế độ xem Tab 1

```text
[Goal] Hoàn tất refactor auth middleware & test E2E        Bounce: 3/12
[████████████████░░░░░░░░░░░░] 2/5 done · 1 review · 1 in_progress · 1 blocked

View: (•) Checklist   ( ) Kanban   ( ) Dependency DAG     Filter: [All v]

--- Checklist ---
[✓] tsk_01  Thiết kế schema token    @db   [v:@verif]  [schema.sql]          1/3  [Board] [Graph]
[◎] tsk_02  Cập nhật auth guard      @api  [v:@verif]  [auth.rs !overlap]    2/3  [Board] [Graph]
[!] tsk_03  Cập nhật UI login        @ui   [v:@verif]  [auth.rs !overlap]    1/3  [Board] [Graph]

--- Kanban ---
| PENDING (0) | IN_PROGRESS (1) | IN_REVIEW (1) | BLOCKED (1) | DONE (2) | CANCELLED (0) |
|             | tsk_04 E2E      | tsk_02 Guard  | tsk_03 UI   | tsk_01.. |               |
|             | @qa  1/3        | @api 2/3      | @ui  1/3    |          |               |

--- Dependency DAG ---
  [tsk_01 Schema ✓] ──┬──> [tsk_02 Auth Guard ◎] ──┬──> [tsk_04 E2E Test ●]
                      └──> [tsk_03 UI Login !]  ───┘
```

```ts
export type TaskViewMode = 'checklist' | 'kanban' | 'dag';

export interface OverviewTabProps {
  swarm: SwarmRecord;
  tasks: TaskRecord[];
  dependencies: TaskDependency[];
  members: MemberRecord[];
  viewMode: TaskViewMode;
  selectedTaskId: TaskId | null;
  onChangeViewMode(mode: TaskViewMode): void;
  onSelectTask(taskId: TaskId | null): void;
  onOpenBoardForTask(taskId: TaskId): void;
  onFocusMemberOnGraph(name: MemberName): void;
}

export interface GoalCardProps {
  swarm: SwarmRecord;
  tasks: TaskRecord[];
}

export interface TaskItemProps {
  task: TaskRecord;
  overlappingFiles: string[];
  dependencyCount: { upstream: number; downstream: number };
  isSelected: boolean;
  onSelect(): void;
  onOpenBoard(): void;
  onFocusMember(name: MemberName): void;
}

export interface TaskDagMiniGraphProps {
  tasks: TaskRecord[];
  dependencies: TaskDependency[];
  selectedTaskId: TaskId | null;
  onSelectTask(taskId: TaskId): void;
  onOpenBoardForTask(taskId: TaskId): void;
}
```

### 5.4 Tab 2 — Shared Board (`src/components/Board/`)

**Yêu cầu chức năng:**
- **Incremental / Virtualized Feed (`VirtualPostList.tsx`):**
  - Tự viết variable-height virtualizer nhẹ (~120 dòng, zero heavy dependency) dùng `ResizeObserver` lưu cache chiều cao thực tế từng `post_seq` (mặc định ước lượng `96px`, cập nhật lại khi mở/đóng `CollapsibleDiff`).
  - Duy trì `overscan = 5` bài đăng trên/dưới viewport để cuộn mượt ở 60fps với `1.000+` bài đăng.
  - Khi thêm bài mới lúc `follow === false`, **không** làm nhảy vị trí cuộn (`scroll anchoring`).
- **Nội dung mỗi `PostCard`:**
  - Header: `#<post_seq>` (`--font-mono`), `PostKind` pill, `author_name`, badge `MemberRole` (`--chart-1..4`), chip `provider/model` nhỏ gọn, liên kết `task_id` (nếu có), timestamp tương đối (`title` = ISO UTC).
  - Body: render markdown nhẹ an toàn (code inline, list, fenced code block — không dùng `dangerouslySetInnerHTML` với HTML thô từ agent).
  - **`@mention` chips bấm được:** click chuột trái để **lọc Board** theo `to = name`; Shift+click (hoặc nút nhỏ trên tooltip) để **nhảy sang Tab 4 Graph và focus node** đó.
  - **Vạch ngăn `New` (Unread divider):** lưu `lastReadPostSeq` theo từng `swarm_id` (khởi tạo bằng `latest_post_seq` khi lần đầu mở swarm, hoặc cập nhật khi người dùng cuộn chạm đáy lúc live và tab visible). Chèn đường kẻ ngang màu `--primary` nhãn `New` ngay trước bài đăng đầu tiên có `post_seq > lastReadPostSeq`.
  - **Khối diff/code thu gọn được (`CollapsibleDiff.tsx`):** thu gọn mặc định nếu > 12 dòng, hiển thị số dòng `+added / -removed` và nút `Copy`; tô màu xanh/đỏ dựa trên `--success` / `--destructive` pha alpha nhẹ.
- **Thanh tìm kiếm & Bộ lọc (`BoardFilterBar.tsx`):** ô search toàn văn (`body` + `diff_patch` + `task_id`, debounce `150ms`), dropdown `from` (`author_name`), dropdown `to` (`@mention`), multi-select `kind` (`PostKind`), dropdown `task` (`TaskId`), nút `Clear filters`.
- **Nút bật/tắt `Follow` auto-scroll:** mặc định bật (`true`). Tự động tắt ngay khi người dùng cuộn ngược lên cách đáy `> 64px` và hiện floating pill `↓ N new` góc dưới phải; bấm pill hoặc bật lại `Follow` sẽ cuộn xuống đáy và cập nhật `lastReadPostSeq`.
- **Ô nhập User Quick-Post / Steer (`QuickSteerComposer.tsx`):**
  - Gửi lệnh `{ action: 'user_post', body, mentions, kind, task_id }` qua `transport.sendControl()` (`POST /api/v1/swarms/:id/control` trên Web, `swarm_control` trên MCP App).
  - Hỗ trợ autocomplete `@mention` khi gõ `@` (gồm mọi member hiện có + `@all`), tùy chọn `kind` (`user`, `brief`, `alert`), liên kết `task_id` tùy chọn, phím tắt `Ctrl/Cmd+Enter` gửi ngay.
  - Vô hiệu hóa gửi nếu `swarm.status === 'closed'` (giữ placeholder giải thích rõ).

```ts
export interface BoardFilterState {
  query: string;
  from: string | null;       // MemberName | 'user' | 'system' | null
  to: string | null;         // MemberName | 'all' | null
  kinds: PostKind[];         // rỗng = tất cả
  taskId: TaskId | null;
}

export interface BoardTabProps {
  swarmId: SwarmId;
  swarmStatus: SwarmStatus;
  posts: BoardPostRecord[];
  members: MemberRecord[];
  tasks: TaskRecord[];
  filter: BoardFilterState;
  lastReadPostSeq: PostSeq;
  follow: boolean;
  isReplayMode: boolean;
  highlightedPostSeq: PostSeq | null;
  onFilterChange(patch: Partial<BoardFilterState>): void;
  onClearFilters(): void;
  onFollowChange(follow: boolean): void;
  onMarkReadUpTo(seq: PostSeq): void;
  onFocusMemberOnGraph(name: MemberName): void;
  onSendUserPost(payload: {
    body: string;
    mentions: MemberName[];
    kind: 'user' | 'alert' | 'brief';
    task_id?: TaskId;
  }): Promise<void>;
}

export interface VirtualPostListProps {
  posts: BoardPostRecord[];
  lastReadPostSeq: PostSeq;
  follow: boolean;
  highlightedPostSeq: PostSeq | null;
  onUserScrolledAway(): void;
  onReachedBottom(lastVisibleSeq: PostSeq): void;
  onFilterByMention(name: MemberName): void;
  onFocusMemberOnGraph(name: MemberName): void;
  onFilterByTask(taskId: TaskId): void;
}

export interface CollapsibleDiffProps {
  patch: string;
  defaultExpanded?: boolean;
  maxPreviewLines?: number; // mặc định: 12
}

export interface QuickSteerComposerProps {
  members: MemberRecord[];
  tasks: TaskRecord[];
  disabled: boolean;
  disabledReason?: string;
  onSubmit(payload: {
    body: string;
    mentions: MemberName[];
    kind: 'user' | 'alert' | 'brief';
    task_id?: TaskId;
  }): Promise<void>;
}
```

### 5.5 Tab 3 — Members (`src/components/Members/`)

**Quy tắc gom nhóm 5 section (ẩn nhóm rỗng trừ khi user đang lọc trực tiếp):**
1. **Coordinator:** member có `role === 'coordinator'` và `state !== 'killed'`.
2. **Active:** member `state === 'active'` (không phải coordinator).
3. **Waiting (0-token):** member `state === 'waiting'` — hiển thị nhãn nhấn mạnh `0-token sleep`.
4. **Paused (Quota):** member `state === 'paused_quota'` — hiển thị `quota_reason` và CTA nhanh `Switch Model`.
5. **Retired / Killed:** member `state === 'killed'` — hiển thị mờ kèm timestamp `killed_at`.

**Thông tin hiển thị trên mỗi `MemberCard`:**
- `name`, badge `MemberRole`, pill `MemberState`.
- Badge `provider / model` (`--font-mono`).
- Pill `workspace_mode` (`shared` hoặc `worktree`) + tên `branch` + icon cảnh báo `--warning` nếu `has_unlanded_changes === true`.
- `#post_seq` mới nhất của member (bấm để nhảy sang Tab 2 lọc `from = member.name`).
- `current_task_id` hiện tại (bấm để mở Tab 1 focus task đó).
- Badge `pending_approvals` nếu `> 0`.

**Hành động trên mỗi `MemberCard`:**
- **Open / Copy T3 Thread Link:** hiển thị link verbatim `t3_thread_link` (không rút gọn thành plain title hay bare ID khi copy); nút Open gọi `transport.openExternalLink(t3_thread_link)`.
- **Switch Model (`SwitchModelModal`):** form nhập/chọn `provider`, `model`, `reason` và gọi `sendControl({ action: 'switch_model', ... })`. Không cho dùng trên member đã `killed`.
- **Kill Member (`KillMemberModal`):**
  - Với member `shared` hoặc `worktree` sạch: modal xác nhận chuẩn kèm ô nhập `reason`.
  - **Cảnh báo bắt buộc khi `has_unlanded_changes === true`:** hiển thị alert box màu `--destructive` ghi rõ `worktree_path`, `branch`, và cảnh báo mất commit/thay đổi chưa land; **khóa nút xác nhận Kill** cho tới khi người dùng tick checkbox *"Tôi hiểu worktree này còn thay đổi chưa land và vẫn muốn dừng member"* (`force_unlanded: true`).

```ts
export type MemberGroupKey = 'coordinator' | 'active' | 'waiting' | 'paused_quota' | 'killed';

export interface MembersTabProps {
  members: MemberRecord[];
  tasks: TaskRecord[];
  filterGroup: MemberGroupKey | 'approvals' | null;
  isReplayMode: boolean;
  onFilterGroupChange(group: MemberGroupKey | 'approvals' | null): void;
  onOpenThreadLink(link: string): Promise<void>;
  onOpenBoardForMember(name: MemberName): void;
  onOpenTask(taskId: TaskId): void;
  onFocusOnGraph(name: MemberName): void;
  onSwitchModel(payload: { name: MemberName; provider: string; model: string; reason?: string }): Promise<void>;
  onKillMember(payload: { name: MemberName; reason?: string; force_unlanded?: boolean }): Promise<void>;
}

export interface MemberCardProps {
  member: MemberRecord;
  currentTask?: TaskRecord | null;
  readOnly: boolean;
  onOpenThread(): void;
  onCopyThreadLink(): void;
  onOpenBoard(): void;
  onOpenTask(): void;
  onFocusOnGraph(): void;
  onRequestSwitchModel(): void;
  onRequestKill(): void;
}

export interface SwitchModelModalProps {
  member: MemberRecord | null;
  submitting: boolean;
  onClose(): void;
  onConfirm(provider: string, model: string, reason?: string): Promise<void>;
}

export interface KillMemberModalProps {
  member: MemberRecord | null;
  submitting: boolean;
  onClose(): void;
  onConfirm(reason: string, forceUnlanded: boolean): Promise<void>;
}
```

---

## 6. Tab 4 — Graph Visualize (Engine, Visual Grammar, Cạnh & Packet Pulse)

### 6.1 Lựa chọn Graph Engine: **D3-force + Preact SVG** vs Cytoscape.js

| Tiêu chí | D3-force + Preact SVG *(Được chọn)* | Cytoscape.js |
| --- | --- | --- |
| Kích thước bundle (gzip) | **~18–22 KB** (chỉ import `d3-force`, `d3-zoom`, `d3-drag`, `d3-selection`) | ~110–145 KB (vượt riêng ngân sách cả ứng dụng) |
| Độ sắc nét SVG ring / badge / text | **Vector sắc nét tuyệt đối** ở mọi DPI; hỗ trợ CSS custom properties, pulse ring CSS `@keyframes`, `<title>` a11y, crisp pill badge | Mặc định render Canvas 2D; custom SVG ring phức tạp và text badge bị phụ thuộc raster DPR |
| Đồng bộ Dark/Light & SEP-1865 theme | **Tự động 0ms** qua `var(--chart-1)`, `var(--border)`, `var(--warning)` | Phải gọi `cy.style().update()` thủ công khi HostContext đổi biến CSS |
| Hiệu năng ở quy mô swarm thực tế | Rất mượt cho **3–25 nodes, 10–150 edges** (dễ dàng 60fps với SVG) | Tối ưu cho 500–5.000+ nodes (quá thừa cho `t3-swarm`) |
| Chia sẻ visual grammar với `inline-html` | **Dùng chung cùng công thức hình dạng & Bézier** với SVG tĩnh server-side | Không tái sử dụng được cho HTML tĩnh zero-JS |
| Kiểm thử & bảo trì | Pure layout coordinates, dễ snapshot test SVG DOM bằng Vitest/happy-dom | Khó test Canvas DOM trong `happy-dom` |

**Kết luận chọn:** Dùng **D3-force** tính toán vị trí `(x, y)` ổn định (seed xác định theo hash `member_id` + cố định `coordinator` ở gần tâm `(0, 0)`) và **Preact SVG** render nodes, rings, badges, edges và packet pulse. Cho phép user kéo thả node (`d3-drag`), zoom/pan (`d3-zoom`), nút `Fit` và nút `Reset layout`.

### 6.2 Visual Grammar: 4 `MemberRole` × 4 `MemberState`

| `MemberRole` | Hình dạng SVG (bán kính chuẩn `R = 24px`) | Màu viền / điểm nhấn |
| --- | --- | --- |
| `coordinator` | **Hexagon** (lục giác đều, `R = 28px`, đặt ở lực hút tâm mạnh hơn) | `--chart-1` |
| `worker` | **Circle** (hình tròn, `R = 24px`) | `--chart-2` |
| `verifier` | **Diamond / Shield** (tứ giác xoay / khiên bảo vệ, `R = 26px`) | `--chart-3` |
| `monitor` | **Octagon** (bát giác đều, `R = 22px`) | `--chart-4` |

| `MemberState` | Biểu diễn trực quan trên node | Animation (tắt khi `prefers-reduced-motion: reduce`) |
| --- | --- | --- |
| `active` | Vòng ngoài đồng tâm (pulse ring) màu `--success` | Scale `1.0 → 1.38`, opacity `0.75 → 0.0`, chu kỳ `1.8s ease-out infinite` |
| `waiting` | Mờ tĩnh (`opacity: 0.62`), badge góc nhỏ `0t` (0-token sleep) | Không animation |
| `paused_quota` | Viền kép màu hổ phách `--warning` + icon tạm dừng / đồng hồ cát ở góc trên phải | Không nhấp nháy gắt (chỉ tĩnh nổi bật) |
| `killed` | `stroke-dasharray: "4 3"`, `opacity: 0.42`, màu `--destructive` + gạch chéo nhỏ | Không animation |

**Thông tin kèm trên node:**
- Nhãn tên `@<name>` phía dưới node (`--font-mono`, 11px).
- Badge `unreadCount` góc trên phải nếu `> 0` (vòng tròn `--primary` chữ số trắng).
- Dot cảnh báo `--warning` góc dưới trái nếu `pending_approvals > 0`.
- Ring glow `--chart-6` thoáng qua `800ms` khi node là đối tượng được `monitor.nudged` hoặc liên quan `budget.exceeded`.

### 6.3 Cạnh cong có hướng (`@mention`), Trọng số & Packet Pulse

1. **Quadratic Bézier chống chồng chéo cạnh 2 chiều (`A→B` và `B→A`):**
   - Cho điểm đầu `S(x1, y1)` và điểm cuối `T(x2, y2)` đã cắt ngắn chạm biên hình dạng node (`R + 6px` để đầu mũi tên không lấp dưới node).
   - Vector pháp tuyến đơn vị: `nx = -(y2 - y1) / dist`, `ny = (x2 - x1) / dist`.
   - Độ cong `offset`:
     - Nếu **chỉ có 1 chiều**: `offset = clamp(dist * 0.12, 16, 40)`.
     - Nếu **có cạnh ngược chiều `B→A`**: mỗi cạnh lệch theo dấu chiều của cặp `(S→T)` với `offset = clamp(dist * 0.22, 24, 56)` để 2 cung tách hẳn nhau.
   - Control point `C = ((x1 + x2)/2 + nx * offset, (y1 + y2)/2 + ny * offset)`.
   - Điểm đặt pill badge số lượng (`t = 0.5`): `M = 0.25*S + 0.5*C + 0.25*T`.
2. **Độ dày theo trọng số số bài đăng:**
   ```ts
   export function edgeStrokeWidth(postCount: number): number {
     return Math.min(6.5, Math.max(1.5, 1.5 + Math.log2(1 + postCount) * 1.4));
   }
   ```
   - Mặc định màu `--chart-5` (độ mờ `0.55`); tăng lên `1.0` + highlight khi hover/chọn node hoặc cạnh, hoặc khi `lastPostSeq` khớp `highlightedPost`.
   - **Trường hợp `@all`:** không vẽ hàng chục cạnh chéo gây rối; phát 1 **broadcast ring** lan tỏa từ node gửi (`R → R*4.5`, opacity `0.6 → 0` trong `700ms`) và ghi nhận số lượng broadcast vào Inspector của node.
3. **Packet Pulse khi có `board.posted`:**
   - Khi nhận event `board.posted` (live hoặc replay step/play), tạo `ActivePulse` cho mỗi cạnh `author → target` trong `mentions` (tối đa 12 pulse đồng thời để bảo toàn hiệu năng).
   - Vẽ `<circle r="4.5" fill="var(--chart-5)">` di chuyển dọc `SVGPathElement.getPointAtLength(progress * totalLength)` qua `requestAnimationFrame` trong `650ms` (ease-out). Với cạnh từ `user` (không phải member node) hoặc `system`, chỉ làm sáng ring của các node nhận.

### 6.4 Wireframe Graph + Scrubber + Inspector Drawer

```text
+-------------------------------------------------------------------+------------------------+
| Graph Toolbar: [Fit] [Reset] [Toggle Labels] [All Mentions v]     | INSPECTOR: @api        |
|                                                                   | Worker · active        |
|          ⬡ coordinator                                            | openai / gpt-5         |
|           /     ▲    \                                            | Branch: feat/auth  [!] |
|      (•) /  3   │     \ 1                                         | Task: tsk_02 (2/3)     |
|         ▼       │      ▼                                          | Unread: 1 · Last: #42  |
|       ○ api ═══▶ ◈ verifier     ◇ monitor                         | ---------------------- |
|       (pulse) 5      (2)        (paused_quota)                    | Edges:                 |
|                 ╲               /                                 |  → @verifier (5 posts) |
|                  ◌ ui (0t)     x old-worker (killed)              |  ← @coordinator (3)    |
|                                                                   | [View Board] [Thread]  |
+-------------------------------------------------------------------+------------------------+
| [|<] [▶ Play] [>|]  [1x v]  ──●─────────|──────────────  #84 / #142   [● Go Live]          |
|  Markers:  |  (board)   ◆ (state)   ▲ (nudge/budget)   ■ (task)                            |
+--------------------------------------------------------------------------------------------+
```

```ts
export interface GraphTabProps {
  replayState: ReplayState;
  events: SwarmEvent[];
  latestEventSeq: EventSeq;
  mode: 'live' | 'replay';
  replaySeq: EventSeq;
  isPlaying: boolean;
  playbackSpeed: 1 | 2 | 5;
  selectedNodeName: MemberName | null;
  selectedEdgeId: string | null;       // `${from}->${to}`
  onSelectNode(name: MemberName | null): void;
  onSelectEdge(edgeId: string | null): void;
  onScrub(targetSeq: EventSeq): void;
  onTogglePlay(): void;
  onStep(delta: -1 | 1): void;
  onSpeedChange(speed: 1 | 2 | 5): void;
  onGoLive(): void;
  onOpenBoardFilter(filter: { from?: string; to?: string; taskId?: TaskId }): void;
  onOpenThreadLink(link: string): Promise<void>;
}
```

---

## 7. Deterministic Replay Engine (`reduceEvents(events, targetSeq)`) & Scrubber UI

### 7.1 Nguyên tắc Determinism & Checkpoint Cache

- **Pure function tuyệt đối:** `reduceEvents(events, targetSeq)` không đọc `Date.now()`, không gọi `Math.random()`, không phụ thuộc thứ tự object key ngoài `event_seq`, không mutate mảng `events` hoặc payload đầu vào.
- **Autoritative clock:** chỉ dùng `event_seq` (đơn điệu tăng `1..N`). Bất kỳ event trùng lặp hoặc có `event_seq > targetSeq` đều bị bỏ qua.
- **Thứ tự sắp xếp chuẩn:** trước khi reduce, đảm bảo event đã sắp xếp tăng dần theo `event_seq` và loại trùng (giữ bản đầu tiên cho mỗi `event_seq`).
- **Checkpoint cache (hiệu năng `< 1ms` khi scrub):** lưu bản snapshot bất biến (`structuredClone` hoặc immutable persistent copy) mỗi `CHECKPOINT_INTERVAL = 100` events (`seq = 100, 200, 300, ...`). Khi scrub tới `targetSeq`, engine lấy checkpoint lớn nhất `<= targetSeq` rồi chỉ fold tối đa 99 events tiếp theo. Khi chạy forward từng bước (`targetSeq = prev + 1`), có thể apply trực tiếp `applyEvent(prevState, nextEvent)`.

### 7.2 TypeScript Interfaces cho `ReplayState` (`ui/src/state/replay-engine.ts`)

```ts
export interface MemberSnapshotState {
  member: MemberRecord;
  isAlive: boolean;
  sentCount: number;
  receivedCount: number;
  broadcastCount: number;
  nudgedCount: number;
  lastActiveEventSeq: EventSeq;
}

export interface GraphEdgeState {
  id: string;                  // `${from}->${to}`
  from: MemberName;
  to: MemberName;
  count: number;
  lastPostSeq: PostSeq;
  lastEventSeq: EventSeq;
  postSeqs: PostSeq[];         // danh sách để mở nhanh trong Edge Inspector
}

export interface HighlightedPostState {
  post_seq: PostSeq;
  event_seq: EventSeq;
  from: MemberName | 'user' | 'system';
  to: MemberName[];
  kind: PostKind;
  task_id?: TaskId | null;
  excerpt: string;
}

export interface ActivePulse {
  edgeId: string;
  post_seq: PostSeq;
  startedAtEventSeq: EventSeq;
}

export interface ReplayAlertItem {
  event_seq: EventSeq;
  type: 'monitor.nudged' | 'budget.exceeded';
  summary: string;
  targetNames: MemberName[];
  taskId?: TaskId;
}

export interface ReplayState {
  targetSeq: EventSeq;
  appliedSeq: EventSeq;
  swarm: SwarmRecord | null;
  members: Record<MemberName, MemberSnapshotState>;
  memberIdToName: Record<MemberId, MemberName>;
  edges: Record<string, GraphEdgeState>;
  tasks: Record<TaskId, TaskRecord>;
  task_dependencies: TaskDependency[];
  posts: BoardPostRecord[];
  highlightedPost: HighlightedPostState | null;
  unreadCounts: Record<MemberName, number>;
  recentPulses: ActivePulse[];
  alerts: ReplayAlertItem[];
}
```

### 7.3 Bảng chuyển đổi trạng thái cho đầy đủ **17 `EventType`**

| # | `EventType` | Thay đổi trên `ReplayState` |
| --- | --- | --- |
| 1 | `swarm.created` | Khởi tạo `state.swarm = { ...payload.swarm }` |
| 2 | `swarm.updated` | Merge `payload.patch` vào `state.swarm` |
| 3 | `swarm.paused` | Đặt `state.swarm.status = 'paused'`, `updated_at = event.ts` |
| 4 | `swarm.resumed` | Đặt `state.swarm.status = 'active'`, `updated_at = event.ts` |
| 5 | `swarm.closed` | Đặt `state.swarm.status = payload.status`, `closed_at = event.ts` |
| 6 | `member.added` | Thêm `members[name]`, ánh xạ `memberIdToName[member_id] = name`, đặt `unreadCounts[name] = 0` |
| 7 | `member.updated` | Merge `payload.patch` vào `members[name].member` |
| 8 | `member.state_changed` | Cập nhật `member.state = to_state`; nếu `to_state === 'waiting'` thì reset `unreadCounts[name] = 0` (đã đọc hết trước khi sleep 0-token) |
| 9 | `member.model_switched` | Cập nhật `member.provider = to_provider`, `member.model = to_model` |
| 10 | `member.killed` | Đặt `member.state = 'killed'`, `isAlive = false`, `killed_at = event.ts`, `unreadCounts[name] = 0` |
| 11 | `board.posted` | Push `post` vào `posts`; cập nhật `highlightedPost`; nếu `author` là member: tăng `sentCount`, cập nhật `last_post_seq`, reset `unreadCounts[author] = 0`; với mỗi `target` trong `post.mentions`: nếu `'all'` thì tăng `broadcastCount` cho author & tăng `unreadCounts` cho mọi member còn sống khác author; ngược lại nếu `target` là member còn sống khác author thì upsert cạnh `author->target`, tăng `receivedCount`, tăng `unreadCounts[target]`, thêm `ActivePulse` |
| 12 | `task.created` | Thêm `tasks[task.task_id] = { ...payload.task }` |
| 13 | `task.updated` | Merge `payload.patch` vào `tasks[task_id]` |
| 14 | `task.dep_added` | Thêm cặp `{ swarm_id, task_id, depends_on_task_id }` vào `task_dependencies` nếu chưa tồn tại |
| 15 | `task.dep_removed` | Xóa cặp tương ứng khỏi `task_dependencies` |
| 16 | `monitor.nudged` | Tăng `nudgedCount` cho mỗi `target` trong `target_names`, append vào `alerts` |
| 17 | `budget.exceeded` | Nếu `scope === 'swarm'` cập nhật `state.swarm.bounce_count = payload.current`, append vào `alerts` |

### 7.4 Pseudocode `reduceEvents(events, targetSeq)` (Hoàn chỉnh, exhaustive 17 cases)

```ts
export function createEmptyReplayState(targetSeq: EventSeq): ReplayState {
  return {
    targetSeq,
    appliedSeq: 0,
    swarm: null,
    members: {},
    memberIdToName: {},
    edges: {},
    tasks: {},
    task_dependencies: [],
    posts: [],
    highlightedPost: null,
    unreadCounts: {},
    recentPulses: [],
    alerts: [],
  };
}

export function normalizeEvents(events: readonly SwarmEvent[]): SwarmEvent[] {
  const bySeq = new Map<EventSeq, SwarmEvent>();
  for (const ev of events) {
    if (!bySeq.has(ev.event_seq)) {
      bySeq.set(ev.event_seq, ev);
    }
  }
  return Array.from(bySeq.values()).sort((a, b) => a.event_seq - b.event_seq);
}

export function applyEvent(state: ReplayState, event: SwarmEvent): void {
  state.appliedSeq = event.event_seq;
  state.recentPulses = []; // pulses chỉ gắn với event vừa step/apply

  switch (event.type) {
    case 'swarm.created':
      state.swarm = { ...event.payload.swarm };
      break;

    case 'swarm.updated':
      if (state.swarm) {
        state.swarm = { ...state.swarm, ...event.payload.patch, updated_at: event.ts };
      }
      break;

    case 'swarm.paused':
      if (state.swarm) {
        state.swarm = { ...state.swarm, status: 'paused', updated_at: event.ts };
      }
      break;

    case 'swarm.resumed':
      if (state.swarm) {
        state.swarm = { ...state.swarm, status: 'active', updated_at: event.ts };
      }
      break;

    case 'swarm.closed':
      if (state.swarm) {
        state.swarm = {
          ...state.swarm,
          status: event.payload.status,
          closed_at: event.ts,
          updated_at: event.ts,
        };
      }
      break;

    case 'member.added': {
      const m = { ...event.payload.member };
      state.members[m.name] = {
        member: m,
        isAlive: m.state !== 'killed',
        sentCount: 0,
        receivedCount: 0,
        broadcastCount: 0,
        nudgedCount: 0,
        lastActiveEventSeq: event.event_seq,
      };
      state.memberIdToName[m.member_id] = m.name;
      state.unreadCounts[m.name] = 0;
      break;
    }

    case 'member.updated': {
      const entry = state.members[event.payload.name];
      if (entry) {
        entry.member = { ...entry.member, ...event.payload.patch, updated_at: event.ts };
        entry.isAlive = entry.member.state !== 'killed';
        entry.lastActiveEventSeq = event.event_seq;
      }
      break;
    }

    case 'member.state_changed': {
      const entry = state.members[event.payload.name];
      if (entry) {
        entry.member = { ...entry.member, state: event.payload.to_state, updated_at: event.ts };
        entry.isAlive = event.payload.to_state !== 'killed';
        entry.lastActiveEventSeq = event.event_seq;
        if (event.payload.to_state === 'waiting') {
          state.unreadCounts[event.payload.name] = 0;
        }
      }
      break;
    }

    case 'member.model_switched': {
      const entry = state.members[event.payload.name];
      if (entry) {
        entry.member = {
          ...entry.member,
          provider: event.payload.to_provider,
          model: event.payload.to_model,
          updated_at: event.ts,
        };
        entry.lastActiveEventSeq = event.event_seq;
      }
      break;
    }

    case 'member.killed': {
      const entry = state.members[event.payload.name];
      if (entry) {
        entry.member = {
          ...entry.member,
          state: 'killed',
          killed_at: event.ts,
          updated_at: event.ts,
          has_unlanded_changes: event.payload.had_unlanded_changes ?? entry.member.has_unlanded_changes,
        };
        entry.isAlive = false;
        entry.lastActiveEventSeq = event.event_seq;
        state.unreadCounts[event.payload.name] = 0;
      }
      break;
    }

    case 'board.posted': {
      const post = { ...event.payload.post, mentions: [...event.payload.post.mentions] };
      state.posts.push(post);
      if (state.swarm) {
        state.swarm = { ...state.swarm, updated_at: event.ts };
      }

      const authorEntry = state.members[post.author_name];
      if (authorEntry) {
        authorEntry.sentCount += 1;
        authorEntry.member = { ...authorEntry.member, last_post_seq: post.post_seq };
        authorEntry.lastActiveEventSeq = event.event_seq;
        state.unreadCounts[post.author_name] = 0;
      }

      const notifiedTargets = new Set<MemberName>();
      for (const target of post.mentions) {
        if (target === 'all') {
          if (authorEntry) authorEntry.broadcastCount += 1;
          for (const name of Object.keys(state.members)) {
            if (name !== post.author_name && state.members[name].isAlive) {
              notifiedTargets.add(name);
            }
          }
          continue;
        }
        if (target !== post.author_name && state.members[target]) {
          notifiedTargets.add(target);
          if (authorEntry) {
            const edgeId = `${post.author_name}->${target}`;
            const prev = state.edges[edgeId];
            state.edges[edgeId] = prev
              ? {
                  ...prev,
                  count: prev.count + 1,
                  lastPostSeq: post.post_seq,
                  lastEventSeq: event.event_seq,
                  postSeqs: [...prev.postSeqs, post.post_seq],
                }
              : {
                  id: edgeId,
                  from: post.author_name,
                  to: target,
                  count: 1,
                  lastPostSeq: post.post_seq,
                  lastEventSeq: event.event_seq,
                  postSeqs: [post.post_seq],
                };
            state.recentPulses.push({
              edgeId,
              post_seq: post.post_seq,
              startedAtEventSeq: event.event_seq,
            });
          }
        }
      }

      for (const targetName of notifiedTargets) {
        const tEntry = state.members[targetName];
        if (tEntry && tEntry.isAlive) {
          tEntry.receivedCount += 1;
          state.unreadCounts[targetName] = (state.unreadCounts[targetName] ?? 0) + 1;
        }
      }

      state.highlightedPost = {
        post_seq: post.post_seq,
        event_seq: event.event_seq,
        from: post.author_name,
        to: Array.from(notifiedTargets),
        kind: post.kind,
        task_id: post.task_id ?? null,
        excerpt: post.body.slice(0, 140),
      };
      break;
    }

    case 'task.created':
      state.tasks[event.payload.task.task_id] = {
        ...event.payload.task,
        owned_files: [...event.payload.task.owned_files],
      };
      break;

    case 'task.updated': {
      const existing = state.tasks[event.payload.task_id];
      if (existing) {
        state.tasks[event.payload.task_id] = {
          ...existing,
          ...event.payload.patch,
          owned_files: event.payload.patch.owned_files
            ? [...event.payload.patch.owned_files]
            : existing.owned_files,
          updated_at: event.ts,
        };
      }
      break;
    }

    case 'task.dep_added': {
      const exists = state.task_dependencies.some(
        (d) =>
          d.task_id === event.payload.task_id &&
          d.depends_on_task_id === event.payload.depends_on_task_id,
      );
      if (!exists) {
        state.task_dependencies.push({
          swarm_id: event.swarm_id,
          task_id: event.payload.task_id,
          depends_on_task_id: event.payload.depends_on_task_id,
          created_at: event.ts,
        });
      }
      break;
    }

    case 'task.dep_removed':
      state.task_dependencies = state.task_dependencies.filter(
        (d) =>
          !(
            d.task_id === event.payload.task_id &&
            d.depends_on_task_id === event.payload.depends_on_task_id
          ),
      );
      break;

    case 'monitor.nudged': {
      for (const name of event.payload.target_names) {
        const entry = state.members[name];
        if (entry) {
          entry.nudgedCount += 1;
          entry.lastActiveEventSeq = event.event_seq;
        }
      }
      state.alerts.push({
        event_seq: event.event_seq,
        type: 'monitor.nudged',
        summary: event.payload.reason,
        targetNames: [...event.payload.target_names],
      });
      break;
    }

    case 'budget.exceeded':
      if (event.payload.scope === 'swarm' && state.swarm) {
        state.swarm = { ...state.swarm, bounce_count: event.payload.current, updated_at: event.ts };
      }
      state.alerts.push({
        event_seq: event.event_seq,
        type: 'budget.exceeded',
        summary: `Budget exceeded (${event.payload.scope}): ${event.payload.current}/${event.payload.limit}`,
        targetNames: [],
        taskId: event.payload.task_id,
      });
      break;

    default: {
      // Exhaustive compile-time guard cho đúng 17 EventType
      const _exhaustive: never = event;
      throw new Error(`Unhandled EventType: ${JSON.stringify(_exhaustive)}`);
    }
  }
}

export function reduceEvents(
  events: readonly SwarmEvent[],
  targetSeq: EventSeq,
  checkpointCache?: Map<EventSeq, ReplayState>,
): ReplayState {
  const ordered = normalizeEvents(events);
  const clampedTarget = Math.max(0, targetSeq);

  // Tìm checkpoint hợp lệ lớn nhất <= clampedTarget (nếu có cache)
  let baseSeq = 0;
  let state: ReplayState = createEmptyReplayState(clampedTarget);

  if (checkpointCache && checkpointCache.size > 0) {
    for (const [ckSeq, ckState] of checkpointCache.entries()) {
      if (ckSeq <= clampedTarget && ckSeq > baseSeq) {
        baseSeq = ckSeq;
        state = structuredClone(ckState);
        state.targetSeq = clampedTarget;
      }
    }
  }

  for (const ev of ordered) {
    if (ev.event_seq <= baseSeq) continue;
    if (ev.event_seq > clampedTarget) break;
    applyEvent(state, ev);
    if (checkpointCache && ev.event_seq % 100 === 0 && !checkpointCache.has(ev.event_seq)) {
      checkpointCache.set(ev.event_seq, structuredClone(state));
    }
  }

  return state;
}
```

### 7.5 Thanh Replay Scrubber UI & Inspector Drawer

- **Điều khiển Scrubber:**
  - Nút `Step Back` (`|<` — `event_seq - 1`, phím tắt `ArrowLeft`).
  - Nút `Play` / `Pause` (phím tắt `Space`). Khoảng nghỉ giữa các sự kiện: `1x = 900ms`, `2x = 450ms`, `5x = 180ms`. Tự dừng khi chạm `latestEventSeq`.
  - Nút `Step Forward` (`>|` — `event_seq + 1`, phím tắt `ArrowRight`).
  - Bộ chọn tốc độ `1x / 2x / 5x`.
  - Thanh `<input type="range" min="1" max={latestEventSeq} value={replaySeq}>` kèm tick markers màu sắc (`board.posted`, `member.state_changed`, `task.*`, `monitor.nudged`/`budget.exceeded`).
  - Nút `Live`: thoát Replay mode, bật lại Live view ngay lập tức và đồng bộ `replaySeq = latestEventSeq`.
- **Đồng bộ xuyên suốt 4 tabs:** khi `mode === 'replay'`, cả Overview/Tasks, Shared Board, Members và Graph đều đọc từ `replayState` tại `replaySeq` (Header hiển thị pill `--warning` `Replay (#<seq>)`), và vô hiệu hóa tạm thời các mutation buttons trong `QuickSteerComposer`/`MembersTab` cho tới khi bấm `Go Live`.
- **Ngăn kéo Inspector (`GraphInspectorDrawer.tsx`):**
  - Bấm **node**: hiển thị role, state, provider/model, worktree/branch, `current_task_id`, `unreadCounts[name]`, `sent/received/broadcast/nudgedCount`, danh sách cạnh vào/ra, nút `View Board` và `Open T3 Thread`.
  - Bấm **cạnh (`from->to`)**: hiển thị tổng số bài `@mention`, danh sách các `#post_seq` (bấm vào mở đúng bài đăng trên Board), và thời điểm gần nhất.
  - Trên `narrow (< 560px)`: tự chuyển thành bottom sheet kéo đóng/mở được với nút `Close`.

---

## 8. Chiến lược Kiểm thử & Quality Gates (`ui/tests/`)

### 8.1 Bộ kiểm thử bắt buộc

| File test | Phạm vi | Tiêu chí PASS |
| --- | --- | --- |
| `replay-engine.test.ts` | Determinism cho cả 17 `EventType` | Scrub tiến/lùi/trực tiếp tới cùng `targetSeq` trả `toEqual` giống hệt nhau; `Object.freeze` toàn bộ `events` không ném lỗi (purity); checkpoint cache (`100` interval) cho kết quả trùng khớp full fold; verify invariants `unreadCounts`, `edges`, `task_dependencies`, và exhaustive error nếu event không hợp lệ |
| `task-views.test.tsx` | Smoke tests cho 3 views của Overview/Tasks | Render `Checklist`, `Kanban` (đủ 6 cột `TaskStatus`), `Dependency DAG` (layering Kahn + cảnh báo cycle khi cố tình tạo chu trình), phát hiện `owned_files` overlap, callback liên kết chéo sang Board & Graph |
| `board-and-members.test.tsx` | Board filter, diff, quick-steer & Kill guard | `@mention` chip lọc đúng `to`, vạch `New` đặt đúng sau `lastReadPostSeq`, `CollapsibleDiff` thu gọn khi > 12 dòng, `QuickSteerComposer` gửi `ControlAction`, `KillMemberModal` **khóa nút xác nhận** nếu `has_unlanded_changes: true` mà chưa tick checkbox |
| `mcp-app-transport.test.ts` | Mock `window.postMessage` harness cho `McpAppTransport` | Giả lập `MockMcpHost`: kiểm tra handshake `ui/initialize` → `ui/notifications/initialized`, nhận `tool-result` & `host-context-changed` (đổi theme dark/light + CSS vars), mapping `sendControl` → `tools/call swarm_control`, adaptive polling, circuit breaker sau 3 lỗi; **assert `globalThis.fetch` và `WebSocket` có `0` calls** |
| `web-transport.test.ts` | `WebTransport` reliability | Gap detection (`seq 1, 2, 5` → buffer `5`, fetch `events?since_seq=2`, apply `3, 4, 5` đúng thứ tự), deduplication (`seq <= lastAppliedSeq`), `resync_required` gọi snapshot, exponential backoff reconnect + jitter ±20%, chuyển `degraded_polling` sau 5 lần fail |
| `inline-html.test.ts` | Contract HTML tĩnh cho `html_render` | Khẳng định output từ `/api/v1/swarms/:id/inline-html` không chứa `<script>`, `<link rel="stylesheet">`, `http://` external assets, `100vh`, có `background: transparent`, có `<svg>`, có `@media (prefers-color-scheme: dark)`, và escape `<script>` độc hại trong `post.body` |
| `responsive.spec.ts` | Playwright viewports hẹp & rộng | Kiểm tra tại `360x720`, `420x720`, `520x720` (T3 Preview Panel) và `1280x800`, `1440x900` (desktop): `document.documentElement.scrollWidth <= window.innerWidth` (không horizontal overflow ở shell), header không đè chồng nút, Inspector mở bottom sheet ở `< 560px` |

### 8.2 Mẫu Harness `MockMcpHost` (`ui/tests/mcp-app-transport.test.ts`)

```ts
import { afterEach, describe, expect, it, vi } from 'vitest';
import { McpAppTransport } from '../src/transport/mcp-app-transport';

class MockMcpHost {
  public received: any[] = [];
  private listener = (event: MessageEvent) => {
    const msg = event.data;
    if (!msg || msg.jsonrpc !== '2.0') return;
    this.received.push(msg);

    if (msg.method === 'ui/initialize') {
      window.dispatchEvent(
        new MessageEvent('message', {
          source: window.parent,
          origin: 'https://t3-host.local',
          data: {
            jsonrpc: '2.0',
            id: msg.id,
            result: {
              protocolVersion: '2025-11-01',
              hostContext: {
                theme: 'dark',
                styles: { variables: { '--primary': '#60a5fa' } },
              },
            },
          },
        }),
      );
    } else if (msg.method === 'tools/call') {
      window.dispatchEvent(
        new MessageEvent('message', {
          source: window.parent,
          origin: 'https://t3-host.local',
          data: {
            jsonrpc: '2.0',
            id: msg.id,
            result: { content: [{ type: 'text', text: JSON.stringify({ ok: true, latest_event_seq: 10 }) }] },
          },
        }),
      );
    }
  };

  attach() {
    window.addEventListener('message', this.listener);
  }
  detach() {
    window.removeEventListener('message', this.listener);
  }
}

describe('McpAppTransport sandbox isolation', () => {
  afterEach(() => vi.restoreAllMocks());

  it('giao tiếp hoàn toàn qua postMessage và không gọi fetch/WebSocket', async () => {
    const fetchSpy = vi.spyOn(globalThis, 'fetch');
    const wsSpy = vi.spyOn(globalThis, 'WebSocket' as any);
    const host = new MockMcpHost();
    host.attach();

    const transport = new McpAppTransport();
    const res = await transport.sendControl('swm_0123456789ab', { action: 'pause_all', reason: 'test' });

    expect(res.ok).toBe(true);
    expect(fetchSpy).not.toHaveBeenCalled();
    expect(wsSpy).not.toHaveBeenCalled();
    expect(host.received.some((m) => m.method === 'ui/initialize')).toBe(true);
    expect(host.received.some((m) => m.method === 'tools/call' && m.params.name === 'swarm_control')).toBe(true);

    transport.dispose();
    host.detach();
  });
});
```

### 8.3 Lệnh CI Quality Gates

```bash
cd ui && pnpm install --frozen-lockfile
pnpm run typecheck          # tsc --noEmit (strict + exhaustive EventType check)
pnpm run test               # vitest run (replay + smoke + transport + inline-html)
pnpm run build              # build:spa + build:mcp-app -> ui/dist/
pnpm run check:size         # assert SPA <= 150 KB gzip & mcp-app.html <= 155 KB gzip
pnpm run test:e2e           # playwright responsive 360/420/520/1280/1440px
cargo check -p t3-swarm-server --release   # xác nhận rust-embed đóng gói đủ ui/dist/
```

---

## 9. Bảng đối chiếu tuân thủ `00-conventions.md`

| Hạng mục | Hợp đồng chuẩn | Trạng thái trong `04-ui-and-graph-spec.md` |
| --- | --- | --- |
| Crates & Frontend | `t3-swarm-core`, `t3-swarm-server`, `t3-swarm-cli`, `ui/` (`pnpm`, `rust-embed`) | Đúng 100% (Mục 1) |
| HTTP / WS Routes (10) | `POST/GET/DELETE /mcp`, `GET /`, `GET /swarm/:swarm_id`, `GET /healthz`, `GET /api/v1/swarms`, `GET /api/v1/swarms/:id/snapshot`, `GET /api/v1/swarms/:id/events?since_seq=<n>`, `POST /api/v1/swarms/:id/control`, `GET /api/v1/swarms/:id/inline-html`, `WS /api/v1/swarms/:id/ws?since_seq=<n>` | Đúng 100% (Mục 1.5, 4) |
| MCP URIs (3) | `ui://t3-swarm/dashboard` (`text/html;profile=mcp-app`), `swarm://list`, `swarm://<swarm_id>/snapshot` | Đúng 100% (Mục 1.5, 4.3) |
| IDs & Clocks | `swarm_id` (`swm_`), `member_id` (`mem_`), `member.name`, `task_id` (`tsk_`), `post_seq`, `event_seq` | Đúng 100% (Mục 3.1) |
| Enums (6) | `SwarmStatus`, `MemberRole`, `MemberState`, `WorkspaceMode`, `PostKind`, `TaskStatus` | Đúng 100% (Mục 3.1) |
| `EventType` (17) | `swarm.created`, `swarm.updated`, `swarm.paused`, `swarm.resumed`, `swarm.closed`, `member.added`, `member.updated`, `member.state_changed`, `member.model_switched`, `member.killed`, `board.posted`, `task.created`, `task.updated`, `task.dep_added`, `task.dep_removed`, `monitor.nudged`, `budget.exceeded` | Đúng đủ 17/17 (Mục 3.1, 7.3, 7.4) |
| MCP Tools (17) | Lifecycle: `swarm_init`, `swarm_update`, `swarm_get`, `swarm_list`, `swarm_control`; Members: `swarm_add_member`, `swarm_update_member`, `swarm_kill_member`, `swarm_status`; Board: `swarm_post`, `swarm_board_read`; Tasks: `swarm_task_create`, `swarm_task_update`, `swarm_task_list`, `swarm_task_dep`, `swarm_task_ready`; UI: `swarm_open_ui` | Đúng đủ 17/17 *(UI gọi subset đọc/điều khiển: `swarm_list`, `swarm_get`, `swarm_status`, `swarm_board_read`, `swarm_task_list`, `swarm_control`; `swarm_open_ui` mở iframe)* |
| CSS Tokens (19) | `--background`, `--foreground`, `--muted`, `--card`, `--border`, `--primary`, `--accent`, `--warning`, `--success`, `--destructive`, `--chart-1..6`, `--radius`, `--font-sans`, `--font-mono` | Đúng 100% Light & Dark (Mục 2.1) |
