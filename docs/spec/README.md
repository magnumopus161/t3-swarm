# `t3-swarm` Technical Specifications (Rust + Embedded UI for T3 Code)

> **Executive Summary:** `t3-swarm` is a universal multi-agent orchestrator and Software Factory plugin inspired by Google Antigravity's `/swarm` mode, built specifically for **T3 Code** with **Zero Core Coupling** (no fork and no modifications to T3 Code source). The entire core ships as a **single self-contained Rust binary** (`t3-swarm` / `t3-swarm.exe`, Edition `2024`, `rustc 1.99+`) combining an **Auto-Daemon + Thin `stdio` Proxy**, **SQLite WAL + FTS5**, an **MCP Server (`rmcp`)** with **MCP Apps (SEP-1865 `ui://`)**, an **HTTP/WebSocket server (`axum`)**, a zero-token **`@monitor` watchdog (`tokio`)**, an embedded **`Vite + Preact + TypeScript + React Flow` UI** via `rust-embed`, and the agent protocol skill **`skill/SKILL.md`**.

---

## 1. Specification Index

| Document | Scope | Summary |
| --- | --- | --- |
| [00-conventions.md](./00-conventions.md) | Shared Contract | Single source of truth for v1 core: workspace layout, runtime paths, default port `4731`, core HTTP/WS routes, 3 MCP URIs, prefixed IDs and naming rules, canonical `snake_case` enums, 17 core MCP tools, and 17 `EventType` strings |
| [01-architecture-and-schema.md](./01-architecture-and-schema.md) | Core Architecture & Schema v1 | 3-crate Cargo workspace (`t3-swarm-core`, `t3-swarm-server`, `t3-swarm-cli`), Auto-Daemon + Thin `stdio` Proxy lifecycle, loopback security (bearer token, Origin/CSRF, DNS-rebinding guard), Schema v1 (`migrations/0001_init.sql`, 7 WAL tables), Rust domain structs, state machines, `@mention` parser, Kahn/DFS cycle detector, anti-ping-pong bounce guard, concurrency, and crash recovery |
| [02-mcp-tools-and-api.md](./02-mcp-tools-and-api.md) | MCP Tools & REST/WS API (v1 Core) | Detailed specs for the 17 core MCP tools (`rmcp` `#[tool]`) with JSON schemas, error codes, and idempotency keys; `swarm_add_member` pool `n` and sharded `tasks`; `swarm_post` `wake_targets` and bounce guard; SEP-1865 MCP App (`ui://t3-swarm/dashboard`, CSP, fallback) and `swarm://` resources; core REST/WS routes; wire payload schemas for all 17 `EventType` values |
| [03-t3-integration-and-skill.md](./03-t3-integration-and-skill.md) | T3 Code Integration & Wake Modes | End-to-end T3 Code setup (`t3_mcp_server_update`, Preview Panel, MCP App, `html_render`), multi-provider orchestration (`orchestrator_capabilities`, `delegate_task`, `t3_thread_send`), Wake-on-`@mention` Mode A (Coordinator-driven) and Mode B (Direct Wake Bridge), Git worktree + `@verifier` flow, `@monitor` watchdog (`tokio::time::interval`), quota-pause and hot model-switching, and v1 `skill/SKILL.md` baseline |
| [04-ui-and-graph-spec.md](./04-ui-and-graph-spec.md) | Embedded UI & Graph Replay | `ui/` stack (Vite + Preact + TypeScript + React Flow + embedded Inter Variable font), Dark/Light design tokens aligned with T3 Code, Dual-Surface Transport Adapter (Preview Panel WS / MCP App `postMessage` / Inline HTML), Global Header + tabs (**Overview & Task List** with Checklist/Kanban/DAG views, **Shared Board**, **Members**, **Graph Visualize + Deterministic Replay**), pure reducer `reduceEvents(events, targetSeq)`, and testing strategy |
| [05-v2-software-factory-and-pdd.md](./05-v2-software-factory-and-pdd.md) | **v2.0 Software Factory & PDD Kit** | Additive Schema v2 (`0002_v2_factory.sql`, extended columns + 9 new tables + `memories_fts`), 12 new MCP tools (**29 total**), 16 built-in specialist profiles, self-harvesting skill catalog (`harvest-skills`, `skill-import`), dynamic recursive spawning and parent-scoped ownership, token/cache-hit/cost telemetry (`sync-usage`, pricing table, `>=90%` budget watchdog), adversarial critique protocol, FTS5 long-term memory and compact checkpoints, quota-aware failover and `schedule_task` resume, GitHub Next `pdd-kit` proof-driven development, 4 multi-domain pipeline presets + DB-enforced human approval gates, v2 HTTP APIs, upgraded `doctor`, and security notes |
| [06-mathematical-reliability-engine.md](./06-mathematical-reliability-engine.md) | **v2.0 Mathematical Reliability Engine** | Pure-Rust statistical and decision-theoretic verification module (`migrations/0003_reliability.sql`, `crates/t3-swarm-core/src/reliability.rs`): Blind Commit-Reveal (`SHA-256`), Beta-Binomial Dawid-Skene judge calibration, Kish effective sample size `n_eff` and `1/sqrt(m)` same-family correlation discounting, Cost-Aware Bayesian Log-Odds + Wald-SPRT stopping governor, Split-Conformal abstention and error attribution, and Absorbing DTMC solver (`N = (I - Q)^(-1)`, `B = N R`) |

---

## 2. Cross-Document Consistency & Resolved Design Decisions

All specifications (`00` through `06`) are aligned on the following core contracts:

