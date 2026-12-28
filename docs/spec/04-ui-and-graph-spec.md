# `t3-swarm` — UI Specification, Dual-Surface Transport, Graph Visualization & Deterministic Replay (`04-ui-and-graph-spec.md`)

> This document complies 100% with the shared contract in [00-conventions.md](./00-conventions.md). All crate names, paths, IDs, enums, 17 `EventType` values, 17 MCP tools, 10 HTTP/WS routes, and 3 MCP URIs match that single source of truth verbatim.

---

## 1. Frontend Architecture Overview, Stack & Bundle Strategy (`ui/` + `rust-embed`)

### 1.1 Tech Stack

| Component | Choice | Minimum Version | Rationale |
| --- | --- | --- | --- |
| Package manager & Runtime | `pnpm` + Node.js | Node `24+`, `pnpm 9+` | Matches [00-conventions.md](./00-conventions.md), fast installs, deterministic lockfile |
| Bundler | Vite | `6.x` | Fast HMR, dual-config support (`SPA` + `singlefile` MCP App), strong tree-shaking |
| UI Library | Preact + `@preact/signals` | Preact `10.x` | ~4 KB gzipped (~10x smaller than React), fine-grained reactivity avoids full-tree re-renders on `board.posted` streams |
| Language | TypeScript | `5.8+` (`strict: true`) | Enforces type safety across all 17 `EventType` values (exhaustive `never` check in reducer) |
| Graph Layout | `d3-force`, `d3-zoom`, `d3-drag`, `d3-selection` (ESM tree-shaken) | `d3-force 3.x` | Imports only the 4 needed modules (~18-22 KB gzipped) instead of all of `d3`, paired with Preact SVG |
| Styling | CSS Modules + CSS Custom Properties (`tokens.css`) | Native CSS | Zero runtime CSS-in-JS, instant Dark/Light mode and SEP-1865 `HostContext` sync |
| Icons | Minimal inline SVG sprite (20-30 `16x16` icons) | Custom (~2 KB) | Avoids pulling in a heavy icon library |
| Test stack | Vitest + `@testing-library/preact` + `happy-dom` + Playwright | Vitest `3.x` | Fast CI runs covering unit reducer tests, mocked `postMessage`, and responsive viewport checks |

### 1.2 Bundle Budget (Target ~100-150 KB gzipped)

Total **gzipped** initial load size for the Dashboard SPA (`ui/dist/`):

| Item | Target Budget (gzip) | Hard CI Ceiling (`check:size`) |
| --- | --- | --- |
| Preact + `@preact/signals` + runtime | ~7 KB | 12 KB |
| `d3-force` + `d3-zoom` + `d3-drag` + `d3-selection` | ~20 KB | 28 KB |
| Application code (Header, 4 Tabs, Replay Engine, Transport) | ~55-75 KB | 85 KB |
| CSS (`tokens.css` + CSS Modules) | ~8-12 KB | 15 KB |
| Inline SVG icon sprite & helpers | ~4-6 KB | 10 KB |
| **Total (SPA `ui/dist/`)** | **~94-120 KB** | **<= 150 KB** |

> **Dual-build for MCP App:** Alongside the standard SPA bundle (`ui/dist/index.html` + `/assets/*`), `build:mcp-app` uses `vite-plugin-singlefile` to output **one self-contained HTML file** at `ui/dist/mcp-app.html` (fully inlined CSS + JS, zero external asset references) served for MCP resource `ui://t3-swarm/dashboard` (`text/html;profile=mcp-app`). Hard ceiling for `ui/dist/mcp-app.html` is **<= 155 KB gzipped**.

### 1.3 Directory Structure of `ui/`

