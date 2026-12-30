---
name: t3-swarm
description: Multi-agent orchestrator and universal Software Factory plugin for T3 Code with 37 MCP tools, 80 specialist profiles, anti-gaming agent scoring (TrueSkill mu/sigma, Brier/Log proper scores, Dawid-Skene blind voting), evidence-backed planning and automatic dispatch, durable SQLite WAL + FTS5 memory, Shared Board, Task DAG, resource-aware wave scheduling, stage-gate pipelines, human-approval locks, GitHub Next pdd-kit proof-driven workflows, token telemetry, adversarial critiques, quota failover, and recursive spawning guardrails.
---

# `t3-swarm` v2.0 Agent Protocol (`/swarm` for T3 Code)

`t3-swarm` operates under **zero core coupling**: `t3-swarm` owns durable orchestration state (SQLite WAL, Shared Board, Task DAG, Stage Gates, Artifacts, Telemetry, Critiques, Checkpoints, FTS5 Memory, Skills Catalog, Provider Quotas, and `event_seq`), while **T3 Code** executes agents and native orchestration primitives (`orchestrator_capabilities`, `delegate_task`, `t3_thread_send`, `t3_thread_read`, `t3_thread_transfer`, `t3_thread_configure`, `task_cancel`, `schedule_task`, `preview_open`, `html_preview`, `html_render`).

---

## 1. MCP Tool Contract (37 Tools Total)

### 1.1 Core v1 Tools (17)
- **Lifecycle (5):** `swarm_init`, `swarm_update`, `swarm_get`, `swarm_list`, `swarm_control`
- **Members (4):** `swarm_add_member`, `swarm_update_member`, `swarm_kill_member`, `swarm_status`
- **Shared Board (2):** `swarm_post`, `swarm_board_read`
- **Task List & DAG (5):** `swarm_task_create`, `swarm_task_update`, `swarm_task_list`, `swarm_task_dep`, `swarm_task_ready`
- **UI / MCP App (1):** `swarm_open_ui` (`_meta.ui.resourceUri = "ui://t3-swarm/dashboard"`)

### 1.2 Factory & Universal Tools (13)
- **Artifacts (1):** `swarm_artifact_add` - register screenshots, diffs, specs, test reports, `proof_report` Trust Trails, benchmarks, PRs, or logs (`kind` in `ArtifactKind`). Supports optional Evidence Dossier fields persisted into `metadata`: `slot` (`"before"` | `"after"`), `viewport` (`"desktop"` | `"mobile"` | `"tablet"` | `"cli"`), `comparison_group`, `how_to_test`, `scope_summary`, and `implementation_notes`.
- **Token & Cost Telemetry (2):**
  - `swarm_usage_report` - record per-turn input, cache read, cache write, output, reasoning tokens, and optional cost USD (deduplicated on `turn_ref`).
  - `swarm_telemetry` - return swarm and per-member token totals, cache hit %, cost USD, budget utilization %, and automatic `optimization_hints`.
- **Adversarial Debate (1):** `swarm_critique` - post structured `critique`, `rebuttal`, or `ruling` linked to the Shared Board with mandatory non-empty `evidence_ref` (and optional list view).
- **Compact Checkpoints (1):** `swarm_checkpoint` - save compact handoff state (summary, touched files, verified commands, next steps, branch/SHA) and generate a ready-to-send `rehydration_prompt`.
- **Persistent FTS5 Memory (2):**
  - `swarm_memory_put` - persist cross-swarm knowledge (`semantic`, `episodic`, `lesson`, or `decision`) scoped by `repo_scope` (or `_global_`).
  - `swarm_memory_search` - query SQLite FTS5 (`bm25`) with automatic safe `LIKE` fallback.
