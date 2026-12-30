# 05 - v2.0 Universal Multi-Domain Software Factory & PDD Kit

> **Scope:** Architectural and operational specification for `t3-swarm` **v2.0**, implemented additively on top of v1 (`0001_init.sql`) without breaking Zero Core Coupling or deterministic replay over the 17 canonical `EventType` values. For the companion statistical/probabilistic verification engine (`0003_reliability.sql`), see [06-mathematical-reliability-engine.md](./06-mathematical-reliability-engine.md).

---

## 1. Goals & Design Principles

`t3-swarm` v2.0 generalizes the v1 coding swarm engine into a **universal multi-domain Software Factory** capable of running software engineering, quantitative finance research, content production pipelines, and formal mathematics workflows with:

1. **Additive schema evolution:** preserve every v1 table, constraint, and replay event while adding v2 tables and columns strictly through `0002_v2_factory.sql`.
2. **Evidence over vibes:** enforce concrete `evidence_ref` fields on critiques, artifact timelines for visual/proof evidence, and GitHub Next `pdd-kit` Trust Trails (`proof_report`).
3. **Human safety locks in the database:** sensitive actions (live financial orders, public publishing, custom gated milestones) require explicit human sign-off via a CSRF-guarded REST endpoint that agents cannot invoke through MCP.
4. **Cost and quota discipline:** track fresh input, cache read, cache write, output, and reasoning tokens per member; alert at `>= 90%` budget utilization; automatically fail over or schedule quota-reset wakeups without polling.
5. **Bounded recursive autonomy:** allow authorized specialists to spawn focused helpers while enforcing depth, concurrency, budget, and parent-scoped ownership limits inside SQLite transactions.

---

## 2. Schema v2 (`crates/t3-swarm-core/migrations/0002_v2_factory.sql`)

Migration `0002_v2_factory.sql` is purely additive: it never toggles `PRAGMA foreign_keys` and never rebuilds `board_posts` or `events`.

### 2.1 Extended v1 Tables

| Table | Added Columns | Type & Default | Constraints / Purpose |
| --- | --- | --- | --- |
| `swarms` | `max_spawn_depth` | `INTEGER NOT NULL DEFAULT 2` | `CHECK (max_spawn_depth >= 0 AND max_spawn_depth <= 6)` |
| `swarms` | `max_active_members` | `INTEGER NOT NULL DEFAULT 8` | `CHECK (max_active_members >= 1 AND max_active_members <= 64)` |
| `swarms` | `cost_budget_usd` | `REAL` | Optional USD spend cap checked on spawn & watchdog alerts |
| `swarms` | `token_budget` | `INTEGER` | Optional total token cap checked on spawn & watchdog alerts |
| `swarms` | `quota_policy_json` | `TEXT NOT NULL DEFAULT '{}'` | `CHECK (json_valid(quota_policy_json))`; per-role failover chains |
| `swarms` | `pipeline_template` | `TEXT` | Active preset (`software_factory`, `trading_quant`, `content_automation`, `math_research`, or custom) |
| `members` | `parent_member_id` | `TEXT` | Creator member ID for recursively spawned helpers |
| `members` | `spawn_depth` | `INTEGER NOT NULL DEFAULT 0` | `CHECK (spawn_depth >= 0)`; coordinator/roots are `0` |
| `members` | `can_spawn_helpers` | `INTEGER NOT NULL DEFAULT 0` | `CHECK (can_spawn_helpers IN (0, 1))`; defaults to `1` for `coordinator` |
| `members` | `profile_id` | `TEXT` | Linked `skills_catalog.skill_id` (e.g., `profile-prover`) |
| `members` | `forked_from_member_id` | `TEXT` | Lineage pointer when forked via `t3_thread_transfer` |
| `tasks` | `stage` | `TEXT` | Optional stage slug matching `stage_gates.stage` |
| `tasks` | `merge_status` | `TEXT NOT NULL DEFAULT 'none'` | `CHECK (merge_status IN ('none', 'queued', 'rebasing', 'testing', 'merged', 'conflict', 'failed'))` |
| `tasks` | `branch_name` | `TEXT` | Git branch associated with task delivery |
| `tasks` | `head_sha` | `TEXT` | Latest verified commit SHA |
| `tasks` | `pr_url` | `TEXT` | Optional pull request URL |