```text
ui/
├── package.json
├── pnpm-lock.yaml
├── tsconfig.json
├── vite.config.ts                     # Build 1: SPA -> ui/dist/index.html + assets/
├── vite.mcp-app.config.ts             # Build 2: Single-file -> ui/dist/mcp-app.html
├── index.html                         # Entry HTML for Browser / T3 Preview Panel
├── mcp-app.html                       # Entry HTML for SEP-1865 McpAppFrame
├── scripts/
│   └── check-size.mjs                 # Enforces gzip ceilings for SPA & mcp-app.html in CI
├── src/
│   ├── main.tsx                       # Bootstrap SPA (WebTransport)
│   ├── mcp-app-main.tsx               # Bootstrap MCP App (McpAppTransport)
│   ├── app.tsx                        # Root AppShell, theme sync, tab router
│   ├── styles/
│   │   ├── tokens.css                 # CSS custom properties matching T3 Code (Light/Dark)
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
│   │   └── dag-layout.ts              # Kahn layering + barycenter ordering for Task DAG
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
│   │       ├── NodeGlyph.tsx          # 4 shapes per MemberRole + 4 state rings
│   │       ├── DirectedEdge.tsx       # Quadratic Bezier + weight + badge + packet pulse
│   │       ├── ReplayScrubber.tsx     # Play/Pause/Step/Speed/Live + event markers
│   │       └── GraphInspectorDrawer.tsx
│   └── utils/
│       ├── mentions.ts                # Highlight & parse @mention tokens matching core regex
│       ├── format.ts                  # Relative time, seq formatting, path truncation
│       └── theme.ts                   # Theme precedence resolver (HostContext > query > system)
└── tests/
    ├── replay-engine.test.ts          # Unit tests for determinism across all 17 EventType
    ├── task-views.test.tsx            # Smoke tests Checklist / Kanban / DAG
    ├── board-and-members.test.tsx     # Filter, virtualizer, diff, KillMemberModal guard
    ├── mcp-app-transport.test.ts      # Mock window.postMessage harness (zero fetch/WS)
    ├── web-transport.test.ts          # Gap catch-up, dedup, reconnect backoff
    ├── inline-html.test.ts            # Contract test for static html_render HTML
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

### 1.5 `build.rs` Workflow & Embedding via `rust-embed` into `t3-swarm-server`

Both builds (`ui/dist/index.html` + `assets/*` and `ui/dist/mcp-app.html`) are embedded directly into the `t3-swarm` binary via `rust-embed` in `crates/t3-swarm-server`.

#### `crates/t3-swarm-server/build.rs` Design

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

    // Track UI changes so cargo rebuilds when frontend sources change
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
            .expect("pnpm not found. Install Node 24+ and pnpm or set T3_SWARM_SKIP_UI_BUILD=1");
        if !status.success() {
            panic!("UI frontend build failed (exit: {:?})", status.code());
        }
    }

    if is_release && (!spa_index.is_file() || !mcp_app_html.is_file()) {
        panic!("Release build requires both ui/dist/index.html and ui/dist/mcp-app.html");
    }
}
```

> **Dev mode note:** During UI development, run `pnpm dev` inside `ui/` and set `T3_SWARM_UI_DEV_URL=http://127.0.0.1:5173` together with `T3_SWARM_SKIP_UI_BUILD=1` when invoking `cargo run -p t3-swarm-cli -- serve`. When `T3_SWARM_UI_DEV_URL` is set, `ui_assets.rs` forwards/proxies HTML and asset requests to the Vite dev server for HMR.

#### `crates/t3-swarm-server/src/ui_assets.rs` Design

```rust
use axum::http::{header, HeaderValue, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use rust_embed::RustEmbed;

#[derive(RustEmbed)]
#[folder = "../../ui/dist"]
struct UiAssets;

pub const MCP_APP_MIME: &str = "text/html;profile=mcp-app";
pub const MCP_APP_URI: &str = "ui://t3-swarm/dashboard";

/// Serves static assets; non-file routes (such as `/` and `/swarm/:swarm_id`) fall back to `index.html`.
pub async fn serve_spa_or_asset(uri: Uri) -> Response {
    let raw = uri.path().trim_start_matches('/');
    let is_asset = raw.starts_with("assets/") || raw.contains('.');
    let key = if raw.is_empty() || !is_asset { "index.html" } else { raw };

    if key == "mcp-app.html" {
        return StatusCode::NOT_FOUND.into_response(); // Exposed only via MCP resource ui://t3-swarm/dashboard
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

/// Returns self-contained HTML for MCP resource `ui://t3-swarm/dashboard`.
pub fn get_mcp_app_html() -> Option<String> {
    UiAssets::get("mcp-app.html")
        .and_then(|f| std::str::from_utf8(&f.data).ok().map(str::to_owned))
}
```

**Route precedence in the Axum Router (`t3-swarm-server`):**
1. `/mcp` (`POST / GET / DELETE`)
2. `/healthz` (`GET`)
3. `/api/v1/swarms` (`GET`)
4. `/api/v1/swarms/:id/snapshot` (`GET`)
5. `/api/v1/swarms/:id/events` (`GET`, query `since_seq=<n>`)
6. `/api/v1/swarms/:id/control` (`POST`)
7. `/api/v1/swarms/:id/inline-html` (`GET`)
8. `/api/v1/swarms/:id/ws` (`WS`, query `since_seq=<n>`)
9. `/` and `/swarm/:swarm_id` (`GET` -> `serve_spa_or_asset`)
10. Fallback `/assets/*` (`GET` -> `serve_spa_or_asset`)

---

## 2. Design Tokens & Dark/Light Theme System (Matching T3 Code)

### 2.1 `ui/src/styles/tokens.css`

All components and SVG nodes/edges **must** use the CSS custom properties below (never hard-code hex values in TSX components) to adapt automatically to Light/Dark mode and inherit T3 Code's theme inside `McpAppFrame`.

```css
/* ===== Light Mode (default when prefers-color-scheme: light) ===== */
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

  /* Data visualization palette (6 distinct high-contrast colors) */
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

/* ===== Dark Mode (automatic or [data-theme="dark"]) ===== */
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

### 2.2 Theme Synchronization Precedence (3 Layers)

1. **SEP-1865 `HostContext` (MCP App only):** Upon receiving the `ui/initialize` response or `ui/notifications/host-context-changed`, apply `hostContext.theme` to `document.documentElement.dataset.theme` and override CSS variables present in `hostContext.styles.variables` (allowlisting only valid `--` tokens from Section 2.1 to block injection).
2. **User override (Preview Panel / Browser):** Query param `?theme=dark|light` (takes precedence for links opened from T3 Code), then `localStorage.getItem("t3-swarm:theme")`.
3. **Operating system:** `window.matchMedia("(prefers-color-scheme: dark)")` (subscribing to `change` events when in `system` mode).

### 2.3 Semantic Color Mapping Table

| Enum / Concept | Value | Color Token |
| --- | --- | --- |
| `MemberRole` | `coordinator` | `--chart-1` |
| `MemberRole` | `worker` | `--chart-2` |
| `MemberRole` | `verifier` | `--chart-3` |
| `MemberRole` | `monitor` | `--chart-4` |
| `MemberState` | `active` | `--success` |
| `MemberState` | `waiting` | `--muted-foreground` |
| `MemberState` | `paused_quota` | `--warning` |
| `MemberState` | `killed` | `--destructive` (with `0.45` opacity & dashed stroke) |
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
| `PostKind` | `verdict` | `--success` / `--destructive` (depending on pass/fail content) |
| `PostKind` | `alert` | `--warning` |
| `PostKind` | `user` | `--chart-6` |
| `PostKind` | `system` | `--muted-foreground` |

---

## 3. Canonical Frontend Domain & Wire Contracts

### 3.1 `ui/src/types/domain.ts`

