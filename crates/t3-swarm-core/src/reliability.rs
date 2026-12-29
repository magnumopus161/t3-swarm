//! Mathematical Reliability Engine for `t3-swarm` (pure Rust, zero BLAS/LAPACK deps).
//!
//! Provides deterministic implementations of:
//! - Blind Commit-Reveal voting (`SHA-256` commitment with constant-time verification).
//! - Beta-Binomial Dawid-Skene judge calibration and unlabeled MAP-EM refinement.
//! - Correlation discounting: Kish effective sample size (`n_eff`), VIF/GLS correlation
//!   matrix adjustments, and `1 / sqrt(m)` same-family discounting.
//! - Cost-aware Bayesian log-odds and Wald Sequential Probability Ratio Test (SPRT).
//! - Split-conformal abstention quantile, prediction sets, and error attribution shares.
//! - Absorbing Discrete-Time Markov Chain (DTMC) solver via Gaussian elimination with
//!   partial pivoting (`N = (I - Q)^(-1)`, `t = N 1`, `B = N R`).

use std::collections::HashMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;

use crate::error::CoreError;

/// Epsilon floor/ceiling used to clamp probabilities away from `{0.0, 1.0}`.
pub const PROB_EPS: f64 = 1e-9;

/// Absolute pivot threshold below which a matrix is treated as singular or ill-conditioned.
pub const SINGULAR_PIVOT_EPS: f64 = 1e-12;

/// Default ridge penalty for regularized GLS correlation inversion `(R + lambda * I)^(-1)`.
pub const DEFAULT_RIDGE_LAMBDA: f64 = 1e-6;

/// Tolerance for Markov transition matrix row-sum validation and tiny negative round-off.
pub const MARKOV_ROW_SUM_TOL: f64 = 1e-9;

/// Tolerance for floating-point symmetry and unit-diagonal checks on correlation matrices.
const CORR_MATRIX_TOL: f64 = 1e-9;

/// Tolerance for IEEE-754 integer boundary overshoot in finite-sample conformal rank calculation.
const RANK_ROUND_TOL: f64 = 1e-12;

/// Errors returned by mathematical reliability primitives.
#[derive(Debug, Clone, PartialEq, Error)]
pub enum ReliabilityError {
    #[error("Invalid parameter '{name}': {reason}")]
    InvalidParameter { name: &'static str, reason: String },

    #[error("Dimension mismatch: {0}")]
    DimensionMismatch(String),

    #[error("Empty input for '{0}'")]
    EmptyInput(&'static str),

    #[error("Singular or ill-conditioned matrix at column {column} (|pivot| = {pivot_abs:.3e})")]
    SingularMatrix { column: usize, pivot_abs: f64 },

    #[error("Invalid Markov matrix: {0}")]
    InvalidMarkovMatrix(String),

    #[error("Blind vote commitment mismatch: {0}")]
    CommitmentMismatch(String),
}

impl From<ReliabilityError> for CoreError {
    fn from(err: ReliabilityError) -> Self {
        Self::InvalidArgument(err.to_string())
    }
}

/// Evaluation method persisted in `reliability_evals.method`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ReliabilityMethod {
    DawidSkene,
    Sprt,
    Conformal,
    AbsorbingDtmc,
    Composite,
}

impl ReliabilityMethod {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::DawidSkene => "dawid_skene",
            Self::Sprt => "sprt",
            Self::Conformal => "conformal",
            Self::AbsorbingDtmc => "absorbing_dtmc",
            Self::Composite => "composite",
        }
    }
}

/// Serializable evaluation snapshot mirroring the `reliability_evals` table.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ReliabilityEvalSnapshot {
    pub eval_id: String,
    pub swarm_id: String,
    pub target_id: String,
    pub method: ReliabilityMethod,
    pub posterior_prob: Option<f64>,
    pub n_eff: Option<f64>,
    pub sprt_llr: Option<f64>,
    pub sprt_decision: Option<SprtDecision>,
    pub conformal_abstain: bool,
    pub absorption_prob: Option<f64>,
    pub metadata_json: String,
    pub created_at: String,
}

/// Clamp a probability strictly into `[PROB_EPS, 1.0 - PROB_EPS]`.
#[inline]
pub fn clamp_prob(p: f64) -> f64 {
    p.clamp(PROB_EPS, 1.0 - PROB_EPS)
}

/// Compute `ln(p / (1 - p))` using clamped probability bounds.
#[inline]
pub fn logit(p: f64) -> f64 {
    let q = clamp_prob(p);
    (q / (1.0 - q)).ln()
}

/// Numerically stable logistic sigmoid `1 / (1 + exp(-x))`.
#[inline]
pub fn sigmoid(x: f64) -> f64 {
    if x >= 0.0 {
        let z = (-x).exp();
        1.0 / (1.0 + z)
    } else {
        let z = x.exp();
        z / (1.0 + z)
    }
}

/// Numerically stable `ln(exp(a) + exp(b))`.
#[inline]
pub fn log_sum_exp(a: f64, b: f64) -> f64 {
    if a == f64::NEG_INFINITY {
        return b;
    }
    if b == f64::NEG_INFINITY {
        return a;
    }
    let m = a.max(b);
    m + ((a - m).exp() + (b - m).exp()).ln()
}

/// Constant-time byte slice equality check without early return on byte mismatch.
#[inline]
fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    let mut diff = a.len() ^ b.len();
    let min_len = a.len().min(b.len());
    for i in 0..min_len {
        diff |= usize::from(a[i] ^ b[i]);
    }
    diff == 0
}

fn validate_strict_prob(name: &'static str, p: f64) -> Result<(), ReliabilityError> {
    if !p.is_finite() || p <= 0.0 || p >= 1.0 {
        return Err(ReliabilityError::InvalidParameter {
            name,
            reason: format!("must be finite and strictly in (0, 1), got {p}"),
        });
    }
    Ok(())
}

fn validate_unit_prob(name: &'static str, p: f64) -> Result<(), ReliabilityError> {
    if !p.is_finite() || !(0.0..=1.0).contains(&p) {
        return Err(ReliabilityError::InvalidParameter {
            name,
            reason: format!("must be finite and in [0, 1], got {p}"),
        });
    }
    Ok(())
}

fn validate_positive_finite(name: &'static str, v: f64) -> Result<(), ReliabilityError> {
    if !v.is_finite() || v <= 0.0 {
        return Err(ReliabilityError::InvalidParameter {
            name,
            reason: format!("must be finite and > 0, got {v}"),
        });
    }
    Ok(())
}

fn normalize_family(family: &str) -> Result<String, ReliabilityError> {
    let normalized = family.trim().to_ascii_lowercase();
    if normalized.is_empty() {
        return Err(ReliabilityError::InvalidParameter {
            name: "model_family",
            reason: "must not be empty".to_string(),
        });
    }
    Ok(normalized)
}

// ---------------------------------------------------------------------------
// 1. Blind Commit-Reveal (SHA-256)
// ---------------------------------------------------------------------------

/// Public commitment emitted during the blind commit phase.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct BlindVoteCommitment {
    pub voter_id: String,
    pub model_family: String,
    pub commitment_hash: String,
}

/// Private payload disclosed during the reveal phase.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BlindVoteReveal {
    pub voter_id: String,
    pub model_family: String,
    pub vote: bool,
    pub confidence: f64,
    pub nonce: String,
    pub salt: String,
}

/// Compute the deterministic lowercase hex SHA-256 commitment hash for
/// the canonical preimage `"{vote_bit}|{confidence:.6}|{nonce}|{salt}"`.
///
/// Rejects `|` and NUL (`'\0'`) inside `nonce` and `salt` to prevent
/// delimiter-injection collisions across fields.
pub fn compute_commitment_hash(
    vote: bool,
    confidence: f64,
    nonce: &str,
    salt: &str,
) -> Result<String, ReliabilityError> {
    validate_unit_prob("confidence", confidence)?;
    if nonce.trim().is_empty() {
        return Err(ReliabilityError::InvalidParameter {
            name: "nonce",
            reason: "must not be empty or whitespace-only".to_string(),
        });
    }
    if nonce.contains('|') || nonce.contains('\0') {
        return Err(ReliabilityError::InvalidParameter {
            name: "nonce",
            reason: "must not contain '|' or NUL characters".to_string(),
        });
    }
    if salt.contains('|') || salt.contains('\0') {
        return Err(ReliabilityError::InvalidParameter {
            name: "salt",
            reason: "must not contain '|' or NUL characters".to_string(),
        });
    }

    let normalized_conf = if confidence == 0.0 { 0.0 } else { confidence };
    let vote_bit = u8::from(vote);
    let preimage = format!("{vote_bit}|{normalized_conf:.6}|{nonce}|{salt}");
    let digest = Sha256::digest(preimage.as_bytes());
    Ok(hex::encode(digest))
}

/// Verify whether `(vote, confidence, nonce, salt)` matches a 64-character
/// lowercase hex SHA-256 commitment hash using constant-time byte comparison.
pub fn verify_commitment(
    commitment_hash: &str,
    vote: bool,
    confidence: f64,
    nonce: &str,
    salt: &str,
) -> Result<bool, ReliabilityError> {
    let expected = compute_commitment_hash(vote, confidence, nonce, salt)?;
    Ok(constant_time_eq(
        commitment_hash.as_bytes(),
        expected.as_bytes(),
    ))
}