### 2.2 New Tables (9) + FTS5 Virtual Table

All new standard tables use `STRICT` typing and `ON DELETE CASCADE` foreign keys where scoped to `swarms`.

| Table | Primary Key / ID Prefix | Key Columns & Indexes | Purpose |
| --- | --- | --- | --- |
| `artifacts` | `artifact_id` (`art_<12>`) | `swarm_id`, `task_id`, `member_id`, `kind` (`ArtifactKind`), `title`, `path_or_url`, `mime_type`, `caption`, `metadata_json`, `event_seq`, `created_at`; index `idx_artifacts_swarm_kind_created` | Visual screenshot timeline, diffs, specs, test reports, PDD `proof_report` artifacts, benchmarks, PRs, logs |
| `usage_ledger` | `usage_id` (`AUTOINCREMENT`) | `swarm_id`, `member_id`, `task_id`, `provider`, `model`, `source`, `turn_ref`, `input_tokens`, `cache_read_tokens`, `cache_write_tokens`, `output_tokens`, `reasoning_tokens`, `cost_usd`, `created_at`; unique partial index `idx_usage_ledger_turn_ref` on `(swarm_id, member_id, turn_ref) WHERE turn_ref IS NOT NULL`; index `idx_usage_ledger_swarm_member` | Idempotent per-turn token, cache, and cost ledger |
| `critiques` | `critique_id` (`crt_<12>`) | `swarm_id`, `task_id`, `post_seq`, `author_member_id`, `target_member_id`, `stance`, `severity`, `evidence_ref` (non-empty CHECK), `claim` (non-empty CHECK), `repro_or_fix`, `round >= 1`, `status`, `parent_critique_id`, `created_at`, `resolved_at`; index `idx_critiques_swarm_status_created` | Evidence-backed adversarial debate threads linked to board posts |
| `checkpoints` | `checkpoint_id` (`chk_<12>`) | `swarm_id`, `member_id`, `task_id`, `reason`, `summary`, `touched_files_json`, `verified_cmds_json`, `next_steps_json`, `git_branch`, `git_head_sha`, `est_context_tokens`, `created_at`; index `idx_checkpoints_swarm_member_created` | Compact handoff snapshots for `freshContext: true` compaction and failover |
| `memories` + `memories_fts` | `memory_id` (`memy_<12>`) | `repo_scope` (default `_global_`), `tier` (`MemoryTier`), `title`, `content`, `tags_json`, `touched_paths_json`, `verified_commit`, `confidence`, `hit_count`, `stale`, `source_swarm_id`, `created_at`, `updated_at`; index `idx_memories_repo_tier`; FTS5 virtual table `memories_fts(memory_id UNINDEXED, repo_scope UNINDEXED, title, content, tags)` | Persistent cross-swarm memory with BM25 full-text search |
| `swarm_kv` | `(swarm_id, key)` | `value_json`, `updated_by_member_id`, `updated_at` | O(1) working blackboard for shared schemas, contracts, and flags |
| `skills_catalog` | `skill_id` | `domain`, `title`, `source_type` (`SkillSourceType`), `source_uri`, `content_md`, `tags_json`, `recommended_role`, `recommended_model_tier`, `installed_path`, `created_at`, `updated_at`; index `idx_skills_domain` | 16 built-in profiles, local `SKILL.md` imports, and harvested repo skills |
| `provider_quotas` | `(provider, model)` | `status` (`QuotaStatus`), `reason`, `reset_at`, `scheduled_resume_task_id`, `updated_at` | Cross-swarm provider/model quota health and auto-recovery tracker |
| `stage_gates` | `gate_id` (`gat_<12>`) | `swarm_id`, `stage`, `name`, `status` (`StageGateStatus`), `requires_human_approval` (0/1), `approved_by_human` (0/1), `required_cmd`, `evidence_artifact_id`, `checked_by_member_id`, `notes`, `updated_at`; index `idx_stage_gates_swarm_stage` | Multi-domain stage-gate pipeline with DB-enforced human approval lock |

### 2.3 Canonical v2 Enums (`crates/t3-swarm-core/src/v2_domain.rs`)

