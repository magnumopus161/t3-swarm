//! Mathematical Swarm Optimizer Engine for `t3-swarm` (pure Rust, zero external math crates).
//!
//! Provides deterministic, zero-LLM primitives for:
//! - Deterministic SplitMix64 RNG with Box-Muller Normal, Marsaglia-Tsang Gamma, and Beta sampling.
//! - Bandits-with-Knapsacks (BwK) dual shadow-price router (`lambda`) with Thompson Sampling.
//! - Closed-form Bayesian Value-of-Information (VoI / EVSI) escalation gating.
//! - Submodular CELF lazy-greedy knapsack-constrained context compactor with zero-LLM query scoring.
//! - DAG Critical-Path Method (CPM) scheduler with deterministic topological sort and cycle extraction.
//! - Sparse communication graph filter (AgentPrune) and DyLAN backward importance scoring.

use std::cmp::{Ordering, Reverse};
use std::collections::{BinaryHeap, HashMap, HashSet, VecDeque};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::error::CoreError;

/// Tolerance for zero-slack critical node and tight edge comparisons in CPM.
pub const CPM_SLACK_TOL: f64 = 1e-9;

/// Tolerance for clamping negative floating-point dust in EVSI calculations to zero.
const EVSI_DUST_TOL: f64 = 1e-12;

/// Tolerance for utility comparisons when deciding knapsack fallback dominance.
const UTILITY_TIE_TOL: f64 = 1e-12;

/// Errors returned by swarm optimization primitives.
#[derive(Debug, Clone, PartialEq, Error)]
pub enum OptimizerError {
    #[error("Invalid parameter '{name}': {reason}")]
    InvalidParameter { name: &'static str, reason: String },

    #[error("Empty input for '{0}'")]
    EmptyInput(&'static str),

    #[error("Cycle detected in task DAG: {}", .cycle.join(" -> "))]
    CycleDetected { cycle: Vec<String> },

    #[error("No available arm to select")]
    NoAvailableArm,

    #[error("Dimension mismatch: {0}")]
    DimensionMismatch(String),

    #[error("Unknown task '{0}'")]
    UnknownTask(String),

    #[error("Duplicate task '{0}'")]
    DuplicateTask(String),
}

impl From<OptimizerError> for CoreError {
    fn from(err: OptimizerError) -> Self {
        match err {
            OptimizerError::CycleDetected { cycle } => Self::CycleDetected { cycle },
            other => Self::InvalidArgument(other.to_string()),
        }
    }
}

fn validate_unit_prob(name: &'static str, value: f64) -> Result<(), OptimizerError> {
    if !value.is_finite() || !(0.0..=1.0).contains(&value) {
        return Err(OptimizerError::InvalidParameter {
            name,
            reason: format!("must be finite and in [0, 1], got {value}"),
        });
    }
    Ok(())
}

fn validate_positive_finite(name: &'static str, value: f64) -> Result<(), OptimizerError> {
    if !value.is_finite() || value <= 0.0 {
        return Err(OptimizerError::InvalidParameter {
            name,
            reason: format!("must be finite and > 0, got {value}"),
        });
    }
    Ok(())
}

fn validate_non_negative_finite(name: &'static str, value: f64) -> Result<(), OptimizerError> {
    if !value.is_finite() || value < 0.0 {
        return Err(OptimizerError::InvalidParameter {
            name,
            reason: format!("must be finite and >= 0, got {value}"),
        });
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// 1. Deterministic SplitMix64 RNG & Distributions
// ---------------------------------------------------------------------------

/// Deterministic pseudo-random number generator backed by SplitMix64.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeterministicRng {
    state: u64,
}

impl DeterministicRng {
    /// Construct a new SplitMix64 generator seeded with `seed`.
    pub fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    /// Generate the next pseudorandom `u64` using SplitMix64.
    pub fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Generate a uniform `f64` strictly in `(0.0, 1.0)`.
    ///
    /// Uses the top 52 bits shifted by `+0.5`, mapping exactly into
    /// `[2^-53, 1.0 - 2^-53]` with uniform spacing `2^-52`.
    pub fn next_f64(&mut self) -> f64 {
        let bits = self.next_u64() >> 12;
        ((bits as f64) + 0.5) / ((1u64 << 52) as f64)
    }

    /// Sample from the standard normal distribution `N(0, 1)` via Box-Muller.
    pub fn sample_standard_normal(&mut self) -> f64 {
        let u1 = self.next_f64();
        let u2 = self.next_f64();
        (-2.0 * u1.ln()).sqrt() * (std::f64::consts::TAU * u2).cos()
    }

    /// Sample from `Gamma(shape, rate = 1.0)` using Marsaglia-Tsang (2000)
    /// with the Ahrens-Dieter boost when `0 < shape < 1`.
    pub fn sample_gamma(&mut self, shape: f64) -> Result<f64, OptimizerError> {
        validate_positive_finite("shape", shape)?;
        if shape >= 1.0 {
            Ok(self.sample_gamma_ge_one(shape))
        } else {
            let boosted = self.sample_gamma_ge_one(shape + 1.0);
            let u = self.next_f64();
            Ok(boosted * u.powf(1.0 / shape))
        }
    }

    fn sample_gamma_ge_one(&mut self, shape: f64) -> f64 {
        let d = shape - 1.0 / 3.0;
        let c = 1.0 / (9.0 * d).sqrt();
        loop {
            let x = self.sample_standard_normal();
            let v_root = 1.0 + c * x;
            if v_root <= 0.0 {
                continue;
            }
            let v = v_root * v_root * v_root;
            let u = self.next_f64();
            let x2 = x * x;
            if u < 1.0 - 0.0331 * x2 * x2 {
                return d * v;
            }
            if u.ln() < 0.5 * x2 + d * (1.0 - v + v.ln()) {
                return d * v;
            }
        }
    }

    fn sample_log_gamma(&mut self, shape: f64) -> f64 {
        if shape >= 1.0 {
            self.sample_gamma_ge_one(shape).ln()
        } else {
            let boosted = self.sample_gamma_ge_one(shape + 1.0);
            boosted.ln() + self.next_f64().ln() / shape
        }
    }

    /// Sample from `Beta(alpha, beta)` via independent Gamma variates.
    ///
    /// Uses log-space evaluation when either parameter is below `0.1` to prevent
    /// floating-point underflow without conditioning bias.
    pub fn sample_beta(&mut self, alpha: f64, beta: f64) -> Result<f64, OptimizerError> {
        validate_positive_finite("alpha", alpha)?;
        validate_positive_finite("beta", beta)?;

        if alpha < 0.1 || beta < 0.1 {
            let lx = self.sample_log_gamma(alpha);
            let ly = self.sample_log_gamma(beta);
            let diff = lx - ly;
            let p = if diff >= 0.0 {
                1.0 / (1.0 + (-diff).exp())
            } else {
                let z = diff.exp();
                z / (1.0 + z)
            };
            return Ok(p.clamp(0.0, 1.0));
        }

        let x = self.sample_gamma(alpha)?;
        let y = self.sample_gamma(beta)?;
        let sum = x + y;
        if sum.is_finite() && sum > 0.0 {
            Ok((x / sum).clamp(0.0, 1.0))
        } else {
            let total = alpha + beta;
            Ok((alpha / total).clamp(0.0, 1.0))
        }
    }
}

// ---------------------------------------------------------------------------
// 2. BwK Dual Shadow-Price Router + Thompson Sampling + VoI Escalation
// ---------------------------------------------------------------------------

/// Conjugate posterior distribution attached to a router arm's quality or cost metric.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ArmPosterior {
    Beta { alpha: f64, beta: f64 },
    Gaussian { mean: f64, variance: f64 },
}

impl ArmPosterior {
    /// Validate that posterior parameters are finite and within domain bounds.
    pub fn validate(&self) -> Result<(), OptimizerError> {
        match *self {
            Self::Beta { alpha, beta } => {
                validate_positive_finite("alpha", alpha)?;
                validate_positive_finite("beta", beta)?;
            }
            Self::Gaussian { mean, variance } => {
                if !mean.is_finite() {
                    return Err(OptimizerError::InvalidParameter {
                        name: "mean",
                        reason: format!("must be finite, got {mean}"),
                    });
                }
                validate_non_negative_finite("variance", variance)?;
            }
        }
        Ok(())
    }

    /// Expected value of the posterior distribution.
    pub fn posterior_mean(&self) -> f64 {
        match *self {
            Self::Beta { alpha, beta } => alpha / (alpha + beta),
            Self::Gaussian { mean, .. } => mean,
        }
    }

    /// Draw a single Thompson sample from the posterior.
    pub fn sample(&self, rng: &mut DeterministicRng) -> Result<f64, OptimizerError> {
        self.validate()?;
        match *self {
            Self::Beta { alpha, beta } => rng.sample_beta(alpha, beta),
            Self::Gaussian { mean, variance } => {
                if variance == 0.0 {
                    Ok(mean)
                } else {
                    Ok(mean + variance.sqrt() * rng.sample_standard_normal())
                }
            }
        }
    }

    /// Apply a conjugate Bernoulli update to a `Beta` posterior.
    pub fn update_beta(&mut self, success: bool) -> Result<(), OptimizerError> {
        self.validate()?;
        match self {
            Self::Beta { alpha, beta } => {
                if success {
                    *alpha += 1.0;
                } else {
                    *beta += 1.0;
                }
                Ok(())
            }
            Self::Gaussian { .. } => Err(OptimizerError::InvalidParameter {
                name: "posterior",
                reason: "expected beta posterior for update_beta".to_string(),
            }),
        }
    }

    /// Apply a conjugate Normal-Normal precision update to a `Gaussian` posterior.
    pub fn update_gaussian(
        &mut self,
        observed: f64,
        obs_variance: f64,
    ) -> Result<(), OptimizerError> {
        self.validate()?;
        if !observed.is_finite() {
            return Err(OptimizerError::InvalidParameter {
                name: "observed",
                reason: format!("must be finite, got {observed}"),
            });
        }
        validate_positive_finite("obs_variance", obs_variance)?;

        match self {
            Self::Gaussian { mean, variance } => {
                if *variance == 0.0 {
                    return Ok(());
                }
                let denom = *variance + obs_variance;
                let w_prior = obs_variance / denom;
                let w_obs = *variance / denom;
                *mean = w_prior * *mean + w_obs * observed;
                *variance *= w_prior;
                Ok(())
            }
            Self::Beta { .. } => Err(OptimizerError::InvalidParameter {
                name: "posterior",
                reason: "expected gaussian posterior for update_gaussian".to_string(),
            }),
        }
    }
}

/// Candidate provider/model arm managed by the BwK dual router.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RouterArm {
    pub arm_id: String,
    pub provider: String,
    pub model: String,
    pub profile_id: Option<String>,
    pub quality_posterior: ArmPosterior,
    pub cost_posterior: ArmPosterior,
    pub available: bool,
    pub pulls: u64,
}

/// Arm chosen by Thompson Sampling under the current dual shadow price.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SelectedArm {
    pub arm_index: usize,
    pub arm_id: String,
    pub sampled_quality: f64,
    pub sampled_cost: f64,
    pub score: f64,
}