/// Build a `BlindVoteCommitment` from a `BlindVoteReveal` payload.
pub fn commit_vote(reveal: &BlindVoteReveal) -> Result<BlindVoteCommitment, ReliabilityError> {
    if reveal.voter_id.trim().is_empty() {
        return Err(ReliabilityError::InvalidParameter {
            name: "voter_id",
            reason: "must not be empty".to_string(),
        });
    }
    let _ = normalize_family(&reveal.model_family)?;
    let commitment_hash =
        compute_commitment_hash(reveal.vote, reveal.confidence, &reveal.nonce, &reveal.salt)?;
    Ok(BlindVoteCommitment {
        voter_id: reveal.voter_id.clone(),
        model_family: reveal.model_family.clone(),
        commitment_hash,
    })
}

/// Verify that a revealed vote payload matches its committed voter identity,
/// model family (case/whitespace normalized), and SHA-256 commitment hash.
pub fn verify_blind_reveal(
    commitment: &BlindVoteCommitment,
    reveal: &BlindVoteReveal,
) -> Result<(), ReliabilityError> {
    if commitment.voter_id != reveal.voter_id {
        return Err(ReliabilityError::CommitmentMismatch(format!(
            "voter_id mismatch: committed '{}', revealed '{}'",
            commitment.voter_id, reveal.voter_id
        )));
    }
    let committed_family = normalize_family(&commitment.model_family)?;
    let revealed_family = normalize_family(&reveal.model_family)?;
    if committed_family != revealed_family {
        return Err(ReliabilityError::CommitmentMismatch(format!(
            "model_family mismatch: committed '{}', revealed '{}'",
            commitment.model_family, reveal.model_family
        )));
    }
    let matched = verify_commitment(
        &commitment.commitment_hash,
        reveal.vote,
        reveal.confidence,
        &reveal.nonce,
        &reveal.salt,
    )?;
    if !matched {
        return Err(ReliabilityError::CommitmentMismatch(format!(
            "SHA-256 hash mismatch for voter '{}'",
            reveal.voter_id
        )));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// 2. Beta-Binomial Dawid-Skene Calibration & MAP-EM
// ---------------------------------------------------------------------------

/// Conjugate Beta-Binomial posterior over an annotator's sensitivity (`P(v=1|y=1)`)
/// and specificity (`P(v=0|y=0)`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BetaBinomialCalibration {
    pub alpha_sens: f64,
    pub beta_sens: f64,
    pub alpha_spec: f64,
    pub beta_spec: f64,
    pub sample_count: u64,
}

impl BetaBinomialCalibration {
    /// Construct a validated Beta-Binomial calibration state.
    pub fn new(
        alpha_sens: f64,
        beta_sens: f64,
        alpha_spec: f64,
        beta_spec: f64,
        sample_count: u64,
    ) -> Result<Self, ReliabilityError> {
        validate_positive_finite("alpha_sens", alpha_sens)?;
        validate_positive_finite("beta_sens", beta_sens)?;
        validate_positive_finite("alpha_spec", alpha_spec)?;
        validate_positive_finite("beta_spec", beta_spec)?;
        Ok(Self {
            alpha_sens,
            beta_sens,
            alpha_spec,
            beta_spec,
            sample_count,
        })
    }

    /// Weakly informative prior with expected sensitivity = specificity = 2/3.
    pub fn weakly_informative() -> Self {
        Self {
            alpha_sens: 2.0,
            beta_sens: 1.0,
            alpha_spec: 2.0,
            beta_spec: 1.0,
            sample_count: 0,
        }
    }

    /// Uniform Beta(1, 1) prior with expected sensitivity = specificity = 0.5.
    pub fn uniform() -> Self {
        Self {
            alpha_sens: 1.0,
            beta_sens: 1.0,
            alpha_spec: 1.0,
            beta_spec: 1.0,
            sample_count: 0,
        }
    }

    fn validate(&self) -> Result<(), ReliabilityError> {
        validate_positive_finite("alpha_sens", self.alpha_sens)?;
        validate_positive_finite("beta_sens", self.beta_sens)?;
        validate_positive_finite("alpha_spec", self.alpha_spec)?;
        validate_positive_finite("beta_spec", self.beta_spec)?;
        Ok(())
    }

    /// Posterior mean sensitivity `E[s] = alpha_sens / (alpha_sens + beta_sens)`.
    pub fn expected_sensitivity(&self) -> f64 {
        self.alpha_sens / (self.alpha_sens + self.beta_sens)
    }

    /// Posterior mean specificity `E[t] = alpha_spec / (alpha_spec + beta_spec)`.
    pub fn expected_specificity(&self) -> f64 {
        self.alpha_spec / (self.alpha_spec + self.beta_spec)
    }

    /// Posterior variance of sensitivity.
    pub fn sensitivity_variance(&self) -> f64 {
        let sum = self.alpha_sens + self.beta_sens;
        (self.alpha_sens * self.beta_sens) / (sum * sum * (sum + 1.0))
    }

    /// Posterior variance of specificity.
    pub fn specificity_variance(&self) -> f64 {
        let sum = self.alpha_spec + self.beta_spec;
        (self.alpha_spec * self.beta_spec) / (sum * sum * (sum + 1.0))
    }

    /// Conjugate update from a single labeled outcome `(predicted, ground_truth)`.
    pub fn update(&mut self, predicted: bool, ground_truth: bool) {
        match (ground_truth, predicted) {
            (true, true) => self.alpha_sens += 1.0,
            (true, false) => self.beta_sens += 1.0,
            (false, false) => self.alpha_spec += 1.0,
            (false, true) => self.beta_spec += 1.0,
        }
        self.sample_count = self.sample_count.saturating_add(1);
    }

    /// Conjugate update from batch confusion-matrix counts.
    pub fn update_counts(&mut self, tp: u64, fn_count: u64, tn: u64, fp: u64) {
        self.alpha_sens += tp as f64;
        self.beta_sens += fn_count as f64;
        self.alpha_spec += tn as f64;
        self.beta_spec += fp as f64;
        let added = tp
            .saturating_add(fn_count)
            .saturating_add(tn)
            .saturating_add(fp);
        self.sample_count = self.sample_count.saturating_add(added);
    }

    /// Log-likelihood ratio contribution `ln(P(v | y=1) / P(v | y=0))` using
    /// clamped expected sensitivity and specificity.
    pub fn vote_llr(&self, vote: bool) -> f64 {
        let s = clamp_prob(self.expected_sensitivity());
        let t = clamp_prob(self.expected_specificity());
        if vote {
            (s / (1.0 - t)).ln()
        } else {
            ((1.0 - s) / t).ln()
        }
    }
}

/// A binary vote paired with its voter's model family and Dawid-Skene calibration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CalibratedVote {
    pub voter_id: String,
    pub model_family: String,
    pub vote: bool,
    pub calibration: BetaBinomialCalibration,
}

/// Result of aggregating calibrated votes in log-odds space.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BayesianAggregation {
    pub prior_prob: f64,
    pub prior_log_odds: f64,
    pub raw_llr: f64,
    pub discounted_llr: f64,
    pub posterior_log_odds: f64,
    pub posterior_prob: f64,
    pub effective_multiplier: f64,
    pub kish_n_eff: f64,
    pub per_vote_weights: Vec<f64>,
}

/// Aggregate calibrated votes assuming conditional independence (`w_i = 1.0`).
pub fn dawid_skene_posterior(
    prior_prob: f64,
    votes: &[CalibratedVote],
) -> Result<BayesianAggregation, ReliabilityError> {
    aggregate_calibrated_votes(prior_prob, votes, false)
}

/// Aggregate calibrated votes with `1 / sqrt(m_f)` same-family correlation discounting.
pub fn dawid_skene_family_discounted_posterior(
    prior_prob: f64,
    votes: &[CalibratedVote],
) -> Result<BayesianAggregation, ReliabilityError> {
    aggregate_calibrated_votes(prior_prob, votes, true)
}

fn aggregate_calibrated_votes(
    prior_prob: f64,
    votes: &[CalibratedVote],
    apply_family_discount: bool,
) -> Result<BayesianAggregation, ReliabilityError> {
    validate_strict_prob("prior_prob", prior_prob)?;
    if votes.is_empty() {
        return Err(ReliabilityError::EmptyInput("votes"));
    }
    for v in votes {
        v.calibration.validate()?;
        let _ = normalize_family(&v.model_family)?;
    }

    let weights = if apply_family_discount {
        let families: Vec<&str> = votes.iter().map(|v| v.model_family.as_str()).collect();
        family_discount_weights(&families)?
    } else {
        vec![1.0; votes.len()]
    };

    let mut raw_llr = 0.0;
    let mut discounted_llr = 0.0;
    for (vote, &w) in votes.iter().zip(weights.iter()) {
        let llr = vote.calibration.vote_llr(vote.vote);
        raw_llr += llr;
        discounted_llr += w * llr;
    }

    let prior_log_odds = logit(prior_prob);
    let posterior_log_odds = prior_log_odds + discounted_llr;
    let posterior_prob = sigmoid(posterior_log_odds);
    let effective_multiplier: f64 = weights.iter().sum();
    let kish_n_eff = kish_effective_sample_size(&weights)?;

    Ok(BayesianAggregation {
        prior_prob,
        prior_log_odds,
        raw_llr,
        discounted_llr,
        posterior_log_odds,
        posterior_prob,
        effective_multiplier,
        kish_n_eff,
        per_vote_weights: weights,
    })
}