- `ArtifactKind`: `screenshot`, `diff`, `spec`, `test_report`, `proof_report`, `benchmark`, `pr`, `log`, `other`
- `CritiqueStance`: `critique`, `rebuttal`, `ruling`
- `CritiqueSeverity`: `blocker`, `major`, `minor`, `info`
- `CritiqueStatus`: `open`, `accepted`, `rebutted`, `overruled`, `resolved`
- `MemoryTier`: `semantic`, `episodic`, `lesson`, `decision`
- `SkillSourceType`: `builtin_profile`, `local_skill`, `harvested`, `llms_txt`, `post_mortem`
- `QuotaStatus`: `available`, `exhausted`, `degraded`
- `StageGateStatus`: `pending`, `running`, `passed`, `failed`, `waived`

### 2.4 Aggregated Bundle & MCP Tool Surface

`v2_repo::get_swarm_v2_bundle` returns `SwarmV2Bundle` (`swarm_id`, `telemetry`, `artifacts`, `critiques`, `checkpoints`, `stage_gates`, `quotas`, `kv`), exposed at `GET /api/v1/swarms/{id}/v2`.

v2.0 adds **12 MCP tools** on top of the 17 v1 core tools (**29 total**): `swarm_artifact_add`, `swarm_usage_report`, `swarm_telemetry`, `swarm_critique`, `swarm_checkpoint`, `swarm_memory_put`, `swarm_memory_search`, `swarm_skill_search`, `swarm_skill_upsert`, `swarm_quota_route`, `swarm_factory_init`, and `swarm_factory_gate`.

---

## 3. Dynamic Recursive Spawning & Parent-Scoped Ownership

All guardrails execute atomically inside SQLite write transactions (`crates/t3-swarm-core/src/db/repo.rs`):

### 3.1 Spawn Checks (`add_members`)
1. **Active worker cap:** rejects with `CoreError::Conflict` if `active_count + specs.len() > swarm.max_active_members` (runtime default `16`, SQLite migration column `DEFAULT 8`, range `1..=64`).
2. **Pre-spawn budget cap:** if `cost_budget_usd` or `token_budget` is set and `> 0`, reads `swarm_usage_totals_conn` and rejects with `CoreError::Conflict` when cumulative usage already meets or exceeds the limit.
3. **Parent validity:** if `parent_member` is supplied, resolves it (stripping any leading `@`) and rejects with `CoreError::InvalidStateTransition` if the parent is `killed`.
4. **Spawn authorization:** rejects with `CoreError::Forbidden` if `parent.role != Coordinator && !parent.can_spawn_helpers`.
5. **Depth cap:** computes `next_depth = parent.spawn_depth.saturating_add(1)` and rejects with `CoreError::Conflict` if `next_depth > swarm.max_spawn_depth` (default `2`, range `0..=6`).
6. **Fork lineage:** if `forked_from_member` is supplied, stores `forked_from_member_id` for auditability alongside T3 Code `t3_thread_transfer` forks.
7. **Default permission:** `can_spawn_helpers` defaults to `true` for `coordinator` and `false` for all other roles unless explicitly overridden.

### 3.2 Parent-Scoped Kill Ownership (`kill_member`)
- When `actor_member` is supplied and is not the `coordinator`, `kill_member` checks `member.parent_member_id == Some(actor.member_id)`. Mismatches return `CoreError::Forbidden`.
- Killing the `coordinator` always requires `force = true`.
- Killing a member with `workspace_mode = worktree` requires `worktree_landed = true` (after landing/merging) or `force = true` (explicit discard).

---

## 4. Specialist Profiles & Self-Harvesting Skill Catalog

### 4.1 16 Built-in Specialist Profiles (`crates/t3-swarm-core/src/profiles.rs`)

Server startup calls `v2_repo::seed_builtin_profiles(&db)` idempotently so every swarm can query and assign all 16 profiles (`source_type = 'builtin_profile'`, `source_uri = 'builtin://profiles'`):

