# t3-swarm

[![CI](https://github.com/magnumopus161/t3-swarm/actions/workflows/ci.yml/badge.svg)](https://github.com/magnumopus161/t3-swarm/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](./LICENSE)
[![Rust Edition](https://img.shields.io/badge/Rust-2024%20Edition-orange.svg)](https://www.rust-lang.org/)
[![Release](https://img.shields.io/badge/version-v2.2-emerald.svg)](https://github.com/magnumopus161/t3-swarm)

Universal multi-agent `/swarm` orchestrator and **Software Factory** plugin for **T3 Code**, built as a single fast, self-contained **Rust binary** with an embedded dashboard UI (`Preact` + `TypeScript` + `React Flow` + `Inter`), **SQLite WAL + FTS5** durable state, **MCP Server (`rmcp`)**, **SEP-1865 MCP App (`ui://`)**, and zero core coupling to T3 Code.

> **New here?** Start with the illustrated [**User Guide**](./docs/USER_GUIDE.md) — complete setup, T3 Code walkthrough, screenshots of all 5 dashboard tabs, multi-domain playbooks, and troubleshooting.

![t3-swarm v2.1 Overview Dashboard in T3 Code](./docs/images/01-overview-factory-gates.png)

Quick Flow, implementation readiness, Party Mode, and task-specific briefs are available through the installed skill. The Skill Architect, Skill Evaluator, and Test Architect support authoring, independent evaluation, and risk-based verification. [Read the delivery guide](./docs/USER_GUIDE.md#scale-adaptive-delivery-and-skill-evaluation).

## What's New in v2.2

- **Planning swarms** turn a bounded delivery objective into a validated task DAG. Ask for plan-only mode to review the saved plan, or authorize delivery in the same prompt. See [Plan and deliver from one prompt](#plan-and-deliver-from-one-prompt).
- **Resource-aware scheduling** uses host CPU and available memory to recommend worker concurrency and group ready tasks into waves. Coordinators call `swarm_resource_plan` before dispatching parallel agents and apply its environment recommendations when launching builds.
- **Host Resources & Concurrency** in Factory shows the host snapshot, pressure, and recommended worker slots. See the [scheduler specification](./docs/spec/08-resource-aware-agent-scheduler.md).
- **Dashboard polish** improves readable status colors, responsive stage gates, and navigation in narrow panels.

## What's New in v2.1

- **Autonomous Token & Coordination Optimizer (`optimizer.rs`)** - pure-Rust BwK dual shadow-price router (`lambda`) + Thompson Sampling + VoI escalation, zero-LLM submodular lazy-greedy (CELF) context compactor, DAG Critical-Path Method (CPM) scheduler, AgentPrune sparse communication filter, and DyLAN agent importance pruning.
- **Universal Domain Packs (`domain_packs.rs`)** - declarative 5-block `DomainPack` schema (zero-dep JSON/TOML), **20 starter multi-domain packs** (Software, Cloud/IaC/K8s, Technical SEO/CWV, AI/LLM/RAG, Payments/ERP/Accounting, Healthcare/BIM/Regulated, Quant/Finance, Growth/SEO/Content, Math/Science, Data/ML, Legal/Compliance, Security/Red-Team, Product/Design, Ops/Business, Research, Economics, Physics, Biology, Chemistry, Earth/Climate), On-the-Fly Domain & Verifier Synthesizer, and **Universal Risk-Tier 0/1/2** human-approval enforcement (`human_approval` is daemon-enforced, and live Conformal/SPRT checks from `reliability_evals` automatically block Tier 2 `passed` transitions on Conformal abstention, SPRT `reject`/`continue`, or partial-only blind-vote evaluations; explicit `waived` by a human overrides).
- **Self-Evolving Workflows (`workflow_evolver.rs`)** - AFlow-lite MCTS/UCB1 archive with safe mutations & 3-objective Pareto frontier, plus Brier/Log strictly proper scoring rules and collusion-guarded peer prediction feeding `agent_calibration`.
- **Self-Hosted Audit & Reliability Hardening** - automatic MCP stdio proxy session re-initialization on `401` and `404`, Axum `.route_layer` auth scoping (clean `404` for unknown routes + SVG pixel-bee `/favicon.ico`), resolved critique threads automatically closing child rebuttals, `ok_result` structured JSON fallback, `McpAppTransport` tool alignment, header title truncation fix, and **zero-warning `cargo clippy --workspace --all-targets -- -D warnings`**.

## Highlights

- **37 MCP tools** cover swarm state, the task DAG, the dashboard, Factory workflows, resource planning (`swarm_resource_plan`), plan validation and persistence (`swarm_apply_plan`), and anti-gaming agent scoring (`swarm_score_record`, `swarm_blind_vote`, `swarm_leaderboard`).
- **80 built-in specialist profiles** cover planning (`profile-product-owner`, `profile-business-analyst`, `profile-brainstormer`), Cloud/IaC/K8s/Grafana (`profile-cloud-aws`, `profile-cloud-azure`, `profile-iac-terraform`, `profile-k8s-platform`, `profile-observability-grafana`), security, technical SEO, AI/LLM, .NET/mobile/desktop/embedded/game/payments, and business/regulated professions. The [User Guide lists all groups](./docs/USER_GUIDE.md#52-80-built-in-specialist-profiles).
- **Software Factory & 4 Multi-Domain Pipeline Presets** - built-in stage-gate workflows for `software_factory` (8 stages), `trading_quant` (7 stages), `content_automation` (7 stages), and `math_research` (6 stages), plus custom stages.
- **DB-Enforced Human Approval Gates** - sensitive gates (`human_approval_gate` for live orders and public publishing) cannot be self-approved by agents (`swarm_factory_gate` hardcodes `human_approved: false`); only the CSRF-guarded dashboard endpoint `POST /api/v1/swarms/{id}/gates/{gate_id}/approve` unlocks them.
- **GitHub Next `pdd-kit` Proof-Driven Development** - workflows for `pdd-plan`, `pdd-prove` (Verus, Lean 4, TLA+, Pulse-C/C#), mutant killing, and `proof_report` Trust Trail artifacts (**Proven** / **Tested** / **Trusted Assumptions**) surfaced directly in the dashboard.
- **Mathematical Reliability Engine** - pure-Rust statistical verification architecture covering Blind Commit-Reveal, Beta-Binomial Dawid-Skene judge calibration, Kish `n_eff` correlation discounting, Wald-SPRT stopping, Split-Conformal abstention, and Absorbing DTMC modeling ([docs/spec/06-mathematical-reliability-engine.md](./docs/spec/06-mathematical-reliability-engine.md)).
- **Token Telemetry, Cache-Hit Tracking & Budget Watchdog** - per-member fresh/cache-read/cache-write/output/reasoning token and USD tracking, automatic optimization hints (`<40%` cache hit, compact handoff prompts), `>=90%` budget watchdog alerts, and idempotent local transcript sync (`t3-swarm sync-usage`).
- **Adversarial Critique Protocol** - evidence-backed `critique` / `rebuttal` / `ruling` threads with mandatory non-empty `evidence_ref` integrated with the anti-ping-pong bounce guard (`max_bounce_budget = 6` reversals = 3 rounds).
- **Persistent FTS5 Memory, Checkpoints & Self-Harvesting Skills** - cross-swarm SQLite FTS5 (`bm25`) knowledge base (`semantic`, `episodic`, `lesson`, `decision`), compact `[Compact Handoff Checkpoint]` prompts for `freshContext: true`, and CLI commands `harvest-skills` / `skill-import`.
- **Quota-Aware Auto-Failover & Auto-Mode-B Wake Bridge** - `swarm_quota_route` selects the next healthy model or returns a `schedule_task` payload for zero-polling reset resume; Mode B automatically activates when `T3_SWARM_WAKE_RPC_URL`, `T3_ACP_MCP_CALL`, or `T3_ACP_MCP_NODE` is present.
- **Recursive Helper Spawning Guardrails** - atomic enforcement of `max_spawn_depth`, `max_active_members`, `can_spawn_helpers`, pre-spawn budget caps, and parent-scoped `actor_member` kill ownership.
- **5-Tab Mission & Factory Dashboard UI** - Overview (Stage-Gate Strip with Human Approval button, Screenshot Timeline with zoom modal, PDD `proof_report` badge), Task List (Checklist / Kanban / DAG), Shared Board, Members (profile, spawn depth, telemetry/cache-hit pills), Graph Visualize + Deterministic Replay (17 canonical events), and the **Factory Tab** (Telemetry & Budget, Debate & Critiques, FTS5 Memory & Skills Search, Quotas & Failover).

## Architecture

```text
T3 Code Agent(s)
   |  stdio (JSON-RPC)
   v
t3-swarm mcp  --(auto-spawn & bearer token reload)-->  t3-swarm serve (127.0.0.1:4731)
                                                          |-- Streamable HTTP MCP (/mcp, 37 tools)
                                                          |-- REST & WS API (/api/v1/*, v1 + v2)
                                                          |-- Embedded 5-Tab UI (/, /swarm/:id)
                                                          |-- Static Snapshot (/inline-html)
                                                          |-- @monitor Watchdog + >=90% Budget Guard
                                                          |-- Auto-Mode-B Wake Bridge
                                                          +-- SQLite WAL + FTS5 (swarm.db)
```

- **Workspace crates:**
  - `crates/t3-swarm-core`: SQLite WAL + FTS5 schema (`0001_init.sql` through `0005_agent_scoring.sql`), 80 built-in profiles, 20 domain packs, pricing table, skill harvester, transcript sync, IDs, state machines, `@mention` parser, DAG cycle detector, bounce guard, and recursive spawn guardrails.
  - `crates/t3-swarm-server`: `rmcp` MCP server (37 tools) & resources, `axum` REST/WS server (v1 + v2 routes, safe screenshot streaming, CSRF-guarded human gate approval), loopback security, `@monitor` watchdog, Auto-Mode-B Wake Bridge, `rust-embed` assets.
  - `crates/t3-swarm-cli`: `t3-swarm` binary (`mcp`, `serve`, `status`, `open`, `stop`, `install-skill`, `harvest-skills`, `sync-usage`, `skill-import`, `doctor`).
- **Frontend:** `ui/` (`Vite` + `Preact` + `TypeScript` + `@xyflow/react` + `lucide-preact` + embedded `Inter` Variable font).
- **Agent protocol skill:** [skill/SKILL.md](./skill/SKILL.md) (`name: t3-swarm`).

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

Verify health, effective wake mode, and installed proof/math backends:

```sh
t3-swarm doctor
```

### Plan and deliver from one prompt

Paste this into a T3 Code thread in your project.

> Use the `t3-swarm` skill to plan and deliver a local CSV export for the existing report command. Add `--format csv` with a header row, preserve the default text output, and add a regression test for each format. Keep changes to the report command and its tests. Have the Product Owner define scope, the Business Analyst write acceptance criteria, and the Brainstormer compare implementation options. As Coordinator, save the task DAG with `swarm_apply_plan`, then delegate implementation and independent verification as resources allow. Keep delivery local and report the verified results.

For **plan-only mode**, ask the Coordinator to stop after saving the DAG and return the swarm ID, task dependencies, and open decisions. Implementation and verification wait for a follow-up request to execute.

The daemon validates and persists the DAG through `swarm_apply_plan`. The T3 Code Coordinator calls native or T3 delegation tools to run agents. During delivery it checks `swarm_task_ready` and `swarm_resource_plan` and launches eligible work that fits the recommended wave. Resource recommendations are advisory. External actions require separate user authorization. See the [planning workflow in the User Guide](./docs/USER_GUIDE.md#32-planning-swarm-workflow).

## CLI Commands

| Command | Description |
| --- | --- |
| `t3-swarm mcp` | Run thin `stdio` <-> Streamable HTTP MCP proxy (auto-starts daemon if needed; reloads token on HTTP 401) |
| `t3-swarm serve [--daemon] [--port <port>] [--no-idle-exit]` | Run the HTTP/WS/MCP daemon on loopback |
| `t3-swarm status` | Print JSON status of the running daemon |
| `t3-swarm open [swarm_id] [--print-only]` | Ensure daemon is running and open/print dashboard URL |
| `t3-swarm stop` | Gracefully shut down the running daemon |
| `t3-swarm set-human-passphrase [--clear]` | Set or clear a salted iterated SHA-256 human gate approval passphrase (min 8 ASCII chars) |
| `t3-swarm install-skill [--dir <path>] [--force]` | Write embedded `SKILL.md` to Claude, Codex, and Agents skill directories |
| `t3-swarm harvest-skills [path] [--dry-run]` | Scan repo manifests, recent git-fix lessons, and local `SKILL.md` files into `skills_catalog` and memory |
| `t3-swarm sync-usage [--swarm <id>] [--member <name>] [--path <path>] [--dry-run]` | Parse local Claude/Codex/Antigravity JSONL transcripts and record token/cache usage idempotently |
| `t3-swarm skill-import <path> [--domain <domain>] [--tags <csv>]` | Import a `SKILL.md` file or directory of skills into `skills_catalog` |
| `t3-swarm doctor` | Emit structured JSON diagnostics (daemon, SQLite WAL, `wake_effective_mode`, `pdd_and_math_backends`, installed skills) |

## Environment Variables

| Variable | Default | Purpose |
| --- | --- | --- |
| `T3_SWARM_HOME` | Platform local data dir + `/t3-swarm` | Directory storing `swarm.db`, `daemon.json`, and `daemon.lock` |
| `T3_SWARM_PORT` | `4731` | Preferred loopback port (falls back to ephemeral port `0` if busy) |
| `T3_SWARM_IDLE_TIMEOUT_SECS` | `1800` (in `--daemon` mode) | Auto-exit after idle period with no active swarms or WS clients (`0` disables) |
| `T3_SWARM_WAKE_MODE` | `auto` | `auto` enables Mode B when `T3_SWARM_WAKE_RPC_URL`, `T3_ACP_MCP_CALL`, or `T3_ACP_MCP_NODE` is present; set `coordinator` to force Mode A |
| `T3_SWARM_WAKE_RPC_URL` | *(unset)* | Loopback JSON-RPC endpoint for Mode B (`127.0.0.1`, `localhost`, or `::1` only) |
| `T3_SWARM_WAKE_RPC_TOKEN` | *(unset)* | Optional bearer token for `T3_SWARM_WAKE_RPC_URL` |
| `T3_SWARM_HUMAN_PASSPHRASE` | *(unset)* | Optional passphrase overriding the DB hash for human gate approvals; hides `<meta name="t3-swarm-human-token">` from `GET /` |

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

- **Illustrated User Guide:** [docs/USER_GUIDE.md](./docs/USER_GUIDE.md)
- Technical specifications index: [docs/spec/README.md](./docs/spec/README.md)
- v2.0 Software Factory & PDD Kit spec: [docs/spec/05-v2-software-factory-and-pdd.md](./docs/spec/05-v2-software-factory-and-pdd.md)
- Mathematical Reliability Engine spec: [docs/spec/06-mathematical-reliability-engine.md](./docs/spec/06-mathematical-reliability-engine.md)
- v2.1 Autonomous Optimizer & Universal Domain Packs spec: [docs/spec/07-v2.1-autonomous-optimizer-and-universal-domains.md](./docs/spec/07-v2.1-autonomous-optimizer-and-universal-domains.md)
- Agent protocol skill (v2.2): [skill/SKILL.md](./skill/SKILL.md)
- Source repository: [github.com/magnumopus161/t3-swarm](https://github.com/magnumopus161/t3-swarm)

## License

[MIT](./LICENSE) (c) 2026 magnumopus161
