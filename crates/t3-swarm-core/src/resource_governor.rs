//! Resource-Aware Agent Scheduler & Host Admission Governor (pure Rust, zero new deps).
//!
//! Probes live host CPU and memory telemetry across Windows, Linux, and macOS,
//! computes dynamic concurrency slots and safe environment limits under headroom
//! reservation policies, and packs DAG-dependent agent tasks into multi-dimensional
//! CPU + RAM dispatch waves ordered by Critical-Path Method (CPM) criticality.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::error::CoreError;
use crate::optimizer::{compute_cpm_schedule, CpmTask, OptimizerError};

const FLOAT_EPS: f64 = 1e-9;

/// Errors returned by host admission control and wave scheduling.
#[derive(Debug, Clone, PartialEq, Error)]
pub enum ResourceGovernorError {
    #[error("Invalid governor parameter '{name}': {reason}")]
    InvalidParameter { name: &'static str, reason: String },

    #[error("Scheduler DAG error: {0}")]
    DagError(String),
}

impl From<OptimizerError> for ResourceGovernorError {
    fn from(err: OptimizerError) -> Self {
        Self::DagError(err.to_string())
    }
}

impl From<ResourceGovernorError> for CoreError {
    fn from(err: ResourceGovernorError) -> Self {
        Self::InvalidArgument(err.to_string())
    }
}

/// Live or mocked host hardware telemetry snapshot.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct HostResources {
    pub logical_cpus: usize,
    pub physical_cpus: usize,
    pub total_ram_mb: u64,
    pub available_ram_mb: u64,
    pub ram_used_pct: f64,
    pub load_avg_1m: Option<f64>,
    /// System commit limit (MiB). `None` when the platform does not report it.
    #[serde(default)]
    pub commit_limit_mb: Option<u64>,
    /// Commit limit minus committed memory (MiB). `None` when unknown.
    #[serde(default)]
    pub commit_available_mb: Option<u64>,
    /// Sampled whole-system CPU busy percentage in `[0, 100]`. `None` when unknown.
    #[serde(default)]
    pub cpu_usage_pct: Option<f64>,
}

impl HostResources {
    /// Construct a sanitized `HostResources` snapshot with clamped values and derived `ram_used_pct`.
    pub fn from_raw(
        logical_cpus: usize,
        physical_cpus: usize,
        total_ram_mb: u64,
        available_ram_mb: u64,
        load_avg_1m: Option<f64>,
    ) -> Self {
        let logical = logical_cpus.max(1);
        let physical = physical_cpus.clamp(1, logical);
        let available = available_ram_mb.min(total_ram_mb);
        let ram_used_pct = if total_ram_mb == 0 {
            100.0
        } else {
            let used = total_ram_mb.saturating_sub(available) as f64;
            ((used / total_ram_mb as f64) * 1000.0).round() / 10.0
        };
        let sanitized_load = load_avg_1m.filter(|v| v.is_finite() && *v >= 0.0);
        Self {
            logical_cpus: logical,
            physical_cpus: physical,
            total_ram_mb,
            available_ram_mb: available,
            ram_used_pct: ram_used_pct.clamp(0.0, 100.0),
            load_avg_1m: sanitized_load,
            commit_limit_mb: None,
            commit_available_mb: None,
            cpu_usage_pct: None,
        }
    }

    /// Attach system commit telemetry (MiB).
    pub fn with_commit_mb(mut self, limit_mb: u64, available_mb: u64) -> Self {
        self.commit_limit_mb = Some(limit_mb);
        self.commit_available_mb = Some(available_mb.min(limit_mb));
        self
    }

    /// Attach a sampled CPU busy percentage, clamped to `[0, 100]`.
    pub fn with_cpu_usage_pct(mut self, pct: f64) -> Self {
        self.cpu_usage_pct = pct.is_finite().then(|| pct.clamp(0.0, 100.0));
        self
    }
}

/// System resource pressure classification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PressureLevel {
    Low,
    Normal,
    High,
    Critical,
}

impl PressureLevel {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Normal => "normal",
            Self::High => "high",
            Self::Critical => "critical",
        }
    }
}

/// Resource demand profile for an agent task.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WorkloadTier {
    /// Research, docs, UI review, critique (0.25 CPU, 256 MB RAM).
    LightIo,
    /// Code edits, unit lint, TypeScript tests (1.0 CPU, 1024 MB RAM).
    MediumDev,
    /// Bounded builds or test suites, such as `cargo test` or `vite build` (1.5 CPU, 3072 MiB RAM).
    HeavyBuild,
    /// Exclusive full release/LTO build such as `cargo build --release` (exclusive slot, 4096 MB RAM).
    HeavyLtoRelease,
}

impl WorkloadTier {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::LightIo => "light_io",
            Self::MediumDev => "medium_dev",
            Self::HeavyBuild => "heavy_build",
            Self::HeavyLtoRelease => "heavy_lto_release",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "light_io" | "light" | "io" => Some(Self::LightIo),
            "medium_dev" | "medium" | "dev" => Some(Self::MediumDev),
            "heavy_build" | "heavy" | "build" => Some(Self::HeavyBuild),
            "heavy_lto_release" | "lto" | "release" => Some(Self::HeavyLtoRelease),
            _ => None,
        }
    }

    /// Nominal CPU cores reserved by this workload tier.
    pub fn cpu_cost(&self) -> f64 {
        match self {
            // LLM/network I/O agents mostly wait on remote APIs rather than burning local CPU cores.
            Self::LightIo => 0.10,
            Self::MediumDev => 1.0,
            // Parallel plans assume the coordinator applies the recommended worker limits.
            Self::HeavyBuild => 1.5,
            Self::HeavyLtoRelease => 4.0,
        }
    }

    /// Nominal RAM footprint (MiB) reserved by this workload tier.
    pub fn ram_cost_mb(&self) -> u64 {
        match self {
            Self::LightIo => 256,
            Self::MediumDev => 1024,
            Self::HeavyBuild => 3072,
            Self::HeavyLtoRelease => 4096,
        }
    }

    /// Default estimated wall-clock duration (seconds) when a task does not specify one.
    pub fn default_duration_secs(&self) -> f64 {
        match self {
            Self::LightIo => 30.0,
            Self::MediumDev => 120.0,
            Self::HeavyBuild => 180.0,
            Self::HeavyLtoRelease => 300.0,
        }
    }

    /// Whether this workload must run alone in an exclusive wave.
    pub fn is_exclusive(&self) -> bool {
        matches!(self, Self::HeavyLtoRelease)
    }

    fn packing_rank(&self) -> u8 {
        match self {
            Self::HeavyLtoRelease => 3,
            Self::HeavyBuild => 2,
            Self::MediumDev => 1,
            Self::LightIo => 0,
        }
    }
}

/// Configurable headroom and slot caps for dynamic admission control.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct GovernorPolicy {
    /// Minimum fraction of total RAM kept free as OS/IDE headroom (default `0.20`).
    pub ram_reserve_pct: f64,
    /// Absolute free RAM floor (MiB) reserved even on small hosts (default `1024`).
    pub min_free_ram_mb: u64,
    /// Maximum fraction of physical CPU capacity allocated to agents (default `0.80`).
    pub cpu_target_pct: f64,
    /// Optional upper cap on concurrent `HeavyBuild` slots (default `4`).
    pub max_heavy_build_cap: usize,
    /// Optional upper cap on total concurrent agents (defaults to `(logical_cpus * 2).clamp(2, 32)`).
    pub max_total_agents_cap: Option<usize>,
}

impl Default for GovernorPolicy {
    fn default() -> Self {
        Self {
            ram_reserve_pct: 0.20,
            min_free_ram_mb: 1024,
            cpu_target_pct: 0.80,
            max_heavy_build_cap: 4,
            max_total_agents_cap: None,
        }
    }
}