| `skill_id` | Domain | Title | Role | Tier | Tags |
| --- | --- | --- | --- | --- | --- |
| `profile-architect` | `architecture` | System Architect | `worker` | `strong` | `design`, `rfc`, `dag`, `contracts` |
| `profile-backend-rust` | `backend` | Rust Backend Engineer | `worker` | `balanced` | `rust`, `axum`, `tokio`, `sqlite`, `mcp` |
| `profile-frontend-ui` | `frontend` | Frontend UI Engineer | `worker` | `balanced` | `ui`, `preact`, `react`, `typescript`, `css`, `a11y` |
| `profile-db-perf` | `database` | Database & Performance Engineer | `worker` | `strong` | `sqlite`, `postgres`, `fts5`, `migrations`, `perf` |
| `profile-sec-auditor` | `security` | Security Auditor | `verifier` | `strong` | `security`, `csrf`, `auth`, `path-traversal`, `injection` |
| `profile-qa-e2e` | `qa` | QA & E2E Verification Engineer | `verifier` | `fast` | `testing`, `e2e`, `regression`, `verification` |
| `profile-devops-ci` | `devops` | DevOps & Release Engineer | `worker` | `fast` | `ci`, `cd`, `github-actions`, `release`, `cross-platform` |
| `profile-critic` | `review` | Adversarial Critic (Red Team) | `verifier` | `strong` | `debate`, `red-team`, `critique`, `bugs` |
| `profile-judge` | `review` | Technical Judge / Arbiter | `verifier` | `strong` | `debate`, `ruling`, `tie-breaker`, `verdict` |
| `profile-optimizer` | `optimization` | Token & Cost Optimizer | `monitor` | `fast` | `tokens`, `cache`, `cost`, `routing`, `compact` |
| `profile-prover` | `verification` | Formal Verification / PDD Prover | `verifier` | `strong` | `pdd-kit`, `verus`, `lean`, `tla+`, `formal-verification`, `mutants` |
| `profile-quant-analyst` | `finance` | Quant & Market Analyst | `worker` | `strong` | `finance`, `stocks`, `quant`, `backtest`, `thesis` |
| `profile-risk-officer` | `finance` | Trading Risk Officer (Veto) | `verifier` | `strong` | `finance`, `risk`, `drawdown`, `position-sizing`, `veto` |
| `profile-content-strategist` | `content` | Content & Distribution Strategist | `worker` | `balanced` | `content`, `seo`, `social`, `copywriting`, `publishing` |
| `profile-fact-checker` | `research` | Fact Checker & Source Verifier | `verifier` | `balanced` | `research`, `facts`, `citations`, `anti-hallucination` |
| `profile-math-researcher` | `math` | Math & Formal Proof Researcher | `worker` | `strong` | `math`, `proof`, `sympy`, `lean`, `counterexample` |

### 4.2 Self-Harvesting Skill Catalog (`crates/t3-swarm-core/src/skill_harvester.rs`)

- **`t3-swarm harvest-skills [path] [--dry-run]`:**
  1. Detects manifests (`Cargo.toml`, `package.json`, `ui/package.json`, `pyproject.toml`, `go.mod`, `.github/workflows/ci.yml`) and synthesizes repo-scoped `SkillSourceType::Harvested` entries plus a `MemoryTier::Semantic` stack map.
  2. Mines up to 12 recent `git log --grep=fix --oneline` commits into a `MemoryTier::Lesson` entry so swarms avoid repeating known regressions.
  3. Indexes locally installed `SKILL.md` directories (snippet capped at 4,000 chars) as `SkillSourceType::LocalSkill`.
- **`t3-swarm skill-import <path> [--domain <domain>] [--tags <csv>]`:** imports a single `SKILL.md` or directory tree of skills into `skills_catalog`.
- Agents search via `swarm_skill_search(query, domain)` and publish updates or post-mortems via `swarm_skill_upsert`.

---

## 5. Token Telemetry, Cache-Hit Tracking & Budget Watchdog

### 5.1 Usage Ingestion & Transcript Sync (`transcript_sync.rs`)