/// Configuration for the Bandits-with-Knapsacks dual shadow-price controller.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BwkDualConfig {
    pub total_budget: f64,
    pub total_horizon: u64,
    pub step_size: f64,
    pub lambda_max: f64,
}

impl BwkDualConfig {
    /// Validate dual controller hyperparameters.
    pub fn validate(&self) -> Result<(), OptimizerError> {
        validate_positive_finite("total_budget", self.total_budget)?;
        if self.total_horizon == 0 {
            return Err(OptimizerError::InvalidParameter {
                name: "total_horizon",
                reason: "must be >= 1".to_string(),
            });
        }
        validate_positive_finite("step_size", self.step_size)?;
        validate_non_negative_finite("lambda_max", self.lambda_max)?;
        Ok(())
    }
}

/// Mutable state of the BwK projected dual-ascent router.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BwkRouterState {
    pub lambda: f64,
    pub spent_budget: f64,
    pub steps_elapsed: u64,
    pub config: BwkDualConfig,
}

impl BwkRouterState {
    /// Create a new router state starting at `lambda = 0.0` and `spent_budget = 0.0`.
    pub fn new(config: BwkDualConfig) -> Result<Self, OptimizerError> {
        config.validate()?;
        Ok(Self {
            lambda: 0.0,
            spent_budget: 0.0,
            steps_elapsed: 0,
            config,
        })
    }

    /// Remaining unspent budget, floored at `0.0`.
    pub fn remaining_budget(&self) -> f64 {
        (self.config.total_budget - self.spent_budget).max(0.0)
    }

    /// Target per-step spend rate `total_budget / total_horizon`.
    pub fn target_spend_rate(&self) -> f64 {
        self.config.total_budget / (self.config.total_horizon as f64)
    }

    /// Select the available arm maximizing `q_hat - lambda * max(c_hat, 0.0)`
    /// via Thompson Sampling, breaking exact score ties by ascending `arm_id`.
    pub fn select_arm(
        &self,
        arms: &[RouterArm],
        rng: &mut DeterministicRng,
    ) -> Result<SelectedArm, OptimizerError> {
        if arms.is_empty() {
            return Err(OptimizerError::EmptyInput("arms"));
        }
        validate_non_negative_finite("lambda", self.lambda)?;

        let mut best: Option<SelectedArm> = None;
        for (idx, arm) in arms.iter().enumerate() {
            if !arm.available {
                continue;
            }
            let sampled_quality = arm.quality_posterior.sample(rng)?;
            let sampled_cost = arm.cost_posterior.sample(rng)?.max(0.0);
            let score = sampled_quality - self.lambda * sampled_cost;
            if !score.is_finite() {
                return Err(OptimizerError::InvalidParameter {
                    name: "score",
                    reason: format!("non-finite score computed for arm '{}'", arm.arm_id),
                });
            }

            let is_better = match &best {
                None => true,
                Some(current) => {
                    score > current.score
                        || (score == current.score && arm.arm_id < current.arm_id)
                }
            };
            if is_better {
                best = Some(SelectedArm {
                    arm_index: idx,
                    arm_id: arm.arm_id.clone(),
                    sampled_quality,
                    sampled_cost,
                    score,
                });
            }
        }

        best.ok_or(OptimizerError::NoAvailableArm)
    }

    /// Advance spend accounting and perform the projected dual ascent update on `lambda`.
    ///
    /// Clamps `lambda` directly to `lambda_max` once `spent_budget >= total_budget`.
    pub fn update_dual(&mut self, realized_cost: f64) -> Result<f64, OptimizerError> {
        self.config.validate()?;
        validate_non_negative_finite("realized_cost", realized_cost)?;

        self.spent_budget += realized_cost;
        self.steps_elapsed = self.steps_elapsed.saturating_add(1);

        if self.spent_budget >= self.config.total_budget {
            self.lambda = self.config.lambda_max;
        } else {
            let target_rate = self.target_spend_rate();
            let updated = self.lambda + self.config.step_size * (realized_cost - target_rate);
            self.lambda = updated.clamp(0.0, self.config.lambda_max);
        }
        Ok(self.lambda)
    }
}

/// Inputs for closed-form Value-of-Information (VoI / EVSI) escalation gating.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct VoiEscalationInput {
    pub prior_prob_good: f64,
    pub signal_sensitivity: f64,
    pub signal_specificity: f64,
    pub loss_false_accept: f64,
    pub loss_false_reject: f64,
    pub escalation_cost: f64,
    pub shadow_price_lambda: f64,
}

/// Output of the Bayesian Value-of-Information escalation check.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct VoiDecision {
    pub baseline_expected_loss: f64,
    pub post_signal_expected_loss: f64,
    pub evsi: f64,
    pub effective_escalation_cost: f64,
    pub net_voi: f64,
    pub should_escalate: bool,
}

/// Compute exact closed-form Expected Value of Sample Information (EVSI) for a binary
/// verifier signal and decide whether escalation yields positive net value under `lambda`.
pub fn evaluate_voi_escalation(input: &VoiEscalationInput) -> Result<VoiDecision, OptimizerError> {
    validate_unit_prob("prior_prob_good", input.prior_prob_good)?;
    validate_unit_prob("signal_sensitivity", input.signal_sensitivity)?;
    validate_unit_prob("signal_specificity", input.signal_specificity)?;
    validate_non_negative_finite("loss_false_accept", input.loss_false_accept)?;
    validate_non_negative_finite("loss_false_reject", input.loss_false_reject)?;
    validate_non_negative_finite("escalation_cost", input.escalation_cost)?;
    validate_non_negative_finite("shadow_price_lambda", input.shadow_price_lambda)?;

    let p_good = input.prior_prob_good;
    let p_bad = 1.0 - p_good;
    let sens = input.signal_sensitivity;
    let spec = input.signal_specificity;
    let l_fa = input.loss_false_accept;
    let l_fr = input.loss_false_reject;

    let baseline_expected_loss = (p_bad * l_fa).min(p_good * l_fr);

    // Unnormalized joint probabilities avoid division by zero when P(signal) == 0.
    let p_good_pos = p_good * sens;
    let p_bad_pos = p_bad * (1.0 - spec);
    let risk_pos = (p_bad_pos * l_fa).min(p_good_pos * l_fr);

    let p_good_neg = p_good * (1.0 - sens);
    let p_bad_neg = p_bad * spec;
    let risk_neg = (p_bad_neg * l_fa).min(p_good_neg * l_fr);

    let post_signal_expected_loss = risk_pos + risk_neg;
    let raw_evsi = baseline_expected_loss - post_signal_expected_loss;
    let evsi = if (-EVSI_DUST_TOL..0.0).contains(&raw_evsi) {
        0.0
    } else {
        raw_evsi.max(0.0)
    };

    let effective_escalation_cost = input.shadow_price_lambda * input.escalation_cost;
    let net_voi = evsi - effective_escalation_cost;
    let should_escalate = net_voi > 0.0;

    Ok(VoiDecision {
        baseline_expected_loss,
        post_signal_expected_loss,
        evsi,
        effective_escalation_cost,
        net_voi,
        should_escalate,
    })
}