impl GovernorPolicy {
    pub fn validate(&self) -> Result<(), ResourceGovernorError> {
        if !self.ram_reserve_pct.is_finite() || !(0.0..0.95).contains(&self.ram_reserve_pct) {
            return Err(ResourceGovernorError::InvalidParameter {
                name: "ram_reserve_pct",
                reason: format!("must be finite and in [0.0, 0.95), got {}", self.ram_reserve_pct),
            });
        }
        if !self.cpu_target_pct.is_finite() || !(0.10..=1.0).contains(&self.cpu_target_pct) {
            return Err(ResourceGovernorError::InvalidParameter {
                name: "cpu_target_pct",
                reason: format!("must be finite and in [0.10, 1.0], got {}", self.cpu_target_pct),
            });
        }
        Ok(())
    }
}

/// Safe concurrent agent slot counts computed from live telemetry and policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RecommendedSlots {
    pub light_io: usize,
    pub medium_dev: usize,
    pub heavy_build: usize,
    pub heavy_lto_release: usize,
    pub max_total_agents: usize,
}

/// Recommended environment caps to prevent child-process OOM and CPU thrashing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RecommendedEnv {
    #[serde(rename = "CARGO_BUILD_JOBS")]
    pub cargo_build_jobs: String,
    #[serde(rename = "NODE_OPTIONS")]
    pub node_options: String,
    #[serde(rename = "RAYON_NUM_THREADS")]
    pub rayon_num_threads: String,
}

/// Result of `compute_concurrency_slots`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AdmissionDecision {
    pub pressure: PressureLevel,
    pub usable_cpus: f64,
    pub usable_ram_mb: u64,
    pub reserved_ram_mb: u64,
    pub recommended_slots: RecommendedSlots,
    pub recommended_env: RecommendedEnv,
}

/// Unified host telemetry + admission report returned by HTTP `/api/v1/system/resources` and CLI `doctor`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct HostResourcesReport {
    pub logical_cpus: usize,
    pub physical_cpus: usize,
    pub total_ram_mb: u64,
    pub available_ram_mb: u64,
    pub ram_used_pct: f64,
    pub load_avg_1m: Option<f64>,
    #[serde(default)]
    pub commit_limit_mb: Option<u64>,
    #[serde(default)]
    pub commit_available_mb: Option<u64>,
    #[serde(default)]
    pub cpu_usage_pct: Option<f64>,
    pub recommended_slots: RecommendedSlots,
    pub recommended_env: RecommendedEnv,
    pub pressure: PressureLevel,
}

impl HostResourcesReport {
    pub fn from_host_and_admission(host: &HostResources, admission: &AdmissionDecision) -> Self {
        Self {
            logical_cpus: host.logical_cpus,
            physical_cpus: host.physical_cpus,
            total_ram_mb: host.total_ram_mb,
            available_ram_mb: host.available_ram_mb,
            ram_used_pct: host.ram_used_pct,
            load_avg_1m: host.load_avg_1m,
            commit_limit_mb: host.commit_limit_mb,
            commit_available_mb: host.commit_available_mb,
            cpu_usage_pct: host.cpu_usage_pct,
            recommended_slots: admission.recommended_slots,
            recommended_env: admission.recommended_env.clone(),
            pressure: admission.pressure,
        }
    }
}

fn default_est_duration_secs() -> f64 {
    60.0
}

/// Task input for multi-dimensional CPU+RAM DAG wave planning.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ScheduledTaskSpec {
    pub task_id: String,
    pub tier: WorkloadTier,
    #[serde(default = "default_est_duration_secs")]
    pub est_duration_secs: f64,
    #[serde(default)]
    pub depends_on: Vec<String>,
}

/// Single task scheduled inside a dispatch wave.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ScheduledTaskAssignment {
    pub task_id: String,
    pub tier: WorkloadTier,
    pub cpu_cost: f64,
    pub ram_cost_mb: u64,
    pub est_duration_secs: f64,
    pub slack_secs: f64,
    pub is_critical: bool,
    pub depends_on: Vec<String>,
}

/// A safe concurrent wave whose tasks satisfy DAG dependencies and resource budgets.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DispatchWave {
    pub wave_index: usize,
    pub tasks: Vec<ScheduledTaskAssignment>,
    pub total_cpu_cost: f64,
    pub total_ram_mb: u64,
    pub est_duration_secs: f64,
    pub has_exclusive_task: bool,
}

/// Full dispatch plan produced by `plan_dispatch_waves`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ResourceWavePlan {
    pub pressure: PressureLevel,
    pub usable_cpus: f64,
    pub usable_ram_mb: u64,
    pub recommended_slots: RecommendedSlots,
    pub recommended_env: RecommendedEnv,
    pub cpm_makespan_secs: f64,
    pub estimated_wave_makespan_secs: f64,
    pub waves: Vec<DispatchWave>,
    pub warnings: Vec<String>,
}

/// Classify current host pressure from RAM usage, absolute free RAM, commit headroom,
/// sampled CPU usage, and Unix 1m load average.
///
/// CPU usage alone never exceeds `High`: a short saturated sample should stop new
/// builds, not stop all dispatch.
pub fn classify_pressure(host: &HostResources) -> PressureLevel {
    let cpu_load_ratio = host
        .load_avg_1m
        .map(|l| l / host.physical_cpus.max(1) as f64)
        .unwrap_or(0.0);
    let commit_available_mb = host.commit_available_mb.unwrap_or(u64::MAX);
    let cpu_usage_pct = host.cpu_usage_pct.unwrap_or(0.0);

    if host.ram_used_pct >= 90.0
        || host.available_ram_mb < 1024
        || commit_available_mb < 1024
        || cpu_load_ratio >= 1.25
    {
        PressureLevel::Critical
    } else if host.ram_used_pct >= 80.0
        || host.available_ram_mb < 2048
        || commit_available_mb < 2048
        || cpu_load_ratio >= 0.90
        || cpu_usage_pct >= 90.0
    {
        PressureLevel::High
    } else if host.ram_used_pct >= 60.0 || cpu_load_ratio >= 0.55 || cpu_usage_pct >= 55.0 {
        PressureLevel::Normal
    } else {
        PressureLevel::Low
    }
}