/// Output of unlabeled Beta-Binomial Dawid-Skene MAP-EM estimation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DawidSkeneEmResult {
    pub prevalence: f64,
    pub item_posteriors: Vec<f64>,
    pub annotator_calibrations: Vec<BetaBinomialCalibration>,
    pub iterations: usize,
    pub converged: bool,
    pub log_likelihood: f64,
}

/// Refine item posteriors and per-annotator Beta-Binomial confusion matrices via
/// MAP-EM over an unlabeled `N x J` binary vote matrix (`None` denotes abstention/missing).
///
/// Item posteriors are initialized from clamped majority votes (`[0.05, 0.95]`)
/// to break label-switching symmetry toward the majority-accurate convention.
pub fn dawid_skene_em(
    votes: &[Vec<Option<bool>>],
    priors: Option<&[BetaBinomialCalibration]>,
    max_iters: usize,
    tol: f64,
) -> Result<DawidSkeneEmResult, ReliabilityError> {
    let n_items = votes.len();
    if n_items == 0 {
        return Err(ReliabilityError::EmptyInput("votes"));
    }
    let n_annotators = votes[0].len();
    if n_annotators == 0 {
        return Err(ReliabilityError::EmptyInput("votes[0]"));
    }
    for (row_idx, row) in votes.iter().enumerate() {
        if row.len() != n_annotators {
            return Err(ReliabilityError::DimensionMismatch(format!(
                "votes row {row_idx} has length {}, expected {n_annotators}",
                row.len()
            )));
        }
    }
    if max_iters == 0 {
        return Err(ReliabilityError::InvalidParameter {
            name: "max_iters",
            reason: "must be >= 1".to_string(),
        });
    }
    validate_positive_finite("tol", tol)?;

    let base_priors: Vec<BetaBinomialCalibration> = match priors {
        Some(slice) => {
            if slice.len() != n_annotators {
                return Err(ReliabilityError::DimensionMismatch(format!(
                    "priors length {} does not match annotator count {n_annotators}",
                    slice.len()
                )));
            }
            for p in slice {
                p.validate()?;
            }
            slice.to_vec()
        }
        None => vec![BetaBinomialCalibration::weakly_informative(); n_annotators],
    };

    let obs_counts: Vec<u64> = (0..n_annotators)
        .map(|j| votes.iter().filter(|row| row[j].is_some()).count() as u64)
        .collect();

    // Initialize item posteriors from per-item majority votes to avoid label inversion.
    let mut gamma: Vec<f64> = votes
        .iter()
        .map(|row| {
            let mut pos = 0usize;
            let mut neg = 0usize;
            for cell in row {
                match cell {
                    Some(true) => pos += 1,
                    Some(false) => neg += 1,
                    None => {}
                }
            }
            let total = pos + neg;
            if total == 0 || pos == neg {
                0.5
            } else {
                (pos as f64 / total as f64).clamp(0.05, 0.95)
            }
        })
        .collect();

    let mut prevalence = 0.5;
    let mut annotator_calibrations = base_priors.clone();
    let mut log_likelihood = f64::NEG_INFINITY;
    let mut iterations = 0usize;
    let mut converged = false;

    for iter in 0..max_iters {
        iterations = iter + 1;

        // M-step: uniform Beta(1, 1) prior on prevalence + Beta priors on sens/spec.
        let sum_gamma: f64 = gamma.iter().sum();
        prevalence = clamp_prob((1.0 + sum_gamma) / (2.0 + n_items as f64));

        let mut sens = Vec::with_capacity(n_annotators);
        let mut spec = Vec::with_capacity(n_annotators);
        for j in 0..n_annotators {
            let mut tp = 0.0;
            let mut fn_count = 0.0;
            let mut tn = 0.0;
            let mut fp = 0.0;
            for (i, row) in votes.iter().enumerate() {
                let g = gamma[i];
                match row[j] {
                    Some(true) => {
                        tp += g;
                        fp += 1.0 - g;
                    }
                    Some(false) => {
                        fn_count += g;
                        tn += 1.0 - g;
                    }
                    None => {}
                }
            }
            let mut cal = base_priors[j];
            cal.alpha_sens += tp;
            cal.beta_sens += fn_count;
            cal.alpha_spec += tn;
            cal.beta_spec += fp;
            cal.sample_count = cal.sample_count.saturating_add(obs_counts[j]);
            sens.push(clamp_prob(cal.expected_sensitivity()));
            spec.push(clamp_prob(cal.expected_specificity()));
            annotator_calibrations[j] = cal;
        }

        // E-step: compute updated item posteriors and observed-data log-likelihood.
        let log_pi = prevalence.ln();
        let log_one_minus_pi = (1.0 - prevalence).ln();
        let mut new_gamma = Vec::with_capacity(n_items);
        let mut ll = 0.0;
        let mut max_delta = 0.0f64;

        for (i, row) in votes.iter().enumerate() {
            let mut log_p1 = log_pi;
            let mut log_p0 = log_one_minus_pi;
            for (j, cell) in row.iter().enumerate() {
                match cell {
                    Some(true) => {
                        log_p1 += sens[j].ln();
                        log_p0 += (1.0 - spec[j]).ln();
                    }
                    Some(false) => {
                        log_p1 += (1.0 - sens[j]).ln();
                        log_p0 += spec[j].ln();
                    }
                    None => {}
                }
            }
            let log_z = log_sum_exp(log_p1, log_p0);
            ll += log_z;
            let updated = (log_p1 - log_z).exp().clamp(0.0, 1.0);
            max_delta = max_delta.max((updated - gamma[i]).abs());
            new_gamma.push(updated);
        }

        gamma = new_gamma;
        log_likelihood = ll;
        if max_delta < tol {
            converged = true;
            break;
        }
    }

    Ok(DawidSkeneEmResult {
        prevalence,
        item_posteriors: gamma,
        annotator_calibrations,
        iterations,
        converged,
        log_likelihood,
    })
}

// ---------------------------------------------------------------------------
// 3. Correlation Discounting & Kish Effective Sample Size
// ---------------------------------------------------------------------------

/// Kish effective sample size: `n_eff = (sum w_i)^2 / sum(w_i^2)`.
pub fn kish_effective_sample_size(weights: &[f64]) -> Result<f64, ReliabilityError> {
    if weights.is_empty() {
        return Err(ReliabilityError::EmptyInput("weights"));
    }
    let mut sum_w = 0.0;
    let mut sum_w_sq = 0.0;
    for &w in weights {
        if !w.is_finite() || w < 0.0 {
            return Err(ReliabilityError::InvalidParameter {
                name: "weights",
                reason: format!("each weight must be finite and >= 0, got {w}"),
            });
        }
        sum_w += w;
        sum_w_sq += w * w;
    }
    if sum_w <= 0.0 || sum_w_sq <= 0.0 {
        return Err(ReliabilityError::InvalidParameter {
            name: "weights",
            reason: "at least one weight must be strictly positive".to_string(),
        });
    }
    Ok((sum_w * sum_w) / sum_w_sq)
}

/// Effective sample size for `k` equicorrelated judges with pairwise correlation `rho`:
/// `n_eff = k / (1 + (k - 1) * rho)`.
pub fn equicorrelated_n_eff(k: usize, rho: f64) -> Result<f64, ReliabilityError> {
    if k == 0 {
        return Err(ReliabilityError::InvalidParameter {
            name: "k",
            reason: "must be >= 1".to_string(),
        });
    }
    if !rho.is_finite() || rho > 1.0 {
        return Err(ReliabilityError::InvalidParameter {
            name: "rho",
            reason: format!("must be finite and <= 1, got {rho}"),
        });
    }
    let denom = 1.0 + ((k - 1) as f64) * rho;
    if denom <= SINGULAR_PIVOT_EPS {
        return Err(ReliabilityError::InvalidParameter {
            name: "rho",
            reason: format!("1 + (k - 1) * rho must be > 0, got {denom}"),
        });
    }
    Ok((k as f64) / denom)
}