// ---------------------------------------------------------------------------
// 3. Submodular Lazy-Greedy Context Compactor (CELF / Knapsack-Constrained)
// ---------------------------------------------------------------------------

/// A single candidate context unit for token-budgeted submodular compaction.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ContextChunk {
    pub id: String,
    pub tokens: usize,
    pub relevance: f64,
    pub features: Vec<String>,
    pub pinned: bool,
}

/// Configuration for the monotone submodular utility function and token knapsack budget.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CompactionConfig {
    pub token_budget: usize,
    pub relevance_weight: f64,
    pub coverage_weight: f64,
    pub diversity_concave_power: f64,
}

impl CompactionConfig {
    /// Validate compaction weights, token budget, and concave diversity exponent.
    pub fn validate(&self) -> Result<(), OptimizerError> {
        validate_non_negative_finite("relevance_weight", self.relevance_weight)?;
        validate_non_negative_finite("coverage_weight", self.coverage_weight)?;
        if !self.diversity_concave_power.is_finite()
            || self.diversity_concave_power <= 0.0
            || self.diversity_concave_power > 1.0
        {
            return Err(OptimizerError::InvalidParameter {
                name: "diversity_concave_power",
                reason: format!(
                    "must be finite and in (0.0, 1.0], got {}",
                    self.diversity_concave_power
                ),
            });
        }
        Ok(())
    }
}

/// Output of `compact_context_lazy_greedy`.
///
/// `lazy_evaluations` and `naive_evaluations` measure the CELF marginal-density
/// pass against its naive greedy equivalent (`lazy_evaluations <= naive_evaluations`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CompactionResult {
    pub selected_ids: Vec<String>,
    pub total_tokens: usize,
    pub total_utility: f64,
    pub singleton_best_utility: f64,
    pub used_singleton_fallback: bool,
    pub lazy_evaluations: usize,
    pub naive_evaluations: usize,
}

#[derive(Debug, Clone)]
struct HeapEntry {
    score: f64,
    gain: f64,
    id: String,
    idx: usize,
    updated_step: usize,
}

impl PartialEq for HeapEntry {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for HeapEntry {}

impl PartialOrd for HeapEntry {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for HeapEntry {
    fn cmp(&self, other: &Self) -> Ordering {
        self.score
            .total_cmp(&other.score)
            .then_with(|| other.id.cmp(&self.id))
            .then_with(|| other.idx.cmp(&self.idx))
    }
}

struct PreparedChunk {
    id: String,
    tokens: usize,
    relevance: f64,
    feature_ids: Vec<usize>,
    pinned: bool,
}

fn marginal_gain(chunk: &PreparedChunk, counts: &[usize], config: &CompactionConfig) -> f64 {
    let mut gain = config.relevance_weight * chunk.relevance;
    if config.coverage_weight > 0.0 {
        let gamma = config.diversity_concave_power;
        let mut cov_gain = 0.0;
        for &fid in &chunk.feature_ids {
            let c = counts[fid];
            let prev = if c == 0 { 0.0 } else { (c as f64).powf(gamma) };
            let next = ((c + 1) as f64).powf(gamma);
            cov_gain += next - prev;
        }
        gain += config.coverage_weight * cov_gain;
    }
    gain
}

fn apply_chunk(chunk: &PreparedChunk, counts: &mut [usize]) {
    for &fid in &chunk.feature_ids {
        counts[fid] += 1;
    }
}

fn compute_total_utility(
    indices: &[usize],
    prepared: &[PreparedChunk],
    num_features: usize,
    config: &CompactionConfig,
) -> f64 {
    let mut rel_sum = 0.0;
    let mut counts = vec![0usize; num_features];
    for &idx in indices {
        let chunk = &prepared[idx];
        rel_sum += chunk.relevance;
        for &fid in &chunk.feature_ids {
            counts[fid] += 1;
        }
    }

    let mut utility = config.relevance_weight * rel_sum;
    if config.coverage_weight > 0.0 {
        let gamma = config.diversity_concave_power;
        let cov_sum: f64 = counts
            .iter()
            .filter(|&&c| c > 0)
            .map(|&c| (c as f64).powf(gamma))
            .sum();
        utility += config.coverage_weight * cov_sum;
    }
    utility
}

fn run_celf_pass(
    base_indices: &[usize],
    base_counts: &[usize],
    candidates: &[usize],
    remaining_budget: usize,
    prepared: &[PreparedChunk],
    config: &CompactionConfig,
    by_density: bool,
) -> (Vec<usize>, usize, usize) {
    let mut counts = base_counts.to_vec();
    let mut selected = base_indices.to_vec();
    let mut budget_left = remaining_budget;
    let mut lazy_evaluations = 0usize;
    let mut naive_evaluations = 0usize;

    let mut heap = BinaryHeap::new();
    for &idx in candidates {
        let chunk = &prepared[idx];
        if chunk.tokens > budget_left {
            continue;
        }
        let gain = marginal_gain(chunk, &counts, config);
        lazy_evaluations += 1;
        let score = if by_density {
            gain / (chunk.tokens as f64)
        } else {
            gain
        };
        heap.push(HeapEntry {
            score,
            gain,
            id: chunk.id.clone(),
            idx,
            updated_step: 0,
        });
    }

    let mut step = 0usize;
    let mut picked = HashSet::new();
    while !heap.is_empty() {
        let feasible_remaining = candidates
            .iter()
            .filter(|&&idx| !picked.contains(&idx) && prepared[idx].tokens <= budget_left)
            .count();
        if feasible_remaining == 0 {
            break;
        }
        naive_evaluations += feasible_remaining;

        let chosen = loop {
            let Some(mut entry) = heap.pop() else {
                break None;
            };
            let chunk = &prepared[entry.idx];
            if chunk.tokens > budget_left {
                continue;
            }
            if entry.updated_step == step {
                break Some(entry);
            }
            let gain = marginal_gain(chunk, &counts, config);
            lazy_evaluations += 1;
            entry.gain = gain;
            entry.score = if by_density {
                gain / (chunk.tokens as f64)
            } else {
                gain
            };
            entry.updated_step = step;
            heap.push(entry);
        };

        let Some(entry) = chosen else {
            break;
        };
        if entry.gain <= 0.0 {
            break;
        }
        let chunk = &prepared[entry.idx];
        picked.insert(entry.idx);
        selected.push(entry.idx);
        apply_chunk(chunk, &mut counts);
        budget_left -= chunk.tokens;
        step += 1;
    }

    (selected, lazy_evaluations, naive_evaluations)
}

/// Compact context chunks under a token budget using the monotone submodular utility
/// `f(S) = w_rel * sum_{i in S} r_i + w_cov * sum_g (count_S(g))^gamma`.
///
/// Features are deduplicated within each chunk so a chunk contributes at most `+1`
/// to any feature's coverage count. Zero-token unpinned chunks are included for free
/// after pinned chunks. Compares three feasible candidates:
/// 1. CELF lazy-greedy marginal density (`delta_f / tokens`),
/// 2. Best feasible singleton added to pinned + zero-token chunks,
/// 3. CELF lazy-greedy unit marginal gain (`delta_f`).
///
/// Returns the highest-utility feasible set, achieving `(1 - 1/e)` under uniform costs
/// and `(1/2)(1 - 1/e)` under arbitrary knapsack weights. Sets
/// `used_singleton_fallback = true` when the singleton candidate ties or beats the
/// unit-gain pass and strictly outperforms the density-greedy pass.
pub fn compact_context_lazy_greedy(
    chunks: &[ContextChunk],
    config: &CompactionConfig,
) -> Result<CompactionResult, OptimizerError> {
    config.validate()?;
    if chunks.is_empty() {
        return Ok(CompactionResult {
            selected_ids: Vec::new(),
            total_tokens: 0,
            total_utility: 0.0,
            singleton_best_utility: 0.0,
            used_singleton_fallback: false,
            lazy_evaluations: 0,
            naive_evaluations: 0,
        });
    }

    let mut feature_intern: HashMap<&str, usize> = HashMap::new();
    let mut prepared = Vec::with_capacity(chunks.len());
    for chunk in chunks {
        validate_non_negative_finite("relevance", chunk.relevance)?;
        let mut seen = HashSet::new();
        let mut feature_ids = Vec::new();
        for feat in &chunk.features {
            if seen.insert(feat.as_str()) {
                let next_id = feature_intern.len();
                let fid = *feature_intern.entry(feat.as_str()).or_insert(next_id);
                feature_ids.push(fid);
            }
        }
        prepared.push(PreparedChunk {
            id: chunk.id.clone(),
            tokens: chunk.tokens,
            relevance: chunk.relevance,
            feature_ids,
            pinned: chunk.pinned,
        });
    }

    let num_features = feature_intern.len();
    let mut base_indices = Vec::new();
    let mut base_counts = vec![0usize; num_features];
    let mut pinned_tokens = 0usize;

    for (idx, chunk) in prepared.iter().enumerate() {
        if chunk.pinned {
            pinned_tokens = pinned_tokens
                .checked_add(chunk.tokens)
                .ok_or_else(|| OptimizerError::InvalidParameter {
                    name: "token_budget",
                    reason: "pinned token sum overflowed usize".to_string(),
                })?;
            base_indices.push(idx);
            apply_chunk(chunk, &mut base_counts);
        }
    }

    if pinned_tokens > config.token_budget {
        return Err(OptimizerError::InvalidParameter {
            name: "token_budget",
            reason: format!(
                "pinned chunks require {pinned_tokens} tokens, exceeding budget {}",
                config.token_budget
            ),
        });
    }

    let mut candidates = Vec::new();
    for (idx, chunk) in prepared.iter().enumerate() {
        if chunk.pinned {
            continue;
        }
        if chunk.tokens == 0 {
            base_indices.push(idx);
            apply_chunk(chunk, &mut base_counts);
        } else {
            candidates.push(idx);
        }
    }

    let remaining_budget = config.token_budget - pinned_tokens;
    let base_utility = compute_total_utility(&base_indices, &prepared, num_features, config);

    let (density_indices, lazy_evaluations, naive_evaluations) = run_celf_pass(
        &base_indices,
        &base_counts,
        &candidates,
        remaining_budget,
        &prepared,
        config,
        true,
    );
    let density_utility = compute_total_utility(&density_indices, &prepared, num_features, config);

    let (unit_indices, _, _) = run_celf_pass(
        &base_indices,
        &base_counts,
        &candidates,
        remaining_budget,
        &prepared,
        config,
        false,
    );
    let unit_utility = compute_total_utility(&unit_indices, &prepared, num_features, config);

    let mut singleton_best_utility = base_utility;
    let mut best_singleton_idx: Option<usize> = None;
    let mut best_singleton_key: Option<(&str, usize)> = None;
    for &idx in &candidates {
        let chunk = &prepared[idx];
        if chunk.tokens > remaining_budget {
            continue;
        }
        let util = base_utility + marginal_gain(chunk, &base_counts, config);
        let key = (chunk.id.as_str(), idx);
        let is_better = match best_singleton_key {
            None => util > singleton_best_utility,
            Some(cur_key) => {
                util > singleton_best_utility
                    || (util == singleton_best_utility && key < cur_key)
            }
        };
        if is_better {
            singleton_best_utility = util;
            best_singleton_idx = Some(idx);
            best_singleton_key = Some(key);
        }
    }

    let mut singleton_indices = base_indices.clone();
    if let Some(idx) = best_singleton_idx {
        singleton_indices.push(idx);
    }
    singleton_best_utility =
        compute_total_utility(&singleton_indices, &prepared, num_features, config);

    let (chosen_indices, chosen_utility, used_singleton_fallback) =
        if singleton_best_utility > density_utility + UTILITY_TIE_TOL
            && singleton_best_utility + UTILITY_TIE_TOL >= unit_utility
        {
            (singleton_indices, singleton_best_utility, true)
        } else if unit_utility > density_utility + UTILITY_TIE_TOL {
            (unit_indices, unit_utility, false)
        } else {
            (density_indices, density_utility, false)
        };

    let total_tokens = chosen_indices.iter().map(|&idx| prepared[idx].tokens).sum();
    let selected_ids = chosen_indices
        .iter()
        .map(|&idx| prepared[idx].id.clone())
        .collect();

    Ok(CompactionResult {
        selected_ids,
        total_tokens,
        total_utility: chosen_utility,
        singleton_best_utility,
        used_singleton_fallback,
        lazy_evaluations,
        naive_evaluations,
    })
}

fn extract_alphanumeric_tokens(text: &str) -> HashSet<String> {
    let mut tokens = HashSet::new();
    let mut current = String::new();
    for ch in text.chars() {
        if ch.is_alphanumeric() {
            for lower in ch.to_lowercase() {
                current.push(lower);
            }
        } else if !current.is_empty() {
            tokens.insert(std::mem::take(&mut current));
        }
    }
    if !current.is_empty() {
        tokens.insert(current);
    }
    tokens
}

/// Zero-LLM query overlap scorer producing `ContextChunk` records from `(id, tokens, text, pinned)`.
///
/// Extracts unique lowercase alphanumeric tokens and scores relevance as `|Q cap D| / |Q|`.
pub fn score_chunks_for_query(
    query: &str,
    raw_chunks: &[(String, usize, String, bool)],
) -> Vec<ContextChunk> {
    let query_tokens = extract_alphanumeric_tokens(query);
    let query_len = query_tokens.len();

    raw_chunks
        .iter()
        .map(|(id, tokens, text, pinned)| {
            let chunk_tokens = extract_alphanumeric_tokens(text);
            let relevance = if query_len == 0 {
                0.0
            } else {
                let overlap = chunk_tokens.intersection(&query_tokens).count();
                (overlap as f64) / (query_len as f64)
            };
            let mut features: Vec<String> = chunk_tokens.into_iter().collect();
            features.sort();
            ContextChunk {
                id: id.clone(),
                tokens: *tokens,
                relevance,
                features,
                pinned: *pinned,
            }
        })
        .collect()
}

// ---------------------------------------------------------------------------
// 4. DAG Critical-Path Method (CPM) Scheduler
// ---------------------------------------------------------------------------

/// Input task specification for Critical-Path Method scheduling.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CpmTask {
    pub task_id: String,
    pub duration: f64,
    pub depends_on: Vec<String>,
}

/// Computed CPM timing bounds and criticality flag for a single task node.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CpmNodeSchedule {
    pub task_id: String,
    pub duration: f64,
    pub earliest_start: f64,
    pub earliest_finish: f64,
    pub latest_start: f64,
    pub latest_finish: f64,
    pub slack: f64,
    pub is_critical: bool,
}