/// Compute dynamic concurrency slots and safe environment limits under `policy`.
pub fn compute_concurrency_slots(
    host: &HostResources,
    policy: &GovernorPolicy,
) -> AdmissionDecision {
    let effective_policy = if policy.validate().is_ok() {
        policy.clone()
    } else {
        GovernorPolicy::default()
    };
    let pressure = classify_pressure(host);

    let reserve_from_pct = ((host.total_ram_mb as f64) * effective_policy.ram_reserve_pct).ceil() as u64;
    let reserved_ram_mb = reserve_from_pct.max(effective_policy.min_free_ram_mb);
    // Allocations fail when commit runs out, even with physical RAM still free,
    // so the memory budget is whichever of the two is tighter.
    let commit_headroom_mb = host.commit_available_mb.map_or(u64::MAX, |available| {
        available.saturating_sub(effective_policy.min_free_ram_mb)
    });
    let usable_ram_mb = host
        .available_ram_mb
        .saturating_sub(reserved_ram_mb)
        .min(commit_headroom_mb);

    let base_cpu_budget = (host.physical_cpus.max(1) as f64) * effective_policy.cpu_target_pct;
    // Load average and sampled usage both measure busy cores; take the larger one.
    let sampled_busy_cores =
        host.cpu_usage_pct.unwrap_or(0.0) / 100.0 * host.physical_cpus.max(1) as f64;
    let load_penalty = host.load_avg_1m.unwrap_or(0.0).max(sampled_busy_cores) * 0.5;
    let usable_cpus = (base_cpu_budget - load_penalty).max(0.25);

    let default_cap = (host.logical_cpus.max(1) * 2).clamp(2, 32);
    let total_cap = effective_policy
        .max_total_agents_cap
        .unwrap_or(default_cap)
        .max(1);

    let ram_slots = |cost_mb: u64| -> usize { (usable_ram_mb / cost_mb.max(1)) as usize };
    let cpu_slots = |cost_cpu: f64| -> usize {
        ((usable_cpus + FLOAT_EPS) / cost_cpu.max(0.01)).floor() as usize
    };

    let (light_io, medium_dev, heavy_build, heavy_lto_release) = match pressure {
        PressureLevel::Critical => {
            (1usize.min(total_cap), 0, 0, 0)
        }
        PressureLevel::High => {
            // I/O-bound LLM agents scale with usable RAM instead of transient CPU spikes.
            let light = ram_slots(WorkloadTier::LightIo.ram_cost_mb()).clamp(1, total_cap);
            let medium = cpu_slots(WorkloadTier::MediumDev.cpu_cost())
                .min(ram_slots(WorkloadTier::MediumDev.ram_cost_mb()))
                .min(1)
                .min(light);
            (light, medium, 0, 0)
        }
        PressureLevel::Normal | PressureLevel::Low => {
            // Decouple I/O-bound LLM workers from local CPU budgets; keep heavy work CPU+RAM gated.
            let light = ram_slots(WorkloadTier::LightIo.ram_cost_mb()).clamp(1, total_cap);
            let medium = cpu_slots(WorkloadTier::MediumDev.cpu_cost())
                .min(ram_slots(WorkloadTier::MediumDev.ram_cost_mb()))
                .min(light);
            let heavy_raw = cpu_slots(WorkloadTier::HeavyBuild.cpu_cost())
                .min(ram_slots(WorkloadTier::HeavyBuild.ram_cost_mb()))
                .min(effective_policy.max_heavy_build_cap)
                .min(total_cap);
            let heavy = if pressure == PressureLevel::Normal {
                heavy_raw.min(2)
            } else {
                heavy_raw
            };
            let lto = if usable_ram_mb >= WorkloadTier::HeavyLtoRelease.ram_cost_mb()
                && usable_cpus + FLOAT_EPS >= 1.5
            {
                1
            } else {
                0
            };
            (light, medium, heavy, lto)
        }
    };

    let max_total_agents = light_io.max(1).min(total_cap);
    let recommended_slots = RecommendedSlots {
        light_io: light_io.min(max_total_agents),
        medium_dev: medium_dev.min(max_total_agents),
        heavy_build: heavy_build.min(max_total_agents),
        heavy_lto_release: heavy_lto_release.min(max_total_agents),
        max_total_agents,
    };

    let build_jobs = match pressure {
        PressureLevel::Critical | PressureLevel::High => 1,
        PressureLevel::Normal | PressureLevel::Low => {
            let divisor = recommended_slots.heavy_build.max(1) as f64;
            let raw = if recommended_slots.heavy_build <= 1 {
                ((host.physical_cpus.max(1) as f64) * 0.5).floor() as usize
            } else {
                (usable_cpus / divisor).floor() as usize
            };
            raw.clamp(1, 4)
        }
    };

    let node_heap_mb = if pressure == PressureLevel::Critical || usable_ram_mb < 1536 {
        512
    } else if pressure == PressureLevel::High || usable_ram_mb < 3072 {
        768
    } else if usable_ram_mb < 8192 {
        1024
    } else if usable_ram_mb < 16384 {
        1536
    } else {
        2048
    };

    let recommended_env = RecommendedEnv {
        cargo_build_jobs: build_jobs.to_string(),
        node_options: format!("--max-old-space-size={node_heap_mb}"),
        rayon_num_threads: build_jobs.to_string(),
    };

    AdmissionDecision {
        pressure,
        usable_cpus: (usable_cpus * 100.0).round() / 100.0,
        usable_ram_mb,
        reserved_ram_mb,
        recommended_slots,
        recommended_env,
    }
}

/// Probe live host resources and produce the unified `HostResourcesReport`.
pub fn probe_host_resources_report() -> HostResourcesReport {
    let host = probe_host_resources();
    let admission = compute_concurrency_slots(&host, &GovernorPolicy::default());
    HostResourcesReport::from_host_and_admission(&host, &admission)
}

