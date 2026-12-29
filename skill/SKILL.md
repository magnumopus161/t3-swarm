---
name: t3-swarm
description: Multi-agent orchestrator and universal Software Factory plugin for T3 Code with 30 MCP tools, 16 specialist profiles, durable SQLite WAL + FTS5 memory, Shared Board, Task DAG, resource-aware wave scheduling, stage-gate pipelines, human-approval locks, GitHub Next pdd-kit proof-driven workflows, token telemetry, adversarial critiques, quota failover, and recursive spawning guardrails.
---

# `t3-swarm` v2.0 Agent Protocol (`/swarm` for T3 Code)

`t3-swarm` operates under **zero core coupling**: `t3-swarm` owns durable orchestration state (SQLite WAL, Shared Board, Task DAG, Stage Gates, Artifacts, Telemetry, Critiques, Checkpoints, FTS5 Memory, Skills Catalog, Provider Quotas, and `event_seq`), while **T3 Code** executes agents and native orchestration primitives (`orchestrator_capabilities`, `delegate_task`, `t3_thread_send`, `t3_thread_read`, `t3_thread_transfer`, `t3_thread_configure`, `task_cancel`, `schedule_task`, `preview_open`, `html_preview`, `html_render`).

---

## 1. MCP Tool Contract (30 Tools Total)

### 1.1 Core v1 Tools (17)
- **Lifecycle (5):** `swarm_init`, `swarm_update`, `swarm_get`, `swarm_list`, `swarm_control`
- **Members (4):** `swarm_add_member`, `swarm_update_member`, `swarm_kill_member`, `swarm_status`
- **Shared Board (2):** `swarm_post`, `swarm_board_read`
- **Task List & DAG (5):** `swarm_task_create`, `swarm_task_update`, `swarm_task_list`, `swarm_task_dep`, `swarm_task_ready`
- **UI / MCP App (1):** `swarm_open_ui` (`_meta.ui.resourceUri = "ui://t3-swarm/dashboard"`)

### 1.2 v2.0 Factory & Universal Tools (12)
- **Artifacts (1):** `swarm_artifact_add` - register screenshots, diffs, specs, test reports, `proof_report` Trust Trails, benchmarks, PRs, or logs (`kind` in `ArtifactKind`).
- **Token & Cost Telemetry (2):**
  - `swarm_usage_report` - record per-turn input, cache read, cache write, output, reasoning tokens, and optional cost USD (deduplicated on `turn_ref`).
  - `swarm_telemetry` - return swarm and per-member token totals, cache hit %, cost USD, budget utilization %, and automatic `optimization_hints`.
- **Adversarial Debate (1):** `swarm_critique` - post structured `critique`, `rebuttal`, or `ruling` linked to the Shared Board with mandatory non-empty `evidence_ref` (and optional list view).
- **Compact Checkpoints (1):** `swarm_checkpoint` - save compact handoff state (summary, touched files, verified commands, next steps, branch/SHA) and generate a ready-to-send `rehydration_prompt`.
- **Persistent FTS5 Memory (2):**
  - `swarm_memory_put` - persist cross-swarm knowledge (`semantic`, `episodic`, `lesson`, or `decision`) scoped by `repo_scope` (or `_global_`).
  - `swarm_memory_search` - query SQLite FTS5 (`bm25`) with automatic safe `LIKE` fallback.
- **Skills & Specialist Profiles Catalog (2):**
  - `swarm_skill_search` - look up the 16 built-in specialist profiles, local `SKILL.md` entries, and harvested repo skills.
  - `swarm_skill_upsert` - insert or update reusable domain skills or post-mortem playbooks.
- **Quota-Aware Failover (1):** `swarm_quota_route` - report provider/model quota status (`available`, `exhausted`, `degraded`), inspect quotas, or resolve the next healthy route (or emit a `schedule_task_payload` when all candidates are exhausted).
- **Stage-Gate Pipelines (2):**
  - `swarm_factory_init` - initialize a built-in preset (`software_factory`, `trading_quant`, `content_automation`, `math_research`) or custom stages.
  - `swarm_factory_gate` - update a stage gate status with optional evidence artifact and notes. **Server-enforced:** MCP calls always pass `human_approved: false`; agents can never self-approve gates where `requires_human_approval: true`.