- Agents/coordinators record turns directly via `swarm_usage_report` (`usage_ledger`, deduplicated on `(swarm_id, member_id, turn_ref)` when `turn_ref` is non-null).
- **`t3-swarm sync-usage [--swarm <id>] [--member <name>] [--path <path>] [--dry-run]`** scans local JSONL transcripts idempotently across three formats:
  1. **Claude JSONL:** `message.usage` or top-level `usage` (`input_tokens`, `cache_read_input_tokens`, `cache_creation_input_tokens`, `output_tokens`, `reasoning_output_tokens`).
  2. **Codex session JSONL:** `payload.info.last_token_usage` (subtracts `cached_input_tokens` from `input_tokens` to isolate fresh input tokens; tracks `reasoning_output_tokens`).
  3. **Antigravity JSONL:** `usageMetadata` (`promptTokenCount`, `cachedContentTokenCount`, `candidatesTokenCount`, `thoughtsTokenCount`; subtracts cached tokens from fresh input).

### 5.2 Pricing Table (`crates/t3-swarm-core/src/pricing.rs`)

When `cost_usd` is omitted, `calculate_cost_usd` bills `output_tokens + reasoning_tokens` at the output rate using USD per 1M tokens:

| Match Rule (model / provider substring) | Input | Cache Read | Cache Write | Output |
| --- | ---: | ---: | ---: | ---: |
| `opus` | $15.00 | $1.50 | $18.75 | $75.00 |
| `sonnet` or provider `claude` | $3.00 | $0.30 | $3.75 | $15.00 |
| `haiku` | $0.80 | $0.08 | $1.00 | $4.00 |
| `o4-mini` or `mini` | $1.10 | $0.275 | $1.10 | $4.40 |
| `o3` | $2.00 | $0.50 | $2.00 | $8.00 |
| `gpt-4.1` | $2.00 | $0.50 | $2.00 | $8.00 |
| `gpt-5`, `codex`, or provider `openai`/`codex` | $1.50 | $0.15 | $1.50 | $10.00 |
| `flash`, `helium`, or `hydrogen` | $0.30 | $0.075 | $0.30 | $2.50 |
| `gemini`, `neon`, `carbon`, or provider `antigravity`/`google` | $1.25 | $0.31 | $1.25 | $10.00 |
| Fallback default | $2.00 | $0.20 | $2.50 | $10.00 |

### 5.3 Cache-Hit Formula, Hints & Watchdog Guard

```text
cache_hit_pct = round(cache_read_tokens * 100.0 / (input_tokens + cache_read_tokens + cache_write_tokens), 1)
```

`get_swarm_telemetry` emits automatic `OptimizationHint` items:
- `low_cache_hit` (`warn`): prompt tokens `>= 5,000` and `cache_hit_pct < 40.0%` -> pin static prefix/skills first, append delta board posts at the end.
- `consider_compact_handoff` (`info`): member has `>= 4` turns and `>= 120,000` total tokens -> save a checkpoint and send `freshContext: true`.
- `cost_budget_high` / `token_budget_high` (`warn` at `>= 80%`, `error` at `>= 100%`): shift routine tasks to cheaper tiers or halt spawning.

In addition, the background `@monitor` watchdog checks configured `cost_budget_usd` and `token_budget` limits and emits a budget alert when utilization reaches **`>= 90%`**.

---

## 6. Adversarial Critique Protocol

`v2_repo::post_critique` (exposed via `swarm_critique`) implements evidence-mandatory structured debate:

- **Non-empty checks:** both `evidence_ref` (e.g., `src/auth.rs:42`, failing command output, benchmark table, or primary-source URL) and `claim` are required in application code and SQLite `CHECK` constraints.
- **Dual-write to Shared Board:** automatically posts a formatted message (`[<STANCE> - <SEVERITY> - r<round>] <evidence_ref> - <claim>`) with metadata `{ debate: true, stance, severity, evidence_ref }`:
  - `CritiqueStance::Critique` -> `PostKind::Review` (initial status `open`)
  - `CritiqueStance::Rebuttal` -> `PostKind::Update` (initial status `open`; updates parent critique to `rebutted`)
  - `CritiqueStance::Ruling` -> `PostKind::Verdict` (initial status `resolved`, or caller-supplied `resolution_status`; updates parent critique accordingly and sets `resolved_at`)
- **Bounce-guard synergy:** debate posts participate in the existing `max_bounce_budget = 6` (3 rounds) anti-ping-pong limiter so deadlocked author/critic pairs escalate cleanly to `@coordinator` / `profile-judge`.