fn validate_correlation_matrix(corr_matrix: &[Vec<f64>]) -> Result<usize, ReliabilityError> {
    let k = corr_matrix.len();
    if k == 0 {
        return Err(ReliabilityError::EmptyInput("corr_matrix"));
    }
    for (i, row) in corr_matrix.iter().enumerate() {
        if row.len() != k {
            return Err(ReliabilityError::DimensionMismatch(format!(
                "corr_matrix row {i} has length {}, expected {k}",
                row.len()
            )));
        }
        for (j, &val) in row.iter().enumerate() {
            if !val.is_finite() {
                return Err(ReliabilityError::InvalidParameter {
                    name: "corr_matrix",
                    reason: format!("entry ({i}, {j}) is not finite"),
                });
            }
            if val < -1.0 - CORR_MATRIX_TOL || val > 1.0 + CORR_MATRIX_TOL {
                return Err(ReliabilityError::InvalidParameter {
                    name: "corr_matrix",
                    reason: format!("entry ({i}, {j}) = {val} is outside [-1, 1]"),
                });
            }
            if i == j && (val - 1.0).abs() > CORR_MATRIX_TOL {
                return Err(ReliabilityError::InvalidParameter {
                    name: "corr_matrix",
                    reason: format!("diagonal entry ({i}, {i}) = {val} must be 1.0"),
                });
            }
            if (val - corr_matrix[j][i]).abs() > CORR_MATRIX_TOL {
                return Err(ReliabilityError::InvalidParameter {
                    name: "corr_matrix",
                    reason: format!("matrix is not symmetric at ({i}, {j})"),
                });
            }
        }
    }
    Ok(k)
}

/// Variance-inflation effective sample size from a `k x k` correlation matrix `R`:
/// `n_eff = k^2 / (1^T R 1)`.
pub fn correlation_effective_sample_size_vif(
    corr_matrix: &[Vec<f64>],
) -> Result<f64, ReliabilityError> {
    let k = validate_correlation_matrix(corr_matrix)?;
    let total: f64 = corr_matrix.iter().flat_map(|r| r.iter()).sum();
    if total <= SINGULAR_PIVOT_EPS {
        return Err(ReliabilityError::InvalidParameter {
            name: "corr_matrix",
            reason: format!("quadratic form 1^T R 1 must be > 0, got {total}"),
        });
    }
    let kf = k as f64;
    Ok((kf * kf) / total)
}

/// Generalized least squares (GLS) effective sample size from a `k x k` correlation
/// matrix `R`: `n_eff = 1^T (R + lambda * I)^(-1) 1`.
///
/// Pass `ridge_lambda == 0.0` for exact unregularized inversion (returns
/// `ReliabilityError::SingularMatrix` if `R` is rank-deficient), or a small
/// positive value such as `DEFAULT_RIDGE_LAMBDA` for ridge regularization.
pub fn correlation_effective_sample_size_gls(
    corr_matrix: &[Vec<f64>],
    ridge_lambda: f64,
) -> Result<f64, ReliabilityError> {
    let k = validate_correlation_matrix(corr_matrix)?;
    if !ridge_lambda.is_finite() || ridge_lambda < 0.0 {
        return Err(ReliabilityError::InvalidParameter {
            name: "ridge_lambda",
            reason: format!("must be finite and >= 0, got {ridge_lambda}"),
        });
    }
    let mut reg = corr_matrix.to_vec();
    for (i, row) in reg.iter_mut().enumerate() {
        row[i] += ridge_lambda;
    }
    let ones = vec![1.0; k];
    let x = solve_linear_system(&reg, &ones)?;
    Ok(x.into_iter().sum())
}

/// Compute per-voter `1 / sqrt(m_f)` weights where `m_f` is the number of voters
/// sharing the same normalized `model_family`.
pub fn family_discount_weights(model_families: &[&str]) -> Result<Vec<f64>, ReliabilityError> {
    if model_families.is_empty() {
        return Err(ReliabilityError::EmptyInput("model_families"));
    }
    let mut normalized = Vec::with_capacity(model_families.len());
    let mut counts: HashMap<String, usize> = HashMap::new();
    for &raw in model_families {
        let fam = normalize_family(raw)?;
        *counts.entry(fam.clone()).or_insert(0) += 1;
        normalized.push(fam);
    }
    Ok(normalized
        .into_iter()
        .map(|fam| 1.0 / (counts[&fam] as f64).sqrt())
        .collect())
}

/// Sum of `1 / sqrt(m_f)` weights across voters (`sum_f sqrt(m_f)`).
///
/// Example: 9 voters from 1 family yield `3.0`; 9 voters from 9 distinct families yield `9.0`.
pub fn family_effective_multiplier(model_families: &[&str]) -> Result<f64, ReliabilityError> {
    let weights = family_discount_weights(model_families)?;
    Ok(weights.into_iter().sum())
}

// ---------------------------------------------------------------------------
// 4. Cost-Aware Bayesian Log-Odds + Wald-SPRT Governor
// ---------------------------------------------------------------------------

/// Sequential decision emitted by the Wald-SPRT stopping governor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SprtDecision {
    Accept,
    Reject,
    Continue,
}

impl SprtDecision {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Accept => "accept",
            Self::Reject => "reject",
            Self::Continue => "continue",
        }
    }
}

/// Configuration for the cost-aware Wald-SPRT stopping governor.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SprtConfig {
    /// Target false-positive rate (Type I error), strictly in `(0, 1)`.
    pub alpha: f64,
    /// Target false-negative rate (Type II error), strictly in `(0, 1)`.
    pub beta: f64,
    /// Prior probability of hypothesis `H_1` (valid/accept), strictly in `(0, 1)`.
    pub prior_prob: f64,
    /// Relative penalty of a false positive (`H_1` accepted when `H_0` holds).
    pub cost_fp: f64,
    /// Relative penalty of a false negative (`H_0` accepted when `H_1` holds).
    pub cost_fn: f64,
}

impl SprtConfig {
    /// Validate SPRT error rates, prior probability, and asymmetric error costs.
    pub fn validate(&self) -> Result<(), ReliabilityError> {
        validate_strict_prob("alpha", self.alpha)?;
        validate_strict_prob("beta", self.beta)?;
        if self.alpha + self.beta >= 1.0 {
            return Err(ReliabilityError::InvalidParameter {
                name: "alpha+beta",
                reason: format!(
                    "must satisfy alpha + beta < 1.0, got {}",
                    self.alpha + self.beta
                ),
            });
        }
        validate_strict_prob("prior_prob", self.prior_prob)?;
        validate_positive_finite("cost_fp", self.cost_fp)?;
        validate_positive_finite("cost_fn", self.cost_fn)?;
        Ok(())
    }
}

/// Output of evaluating cumulative log-likelihood ratio against Wald-SPRT boundaries.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SprtEvaluation {
    pub decision: SprtDecision,
    pub cumulative_llr: f64,
    pub cost_adjusted_log_odds: f64,
    pub posterior_prob: f64,
    pub upper_boundary: f64,
    pub lower_boundary: f64,
    pub effective_upper_boundary: f64,
    pub effective_lower_boundary: f64,
    pub effective_sample_multiplier: Option<f64>,
}

/// Evaluate a precomputed cumulative LLR against cost- and prior-shifted Wald boundaries:
/// - `A = ln((1 - beta) / alpha)`
/// - `B = ln(beta / (1 - alpha))`
/// - `shift = ln(cost_fp / cost_fn) - logit(prior_prob)`
/// - `A_eff = A + shift`, `B_eff = B + shift`
pub fn evaluate_sprt_llr(
    config: &SprtConfig,
    cumulative_llr: f64,
) -> Result<SprtEvaluation, ReliabilityError> {
    config.validate()?;
    if !cumulative_llr.is_finite() {
        return Err(ReliabilityError::InvalidParameter {
            name: "cumulative_llr",
            reason: format!("must be finite, got {cumulative_llr}"),
        });
    }

    let upper_boundary = ((1.0 - config.beta) / config.alpha).ln();
    let lower_boundary = (config.beta / (1.0 - config.alpha)).ln();
    let cost_log_ratio = (config.cost_fp / config.cost_fn).ln();
    let prior_log_odds = logit(config.prior_prob);
    let shift = cost_log_ratio - prior_log_odds;
    let effective_upper_boundary = upper_boundary + shift;
    let effective_lower_boundary = lower_boundary + shift;

    let cost_adjusted_log_odds = prior_log_odds - cost_log_ratio + cumulative_llr;
    let posterior_prob = sigmoid(prior_log_odds + cumulative_llr);

    let decision = if cumulative_llr >= effective_upper_boundary {
        SprtDecision::Accept
    } else if cumulative_llr <= effective_lower_boundary {
        SprtDecision::Reject
    } else {
        SprtDecision::Continue
    };

    Ok(SprtEvaluation {
        decision,
        cumulative_llr,
        cost_adjusted_log_odds,
        posterior_prob,
        upper_boundary,
        lower_boundary,
        effective_upper_boundary,
        effective_lower_boundary,
        effective_sample_multiplier: None,
    })
}

/// Aggregate calibrated votes (optionally with `1 / sqrt(m_f)` family discounting)
/// and evaluate the resulting cumulative LLR with the cost-aware Wald-SPRT governor.
pub fn evaluate_sprt_votes(
    config: &SprtConfig,
    votes: &[CalibratedVote],
    apply_family_discount: bool,
) -> Result<SprtEvaluation, ReliabilityError> {
    config.validate()?;
    let agg = aggregate_calibrated_votes(config.prior_prob, votes, apply_family_discount)?;
    let mut eval = evaluate_sprt_llr(config, agg.discounted_llr)?;
    eval.effective_sample_multiplier = Some(agg.effective_multiplier);
    Ok(eval)
}

// ---------------------------------------------------------------------------
// 5. Split-Conformal Abstention & Conformal Error Attribution
// ---------------------------------------------------------------------------