/// Full DAG schedule returned by `compute_cpm_schedule`.
///
/// `nodes` and `critical_tasks` are emitted in deterministic topological order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CpmSchedule {
    pub makespan: f64,
    pub topological_order: Vec<String>,
    pub nodes: Vec<CpmNodeSchedule>,
    pub critical_tasks: Vec<String>,
    pub critical_path: Vec<String>,
}

fn find_cycle(
    tasks: &[CpmTask],
    succs: &[Vec<usize>],
    sorted_indices: &[usize],
) -> Vec<String> {
    // 0 = unvisited, 1 = visiting (on stack), 2 = finished
    let mut state = vec![0u8; tasks.len()];
    let mut stack = Vec::new();
    let mut pos_in_stack = vec![None; tasks.len()];

    for &start in sorted_indices {
        if state[start] == 0
            && let Some(cycle) = dfs_cycle(start, tasks, succs, &mut state, &mut stack, &mut pos_in_stack)
        {
            return cycle;
        }
    }
    Vec::new()
}

fn dfs_cycle(
    u: usize,
    tasks: &[CpmTask],
    succs: &[Vec<usize>],
    state: &mut [u8],
    stack: &mut Vec<usize>,
    pos_in_stack: &mut [Option<usize>],
) -> Option<Vec<String>> {
    state[u] = 1;
    pos_in_stack[u] = Some(stack.len());
    stack.push(u);

    for &v in &succs[u] {
        if state[v] == 1 {
            let start = pos_in_stack[v].unwrap_or(0);
            let mut cycle: Vec<String> = stack[start..]
                .iter()
                .map(|&idx| tasks[idx].task_id.clone())
                .collect();
            cycle.push(tasks[v].task_id.clone());
            return Some(cycle);
        }
        if state[v] == 0
            && let Some(cycle) = dfs_cycle(v, tasks, succs, state, stack, pos_in_stack)
        {
            return Some(cycle);
        }
    }

    stack.pop();
    pos_in_stack[u] = None;
    state[u] = 2;
    None
}

#[allow(clippy::too_many_arguments)]
fn extract_critical_path_dfs(
    u: usize,
    ef: &[f64],
    es: &[f64],
    is_critical: &[bool],
    succs: &[Vec<usize>],
    makespan: f64,
    dead_ends: &mut [bool],
    path: &mut Vec<usize>,
) -> bool {
    path.push(u);
    if (ef[u] - makespan).abs() <= CPM_SLACK_TOL && succs[u].is_empty() {
        return true;
    }

    for &w in &succs[u] {
        if !dead_ends[w] && is_critical[w] && (es[w] - ef[u]).abs() <= CPM_SLACK_TOL
            && extract_critical_path_dfs(w, ef, es, is_critical, succs, makespan, dead_ends, path)
        {
            return true;
        }
    }

    // Handle the case where a node reaches makespan with zero-slack successors absent.
    if (ef[u] - makespan).abs() <= CPM_SLACK_TOL {
        return true;
    }

    path.pop();
    dead_ends[u] = true;
    false
}