### Shared Baselines
- **Workspace & crates:** `t3-swarm-core`, `t3-swarm-server`, `t3-swarm-cli`, embedded `ui/` via `rust-embed`, and `skill/SKILL.md`.
- **Runtime & networking:** `T3_SWARM_HOME`, `T3_SWARM_PORT`, default loopback port `4731` (ephemeral fallback `0`), `daemon.lock`, `daemon.json`, and `swarm.db` (SQLite WAL).
- **17 canonical `EventType` values:** preserved unchanged across v1 and v2 so deterministic replay (`reduceEvents(events, targetSeq)`) stays strictly backward compatible.
- **29 MCP tools in v2.0:** 17 v1 core tools (`00`, `02`, `03`, `04`) plus 12 v2 Factory tools (`05`).
- **3 MCP URIs:** `ui://t3-swarm/dashboard`, `swarm://list`, and `swarm://<swarm_id>/snapshot`.
- **Core + v2 HTTP/WS routes:** 10 core routes (`/mcp`, `/`, `/swarm/:swarm_id`, `/healthz`, `/api/v1/swarms`, `/snapshot`, `/events?since_seq=<n>`, `/control`, `/inline-html`, `WS /ws?since_seq=<n>`) plus 6 additive v2 REST endpoints documented in [05-v2-software-factory-and-pdd.md](./05-v2-software-factory-and-pdd.md) (`/v2`, `/artifacts/{artifact_id}/file`, `/gates/{gate_id}/approve`, `/memory/search`, `/skills`, `/quotas`).
- **SQLite schemas:** v1 defines 7 core tables (`swarms`, `members`, `board_posts`, `tasks`, `task_dependencies`, `events`, `kv_meta` plus `idempotency_keys`); v2 (`0002_v2_factory.sql`) adds 9 tables + `memories_fts`; the Mathematical Reliability Engine (`0003_reliability.sql`) adds 3 calibration/evaluation tables.

### Resolved Cross-Spec Decisions
1. **Event count in `00-conventions.md`:** standardized on **17 canonical event types** across every spec and the UI replay engine.
2. **Anti-ping-pong bounce configuration:** standardized on **`max_bounce_budget = 6`** direction reversals (equivalent to 3 back-and-forth review rounds) across DB, API, MCP tools, and UI display (`"3 rounds / 6 turns"`).
3. **Git worktree kill guard & parent-scoped ownership:** `members.has_unlanded_changes: bool` tracks dirty/unmerged status; `swarm_kill_member` enforces `worktree_landed: bool` (default `false`, blocking kills in `worktree` mode unless `force: true` is passed) and `actor_member` for parent-scoped ownership of recursively spawned helpers.
4. **DB-enforced human approval gates:** sensitive pipeline stages (`requires_human_approval = 1`) cannot be self-approved by agents. The MCP tool `swarm_factory_gate` hardcodes `human_approved: false`, causing `409 Conflict` if an agent tries to mark such a gate `passed`; only the CSRF- and header-guarded human endpoint `POST /api/v1/swarms/{id}/gates/{gate_id}/approve` passes `human_approved: true`.

---

## 3. Implementation Roadmap

| Phase | Goal | Key Deliverables | Status |
| --- | --- | --- | --- |
| **Phase 1 - Rust Core & Daemon MVP** | Cargo workspace, SQLite WAL, domain invariants, Auto-Daemon + Thin `stdio` Proxy, and 17 MCP tools over Streamable HTTP | `crates/t3-swarm-core`, `crates/t3-swarm-server`, `crates/t3-swarm-cli`, unit tests for state machines, `@mention` parser, cycle detector, bounce guard, and WAL concurrency | Shipped (v1.0) |
| **Phase 2 - Embedded UI, Graph Replay & MCP App** | Lightweight embedded frontend supporting Preview Panel + MCP App `ui://` | `ui/` (Vite + Preact + TS + React Flow), Global Header + 4 tabs (Overview/Task List 3 views, Board, Members, Graph + Replay scrubber), `reduceEvents` determinism tests, `rust-embed`, `/inline-html` | Shipped (v1.0) |
| **Phase 3 - T3 Code Skill, `@monitor` & E2E** | Package `skill/SKILL.md`, background `@monitor` watchdog, and real multi-provider swarm E2E | `skill/SKILL.md`, `@monitor` backoff engine, Worktree + `@verifier` end-to-end flow, `install-skill` and `doctor` CLI commands | Shipped (v1.0) |
| **Phase 4 - Direct Wake Bridge & UX Polish** | Automated peer-to-peer wakeups and dashboard ergonomics | Mode B Wake Bridge (`T3_SWARM_WAKE_RPC_URL` / `T3_ACP_MCP_*` with debounce, cooldown, rate limit, depth limit, circuit breaker) | Shipped (v1.0) |
| **Phase 5 - v2.0 Universal Factory & PDD Kit** | Expand from coding swarms to multi-domain stage-gate orchestration with proof-driven verification, telemetry, memory, and safety locks | `0002_v2_factory.sql`, 29 MCP tools, 16 built-in profiles, Auto-Mode-B wake, `>=90%` budget watchdog, 6 v2 REST APIs, `FactoryTab` UI, human approval gates, `pdd-kit` `proof_report` Trust Trail, CLI `harvest-skills` / `sync-usage` / `skill-import`, English docs & `SKILL.md` v2.0 | In progress (v2.0) |
| **Phase 6 - Mathematical Reliability Engine** | Quantify and bound LLM verification error across correlated multi-agent judges | `0003_reliability.sql`, pure-Rust `crates/t3-swarm-core/src/reliability.rs`, Blind Commit-Reveal, Beta-Binomial Dawid-Skene, Kish `n_eff`, Wald-SPRT, Split-Conformal abstention, Absorbing DTMC solver | In progress (v2.0) |
