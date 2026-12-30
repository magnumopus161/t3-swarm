# Resource-Aware Agent Scheduler & Host Admission Governor (`08-resource-aware-agent-scheduler.md`)

> Pure-Rust OS host telemetry probing, dynamic concurrency admission control, safe environment caps, and multi-dimensional CPU+RAM DAG wave scheduling for `t3-swarm` (`crates/t3-swarm-core/src/resource_governor.rs`).

---

## 1. Overview & Design Goals

Multi-agent orchestration frequently fails on developer workstations when coordinators spawn multiple heavy builds or test suites concurrently, saturating RAM, triggering swap thrashing or OOM kills, and degrading IDE responsiveness.

The Resource-Aware Agent Scheduler solves this with **zero new external dependencies** across four cohesive layers:

1. **Cross-platform host telemetry (`probe_host_resources`)**: reads live logical/physical CPU count, total/available RAM, derived memory usage percentage, and Unix 1-minute load average.
2. **Dynamic admission control (`compute_concurrency_slots`)**: reserves OS/IDE headroom (default `>= 20%` RAM free and `<= 80%` physical CPU target), classifies host pressure (`low` | `normal` | `high` | `critical`), computes per-tier concurrency slots, and recommends child-process env caps (`CARGO_BUILD_JOBS`, `NODE_OPTIONS`, `RAYON_NUM_THREADS`).
3. **Multi-dimensional CPU+RAM wave scheduler (`plan_dispatch_waves`)**: reuses the Critical-Path Method solver (`optimizer::compute_cpm_schedule`) to order DAG tasks by dependency, criticality, slack, and tier weight, packing them into safe concurrent waves without breaching CPU, RAM, or slot budgets.
4. **Unified surfaces**: exposed via HTTP (`GET /api/v1/system/resources`), MCP (`swarm_resource_plan`, bringing the server total from 29 to **30 MCP tools**), and CLI (`t3-swarm doctor` `host_resources` field).

```mermaid
flowchart LR
    OS["OS Telemetry Probe\n(Win32 / /proc / sysctl)"] --> HR["HostResources\n(logical, physical, RAM, load)"]
    HR --> AC["Admission Control\n(Headroom + Pressure)"]
    AC --> Slots["RecommendedSlots +\nRecommendedEnv"]
    DAG["Task DAG\n(tier, duration, deps)"] --> CPM["optimizer::compute_cpm_schedule\n(slack, criticality, cycle check)"]
    Slots --> Pack["Multi-Dimensional\nWave Bin-Packer"]
    CPM --> Pack
    Pack --> Out["ResourceWavePlan\n(HTTP / MCP / Doctor)"]
```

---

## 2. OS Telemetry Probes (`probe_host_resources`)

`HostResources` is injectable and mockable (`HostResources::from_raw(...)`) for deterministic unit tests. When probing live hardware:

- **Logical CPUs (all platforms):** `std::thread::available_parallelism()`, floored at `1`.
- **Windows (`#[cfg(target_os = "windows")]`):**
  - `kernel32::GlobalMemoryStatusEx` (`ullTotalPhys`, `ullAvailPhys`) converted to MiB.
  - `kernel32::GetLogicalProcessorInformation` counting `RelationProcessorCore` entries, with conservative fallback `(logical_cpus / 2).max(1)`.
  - `load_avg_1m` is returned as `null` rather than fabricating a Unix load metric.
- **Linux (`#[cfg(target_os = "linux")]`):**
  - `/proc/meminfo` (`MemTotal`, `MemAvailable`, falling back to `MemFree + Buffers + Cached`).
  - `/proc/loadavg` (first floating-point value).
  - `/proc/cpuinfo` unique `(physical id, core id)` pairs, falling back to `(logical_cpus / 2).max(1)`.
- **macOS (`#[cfg(target_os = "macos")]`):**
  - `sysctl -n hw.physicalcpu`, `sysctl -n hw.memsize`, `sysctl -n vm.loadavg`.
  - `vm_stat` summing free, inactive, and speculative pages multiplied by page size (fallback: `total_ram_mb / 2`).
- **Other platforms:** conservative fallback `(logical_cpus / 2).max(1)` physical cores, `8192` MiB total / `4096` MiB available, `load_avg_1m = None`.

All outputs are sanitized so `physical_cpus` stays in `[1, logical_cpus]`, `available_ram_mb <= total_ram_mb`, and `ram_used_pct` stays in `[0.0, 100.0]`.

---

## 3. Workload Tiers