/// Compute exact CPM earliest/latest start and finish bounds, slack, makespan,
/// deterministic topological order, and an end-to-end zero-slack critical path.
pub fn compute_cpm_schedule(tasks: &[CpmTask]) -> Result<CpmSchedule, OptimizerError> {
    if tasks.is_empty() {
        return Err(OptimizerError::EmptyInput("tasks"));
    }

    let n = tasks.len();
    let mut id_to_idx: HashMap<&str, usize> = HashMap::with_capacity(n);
    for (idx, task) in tasks.iter().enumerate() {
        if task.task_id.trim().is_empty() {
            return Err(OptimizerError::InvalidParameter {
                name: "task_id",
                reason: "must not be empty".to_string(),
            });
        }
        validate_non_negative_finite("duration", task.duration)?;
        if id_to_idx.insert(task.task_id.as_str(), idx).is_some() {
            return Err(OptimizerError::DuplicateTask(task.task_id.clone()));
        }
    }

    let mut preds: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut succs: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut seen_edges: HashSet<(usize, usize)> = HashSet::new();

    for (v, task) in tasks.iter().enumerate() {
        for dep_id in &task.depends_on {
            let Some(&u) = id_to_idx.get(dep_id.as_str()) else {
                return Err(OptimizerError::UnknownTask(dep_id.clone()));
            };
            if u == v {
                return Err(OptimizerError::CycleDetected {
                    cycle: vec![dep_id.clone(), dep_id.clone()],
                });
            }
            if seen_edges.insert((u, v)) {
                preds[v].push(u);
                succs[u].push(v);
            }
        }
    }

    for list in preds.iter_mut().chain(succs.iter_mut()) {
        list.sort_by(|&a, &b| tasks[a].task_id.cmp(&tasks[b].task_id));
    }

    let mut sorted_indices: Vec<usize> = (0..n).collect();
    sorted_indices.sort_by(|&a, &b| tasks[a].task_id.cmp(&tasks[b].task_id));

    let mut indegree: Vec<usize> = preds.iter().map(Vec::len).collect();
    let mut ready: BinaryHeap<Reverse<(&str, usize)>> = BinaryHeap::new();
    for &idx in &sorted_indices {
        if indegree[idx] == 0 {
            ready.push(Reverse((tasks[idx].task_id.as_str(), idx)));
        }
    }

    let mut topo_indices = Vec::with_capacity(n);
    while let Some(Reverse((_, u))) = ready.pop() {
        topo_indices.push(u);
        for &w in &succs[u] {
            indegree[w] -= 1;
            if indegree[w] == 0 {
                ready.push(Reverse((tasks[w].task_id.as_str(), w)));
            }
        }
    }

    if topo_indices.len() != n {
        let cycle = find_cycle(tasks, &succs, &sorted_indices);
        return Err(OptimizerError::CycleDetected { cycle });
    }

    // Forward pass.
    let mut es = vec![0.0; n];
    let mut ef = vec![0.0; n];
    let mut makespan = 0.0_f64;
    for &v in &topo_indices {
        let start = preds[v].iter().map(|&u| ef[u]).fold(0.0_f64, f64::max);
        es[v] = start;
        ef[v] = start + tasks[v].duration;
        makespan = makespan.max(ef[v]);
    }

    // Backward pass.
    let mut ls = vec![0.0; n];
    let mut lf = vec![makespan; n];
    let mut slack = vec![0.0; n];
    let mut is_critical = vec![false; n];
    for &v in topo_indices.iter().rev() {
        let finish = if succs[v].is_empty() {
            makespan
        } else {
            succs[v]
                .iter()
                .map(|&w| ls[w])
                .fold(f64::INFINITY, f64::min)
        };
        lf[v] = finish;
        ls[v] = finish - tasks[v].duration;
        let node_slack = (ls[v] - es[v]).max(0.0);
        slack[v] = node_slack;
        is_critical[v] = node_slack <= CPM_SLACK_TOL;
    }

    let topological_order: Vec<String> = topo_indices
        .iter()
        .map(|&idx| tasks[idx].task_id.clone())
        .collect();
    let nodes: Vec<CpmNodeSchedule> = topo_indices
        .iter()
        .map(|&idx| CpmNodeSchedule {
            task_id: tasks[idx].task_id.clone(),
            duration: tasks[idx].duration,
            earliest_start: es[idx],
            earliest_finish: ef[idx],
            latest_start: ls[idx],
            latest_finish: lf[idx],
            slack: slack[idx],
            is_critical: is_critical[idx],
        })
        .collect();
    let critical_tasks: Vec<String> = topo_indices
        .iter()
        .copied()
        .filter(|&idx| is_critical[idx])
        .map(|idx| tasks[idx].task_id.clone())
        .collect();

    let mut dead_ends = vec![false; n];
    let mut path_indices = Vec::new();
    for &root in &sorted_indices {
        if preds[root].is_empty()
            && is_critical[root]
            && extract_critical_path_dfs(
                root,
                &ef,
                &es,
                &is_critical,
                &succs,
                makespan,
                &mut dead_ends,
                &mut path_indices,
            )
        {
            break;
        }
    }
    let critical_path: Vec<String> = path_indices
        .into_iter()
        .map(|idx| tasks[idx].task_id.clone())
        .collect();

    Ok(CpmSchedule {
        makespan,
        topological_order,
        nodes,
        critical_tasks,
        critical_path,
    })
}

// ---------------------------------------------------------------------------
// 5. Sparse Communication Graph Filter (AgentPrune) & DyLAN Importance
// ---------------------------------------------------------------------------

/// Lightweight message metadata consumed by the AgentPrune sparse graph filter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct BoardMessageView {
    pub post_seq: i64,
    pub author_member: String,
    pub kind: String,
    pub task_id: Option<String>,
    pub mentions: Vec<String>,
    pub target_roles: Vec<String>,
}

/// Directed task dependency edge (`task_id` depends on `depends_on_task_id`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TaskDagEdge {
    pub task_id: String,
    pub depends_on_task_id: String,
}

/// Mapping from a swarm member and role to its assigned task IDs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct MemberTaskAssignment {
    pub member_name: String,
    pub role: String,
    pub task_ids: Vec<String>,
}

/// Filtering policy for sparse message routing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SparseFilterConfig {
    pub dag_hop_radius: usize,
    pub include_coordinator_broadcasts: bool,
    pub include_alerts: bool,
}

/// Kept and pruned post sequences returned by `filter_sparse_messages`.
///
/// `retention_ratio` is `kept / total`, or `0.0` when `messages` is empty.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SparseFilterResult {
    pub kept_post_seqs: Vec<i64>,
    pub pruned_post_seqs: Vec<i64>,
    pub retention_ratio: f64,
}

fn normalize_handle(raw: &str) -> String {
    raw.trim().trim_start_matches('@').to_ascii_lowercase()
}

fn normalize_label(raw: &str) -> String {
    raw.trim().to_ascii_lowercase()
}

/// Filter board messages for `recipient` using a sparse DAG-hop communication graph.
///
/// Retains self-authored messages, direct `@mention` (case-insensitive, leading `@`
/// stripped) or `@all`, matching `target_roles`, alerts (if enabled), coordinator
/// broadcasts (if enabled), messages tied to tasks within `dag_hop_radius` undirected
/// hops of `recipient.task_ids`, and untagged messages from members assigned to those
/// nearby tasks. Distant unrelated chatter is pruned.
pub fn filter_sparse_messages(
    recipient: &MemberTaskAssignment,
    assignments: &[MemberTaskAssignment],
    dag_edges: &[TaskDagEdge],
    messages: &[BoardMessageView],
    config: &SparseFilterConfig,
) -> Result<SparseFilterResult, OptimizerError> {
    let recipient_name = normalize_handle(&recipient.member_name);
    if recipient_name.is_empty() {
        return Err(OptimizerError::InvalidParameter {
            name: "recipient.member_name",
            reason: "must not be empty".to_string(),
        });
    }
    let recipient_role = normalize_label(&recipient.role);

    // Build undirected adjacency over task IDs for hop-radius BFS.
    let mut adj: HashMap<&str, Vec<&str>> = HashMap::new();
    for edge in dag_edges {
        adj.entry(edge.task_id.as_str())
            .or_default()
            .push(edge.depends_on_task_id.as_str());
        adj.entry(edge.depends_on_task_id.as_str())
            .or_default()
            .push(edge.task_id.as_str());
    }

    let mut nearby_tasks: HashSet<&str> = HashSet::new();
    let mut queue: VecDeque<(&str, usize)> = VecDeque::new();
    for tid in &recipient.task_ids {
        if nearby_tasks.insert(tid.as_str()) {
            queue.push_back((tid.as_str(), 0));
        }
    }
    while let Some((task_id, dist)) = queue.pop_front() {
        if dist >= config.dag_hop_radius {
            continue;
        }
        if let Some(neighbors) = adj.get(task_id) {
            for &next in neighbors {
                if nearby_tasks.insert(next) {
                    queue.push_back((next, dist + 1));
                }
            }
        }
    }

    let mut nearby_members: HashSet<String> = HashSet::new();
    let mut coordinator_members: HashSet<String> = HashSet::new();
    for assignment in assignments {
        let member = normalize_handle(&assignment.member_name);
        if member.is_empty() {
            continue;
        }
        if normalize_label(&assignment.role) == "coordinator" {
            coordinator_members.insert(member.clone());
        }
        if assignment
            .task_ids
            .iter()
            .any(|tid| nearby_tasks.contains(tid.as_str()))
        {
            nearby_members.insert(member);
        }
    }

    let mut kept_post_seqs = Vec::new();
    let mut pruned_post_seqs = Vec::new();

    for msg in messages {
        let author = normalize_handle(&msg.author_member);
        let kind = normalize_label(&msg.kind);

        let is_self = author == recipient_name;
        let is_mentioned = msg.mentions.iter().any(|m| {
            let norm = normalize_handle(m);
            norm == recipient_name || norm == "all"
        });
        let is_role_targeted = !recipient_role.is_empty()
            && msg.target_roles.iter().any(|r| {
                let norm = normalize_label(r);
                norm == recipient_role || norm == "all"
            });
        let is_alert = config.include_alerts && kind == "alert";
        let is_coordinator_author =
            coordinator_members.contains(&author) || author == "coordinator";
        let is_coord_broadcast = config.include_coordinator_broadcasts
            && is_coordinator_author
            && (kind == "broadcast"
                || (msg.mentions.is_empty() && msg.target_roles.is_empty()));
        let is_nearby = match &msg.task_id {
            Some(tid) => nearby_tasks.contains(tid.as_str()),
            None => nearby_members.contains(&author),
        };

        if is_self
            || is_mentioned
            || is_role_targeted
            || is_alert
            || is_coord_broadcast
            || is_nearby
        {
            kept_post_seqs.push(msg.post_seq);
        } else {
            pruned_post_seqs.push(msg.post_seq);
        }
    }

    let retention_ratio = if messages.is_empty() {
        0.0
    } else {
        (kept_post_seqs.len() as f64) / (messages.len() as f64)
    };

    Ok(SparseFilterResult {
        kept_post_seqs,
        pruned_post_seqs,
        retention_ratio,
    })
}