/// Compute the finite-sample split-conformal quantile at miscoverage level `alpha`:
/// rank `k = ceil((n + 1) * (1 - alpha))`, returning `sorted[k - 1]` (1-indexed) or
/// `f64::INFINITY` whenever `k > n` (including `n == 0`).
pub fn conformal_quantile(
    calibration_scores: &[f64],
    alpha: f64,
) -> Result<f64, ReliabilityError> {
    validate_strict_prob("alpha", alpha)?;
    for (i, &score) in calibration_scores.iter().enumerate() {
        if !score.is_finite() {
            return Err(ReliabilityError::InvalidParameter {
                name: "calibration_scores",
                reason: format!("score at index {i} is not finite: {score}"),
            });
        }
    }

    let n = calibration_scores.len();
    if n == 0 {
        return Ok(f64::INFINITY);
    }
    let raw_rank = ((n + 1) as f64) * (1.0 - alpha);
    let rounded = raw_rank.round();
    let k = if (raw_rank - rounded).abs() <= RANK_ROUND_TOL {
        rounded as usize
    } else {
        raw_rank.ceil() as usize
    };
    if k == 0 {
        return Ok(f64::NEG_INFINITY);
    }
    if k > n {
        return Ok(f64::INFINITY);
    }

    let mut sorted = calibration_scores.to_vec();
    sorted.sort_by(|a, b| a.total_cmp(b));
    Ok(sorted[k - 1])
}

/// Multiclass split-conformal prediction set `C(x) = { c : 1 - p_c <= quantile }`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ConformalPredictionSet {
    pub quantile: f64,
    pub included_classes: Vec<usize>,
    pub nonconformity_scores: Vec<f64>,
    pub should_abstain: bool,
    pub predicted_class: Option<usize>,
}

/// Construct the split-conformal prediction set from calibrated class probabilities.
///
/// Abstains (`should_abstain == true`) whenever the set size is not strictly `1`
/// (i.e., empty set indicating distribution shift, or multi-label set indicating ambiguity).
pub fn conformal_prediction_set(
    class_probs: &[f64],
    quantile: f64,
) -> Result<ConformalPredictionSet, ReliabilityError> {
    if class_probs.is_empty() {
        return Err(ReliabilityError::EmptyInput("class_probs"));
    }
    if quantile.is_nan() {
        return Err(ReliabilityError::InvalidParameter {
            name: "quantile",
            reason: "must not be NaN".to_string(),
        });
    }
    let mut sum = 0.0;
    for &p in class_probs {
        validate_unit_prob("class_probs", p)?;
        sum += p;
    }
    if (sum - 1.0).abs() > 1e-6 {
        return Err(ReliabilityError::InvalidParameter {
            name: "class_probs",
            reason: format!("probabilities must sum to 1.0, got {sum}"),
        });
    }

    let nonconformity_scores: Vec<f64> = class_probs.iter().map(|&p| 1.0 - p).collect();
    let included_classes: Vec<usize> = nonconformity_scores
        .iter()
        .enumerate()
        .filter_map(|(idx, &score)| if score <= quantile { Some(idx) } else { None })
        .collect();
    let should_abstain = included_classes.len() != 1;
    let predicted_class = if should_abstain {
        None
    } else {
        Some(included_classes[0])
    };

    Ok(ConformalPredictionSet {
        quantile,
        included_classes,
        nonconformity_scores,
        should_abstain,
        predicted_class,
    })
}

/// Binary split-conformal abstention decision (class 0 = Reject, class 1 = Accept).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ConformalBinaryDecision {
    pub quantile: f64,
    pub posterior_prob: f64,
    pub score_accept: f64,
    pub score_reject: f64,
    pub prediction_set_size: usize,
    pub should_abstain: bool,
    pub decision: Option<bool>,
}

/// Compute a binary split-conformal decision from `P(Accept)` and calibration scores.
pub fn conformal_binary_decision(
    posterior_prob: f64,
    calibration_scores: &[f64],
    alpha: f64,
) -> Result<ConformalBinaryDecision, ReliabilityError> {
    validate_unit_prob("posterior_prob", posterior_prob)?;
    let quantile = conformal_quantile(calibration_scores, alpha)?;
    let set = conformal_prediction_set(&[1.0 - posterior_prob, posterior_prob], quantile)?;
    let decision = set.predicted_class.map(|c| c == 1);
    Ok(ConformalBinaryDecision {
        quantile,
        posterior_prob,
        score_accept: set.nonconformity_scores[1],
        score_reject: set.nonconformity_scores[0],
        prediction_set_size: set.included_classes.len(),
        should_abstain: set.should_abstain,
        decision,
    })
}

/// Return `true` when split-conformal prediction must abstain at level `alpha`.
pub fn should_abstain(
    class_probs: &[f64],
    calibration_scores: &[f64],
    alpha: f64,
) -> Result<bool, ReliabilityError> {
    let quantile = conformal_quantile(calibration_scores, alpha)?;
    Ok(conformal_prediction_set(class_probs, quantile)?.should_abstain)
}

/// Per-agent nonconformity observation and historical calibration reference scores.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AgentConformalTrace {
    pub agent_id: String,
    pub observed_score: f64,
    pub calibration_scores: Vec<f64>,
}

/// Per-agent conformal p-value, surprisal, and normalized error-attribution share.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AgentErrorAttribution {
    pub agent_id: String,
    pub observed_score: f64,
    pub calibration_quantile: f64,
    pub conformal_p_value: f64,
    pub surprise: f64,
    pub attribution_share: f64,
    pub exceeded_quantile: bool,
}

/// Attribute a workflow failure across participating agents using conformal p-values
/// `p_i = (1 + #{s in cal_i : s >= r_i}) / (|cal_i| + 1)` and normalized surprisal `-ln(p_i)`.
pub fn conformal_error_attribution(
    traces: &[AgentConformalTrace],
    alpha: f64,
) -> Result<Vec<AgentErrorAttribution>, ReliabilityError> {
    validate_strict_prob("alpha", alpha)?;
    if traces.is_empty() {
        return Err(ReliabilityError::EmptyInput("traces"));
    }

    let mut interim = Vec::with_capacity(traces.len());
    let mut total_surprise = 0.0;
    for trace in traces {
        if !trace.observed_score.is_finite() {
            return Err(ReliabilityError::InvalidParameter {
                name: "observed_score",
                reason: format!(
                    "agent '{}' observed_score is not finite: {}",
                    trace.agent_id, trace.observed_score
                ),
            });
        }
        let quantile = conformal_quantile(&trace.calibration_scores, alpha)?;
        let n = trace.calibration_scores.len();
        let ge_count = trace
            .calibration_scores
            .iter()
            .filter(|&&s| s >= trace.observed_score)
            .count();
        let p_value = (1.0 + ge_count as f64) / ((n + 1) as f64);
        let surprise = -p_value.ln();
        total_surprise += surprise;
        interim.push((trace, quantile, p_value, surprise));
    }

    let uniform = 1.0 / (traces.len() as f64);
    Ok(interim
        .into_iter()
        .map(
            |(trace, calibration_quantile, conformal_p_value, surprise)| {
                let attribution_share = if total_surprise > 0.0 {
                    surprise / total_surprise
                } else {
                    uniform
                };
                AgentErrorAttribution {
                    agent_id: trace.agent_id.clone(),
                    observed_score: trace.observed_score,
                    calibration_quantile,
                    conformal_p_value,
                    surprise,
                    attribution_share,
                    exceeded_quantile: trace.observed_score > calibration_quantile,
                }
            },
        )
        .collect())
}

// ---------------------------------------------------------------------------
// 6. Pure-Rust Linear Algebra & Absorbing DTMC Solver
// ---------------------------------------------------------------------------

/// Solve the dense square linear system `A x = b` via Gaussian elimination with
/// partial pivoting. Returns `ReliabilityError::SingularMatrix` if any pivot magnitude
/// falls below `SINGULAR_PIVOT_EPS`.
pub fn solve_linear_system(a: &[Vec<f64>], b: &[f64]) -> Result<Vec<f64>, ReliabilityError> {
    let n = a.len();
    if n == 0 {
        return Err(ReliabilityError::EmptyInput("a"));
    }
    if b.len() != n {
        return Err(ReliabilityError::DimensionMismatch(format!(
            "vector b length {} does not match matrix size {n}",
            b.len()
        )));
    }
    let mut mat = vec![vec![0.0; n + 1]; n];
    for (i, row) in a.iter().enumerate() {
        if row.len() != n {
            return Err(ReliabilityError::DimensionMismatch(format!(
                "matrix row {i} length {} does not match {n}",
                row.len()
            )));
        }
        if !b[i].is_finite() {
            return Err(ReliabilityError::InvalidParameter {
                name: "b",
                reason: format!("entry {i} is not finite"),
            });
        }
        for (j, &val) in row.iter().enumerate() {
            if !val.is_finite() {
                return Err(ReliabilityError::InvalidParameter {
                    name: "a",
                    reason: format!("entry ({i}, {j}) is not finite"),
                });
            }
            mat[i][j] = val;
        }
        mat[i][n] = b[i];
    }

    for col in 0..n {
        let mut pivot_row = col;
        let mut pivot_abs = mat[col][col].abs();
        for (r, row) in mat.iter().enumerate().skip(col + 1) {
            let cand = row[col].abs();
            if cand > pivot_abs {
                pivot_abs = cand;
                pivot_row = r;
            }
        }
        if pivot_abs < SINGULAR_PIVOT_EPS || !pivot_abs.is_finite() {
            return Err(ReliabilityError::SingularMatrix {
                column: col,
                pivot_abs,
            });
        }
        if pivot_row != col {
            mat.swap(col, pivot_row);
        }

        let pivot_val = mat[col][col];
        let pivot_row_tail = mat[col][(col + 1)..=n].to_vec();
        for row in mat.iter_mut().take(n).skip(col + 1) {
            let factor = row[col] / pivot_val;
            row[col] = 0.0;
            for (dst, src) in row[(col + 1)..=n].iter_mut().zip(&pivot_row_tail) {
                *dst -= factor * src;
            }
        }
    }

    let mut x = vec![0.0; n];
    for i in (0..n).rev() {
        let mut rhs = mat[i][n];
        for (j, &xj) in x.iter().enumerate().skip(i + 1) {
            rhs -= mat[i][j] * xj;
        }
        x[i] = rhs / mat[i][i];
    }
    Ok(x)
}