---

## 7. Persistent FTS5 Memory, Checkpoints & Auto-Compact Synergy

### 7.1 Long-Term Memory (`memories` + `memories_fts`)
- Tiers (`MemoryTier`): `semantic` (architecture/stack facts), `episodic` (run summaries), `lesson` (bug-fix and post-mortem lessons), and `decision` (RFCs/ADRs).
- Scope filtering matches both the requested `repo_scope` and `_global_`.
- `memory_search` first escapes whitespace-separated tokens into FTS5 prefix queries (`"tok"* OR ...`) ranked by `bm25(memories_fts)` with non-stale entries prioritized (`ORDER BY m.stale ASC, bm25(memories_fts)`). If FTS5 syntax fails or returns empty (for example, symbol-heavy queries), it falls back safely to parameterized `LIKE`.
- Retrieved records increment `hit_count`; `verified_commit` and `stale` support provenance auditing.

### 7.2 Working Blackboard KV (`swarm_kv`)
- Stores small structured contracts, API schemas, and feature flags keyed by `(swarm_id, key)` for O(1) cross-agent access without re-reading long board threads.

### 7.3 Compact Handoff Checkpoints (`checkpoints`)
- `swarm_checkpoint` records `summary`, `touched_files`, `verified_cmds`, `next_steps`, `git_branch`, `git_head_sha`, `est_context_tokens`, and `reason` (e.g., `context_high`, `quota_failover`, `manual`).
- Returns a deterministic `[Compact Handoff Checkpoint]` `rehydration_prompt` optimized for `t3_thread_send(..., freshContext: true)` and hot model-switches, slashing token overhead compared to replaying raw transcripts.

---

## 8. Quota-Aware Failover Routing & Auto-Resume

- `provider_quotas` tracks `(provider, model)` health (`available`, `exhausted`, `degraded`) plus `reason`, `reset_at` (RFC 3339), and `scheduled_resume_task_id`.
- `quota_list` automatically resets any `exhausted` entry back to `available` once `reset_at <= now`.
- `quota_next_route` (`swarm_quota_route`) looks up the ordered candidate chain from `swarms.quota_policy_json[role_or_profile]` (falling back to `quota_policy_json["default"]`, then caller-supplied `fallback_candidates`):
  - **`decision: "failover"`:** returns the first non-exhausted `(provider, model, options)` so the coordinator can hot-switch via `t3_thread_configure` or respawn from the latest checkpoint.
  - **`decision: "pause_and_schedule"`:** returns `earliest_reset_at` (default `+30m` if unknown) and a ready-to-use `schedule_task_payload` (`bindToCurrentThread: true`, `sendMode: "auto"`, `schedule: { type: "once", runAt }`) to wake the thread automatically with zero polling.
- **Auto-Mode-B Wake Bridge:** when `T3_SWARM_WAKE_MODE` is unset, empty, or `"auto"` (case-insensitive), Mode B direct wakeups activate automatically whenever `T3_SWARM_WAKE_RPC_URL`, `T3_ACP_MCP_CALL`, or `T3_ACP_MCP_NODE` is present. Explicit `T3_SWARM_WAKE_MODE=coordinator` forces Mode A.

---

## 9. GitHub Next `pdd-kit` Proof-Driven Development Integration

`t3-swarm` integrates smoothly with **GitHub Next `pdd-kit`** (`https://githubnext.com/projects/pdd-kit/`, `https://github.com/githubnext/pdd-kit`):

1. **`pdd-plan`:** before implementing concurrency, security, persistence, or financial invariants, `profile-prover` and `profile-architect` author explicit formal specifications in `plans/`.
2. **`pdd-prove`:** verify implementations using the backend suited to the module:
   - **Verus** (`verus`) for Rust memory safety and functional invariants.
   - **Lean 4** (`lean`) for mathematical theorems and algorithmic correctness.
   - **TLA+** (`tlc`) for distributed state machines, protocols, and liveness/safety properties.
   - **Pulse-C / C# / TypeScript verifiers** for corresponding language stacks.