/// Directed contribution edge from an upstream agent to a downstream agent.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ContributionEdge {
    pub from_agent: String,
    pub to_agent: String,
    pub weight: f64,
}

/// Computed DyLAN backward-propagated importance score for an agent.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AgentImportance {
    pub agent_id: String,
    pub score: f64,
}

/// Compute DyLAN agent importance scores by backward propagation across layers.
///
/// Incoming edge weights into each target node `v` are normalized to sum to `1.0`:
/// `I(u) += (w(u -> v) / sum_{u' -> v} w(u' -> v)) * I(v)`.
/// Direct `terminal_scores` are added as initial credit (typically on the final layer).
/// Output is sorted by `score` descending, then `agent_id` ascending.
pub fn compute_dylan_importance(
    layers: &[Vec<String>],
    edges: &[ContributionEdge],
    terminal_scores: &HashMap<String, f64>,
) -> Result<Vec<AgentImportance>, OptimizerError> {
    if layers.is_empty() {
        return Err(OptimizerError::EmptyInput("layers"));
    }

    let mut agent_layer: HashMap<&str, usize> = HashMap::new();
    for (layer_idx, layer) in layers.iter().enumerate() {
        for agent in layer {
            if agent.trim().is_empty() {
                return Err(OptimizerError::InvalidParameter {
                    name: "layers",
                    reason: "agent ID must not be empty".to_string(),
                });
            }
            if agent_layer.insert(agent.as_str(), layer_idx).is_some() {
                return Err(OptimizerError::InvalidParameter {
                    name: "layers",
                    reason: format!("duplicate agent ID '{agent}' across layers"),
                });
            }
        }
    }

    for (agent, &score) in terminal_scores {
        validate_non_negative_finite("terminal_scores", score)?;
        if !agent_layer.contains_key(agent.as_str()) {
            return Err(OptimizerError::InvalidParameter {
                name: "terminal_scores",
                reason: format!("unknown agent '{agent}'"),
            });
        }
    }

    let mut incoming: HashMap<&str, Vec<(&str, f64)>> = HashMap::new();
    for edge in edges {
        validate_non_negative_finite("edge.weight", edge.weight)?;
        let Some(&from_layer) = agent_layer.get(edge.from_agent.as_str()) else {
            return Err(OptimizerError::InvalidParameter {
                name: "edges",
                reason: format!("unknown source agent '{}'", edge.from_agent),
            });
        };
        let Some(&to_layer) = agent_layer.get(edge.to_agent.as_str()) else {
            return Err(OptimizerError::InvalidParameter {
                name: "edges",
                reason: format!("unknown target agent '{}'", edge.to_agent),
            });
        };
        if from_layer >= to_layer {
            return Err(OptimizerError::InvalidParameter {
                name: "edges",
                reason: format!(
                    "edge '{}' (layer {from_layer}) -> '{}' (layer {to_layer}) must move strictly forward",
                    edge.from_agent, edge.to_agent
                ),
            });
        }
        incoming
            .entry(edge.to_agent.as_str())
            .or_default()
            .push((edge.from_agent.as_str(), edge.weight));
    }

    let mut scores: HashMap<&str, f64> = agent_layer
        .keys()
        .map(|&agent| {
            let init = terminal_scores.get(agent).copied().unwrap_or(0.0);
            (agent, init)
        })
        .collect();

    for layer in layers.iter().rev() {
        for target in layer {
            let target_score = scores.get(target.as_str()).copied().unwrap_or(0.0);
            if target_score == 0.0 {
                continue;
            }
            let Some(in_edges) = incoming.get(target.as_str()) else {
                continue;
            };
            let weight_sum: f64 = in_edges.iter().map(|(_, w)| *w).sum();
            if weight_sum <= 0.0 {
                continue;
            }
            for &(from, w) in in_edges {
                if w > 0.0 {
                    *scores.entry(from).or_insert(0.0) += (w / weight_sum) * target_score;
                }
            }
        }
    }

    let mut result: Vec<AgentImportance> = scores
        .into_iter()
        .map(|(agent, score)| AgentImportance {
            agent_id: agent.to_string(),
            score,
        })
        .collect();
    result.sort_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then_with(|| a.agent_id.cmp(&b.agent_id))
    });
    Ok(result)
}