/// Order tasks by DAG dependencies + CPM criticality and pack them into safe concurrent waves.
pub fn plan_dispatch_waves(
    host: &HostResources,
    policy: &GovernorPolicy,
    tasks: &[ScheduledTaskSpec],
) -> Result<ResourceWavePlan, ResourceGovernorError> {
    policy.validate()?;
    let admission = compute_concurrency_slots(host, policy);

    if tasks.is_empty() {
        return Ok(ResourceWavePlan {
            pressure: admission.pressure,
            usable_cpus: admission.usable_cpus,
            usable_ram_mb: admission.usable_ram_mb,
            recommended_slots: admission.recommended_slots,
            recommended_env: admission.recommended_env,
            cpm_makespan_secs: 0.0,
            estimated_wave_makespan_secs: 0.0,
            waves: Vec::new(),
            warnings: Vec::new(),
        });
    }

    let cpm_inputs: Vec<CpmTask> = tasks
        .iter()
        .map(|t| CpmTask {
            task_id: t.task_id.clone(),
            duration: t.est_duration_secs,
            depends_on: t.depends_on.clone(),
        })
        .collect();
    let cpm = compute_cpm_schedule(&cpm_inputs)?;

    let task_map: HashMap<&str, &ScheduledTaskSpec> =
        tasks.iter().map(|t| (t.task_id.as_str(), t)).collect();
    let cpm_map: HashMap<&str, (f64, bool)> = cpm
        .nodes
        .iter()
        .map(|n| (n.task_id.as_str(), (n.slack, n.is_critical)))
        .collect();

    let mut remaining: HashSet<&str> = tasks.iter().map(|t| t.task_id.as_str()).collect();
    let mut completed: HashSet<&str> = HashSet::new();
    let mut waves = Vec::new();
    let mut warnings = Vec::new();
    let mut estimated_wave_makespan_secs = 0.0_f64;

    let cpu_cap = admission.usable_cpus.max(0.25);
    let ram_cap = admission.usable_ram_mb;
    let slots = admission.recommended_slots;

    while !remaining.is_empty() {
        let mut ready: Vec<&ScheduledTaskSpec> = remaining
            .iter()
            .copied()
            .map(|id| task_map[id])
            .filter(|t| t.depends_on.iter().all(|dep| completed.contains(dep.as_str())))
            .collect();

        ready.sort_by(|a, b| {
            let (slack_a, crit_a) = cpm_map[a.task_id.as_str()];
            let (slack_b, crit_b) = cpm_map[b.task_id.as_str()];
            crit_b
                .cmp(&crit_a)
                .then_with(|| slack_a.total_cmp(&slack_b))
                .then_with(|| b.tier.packing_rank().cmp(&a.tier.packing_rank()))
                .then_with(|| b.est_duration_secs.total_cmp(&a.est_duration_secs))
                .then_with(|| a.task_id.cmp(&b.task_id))
        });

        if ready.is_empty() {
            return Err(ResourceGovernorError::DagError(
                "no ready task found while unscheduled tasks remain".to_string(),
            ));
        }

        let mut chosen: Vec<&ScheduledTaskSpec> = Vec::new();
        let mut wave_cpu = 0.0_f64;
        let mut wave_ram = 0_u64;
        let mut wave_heavy = 0_usize;
        let mut wave_medium = 0_usize;
        let mut wave_light = 0_usize;
        let mut exclusive_wave = false;
        let mut solo_constrained_wave = false;

        for candidate in ready {
            if exclusive_wave || solo_constrained_wave {
                break;
            }
            let tier = candidate.tier;
            let cpu_cost = if tier.is_exclusive() {
                cpu_cap
            } else {
                tier.cpu_cost()
            };
            let ram_cost = tier.ram_cost_mb();

            if chosen.is_empty() {
                chosen.push(candidate);
                wave_cpu = cpu_cost;
                wave_ram = ram_cost;
                match tier {
                    WorkloadTier::LightIo => wave_light += 1,
                    WorkloadTier::MediumDev => wave_medium += 1,
                    WorkloadTier::HeavyBuild => wave_heavy += 1,
                    WorkloadTier::HeavyLtoRelease => exclusive_wave = true,
                }

                let tier_slot_zero = match tier {
                    WorkloadTier::LightIo => slots.light_io == 0,
                    WorkloadTier::MediumDev => slots.medium_dev == 0,
                    WorkloadTier::HeavyBuild => slots.heavy_build == 0,
                    WorkloadTier::HeavyLtoRelease => slots.heavy_lto_release == 0,
                };
                if tier_slot_zero || cpu_cost > cpu_cap + FLOAT_EPS || ram_cost > ram_cap {
                    solo_constrained_wave = true;
                    warnings.push(format!(
                        "Task '{}' (tier '{}') exceeds current host headroom (pressure='{}', usable_cpus={:.2}, usable_ram_mb={}); scheduled solo in wave {}.",
                        candidate.task_id,
                        tier.as_str(),
                        admission.pressure.as_str(),
                        cpu_cap,
                        ram_cap,
                        waves.len() + 1,
                    ));
                }
                continue;
            }

            if tier.is_exclusive() {
                continue;
            }
            if chosen.len() >= slots.max_total_agents {
                break;
            }
            if wave_cpu + cpu_cost > cpu_cap + FLOAT_EPS {
                continue;
            }
            if wave_ram.saturating_add(ram_cost) > ram_cap {
                continue;
            }
            let tier_allowed = match tier {
                WorkloadTier::LightIo => wave_light < slots.light_io,
                WorkloadTier::MediumDev => wave_medium < slots.medium_dev,
                WorkloadTier::HeavyBuild => wave_heavy < slots.heavy_build,
                WorkloadTier::HeavyLtoRelease => false,
            };
            if !tier_allowed {
                continue;
            }

            chosen.push(candidate);
            wave_cpu += cpu_cost;
            wave_ram = wave_ram.saturating_add(ram_cost);
            match tier {
                WorkloadTier::LightIo => wave_light += 1,
                WorkloadTier::MediumDev => wave_medium += 1,
                WorkloadTier::HeavyBuild => wave_heavy += 1,
                WorkloadTier::HeavyLtoRelease => {}
            }
        }

        let mut assignments = Vec::with_capacity(chosen.len());
        let mut wave_duration = 0.0_f64;
        for spec in chosen {
            let (slack_secs, is_critical) = cpm_map[spec.task_id.as_str()];
            let cpu_cost = if spec.tier.is_exclusive() {
                cpu_cap
            } else {
                spec.tier.cpu_cost()
            };
            wave_duration = wave_duration.max(spec.est_duration_secs);
            assignments.push(ScheduledTaskAssignment {
                task_id: spec.task_id.clone(),
                tier: spec.tier,
                cpu_cost: (cpu_cost * 100.0).round() / 100.0,
                ram_cost_mb: spec.tier.ram_cost_mb(),
                est_duration_secs: spec.est_duration_secs,
                slack_secs,
                is_critical,
                depends_on: spec.depends_on.clone(),
            });
            remaining.remove(spec.task_id.as_str());
            completed.insert(spec.task_id.as_str());
        }

        // Keep wave task ordering deterministic: heaviest first, then task_id ascending.
        assignments.sort_by(|a, b| {
            b.tier
                .packing_rank()
                .cmp(&a.tier.packing_rank())
                .then_with(|| match b.is_critical.cmp(&a.is_critical) {
                    Ordering::Equal => a.task_id.cmp(&b.task_id),
                    other => other,
                })
        });

        estimated_wave_makespan_secs += wave_duration;
        waves.push(DispatchWave {
            wave_index: waves.len() + 1,
            tasks: assignments,
            total_cpu_cost: (wave_cpu * 100.0).round() / 100.0,
            total_ram_mb: wave_ram,
            est_duration_secs: wave_duration,
            has_exclusive_task: exclusive_wave,
        });
    }

    let mut recommended_env = admission.recommended_env;
    if matches!(admission.pressure, PressureLevel::Low | PressureLevel::Normal) {
        let solo_jobs = (host.physical_cpus / 2).clamp(1, 4);
        let build_jobs = waves.iter().filter_map(|wave| {
            let build_count = wave.tasks.iter().filter(|task| {
                matches!(task.tier, WorkloadTier::HeavyBuild | WorkloadTier::HeavyLtoRelease)
            }).count();
            if build_count == 0 {
                return None;
            }
            let other_cpu: f64 = wave.tasks.iter().filter(|task| {
                matches!(task.tier, WorkloadTier::LightIo | WorkloadTier::MediumDev)
            }).map(|task| task.cpu_cost).sum();
            let jobs = ((cpu_cap - other_cpu + FLOAT_EPS) / build_count as f64).floor() as usize;
            Some(jobs.clamp(1, solo_jobs))
        }).min();
        if let Some(jobs) = build_jobs {
            recommended_env.cargo_build_jobs = jobs.to_string();
            recommended_env.rayon_num_threads = jobs.to_string();
        }
    }

    Ok(ResourceWavePlan {
        pressure: admission.pressure,
        usable_cpus: admission.usable_cpus,
        usable_ram_mb: admission.usable_ram_mb,
        recommended_slots: admission.recommended_slots,
        recommended_env,
        cpm_makespan_secs: cpm.makespan,
        estimated_wave_makespan_secs,
        waves,
        warnings,
    })
}

/// Infer a `WorkloadTier` from task title/description/verification command and optional metadata.
pub fn infer_workload_tier(
    title: &str,
    description: &str,
    verification_cmd: Option<&str>,
    metadata: &serde_json::Value,
) -> WorkloadTier {
    if let Some(raw) = metadata
        .get("workload_tier")
        .or_else(|| metadata.get("tier"))
        .and_then(|v| v.as_str())
        && let Some(parsed) = WorkloadTier::parse(raw)
    {
        return parsed;
    }

    let mut haystack = String::with_capacity(title.len() + description.len() + 64);
    haystack.push_str(title);
    haystack.push(' ');
    haystack.push_str(description);
    if let Some(cmd) = verification_cmd {
        haystack.push(' ');
        haystack.push_str(cmd);
    }
    let lower = haystack.to_ascii_lowercase();

    if lower.contains("cargo build --release")
        || lower.contains("lto")
        || lower.contains("release build")
    {
        WorkloadTier::HeavyLtoRelease
    } else if lower.contains("cargo test")
        || lower.contains("cargo clippy")
        || lower.contains("vite build")
        || lower.contains("pnpm run build")
        || lower.contains("e2e")
        || lower.contains("playwright")
    {
        WorkloadTier::HeavyBuild
    } else if lower.contains("research")
        || lower.contains("docs")
        || lower.contains("spec")
        || lower.contains("review")
        || lower.contains("critique")
        || lower.contains("design")
        || lower.contains("audit")
        || lower.contains("skill")
    {
        WorkloadTier::LightIo
    } else {
        WorkloadTier::MediumDev
    }
}

/// Probe live host CPU, RAM, commit headroom, CPU usage, and load average using
/// OS-native zero-dependency calls.
///
/// On Windows this blocks for `CPU_SAMPLE_INTERVAL` to sample CPU usage.
pub fn probe_host_resources() -> HostResources {
    let logical_cpus = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1);

    let (physical_cpus, total_ram_mb, available_ram_mb, load_avg_1m) =
        probe_platform(logical_cpus);

    let host = HostResources::from_raw(
        logical_cpus,
        physical_cpus,
        total_ram_mb,
        available_ram_mb,
        load_avg_1m,
    );

    #[cfg(target_os = "windows")]
    let host = with_windows_telemetry(host);

    host
}