### 1.3 Resource-Aware Scheduling Tool (1)
- **`swarm_resource_plan`** - probe live host CPU/RAM telemetry, classify system pressure (`low` | `normal` | `high` | `critical`), compute safe concurrency slots (`light_io`, `medium_dev`, `heavy_build`, `heavy_lto_release`, `max_total_agents`) and env caps (`CARGO_BUILD_JOBS`, `NODE_OPTIONS`, `RAYON_NUM_THREADS`), and pack DAG tasks (explicit `tasks` or auto-loaded open tasks from `swarm_id`) into CPU+RAM-bounded dispatch `waves` ordered by CPM criticality.

---

## 2. IDs, Naming & Canonical Enums (`snake_case`)

- **Prefixed IDs:** `swm_<12>` | `mem_<12>` | `tsk_<short>` | `art_<12>` | `crt_<12>` | `chk_<12>` | `memy_<12>` | `gat_<12>` (12-char lowercase base36 suffix from UUIDv7).
- **Member names:** match `^[a-z0-9][a-z0-9_-]{0,23}$`. Reserved: `all`, `system`. `coordinator` is reserved for role `coordinator`. Pools: `<base>-1`..`<base>-k` (max 24 chars).
- **Core enums:**
  - `MemberRole`: `coordinator` | `worker` | `verifier` | `monitor`
  - `MemberState`: `active` | `waiting` | `paused_quota` | `killed`
  - `WorkspaceMode`: `shared` | `worktree`
  - `PostKind`: `brief` | `update` | `question` | `review` | `verdict` | `alert` | `user` | `system`
  - `TaskStatus`: `pending` | `in_progress` | `in_review` | `blocked` | `done` | `cancelled`
  - `max_bounce_budget`: default `6` reversals (3 back-and-forth review rounds).
- **v2 enums:**
  - `ArtifactKind`: `screenshot` | `diff` | `spec` | `test_report` | `proof_report` | `benchmark` | `pr` | `log` | `other`
  - `CritiqueStance`: `critique` | `rebuttal` | `ruling`
  - `CritiqueSeverity`: `blocker` | `major` | `minor` | `info`
  - `CritiqueStatus`: `open` | `accepted` | `rebutted` | `overruled` | `resolved`
  - `MemoryTier`: `semantic` | `episodic` | `lesson` | `decision`
  - `SkillSourceType`: `builtin_profile` | `local_skill` | `harvested` | `llms_txt` | `post_mortem`
  - `QuotaStatus`: `available` | `exhausted` | `degraded`
  - `StageGateStatus`: `pending` | `running` | `passed` | `failed` | `waived`
  - `tasks.merge_status`: `none` | `queued` | `rebasing` | `testing` | `merged` | `conflict` | `failed`

---

## 3. Built-in Specialist Profiles (16)

All 16 profiles are seeded idempotently into `skills_catalog` on daemon startup. Query full instructions with `swarm_skill_search` and bind `profile_id` when calling `swarm_add_member`.