| Tier (`snake_case`) | Nominal CPU | Nominal RAM | Default Duration | Exclusive | Typical Workloads |
| --- | --- | --- | --- | --- | --- |
| `light_io` | `0.10` | `256` MiB | `30s` | No | Research, docs, specs, UI design review, critique, audits (LLM/network I/O-bound) |
| `medium_dev` | `1.0` | `1024` MiB | `120s` | No | Code edits, unit lint, TypeScript checks and unit tests |
| `heavy_build` | `1.5` | `3072` MiB | `180s` | No | `cargo test`, `cargo clippy`, `vite build`, `pnpm run build`, E2E suites |
| `heavy_lto_release` | exclusive (`usable_cpus`) | `4096` MiB | `300s` | **Yes** | `cargo build --release`, full LTO release builds |

When `swarm_resource_plan` auto-loads open tasks from a swarm without explicit `tasks`, `infer_workload_tier` checks `metadata.workload_tier` / `metadata.tier` first, then applies keyword classification across `title`, `description`, and `verification_cmd`. Explicit `metadata.est_duration_secs` overrides the tier default when finite and non-negative.

---

## 4. Dynamic Admission Control & Pressure Classification

### 4.1 Default Policy (`GovernorPolicy`)

| Field | Default | Meaning |
| --- | --- | --- |
| `ram_reserve_pct` | `0.20` | Minimum fraction of total RAM held free for OS, browser, and editor |
| `min_free_ram_mb` | `1024` | Absolute free RAM reserve floor (MiB) |
| `cpu_target_pct` | `0.80` | Maximum fraction of physical CPU cores allocated to agents |
| `max_heavy_build_cap` | `4` | Upper cap on concurrent `heavy_build` slots |
| `max_total_agents_cap` | `(logical_cpus * 2).clamp(2, 32)` | Upper cap on total concurrent agents (matches swarm default `16` on 4c/8t) |

### 4.2 Pressure Levels

Let `cpu_load_ratio = load_avg_1m / physical_cpus` (or `0.0` when `load_avg_1m` is `null`):

- **`critical`:** `ram_used_pct >= 90.0` OR `available_ram_mb < 1024` OR `cpu_load_ratio >= 1.25`
- **`high`:** `ram_used_pct >= 80.0` OR `available_ram_mb < 2048` OR `cpu_load_ratio >= 0.90`
- **`normal`:** `ram_used_pct >= 60.0` OR `cpu_load_ratio >= 0.55`
- **`low`:** otherwise

### 4.3 Usable Capacity & Slot Formulas

```text
reserved_ram_mb = max(ceil(total_ram_mb * ram_reserve_pct), min_free_ram_mb)
usable_ram_mb   = max(available_ram_mb - reserved_ram_mb, 0)
usable_cpus     = max(physical_cpus * cpu_target_pct - 0.5 * max(load_avg_1m, 0), 0.25)
```

Slot ceilings are derived per pressure band:
- **`critical`:** `light_io = 1`, `medium_dev = 0`, `heavy_build = 0`, `heavy_lto_release = 0` (always preserves 1 slot for diagnostics/coordination so swarms cannot deadlock).
- **`high`:** `heavy_build = 0`, `heavy_lto_release = 0`, `medium_dev <= 1`, `light_io = clamp(floor(usable_ram_mb / 256), 1, total_cap)` (I/O-bound LLM agents scale with usable RAM instead of transient CPU spikes).
- **`normal` / `low`:** `light_io` is RAM- and cap-bounded (`clamp(floor(usable_ram_mb / 256), 1, total_cap)`); `medium_dev`, `heavy_build`, and `heavy_lto_release` stay strictly constrained by `min(floor(usable_cpus / cpu_cost), floor(usable_ram_mb / ram_cost))` and policy caps; `normal` caps `heavy_build <= 2`; `heavy_lto_release = 1` iff `usable_ram_mb >= 4096` and `usable_cpus >= 1.5`.

### 4.4 Environment Caps (`recommended_env`)

All values are serialized as strings so callers can pass them straight into process environments:

- **`CARGO_BUILD_JOBS` & `RAYON_NUM_THREADS`:** `"1"` under `high`/`critical`; otherwise `clamp(1, 4)` using `floor(physical_cpus * 0.5)` when `heavy_build <= 1` or `floor(usable_cpus / heavy_build)` when running multiple heavy builds.
- **Plan-specific build limits:** With tasks supplied, `swarm_resource_plan` sets the shared build job cap from the actual waves. It divides CPU headroom left after non-build tasks among the simultaneous builds and uses the smallest cap across build waves. On a 4-core host this allows two jobs for a single build with CPU room and one job per build in a two-build wave.
- **`NODE_OPTIONS`:** `--max-old-space-size=<MB>` scaled by pressure and `usable_ram_mb` (`512` for `critical` or `<1536` MiB, `768` for `high` or `<3072` MiB, `1024` for `<8192` MiB, `1536` for `<16384` MiB, `2048` otherwise).

### 4.5 Reference Example: 4c/8t, 16 GiB Workstation (12 GiB free)

