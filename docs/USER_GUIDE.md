# t3-swarm User Guide (v2.2)

Welcome to **t3-swarm**, a fast, single-binary Rust orchestrator that brings full multi-agent `/swarm` coordination, a **Software Factory** stage-gate pipeline, adversarial critiques, persistent FTS5 memory, token/cost telemetry, mathematical reliability verification, and universal multi-domain packs directly into **T3 Code** — with zero core modifications to T3 Code.

---

## Table of Contents

1. [Architecture & Zero-Coupling T3 Code Integration](#1-architecture--zero-coupling-t3-code-integration)
2. [Installation & Setup in T3 Code](#2-installation--setup-in-t3-code)
3. [Quickstart: Running Your First Swarm in T3 Code](#3-quickstart-running-your-first-swarm-in-t3-code)
4. [Visual Tour of the T3 Code Dashboard](#4-visual-tour-of-the-t3-code-dashboard)
5. [Multi-Domain Playbooks & Universal Domain Packs (v2.1)](#5-multi-domain-playbooks--universal-domain-packs-v21)
6. [Mathematical Reliability & Autonomous Token Optimization](#6-mathematical-reliability--autonomous-token-optimization)
7. [Complete 37-Tool MCP Reference](#7-complete-37-tool-mcp-reference)
8. [CLI Cheat Sheet, Environment Variables & Troubleshooting](#8-cli-cheat-sheet-environment-variables--troubleshooting)

---

## 1. Architecture & Zero-Coupling T3 Code Integration

`t3-swarm` runs as a lightweight loopback daemon plus a thin `stdio` MCP proxy. T3 Code launches `t3-swarm mcp` on demand; the proxy automatically starts the daemon if absent, authenticates using a rotating per-start CSPRNG bearer token stored in `daemon.json`, and forwards JSON-RPC requests over Streamable HTTP.

```text
T3 Code Agent(s)
   |  stdio JSON-RPC (with automatic 401/404 session re-init)
   v
t3-swarm mcp  --->  t3-swarm serve (127.0.0.1:4731)
                       |-- Streamable HTTP MCP (/mcp, 37 tools)
                       |-- REST & WebSocket API (/api/v1/*, v1 + v2)
                       |-- Embedded 5-Tab Dashboard (/, /swarm/:id)
                       |-- SEP-1865 MCP App (/mcp-app.html) & Static Snapshot
                       |-- @monitor Watchdog + >=90% / >=100% Budget Alerts
                       |-- Auto-Mode-B Wake Bridge (T3_ACP_MCP_*)
                       +-- SQLite WAL + FTS5 (swarm.db, schema v5)
```

### Key Runtime Guarantees

- **Zero Core Coupling:** Works with any T3 Code installation via standard MCP registration and the `SKILL.md` agent protocol.
- **Resilient Long-Lived MCP Proxy:** If the daemon restarts mid-session, `t3-swarm mcp` detects HTTP `401` (rotated bearer token), HTTP `404` (lost in-memory session ID), or transport errors, reloads `daemon.json`, replays cached `initialize` + `notifications/initialized`, and retries the caller's request seamlessly.
- **Loopback Security:** Anti-DNS-rebinding `Host` guard across all endpoints; `.route_layer` bearer-token enforcement strictly on `/mcp` and `/_internal/shutdown` (so unknown public paths cleanly return `404 Not Found`); exact scheme/port `Origin` and `Sec-Fetch-Site` (`same-origin`/`none`) CSRF checks on mutating dashboard endpoints; explicit `X-T3-Swarm-Human: 1` header plus a per-daemon `X-T3-Swarm-Human-Token` meta token required for human approval gates in zero-config mode. For strict isolation against loopback HTTP scraping by agents, configure `T3_SWARM_HUMAN_PASSPHRASE` or run `t3-swarm set-human-passphrase` (the server then omits any approval token from `GET /` and requires `X-T3-Swarm-Human-Passphrase` verified against an iterated salted SHA-256 hash).
- **Auto-Mode-B Wake Bridge:** Automatically activates Mode B (push wakeups) whenever `T3_SWARM_WAKE_MODE` is unset or `auto` and `T3_SWARM_WAKE_RPC_URL`, `T3_ACP_MCP_CALL`, or `T3_ACP_MCP_NODE` is present. Set `T3_SWARM_WAKE_MODE=coordinator` to force Coordinator-driven Mode A.
- **Embedded Assets & Bee Favicon:** All dashboard assets (Preact, TypeScript, React Flow, Lucide Icons, offline Inter Variable font including Latin + Vietnamese subsets, and pixel-bee SVG `/favicon.ico`) are compiled directly into the Rust binary via `rust-embed`.

---

## 2. Installation & Setup in T3 Code

### 2.1 Install the Binary & Agent Skill

**Windows (PowerShell):**

```powershell
.\scripts\install.ps1
```

**macOS / Linux:**

```sh
./scripts/install.sh
```

The installer:
1. Places `t3-swarm` / `t3-swarm.exe` in your platform local data directory (`%LOCALAPPDATA%\t3-swarm\bin\` on Windows, `${XDG_DATA_HOME:-$HOME/.local/share}/t3-swarm/bin/` on macOS/Linux).
2. On Windows, safely renames any running locked binary (`t3-swarm.exe.old-<timestamp>`) before copying the replacement.
3. Runs `t3-swarm install-skill` to copy the embedded v2.0 `SKILL.md` into Claude, Codex, and Agents skill directories.

### 2.2 Register with T3 Code

Register the MCP server inside T3 Code using `t3_mcp_server_update` (do not edit `settings.json` directly):

- **Name:** `t3-swarm`
- **Command:** installed path to `t3-swarm` or `t3-swarm.exe`
- **Args:** `["mcp"]`
- **Env:** `{}` (optional overrides listed in [Section 8](#8-cli-cheat-sheet-environment-variables--troubleshooting))

### 2.3 Seed Local Skills & Run Diagnostics

From the root of any project you want agents to understand:

```sh
# Refresh embedded SKILL.md across Claude, Codex, and Agents directories
t3-swarm install-skill --force

# Scan repo manifests, recent git-fix lessons, and local SKILL.md files into FTS5 memory & catalog
t3-swarm harvest-skills .

# Verify daemon health, WAL mode, effective wake mode, proof backends, and skills
t3-swarm doctor
```

Example healthy `t3-swarm doctor` output:

```json
{
  "daemon_running": true,
  "daemon_port": 4731,
  "db_wal_mode": "wal",
  "wake_mode": "auto",
  "wake_effective_mode": "mode_b",
  "acp_mcp_call_set": true,
  "acp_mcp_node_set": true,
  "pdd_and_math_backends": {
    "python": true,
    "pdd": false,
    "verus": false,
    "lean": false,
    "tlc": false,
    "ast-grep": false
  },
  "skills": [
    { "provider": "claude", "installed": true, "up_to_date": true },
    { "provider": "codex", "installed": true, "up_to_date": true },
    { "provider": "agents", "installed": true, "up_to_date": true }
  ]
}
```

> **Tip:** Open a fresh T3 Code thread after installing or upgrading `t3-swarm` so the agent receives the refreshed 37-tool MCP schema.

---

## 3. Quickstart: Running Your First Swarm in T3 Code

### 3.1 Copy-Paste Prompt Examples

**Software Factory (Code + Review + Proof Trail):**

> Start a `t3-swarm` using the `software_factory` preset to implement rate limiting across the API crate. Recruit `architect`, `backend-rust`, `critic`, and `prover`, run parallel workers with disjoint file ownership, require evidence-backed adversarial critiques, track token/cache telemetry, and keep the dashboard open.

**Quant / Financial Research (with Mandatory Human Approval Gate):**

> Run a `t3-swarm` with the `trading_quant` preset to analyze historical momentum signals on our CSV dataset, run a risk/drawdown audit, and stop at `human_approval_gate` before any external order action.

**Content Automation:**

> Run a `t3-swarm` with the `content_automation` preset to research trending topics, draft a release post, fact-check all claims with citations, and wait for human approval in the Factory dashboard before publishing.

**Mathematics & Formal Research:**

> Run a `t3-swarm` with the `math_research` preset to formalize the conjecture, dispatch two independent solvers plus a counterexample-hunting Python script, and summarize proof assumptions in a `proof_report` artifact.

### 3.2 Planning swarm workflow

Start with a bounded objective, the files or features in scope, and how you want the result verified. Paste a single prompt into a T3 Code thread in the project.

> Use the `t3-swarm` skill in plan-only mode for a local CSV export on the existing report command. Plan `--format csv` with a header row, preserve the default text output, and include one regression test per format. Scope the work to the report command and its tests. Have the Product Owner define scope, the Business Analyst write acceptance criteria, and the Brainstormer compare implementation options. As Coordinator, turn their recommendations into tasks for a worker and an independent verifier, then validate and save the DAG with `swarm_apply_plan`. Return the swarm ID, task dependencies, and open decisions. Stop before implementation and verification.

| Participant | Responsibility |
| --- | --- |
| Product Owner (PO), `profile-product-owner` | Defines the outcome, priorities, and scope boundaries. |
| Business Analyst (BA), `profile-business-analyst` | Turns the objective into requirements, edge cases, and testable acceptance criteria. |
| Brainstormer, `profile-brainstormer` | Compares viable approaches and documents their tradeoffs. |
| Coordinator | Resolves planning input into a task DAG and calls native or T3 delegation tools to run planning and delivery agents. |
| Worker | Implements an assigned task within its file scope and records verification evidence for review. |
| Verifier | Independently checks the worker's result against the acceptance criteria and reports a verdict. |

1. The Coordinator initializes the swarm and delegates planning roles as needed. It combines their input into tasks with acceptance criteria, owned paths, verification steps, and dependencies.
2. The Coordinator submits the plan with `swarm_apply_plan`. The daemon validates the task DAG and saves the tasks and dependencies in one transaction. In **plan-only mode**, the Coordinator returns the saved plan for review and stops before dispatching implementation or verification.
3. To run the saved plan, ask the Coordinator to execute it using the swarm ID. To authorize local delivery in the original prompt, ask it to execute the validated plan after saving. The Coordinator uses `swarm_task_ready` to check dependency readiness and `swarm_resource_plan` to check current host capacity and suggested waves. It claims an eligible task using `swarm_task_update` with `expected_status: "pending"` before launching its worker. If the task already started or its prerequisites are unfinished, the claim fails. The Coordinator replans as work completes or host pressure changes.

The daemon owns validation and durable state. The T3 Code agent owns execution, including decisions about when to call native or T3 delegations. The resource planner suggests concurrency and build settings. The Coordinator applies them when launching work, and machine-wide limits remain outside the planner's scope. External actions such as publishing, deploying, or placing orders require separate user authorization.

### Build a local application from one prompt

Ask the Coordinator to plan and execute delivery in the same request. Give it the users, main workflows, constraints and the checks that define a finished application. Include the scope of any deployment or publishing authorization. The Coordinator drives the work in T3 Code and records its progress and evidence in the daemon. Human approval gates still require a person to approve them.

The daemon defaults to eight active members per swarm and accepts a configurable limit from one to 64. The Coordinator schedules ready tasks in waves according to available resources and provider limits. A project can accumulate more tasks over time than it can run concurrently.

> Use `$t3-swarm` in Full Factory mode to build a local inventory app in this repo. A shop owner can add products, record stock movements, view low stock, and export inventory to CSV. Use SQLite and include sample data. Have the Coordinator save the DAG and then execute it, verify the core workflows with an independent QA agent, fix defects, and deliver a runnable build plus a README with setup instructions. Finish when a clean checkout can start the app and the end-to-end checks pass. Make reversible local decisions and record them. Stop for required human approval or missing access.

### Scale-adaptive delivery and skill evaluation

Call `swarm_delivery_route` after checking the change scope and verification plan. Quick Flow handles a bounded, single-component change in two steps: write and check a short spec, then implement and verify. Full Factory runs the planning roles for complex work, unclear requirements or approvals. Initialize an `implementation_readiness` stage before implementation, preserving any existing approval requirements. Tasks cannot start while this stage is present and has not passed. Record reviewer notes against the current spec.

Ask the skill for `/party-mode` to compare architecture, implementation, QA and security concerns. Invoke this phrase through the `t3-swarm` skill in T3 Code. Use `profile-test-architect` to map risk to tests and give workers just their relevant requirements, paths, dependencies and verification criteria.

For skill creation, `profile-skill-architect` drafts the bundle and `profile-skill-evaluator` runs independent baseline and candidate cases. Submit observed results through `swarm_skill_evaluate`. Publishing to the catalog is a separate coordinator decision after a passing verdict.

### 3.3 Coordinator Lifecycle Inside T3 Code

1. **Bootstrap:** Call `swarm_init` (title, goal, repo, branch, `cost_budget_usd`, `token_budget`), then `swarm_factory_init` (built-in preset or custom stage specs).
2. **Load Context:** Query `swarm_memory_search` (reuse lessons from prior swarms) and `swarm_skill_search` (match built-in specialist profiles and harvested repo skills).
3. **Register members and save the plan.** Use `swarm_add_member` to record member profiles and workspace modes. Use `swarm_apply_plan` to validate and persist a task DAG, or use `swarm_task_create` and `swarm_task_dep` for individual tasks and dependencies.
4. **Dispatch eligible workers in T3 Code.**
   - Check `swarm_task_ready` and `swarm_resource_plan` before launching work that fits the current wave.
   - Call `orchestrator_capabilities` once per thread before the first `delegate_task`.
   - Use `delegate_task` with `isolation: "worktree"` for concurrent code edits on disjoint files.
   - Use **`t3_thread_transfer`** (`fork` / `merge_back`) to clone a warm prompt-cached coordinator context into a new worker thread.
   - Use **`t3_thread_configure`** for live model hot-switching when a member needs a stronger model or hits quota limits.
5. **Collaborate, Debate & Track:**
   - Post updates on the Shared Board (`swarm_post`).
   - Run evidence-backed peer challenges via `swarm_critique` (`critique` -> `rebuttal` -> `ruling`, each requiring a non-empty `evidence_ref` such as `file:line`, test output, or commit SHA).
   - Record per-turn token/cache usage (`swarm_usage_report`) or import local transcripts afterward (`t3-swarm sync-usage`).
   - Save compact checkpoints (`swarm_checkpoint`) before context compaction (`freshContext: true`).
6. **Quota Failover & Zero-Polling Resume:**
   - Call `swarm_quota_route` to mark exhausted models and automatically pick the next healthy fallback.
   - When all candidates are exhausted, `swarm_quota_route` emits a ready-to-pass `schedule_task` payload to wake the swarm after the reset timestamp — no polling loops needed.
7. **Stage Gates & Human Approval:**
   - Agents advance automated gates with `swarm_factory_gate` (which always enforces `human_approved: false` on the server).
   - Gates marked `requires_human_approval: true` stay locked until you click **Approve Gate** in the dashboard.
8. **Distill & Finish:** Store verified decisions and bug-fix lessons with `swarm_memory_put`, attach `proof_report` or `screenshot` artifacts with `swarm_artifact_add`, and share the live dashboard link (`swarm_open_ui`).

---

## 4. Visual Tour of the T3 Code Dashboard

Use the web dashboard in T3 Code's Preview panel for live task, board and graph updates. Factory data, including readiness gates and telemetry, refreshes every 15 seconds while live Overview or Factory is visible, and remains a snapshot between requests. Use **Refresh gate status** or **Factory → Refresh** for an immediate update. Refresh pauses in hidden tabs and replay. The inline MCP App uses manual snapshot updates and never polls MCP tools. Screenshot/proof artifacts and human gate approval currently require the web dashboard.

Screenshots were refreshed on December 29, 2026 in **T3 Code's Preview panel** against the installed daemon. The images use the local dogfooding, Party Mode and regression swarms. The [extended screenshot tour](./SCREENSHOT_TOUR.md) includes the swarm switcher at 390 CSS pixels, readiness before and after approval, replay, task views, resource planning, searches, quota state and screenshot zoom. The [technical audit](./TECHNICAL_AUDIT_2026-12-29.md) records the fixes and test evidence.

### 4.1 Overview, PDD Proof Report & Stage Gates

The **Overview** tab opens with the obsidian-and-bee header (swarm switcher, `Live` WebSocket indicator, member state counters, and `Close` control), task progress bar, bounce-budget guard, **PDD Proof Report Trust Trail** (`Proven` / `Tested` / `Trusted`), **Stage Gates** strip, and switchable task views (**Checklist**, **Kanban**, **Dependency DAG**).

- Whenever a swarm registers `screenshot` artifacts, a **Visual Screenshot Timeline** strip appears above the task list. Open a thumbnail to zoom. Tab and Shift+Tab cycle through the dialog controls. Escape closes the dialog and returns focus to the thumbnail. Prev/Next appears when multiple screenshots exist.
- Pending gates with `requires_human_approval: true` render an inline **Approve Gate** button backed by `POST /api/v1/swarms/{id}/gates/{gate_id}/approve` (requiring exact-origin CSRF validation, `X-T3-Swarm-Human: 1`, and the per-daemon `X-T3-Swarm-Human-Token` injected into the served HTML meta tag).

![Overview tab showing task progress, PDD Proof Report Trust Trail, Stage Gates, and task checklist](./images/01-overview-factory-gates.png)

### 4.2 Interactive Bee Graph & Deterministic Event Replay

The **Graph** tab uses **React Flow** to visualize directed `@mention` edges (edge width scales with mention count), role-colored pixel-bee avatars (the Coordinator wears a crown), and a full **Deterministic Replay Scrubber** over the 17 canonical lifecycle event types (`1x` / `2x` / `5x`, step back/forward, `Fit`, `Reset`, `Hide inactive`, `Expand @all`).

![Graph tab showing React Flow bee topology and deterministic event replay timeline](./images/02-graph-bee-topology.png)

### 4.3 Shared Board & User Steer Composer

The **Board** tab is the append-only audit log of briefs, updates, reviews, verdicts, alerts, and user steers. Filter by sender (`From`), recipient (`To`), message `Kind`, linked `Task`, or full-text search. Use the bottom composer to post a live steer directly to `@coordinator`, `@all`, or any specialist (`Ctrl+Enter` to send).

![Board tab showing filtered adversarial critique, rebuttal, ruling, and verdict messages](./images/03-board-adversarial-critiques.png)

#### Live example: four-agent Party Mode roundtable

Ask the Coordinator to run `/party-mode` with a specific architecture question. Architect, engineer, QA, and security reviewers receive the same question and constraints. Each returns a recommendation, caveat, and repository evidence. The Coordinator records the chosen option, rationale, dissent, and unresolved blockers in a `verdict` post.

![Live Party Mode board in T3 Code showing security, architect, engineer, and QA reviews followed by the Coordinator verdict](./images/08-live-party-mode-board.png)

This live capture shows all four independent reviews and the final consensus about implementation readiness. Use **Kind: review** to read the specialist findings, or **Kind: verdict** to find the decision. The message badges identify the author, role, provider, and linked task. **Follow: On** keeps the board near new messages. The `Live` indicator describes the dashboard connection; this roundtable had already finished when the screenshot was taken.

Open the captured swarm on the same machine at [the live Party Mode board](http://127.0.0.1:4731/swarm/swm_0sviknd7arsb?tab=board). Swarm IDs and ports belong to the local installation; use `swarm_open_ui` to obtain the URL for another swarm.

### 4.4 Members, Specialist Profiles & Per-Member Telemetry

The **Members** tab groups agents by state (`Coordinator`, `Active`, `Waiting`, `Paused (Quota)`, `Retired (Killed)`), showing each member's assigned specialist profile, spawn depth, token/USD/cache-hit pill, read cursor, and quick actions (**Graph**, **Switch Model**, **Kill**). The UI's “Waiting (0-token)” label describes the recorded member state; actual provider usage must be checked through telemetry and the host run state.

![Members tab showing specialist profile badges, recorded waiting states, and telemetry pills](./images/04-members-profiles-telemetry.png)

### 4.5 Software Factory and Delivery Pipeline

The **Factory** tab opens with the delivery pipeline. Each stage shows its gate status, approval needs, evidence and assigned tasks when present. Use **Open Stage Gates** to review or approve gates in Overview. Expand **Tasks outside pipeline stages** to find tasks that have no matching stage.

Below the pipeline, **Operations** shows token and cost budgets, prompt cache usage, per-member telemetry and resource recommendations. The Factory tab badge highlights open critiques and pending human approvals.

![Software Factory showing the delivery pipeline, gate results and tasks assigned to stages](./images/26-factory-delivery-pipeline.png)

![Operations beneath the pipeline showing telemetry and budgets](./images/05-factory-telemetry-budget.png)

### Host Resources & Concurrency

Open **Factory** to see the daemon host's CPU count, available RAM, pressure level, and recommended concurrency. Use `swarm_task_ready` for dependency readiness and call `swarm_resource_plan` with the swarm ID to plan waves for the open task DAG. Dispatch ready tasks that fit the current wave and apply the recommended `CARGO_BUILD_JOBS`, `RAYON_NUM_THREADS`, and `NODE_OPTIONS` to the corresponding worker commands. Request a fresh plan when host pressure changes. These are advisory settings for the Coordinator's launches.

Inspect the same host snapshot with `t3-swarm doctor` or `GET /api/v1/system/resources`. The [scheduler specification](./spec/08-resource-aware-agent-scheduler.md) describes workload tiers and defaults.

### 4.6 Adversarial Debate, FTS5 Memory & Skills Catalog

Scrolling down the **Factory** tab reveals:
- **Debate & Critiques:** threaded `critique` / `rebuttal` / `ruling` cards with severity, round number, status, and `evidence_ref` chips. The header counts open root critiques; historical reply status labels can differ from the current root decision.
- **Persistent Memory (FTS5):** live BM25 full-text search filtered by tier (`semantic`, `episodic`, `lesson`, `decision`), confidence score, tags, and hit count.
- **Skills Catalog:** searchable catalog of built-in specialist profiles plus harvested repository and local `SKILL.md` skills. Counts depend on the installed catalog and active query.
- **Quotas & Failover:** provider/model availability cards, reset timestamps, cooldown timers, and configured fallback routes.

![Factory tab showing critique threads and their evidence](./images/06-factory-debates-memory-skills.png)

![Factory memory and skills search with current catalog results](./images/13-memory-skills.png)

---

## 5. Multi-Domain Playbooks & Universal Domain Packs (v2.1)

### 5.1 Built-in Pipeline Presets (`swarm_factory_init`)

| Preset | Stages | Human-Approval Gate |
| --- | --- | --- |
| `software_factory` | `intake` -> `spec` -> `design_review` -> `implement` -> `verify` -> `pdd_prove` -> `merge` -> `release` | Optional (via custom stages) |
| `trading_quant` | `market_data` -> `thesis_analysis` -> `risk_audit` -> `backtest_sim` -> `human_approval_gate` -> `execute_order` -> `post_trade_journal` | **Yes** (`human_approval_gate`) |
| `content_automation` | `topic_research` -> `outline_brief` -> `draft_copy` -> `fact_check_critic` -> `media_visual` -> `human_approval_gate` -> `schedule_publish` | **Yes** (`human_approval_gate`) |
| `math_research` | `problem_formalize` -> `parallel_solvers` -> `counterexample_hunt` -> `formal_proof` -> `independent_verify` -> `final_writeup` | Optional |

### 5.2 80 Built-in Specialist Profiles

Seeded idempotently on daemon startup:

- **Planning (3):** `profile-product-owner`, `profile-business-analyst`, `profile-brainstormer`.
- **Engineering & Delivery (9):** `profile-architect`, `profile-backend-general`, `profile-backend-rust`, `profile-dotnet-csharp`, `profile-frontend-ui`, `profile-db-perf`, `profile-sec-auditor`, `profile-qa-e2e`, `profile-devops-ci`.
- **Cloud, IaC, Platform & Observability (8):** `profile-cloud-aws`, `profile-cloud-azure`, `profile-cloud-gcp`, `profile-edge-cloudflare`, `profile-iac-terraform`, `profile-k8s-platform`, `profile-observability-grafana`, `profile-network-finops`.
- **Security Deep-Dive & Web3 (3):** `profile-cloud-sec-iam`, `profile-dfir-secops`, `profile-smart-contract-auditor`.
- **Technical SEO, Growth & Localization (3):** `profile-technical-seo`, `profile-product-analytics-cro`, `profile-i18n-localization`.
- **Specialized Engineering (7):** `profile-llm-ai-engineer`, `profile-mobile-engineer`, `profile-desktop-app-engineer`, `profile-perf-load-engineer`, `profile-embedded-iot`, `profile-game-media-engineer`, `profile-payments-commerce`.
- **Enterprise, Business & Non-IT Industries (12):** `profile-erp-crm-architect`, `profile-accounting-tax`, `profile-hr-talent`, `profile-project-delivery-pm`, `profile-customer-success-cx`, `profile-sales-revops`, `profile-supply-chain-logistics`, `profile-healthcare-clinical`, `profile-industrial-cad-bim`, `profile-education-instructional`, `profile-paid-media-sem`, `profile-pr-brand-comms`.
- **Review, Proof, Efficiency & Skill Governance (7):** `profile-critic`, `profile-judge`, `profile-optimizer`, `profile-prover`, `profile-skill-architect`, `profile-skill-evaluator`, `profile-test-architect`.
- **Science, Finance, Law, Content & Operations (28):** `profile-quant-analyst`, `profile-risk-officer`, `profile-content-strategist`, `profile-fact-checker`, `profile-math-researcher`, plus 23 additional specialist profiles (engineering, data, science, economics, finance, law, operations, and `profile-skill-scout`) discoverable with `swarm_skill_search`.

Catalog search returns 100 summaries by default. Pass the response's `next_offset` as `offset` to read another page, or search by exact `skill_id` to retrieve its full instructions. REST clients can use the same pagination at `/api/v1/skills` with `q`, `limit`, and `offset`.

### 5.3 Universal Domain Packs (`domain_packs.rs`) & Risk-Tier 0/1/2

In v2.1, `t3-swarm-core` ships a declarative 5-block **`DomainPack`** schema (`artifacts`, `roles`, `stages`, `verifier_tier`, `mcp_bindings`) with zero-dependency JSON and TOML round-tripping:

- **20 Domain Packs:** Software Engineering, Cloud/Terraform IaC/Kubernetes (`cloud-platform-iac`), Technical SEO & CWV (`technical-seo-web-perf`), LLM/RAG/Agents (`ai-llm-engineering`), Payments/ERP/Accounting (`commerce-enterprise-ops`), Healthcare/Civil/BIM/Regulated (`healthcare-industrial-regulated`), Economics, Physics, Biology/Biomedicine, Chemistry, Earth/Climate, Quant/Finance, Growth/SEO/Content, Math/Science, Data/ML, Legal/Compliance, Security/Red-Team, Product/Design, Operations/Business, and Academic Research.
- **On-the-Fly Domain & Verifier Synthesizer:** When a task brief does not match any existing pack above threshold, the synthesizer deterministically generates a valid `DomainPack` (roles, stages, verification rubric, and verifier command template).
- **Domain Pack risk rubric:**
  - **Tier 0 (Read-Only / Sandbox):** fully autonomous (research, analysis, simulations, drafts).
  - **Tier 1 (Reversible Write):** the Coordinator follows the pack's verifier and evidence requirements for changes such as branch commits and staging docs.
  - **Tier 2 (Irreversible / External Side-Effect):** the daemon enforces human approval on marked gates. The pack's SPRT, Conformal and artifact requirements belong to the Coordinator's verification rubric and must be reviewed before requesting approval.

`swarm_domain_pack` (lookup or selection) and `swarm_factory_init` return `gate_enforcement` to identify which checks run in the daemon. For Tier 2 gates requiring human approval, `statistical_checks` is `daemon_enforced_when_eval_present`: when a `reliability_evals` snapshot exists for the gate/stage, Conformal abstention, SPRT `reject`/`continue`, or partial-only blind-vote evaluations block `passed` with `409 Conflict` (unless a human explicitly chooses `waived`). Pack-level required artifact lists remain Coordinator review steps.

When selecting the cloud pack from a task brief, an unambiguous AWS, Azure, GCP or Cloudflare match selects that vendor's architect. Generic and multi-cloud briefs, and direct pack lookups without a brief, use the general architect.

---

## 6. Mathematical Reliability & Autonomous Token Optimization

All statistical and optimization engines live in pure Rust inside `crates/t3-swarm-core` with zero heavy BLAS/ML dependencies (see [docs/spec/06-mathematical-reliability-engine.md](./spec/06-mathematical-reliability-engine.md) and [docs/spec/07-v2.1-autonomous-optimizer-and-universal-domains.md](./spec/07-v2.1-autonomous-optimizer-and-universal-domains.md)):

- **`reliability.rs` (Schema v3/v5: `agent_calibration`, `blind_votes`, `reliability_evals`, `agent_ratings`, `agent_score_events`):**
  - **Blind Commit-Reveal:** SHA-256 hash commitments prevent peer conformity shift before votes are revealed; duplicate commitment hashes within a swarm are rejected; incomplete rounds stay redacted in a single SQL snapshot query and `evaluate` rejects partial reveals unless `allow_partial: true`.
  - **Agent Scoring API & Anti-Gaming:** `GET /api/v1/scoring/leaderboard` ranks agents by conservative `mu - 2*sigma`, `GET /api/v1/swarms/{id}/reliability` exposes reliability evals & redacted blind votes, `/healthz` reports `human_passphrase_required`, and `PredictionOutcome` updates `mu` from `1 - Brier` vs the `0.75` coin-flip baseline (shrinking `sigma` strictly when `Brier < 0.25` so constant `0.5` coin-flipping cannot farm score).
  - **Beta-Binomial Dawid-Skene + MAP-EM:** learns each agent's sensitivity and specificity rather than trusting raw majority votes.
  - **Kish `n_eff` & Same-Family Discount (`1/sqrt(m)`):** corrects for correlated LLM judges from the same model family.
  - **Cost-Aware Wald-SPRT Governor:** stops debate/review as soon as discounted log-likelihood ratio crosses asymmetric false-positive/false-negative boundaries (`Accept` / `Reject` / `Continue`).
  - **Split-Conformal Abstention & Error Attribution:** guarantees finite-sample coverage, fails closed (`conformal_abstain = true`) when historical calibration scores are empty, and blocks Tier 2 `passed` transitions (`409 Conflict`) until resolved or explicitly `waived` by a human.
  - **Absorbing DTMC Solver `(I - Q)^(-1)`:** exact fundamental matrix calculation for retry-loop completion vs budget-exhaustion probability.
- **`optimizer.rs` (Token & Coordination Efficiency):**
  - **BwK Dual Shadow-Price Router (`lambda`) + Thompson Sampling + VoI Escalation:** dynamically balances quality minus `lambda * cost` as remaining budget tightens.
  - **Zero-LLM Submodular Lazy-Greedy Context Compactor (CELF):** selects the highest-relevance, lowest-redundancy memory/board subset under a strict token budget with `(1 - 1/e)` optimality.
  - **DAG Critical-Path Method (CPM) Scheduler:** identifies zero-slack bottleneck tasks (`slack == 0`) so strong models focus on the critical path.
  - **AgentPrune Sparse Filter & DyLAN Importance Pruning:** trims irrelevant cross-agent chatter and identifies low-contribution nodes.
- **`workflow_evolver.rs` (Self-Evolving Workflows):**
  - **AFlow-lite MCTS / UCB1 Archive & Pareto Frontier:** evolves workflow mutations while tracking pass rate, token cost, and latency.
  - **Proper Scoring Rules (Brier & Log Score) + Peer Prediction:** rewards calibrated probability forecasts and feeds soft conjugate updates back into `agent_calibration`.

---

## 7. Complete 37-Tool MCP Reference

| Category | Tools |
| --- | --- |
| **Lifecycle & Discovery (5)** | `swarm_init`, `swarm_list`, `swarm_get`, `swarm_status`, `swarm_update` |
| **Members & Recursive Spawn (3)** | `swarm_add_member`, `swarm_update_member`, `swarm_kill_member` |
| **Domain packs (1)** | `swarm_domain_pack` |
| **Delivery, Evaluation & Scoring (5)** | `swarm_delivery_route`, `swarm_skill_evaluate`, `swarm_score_record`, `swarm_blind_vote`, `swarm_leaderboard` |
| **Task DAG (6)** | `swarm_apply_plan`, `swarm_task_create`, `swarm_task_list`, `swarm_task_ready`, `swarm_task_update`, `swarm_task_dep` |
| **Board, Control & UI (4)** | `swarm_post`, `swarm_board_read`, `swarm_control`, `swarm_open_ui` |
| **Artifacts & Proof Reports (1)** | `swarm_artifact_add` |
| **Telemetry & Budget (2)** | `swarm_usage_report`, `swarm_telemetry` |
| **Host Resources (1)** | `swarm_resource_plan` |
| **Adversarial Critique (1)** | `swarm_critique` |
| **Compact Checkpoints (1)** | `swarm_checkpoint` |
| **Persistent FTS5 Memory (2)** | `swarm_memory_put`, `swarm_memory_search` |
| **Skills & Specialist Profiles (2)** | `swarm_skill_search`, `swarm_skill_upsert` |
| **Quota Failover (1)** | `swarm_quota_route` |
| **Factory Stage Gates (2)** | `swarm_factory_init`, `swarm_factory_gate` *(always passes `human_approved: false`)* |

Use `swarm_artifact_add` with optional Evidence Dossier fields (`slot`: `"before"` | `"after"`, `viewport`: `"desktop"` | `"mobile"` | `"tablet"` | `"cli"`, `comparison_group`, `how_to_test`, `scope_summary`, `implementation_notes`) to attach structured review evidence alongside `kind: "screenshot"` captures and final `kind: "pr"` dossiers. Review posts (`swarm_post(kind: "review")`) and final `profile-integrator` dossiers follow the 4-section template: `## Scope`, `## Implementation & Tradeoffs`, `## Evidence`, and `## How to Test`.

Use `swarm_apply_plan` with a `swarm_id` and a `plan` of tasks. Each task supplies a `key`, `title`, `description`, and `acceptance_criteria`. Optional `depends_on` entries reference keys in the same plan. The response includes the saved `tasks` and a `task_ids` map from plan keys to stored IDs. Reuse the same `client_request_id` when retrying the same submission to avoid duplicates. The daemon saves the plan in either mode, and execution begins when the Coordinator delegates work under the user's delivery request.

> For more on the core and Factory tools, see [docs/spec/02-mcp-tools-and-api.md](./spec/02-mcp-tools-and-api.md) and [docs/spec/05-v2-software-factory-and-pdd.md](./spec/05-v2-software-factory-and-pdd.md).

---

## 8. CLI Cheat Sheet, Environment Variables & Troubleshooting

### CLI Commands

| Command | Purpose |
| --- | --- |
| `t3-swarm mcp` | Thin `stdio` <-> Streamable HTTP proxy (auto-starts daemon; recovers on 401/404) |
| `t3-swarm serve [--daemon] [--port <n>] [--no-idle-exit]` | Run the loopback HTTP/WS/MCP daemon |
| `t3-swarm status` | Print daemon running status, PID, port, and data directory |
| `t3-swarm open [swarm_id] [--print-only]` | Ensure daemon is running and open or print dashboard URL |
| `t3-swarm stop` | Gracefully shut down the running daemon |
| `t3-swarm set-human-passphrase [--clear]` | Set or clear a salted iterated SHA-256 human gate approval passphrase (min 8 ASCII chars; restart daemon to apply) |
| `t3-swarm install-skill [--dir <path>] [--force]` | Install embedded `SKILL.md` to Claude, Codex, and Agents directories |
| `t3-swarm harvest-skills [path] [--dry-run]` | Index repo manifests, recent git-fix lessons, and local `SKILL.md` files |
| `t3-swarm sync-usage [--swarm <id>] [--member <name>] [--path <p>] [--dry-run]` | Import Claude/Codex/Antigravity JSONL transcript usage idempotently |
| `t3-swarm skill-import <path> [--domain <d>] [--tags <csv>]` | Import a single `SKILL.md` or directory of skills into `skills_catalog` |
| `t3-swarm doctor` | Emit structured JSON diagnostics (WAL mode, wake mode, proof backends, skills) |

### Environment Variables

| Variable | Default | Purpose |
| --- | --- | --- |
| `T3_SWARM_HOME` | Local data dir + `/t3-swarm` | Stores `swarm.db`, `daemon.json`, and `daemon.lock` |
| `T3_SWARM_PORT` | `4731` | Preferred loopback port (falls back to ephemeral port if busy) |
| `T3_SWARM_IDLE_TIMEOUT_SECS` | `1800` (`--daemon`) | Auto-exit idle timeout in seconds (`0` disables) |
| `T3_SWARM_WAKE_MODE` | `auto` | `auto` activates Mode B when RPC/ACP env vars exist; `coordinator` forces Mode A |
| `T3_SWARM_WAKE_RPC_URL` | *(unset)* | Optional loopback JSON-RPC wake endpoint (`127.0.0.1`, `localhost`, `::1` only) |
| `T3_SWARM_WAKE_RPC_TOKEN` | *(unset)* | Optional bearer token for `T3_SWARM_WAKE_RPC_URL` |
| `T3_SWARM_HUMAN_PASSPHRASE` | *(unset)* | Optional passphrase enabling passphrase mode for human gate approval (omits HTML meta token from `GET /`, rate-limits failures) |

### Troubleshooting

- **Browser shows stale UI after an upgrade:** Press **Ctrl+F5** (or hard-reload the Preview pane) to clear cached `/assets/index-*.js` bundles.
- **Old thread still reports HTTP 401 or stale tools:** Open a new thread so T3 Code spawns the upgraded `t3-swarm mcp` proxy with the 37-tool schema. With v2.1+, long-lived proxies also automatically re-initialize sessions on `401` and `404`.
- **Upgrading on Windows fails with "file in use":** Run `t3-swarm stop`, rename `t3-swarm.exe` to `t3-swarm.exe.old-<timestamp>`, copy the new binary, then run `t3-swarm doctor`. (`scripts/install.ps1` does this automatically.)
- **Screenshot artifact returns 403:** Only artifacts registered with `kind: "screenshot"` and extensions `.png`, `.jpg`, `.jpeg`, `.webp`, `.svg`, or `.gif` on local disk are served by `/api/v1/artifacts/{id}/file`.
- **Human approval button fails with 403:** Ensure the request originates from the exact daemon loopback origin (same scheme and port), sends `X-T3-Swarm-Human: 1`, and includes either `X-T3-Swarm-Human-Passphrase` (when configured via `T3_SWARM_HUMAN_PASSPHRASE` / `t3-swarm set-human-passphrase`) or the `X-T3-Swarm-Human-Token` from `GET /` in zero-config mode. Agents calling `swarm_factory_gate` can never approve human-only gates.
- **Missing proof backends (`pdd`, `verus`, `lean`, `tlc`, `ast-grep`):** These are optional external tools reported by `t3-swarm doctor`. Without them, `t3-swarm` continues to operate normally using unit/integration tests and the pure-Rust reliability engine.