/// Return retained agent IDs ordered by score descending, then `agent_id` ascending.
///
/// Retains every agent with `score >= min_threshold`, and backfills top-ranked
/// remaining agents if fewer than `keep_at_least` satisfy the threshold.
pub fn prune_low_importance_agents(
    scores: &[AgentImportance],
    min_threshold: f64,
    keep_at_least: usize,
) -> Vec<String> {
    let mut ranked = scores.to_vec();
    ranked.sort_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then_with(|| a.agent_id.cmp(&b.agent_id))
    });

    let target_floor = keep_at_least.min(ranked.len());
    let mut retained = Vec::new();
    for (idx, item) in ranked.iter().enumerate() {
        if item.score >= min_threshold || idx < target_floor {
            retained.push(item.agent_id.clone());
        }
    }
    retained
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rng_is_deterministic_and_matches_moments() {
        let mut r1 = DeterministicRng::new(42);
        let mut r2 = DeterministicRng::new(42);
        for _ in 0..100 {
            assert_eq!(r1.next_u64(), r2.next_u64());
        }

        let mut rng = DeterministicRng::new(2026);
        let n = 5_000;
        let mut beta_sum = 0.0;
        let mut gamma_small_sum = 0.0;
        for _ in 0..n {
            let u = rng.next_f64();
            assert!(u > 0.0 && u < 1.0);
            beta_sum += rng.sample_beta(2.0, 5.0).unwrap();
            gamma_small_sum += rng.sample_gamma(0.5).unwrap();
        }
        assert!((beta_sum / n as f64 - 2.0 / 7.0).abs() < 0.02);
        assert!((gamma_small_sum / n as f64 - 0.5).abs() < 0.05);
        assert!(rng.sample_beta(0.0, 1.0).is_err());
        assert!(rng.sample_gamma(-1.0).is_err());
    }

    #[test]
    fn bwk_dual_lambda_tracks_spend_and_guides_thompson_router() {
        let cfg = BwkDualConfig {
            total_budget: 10.0,
            total_horizon: 10,
            step_size: 1.0,
            lambda_max: 5.0,
        };
        let mut state = BwkRouterState::new(cfg).unwrap();
        assert_eq!(state.target_spend_rate(), 1.0);
        assert_eq!(state.remaining_budget(), 10.0);

        // Overspend pushes lambda upward; underspend pushes it downward.
        let l1 = state.update_dual(3.0).unwrap();
        assert!((l1 - 2.0).abs() < 1e-12);
        let l2 = state.update_dual(0.5).unwrap();
        assert!((l2 - 1.5).abs() < 1e-12);
        let l3 = state.update_dual(0.0).unwrap();
        assert!((l3 - 0.5).abs() < 1e-12);
        let l4 = state.update_dual(0.0).unwrap();
        assert_eq!(l4, 0.0);

        // Budget exhaustion clamps lambda straight to lambda_max.
        let l_exhaust = state.update_dual(10.0).unwrap();
        assert_eq!(l_exhaust, cfg.lambda_max);
        assert_eq!(state.remaining_budget(), 0.0);

        // High-quality expensive arm vs decent cheap arm.
        let arms = vec![
            RouterArm {
                arm_id: "arm_cheap".into(),
                provider: "p1".into(),
                model: "fast".into(),
                profile_id: None,
                quality_posterior: ArmPosterior::Beta {
                    alpha: 70.0,
                    beta: 30.0,
                },
                cost_posterior: ArmPosterior::Gaussian {
                    mean: 0.1,
                    variance: 0.001,
                },
                available: true,
                pulls: 100,
            },
            RouterArm {
                arm_id: "arm_premium".into(),
                provider: "p2".into(),
                model: "strong".into(),
                profile_id: Some("prof_1".into()),
                quality_posterior: ArmPosterior::Beta {
                    alpha: 95.0,
                    beta: 5.0,
                },
                cost_posterior: ArmPosterior::Gaussian {
                    mean: 1.0,
                    variance: 0.001,
                },
                available: true,
                pulls: 100,
            },
        ];

        let mut rng = DeterministicRng::new(7);
        state.lambda = 0.0;
        let pick_free = state.select_arm(&arms, &mut rng).unwrap();
        assert_eq!(pick_free.arm_id, "arm_premium");

        state.lambda = 2.0;
        let pick_priced = state.select_arm(&arms, &mut rng).unwrap();
        assert_eq!(pick_priced.arm_id, "arm_cheap");

        // Posterior updates behave as expected.
        let mut beta_p = ArmPosterior::Beta {
            alpha: 2.0,
            beta: 2.0,
        };
        beta_p.update_beta(true).unwrap();
        assert!((beta_p.posterior_mean() - 0.6).abs() < 1e-12);

        let mut gauss_p = ArmPosterior::Gaussian {
            mean: 1.0,
            variance: 1.0,
        };
        gauss_p.update_gaussian(3.0, 1.0).unwrap();
        assert!((gauss_p.posterior_mean() - 2.0).abs() < 1e-12);
    }

    #[test]
    fn voi_escalation_zero_for_uninformative_and_gated_by_lambda() {
        let uninformative = evaluate_voi_escalation(&VoiEscalationInput {
            prior_prob_good: 0.5,
            signal_sensitivity: 0.5,
            signal_specificity: 0.5,
            loss_false_accept: 10.0,
            loss_false_reject: 10.0,
            escalation_cost: 0.1,
            shadow_price_lambda: 1.0,
        })
        .unwrap();
        assert_eq!(uninformative.evsi, 0.0);
        assert!(!uninformative.should_escalate);

        let informative = evaluate_voi_escalation(&VoiEscalationInput {
            prior_prob_good: 0.5,
            signal_sensitivity: 0.9,
            signal_specificity: 0.9,
            loss_false_accept: 10.0,
            loss_false_reject: 10.0,
            escalation_cost: 1.0,
            shadow_price_lambda: 1.0,
        })
        .unwrap();
        assert!((informative.baseline_expected_loss - 5.0).abs() < 1e-12);
        assert!((informative.post_signal_expected_loss - 1.0).abs() < 1e-12);
        assert!((informative.evsi - 4.0).abs() < 1e-12);
        assert!((informative.net_voi - 3.0).abs() < 1e-12);
        assert!(informative.should_escalate);

        let suppressed = evaluate_voi_escalation(&VoiEscalationInput {
            prior_prob_good: 0.5,
            signal_sensitivity: 0.9,
            signal_specificity: 0.9,
            loss_false_accept: 10.0,
            loss_false_reject: 10.0,
            escalation_cost: 1.0,
            shadow_price_lambda: 5.0,
        })
        .unwrap();
        assert!((suppressed.effective_escalation_cost - 5.0).abs() < 1e-12);
        assert!((suppressed.net_voi - (-1.0)).abs() < 1e-12);
        assert!(!suppressed.should_escalate);
    }

    #[test]
    fn context_compactor_submodular_diminishing_returns_and_knapsack_fallback() {
        // Duplicate features exhibit concave diminishing returns (gamma = 0.5).
        let dup_chunks = vec![
            ContextChunk {
                id: "c1".into(),
                tokens: 2,
                relevance: 0.0,
                features: vec!["auth".into(), "auth".into()],
                pinned: false,
            },
            ContextChunk {
                id: "c2".into(),
                tokens: 2,
                relevance: 0.0,
                features: vec!["auth".into()],
                pinned: false,
            },
            ContextChunk {
                id: "c3".into(),
                tokens: 2,
                relevance: 0.0,
                features: vec!["billing".into()],
                pinned: false,
            },
        ];
        let dup_res = compact_context_lazy_greedy(
            &dup_chunks,
            &CompactionConfig {
                token_budget: 4,
                relevance_weight: 0.0,
                coverage_weight: 1.0,
                diversity_concave_power: 0.5,
            },
        )
        .unwrap();
        assert_eq!(dup_res.total_tokens, 4);
        assert!(dup_res.selected_ids.contains(&"c3".to_string()));
        assert!((dup_res.total_utility - 2.0).abs() < 1e-12);
        assert!(dup_res.lazy_evaluations <= dup_res.naive_evaluations);

        // Knapsack singleton fallback beats density greedy.
        let knapsack_chunks = vec![
            ContextChunk {
                id: "tiny".into(),
                tokens: 1,
                relevance: 2.0,
                features: vec![],
                pinned: false,
            },
            ContextChunk {
                id: "big".into(),
                tokens: 10,
                relevance: 15.0,
                features: vec![],
                pinned: false,
            },
        ];
        let knapsack_res = compact_context_lazy_greedy(
            &knapsack_chunks,
            &CompactionConfig {
                token_budget: 10,
                relevance_weight: 1.0,
                coverage_weight: 0.0,
                diversity_concave_power: 1.0,
            },
        )
        .unwrap();
        assert_eq!(knapsack_res.selected_ids, vec!["big"]);
        assert!((knapsack_res.total_utility - 15.0).abs() < 1e-12);
        assert!(knapsack_res.used_singleton_fallback);

        // Pinned chunks are enforced and over-budget pinned sets are rejected.
        let pinned_chunks = vec![
            ContextChunk {
                id: "pin".into(),
                tokens: 5,
                relevance: 0.1,
                features: vec![],
                pinned: true,
            },
            ContextChunk {
                id: "opt".into(),
                tokens: 5,
                relevance: 10.0,
                features: vec![],
                pinned: false,
            },
        ];
        let pinned_res = compact_context_lazy_greedy(
            &pinned_chunks,
            &CompactionConfig {
                token_budget: 10,
                relevance_weight: 1.0,
                coverage_weight: 0.0,
                diversity_concave_power: 1.0,
            },
        )
        .unwrap();
        assert_eq!(pinned_res.selected_ids, vec!["pin", "opt"]);
        let over_err = compact_context_lazy_greedy(
            &pinned_chunks,
            &CompactionConfig {
                token_budget: 4,
                relevance_weight: 1.0,
                coverage_weight: 0.0,
                diversity_concave_power: 1.0,
            },
        )
        .unwrap_err();
        assert!(matches!(over_err, OptimizerError::InvalidParameter { .. }));

        // CELF lazy evaluations strictly save work on multi-chunk selection.
        let many: Vec<ContextChunk> = (0..6)
            .map(|i| ContextChunk {
                id: format!("k{i}"),
                tokens: 2,
                relevance: (10 - i) as f64,
                features: vec![format!("f{i}")],
                pinned: false,
            })
            .collect();
        let many_res = compact_context_lazy_greedy(
            &many,
            &CompactionConfig {
                token_budget: 6,
                relevance_weight: 1.0,
                coverage_weight: 1.0,
                diversity_concave_power: 0.7,
            },
        )
        .unwrap();
        assert_eq!(many_res.selected_ids.len(), 3);
        assert!(many_res.lazy_evaluations < many_res.naive_evaluations);

        // Zero-LLM query overlap scoring.
        let scored = score_chunks_for_query(
            "Rust, Optimizer!",
            &[
                ("a".into(), 10, "Pure rust optimizer engine".into(), false),
                ("b".into(), 10, "Unrelated frontend CSS".into(), true),
            ],
        );
        assert!((scored[0].relevance - 1.0).abs() < 1e-12);
        assert_eq!(scored[1].relevance, 0.0);
        assert!(scored[1].pinned);
    }

    #[test]
    fn cpm_diamond_milestone_and_error_cases() {
        let diamond = vec![
            CpmTask {
                task_id: "A".into(),
                duration: 3.0,
                depends_on: vec![],
            },
            CpmTask {
                task_id: "B".into(),
                duration: 4.0,
                depends_on: vec!["A".into()],
            },
            CpmTask {
                task_id: "C".into(),
                duration: 2.0,
                depends_on: vec!["A".into()],
            },
            CpmTask {
                task_id: "M".into(),
                duration: 0.0,
                depends_on: vec!["B".into(), "C".into()],
            },
            CpmTask {
                task_id: "D".into(),
                duration: 5.0,
                depends_on: vec!["M".into()],
            },
        ];
        let sched = compute_cpm_schedule(&diamond).unwrap();
        assert!((sched.makespan - 12.0).abs() < 1e-12);
        assert_eq!(sched.critical_path, vec!["A", "B", "M", "D"]);
        assert_eq!(sched.critical_tasks, vec!["A", "B", "M", "D"]);

        let by_id: HashMap<&str, &CpmNodeSchedule> = sched
            .nodes
            .iter()
            .map(|n| (n.task_id.as_str(), n))
            .collect();
        assert_eq!(by_id["C"].earliest_start, 3.0);
        assert_eq!(by_id["C"].earliest_finish, 5.0);
        assert_eq!(by_id["C"].latest_start, 5.0);
        assert_eq!(by_id["C"].latest_finish, 7.0);
        assert_eq!(by_id["C"].slack, 2.0);
        assert!(!by_id["C"].is_critical);
        assert!(by_id["M"].is_critical);
        assert_eq!(by_id["M"].earliest_start, 7.0);
        assert_eq!(by_id["M"].earliest_finish, 7.0);

        // Self-cycle.
        let self_cycle = vec![CpmTask {
            task_id: "S".into(),
            duration: 1.0,
            depends_on: vec!["S".into()],
        }];
        assert!(matches!(
            compute_cpm_schedule(&self_cycle),
            Err(OptimizerError::CycleDetected { cycle }) if cycle == vec!["S", "S"]
        ));

        // 3-node cycle.
        let tri_cycle = vec![
            CpmTask {
                task_id: "X".into(),
                duration: 1.0,
                depends_on: vec!["Z".into()],
            },
            CpmTask {
                task_id: "Y".into(),
                duration: 1.0,
                depends_on: vec!["X".into()],
            },
            CpmTask {
                task_id: "Z".into(),
                duration: 1.0,
                depends_on: vec!["Y".into()],
            },
        ];
        let err = compute_cpm_schedule(&tri_cycle).unwrap_err();
        assert!(matches!(
            err,
            OptimizerError::CycleDetected { ref cycle } if cycle.as_slice() == ["X", "Y", "Z", "X"]
        ));
        assert!(matches!(
            CoreError::from(err),
            CoreError::CycleDetected { .. }
        ));

        // Duplicate task and unknown dependency.
        let dup = vec![
            CpmTask {
                task_id: "A".into(),
                duration: 1.0,
                depends_on: vec![],
            },
            CpmTask {
                task_id: "A".into(),
                duration: 2.0,
                depends_on: vec![],
            },
        ];
        assert!(matches!(
            compute_cpm_schedule(&dup),
            Err(OptimizerError::DuplicateTask(id)) if id == "A"
        ));
        let unknown = vec![CpmTask {
            task_id: "A".into(),
            duration: 1.0,
            depends_on: vec!["missing".into()],
        }];
        assert!(matches!(
            compute_cpm_schedule(&unknown),
            Err(OptimizerError::UnknownTask(id)) if id == "missing"
        ));
    }

    #[test]
    fn sparse_filter_retains_relevant_and_prunes_distant_chatter() {
        let recipient = MemberTaskAssignment {
            member_name: "w1".into(),
            role: "author".into(),
            task_ids: vec!["t1".into()],
        };
        let assignments = vec![
            MemberTaskAssignment {
                member_name: "coord".into(),
                role: "coordinator".into(),
                task_ids: vec![],
            },
            recipient.clone(),
            MemberTaskAssignment {
                member_name: "w2".into(),
                role: "author".into(),
                task_ids: vec!["t2".into()],
            },
            MemberTaskAssignment {
                member_name: "w3".into(),
                role: "reviewer".into(),
                task_ids: vec!["t3".into()],
            },
            MemberTaskAssignment {
                member_name: "w4".into(),
                role: "tester".into(),
                task_ids: vec!["t4".into()],
            },
        ];
        let dag_edges = vec![
            TaskDagEdge {
                task_id: "t2".into(),
                depends_on_task_id: "t1".into(),
            },
            TaskDagEdge {
                task_id: "t3".into(),
                depends_on_task_id: "t2".into(),
            },
            TaskDagEdge {
                task_id: "t4".into(),
                depends_on_task_id: "t3".into(),
            },
        ];
        let messages = vec![
            BoardMessageView {
                post_seq: 1,
                author_member: "w1".into(),
                kind: "status".into(),
                task_id: Some("t4".into()),
                mentions: vec![],
                target_roles: vec![],
            },
            BoardMessageView {
                post_seq: 2,
                author_member: "w4".into(),
                kind: "note".into(),
                task_id: Some("t4".into()),
                mentions: vec!["@W1".into()],
                target_roles: vec![],
            },
            BoardMessageView {
                post_seq: 3,
                author_member: "w4".into(),
                kind: "note".into(),
                task_id: Some("t4".into()),
                mentions: vec!["@all".into()],
                target_roles: vec![],
            },
            BoardMessageView {
                post_seq: 4,
                author_member: "w4".into(),
                kind: "note".into(),
                task_id: Some("t4".into()),
                mentions: vec![],
                target_roles: vec!["Author".into()],
            },
            BoardMessageView {
                post_seq: 5,
                author_member: "w4".into(),
                kind: "alert".into(),
                task_id: Some("t4".into()),
                mentions: vec![],
                target_roles: vec![],
            },
            BoardMessageView {
                post_seq: 6,
                author_member: "coord".into(),
                kind: "broadcast".into(),
                task_id: None,
                mentions: vec![],
                target_roles: vec![],
            },
            BoardMessageView {
                post_seq: 7,
                author_member: "w2".into(),
                kind: "note".into(),
                task_id: Some("t2".into()),
                mentions: vec![],
                target_roles: vec![],
            },
            BoardMessageView {
                post_seq: 8,
                author_member: "w4".into(),
                kind: "note".into(),
                task_id: Some("t4".into()),
                mentions: vec![],
                target_roles: vec![],
            },
            BoardMessageView {
                post_seq: 9,
                author_member: "w3".into(),
                kind: "note".into(),
                task_id: Some("t3".into()),
                mentions: vec![],
                target_roles: vec![],
            },
            BoardMessageView {
                post_seq: 10,
                author_member: "coord".into(),
                kind: "chat".into(),
                task_id: Some("t4".into()),
                mentions: vec!["w4".into()],
                target_roles: vec![],
            },
            BoardMessageView {
                post_seq: 11,
                author_member: "w2".into(),
                kind: "note".into(),
                task_id: None,
                mentions: vec![],
                target_roles: vec![],
            },
        ];

        let res = filter_sparse_messages(
            &recipient,
            &assignments,
            &dag_edges,
            &messages,
            &SparseFilterConfig {
                dag_hop_radius: 1,
                include_coordinator_broadcasts: true,
                include_alerts: true,
            },
        )
        .unwrap();
        assert_eq!(res.kept_post_seqs, vec![1, 2, 3, 4, 5, 6, 7, 11]);
        assert_eq!(res.pruned_post_seqs, vec![8, 9, 10]);
        assert!((res.retention_ratio - 8.0 / 11.0).abs() < 1e-12);
    }

    #[test]
    fn dylan_importance_propagates_backward_and_prunes_dead_branch() {
        let layers = vec![
            vec!["in_good".into(), "in_dead".into()],
            vec!["mid_good".into(), "mid_weak".into(), "mid_dead".into()],
            vec!["out_pass".into(), "out_fail".into()],
        ];
        let edges = vec![
            ContributionEdge {
                from_agent: "mid_good".into(),
                to_agent: "out_pass".into(),
                weight: 0.8,
            },
            ContributionEdge {
                from_agent: "mid_weak".into(),
                to_agent: "out_pass".into(),
                weight: 0.2,
            },
            ContributionEdge {
                from_agent: "mid_dead".into(),
                to_agent: "out_fail".into(),
                weight: 1.0,
            },
            ContributionEdge {
                from_agent: "in_good".into(),
                to_agent: "mid_good".into(),
                weight: 1.0,
            },
            ContributionEdge {
                from_agent: "in_dead".into(),
                to_agent: "mid_dead".into(),
                weight: 1.0,
            },
        ];
        let terminal_scores = HashMap::from([("out_pass".into(), 1.0), ("out_fail".into(), 0.0)]);

        let scores = compute_dylan_importance(&layers, &edges, &terminal_scores).unwrap();
        let map: HashMap<&str, f64> = scores
            .iter()
            .map(|s| (s.agent_id.as_str(), s.score))
            .collect();
        assert!((map["out_pass"] - 1.0).abs() < 1e-12);
        assert!((map["mid_good"] - 0.8).abs() < 1e-12);
        assert!((map["in_good"] - 0.8).abs() < 1e-12);
        assert!((map["mid_weak"] - 0.2).abs() < 1e-12);
        assert_eq!(map["mid_dead"], 0.0);
        assert_eq!(map["in_dead"], 0.0);
        assert_eq!(map["out_fail"], 0.0);

        let pruned = prune_low_importance_agents(&scores, 0.5, 2);
        assert_eq!(pruned, vec!["out_pass", "in_good", "mid_good"]);

        let floored = prune_low_importance_agents(&scores, 0.99, 3);
        assert_eq!(floored, vec!["out_pass", "in_good", "mid_good"]);
    }
}