/// Invert a dense square matrix `A` via Gauss-Jordan elimination on `[A | I]` with
/// partial pivoting. Returns `ReliabilityError::SingularMatrix` if singular/ill-conditioned.
pub fn invert_matrix(a: &[Vec<f64>]) -> Result<Vec<Vec<f64>>, ReliabilityError> {
    let n = a.len();
    if n == 0 {
        return Err(ReliabilityError::EmptyInput("a"));
    }
    let width = 2 * n;
    let mut aug = vec![vec![0.0; width]; n];
    for (i, row) in a.iter().enumerate() {
        if row.len() != n {
            return Err(ReliabilityError::DimensionMismatch(format!(
                "matrix row {i} length {} does not match {n}",
                row.len()
            )));
        }
        for (j, &val) in row.iter().enumerate() {
            if !val.is_finite() {
                return Err(ReliabilityError::InvalidParameter {
                    name: "a",
                    reason: format!("entry ({i}, {j}) is not finite"),
                });
            }
            aug[i][j] = val;
        }
        aug[i][n + i] = 1.0;
    }

    for col in 0..n {
        let mut pivot_row = col;
        let mut pivot_abs = aug[col][col].abs();
        for (r, row) in aug.iter().enumerate().skip(col + 1) {
            let cand = row[col].abs();
            if cand > pivot_abs {
                pivot_abs = cand;
                pivot_row = r;
            }
        }
        if pivot_abs < SINGULAR_PIVOT_EPS || !pivot_abs.is_finite() {
            return Err(ReliabilityError::SingularMatrix {
                column: col,
                pivot_abs,
            });
        }
        if pivot_row != col {
            aug.swap(col, pivot_row);
        }

        let pivot_val = aug[col][col];
        for entry in &mut aug[col][col..width] {
            *entry /= pivot_val;
        }

        for r in 0..n {
            if r == col {
                continue;
            }
            let factor = aug[r][col];
            if factor == 0.0 {
                continue;
            }
            aug[r][col] = 0.0;
            let pivot_snapshot: Vec<f64> = aug[col][(col + 1)..width].to_vec();
            for (offset, pv) in pivot_snapshot.into_iter().enumerate() {
                aug[r][col + 1 + offset] -= factor * pv;
            }
        }
    }

    Ok(aug.into_iter().map(|row| row[n..width].to_vec()).collect())
}

/// Solution of an absorbing Discrete-Time Markov Chain in canonical form.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AbsorbingDtmcSolution {
    /// Fundamental matrix `N = (I - Q)^(-1)` (`t x t`).
    pub fundamental_matrix: Vec<Vec<f64>>,
    /// Expected number of steps before absorption from each transient state (`t = N * 1`).
    pub expected_steps: Vec<f64>,
    /// Absorption probability matrix `B = N * R` (`t x a`).
    pub absorption_probs: Vec<Vec<f64>>,
}

impl AbsorbingDtmcSolution {
    /// Return the probability of reaching `absorbing_state` starting from `initial_state`.
    pub fn absorption_prob(
        &self,
        initial_state: usize,
        absorbing_state: usize,
    ) -> Result<f64, ReliabilityError> {
        self.absorption_probs
            .get(initial_state)
            .and_then(|row| row.get(absorbing_state))
            .copied()
            .ok_or_else(|| {
                ReliabilityError::DimensionMismatch(format!(
                    "state index ({initial_state}, {absorbing_state}) out of bounds"
                ))
            })
    }

    /// Return expected transitions until absorption starting from `initial_state`.
    pub fn expected_steps_from(&self, initial_state: usize) -> Result<f64, ReliabilityError> {
        self.expected_steps
            .get(initial_state)
            .copied()
            .ok_or_else(|| {
                ReliabilityError::DimensionMismatch(format!(
                    "initial_state index {initial_state} out of bounds"
                ))
            })
    }
}

/// Solve an absorbing DTMC with transient submatrix `Q` (`t x t`) and transient-to-absorbing
/// transition matrix `R` (`t x a`).
///
/// Validates non-negativity, finiteness, and row stochasticity (`sum_j Q_ij + sum_k R_ik = 1`).
/// Returns `ReliabilityError::SingularMatrix` if `I - Q` is singular (e.g., closed transient cycle).
pub fn solve_absorbing_dtmc(
    q: &[Vec<f64>],
    r: &[Vec<f64>],
) -> Result<AbsorbingDtmcSolution, ReliabilityError> {
    let t = q.len();
    if t == 0 {
        return Err(ReliabilityError::EmptyInput("q"));
    }
    if r.len() != t {
        return Err(ReliabilityError::DimensionMismatch(format!(
            "matrix R has {r_len} rows, expected {t}",
            r_len = r.len()
        )));
    }
    let a = r[0].len();
    if a == 0 {
        return Err(ReliabilityError::EmptyInput("r[0]"));
    }

    for i in 0..t {
        if q[i].len() != t {
            return Err(ReliabilityError::DimensionMismatch(format!(
                "matrix Q row {i} has length {}, expected {t}",
                q[i].len()
            )));
        }
        if r[i].len() != a {
            return Err(ReliabilityError::DimensionMismatch(format!(
                "matrix R row {i} has length {}, expected {a}",
                r[i].len()
            )));
        }
        let mut row_sum = 0.0;
        for (j, &qij) in q[i].iter().enumerate() {
            if !qij.is_finite() || qij < 0.0 {
                return Err(ReliabilityError::InvalidMarkovMatrix(format!(
                    "Q[{i}][{j}] must be finite and >= 0, got {qij}"
                )));
            }
            row_sum += qij;
        }
        for (k, &rik) in r[i].iter().enumerate() {
            if !rik.is_finite() || rik < 0.0 {
                return Err(ReliabilityError::InvalidMarkovMatrix(format!(
                    "R[{i}][{k}] must be finite and >= 0, got {rik}"
                )));
            }
            row_sum += rik;
        }
        if (row_sum - 1.0).abs() > MARKOV_ROW_SUM_TOL {
            return Err(ReliabilityError::InvalidMarkovMatrix(format!(
                "row {i} probability sum must equal 1.0, got {row_sum}"
            )));
        }
    }

    let mut i_minus_q = vec![vec![0.0; t]; t];
    for i in 0..t {
        for j in 0..t {
            i_minus_q[i][j] = if i == j { 1.0 - q[i][j] } else { -q[i][j] };
        }
    }

    let mut fundamental_matrix = invert_matrix(&i_minus_q)?;
    for (i, row) in fundamental_matrix.iter_mut().enumerate() {
        for (j, val) in row.iter_mut().enumerate() {
            if *val < -MARKOV_ROW_SUM_TOL {
                return Err(ReliabilityError::InvalidMarkovMatrix(format!(
                    "fundamental matrix entry N[{i}][{j}] = {val} is negative; chain may not be absorbing"
                )));
            }
            if *val < 0.0 {
                *val = 0.0;
            }
        }
    }

    let expected_steps: Vec<f64> = fundamental_matrix
        .iter()
        .map(|row| row.iter().sum())
        .collect();

    let mut absorption_probs = vec![vec![0.0; a]; t];
    for i in 0..t {
        for k in 0..a {
            let mut sum = 0.0;
            for j in 0..t {
                sum += fundamental_matrix[i][j] * r[j][k];
            }
            absorption_probs[i][k] = sum.clamp(0.0, 1.0);
        }
    }

    Ok(AbsorbingDtmcSolution {
        fundamental_matrix,
        expected_steps,
        absorption_probs,
    })
}