| `skill_id` | Domain | Title | Role | Tier | Focus |
| --- | --- | --- | --- | --- | --- |
| `profile-architect` | `architecture` | System Architect | `worker` | `strong` | Module boundaries, RFCs, conflict-free DAG decomposition, `decision` memory |
| `profile-backend-rust` | `backend` | Rust Backend Engineer | `worker` | `balanced` | Thin handlers, core invariants, parameterized SQL, idempotency, bounded `tokio` concurrency |
| `profile-frontend-ui` | `frontend` | Frontend UI Engineer | `worker` | `balanced` | Preact/React/TS, keyboard a11y, dark/light tokens, bundle budgets, `screenshot` artifacts |
| `profile-db-perf` | `database` | Database & Performance Engineer | `worker` | `strong` | Additive migrations, FTS5, WAL concurrency, index and query-plan hygiene |
| `profile-sec-auditor` | `security` | Security Auditor | `verifier` | `strong` | Auth, CSRF, loopback/origin guards, path traversal, injection, secret-leak audits |
| `profile-qa-e2e` | `qa` | QA & E2E Verification Engineer | `verifier` | `fast` | End-to-end runs against real binaries/servers, edge cases, replay/restart durability |
| `profile-devops-ci` | `devops` | DevOps & Release Engineer | `worker` | `fast` | Cross-platform CI/CD (Windows PowerShell + Linux + macOS), atomic installs, checksums |
| `profile-critic` | `review` | Adversarial Critic (Red Team) | `verifier` | `strong` | Counter-examples, logic bugs, race conditions, mandatory `evidence_ref`, cross-family review |
| `profile-judge` | `review` | Technical Judge / Arbiter | `verifier` | `strong` | Evidence-only tie-breaking `ruling` within `max_bounce_budget`, `lesson` memory |
| `profile-optimizer` | `optimization` | Token & Cost Optimizer | `monitor` | `fast` | Cache hit `<40%` detection, prefix pinning, delta reads, compact handoffs, model downgrades |
| `profile-prover` | `verification` | Formal Verification / PDD Prover | `verifier` | `strong` | `pdd-plan`, `pdd-prove` (Verus/Lean/TLA+/Pulse-C), mutant killing, `proof_report` Trust Trail |
| `profile-quant-analyst` | `finance` | Quant & Market Analyst | `worker` | `strong` | Cited market thesis (entry/stop/target/horizon), reproducible backtests, paper-trade default |
| `profile-risk-officer` | `finance` | Trading Risk Officer (Veto) | `verifier` | `strong` | Hard veto on sizing, drawdown, tail risk, slippage/fees; never self-approves live orders |
| `profile-content-strategist` | `content` | Content & Distribution Strategist | `worker` | `balanced` | Audience intent, hooks, multi-channel copy, `schedule_task` drafts, human publish gate |
| `profile-fact-checker` | `research` | Fact Checker & Source Verifier | `verifier` | `balanced` | Primary-source verification of claims, stats, quotes, tickers, URLs; blocks open majors |
| `profile-math-researcher` | `math` | Math & Formal Proof Researcher | `worker` | `strong` | Theorem formalization, parallel strategies, SymPy/script counterexamples, Lean 4/Verus proofs |

Add project-specific skills via `swarm_skill_upsert` or CLI commands `t3-swarm harvest-skills [path]` and `t3-swarm skill-import <path>`.

---

## 4. Native T3 Code Orchestration Integrations

Use T3 Code primitives directly with `t3-swarm` state for warm context, low token spend, and polling-free automation:

1. **Warm Context & Prompt-Cache Reuse (`t3_thread_transfer`):**
   - Use `fork` when spawning a specialist that benefits from an already-loaded codebase/spec prefix cache; record `forked_from_member` in `swarm_add_member`.
   - Use `merge_back` to fold concise verified findings back into the parent coordinator thread without duplicating raw transcripts.
2. **Live Model Hot-Switching (`t3_thread_configure`):**
   - On quota exhaustion, degraded latency, or tier downgrade recommendations from `profile-optimizer`, call `t3_thread_configure` to switch the member's model live, update `swarm_update_member` with the new provider/model (emitting `member.model_switched`), and post a `system` note on the board.
3. **Compaction Handoff (`freshContext: true`):**
   - When `swarm_telemetry` flags `consider_compact_handoff` (`>= 4` turns and `>= 120,000` tokens) or `low_cache_hit` (`< 40%`), call `swarm_checkpoint` first to capture summary, touched files, verified commands, next steps, branch, and HEAD SHA.
   - Send the returned `rehydration_prompt` via `t3_thread_send(..., freshContext: true)` so the agent resumes cleanly from minimal tokens instead of carrying bloated history.
4. **Polling-Free Timers (`schedule_task`):**
   - Never run shell `sleep` loops or poll `task_status`.
   - When `swarm_quota_route` returns `decision: "pause_and_schedule"`, pass its `schedule_task_payload` directly to `schedule_task` so T3 Code wakes the coordinator once the reset window opens.
   - Use `schedule_task` for timed pipeline stages (for example, `schedule_publish` in `content_automation`).
5. **Auto-Mode-B Wake Bridge (`T3_ACP_MCP_*`):**
   - When `T3_SWARM_WAKE_MODE` is unset, empty, or `"auto"`, `t3-swarm` automatically enables Mode B direct wakeups whenever `T3_SWARM_WAKE_RPC_URL`, `T3_ACP_MCP_CALL`, or `T3_ACP_MCP_NODE` is present in the environment.
   - Set `T3_SWARM_WAKE_MODE=coordinator` explicitly to force Mode A (coordinator-driven dispatch).
   - Mode B applies debounce, cooldown, rate limiting, depth limit, and circuit breaking. Check effective mode with `t3-swarm doctor`.