#[cfg(target_os = "windows")]
const CPU_SAMPLE_INTERVAL: std::time::Duration = std::time::Duration::from_millis(250);

/// Cumulative `(idle, kernel, user)` system times; kernel time includes idle.
#[cfg(any(target_os = "windows", test))]
type SystemTimes = (u64, u64, u64);

#[cfg(any(target_os = "windows", test))]
fn cpu_usage_from_times(before: SystemTimes, after: SystemTimes) -> Option<f64> {
    let idle = after.0.checked_sub(before.0)?;
    let kernel = after.1.checked_sub(before.1)?;
    let user = after.2.checked_sub(before.2)?;
    let total = kernel.checked_add(user).filter(|&total| total > 0)?;
    Some(total.saturating_sub(idle) as f64 / total as f64 * 100.0)
}

#[cfg(target_os = "windows")]
#[repr(C)]
#[derive(Default)]
struct MemoryStatusEx {
    dw_length: u32,
    dw_memory_load: u32,
    ull_total_phys: u64,
    ull_avail_phys: u64,
    ull_total_page_file: u64,
    ull_avail_page_file: u64,
    ull_total_virtual: u64,
    ull_avail_virtual: u64,
    ull_avail_extended_virtual: u64,
}

#[cfg(target_os = "windows")]
fn windows_memory_status() -> Option<MemoryStatusEx> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GlobalMemoryStatusEx(lp_buffer: *mut MemoryStatusEx) -> i32;
    }

    let mut mem = MemoryStatusEx {
        dw_length: std::mem::size_of::<MemoryStatusEx>() as u32,
        ..Default::default()
    };
    // SAFETY: `mem` is properly initialized with exact struct size `dw_length`.
    let ok = unsafe { GlobalMemoryStatusEx(&mut mem) } != 0;
    ok.then_some(mem)
}

#[cfg(target_os = "windows")]
fn windows_system_times() -> Option<SystemTimes> {
    #[repr(C)]
    #[derive(Default)]
    struct FileTime {
        low: u32,
        high: u32,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetSystemTimes(idle: *mut FileTime, kernel: *mut FileTime, user: *mut FileTime) -> i32;
    }

    let (mut idle, mut kernel, mut user) =
        (FileTime::default(), FileTime::default(), FileTime::default());
    // SAFETY: all three pointers refer to live, writable `FILETIME`-layout structs.
    let ok = unsafe { GetSystemTimes(&mut idle, &mut kernel, &mut user) } != 0;
    let ticks = |t: FileTime| (u64::from(t.high) << 32) | u64::from(t.low);
    ok.then(|| (ticks(idle), ticks(kernel), ticks(user)))
}

/// Add commit headroom and a short CPU usage sample; failed calls leave `None`.
#[cfg(target_os = "windows")]
fn with_windows_telemetry(mut host: HostResources) -> HostResources {
    const MIB: u64 = 1024 * 1024;

    let before = windows_system_times();
    std::thread::sleep(CPU_SAMPLE_INTERVAL);
    if let Some(pct) = before
        .zip(windows_system_times())
        .and_then(|(before, after)| cpu_usage_from_times(before, after))
    {
        host = host.with_cpu_usage_pct(pct);
    }

    // The "page file" fields are the system commit limit and what is left of it.
    if let Some(mem) = windows_memory_status().filter(|mem| mem.ull_total_page_file > 0) {
        host = host.with_commit_mb(
            mem.ull_total_page_file / MIB,
            mem.ull_avail_page_file / MIB,
        );
    }
    host
}

#[cfg(target_os = "windows")]
fn probe_platform(logical_cpus: usize) -> (usize, u64, u64, Option<f64>) {
    const RELATION_PROCESSOR_CORE: i32 = 0;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct SystemLogicalProcessorInformation {
        processor_mask: usize,
        relationship: i32,
        reserved: [u64; 2],
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetLogicalProcessorInformation(buffer: *mut u8, returned_length: *mut u32) -> i32;
    }

    let (total_mb, avail_mb) = match windows_memory_status() {
        Some(mem) if mem.ull_total_phys > 0 => (
            mem.ull_total_phys / (1024 * 1024),
            mem.ull_avail_phys / (1024 * 1024),
        ),
        _ => (8192, 4096),
    };

    let mut physical_cpus = (logical_cpus / 2).max(1);
    let mut returned_len: u32 = 0;
    // SAFETY: Null buffer queries the required byte length cleanly without writes.
    unsafe {
        let _ = GetLogicalProcessorInformation(std::ptr::null_mut(), &mut returned_len);
    }
    let elem_size = std::mem::size_of::<SystemLogicalProcessorInformation>();
    if returned_len > 0 && elem_size > 0 {
        let cap = (returned_len as usize).div_ceil(elem_size);
        let mut buf: Vec<SystemLogicalProcessorInformation> = vec![
            SystemLogicalProcessorInformation {
                processor_mask: 0,
                relationship: -1,
                reserved: [0, 0],
            };
            cap
        ];
        let mut byte_len = (cap * elem_size) as u32;
        // SAFETY: `buf` is allocated with `byte_len` writable bytes matching the struct layout.
        let ok = unsafe {
            GetLogicalProcessorInformation(buf.as_mut_ptr().cast::<u8>(), &mut byte_len)
        } != 0;
        if ok {
            let count = (byte_len as usize) / elem_size;
            let cores = buf[..count]
                .iter()
                .filter(|info| info.relationship == RELATION_PROCESSOR_CORE)
                .count();
            if cores > 0 {
                physical_cpus = cores;
            }
        }
    }

    (physical_cpus, total_mb, avail_mb, None)
}

#[cfg(target_os = "linux")]
fn probe_platform(logical_cpus: usize) -> (usize, u64, u64, Option<f64>) {
    let (total_mb, avail_mb) = std::fs::read_to_string("/proc/meminfo")
        .ok()
        .map(|s| parse_proc_meminfo(&s))
        .unwrap_or((8192, 4096));

    let load_avg = std::fs::read_to_string("/proc/loadavg")
        .ok()
        .and_then(|s| parse_proc_loadavg(&s));

    let physical_cpus = std::fs::read_to_string("/proc/cpuinfo")
        .ok()
        .and_then(|s| parse_proc_cpuinfo_physical_cores(&s))
        .unwrap_or_else(|| (logical_cpus / 2).max(1));

    (physical_cpus, total_mb, avail_mb, load_avg)
}

#[cfg(target_os = "macos")]
fn probe_platform(logical_cpus: usize) -> (usize, u64, u64, Option<f64>) {
    fn sysctl_output(key: &str) -> Option<String> {
        let out = std::process::Command::new("sysctl")
            .args(["-n", key])
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        String::from_utf8(out.stdout).ok().map(|s| s.trim().to_string())
    }

    let physical_cpus = sysctl_output("hw.physicalcpu")
        .and_then(|s| s.parse::<usize>().ok())
        .filter(|&v| v > 0)
        .unwrap_or_else(|| (logical_cpus / 2).max(1));

    let total_mb = sysctl_output("hw.memsize")
        .and_then(|s| s.parse::<u64>().ok())
        .map(|bytes| bytes / (1024 * 1024))
        .unwrap_or(8192);

    // Conservative fallback on macOS without external vm_stat parsing.
    let available_mb = std::process::Command::new("vm_stat")
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .and_then(|text| parse_macos_vm_stat_available_mb(&text))
        .unwrap_or(total_mb / 2);

    let load_avg = sysctl_output("vm.loadavg").and_then(|s| parse_macos_loadavg(&s));

    (physical_cpus, total_mb, available_mb, load_avg)
}