```ts
// Branded IDs & Monotonic Clocks (matches 00-conventions.md Section 3)
export type SwarmId = `swm_${string}`;   // swm_<12-char-lowercase-alnum>
export type MemberId = `mem_${string}`;  // mem_<12-char-lowercase-alnum>
export type MemberName = string;         // ^[a-z0-9][a-z0-9_-]{0,23}$ (reserved: all, system)
export type TaskId = `tsk_${string}`;    // tsk_<short>
export type PostSeq = number;            // monotonically increasing i64 per swarm (1, 2, 3, ...)
export type EventSeq = number;           // monotonically increasing i64 per swarm — authoritative clock
export type IsoTimestamp = string;       // RFC3339 UTC

// 6 Canonical Enums (JSON snake_case — matches 00-conventions.md Section 4)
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
  provider: string;            // e.g., "openai", "anthropic", "google"
  model: string;               // e.g., "gpt-5", "claude-sonnet-4", "gemini-2.5-pro"
  workspace_mode: WorkspaceMode;
  worktree_path?: string | null;
  branch?: string | null;
  has_unlanded_changes?: boolean; // drives confirmation guard when killing a member
  t3_thread_id?: string | null;
  t3_thread_link?: string | null; // verbatim link from T3 Code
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
  mentions: MemberName[];      // parsed in core, may include 'all'
  task_id?: TaskId | null;
  diff_patch?: string | null;  // optional unified diff or code block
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
  task_id: TaskId;             // dependent (downstream) task
  depends_on_task_id: TaskId;  // prerequisite (upstream) task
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

// 17 Canonical EventType values (matches 00-conventions.md Section 4)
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

// Payload sent to POST /api/v1/swarms/:id/control (mapped to MCP tool swarm_control)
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

// WebSocket server -> client frames on WS /api/v1/swarms/:id/ws?since_seq=<n>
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

### 4.1 Unified Interface (`src/transport/interface.ts`) & Auto-Detect (`src/transport/detect.ts`)

UI components interact exclusively with the `SwarmTransport` interface and never call `fetch`, `WebSocket`, or `postMessage` directly.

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
  notifySizeChanged?(heightPx: number): void; // MCP App only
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

`detectSurface()` rules in `src/transport/detect.ts`:
1. If the entrypoint is `mcp-app-main.tsx` (build flag `__T3_SWARM_SURFACE__ === 'mcp-app'`), always select `McpAppTransport`.
2. If running the standard SPA build inside a cross-origin sandboxed iframe (`window.parent !== window` and `?surface=mcp-app`), fall back to `McpAppTransport`.
3. Otherwise select `WebTransport`.

```mermaid
sequenceDiagram
    participant UI as Preact App / Signals Store
    participant WT as WebTransport (Preview/Browser)
    participant MT as McpAppTransport (SEP-1865 Iframe)
    participant Srv as t3-swarm-server (axum + rmcp)
    participant Host as T3 Code Host (McpAppFrame)

    Note over UI,Srv: Mode 1 — Preview Panel / Browser
    UI->>WT: getSnapshot(swarmId)
    WT->>Srv: GET /api/v1/swarms/:id/snapshot
    Srv-->>WT: SwarmSnapshot (latest_event_seq = N)
    WT->>Srv: WS /api/v1/swarms/:id/ws?since_seq=N
    Srv-->>WT: event (N+1), event (N+3) [gap!]
    WT->>Srv: GET /api/v1/swarms/:id/events?since_seq=N
    Srv-->>WT: [N+1, N+2, N+3] (dedup & apply in order)
    UI->>WT: sendControl(cmd)
    WT->>Srv: POST /api/v1/swarms/:id/control

    Note over UI,Host: Mode 2 — MCP App (ui://t3-swarm/dashboard)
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

### 4.2 Mode 1 — Preview Panel / Browser (`src/transport/web-transport.ts`)

1. **Initial hydration:**
   - Call `GET /api/v1/swarms` (populates Swarm Switcher) and `GET /api/v1/swarms/:id/snapshot` in parallel (for `/swarm/:swarm_id`; on `/`, auto-select the most recently updated `active` swarm).
   - Load full event history in the background via `GET /api/v1/swarms/:id/events?since_seq=0` (paginated by `has_more`) to prepare **Deterministic Replay** without blocking the initial Live render.
2. **Realtime WebSocket:**
   - Open `ws://127.0.0.1:<port>/api/v1/swarms/:id/ws?since_seq=<latest_event_seq>` (automatically switches to `wss:` under `https:`).
   - Loopback security: when the server issues a short-lived URL token (`?token=...`) or an `HttpOnly; SameSite=Strict` loopback session cookie, `WebTransport` attaches `Authorization: Bearer <token>` (or default cookie) on `POST /api/v1/swarms/:id/control` and the WS handshake; long-lived bearer tokens are never stored in `localStorage`.
3. **Gap detection, buffering & catch-up algorithm (mandatory):**
   - Maintain `lastAppliedSeq` (seeded from `snapshot.latest_event_seq`) and `gapBuffer: SwarmEvent[]`.
   - On receiving `event` with `e.event_seq`:
     - If `e.event_seq <= lastAppliedSeq`: **ignore** (idempotent deduplication).
     - If `e.event_seq === lastAppliedSeq + 1`: apply immediately, increment `lastAppliedSeq`, then drain consecutive subsequent events already in `gapBuffer`.
     - If `e.event_seq > lastAppliedSeq + 1`: push `e` into `gapBuffer`, transition state to `catching_up`, and (if no catch-up request is in flight) call `GET /api/v1/swarms/:id/events?since_seq=<lastAppliedSeq>`. Once returned, merge results + `gapBuffer`, sort by `event_seq`, deduplicate, and apply sequentially.
   - On receiving `resync_required` (e.g., event log trimmed/too old), re-call `getSnapshot(swarmId)` and reset `lastAppliedSeq`.
4. **Auto-reconnect with Exponential Backoff + Jitter:**
   - Formula: `delay = min(15_000, 500 * 2^attempt) * (0.8 + random() * 0.4)` (~`0.5s`, `1s`, `2s`, `4s`, `8s`, capped at `15s` with +/-20% jitter).
   - Reset `attempt = 0` after the first valid message on a new connection.
   - Listen to `window.addEventListener('online')` and `document.addEventListener('visibilitychange')`: on return to foreground or connectivity, cancel the backoff timer and reconnect immediately with `since_seq=<lastAppliedSeq>`.
   - After 5 consecutive failed reconnect attempts, switch the status indicator to `degraded_polling` (poll `events?since_seq=` every 5s) while continuing WS attempts every 15s.

### 4.3 Mode 2 — MCP App (`src/transport/mcp-app-transport.ts`, `ui://t3-swarm/dashboard`)

Runs safely inside the `McpAppFrame` sandboxed iframe under a strict CSP:

```http
Content-Security-Policy: default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data:; connect-src 'none'; frame-ancestors *
```

- **Never** call `fetch()`, `XMLHttpRequest`, or `new WebSocket()` against `127.0.0.1` in this mode (avoids sandbox/CSP violations and leaked network requests).
- Single communication channel: `window.parent.postMessage(jsonRpcMessage, hostOrigin)` (accept messages only where `event.source === window.parent`; pin `hostOrigin` upon the first valid `ui/initialize` response).

#### SEP-1865 Handshake & Notifications (`io.modelcontextprotocol/ui`)

| Direction | Method | Purpose |
| --- | --- | --- |
| App -> Host | `ui/initialize` | Declares `appInfo: { name: "t3-swarm-dashboard", version: "1.0.0" }`, `protocolVersion`, `capabilities: {}` |
| Host -> App | *(response)* | Returns `hostContext` (`theme`, `styles.variables`, `viewport`, `platform`) |
| App -> Host | `ui/notifications/initialized` | Signals that the app is ready to receive data |
| Host -> App | `ui/notifications/tool-input` | Delivers arguments passed to `swarm_open_ui` (e.g., `{ swarm_id }`) |
| Host -> App | `ui/notifications/tool-result` | Delivers initial `structuredContent` from `swarm_open_ui` (instant render, 0 extra round-trips) |
| Host -> App | `ui/notifications/host-context-changed` | Pushes live Dark/Light theme, CSS variables, and container size updates |
| App -> Host | `ui/notifications/size-changed` | Reports content height (`120ms` debounce, capped to avoid layout thrash) |
| App -> Host | `ui/open-link` | Requests T3 Code to open an external link or T3 thread deep-link safely |

#### UI Operation <-> MCP Tool Calls (`tools/call`) / Resource Read (`resources/read`) Mapping

| `SwarmTransport` Operation | JSON-RPC `postMessage` Call | Notes |
| --- | --- | --- |
| `listSwarms()` | `tools/call` -> `swarm_list` | Populates Swarm Switcher |
| `getSnapshot(swarmId)` | `resources/read` -> `swarm://<swarm_id>/snapshot` *(fallback: parallel `swarm_get` + `swarm_board_read` + `swarm_task_list`)* | Works with hosts supporting only `tools/call` |
| `getEvents(swarmId, sinceSeq)` | `tools/call` -> `swarm_get` with `{ swarm_id, include_events: true, since_seq }` *(if server returns events in `_meta` or `events`)* | When no dedicated delta endpoint is exposed, synthesizes events locally from `swarm_board_read(since_seq)` + `swarm_task_list` and displays a `"Replay (snapshot)"` badge |
| `sendControl(swarmId, { action: 'pause_all' \| 'resume_all' \| 'close' \| 'kill_member' \| 'switch_model' \| 'user_post' })` | `tools/call` -> `swarm_control` *(using `action: "user_post"` consistently for user posts)* | Routes through the host so T3 Code confirmation/approval policies apply |
| Quick state refresh | `tools/call` -> `swarm_status` + `swarm_board_read` + `swarm_task_list` | Adaptive polling |

**Adaptive Polling & Circuit Breaker Policy (inside MCP App):**
- Active swarm and visible iframe (`document.visibilityState === 'visible'`): poll every `2_000 ms`.
- Hidden tab or `paused` swarm: back off to `10_000 ms`.
- `completed` or `closed` swarm: **stop polling**; refresh only manually or on incoming host notifications.
- **In-flight guard:** never dispatch a new poll of the same kind while the previous one is still pending.
- **Timeout & circuit breaker:** each JSON-RPC call times out after `8_000 ms`; 3 consecutive failed poll cycles transition to `disconnected` and display a `Retry` button.

### 4.4 Mode 3 — Inline Chat Snapshot (`GET /api/v1/swarms/:id/inline-html` for `html_render`)

`GET /api/v1/swarms/:id/inline-html` is rendered server-side by `t3-swarm-server` as **self-contained static HTML** directly compatible with T3 Code's `html_render` tool.

**Mandatory `html_render` constraints:**
- **No external assets:** zero `<script src>`, `<link href>`, webfonts, or remote images; inline all CSS inside `<style>`.
- **Zero JS required:** renders completely with HTML + CSS + inline `<svg>`.
- **No outer background:** `html, body { background: transparent; margin: 0; padding: 0; }`.
- **Fluid width & no horizontal overflow:** `.swarm-card { width: 100%; max-width: 100%; box-sizing: border-box; }` works cleanly from `360px` to `900px+`.
- **Auto-growing height:** never use `height: 100vh` or `max-height` with `overflow-y: auto` scroll traps inside chat frames.
- **Automatic Dark/Light:** embeds `@media (prefers-color-scheme: dark)` using the exact CSS tokens from Section 2.1.
- **Strict XSS escaping:** HTML-escape all `title`, `goal`, `body`, `owned_files`, and `branch` values.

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
| #42 [verdict]  @verifier -> @api: LGTM after fixing the nil check.       |
| #41 [review]   @api -> @verifier: Pushed patch on branch feat/auth.      |
| #40 [update]   @coordinator -> @all: Phase 1 complete, moving to Phase 2.|
+------------------------------------------------------------------------+
| Snapshot at 2026-12-28T15:20:00Z · Dashboard: http://127.0.0.1:4731    |
+------------------------------------------------------------------------+
```

---

## 5. UI/UX & TypeScript Component Interfaces (Layout, Global Header, Tabs 1-3)

### 5.1 Responsive Breakpoints & Overall Wireframes

| Breakpoint | Width | Usage Context | Layout |
| --- | --- | --- | --- |
| `narrow` | `< 560px` | Narrow T3 Preview Panel (`360-520px`), inline iframe | Compact 2-row header; horizontally scrollable underline tabs; vertical/swipe Kanban; Graph Inspector opens as a bottom sheet |
| `medium` | `560-959px` | Medium split pane | Flexible 1-2 row header; 2-column Kanban; right-edge overlay drawer Inspector |
| `wide` | `>= 960px` | Wide Browser / Desktop (`1280px+`) | Full 1-row header; 6-column Kanban (toggle to hide empty columns); 70% Graph + 30% Inspector Drawer |

#### Wireframe — Wide Desktop (`>= 960px`)

```text
+---------------------------------------------------------------------------------------------------+
| [Swarm: Auth Refactor v]  [● LIVE]  |  A:2  W:1  Q:0  K:0  | [! 1 approval]  | [Pause] [Close]    |
+---------------------------------------------------------------------------------------------------+
|  [Overview & Tasks]   [Shared Board (3)]   [Members (5)]   [Graph & Replay]                       |
+---------------------------------------------------------------------------------------------------+
|  (Selected tab content — full width, scrolls independently inside the main region)                |
+---------------------------------------------------------------------------------------------------+
```

#### Wireframe — Narrow T3 Preview Panel (`360-520px`)

```text
+--------------------------------------------------+
| [Auth Refactor v]      [● LIVE]   [Pause] [•••]  |
| A:2  W:1  Q:0  K:0     [! 1 approval]            |
+--------------------------------------------------+
| Overview | Board (3) | Members | Graph           |
+--------------------------------------------------+
| (Single-column, compact font, touch >=36px)      |
| (Graph Inspector & modals open as Bottom Sheets) |
+--------------------------------------------------+
```

### 5.2 Global Header (`src/components/Header/`)

**Functional requirements:**
- **Swarm Switcher:** dropdown listing every swarm from `listSwarms()`, showing `SwarmStatus` badge, `done/total` tasks, and `pending_approvals`. Switching updates `/swarm/:swarm_id` (Web) or state + re-subscribe (MCP App).
- **Mode Pill (`Live` / `Replay (#seq)`):**
  - Live mode: softly pulsing `--success` dot (respects `prefers-reduced-motion`) + `Live` label.
  - While scrubbing on Tab 4 or inspecting past events: turns `--warning` showing `Replay (#<seq>)` with an adjacent `Go Live` button so stale state is never mistaken for live.
- **Status Counters:** 4 count pills for `active`, `waiting`, `paused_quota`, `killed` (full labels on desktop; `A:2 W:1 Q:0 K:0` with `title` tooltips on `narrow`). Clicking any pill jumps to Tab 3 filtered to that group.
- **Pending Approvals Badge:** highlighted (`--warning`, `!` icon) only when `sum(member.pending_approvals) > 0`; clicking opens Tab 3 filtered to members awaiting approval.
- **Emergency Controls:**
  - When `swarm.status === 'active'`: **Pause All** button (sends `pause_all`).
  - When `swarm.status === 'paused'`: **Resume** button (sends `resume_all`).
  - **Close** button: always opens `ConfirmModal` to choose `completed` or `closed` with an optional summary note; warns if any member has `has_unlanded_changes === true`.
  - On `narrow`, collapses `Close` into the `•••` menu to keep the header compact.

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

**Key components:**
1. **Goal Card (`GoalCard.tsx`):** shows `swarm.goal`, `repo_path` + `default_branch`, the `bounce_count / max_bounce_budget` gauge (shifts to `--warning`/`--destructive` at >= 80% / 100%), and last updated time.
2. **Overall Progress Bar:** segmented progress bar showing proportions for `done` (`--success`), `in_review` (`--chart-3`), `in_progress` (`--primary`), `blocked` (`--warning`), `cancelled` (`--destructive`), and `pending` (`--muted`).
3. **Segmented Switcher for 3 View Modes (`TaskViewMode = 'checklist' | 'kanban' | 'dag'`):**
   - **Checklist:** flat list sorted by `task_id` or grouped by `TaskStatus`. Each row displays: status icon, `task_id`, title, `owner` & `verifier` chips (click to focus node on Tab 4 Graph), `owned_files` tags (truncated paths + `overlap` warning if 2 non-`done`/non-`cancelled` tasks share a file/glob), `attempt / max_attempts` counter (highlighted `--warning` when `attempt === max_attempts`), and a cross-link `Board` button (jumps to Tab 2 filtered by `task_id`).
   - **Kanban:** columns for all 6 `TaskStatus` values (`pending`, `in_progress`, `in_review`, `blocked`, `done`, `cancelled`). Empty `cancelled` collapses by default. Horizontal scroll on `wide` if needed; pill selector or status accordions on `narrow`. Read-only reflection of event state (no fake optimistic drag-and-drop without a dedicated UI mutation MCP tool beyond `swarm_control`).
   - **Dependency DAG (mini-graph):** static layered layout from `src/state/dag-layout.ts` using **Kahn layering** (`layer = max(layer(dep)) + 1`) + a **barycenter heuristic** to order nodes per layer and reduce crossings. Rendered in SVG (rounded `<rect>` with `--radius`, Bezier arrows from `depends_on_task_id` -> `task_id`), highlighting the hovered/selected task's dependency chain and showing a red warning if a cycle exists.

#### Wireframe of the 3 Tab 1 Views

```text
[Goal] Complete auth middleware refactor & E2E tests       Bounce: 3/12
[████████████████░░░░░░░░░░░░] 2/5 done · 1 review · 1 in_progress · 1 blocked

View: (•) Checklist   ( ) Kanban   ( ) Dependency DAG     Filter: [All v]

--- Checklist ---
[✓] tsk_01  Design token schema      @db   [v:@verif]  [schema.sql]          1/3  [Board] [Graph]
[◎] tsk_02  Update auth guard        @api  [v:@verif]  [auth.rs !overlap]    2/3  [Board] [Graph]
[!] tsk_03  Update login UI          @ui   [v:@verif]  [auth.rs !overlap]    1/3  [Board] [Graph]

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

**Functional requirements:**
- **Incremental / Virtualized Feed (`VirtualPostList.tsx`):**
  - Lightweight custom variable-height virtualizer (~120 LOC, zero heavy dependencies) using `ResizeObserver` to cache actual row heights per `post_seq` (default estimate `96px`, refreshed when toggling `CollapsibleDiff`).
  - Maintains `overscan = 5` posts above/below the viewport for smooth 60fps scrolling across `1,000+` posts.
  - Preserves scroll position (`scroll anchoring`) when new posts arrive while `follow === false`.
- **Each `PostCard` displays:**
  - Header: `#<post_seq>` (`--font-mono`), `PostKind` pill, `author_name`, `MemberRole` badge (`--chart-1..4`), compact `provider/model` chip, `task_id` link (if present), relative timestamp (`title` = ISO UTC).
  - Body: safe lightweight markdown (inline code, lists, fenced code blocks — never `dangerouslySetInnerHTML` with raw agent HTML).
  - **Clickable `@mention` chips:** left-click to **filter Board** by `to = name`; Shift+click (or tooltip action) to **jump to Tab 4 Graph and focus that node**.
  - **`New` unread divider:** tracks `lastReadPostSeq` per `swarm_id` (initialized to `latest_post_seq` on first open, advanced when scrolled to bottom while live and tab visible). Renders a horizontal `--primary` line labeled `New` right before the first post with `post_seq > lastReadPostSeq`.
  - **Collapsible diff/code blocks (`CollapsibleDiff.tsx`):** collapsed by default when > 12 lines, showing `+added / -removed` counts and a `Copy` button; subtle alpha-tinted `--success` / `--destructive` highlighting.
- **Search & Filter Bar (`BoardFilterBar.tsx`):** full-text search (`body` + `diff_patch` + `task_id`, `150ms` debounce), `from` (`author_name`), `to` (`@mention`), multi-select `kind` (`PostKind`), `task` (`TaskId`), and `Clear filters`.
- **`Follow` auto-scroll toggle:** enabled (`true`) by default. Automatically disables when scrolling `> 64px` above the bottom, showing a floating `v N new` pill in the bottom-right corner; clicking the pill or re-enabling `Follow` scrolls to the bottom and updates `lastReadPostSeq`.
- **User Quick-Post / Steer Composer (`QuickSteerComposer.tsx`):**
  - Sends `{ action: 'user_post', body, mentions, kind, task_id }` via `transport.sendControl()` (`POST /api/v1/swarms/:id/control` on Web, `swarm_control` on MCP App).
  - Supports `@mention` autocomplete on `@` (all current members + `@all`), optional `kind` (`user`, `brief`, `alert`), optional `task_id` link, and `Ctrl/Cmd+Enter` submit.
  - Disabled when `swarm.status === 'closed'` (with an explanatory placeholder).

```ts
export interface BoardFilterState {
  query: string;
  from: string | null;       // MemberName | 'user' | 'system' | null
  to: string | null;         // MemberName | 'all' | null
  kinds: PostKind[];         // empty = all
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
  maxPreviewLines?: number; // default: 12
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

**5-section grouping rules (empty sections hidden unless directly filtered):**
1. **Coordinator:** members with `role === 'coordinator'` and `state !== 'killed'`.
2. **Active:** non-coordinator members with `state === 'active'`.
3. **Waiting (0-token):** members with `state === 'waiting'` — displays a prominent `0-token sleep` label.
4. **Paused (Quota):** members with `state === 'paused_quota'` — shows `quota_reason` and a quick `Switch Model` CTA.
5. **Retired / Killed:** members with `state === 'killed'` — dimmed with `killed_at` timestamp.

**Details shown on each `MemberCard`:**
- `name`, `MemberRole` badge, `MemberState` pill.
- `provider / model` badge (`--font-mono`).
- `workspace_mode` pill (`shared` or `worktree`) + `branch` name + `--warning` alert icon when `has_unlanded_changes === true`.
- Latest `#post_seq` authored by the member (click to jump to Tab 2 filtered by `from = member.name`).
- Current `current_task_id` (click to open Tab 1 focusing that task).
- `pending_approvals` badge when `> 0`.

**Actions on each `MemberCard`:**
- **Open / Copy T3 Thread Link:** renders the verbatim `t3_thread_link` (never abbreviated to a plain title or bare ID when copying); Open calls `transport.openExternalLink(t3_thread_link)`.
- **Switch Model (`SwitchModelModal`):** form for `provider`, `model`, `reason` dispatching `sendControl({ action: 'switch_model', ... })`. Disabled for `killed` members.
- **Kill Member (`KillMemberModal`):**
  - Clean `shared` or `worktree` member: standard confirmation modal with optional `reason`.
  - **Mandatory warning when `has_unlanded_changes === true`:** displays a `--destructive` alert box listing `worktree_path`, `branch`, and warning of lost unlanded commits/changes; **disables the Kill confirm button** until the user ticks *"I understand this worktree has unlanded changes and still want to terminate this member"* (`force_unlanded: true`).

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

## 6. Tab 4 — Graph Visualization (Engine, Visual Grammar, Edges & Packet Pulses)

### 6.1 Graph Engine Selection: **D3-force + Preact SVG** vs Cytoscape.js

| Criterion | D3-force + Preact SVG *(Selected)* | Cytoscape.js |
| --- | --- | --- |
| Bundle size (gzip) | **~18-22 KB** (imports only `d3-force`, `d3-zoom`, `d3-drag`, `d3-selection`) | ~110-145 KB (exceeds the entire app budget alone) |
| SVG ring / badge / text crispness | **Razor-sharp vectors** at all DPIs; native CSS custom properties, `@keyframes` pulse rings, `<title>` a11y, crisp pill badges | Defaults to 2D Canvas; complex SVG rings and text badges depend on raster DPR |
| Dark/Light & SEP-1865 theme sync | **Instant (0ms)** via `var(--chart-1)`, `var(--border)`, `var(--warning)` | Requires manual `cy.style().update()` calls when HostContext updates CSS vars |
| Performance at swarm scale | Silky smooth for **3-25 nodes, 10-150 edges** (easy 60fps in SVG) | Built for 500-5,000+ nodes (overkill for `t3-swarm`) |
| Shared visual grammar with `inline-html` | **Shares exact shape & Bezier math** with server-side static SVG | Cannot be reused for zero-JS static HTML |
| Testing & maintenance | Pure layout coordinates, easy SVG DOM snapshots in Vitest/happy-dom | Hard to test Canvas DOM in `happy-dom` |

**Decision:** Use **D3-force** to compute stable `(x, y)` coordinates (deterministic seed hashed from `member_id` + pinning `coordinator` near `(0, 0)`) and **Preact SVG** to render nodes, rings, badges, edges, and packet pulses. Supports node dragging (`d3-drag`), zoom/pan (`d3-zoom`), `Fit`, and `Reset layout`.

### 6.2 Visual Grammar: 4 `MemberRole` x 4 `MemberState`

| `MemberRole` | SVG Shape (base radius `R = 24px`) | Stroke / Accent Color |
| --- | --- | --- |
| `coordinator` | **Hexagon** (regular hexagon, `R = 28px`, stronger centering pull) | `--chart-1` |
| `worker` | **Circle** (`R = 24px`) | `--chart-2` |
| `verifier` | **Diamond / Shield** (rotated diamond / shield, `R = 26px`) | `--chart-3` |
| `monitor` | **Octagon** (regular octagon, `R = 22px`) | `--chart-4` |

| `MemberState` | Visual Representation on Node | Animation (disabled under `prefers-reduced-motion: reduce`) |
| --- | --- | --- |
| `active` | Concentric outer pulse ring in `--success` | Scale `1.0 -> 1.38`, opacity `0.75 -> 0.0`, `1.8s ease-out infinite` |
| `waiting` | Static dimmed (`opacity: 0.62`), small `0t` corner badge (0-token sleep) | None |
| `paused_quota` | Double amber border `--warning` + pause/hourglass icon top-right | None (static high-visibility) |
| `killed` | `stroke-dasharray: "4 3"`, `opacity: 0.42`, `--destructive` + small cross | None |

**Node overlays:**
- `@<name>` label beneath the node (`--font-mono`, 11px).
- Top-right `unreadCount` badge when `> 0` (`--primary` circle, white count).
- Bottom-left `--warning` dot when `pending_approvals > 0`.
- Transient `800ms` `--chart-6` ring glow when targeted by `monitor.nudged` or involved in `budget.exceeded`.

### 6.3 Curved Directed Edges (`@mention`), Weighting & Packet Pulses

1. **Quadratic Bezier preventing bidirectional overlap (`A->B` and `B->A`):**
   - Given start `S(x1, y1)` and end `T(x2, y2)` clipped to each node's shape boundary (`R + 6px` so arrowheads are never occluded).
   - Unit normal vector: `nx = -(y2 - y1) / dist`, `ny = (x2 - x1) / dist`.
   - Curve `offset`:
     - **One-way edge only:** `offset = clamp(dist * 0.12, 16, 40)`.
     - **Reverse edge `B->A` exists:** offset each arc opposite ways by `(S->T)` direction with `offset = clamp(dist * 0.22, 24, 56)` so both curves separate cleanly.
   - Control point `C = ((x1 + x2)/2 + nx * offset, (y1 + y2)/2 + ny * offset)`.
   - Count pill anchor (`t = 0.5`): `M = 0.25*S + 0.5*C + 0.25*T`.
2. **Stroke width scaled by post count:**
   ```ts
   export function edgeStrokeWidth(postCount: number): number {
     return Math.min(6.5, Math.max(1.5, 1.5 + Math.log2(1 + postCount) * 1.4));
   }
   ```
   - Default stroke `--chart-5` (`0.55` opacity); rises to `1.0` + highlight on hover/selection or when `lastPostSeq` matches `highlightedPost`.
   - **`@all` broadcasts:** instead of cluttering the canvas with dozens of crossing edges, emit one expanding **broadcast ring** from the sender (`R -> R*4.5`, opacity `0.6 -> 0` over `700ms`) and record the broadcast count in the node Inspector.
3. **Packet pulses on `board.posted`:**
   - When `board.posted` arrives (live or replay step/play), spawn an `ActivePulse` per `author -> target` edge in `mentions` (capped at 12 concurrent pulses for performance).
   - Animates `<circle r="4.5" fill="var(--chart-5)">` along `SVGPathElement.getPointAtLength(progress * totalLength)` via `requestAnimationFrame` over `650ms` (ease-out). Posts from `user` (not a member node) or `system` highlight recipient node rings instead.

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

### 7.1 Determinism Principles & Checkpoint Cache

- **Strictly pure function:** `reduceEvents(events, targetSeq)` never reads `Date.now()`, never calls `Math.random()`, never depends on object key order beyond `event_seq`, and never mutates the input `events` array or payloads.
- **Authoritative clock:** uses only `event_seq` (monotonically increasing `1..N`). Duplicate events or events with `event_seq > targetSeq` are ignored.
- **Canonical ordering:** before folding, sort events ascending by `event_seq` and deduplicate (keeping the first entry per `event_seq`).
- **Checkpoint cache (`< 1ms` scrubbing):** stores an immutable snapshot (`structuredClone` or persistent copy) every `CHECKPOINT_INTERVAL = 100` events (`seq = 100, 200, 300, ...`). When scrubbing to `targetSeq`, fetch the largest checkpoint `<= targetSeq` and fold at most 99 remaining events. Single-stepping forward (`targetSeq = prev + 1`) calls `applyEvent(prevState, nextEvent)` directly.

### 7.2 TypeScript Interfaces for `ReplayState` (`ui/src/state/replay-engine.ts`)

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
  postSeqs: PostSeq[];         // list of post_seqs for quick opening in Edge Inspector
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

### 7.3 State Transition Table for All **17 `EventType` Values**

| # | `EventType` | Mutation on `ReplayState` |
| --- | --- | --- |
| 1 | `swarm.created` | Initializes `state.swarm = { ...payload.swarm }` |
| 2 | `swarm.updated` | Merges `payload.patch` into `state.swarm` |
| 3 | `swarm.paused` | Sets `state.swarm.status = 'paused'`, `updated_at = event.ts` |
| 4 | `swarm.resumed` | Sets `state.swarm.status = 'active'`, `updated_at = event.ts` |
| 5 | `swarm.closed` | Sets `state.swarm.status = payload.status`, `closed_at = event.ts` |
| 6 | `member.added` | Adds `members[name]`, maps `memberIdToName[member_id] = name`, sets `unreadCounts[name] = 0` |
| 7 | `member.updated` | Merges `payload.patch` into `members[name].member` |
| 8 | `member.state_changed` | Sets `member.state = to_state`; when `to_state === 'waiting'`, resets `unreadCounts[name] = 0` (caught up before 0-token sleep) |
| 9 | `member.model_switched` | Sets `member.provider = to_provider`, `member.model = to_model` |
| 10 | `member.killed` | Sets `member.state = 'killed'`, `isAlive = false`, `killed_at = event.ts`, `unreadCounts[name] = 0` |
| 11 | `board.posted` | Pushes `post` to `posts`; updates `highlightedPost`; if `author` is a member, increments `sentCount`, updates `last_post_seq`, resets `unreadCounts[author] = 0`; for each `target` in `post.mentions`: `'all'` increments `broadcastCount` and `unreadCounts` for all other live members; otherwise a live non-self `target` upserts edge `author->target`, increments `receivedCount` and `unreadCounts[target]`, and appends an `ActivePulse` |
| 12 | `task.created` | Adds `tasks[task.task_id] = { ...payload.task }` |
| 13 | `task.updated` | Merges `payload.patch` into `tasks[task_id]` |
| 14 | `task.dep_added` | Inserts `{ swarm_id, task_id, depends_on_task_id }` into `task_dependencies` if absent |
| 15 | `task.dep_removed` | Removes the matching pair from `task_dependencies` |
| 16 | `monitor.nudged` | Increments `nudgedCount` for each `target` in `target_names`, appends to `alerts` |
| 17 | `budget.exceeded` | If `scope === 'swarm'`, sets `state.swarm.bounce_count = payload.current`; appends to `alerts` |

### 7.4 `reduceEvents(events, targetSeq)` Pseudocode (Complete, Exhaustive 17 Cases)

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
  state.recentPulses = []; // pulses apply only to the just-stepped/applied event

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
      // Exhaustive compile-time guard covering all 17 EventType values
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

  // Find the largest valid checkpoint <= clampedTarget (if cached)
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

### 7.5 Replay Scrubber UI Bar & Inspector Drawer

- **Scrubber controls:**
  - `Step Back` (`|<` — `event_seq - 1`, shortcut `ArrowLeft`).
  - `Play` / `Pause` (shortcut `Space`). Step interval: `1x = 900ms`, `2x = 450ms`, `5x = 180ms`. Auto-stops at `latestEventSeq`.
  - `Step Forward` (`>|` — `event_seq + 1`, shortcut `ArrowRight`).
  - Speed selector `1x / 2x / 5x`.
  - `<input type="range" min="1" max={latestEventSeq} value={replaySeq}>` with color-coded tick markers (`board.posted`, `member.state_changed`, `task.*`, `monitor.nudged`/`budget.exceeded`).
  - `Live` button: exits Replay mode immediately and snaps `replaySeq = latestEventSeq`.
- **Cross-tab sync:** while `mode === 'replay'`, Overview/Tasks, Shared Board, Members, and Graph all read from `replayState` at `replaySeq` (Header shows `--warning` pill `Replay (#<seq>)`), temporarily disabling mutation buttons in `QuickSteerComposer`/`MembersTab` until `Go Live` is clicked.
- **Inspector Drawer (`GraphInspectorDrawer.tsx`):**
  - Click a **node**: displays role, state, provider/model, worktree/branch, `current_task_id`, `unreadCounts[name]`, `sent/received/broadcast/nudgedCount`, inbound/outbound edges, `View Board`, and `Open T3 Thread`.
  - Click an **edge (`from->to`)**: displays total `@mention` count, clickable `#post_seq` list (jumps to that post on Board), and latest timestamp.
  - On `narrow (< 560px)`: automatically renders as a dismissible bottom sheet with a `Close` button.

---

## 8. Testing Strategy & Quality Gates (`ui/tests/`)

### 8.1 Mandatory Test Suite

| Test File | Scope | Pass Criteria |
| --- | --- | --- |
| `replay-engine.test.ts` | Determinism across all 17 `EventType` values | Scrubbing forward/backward/directly to the same `targetSeq` yields `toEqual` identical state; `Object.freeze` on all `events` throws zero errors (purity); checkpoint cache (`100` interval) matches full fold; validates `unreadCounts`, `edges`, `task_dependencies`, and exhaustive error on invalid event |
| `task-views.test.tsx` | Smoke tests for the 3 Overview/Tasks views | Renders `Checklist`, `Kanban` (all 6 `TaskStatus` columns), `Dependency DAG` (Kahn layering + cycle warning when a cycle is injected), detects `owned_files` overlap, and verifies cross-link callbacks to Board & Graph |
| `board-and-members.test.tsx` | Board filters, diff, quick-steer & Kill guard | `@mention` chip filters `to` correctly, `New` divider sits right after `lastReadPostSeq`, `CollapsibleDiff` collapses at > 12 lines, `QuickSteerComposer` sends `ControlAction`, `KillMemberModal` **disables confirm button** when `has_unlanded_changes: true` without checkbox ticked |
| `mcp-app-transport.test.ts` | Mock `window.postMessage` harness for `McpAppTransport` | Simulates `MockMcpHost`: checks `ui/initialize` -> `ui/notifications/initialized` handshake, `tool-result` & `host-context-changed` (dark/light theme + CSS vars), `sendControl` -> `tools/call swarm_control`, adaptive polling, circuit breaker after 3 errors; **asserts `0` calls to `globalThis.fetch` and `WebSocket`** |
| `web-transport.test.ts` | `WebTransport` reliability | Gap detection (`seq 1, 2, 5` -> buffers `5`, fetches `events?since_seq=2`, applies `3, 4, 5` in order), deduplication (`seq <= lastAppliedSeq`), `resync_required` triggers snapshot, exponential backoff + +/-20% jitter, transitions to `degraded_polling` after 5 failures |
| `inline-html.test.ts` | Static HTML contract for `html_render` | Asserts `/api/v1/swarms/:id/inline-html` contains no `<script>`, `<link rel="stylesheet">`, external `http://` assets, or `100vh`; includes `background: transparent`, `<svg>`, `@media (prefers-color-scheme: dark)`; escapes malicious `<script>` in `post.body` |
| `responsive.spec.ts` | Playwright narrow & wide viewports | Verifies at `360x720`, `420x720`, `520x720` (T3 Preview Panel) and `1280x800`, `1440x900` (desktop): `document.documentElement.scrollWidth <= window.innerWidth` (no shell horizontal overflow), no overlapping header controls, Inspector opens as a bottom sheet below `560px` |

### 8.2 Sample `MockMcpHost` Harness (`ui/tests/mcp-app-transport.test.ts`)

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

  it('communicates exclusively via postMessage without calling fetch/WebSocket', async () => {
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

### 8.3 CI Quality Gate Commands

```bash
cd ui && pnpm install --frozen-lockfile
pnpm run typecheck          # tsc --noEmit (strict + exhaustive EventType check)
pnpm run test               # vitest run (replay + smoke + transport + inline-html)
pnpm run build              # build:spa + build:mcp-app -> ui/dist/
pnpm run check:size         # assert SPA <= 150 KB gzip & mcp-app.html <= 155 KB gzip
pnpm run test:e2e           # playwright responsive 360/420/520/1280/1440px
cargo check -p t3-swarm-server --release   # verify rust-embed packages ui/dist/
```

---

## 9. `00-conventions.md` Compliance Matrix

| Item | Canonical Contract | Status in `04-ui-and-graph-spec.md` |
| --- | --- | --- |
| Crates & Frontend | `t3-swarm-core`, `t3-swarm-server`, `t3-swarm-cli`, `ui/` (`pnpm`, `rust-embed`) | 100% match (Section 1) |
| HTTP / WS Routes (10) | `POST/GET/DELETE /mcp`, `GET /`, `GET /swarm/:swarm_id`, `GET /healthz`, `GET /api/v1/swarms`, `GET /api/v1/swarms/:id/snapshot`, `GET /api/v1/swarms/:id/events?since_seq=<n>`, `POST /api/v1/swarms/:id/control`, `GET /api/v1/swarms/:id/inline-html`, `WS /api/v1/swarms/:id/ws?since_seq=<n>` | 100% match (Sections 1.5, 4) |
| MCP URIs (3) | `ui://t3-swarm/dashboard` (`text/html;profile=mcp-app`), `swarm://list`, `swarm://<swarm_id>/snapshot` | 100% match (Sections 1.5, 4.3) |
| IDs & Clocks | `swarm_id` (`swm_`), `member_id` (`mem_`), `member.name`, `task_id` (`tsk_`), `post_seq`, `event_seq` | 100% match (Section 3.1) |
| Enums (6) | `SwarmStatus`, `MemberRole`, `MemberState`, `WorkspaceMode`, `PostKind`, `TaskStatus` | 100% match (Section 3.1) |
| `EventType` (17) | `swarm.created`, `swarm.updated`, `swarm.paused`, `swarm.resumed`, `swarm.closed`, `member.added`, `member.updated`, `member.state_changed`, `member.model_switched`, `member.killed`, `board.posted`, `task.created`, `task.updated`, `task.dep_added`, `task.dep_removed`, `monitor.nudged`, `budget.exceeded` | All 17/17 match (Sections 3.1, 7.3, 7.4) |
| MCP Tools (17) | Lifecycle: `swarm_init`, `swarm_update`, `swarm_get`, `swarm_list`, `swarm_control`; Members: `swarm_add_member`, `swarm_update_member`, `swarm_kill_member`, `swarm_status`; Board: `swarm_post`, `swarm_board_read`; Tasks: `swarm_task_create`, `swarm_task_update`, `swarm_task_list`, `swarm_task_dep`, `swarm_task_ready`; UI: `swarm_open_ui` | All 17/17 match *(UI calls read/control subset: `swarm_list`, `swarm_get`, `swarm_status`, `swarm_board_read`, `swarm_task_list`, `swarm_control`; `swarm_open_ui` opens iframe)* |
| CSS Tokens (19) | `--background`, `--foreground`, `--muted`, `--card`, `--border`, `--primary`, `--accent`, `--warning`, `--success`, `--destructive`, `--chart-1..6`, `--radius`, `--font-sans`, `--font-mono` | 100% match Light & Dark (Section 2.1) |