- **Skills & Specialist Profiles Catalog (2):**
  - `swarm_skill_search` - browse up to 100 catalog summaries by default (optional `limit`, up to 1000). Pass `next_offset` as `offset` for another page. Search by exact `skill_id` to load that entry's full instructions.
  - `swarm_skill_upsert` - insert or update reusable domain skills or post-mortem playbooks.
- **Quota-Aware Failover (1):** `swarm_quota_route` - report provider/model quota status (`available`, `exhausted`, `degraded`), inspect quotas, or resolve the next healthy route (or emit a `schedule_task_payload` when all candidates are exhausted).
- **Domain Packs (1):** `swarm_domain_pack` - list built-in packs, fetch one by `pack_id`, or select the best pack for a `task` (synthesizing one for unseen domains), with roles, stages, risk tier and verification rubric.
- **Stage-Gate Pipelines (2):**
  - `swarm_factory_init` - initialize a built-in preset (`software_factory`, `trading_quant`, `content_automation`, `math_research`), a built-in domain `pack_id`, or custom stages (use the `custom_stages` returned for a synthesized pack).
  - `swarm_factory_gate` - update a stage gate status with optional evidence artifact and notes. **Server-enforced:** MCP calls always pass `human_approved: false`; agents can never self-approve or waive gates where `requires_human_approval: true`.
  - Pack lookup/selection and Factory initialization return `gate_enforcement` (`statistical_checks: "daemon_enforced_when_eval_present"`). Treat pack artifact requirements as Coordinator review steps before requesting human approval. When a `reliability_evals` snapshot exists for a Tier 2 gate (e.g., from `swarm_blind_vote` `action="evaluate"`), the daemon blocks `passed` with `409 Conflict` on Conformal abstention, SPRT `reject`/`continue`, or partial-only evaluations; Split-Conformal fails closed when domain calibration scores are empty. Humans may explicitly waive after reviewing. `swarm_blind_vote` blocks partial evaluations unless `allow_partial: true`, and `PredictionOutcome` scores `1 - Brier` against the `0.75` coin-flip baseline (shrinking `sigma` only when `Brier < 0.25`).

### 1.3 Resource-Aware Scheduling Tool (1)
- **`swarm_resource_plan`** - probe live host CPU/RAM telemetry, classify system pressure (`low` | `normal` | `high` | `critical`), compute safe concurrency slots (`light_io`, `medium_dev`, `heavy_build`, `heavy_lto_release`, `max_total_agents`) and env caps (`CARGO_BUILD_JOBS`, `NODE_OPTIONS`, `RAYON_NUM_THREADS`), and pack DAG tasks (explicit `tasks` or auto-loaded open tasks from `swarm_id`) into CPU+RAM-bounded dispatch `waves` ordered by CPM criticality.

### 1.4 Plan Application Tool (1)

`swarm_apply_plan` atomically persists a validated plan as tasks and dependencies. `depends_on` refers to other keys in the same plan. The response contains `tasks`, `task_ids` (a map from plan key to persisted task ID), and `idempotent_replay`. The coordinator uses the IDs for dispatch.

```ts
declare function swarm_apply_plan(input: {
  swarm_id: string
  client_request_id?: string
  plan: Array<{
    key: string
    title: string
    description: string
    acceptance_criteria: string[]
    depends_on?: string[]
    owned_paths?: string[]
    profile_id?: string
    workload_tier?: "light_io" | "medium_dev" | "heavy_build" | "heavy_lto_release"
    est_duration_secs?: number
    verification_cmd?: string
  }>
}): { tasks: Task[], task_ids: Record<string, string>, idempotent_replay: boolean }
```

---

### Delivery routing, evaluation, and scoring (5)