#[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
fn probe_platform(logical_cpus: usize) -> (usize, u64, u64, Option<f64>) {
    ((logical_cpus / 2).max(1), 8192, 4096, None)
}

#[cfg(any(target_os = "linux", test))]
fn parse_proc_meminfo(contents: &str) -> (u64, u64) {
    let mut total_kb: Option<u64> = None;
    let mut avail_kb: Option<u64> = None;
    let mut free_kb: Option<u64> = None;
    let mut buffers_kb: u64 = 0;
    let mut cached_kb: u64 = 0;

    for line in contents.lines() {
        let mut parts = line.split_whitespace();
        let Some(key) = parts.next() else {
            continue;
        };
        let Some(val_str) = parts.next() else {
            continue;
        };
        let Ok(val) = val_str.parse::<u64>() else {
            continue;
        };
        match key {
            "MemTotal:" => total_kb = Some(val),
            "MemAvailable:" => avail_kb = Some(val),
            "MemFree:" => free_kb = Some(val),
            "Buffers:" => buffers_kb = val,
            "Cached:" => cached_kb = val,
            _ => {}
        }
    }

    let total_mb = total_kb.unwrap_or(8_388_608) / 1024;
    let effective_avail_kb = avail_kb
        .or_else(|| free_kb.map(|f| f.saturating_add(buffers_kb).saturating_add(cached_kb)))
        .unwrap_or(total_kb.unwrap_or(8_388_608) / 2);
    (total_mb, effective_avail_kb / 1024)
}

#[cfg(any(target_os = "linux", test))]
fn parse_proc_loadavg(contents: &str) -> Option<f64> {
    contents
        .split_whitespace()
        .next()
        .and_then(|s| s.parse::<f64>().ok())
        .filter(|v| v.is_finite() && *v >= 0.0)
}

#[cfg(any(target_os = "linux", test))]
fn parse_proc_cpuinfo_physical_cores(contents: &str) -> Option<usize> {
    let mut cores = HashSet::new();
    let mut phys_id: Option<u32> = None;
    let mut core_id: Option<u32> = None;

    for line in contents.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            if let (Some(p), Some(c)) = (phys_id.take(), core_id.take()) {
                cores.insert((p, c));
            } else {
                phys_id = None;
                core_id = None;
            }
            continue;
        }
        if let Some((k, v)) = trimmed.split_once(':') {
            match k.trim() {
                "physical id" => phys_id = v.trim().parse::<u32>().ok(),
                "core id" => core_id = v.trim().parse::<u32>().ok(),
                _ => {}
            }
        }
    }
    if let (Some(p), Some(c)) = (phys_id, core_id) {
        cores.insert((p, c));
    }

    if cores.is_empty() {
        None
    } else {
        Some(cores.len())
    }
}

#[cfg(any(target_os = "macos", test))]
fn parse_macos_loadavg(raw: &str) -> Option<f64> {
    raw.trim()
        .trim_matches(|c| c == '{' || c == '}')
        .split_whitespace()
        .next()
        .and_then(|s| s.parse::<f64>().ok())
        .filter(|v| v.is_finite() && *v >= 0.0)
}