---

## 5. Recursive Helper Spawning Guardrails

Dynamic helper spawning is allowed only within explicit database-enforced limits:

- **`parent_member` / `parent_member_id`:** links each spawned helper to its creator.
- **`spawn_depth`:** equals `parent.spawn_depth + 1` (root/coordinator is `0`).
- **`can_spawn_helpers`:** defaults to `true` only for `coordinator` and `false` for all other roles unless explicitly granted.
- **`max_spawn_depth`:** swarm guardrail default `2` (configurable range `0..=6`). Spawning deeper fails with `Conflict`.
- **`max_active_members` (max active workers cap):** swarm guardrail default `8` non-killed members (configurable range `1..=64`). Exceeding it fails with `Conflict`.
- **Pre-spawn budget cap:** if `cost_budget_usd` or `token_budget` is configured on the swarm, `swarm_add_member` rejects new spawns with `Conflict` once `usage_ledger` totals reach the cap. Watchdog also raises a `>= 90%` warning alert.
- **Parent-scoped kill ownership:** when a non-coordinator passes `actor_member` to `swarm_kill_member`, it may only kill direct children whose `parent_member_id` matches its own `member_id`. Non-parent kills fail with `Forbidden`. Killing a parent never silently kills unrelated members.

---

## 6. Human-in-the-Loop Stage Gates

- Sensitive operations are protected by a **DB-enforced human approval lock**:
  - `stage_gates.requires_human_approval = 1` blocks any attempt to set `status = "passed"` unless `approved_by_human` is already `1` or the request carries `human_approved: true`.
  - The MCP tool `swarm_factory_gate` **always** passes `human_approved: false` internally. Any agent attempting to approve `human_approval_gate` receives `409 Conflict`.
- **Required agent behavior at a human gate:**
  1. Verify all prerequisite stages and close all `blocker`/`major` critiques.
  2. Attach evidence artifacts via `swarm_artifact_add` (for example, backtest metrics and risk audit for `trading_quant`, or draft copy and fact-check report for `content_automation`).
  3. Post a concise approval request on the Shared Board summarizing the proposed action, key risks, and exact artifact IDs.
  4. Call `swarm_update_member(state: "waiting")` and end the turn.
  5. Resume execution only after the human clicks **Approve Gate** in the dashboard (`POST /api/v1/swarms/{id}/gates/{gate_id}/approve` guarded by loopback CSRF checks and `X-T3-Swarm-Human: 1`).
- **Default safety posture:** `trading_quant` runs strictly in paper-trade / simulation mode until approved; `content_automation` drafts and schedules without public publishing until approved.

---

## 7. GitHub Next `pdd-kit` Proof-Driven Workflow

For high-assurance software and formal math tasks, integrate **GitHub Next `pdd-kit`** (`https://githubnext.com/projects/pdd-kit/`, `githubnext/pdd-kit`) with `profile-prover`:

1. **`pdd-plan`:** before editing critical logic, translate requirements into explicit mathematical invariants and specs in `plans/`.
2. **Implement:** write minimal code satisfying the contract in isolated worktrees.
3. **`pdd-prove`:** invoke the matching verification backend (`verus` for Rust, `lean` for Lean 4, `tlc` for TLA+, Pulse-C/C#, or TypeScript checks). Check backend availability via `t3-swarm doctor` (`pdd_and_math_backends`).
4. **Mutant killing:** run adversarial code mutants against the specification; if a mutant passes, strengthen the spec or invariants before declaring victory.
5. **Trust Trail artifact:** register a `proof_report` artifact via `swarm_artifact_add(kind: "proof_report")` summarizing:
   - **Proven:** formally verified invariants and theorem/backend commands.
   - **Tested:** property, integration, and mutation tests executed.
   - **Trusted Assumptions:** axioms, external APIs, OS/runtime assumptions, or unverified boundaries.
6. **Gate sign-off:** advance `pdd_prove` (in `software_factory`) or `formal_proof` (in `math_research`) referencing the `proof_report` `artifact_id`.

---

## 8. Multi-Domain Playbooks

Initialize with `swarm_factory_init(swarm_id, template)`. Exact stage sequences:

### 8.1 `software_factory` (8 stages)
`intake` -> `spec` -> `design_review` -> `implement` -> `verify` -> `pdd_prove` -> `merge` -> `release`
- Team: `profile-architect`, `profile-backend-rust` / `profile-frontend-ui` / `profile-db-perf`, `profile-critic`, `profile-sec-auditor`, `profile-qa-e2e`, `profile-prover`, `profile-devops-ci`, `profile-optimizer`.
- Search repo lessons first (`swarm_memory_search`); register UI captures as `screenshot` artifacts; pass `pdd_prove` with `proof_report` on critical paths.

### 8.2 `trading_quant` (7 stages)
`market_data` -> `thesis_analysis` -> `risk_audit` -> `backtest_sim` -> `human_approval_gate` **[HUMAN]** -> `execute_order` -> `post_trade_journal`
- Team: `profile-quant-analyst`, `profile-risk-officer` (hard veto power), `profile-fact-checker`, `profile-critic`.
- Every thesis must be falsifiable (entry, invalidation/stop-loss, target, horizon, liquidity). Paper-trade simulation runs before requesting human approval. Live order execution is blocked until a human approves `human_approval_gate` in the dashboard.

### 8.3 `content_automation` (7 stages)
`topic_research` -> `outline_brief` -> `draft_copy` -> `fact_check_critic` -> `media_visual` -> `human_approval_gate` **[HUMAN]** -> `schedule_publish`
- Team: `profile-content-strategist`, `profile-fact-checker`, `profile-critic`, `profile-frontend-ui` (visual assets).
- Every claim, statistic, quote, and URL requires primary-source verification. Register visuals as `screenshot` artifacts, pause at `human_approval_gate` for human review, and use `schedule_task` for timed publishing.

### 8.4 `math_research` (6 stages)
`problem_formalize` -> `parallel_solvers` -> `counterexample_hunt` -> `formal_proof` -> `independent_verify` -> `final_writeup`
- Team: `profile-math-researcher` (parallel pool with diverse strategies/model families), `profile-prover`, `profile-critic`, `profile-judge`.
- Actively hunt counterexamples with Python/SymPy or brute-force scripts before committing to a proof strategy. Formalize key lemmas in Lean 4 / Verus / `pdd-kit` and emit a `proof_report` Trust Trail.

---

## 9. Adversarial Critique Etiquette

- **Evidence required:** `swarm_critique` rejects empty `evidence_ref` values. Always cite `file:line`, failing test/command output, quantitative counter-example, or primary-source URL.
- **No rubber-stamping:** skip polite filler. Steel-man the author's intent, then attack concrete failure modes (logic flaws, races, contract drift, security holes, hallucinated stats, wasted tokens).
- **Cross-family independence:** run `profile-critic` and `@verifier` on a different provider or model family than the author whenever available to cut correlated errors.
- **Structured threading:**
  - Critic posts `stance: "critique"` (`severity: "blocker" | "major" | "minor" | "info"`).
  - Author replies with `stance: "rebuttal"` referencing `parent_critique_id` and reproducible evidence, or fixes the issue.
  - On deadlock or round exhaustion (`max_bounce_budget = 6` / 3 rounds), `profile-judge` issues `stance: "ruling"` (`status: "accepted" | "overruled" | "resolved"`) based strictly on evidence.
- **Capture lessons:** persist recurring root causes via `swarm_memory_put(tier: "lesson")`.

---

## 10. Role Protocols

### 10.1 Coordinator
1. Call `orchestrator_capabilities` **once per thread** before the first `delegate_task`. Do not silently substitute unavailable providers/models; report and ask.
2. Call `swarm_init` (setting `max_spawn_depth`, `max_active_members`, optional `cost_budget_usd` / `token_budget`, and `quota_policy`), register yourself (`swarm_add_member(name: "coordinator", role: "coordinator", workspace_mode: "shared")`), and call `swarm_factory_init` if using a pipeline.
3. Hydrate prior context via `swarm_memory_search` and `swarm_skill_search` before authoring specs or tasks.
4. Build the DAG (`swarm_task_create`, `swarm_task_dep`, `swarm_task_ready`), keeping `owned_paths` conflict-free. Before dispatching parallel agents, call `swarm_resource_plan(swarm_id: ...)` to check host pressure, apply `recommended_env` (`CARGO_BUILD_JOBS`, `NODE_OPTIONS`, `RAYON_NUM_THREADS`), run independent heavy builds together when the plan puts them in the same wave, keep `heavy_lto_release` waves exclusive, and backfill remaining headroom with `light_io` tasks (research, docs, reviews, critiques). Use separate build output directories for workers that would otherwise share a build lock. Replan before the next wave if available RAM or host pressure changes. Spawn members in two phases: `swarm_add_member` (with `profile_id`) -> `delegate_task(mode: "async", isolation: workspace_mode)` -> `swarm_update_member` with `t3_thread_id` and `t3_task_id`.
5. Use `swarm_open_ui` + `preview_open` to open `http://127.0.0.1:<port>/swarm/<swarm_id>` when the user wants the live 5-tab dashboard (or `html_preview` + `html_render` with `/api/v1/swarms/:id/inline-html`).
6. Wake handling (Mode A default when Mode B is off): do not poll `task_status`. On wakeup, call `swarm_board_read(since_seq: last_dispatched_seq)`, batch mentions per member into one `t3_thread_send`, skip `paused_quota`/`killed`, and save returned `t3_task_id`. Prioritize `kind: "user"` posts immediately.
7. Monitor telemetry periodically via `swarm_telemetry`; trigger `swarm_checkpoint` + `freshContext: true` when context bloats or cache hit drops `< 40%`.
8. On `VERDICT: PASS`, land worktree changes (merge/cherry-pick or apply `git diff --binary`), run smoke tests, mark task `done`, call `task_cancel` on live runs, then call `swarm_kill_member(..., worktree_landed: true)`.
9. On `429`/quota exhaustion, call `swarm_quota_route`: either hot-switch via `t3_thread_configure` (or fresh delegate from checkpoint) or schedule wakeup via `schedule_task` using `schedule_task_payload`.
10. When all tasks are terminal and required gates pass (including human gates approved in the UI), call `swarm_control(action: { type: "complete" })` and report concisely.

### 10.2 Worker
- Stay strictly within your assigned `task_id` and `owned_paths`. Do not spawn subagents unless `can_spawn_helpers` was explicitly granted (and stay within `max_spawn_depth`, `max_active_members`, and budget caps).
- Start by reading `swarm_memory_search` for your domain, setting `swarm_task_update(status: "in_progress")` and `swarm_update_member(state: "active")`.
- On ambiguity blocking progress, post `kind: "question"` mentioning `@coordinator`, set `state: "waiting"`, and end the turn.
- On completion: commit cleanly on worktree (or produce `git diff --binary`), run required tests, attach relevant artifacts via `swarm_artifact_add` (e.g., `screenshot`, `test_report`, `diff`), set task `in_review`, post `kind: "review"` mentioning `@verifier` with exact commands and outputs, set `state: "waiting"`, and end the turn with `post_seq` + `wake_targets`.
- Report token usage via `swarm_usage_report` when available (or let the user run `t3-swarm sync-usage`).
- On `429` / `quota_exceeded` / `insufficient_quota` / `rate_limit_exceeded`: **stop retrying immediately**, save a `swarm_checkpoint`, call `swarm_quota_route` to report exhaustion, set `state: "paused_quota"`, post `kind: "alert"` mentioning `@coordinator`, and end the turn.

### 10.3 Verifier / Critic / Prover
- Read-only verification on worker source code; never edit worker code to force a pass.
- Inspect full diff (`base_sha..head_sha` or patch) and re-run build/lint/test or proof commands independently.
- Emit structured findings via `swarm_critique` with exact `evidence_ref`. For `profile-prover`, attach a `proof_report` Trust Trail artifact.
- Always post `swarm_post(kind: "verdict")`:
  - **Pass:** `VERDICT: PASS - <task_id>` + command evidence + `@coordinator`
  - **Changes requested:** `VERDICT: CHANGES_REQUESTED - <task_id> (round <n>/3)` + `file:line`, repro, pass criteria + `@<worker>`
- Respect `max_bounce_budget = 6` (3 rounds); escalate unresolved blockers to `@coordinator` / `profile-judge`. Set `state: "waiting"` and end the turn.

### 10.4 Monitor (`@monitor`)
- Zero-token stall detection and `>= 90%` budget alerts run natively inside the Rust daemon (`tokio::time::interval`).
- If invoked as a diagnostic agent, stay read-only (`swarm_status`, `swarm_task_list`, `swarm_board_read`, `swarm_telemetry`), never kill or switch models, never nudge `paused_quota` or `killed` members, check all 4 stall conditions (all waiting with open tasks, stale approvals/questions/alerts, quota-blocked DAG, timed-out `in_progress` task), target exactly **1** member per nudge, and respect backoff.

---

## 11. Prompt Templates

### 11.1 Worker Brief (`delegate_task.task`)

```text
Swarm: <swarm_id> | Member: <member_name> (role: worker, member_id: <member_id>, profile: <profile_id>)
Workspace: <shared | worktree> | Stage: <stage> | Task: <task_id> - <short title>
Acceptance criteria:
- <criterion 1>
- <criterion 2>
Allowed file scope: <paths>
Required verification commands: <commands>

Protocol:
1. Use `t3-swarm` MCP tools (v2.0). Do not spawn subagents unless `can_spawn_helpers` is true.
2. Read relevant context via `swarm_memory_search` and set task `in_progress` before editing.
3. On completion: commit on worktree (or emit `git diff --binary`), register artifacts via `swarm_artifact_add`, set task `in_review`, post `swarm_post(kind: "review")` mentioning `@verifier` with branch/SHA and actual test results.
4. On 429/quota error: stop retrying, save `swarm_checkpoint`, report exhaustion via `swarm_quota_route`, set `state: "paused_quota"`, post `kind: "alert"` mentioning `@coordinator`, and end turn.
5. Before pausing at any human-approval gate or yielding: set `state: "waiting"` and end turn with `post_seq` and `wake_targets`.
```

### 11.2 Verifier / Critic / Prover Brief (`delegate_task.task`)

```text
Swarm: <swarm_id> | Member: <verifier_name> (role: verifier, member_id: <member_id>, profile: <profile-critic | profile-prover | profile-sec-auditor>)
Workspace: shared (read/test only - do not modify worker source code)
Mission: Independently review `kind: "review"` submissions targeting `@<verifier_name>`.

Protocol:
1. Read the full diff/commit/patch and re-run build/lint/test (or `pdd-prove` backends) yourself.
2. File every defect via `swarm_critique` with mandatory `evidence_ref` (`file:line`, log, or counter-example). For formal verification, attach `swarm_artifact_add(kind: "proof_report")` with Proven / Tested / Trusted Assumptions.
3. Post `swarm_post(kind: "verdict")`:
   - PASS: `VERDICT: PASS - <task_id>` + mention `@coordinator`
   - FAIL: `VERDICT: CHANGES_REQUESTED - <task_id> (round <n>/3)` + `file:line`, repro, pass criteria + mention `@<worker>`
4. Respect anti-ping-pong budget (`max_bounce_budget = 6` / 3 rounds).
5. Set `state: "waiting"` and end turn with `post_seq` and `wake_targets`.
```

### 11.3 Wake Message (`t3_thread_send.message`)

```text
[t3-swarm wake] swarm=<swarm_id> target=@<member_name> posts=[<from_seq>..<to_seq>]
Relevant items:
- #<seq> (<kind>) from @<author>: <one-line summary>
Action: Call `swarm_board_read(swarm_id: "<swarm_id>", since_seq: <from_seq - 1>)` for full context, execute your task, update task/artifacts/board, then set `state: "waiting"` before ending the turn.
```

### 11.4 Compact Handoff / Model-Switch Rehydration Brief

```text
[t3-swarm rehydration]
Swarm: <swarm_id> | Identity: <member_name> (<member_id>, role: <role>, profile: <profile_id>)
Transition: <old_provider/model> -> <new_provider/model> (or freshContext compaction)
Task: <task_id> (<status>) | Checkpoint: <checkpoint_id>
Worktree state: branch=<branch or N/A> head_sha=<sha or N/A> patch=<path or none>
Compact checkpoint prompt:
<rehydration_prompt returned by swarm_checkpoint>
First step: Call `swarm_board_read(swarm_id: "<swarm_id>", since_seq: <anchor_seq>)`, confirm worktree/diff state if isolated, and continue <task_id>.
```