// ---------------------------------------------------------------------------
// Unit Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn approx_eq(a: f64, b: f64, tol: f64) {
        assert!(
            (a - b).abs() <= tol,
            "expected {a} to be within {tol} of {b} (diff = {})",
            (a - b).abs()
        );
    }

    #[test]
    fn blind_commit_reveal_round_trip_and_tamper_rejection() {
        let reveal = BlindVoteReveal {
            voter_id: "verifier_1".into(),
            model_family: "Anthropic".into(),
            vote: true,
            confidence: 0.875,
            nonce: "nonce-001".into(),
            salt: "salt-xyz".into(),
        };
        let commitment = commit_vote(&reveal).unwrap();
        assert_eq!(commitment.commitment_hash.len(), 64);

        // Deterministic output and -0.0 normalization.
        let h_pos_zero = compute_commitment_hash(false, 0.0, "n1", "s1").unwrap();
        let h_neg_zero = compute_commitment_hash(false, -0.0, "n1", "s1").unwrap();
        assert_eq!(h_pos_zero, h_neg_zero);

        // Valid verification succeeds even with different family casing.
        let mut reveal_cased = reveal.clone();
        reveal_cased.model_family = " anthropic ".into();
        verify_blind_reveal(&commitment, &reveal_cased).unwrap();

        // Tampering any field must fail verification.
        let mut tampered_vote = reveal.clone();
        tampered_vote.vote = false;
        assert!(matches!(
            verify_blind_reveal(&commitment, &tampered_vote),
            Err(ReliabilityError::CommitmentMismatch(_))
        ));

        let mut tampered_conf = reveal.clone();
        tampered_conf.confidence = 0.876;
        assert!(matches!(
            verify_blind_reveal(&commitment, &tampered_conf),
            Err(ReliabilityError::CommitmentMismatch(_))
        ));

        let mut tampered_nonce = reveal.clone();
        tampered_nonce.nonce = "nonce-002".into();
        assert!(matches!(
            verify_blind_reveal(&commitment, &tampered_nonce),
            Err(ReliabilityError::CommitmentMismatch(_))
        ));

        let mut tampered_salt = reveal.clone();
        tampered_salt.salt = "salt-other".into();
        assert!(matches!(
            verify_blind_reveal(&commitment, &tampered_salt),
            Err(ReliabilityError::CommitmentMismatch(_))
        ));

        let mut tampered_voter = reveal.clone();
        tampered_voter.voter_id = "verifier_2".into();
        assert!(matches!(
            verify_blind_reveal(&commitment, &tampered_voter),
            Err(ReliabilityError::CommitmentMismatch(_))
        ));

        let mut tampered_family = reveal.clone();
        tampered_family.model_family = "openai".into();
        assert!(matches!(
            verify_blind_reveal(&commitment, &tampered_family),
            Err(ReliabilityError::CommitmentMismatch(_))
        ));

        // Delimiter injection is rejected before hashing.
        assert!(compute_commitment_hash(true, 0.5, "bad|nonce", "s").is_err());
        assert!(compute_commitment_hash(true, 0.5, "ok", "bad|salt").is_err());
        assert!(compute_commitment_hash(true, 0.5, "   ", "s").is_err());
        assert!(compute_commitment_hash(true, 1.01, "n", "s").is_err());
    }

    #[test]
    fn beta_binomial_dawid_skene_weights_accurate_random_and_adversarial() {
        let mut expert = BetaBinomialCalibration::uniform();
        expert.update_counts(90, 10, 90, 10);
        approx_eq(expert.expected_sensitivity(), 91.0 / 102.0, 1e-12);
        approx_eq(expert.expected_specificity(), 91.0 / 102.0, 1e-12);
        assert_eq!(expert.sample_count, 200);

        let random_judge = BetaBinomialCalibration::new(50.0, 50.0, 50.0, 50.0, 200).unwrap();
        approx_eq(random_judge.vote_llr(true), 0.0, 1e-12);
        approx_eq(random_judge.vote_llr(false), 0.0, 1e-12);

        let adversarial = BetaBinomialCalibration::new(10.0, 90.0, 10.0, 90.0, 200).unwrap();
        // A "true" vote from a consistently inverted judge is evidence FOR false.
        assert!(adversarial.vote_llr(true) < -2.0);
        assert!(adversarial.vote_llr(false) > 2.0);

        let rubber_stamp = BetaBinomialCalibration::new(99.0, 1.0, 1.0, 99.0, 200).unwrap();
        approx_eq(rubber_stamp.vote_llr(true), 0.0, 1e-12);

        let votes = vec![
            CalibratedVote {
                voter_id: "expert".into(),
                model_family: "anthropic".into(),
                vote: true,
                calibration: expert,
            },
            CalibratedVote {
                voter_id: "random".into(),
                model_family: "openai".into(),
                vote: false,
                calibration: random_judge,
            },
            CalibratedVote {
                voter_id: "adversarial".into(),
                model_family: "google".into(),
                vote: false,
                calibration: adversarial,
            },
        ];
        let agg = dawid_skene_posterior(0.5, &votes).unwrap();
        assert!(agg.posterior_prob > 0.98);
        approx_eq(agg.effective_multiplier, 3.0, 1e-12);
    }

    #[test]
    fn dawid_skene_em_separates_reliable_and_adversarial_annotators() {
        // Ground truth: first 10 items true, last 10 items false.
        // Annotators 0 & 1 match ground truth; annotator 2 is inverted; annotator 3 flips.
        let mut matrix = Vec::new();
        for i in 0..20 {
            let truth = i < 10;
            let a0 = Some(truth);
            let a1 = Some(if i == 3 { !truth } else { truth });
            let a2 = Some(!truth);
            let a3 = Some(i % 2 == 0);
            matrix.push(vec![a0, a1, a2, a3]);
        }

        let res = dawid_skene_em(&matrix, None, 100, 1e-8).unwrap();
        assert!(res.converged);
        assert!(res.prevalence > 0.35 && res.prevalence < 0.65);

        for (i, &p) in res.item_posteriors.iter().enumerate() {
            if i < 10 {
                assert!(p > 0.85, "item {i} should be strongly positive, got {p}");
            } else {
                assert!(p < 0.15, "item {i} should be strongly negative, got {p}");
            }
        }
        assert!(res.annotator_calibrations[0].expected_sensitivity() > 0.85);
        assert!(res.annotator_calibrations[1].expected_sensitivity() > 0.75);
        assert!(res.annotator_calibrations[2].expected_sensitivity() < 0.20);
        assert!(
            (res.annotator_calibrations[3].expected_sensitivity() - 0.5).abs() < 0.15,
            "random annotator sensitivity should be near 0.5"
        );
    }

    #[test]
    fn correlation_discounting_and_kish_n_eff_collapse() {
        // Equal weights retain full sample size; skewed weights collapse.
        approx_eq(kish_effective_sample_size(&[1.0; 9]).unwrap(), 9.0, 1e-12);
        let skewed = [10.0, 1.0, 1.0, 1.0];
        approx_eq(
            kish_effective_sample_size(&skewed).unwrap(),
            169.0 / 103.0,
            1e-12,
        );

        // 9 equicorrelated judges at rho = 0.391 collapse to ~2.18 effective votes.
        let k = 9;
        let rho = 0.391;
        let eq_neff = equicorrelated_n_eff(k, rho).unwrap();
        approx_eq(eq_neff, 2.180232558, 1e-6);

        let corr: Vec<Vec<f64>> = (0..k)
            .map(|i| (0..k).map(|j| if i == j { 1.0 } else { rho }).collect())
            .collect();
        approx_eq(
            correlation_effective_sample_size_vif(&corr).unwrap(),
            eq_neff,
            1e-10,
        );
        approx_eq(
            correlation_effective_sample_size_gls(&corr, 0.0).unwrap(),
            eq_neff,
            1e-10,
        );

        // Perfectly correlated 2x2 matrix is singular without ridge, invertible with ridge.
        let singular_corr = vec![vec![1.0, 1.0], vec![1.0, 1.0]];
        assert!(matches!(
            correlation_effective_sample_size_gls(&singular_corr, 0.0),
            Err(ReliabilityError::SingularMatrix { .. })
        ));
        let reg_neff =
            correlation_effective_sample_size_gls(&singular_corr, DEFAULT_RIDGE_LAMBDA).unwrap();
        approx_eq(reg_neff, 1.0, 1e-5);

        // Same-family 1 / sqrt(m) discounting: 9 same-family judges -> 3.0 vs 9 distinct -> 9.0.
        let same_fam = [
            "anthropic",
            "Anthropic",
            " anthropic ",
            "ANTHROPIC",
            "anthropic",
            "anthropic",
            "anthropic",
            "anthropic",
            "anthropic",
        ];
        approx_eq(family_effective_multiplier(&same_fam).unwrap(), 3.0, 1e-12);

        let distinct_fam = ["f1", "f2", "f3", "f4", "f5", "f6", "f7", "f8", "f9"];
        approx_eq(
            family_effective_multiplier(&distinct_fam).unwrap(),
            9.0,
            1e-12,
        );

        // Discounted posterior is strictly less overconfident than undiscounted posterior.
        let cal = BetaBinomialCalibration::new(8.0, 2.0, 8.0, 2.0, 16).unwrap();
        let votes: Vec<CalibratedVote> = same_fam
            .iter()
            .enumerate()
            .map(|(i, fam)| CalibratedVote {
                voter_id: format!("j{i}"),
                model_family: (*fam).into(),
                vote: true,
                calibration: cal,
            })
            .collect();
        let raw = dawid_skene_posterior(0.5, &votes).unwrap();
        let disc = dawid_skene_family_discounted_posterior(0.5, &votes).unwrap();
        approx_eq(disc.effective_multiplier, 3.0, 1e-12);
        approx_eq(disc.discounted_llr, raw.raw_llr / 3.0, 1e-12);
        assert!(disc.posterior_prob < raw.posterior_prob);
    }

    #[test]
    fn wald_sprt_decisions_and_asymmetric_cost_shift() {
        let sym = SprtConfig {
            alpha: 0.05,
            beta: 0.05,
            prior_prob: 0.5,
            cost_fp: 1.0,
            cost_fn: 1.0,
        };
        let expected_a = (0.95_f64 / 0.05_f64).ln();
        let expected_b = (0.05_f64 / 0.95_f64).ln();

        let accept = evaluate_sprt_llr(&sym, 3.2).unwrap();
        assert_eq!(accept.decision, SprtDecision::Accept);
        approx_eq(accept.upper_boundary, expected_a, 1e-12);
        approx_eq(accept.lower_boundary, expected_b, 1e-12);

        let cont = evaluate_sprt_llr(&sym, 0.5).unwrap();
        assert_eq!(cont.decision, SprtDecision::Continue);

        let reject = evaluate_sprt_llr(&sym, -3.2).unwrap();
        assert_eq!(reject.decision, SprtDecision::Reject);

        // Asymmetric cost (c_fp = 10, c_fn = 1) shifts boundaries upward by ln(10) ~ 2.3026,
        // turning the marginal symmetric Accept (llr = 3.2) into Continue.
        let high_fp_cost = SprtConfig {
            cost_fp: 10.0,
            cost_fn: 1.0,
            ..sym
        };
        let shifted = evaluate_sprt_llr(&high_fp_cost, 3.2).unwrap();
        assert_eq!(shifted.decision, SprtDecision::Continue);
        approx_eq(
            shifted.effective_upper_boundary,
            expected_a + 10.0_f64.ln(),
            1e-12,
        );
        // Stronger evidence exceeds the shifted boundary.
        assert_eq!(
            evaluate_sprt_llr(&high_fp_cost, 5.5).unwrap().decision,
            SprtDecision::Accept
        );

        // Validation rejects alpha + beta >= 1.
        let invalid = SprtConfig {
            alpha: 0.6,
            beta: 0.5,
            ..sym
        };
        assert!(evaluate_sprt_llr(&invalid, 0.0).is_err());
    }

    #[test]
    fn split_conformal_quantiles_abstention_and_error_attribution() {
        // Empty calibration set -> +inf.
        assert_eq!(conformal_quantile(&[], 0.1).unwrap(), f64::INFINITY);

        // n = 10, alpha = 0.05 -> ceil(11 * 0.95) = 11 > 10 -> +inf.
        let cal10: Vec<f64> = (1..=10).map(|x| x as f64 / 10.0).collect();
        assert_eq!(conformal_quantile(&cal10, 0.05).unwrap(), f64::INFINITY);

        // n = 19, alpha = 0.05 -> ceil(20 * 0.95) = 19 -> max score.
        let cal19: Vec<f64> = (1..=19).map(|x| x as f64 / 20.0).collect();
        approx_eq(conformal_quantile(&cal19, 0.05).unwrap(), 19.0 / 20.0, 1e-12);

        // Decisive singleton set (does not abstain).
        let q = 0.2;
        let single = conformal_prediction_set(&[0.05, 0.95], q).unwrap();
        assert!(!single.should_abstain);
        assert_eq!(single.predicted_class, Some(1));

        // Ambiguous multi-label set (abstains).
        let multi = conformal_prediction_set(&[0.4, 0.6], 0.65).unwrap();
        assert!(multi.should_abstain);
        assert_eq!(multi.predicted_class, None);
        assert_eq!(multi.included_classes, vec![0, 1]);

        // Empty prediction set under distribution shift (abstains).
        let empty = conformal_prediction_set(&[0.45, 0.55], 0.2).unwrap();
        assert!(empty.should_abstain);
        assert!(empty.included_classes.is_empty());

        // Infinite quantile forces abstention on binary decision.
        let inf_dec = conformal_binary_decision(0.99, &cal10, 0.05).unwrap();
        assert!(inf_dec.should_abstain);
        assert_eq!(inf_dec.prediction_set_size, 2);

        // Error attribution assigns highest share and flag to the anomalous agent.
        let base_cal: Vec<f64> = (1..=19).map(|i| i as f64 * 0.02).collect(); // max 0.38
        let traces = vec![
            AgentConformalTrace {
                agent_id: "coder".into(),
                observed_score: 0.10,
                calibration_scores: base_cal.clone(),
            },
            AgentConformalTrace {
                agent_id: "verifier".into(),
                observed_score: 0.95,
                calibration_scores: base_cal,
            },
        ];
        let attrs = conformal_error_attribution(&traces, 0.1).unwrap();
        let sum_shares: f64 = attrs.iter().map(|a| a.attribution_share).sum();
        approx_eq(sum_shares, 1.0, 1e-12);
        assert!(!attrs[0].exceeded_quantile);
        assert!(attrs[1].exceeded_quantile);
        assert!(attrs[1].attribution_share > attrs[0].attribution_share);
    }

    #[test]
    fn absorbing_dtmc_matches_closed_form_and_rejects_singular() {
        // 1. Two-state retry loop: S0=Coding, S1=Verifying; A0=Verified, A1=FailedBudget.
        // S0 -> S1 (0.8), S0 -> A1 (0.2)
        // S1 -> S0 (0.3), S1 -> A0 (0.6), S1 -> A1 (0.1)
        let q = vec![vec![0.0, 0.8], vec![0.3, 0.0]];
        let r = vec![vec![0.0, 0.2], vec![0.6, 0.1]];
        let sol = solve_absorbing_dtmc(&q, &r).unwrap();

        // Exact N = (1 / 0.76) * [[1.0, 0.8], [0.3, 1.0]].
        let denom = 0.76;
        approx_eq(sol.fundamental_matrix[0][0], 1.0 / denom, 1e-12);
        approx_eq(sol.fundamental_matrix[0][1], 0.8 / denom, 1e-12);
        approx_eq(sol.fundamental_matrix[1][0], 0.3 / denom, 1e-12);
        approx_eq(sol.fundamental_matrix[1][1], 1.0 / denom, 1e-12);

        approx_eq(sol.expected_steps_from(0).unwrap(), 1.8 / denom, 1e-12);
        approx_eq(sol.expected_steps_from(1).unwrap(), 1.3 / denom, 1e-12);

        // P(Verified | start=Coding) = 0.48 / 0.76; P(FailedBudget | start=Coding) = 0.28 / 0.76.
        approx_eq(sol.absorption_prob(0, 0).unwrap(), 0.48 / denom, 1e-12);
        approx_eq(sol.absorption_prob(0, 1).unwrap(), 0.28 / denom, 1e-12);
        approx_eq(sol.absorption_prob(1, 0).unwrap(), 0.60 / denom, 1e-12);
        approx_eq(sol.absorption_prob(1, 1).unwrap(), 0.16 / denom, 1e-12);

        // 2. Classic fair Gambler's Ruin on states {1, 2, 3} with absorbing {0, 4}.
        let gr_q = vec![
            vec![0.0, 0.5, 0.0],
            vec![0.5, 0.0, 0.5],
            vec![0.0, 0.5, 0.0],
        ];
        let gr_r = vec![vec![0.5, 0.0], vec![0.0, 0.0], vec![0.0, 0.5]];
        let gr = solve_absorbing_dtmc(&gr_q, &gr_r).unwrap();
        approx_eq(gr.expected_steps_from(0).unwrap(), 3.0, 1e-12);
        approx_eq(gr.expected_steps_from(1).unwrap(), 4.0, 1e-12);
        approx_eq(gr.expected_steps_from(2).unwrap(), 3.0, 1e-12);
        approx_eq(gr.absorption_prob(0, 1).unwrap(), 0.25, 1e-12);
        approx_eq(gr.absorption_prob(1, 1).unwrap(), 0.50, 1e-12);
        approx_eq(gr.absorption_prob(2, 1).unwrap(), 0.75, 1e-12);

        // 3. Singular (I - Q): self-loop and closed transient cycle.
        let self_loop_q = vec![vec![1.0]];
        let self_loop_r = vec![vec![0.0]];
        assert!(matches!(
            solve_absorbing_dtmc(&self_loop_q, &self_loop_r),
            Err(ReliabilityError::SingularMatrix { .. })
        ));

        let cycle_q = vec![vec![0.0, 1.0], vec![1.0, 0.0]];
        let cycle_r = vec![vec![0.0], vec![0.0]];
        assert!(matches!(
            solve_absorbing_dtmc(&cycle_q, &cycle_r),
            Err(ReliabilityError::SingularMatrix { .. })
        ));

        // 4. Non-stochastic row sum rejected.
        let bad_r = vec![vec![0.5, 0.0], vec![0.6, 0.1]];
        assert!(matches!(
            solve_absorbing_dtmc(&q, &bad_r),
            Err(ReliabilityError::InvalidMarkovMatrix(_))
        ));
    }
}