#[cfg(any(target_os = "macos", test))]
fn parse_macos_vm_stat_available_mb(text: &str) -> Option<u64> {
    let mut page_size: u64 = 4096;
    let mut free_pages: u64 = 0;
    let mut inactive_pages: u64 = 0;
    let mut speculative_pages: u64 = 0;

    for line in text.lines() {
        if let Some(rest) = line.split("page size of ").nth(1)
            && let Some(num) = rest.split_whitespace().next()
            && let Ok(sz) = num.parse::<u64>()
        {
            page_size = sz;
            continue;
        }
        let Some((label, val_part)) = line.split_once(':') else {
            continue;
        };
        let digits: String = val_part.chars().filter(|c| c.is_ascii_digit()).collect();
        let Ok(pages) = digits.parse::<u64>() else {
            continue;
        };
        match label.trim() {
            "Pages free" => free_pages = pages,
            "Pages inactive" => inactive_pages = pages,
            "Pages speculative" => speculative_pages = pages,
            _ => {}
        }
    }

    let total_pages = free_pages
        .saturating_add(inactive_pages)
        .saturating_add(speculative_pages);
    if total_pages == 0 {
        None
    } else {
        Some(total_pages.saturating_mul(page_size) / (1024 * 1024))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pressure_levels_cover_low_normal_high_and_critical() {
        let policy = GovernorPolicy::default();

        // Low pressure: 4c/8t 16GB with 12GB free (25% used)
        let low = HostResources::from_raw(8, 4, 16_384, 12_288, Some(0.4));
        let d_low = compute_concurrency_slots(&low, &policy);
        assert_eq!(d_low.pressure, PressureLevel::Low);
        assert_eq!(d_low.recommended_slots.heavy_build, 2);
        assert_eq!(d_low.recommended_slots.heavy_lto_release, 1);
        assert_eq!(d_low.recommended_slots.medium_dev, 3);
        assert_eq!(d_low.recommended_slots.light_io, 16);
        assert_eq!(d_low.recommended_env.cargo_build_jobs, "1");
        assert_eq!(d_low.recommended_env.rayon_num_threads, "1");
        assert_eq!(d_low.recommended_env.node_options, "--max-old-space-size=1536");

        // Normal pressure: 4c/8t 16GB with 5.5GB free (~66% used)
        let normal = HostResources::from_raw(8, 4, 16_384, 5_632, Some(1.0));
        let d_norm = compute_concurrency_slots(&normal, &policy);
        assert_eq!(d_norm.pressure, PressureLevel::Normal);
        assert_eq!(d_norm.recommended_slots.heavy_build, 0);
        assert_eq!(d_norm.recommended_slots.heavy_lto_release, 0);
        assert!(d_norm.recommended_slots.medium_dev >= 1);
        assert!(d_norm.recommended_slots.light_io >= 4);

        // High pressure: 4c/8t 16GB with 2.4GB free (~85% used)
        let high = HostResources::from_raw(8, 4, 16_384, 2_458, Some(2.0));
        let d_high = compute_concurrency_slots(&high, &policy);
        assert_eq!(d_high.pressure, PressureLevel::High);
        assert_eq!(d_high.recommended_slots.heavy_build, 0);
        assert_eq!(d_high.recommended_slots.heavy_lto_release, 0);
        assert_eq!(d_high.recommended_env.cargo_build_jobs, "1");
        assert_eq!(d_high.recommended_env.node_options, "--max-old-space-size=512");

        // Critical pressure: 4c/8t 16GB with 800MB free (~95% used)
        let crit = HostResources::from_raw(8, 4, 16_384, 800, Some(6.0));
        let d_crit = compute_concurrency_slots(&crit, &policy);
        assert_eq!(d_crit.pressure, PressureLevel::Critical);
        assert_eq!(d_crit.recommended_slots.heavy_build, 0);
        assert_eq!(d_crit.recommended_slots.heavy_lto_release, 0);
        assert_eq!(d_crit.recommended_slots.medium_dev, 0);
        assert_eq!(d_crit.recommended_slots.light_io, 1);
        assert_eq!(d_crit.recommended_env.cargo_build_jobs, "1");
        assert_eq!(d_crit.recommended_env.rayon_num_threads, "1");
    }

    #[test]
    fn heavy_builds_share_a_wave_only_when_cpu_and_ram_allow_it() {
        let policy = GovernorPolicy::default();
        let tasks = vec![
            ScheduledTaskSpec {
                task_id: "build-a".into(),
                tier: WorkloadTier::HeavyBuild,
                est_duration_secs: 180.0,
                depends_on: vec![],
            },
            ScheduledTaskSpec {
                task_id: "build-b".into(),
                tier: WorkloadTier::HeavyBuild,
                est_duration_secs: 160.0,
                depends_on: vec![],
            },
            ScheduledTaskSpec {
                task_id: "docs-1".into(),
                tier: WorkloadTier::LightIo,
                est_duration_secs: 30.0,
                depends_on: vec![],
            },
            ScheduledTaskSpec {
                task_id: "review-2".into(),
                tier: WorkloadTier::LightIo,
                est_duration_secs: 40.0,
                depends_on: vec![],
            },
        ];

        // Reproduce the workstation benchmark with two independent heavy checks.
        let ample = HostResources::from_raw(8, 4, 32_563, 15_000, None);
        let parallel = plan_dispatch_waves(&ample, &policy, &tasks[..2]).unwrap();
        assert_eq!(parallel.recommended_slots.heavy_build, 2);
        assert_eq!(parallel.recommended_env.cargo_build_jobs, "1");
        assert_eq!(parallel.waves.len(), 1);
        assert_eq!(parallel.waves[0].tasks.len(), 2);
        assert!(parallel.waves[0].total_cpu_cost <= parallel.usable_cpus);
        assert_eq!(parallel.waves[0].total_ram_mb, 6_144);
        assert!(parallel.waves[0].total_ram_mb <= parallel.usable_ram_mb);
        assert!(parallel.warnings.is_empty());

        let solo = plan_dispatch_waves(&ample, &policy, &tasks[..1]).unwrap();
        assert_eq!(solo.recommended_slots.heavy_build, 2);
        assert_eq!(solo.recommended_env.cargo_build_jobs, "2");
        assert_eq!(solo.recommended_env.rayon_num_threads, "2");

        let memory_constrained = HostResources::from_raw(8, 4, 32_563, 11_000, None);
        let plan = plan_dispatch_waves(&memory_constrained, &policy, &tasks).unwrap();
        assert_eq!(plan.recommended_slots.heavy_build, 1);
        assert_eq!(plan.waves.len(), 2);

        let cpu_constrained = HostResources::from_raw(8, 4, 32_563, 15_000, Some(1.0));
        let cpu_limited = plan_dispatch_waves(&cpu_constrained, &policy, &tasks[..2]).unwrap();
        assert_eq!(cpu_limited.recommended_slots.heavy_build, 1);
        assert_eq!(cpu_limited.waves.len(), 2);
        assert!(cpu_limited.warnings.is_empty());

        for wave in &plan.waves {
            let heavy_count = wave
                .tasks
                .iter()
                .filter(|t| t.tier == WorkloadTier::HeavyBuild)
                .count();
            assert!(heavy_count <= 1);
            assert!(wave.total_cpu_cost <= plan.usable_cpus + FLOAT_EPS);
            assert!(wave.total_ram_mb <= plan.usable_ram_mb);
        }

        // Light I/O tasks backfill alongside the first heavy build.
        assert_eq!(plan.waves[0].tasks.len(), 3);
        assert_eq!(plan.waves[1].tasks.len(), 1);
        assert!(plan.warnings.is_empty());
    }

    #[test]
    fn dag_dependencies_and_exclusive_release_build_are_enforced() {
        let host = HostResources::from_raw(16, 8, 32_768, 24_576, Some(0.5));
        let policy = GovernorPolicy::default();
        let tasks = vec![
            ScheduledTaskSpec {
                task_id: "spec".into(),
                tier: WorkloadTier::LightIo,
                est_duration_secs: 30.0,
                depends_on: vec![],
            },
            ScheduledTaskSpec {
                task_id: "impl".into(),
                tier: WorkloadTier::MediumDev,
                est_duration_secs: 120.0,
                depends_on: vec!["spec".into()],
            },
            ScheduledTaskSpec {
                task_id: "test".into(),
                tier: WorkloadTier::HeavyBuild,
                est_duration_secs: 180.0,
                depends_on: vec!["impl".into()],
            },
            ScheduledTaskSpec {
                task_id: "side-doc".into(),
                tier: WorkloadTier::LightIo,
                est_duration_secs: 20.0,
                depends_on: vec!["spec".into()],
            },
            ScheduledTaskSpec {
                task_id: "release".into(),
                tier: WorkloadTier::HeavyLtoRelease,
                est_duration_secs: 300.0,
                depends_on: vec!["test".into(), "side-doc".into()],
            },
        ];

        let plan = plan_dispatch_waves(&host, &policy, &tasks).unwrap();
        let wave_of = |id: &str| -> usize {
            plan.waves
                .iter()
                .find(|w| w.tasks.iter().any(|t| t.task_id == id))
                .expect("task scheduled")
                .wave_index
        };

        assert!(wave_of("spec") < wave_of("impl"));
        assert!(wave_of("spec") < wave_of("side-doc"));
        assert!(wave_of("impl") < wave_of("test"));
        assert!(wave_of("test") < wave_of("release"));
        assert!(wave_of("side-doc") < wave_of("release"));

        let release_wave = plan
            .waves
            .iter()
            .find(|w| w.tasks.iter().any(|t| t.task_id == "release"))
            .unwrap();
        assert!(release_wave.has_exclusive_task);
        assert_eq!(release_wave.tasks.len(), 1);
    }

    #[test]
    fn critical_pressure_surfaces_solo_warning_without_deadlock() {
        let host = HostResources::from_raw(4, 2, 8_192, 600, Some(5.0));
        let policy = GovernorPolicy::default();
        let tasks = vec![ScheduledTaskSpec {
            task_id: "urgent-test".into(),
            tier: WorkloadTier::HeavyBuild,
            est_duration_secs: 90.0,
            depends_on: vec![],
        }];

        let plan = plan_dispatch_waves(&host, &policy, &tasks).unwrap();
        assert_eq!(plan.waves.len(), 1);
        assert_eq!(plan.waves[0].tasks.len(), 1);
        assert_eq!(plan.warnings.len(), 1);
        assert!(plan.warnings[0].contains("urgent-test"));
    }

    #[test]
    fn scheduler_rejects_cycles_and_unknown_dependencies() {
        let host = HostResources::from_raw(8, 4, 16_384, 12_288, None);
        let policy = GovernorPolicy::default();

        let cycle = vec![
            ScheduledTaskSpec {
                task_id: "a".into(),
                tier: WorkloadTier::LightIo,
                est_duration_secs: 10.0,
                depends_on: vec!["b".into()],
            },
            ScheduledTaskSpec {
                task_id: "b".into(),
                tier: WorkloadTier::LightIo,
                est_duration_secs: 10.0,
                depends_on: vec!["a".into()],
            },
        ];
        let err = plan_dispatch_waves(&host, &policy, &cycle).unwrap_err();
        assert!(matches!(err, ResourceGovernorError::DagError(_)));
        assert!(err.to_string().to_ascii_lowercase().contains("cycle"));

        let unknown = vec![ScheduledTaskSpec {
            task_id: "a".into(),
            tier: WorkloadTier::LightIo,
            est_duration_secs: 10.0,
            depends_on: vec!["missing".into()],
        }];
        let err2 = plan_dispatch_waves(&host, &policy, &unknown).unwrap_err();
        assert!(matches!(err2, ResourceGovernorError::DagError(_)));
        assert!(err2.to_string().contains("missing"));
    }

    /// 4c/8t, 16 GiB with 12 GiB physically free: `Low` pressure on RAM alone.
    fn roomy_host() -> HostResources {
        HostResources::from_raw(8, 4, 16_384, 12_288, None)
    }

    fn one_heavy_build() -> Vec<ScheduledTaskSpec> {
        vec![ScheduledTaskSpec {
            task_id: "build".into(),
            tier: WorkloadTier::HeavyBuild,
            est_duration_secs: 180.0,
            depends_on: vec![],
        }]
    }

    #[test]
    fn tight_commit_headroom_blocks_heavy_builds_despite_free_ram() {
        let policy = GovernorPolicy::default();
        // 3 GiB of commit left, minus the 1 GiB floor, cannot fit a 3 GiB build.
        let host = roomy_host().with_commit_mb(24_576, 3_000);
        let decision = compute_concurrency_slots(&host, &policy);

        assert_eq!(decision.usable_ram_mb, 1_976);
        assert_eq!(decision.recommended_slots.heavy_build, 0);
        assert_eq!(decision.recommended_slots.heavy_lto_release, 0);

        let plan = plan_dispatch_waves(&host, &policy, &one_heavy_build()).unwrap();
        assert_eq!(plan.warnings.len(), 1);
    }

    #[test]
    fn exhausted_commit_raises_pressure() {
        let policy = GovernorPolicy::default();
        let pressure = |available| {
            compute_concurrency_slots(&roomy_host().with_commit_mb(24_576, available), &policy)
                .pressure
        };
        assert_eq!(pressure(800), PressureLevel::Critical);
        assert_eq!(pressure(1_800), PressureLevel::High);
        assert_eq!(pressure(20_000), PressureLevel::Low);
    }

    #[test]
    fn saturated_cpu_blocks_heavy_builds_without_load_average() {
        let policy = GovernorPolicy::default();
        let decision = compute_concurrency_slots(&roomy_host().with_cpu_usage_pct(95.0), &policy);

        assert_eq!(decision.pressure, PressureLevel::High);
        assert_eq!(decision.recommended_slots.heavy_build, 0);
        assert_eq!(decision.recommended_env.cargo_build_jobs, "1");
    }

    #[test]
    fn light_io_scales_beyond_physical_cpus_while_heavy_builds_stay_capped() {
        let policy = GovernorPolicy::default();
        // Workstation profile: 4p/8t, 32 GiB RAM (17.5 GiB free), ~47% busy CPU (usable_cpus ~2.26).
        let host = HostResources::from_raw(8, 4, 32_563, 17_537, None).with_cpu_usage_pct(47.0);
        let decision = compute_concurrency_slots(&host, &policy);

        assert_eq!(decision.pressure, PressureLevel::Low);
        assert_eq!(decision.recommended_slots.light_io, 16);
        assert_eq!(decision.recommended_slots.max_total_agents, 16);
        assert_eq!(decision.recommended_slots.medium_dev, 2);
        assert_eq!(decision.recommended_slots.heavy_build, 1);

        let light_tasks: Vec<ScheduledTaskSpec> = (0..16)
            .map(|i| ScheduledTaskSpec {
                task_id: format!("review-{i:02}"),
                tier: WorkloadTier::LightIo,
                est_duration_secs: 30.0,
                depends_on: vec![],
            })
            .collect();
        let light_plan = plan_dispatch_waves(&host, &policy, &light_tasks).unwrap();
        assert_eq!(light_plan.waves.len(), 1);
        assert_eq!(light_plan.waves[0].tasks.len(), 16);

        let mut mixed_tasks = vec![ScheduledTaskSpec {
            task_id: "build-main".into(),
            tier: WorkloadTier::HeavyBuild,
            est_duration_secs: 180.0,
            depends_on: vec![],
        }];
        for i in 0..8 {
            mixed_tasks.push(ScheduledTaskSpec {
                task_id: format!("audit-{i:02}"),
                tier: WorkloadTier::LightIo,
                est_duration_secs: 30.0,
                depends_on: vec![],
            });
        }
        let mixed_plan = plan_dispatch_waves(&host, &policy, &mixed_tasks).unwrap();
        assert_eq!(mixed_plan.waves.len(), 2);
        assert_eq!(mixed_plan.waves[0].tasks.len(), 8);
        assert_eq!(mixed_plan.waves[1].tasks.len(), 1);
    }

    #[test]
    fn busy_cpu_shrinks_heavy_build_slots() {
        let policy = GovernorPolicy::default();
        let idle = compute_concurrency_slots(&roomy_host().with_cpu_usage_pct(0.0), &policy);
        let busy = compute_concurrency_slots(&roomy_host().with_cpu_usage_pct(70.0), &policy);

        assert_eq!(idle.recommended_slots.heavy_build, 2);
        assert_eq!(busy.pressure, PressureLevel::Normal);
        assert_eq!(busy.usable_cpus, 1.8);
        assert_eq!(busy.recommended_slots.heavy_build, 1);
    }

    #[test]
    fn cpu_usage_is_derived_from_system_time_deltas() {
        // Kernel time includes idle: 1000 ticks elapsed, 250 of them idle.
        assert_eq!(
            cpu_usage_from_times((100, 200, 300), (350, 800, 700)),
            Some(75.0)
        );
        assert_eq!(cpu_usage_from_times((1, 2, 3), (1, 2, 3)), None);
        assert_eq!(cpu_usage_from_times((5, 5, 5), (1, 9, 9)), None);
    }

    #[test]
    fn report_exposes_new_telemetry_and_still_reads_old_payloads() {
        let host = roomy_host()
            .with_commit_mb(24_576, 20_000)
            .with_cpu_usage_pct(250.0);
        let admission = compute_concurrency_slots(&host, &GovernorPolicy::default());
        let report = HostResourcesReport::from_host_and_admission(&host, &admission);
        let mut json = serde_json::to_value(&report).unwrap();

        assert_eq!(json["commit_limit_mb"], 24_576);
        assert_eq!(json["commit_available_mb"], 20_000);
        assert_eq!(json["cpu_usage_pct"], 100.0);

        let object = json.as_object_mut().unwrap();
        for key in ["commit_limit_mb", "commit_available_mb", "cpu_usage_pct"] {
            object.remove(key);
        }
        let old: HostResourcesReport = serde_json::from_value(json).unwrap();
        assert_eq!(old.commit_available_mb, None);
    }

    #[test]
    fn unix_parsers_extract_expected_telemetry() {
        let meminfo = "\
MemTotal:       16384000 kB
MemFree:         2048000 kB
MemAvailable:   10240000 kB
Buffers:          512000 kB
Cached:          1024000 kB
";
        assert_eq!(parse_proc_meminfo(meminfo), (16_000, 10_000));
        assert_eq!(parse_proc_loadavg("1.42 0.85 0.60 2/412 12345"), Some(1.42));

        let cpuinfo = "\
processor\t: 0
physical id\t: 0
core id\t\t: 0

processor\t: 1
physical id\t: 0
core id\t\t: 0

processor\t: 2
physical id\t: 0
core id\t\t: 1
";
        assert_eq!(parse_proc_cpuinfo_physical_cores(cpuinfo), Some(2));
        assert_eq!(parse_macos_loadavg("{ 2.15 1.90 1.45 }"), Some(2.15));

        let vm_stat = "\
Mach Virtual Memory Statistics: (page size of 16384 bytes)
Pages free:                               10240.
Pages inactive:                           20480.
Pages speculative:                        10240.
";
        assert_eq!(parse_macos_vm_stat_available_mb(vm_stat), Some(640));
    }

    #[test]
    fn live_probe_host_resources_is_sane() {
        let host = probe_host_resources();
        assert!(host.logical_cpus >= 1);
        assert!(host.physical_cpus >= 1 && host.physical_cpus <= host.logical_cpus);
        assert!(host.total_ram_mb >= 512);
        assert!(host.available_ram_mb <= host.total_ram_mb);
        assert!((0.0..=100.0).contains(&host.ram_used_pct));
        if cfg!(target_os = "windows") {
            assert!(host.commit_available_mb.unwrap() <= host.commit_limit_mb.unwrap());
            assert!((0.0..=100.0).contains(&host.cpu_usage_pct.unwrap()));
        }

        let report = probe_host_resources_report();
        assert_eq!(report.logical_cpus, host.logical_cpus);
        assert!(report.recommended_slots.max_total_agents >= 1);
        assert!(report.recommended_slots.light_io >= 1);
        assert!(report.recommended_env.node_options.contains("--max-old-space-size="));
    }
}