3. **Mutant killing:** inject adversarial mutations into critical code paths and confirm the formal spec catches every mutant. Weak specs that accept buggy mutants fail the gate.
4. **Trust Trail artifact:** register `swarm_artifact_add(kind: "proof_report")` with structured sections separating:
   - **Proven** (machine-checked theorems and invariants)
   - **Tested** (integration, property, fuzz, and mutation tests)
   - **Trusted Assumptions** (external libraries, runtime/hardware assumptions, unverified edges)
   The Overview dashboard surfaces `proof_report` artifacts as a dedicated PDD Proof badge.
5. **CLI backend probe:** `t3-swarm doctor` includes `pdd_and_math_backends`, reporting `PATH` availability for `pdd`, `verus`, `lean`, `tlc`, `python`, and `ast-grep`.

For tasks where formal proofs are impractical (open-ended review, research synthesis, market judgment), pair `pdd-kit` with the statistical methods specified in [06-mathematical-reliability-engine.md](./06-mathematical-reliability-engine.md).

---

## 10. Multi-Domain Pipeline Presets, Human Approval Lock & v2 API/UI

### 10.1 Exact Built-in Stage-Gate Presets (`v2_repo.rs`)

#### `software_factory` (8 stages)
| # | `stage` | Display Name | Human Approval |
| --- | --- | --- | --- |
| 1 | `intake` | Intake & Goal Scope | No |
| 2 | `spec` | Architecture & Spec | No |
| 3 | `design_review` | Adversarial Design Review | No |
| 4 | `implement` | Parallel Worktree Implementation | No |
| 5 | `verify` | Cross-Provider QA & Security Verification | No |
| 6 | `pdd_prove` | PDD Proof-Driven Invariant & Mutant Gate | No |
| 7 | `merge` | Merge Train & Full Suite | No |
| 8 | `release` | PR / Release Packaging | No |

#### `trading_quant` (7 stages)
| # | `stage` | Display Name | Human Approval |
| --- | --- | --- | --- |
| 1 | `market_data` | Market Data & Filing Ingestion | No |
| 2 | `thesis_analysis` | Quant Thesis & Valuation | No |
| 3 | `risk_audit` | Risk Officer Drawdown & Sizing Audit | No |
| 4 | `backtest_sim` | Backtest & Paper-Trade Simulation | No |
| 5 | `human_approval_gate` | Human Approval Before Live Order | **Yes** |
| 6 | `execute_order` | Broker Order Execution | No |
| 7 | `post_trade_journal` | Post-Trade Journal & Lesson Memory | No |

#### `content_automation` (7 stages)
| # | `stage` | Display Name | Human Approval |
| --- | --- | --- | --- |
| 1 | `topic_research` | Audience & Trend Research | No |
| 2 | `outline_brief` | Editorial Outline & Angle | No |
| 3 | `draft_copy` | Multi-Channel Draft Copy | No |
| 4 | `fact_check_critic` | Fact Check & Policy Review | No |
| 5 | `media_visual` | Visuals & Screenshot Assets | No |
| 6 | `human_approval_gate` | Human Approval Before Publishing | **Yes** |
| 7 | `schedule_publish` | Scheduled Publishing & Metrics | No |

#### `math_research` (6 stages)
| # | `stage` | Display Name | Human Approval |
| --- | --- | --- | --- |
| 1 | `problem_formalize` | Problem Formalization | No |
| 2 | `parallel_solvers` | Parallel Diverse Solvers | No |
| 3 | `counterexample_hunt` | Counterexample Search (SymPy/Scripts) | No |
| 4 | `formal_proof` | Formal Proof (Lean 4 / Verus / PDD) | No |
| 5 | `independent_verify` | Independent Referee Verification | No |
| 6 | `final_writeup` | Final Verified Solution & Writeup | No |

Custom domains pass `custom_stages: Vec<CustomStageSpec>` (`{ stage, name, requires_human_approval }`) to `swarm_factory_init`. `init_factory_pipeline` is idempotent and returns existing gates if already initialized.

### 10.2 DB-Enforced Human Approval Lock

In `v2_repo::update_stage_gate`:

```text
if existing.requires_human_approval
    && status == StageGateStatus::Passed
    && !human_approved
    && !existing.approved_by_human
{
    return Err(CoreError::Conflict(
        "stage gate requires explicit human approval and cannot be self-approved by an agent"
    ));
}
```