- `pressure`: `"low"` (`25.0%` used)
- `reserved_ram_mb`: `3277` MiB | `usable_ram_mb`: `9011` MiB | `usable_cpus`: `3.20`
- `recommended_slots`: `{ light_io: 16, medium_dev: 3, heavy_build: 2, heavy_lto_release: 1, max_total_agents: 16 }`
- `recommended_env`: `{ CARGO_BUILD_JOBS: "1", NODE_OPTIONS: "--max-old-space-size=1536", RAYON_NUM_THREADS: "1" }`

Two independent heavy builds fit in one wave, using 3.0 CPU equivalents and 6144 MiB of planned RAM. The coordinator applies the recommended environment to each build and gives workers separate build output directories if they would otherwise share a lock. Lower available RAM or higher CPU load can reduce concurrency to one build. LTO release builds remain exclusive.

---

## 5. Multi-Dimensional CPU+RAM Wave Scheduler

`plan_dispatch_waves(host, policy, tasks)`:

1. Validates `policy` and runs `optimizer::compute_cpm_schedule` on the task DAG, cleanly surfacing duplicate IDs, empty IDs, non-finite/negative durations, unknown dependencies, and cycles (`ResourceGovernorError::DagError`).
2. Iteratively forms 1-indexed waves from unscheduled tasks whose dependencies completed in strictly earlier waves.
3. Sorts ready candidates deterministically by:
   1. `is_critical` descending (critical-path tasks first),
   2. `slack_secs` ascending (tightest slack first),
   3. workload heaviness descending (`heavy_lto_release` > `heavy_build` > `medium_dev` > `light_io`) so large tasks pack early and light I/O backfills remaining headroom,
   4. `est_duration_secs` descending,
   5. `task_id` ascending.
4. Enforces multi-dimensional constraints when adding additional tasks to a non-empty wave:
   - Never mixes an exclusive task (`heavy_lto_release`) with any other task.
   - Respects `wave_cpu <= usable_cpus`, `wave_ram <= usable_ram_mb`, `wave_tasks <= max_total_agents`, and per-tier slot caps.
5. **No-deadlock degraded mode:** if the highest-priority ready task exceeds current headroom even in an empty wave (for example, `heavy_build` under `critical` pressure), it is scheduled solo in its own wave and a warning is appended to `warnings`.

---

## 6. Wire Contracts

### 6.1 HTTP `GET /api/v1/system/resources`

Read-only loopback endpoint (probed via `tokio::task::spawn_blocking`) returning exact JSON shape:

```json
{
  "logical_cpus": 8,
  "physical_cpus": 4,
  "total_ram_mb": 16384,
  "available_ram_mb": 12288,
  "ram_used_pct": 25.0,
  "load_avg_1m": null,
  "recommended_slots": {
    "light_io": 8,
    "medium_dev": 3,
    "heavy_build": 2,
    "heavy_lto_release": 1,
    "max_total_agents": 8
  },
  "recommended_env": {
    "CARGO_BUILD_JOBS": "1",
    "NODE_OPTIONS": "--max-old-space-size=1536",
    "RAYON_NUM_THREADS": "1"
  },
  "pressure": "low"
}
```

### 6.2 MCP Tool `swarm_resource_plan` (30th canonical MCP tool)

**Inputs:**
- `swarm_id` (optional string): when `tasks` is omitted, auto-loads non-terminal tasks and internal open-set DAG edges from SQLite.
- `tasks` (optional array): explicit `{ task_id, tier, est_duration_secs, depends_on }` specs.

**Outputs:**
- All `HostResourcesReport` fields (`logical_cpus`, `physical_cpus`, `total_ram_mb`, `available_ram_mb`, `ram_used_pct`, `load_avg_1m`, `pressure`, `recommended_slots`, `recommended_env`)
- `usable_cpus`, `usable_ram_mb`, `cpm_makespan_secs`, `estimated_wave_makespan_secs`
- `waves`: ordered `DispatchWave[]` (`wave_index`, `tasks`, `total_cpu_cost`, `total_ram_mb`, `est_duration_secs`, `has_exclusive_task`)
- `warnings`: solo-constrained/degraded-mode notices
- `source`: `"explicit_tasks"` | `"swarm_tasks"` | `"host_only"`

### 6.3 CLI `t3-swarm doctor`

Adds `"host_resources"` containing the exact `HostResourcesReport` object alongside daemon status, SQLite WAL health, effective wake mode, `pdd_and_math_backends`, and skill status.

---

## 7. Security & Operational Safety

- Pure read-only OS probing; no shell mutations, no elevation, no writes to `%LOCALAPPDATA%` or external endpoints.
- Loopback host guard protects `GET /api/v1/system/resources` identically to other `/api/v1/*` routes.
- No heavy external crates added to `Cargo.toml` or `Cargo.lock`.
- `EventType` count remains strictly unchanged at **17** canonical entries so deterministic replay stays backward compatible.