- `swarm_delivery_route` selects Quick Flow or Full Factory from scope and risk flags.
- `swarm_skill_evaluate` scores observed baseline and candidate cases and returns a verdict.
- `swarm_score_record` records an evidence-backed, idempotent (`event_ref`), non-self-scored evaluation updating TrueSkill/Elo `(mu, sigma)`, `Brier`/`Log` proper scores, and `agent_calibration`.
- `swarm_blind_vote` manages SHA-256 `commit` / `reveal` / `evaluate` (family-discounted Dawid-Skene `1/sqrt(m)` + SPRT + leave-one-out peer prediction) / `list` in `blind_votes` and `reliability_evals`.
- `swarm_leaderboard` returns the anti-gaming agent leaderboard ranked by conservative score `mu - 2 * sigma`.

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

## 3. Built-in Specialist Profiles (80)

All 80 profiles are seeded idempotently into `skills_catalog` on daemon startup. Query full instructions with `swarm_skill_search` and bind `profile_id` when calling `swarm_add_member`.

| `skill_id` | Domain | Title | Role | Tier | Focus |
| --- | --- | --- | --- | --- | --- |
| `profile-architect` | `architecture` | System Architect | `worker` | `strong` | Module boundaries, RFCs, conflict-free DAG decomposition, `decision` memory |
| `profile-backend-general` | `backend` | Backend Engineer (General) | `worker` | `balanced` | Services, APIs, contracts, reliability (C#/.NET, Go, Python, Node, Java, polyglot backends) |
| `profile-backend-rust` | `backend` | Rust Backend Engineer | `worker` | `balanced` | Rust workspaces: thin handlers, core invariants, parameterized SQL, idempotency, bounded `tokio` concurrency |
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
| `profile-product-owner` | `planning` | Product Owner | `worker` | `balanced` | Read-only planning for user outcomes, scope, priorities, and measurable success criteria |
| `profile-business-analyst` | `planning` | Business Analyst | `worker` | `balanced` | Read-only requirements analysis, current behavior, constraints, and edge cases |
| `profile-brainstormer` | `planning` | Brainstormer | `worker` | `strong` | Read-only comparison of options, evidence-backed recommendation, and draft DAG |
| `profile-skill-architect` | Skills | Skill Architect | `worker` | `balanced` | Author and package a focused skill draft |
| `profile-skill-evaluator` | Skills | Skill Evaluator | `verifier` | `balanced` | Independent fixture evaluation and publication verdict |
| `profile-test-architect` | QA | Test Architect | `verifier` | `balanced` | Risk-based coverage and verification briefs |

The table lists 23 commonly used core profiles. Use `profile-backend-general` for polyglot backends, `profile-dotnet-csharp` for C#/.NET, and `profile-backend-rust` specifically for Rust workspaces. The other 57 profiles cover:
- **Cloud, IaC, Platform & Observability (8):** `profile-cloud-aws`, `profile-cloud-azure`, `profile-cloud-gcp`, `profile-edge-cloudflare`, `profile-iac-terraform`, `profile-k8s-platform`, `profile-observability-grafana`, `profile-network-finops`
- **Security & Web3 (3):** `profile-cloud-sec-iam`, `profile-dfir-secops`, `profile-smart-contract-auditor`
- **Technical SEO, Growth & i18n (3):** `profile-technical-seo`, `profile-product-analytics-cro`, `profile-i18n-localization`
- **Specialized Engineering (8):** `profile-llm-ai-engineer`, `profile-mobile-engineer`, `profile-desktop-app-engineer`, `profile-perf-load-engineer`, `profile-dotnet-csharp`, `profile-embedded-iot`, `profile-game-media-engineer`, `profile-payments-commerce`
- **Enterprise, Business & Non-IT Industries (12):** `profile-erp-crm-architect`, `profile-accounting-tax`, `profile-hr-talent`, `profile-project-delivery-pm`, `profile-customer-success-cx`, `profile-sales-revops`, `profile-supply-chain-logistics`, `profile-healthcare-clinical`, `profile-industrial-cad-bim`, `profile-education-instructional`, `profile-paid-media-sem`, `profile-pr-brand-comms`
- **Core Science, Data, Legal & Ops (23):** engineering, data, science, economics, finance, law, operations, and `profile-skill-scout`.

Query any profile via `swarm_skill_search`; `swarm_domain_pack` selects from 20 built-in domain packs (or synthesizes one for unseen domains).

Add project-specific or audited multi-profession GitHub skills via `swarm_skill_upsert`, `python scripts/import_external_skills.py`, `t3-swarm harvest-skills [path]`, or `t3-swarm skill-import <path>`.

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
- **`max_active_members` (max active workers cap):** swarm guardrail default `16` non-killed members (configurable range `1..=64`). Exceeding it fails with `Conflict`. `light_io` LLM workers (research, review, docs) scale with usable RAM up to `(logical_cpus * 2).clamp(2, 32)` rather than `physical_cpus`, while `medium_dev` and `heavy_build` stay CPU+RAM bounded.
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
  5. Resume execution only after the human clicks **Approve Gate** in the dashboard (`POST /api/v1/swarms/{id}/gates/{gate_id}/approve` guarded by exact-origin CSRF checks, `X-T3-Swarm-Human: 1`, and either `X-T3-Swarm-Human-Passphrase` when configured or the per-daemon `X-T3-Swarm-Human-Token` meta token in zero-config mode). If a `reliability_evals` snapshot exists for that Tier 2 gate with `conformal_abstain = true`, `sprt_decision = "reject"`/`"continue"`, or partial-only blind-vote evaluation, `passed` is blocked with `409 Conflict` until resolved or explicitly `waived` by a human.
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
- Team: `profile-architect`, `profile-backend-general` (or `profile-backend-rust` for Rust workspaces) / `profile-frontend-ui` / `profile-db-perf`, `profile-critic`, `profile-sec-auditor`, `profile-qa-e2e`, `profile-prover`, `profile-integrator`, `profile-devops-ci`, `profile-optimizer`.
- Search repo lessons first (`swarm_memory_search`); register UI captures as `screenshot` artifacts tagged with `slot`, `viewport`, `comparison_group`, and `how_to_test`; pass `pdd_prove` with `proof_report` on critical paths; synthesize a final Evidence Dossier (`kind: "pr"`) before `merge`/`release`.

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
1. Select the execution route in §12.3 for each agent and use the registered profile instructions in its brief.
2. Resume the existing swarm for this delivery when available. For a new delivery, call `swarm_init` (setting `max_spawn_depth`, `max_active_members`, optional `cost_budget_usd` / `token_budget`, and `quota_policy`), register yourself (`swarm_add_member(name: "coordinator", role: "coordinator", workspace_mode: "shared")`), and call `swarm_factory_init` if using a pipeline.
3. Hydrate prior context via `swarm_memory_search` and `swarm_skill_search` before authoring specs or tasks.
4. For an explicitly activated delivery, use the planning, application, and dispatch workflow in §12. Use `swarm_task_create` and `swarm_task_dep` for explicitly requested individual task edits. Use the same readiness, scheduling, and claim checks whenever dispatching tasks.
5. Use `swarm_open_ui` + `preview_open` to open `http://127.0.0.1:<port>/swarm/<swarm_id>` when the user wants the live 5-tab dashboard (or `html_preview` + `html_render` with `/api/v1/swarms/:id/inline-html`).
6. Wake handling (Mode A default when Mode B is off): do not poll `task_status`. On wakeup, call `swarm_board_read(since_seq: last_dispatched_seq)`, batch mentions per member into one `t3_thread_send`, skip `paused_quota`/`killed`, and save returned `t3_task_id`. Prioritize `kind: "user"` posts immediately.
7. Monitor telemetry periodically via `swarm_telemetry`; trigger `swarm_checkpoint` + `freshContext: true` when context bloats or cache hit drops `< 40%`.
8. On `VERDICT: PASS`, land worktree changes (merge/cherry-pick or apply `git diff --binary`), run smoke tests, mark task `done`, call `task_cancel` on live runs, then call `swarm_kill_member(..., worktree_landed: true)`.
9. On `429` or quota exhaustion, follow §12.5 and reconcile the existing claim before resuming or changing the execution route.
10. When all tasks are terminal and required gates pass (including human gates approved in the UI), call `swarm_control(action: { type: "complete" })` and report concisely.

### 10.2 Worker
- Stay strictly within your assigned `task_id` and `owned_paths`. Do not spawn subagents unless `can_spawn_helpers` was explicitly granted (and stay within `max_spawn_depth`, `max_active_members`, and budget caps).
- Start by reading `swarm_memory_search` for your domain, setting `swarm_task_update(status: "in_progress")` and `swarm_update_member(state: "active")`.
- On ambiguity blocking progress, post `kind: "question"` mentioning `@coordinator`, set `state: "waiting"`, and end the turn.
- On completion: commit cleanly on worktree (or produce `git diff --binary`), run required tests, attach relevant artifacts via `swarm_artifact_add` (tagging UI screenshots with `slot: "before" | "after"`, `viewport: "desktop" | "mobile"`, `comparison_group`, and `how_to_test`; `profile-integrator` emits a final `kind: "pr"` dossier with `scope_summary`, `implementation_notes`, and `how_to_test`), set task `in_review`, post `kind: "review"` mentioning `@verifier` using the 4-section Evidence Dossier format (`## Scope`, `## Implementation & Tradeoffs` with `With @<worker>` & `file:line` hotspots, `## Evidence` with `Before | After × Desktop | Mobile` matrix or `Red -> Green` logs, and `## How to Test` with exact command/steps & observed output), set `state: "waiting"`, and end the turn with `post_seq` + `wake_targets`.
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

### 11.1 Worker Brief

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
2. Read relevant context via `swarm_memory_search` and verify the coordinator's `in_progress` claim before editing.
3. On completion: commit on worktree (or emit `git diff --binary`), register artifacts via `swarm_artifact_add` (for UI screenshots, set `slot`, `viewport`, `comparison_group`, and `how_to_test`; for final `profile-integrator` `kind: "pr"` dossiers, set `scope_summary`, `implementation_notes`, and `how_to_test`), set task `in_review`, and post `swarm_post(kind: "review")` mentioning `@verifier` with branch/SHA and these 4 sections:
   - `## Scope`
   - `## Implementation & Tradeoffs` (note `With @<worker>` and `file:line` hotspots)
   - `## Evidence` (`Before | After × Desktop | Mobile` matrix or `Red -> Green` logs)
   - `## How to Test` (exact command/steps & observed output)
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

---

## 12. Plan and Deliver

### 12.1 Activation

- **Delivery** begins when the user explicitly activates `t3-swarm` and gives an objective to deliver. For example, “Use the `t3-swarm` skill to add CSV export to the reports screen and verify it.” Route through §13 before starting planning or dispatch. Apply the validated plan and dispatch ready work within the authorized scope. Applying a plan grants no additional permissions and leaves human gates subject to §6.
- **Plan-only** requests such as “Use the `t3-swarm` skill to propose a plan for CSV export. Planning only.” or a host-enforced plan mode end with the proposed plan, its evidence, and open decisions. Use planning agents only if permitted by that mode. If the user explicitly requests saving the plan and the host permits writes, call `swarm_apply_plan` to save it without any implementation claims. A later delivery request may execute the saved task IDs.
- A request for ordinary help or a mention of the skill leaves automatic planning and dispatch inactive. A restart or wake continues a recorded delivery within its current authorization. Activate this skill by its `t3-swarm` name in T3 Code.

### 12.2 Full Factory planning and validation

1. Record the objective, user constraints, and success measures. Read the relevant repository or source material, prior swarm state, and lessons. Look up the three registered planning profiles with `swarm_skill_search` and bind each `profile_id` to a distinct member with `swarm_add_member` when a matching member is unavailable. Use the catalog role and tier, subject to the host's routing rules.
2. Give the **Product Owner** (`profile-product-owner`) and **Business Analyst** (`profile-business-analyst`) the same objective, material, and constraints. Run them independently in parallel when the host, quotas, and permissions allow. Check live agent capacity with `swarm_resource_plan()` for this planning step and run them in sequence when only one slot is available.
   - The Product Owner returns the target user outcome, priorities, scope boundaries, and measurable success criteria.
   - The Business Analyst returns current behavior, requirement-to-evidence references, constraints, edge cases, and unresolved dependencies.
3. Give both compact briefs to the **Brainstormer** (`profile-brainstormer`) as inputs. Ask for viable approaches and tradeoffs, a recommendation with evidence references, and a draft plan with task keys, acceptance criteria, dependencies, ownership, workload estimates, and verification. All three specialists research and recommend in read-only mode. Their execution briefs grant no file ownership, work claims, child launches, or approval authority. The coordinator records their compact outputs in the Shared Board or a checkpoint as permissions allow.
4. The coordinator checks each consequential decision against source evidence such as a user requirement, `file:line`, command result, or primary source. Record the decision, evidence reference, and resulting task or gate. Resolve conflicting briefs against that evidence. Surface material unknowns and defer dependent work until the evidence or authorization is available. Confirm coverage of the objective, unique task keys, valid acyclic dependencies, testable criteria, appropriate profiles and workload tiers, scoped writes, and applicable human gates.
5. Use concrete repository-relative `owned_paths` in the plan. Normalize paths and check same-file and directory overlap, including case variants, existing glob scopes, and aliases to the same target. Put overlapping writers in dependency order or combine them under one owner. Treat an empty write scope as read-only. Check for overlap with existing claims, including work in review or awaiting integration, before launch.
6. For delivery, persist the validated payload and a stable `client_request_id` with the delivery record before calling `swarm_apply_plan`. Derive the ID from the delivery identity and plan revision, for example `reports-csv-export:plan:v1` scoped to the swarm. Use the same ID and payload for a verified replay. Assign a new revision only for a deliberate plan change after reconciling existing tasks. Store the returned `task_ids` mapping and immediately run §12.4.

### 12.3 Native agents and T3 Code delegates

- Check for a compatible idle member first. Reuse it when its profile, permissions, provider/model, workspace, and current context fit the brief and it has no active run or conflicting claim. Each planning role keeps its own member identity. Use the native follow-up API for an existing native agent and `t3_thread_send` for an eligible T3 delegate.
- For new agents on the same provider and a model the native tool offers, use the host's native agent tool when the requested workspace and settings are supported. Wait through the native interface. Use `delegate_task` for another provider, user-requested delegate settings, a separate worktree, work beyond native slots, explicitly requested background work, or an explicit request for `delegate_task`. Request `isolation: "worktree"` on the delegate call when required.
- Call `orchestrator_capabilities` once per thread before the first `delegate_task`, and again only after an error or a user-requested provider change. Use `target.options` for requested options, follow a running delegate's `next`, and cancel delegates through `task_cancel`. Respect requested providers and models. Report an unavailable route and wait where a change requires authorization.
- Register each new member with its `profile_id` before launch. Record the returned native agent reference in swarm state or the actual `t3_thread_id` and `t3_task_id` via `swarm_update_member`, as applicable. Reserve planning slots while their runs are live and return their members to `waiting` when their briefs are recorded.

### 12.4 Claim and dispatch ready work

1. Read current tasks, members, claims, gates, and `swarm_task_ready(swarm_id)`. Candidates must still be `pending`, returned as ready, within the approved scope, and available to claim. Check the acceptance criteria when an upstream task was cancelled. A cancelled prerequisite might leave a required input missing even when the tool reports the task as ready.
2. Call `swarm_resource_plan` with explicit `tasks` containing only these candidates. Pass the persisted `task_id`, map `metadata.workload_tier` to `tier`, and include `metadata.est_duration_secs` when set. If a tier is missing, classify the task from its actual work and verification commands before requesting a recommendation. Omit dependencies already satisfied outside this set. The planner's auto-loaded `swarm_id` view includes all open tasks, so use it only for inspection. Select from the earliest admissible wave in the returned `waves`, using its task IDs, `recommended_slots`, and exact `recommended_env` values. Supply the environment caps to the worker's commands.
3. Defer any wave identified by an over-headroom or solo-constrained warning, even if it has one task. Record the relevant warning, task IDs, and next dispatch condition. Replan independent candidates if there is safe work available. Count existing runs and unresolved launch claims against capacity, respect host and swarm caps, preserve exclusive waves, and use separate build output directories for workers that could share a lock. Defer work when remaining capacity or ownership cannot be verified.
4. The coordinator owns dispatch. For each selected task, reconcile fresh task and member state and check for path overlap with active claims and other selections. Register or reuse the eligible member, record the launch intent and attempt identity, and persist the task claim with `swarm_task_update` (`expected_status: "pending"`, owner, and `status: "in_progress"`) before starting the agent. The tool rejects stale claims and unfinished dependencies inside the write transaction. A conflict means the coordinator rereads current task state before any launch. Confirm that the claim persisted, then launch through §12.3 with task ID, criteria, evidence, paths, environment caps, and verification commands. Record each returned launch reference before proceeding. Keep each writing task under one active owner.
5. Recheck readiness and resource headroom on worker completion, a gate change, or another relevant wake. Fill newly available capacity from a fresh recommendation while other compatible tasks run. Keep dependent tasks pending until their prerequisites are satisfied. Wakes for existing assignments use their recorded member and run state. New claims always follow this dispatch procedure.

### 12.5 Blockers and recovery

- On restart, read `swarm_get`, the Shared Board and saved checkpoint or launch intent, task and member state, and available host run state before applying a plan or launching an agent. Reuse persisted briefs, task IDs, and active claims. After an ambiguous plan response, reconcile the recorded payload and existing tasks, then replay the identical request with its stable ID only if needed.
- If a launch or state write times out, check existing claims and host references before retrying. Record a confirmed live reference and continue that run. If the launch is confirmed absent, record the failure and explicitly reconcile the old claim before starting another attempt. When the outcome is unknown, preserve the claim and report it as blocked pending reconciliation.
- If tools, profiles, permissions, or durable state needed for a step are unavailable, record the exact blocked step and evidence wherever state is writable. Continue independent authorized work where its state is verifiable. If persistence is unavailable, include the last confirmed state and pending action in the user update. Apply and dispatch require confirmed durable state.
- On quota exhaustion, checkpoint progress, mark the member `paused_quota`, and record the affected task and quota error. Use `swarm_quota_route` for an authorized route or its `schedule_task_payload` for a permitted wake. On wake, recheck claims, quota, readiness, and headroom before dispatch. Preserve human approval gates and surface any approval needed with the evidence required by §6.

### 12.6 Example plan application

```json
{
  "swarm_id": "swm_0123456789ab",
  "client_request_id": "reports-csv-export:plan:v1",
  "plan": [
    {
      "key": "csv-export",
      "title": "Export filtered reports as CSV",
      "description": "Reuse the report query and preserve active filters in the exported rows.",
      "acceptance_criteria": ["CSV rows match the active report filters", "Commas and quotes are escaped"],
      "owned_paths": ["src/reports/export.ts"],
      "profile_id": "profile-frontend-ui",
      "workload_tier": "medium_dev",
      "est_duration_secs": 900
    },
    {
      "key": "verify-csv",
      "title": "Verify report export",
      "description": "Independently check the filter and escaping cases.",
      "acceptance_criteria": ["Record passing results for filtered rows and CSV escaping"],
      "depends_on": ["csv-export"],
      "profile_id": "profile-qa-e2e",
      "workload_tier": "light_io",
      "verification_cmd": "npm test -- reports-export"
    }
  ]
}
```

Use `task_ids["csv-export"]` in the first resource plan if it is pending and ready. Consider `task_ids["verify-csv"]` in a later recommendation after the export prerequisite satisfies its criteria.

## 13. Delivery modes and skill maintenance

### 13.1 Choose a delivery route

Call `swarm_delivery_route` once after inspecting scope. Set `bounded` and `test_plan_known` only when the change fits one component and a verification command is known. Set the other flags from the evidence. Missing or materially uncertain scope goes to Full Factory. Honor explicit requests for Full Factory or planning only.

- **Quick Flow, two steps.** (1) Coordinator writes a compact spec with outcome, affected paths, constraints and verification. Use the readiness check below. (2) Apply and claim ready tasks, implement, run the relevant checks, and report evidence. Skip PO, BA and Brainstormer. Escalate if scope or risk grows.
- **Full Factory.** Run §12.2 and consult the test architect on high-risk acceptance criteria. Prepare the readiness gate before claiming the first task. Continue through the chosen domain's verification and approval stages.

### 13.2 Implementation readiness

For a new delivery using these modes, include the following custom stage in the initial `swarm_factory_init` call, before implementation. Preserve all required stages and human approvals from the chosen preset or domain. Quick Flow can use just readiness and verification. Existing pipelines without this stage continue to use their original gates.

```json
{"stage":"implementation_readiness","name":"Implementation readiness","requires_human_approval":false}
```

Review the exact spec and queued plan for four conditions:

1. A worker can identify the outcome, inputs, scope and constraints from its brief and cited files.
2. Requirements and dependencies agree, including ownership and failure behavior.
3. Every acceptance criterion has a concrete verification step and expected result.
4. Unresolved blockers and required approvals are visible and keep affected work pending.

Record the reviewer and evidence notes with `swarm_factory_gate`. Leave a failing gate pending or failed, correct the spec, and recheck. When the gate exists, the daemon rejects new task starts until its status is passed.

### 13.3 Party Mode

When the user asks for `/party-mode` or a roundtable in this skill, give the architect, relevant engineer, QA/test architect, and security reviewer the same question and constraints. Collect independent, short observations first, then allow one response to substantive disagreements. Ask each reviewer for a recommendation, blocker and evidence. The Coordinator records the chosen option, rationale, dissent and unresolved blockers on the board. Keep the roundtable advisory unless delivery was also requested. This is a skill invocation phrase in T3 Code, so no native slash command setup is required.

### 13.4 Context sharding and TEA

For each worker, send the goal, its task ID, owned paths, cited spec sections, relevant decisions, required dependency outputs, acceptance criteria and a verification command. Keep shared invariants and approvals in every relevant shard. Send links to other sections so workers can request context when assumptions conflict. Ask `profile-test-architect` to map high-risk behavior to concrete checks and record coverage gaps for the verifier.

### 13.5 Create and evaluate a skill

Use `profile-skill-architect` to draft or revise a specific `SKILL.md` and list its activation conditions, dependencies, provenance and expected outputs. Keep an exact revision or content digest in the evaluation record. Ask an independent `profile-skill-evaluator` to predeclare cases and the rubric. Compare the baseline and candidate on the same representative request, boundary or non-trigger case, and adversarial fixture. Use synthetic inputs for cases involving sensitive data or unexpected instructions. Inspect untrusted scripts and references without running them.

Record pass/fail for each baseline and candidate, evidence references, and any review blockers in `swarm_skill_evaluate`. A failing case, missing coverage, or unresolved blocker stops publication. Review the output and call `swarm_skill_upsert` only when evaluation passed for the same revision and catalog publication is within the request. The evaluation tool scores observed results and does not execute a skill or publish it. Rerun the cases after a revision.