- `swarm_factory_gate` (MCP) hardcodes `human_approved: false` -> agents receive `409 Conflict`.
- `POST /api/v1/swarms/{id}/gates/{gate_id}/approve` (dashboard HTTP API) passes `human_approved: true` only after passing CSRF and human-intent header checks.

### 10.3 v2 HTTP REST Endpoints

| Method & Path | Purpose | Security Guard |
| --- | --- | --- |
| `GET /api/v1/swarms/{id}/v2` | Returns `SwarmV2Bundle` (telemetry, artifacts, critiques, checkpoints, stage_gates, quotas, kv) | Loopback Host guard |
| `GET /api/v1/artifacts/{artifact_id}/file` | Streams registered `screenshot` image artifacts with exact `Content-Type` and `X-Content-Type-Options: nosniff` | Loopback + `kind == "screenshot"` + strict extension allowlist + canonicalized regular file check |
| `POST /api/v1/swarms/{id}/gates/{gate_id}/approve` | Human approval of a stage gate (`human_approved: true`) | Loopback Host + `Origin`/`Sec-Fetch-Site` CSRF guard + `X-T3-Swarm-Human: 1` |
| `GET /api/v1/memory/search` | FTS5 memory query (`q`, optional `scope`/`swarm_id`/`tier`/`limit`) | Loopback Host guard + parameterized SQL |
| `GET /api/v1/skills` | Skills catalog search (`q`, optional `domain`/`limit`) | Loopback Host guard + parameterized SQL |
| `GET /api/v1/quotas` | Lists provider/model quotas (auto-recovering expired `reset_at`) | Loopback Host guard |

### 10.4 Dashboard UI Extensions (5-Tab Mission & Factory View)
- **Overview Tab:** Stage-Gate Strip with **Approve Gate** button for pending human-locked gates, Visual Screenshot Timeline strip with zoom modal, and PDD `proof_report` badge.
- **Members Tab:** optional badges for `profile_id`, `spawn_depth` (`d1`, `d2`), and Telemetry pill (tokens / USD / cache hit % with warning styling below `40%`).
- **Factory Tab (5th tab):** Telemetry & Budget cards + optimization hints, Debate & Critiques threads with `evidence_ref` chips, live FTS5 Memory & Skills Catalog search, and Provider Quotas & Failover cards.

---

## 11. Security & Governance Notes

- **Zero secret leakage:** never place bearer tokens, API keys, raw `daemon.json` contents, `swarm.db` dumps, or local user home paths inside prompts, board posts, artifacts, docs, or commits.
- **Loopback isolation & auth:** HTTP/WS/MCP listeners bind strictly to loopback, reject non-loopback `Host` headers (DNS-rebinding guard), and protect `/mcp` and `/_internal/shutdown` with constant-time Bearer token comparison.
- **SSRF & path-traversal protection on `GET /api/v1/artifacts/{artifact_id}/file`:**
  - Rejects any unregistered artifact ID.
  - Serves **only** artifacts whose `kind` is `screenshot` (rejecting all other kinds with `400`/`403`).
  - Strictly allows only image extensions `png`, `jpg`, `jpeg`, `webp`, `svg`, `gif` (rejecting `.html`, `.txt`, `.exe`, scripts, or remote URLs).
  - Canonicalizes the resolved filesystem path and verifies it exists and is a regular file (not a directory or symlink escape).
  - Emits exact image `Content-Type` (`image/png`, `image/jpeg`, `image/webp`, `image/svg+xml`, `image/gif`) plus `X-Content-Type-Options: nosniff`.
- **CSRF & human-intent guard on `POST /api/v1/swarms/{id}/gates/{gate_id}/approve`:** requires loopback `Origin` / `Sec-Fetch-Site` validation and explicit `X-T3-Swarm-Human: 1` header so cross-origin web pages and MCP agents cannot forge human sign-off.
- **Mandatory human sign-off for real-world actions:** live trading/order execution (`trading_quant`), public content publishing (`content_automation`), and irreversible production/release actions default to simulation or draft mode and must halt at `human_approval_gate` until approved by a human operator in the dashboard.
