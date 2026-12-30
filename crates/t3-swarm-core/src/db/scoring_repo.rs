//! Anti-gaming Agent Scoring, Calibration & Blind Commit-Reveal repository.
//!
//! Combines:
//! - TrueSkill/Elo-style uncertainty-aware rating (`mu`, `sigma`, `conservative = mu - 2*sigma`),
//!   shrinking `sigma` only on positive verified outcomes so failures never raise ranking.
//! - Strictly proper scoring rules (`Brier`, clipped `Log Score`) via `workflow_evolver`.
//! - Beta-Binomial Dawid-Skene judge calibration (`agent_calibration`) with `1/sqrt(m)`
//!   same-model-family discounting and Wald-SPRT via `reliability`.
//! - Collusion-guarded leave-one-out peer prediction bonuses via `workflow_evolver`
//!   (applied strictly when predictions are explicitly supplied; never fabricated as `0.5`).
//! - Hard anti-gaming guardrails: canonical lowercase keys, no self-scoring, mandatory
//!   non-empty `evidence_ref`, swarm-scoped idempotent `event_ref` with payload conflict checks,
//!   bounded `difficulty_mu`, strict `round >= 1`, and blind-commit sealing after any reveal.

use rusqlite::{params, Connection, OptionalExtension, Row};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::db::SwarmDb;
use crate::domain::now_rfc3339;
use crate::error::CoreError;
use crate::ids::generate_prefixed_id;
use crate::reliability::{
    dawid_skene_family_discounted_posterior, evaluate_sprt_votes, verify_blind_reveal,
    BayesianAggregation, BetaBinomialCalibration, BlindVoteCommitment, BlindVoteReveal,
    CalibratedVote, ReliabilityEvalSnapshot, ReliabilityMethod, SprtConfig, SprtDecision,
    SprtEvaluation, PROB_EPS,
};
use crate::v2_domain::CritiqueSeverity;
use crate::workflow_evolver::{
    brier_score, log_score, peer_prediction_bonus, update_calibration_with_proper_score,
    PeerPredictionScore, PeerReport,
};

pub const DEFAULT_MU: f64 = 1500.0;
pub const DEFAULT_SIGMA: f64 = 250.0;
pub const MIN_SIGMA: f64 = 50.0;
pub const MAX_SIGMA: f64 = 500.0;
pub const MIN_MU: f64 = 100.0;
pub const MAX_MU: f64 = 3000.0;
pub const CONSERVATIVE_Z: f64 = 2.0;
const MAX_COST_USD: f64 = 1e9;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ScoreEventKind {
    TaskPass,
    TaskFirstPass,
    TaskRework,
    DefectCaught,
    FalsePositive,
    PredictionOutcome,
}

impl ScoreEventKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::TaskPass => "task_pass",
            Self::TaskFirstPass => "task_first_pass",
            Self::TaskRework => "task_rework",
            Self::DefectCaught => "defect_caught",
            Self::FalsePositive => "false_positive",
            Self::PredictionOutcome => "prediction_outcome",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "task_pass" => Some(Self::TaskPass),
            "task_first_pass" => Some(Self::TaskFirstPass),
            "task_rework" => Some(Self::TaskRework),
            "defect_caught" => Some(Self::DefectCaught),
            "false_positive" => Some(Self::FalsePositive),
            "prediction_outcome" => Some(Self::PredictionOutcome),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct RecordScoreRequest {
    pub swarm_id: Option<String>,
    pub task_id: Option<String>,
    /// Swarm-scoped idempotency key preventing duplicate score replay.
    pub event_ref: String,
    pub agent_key: String,
    pub scorer_key: String,
    #[serde(default = "default_domain")]
    pub domain: String,
    pub model_family: String,
    pub kind: ScoreEventKind,
    pub outcome: bool,
    /// Predicted probability `[0, 1]` used for Brier/Log proper scoring (required for `prediction_outcome`).
    pub confidence: Option<f64>,
    pub severity: Option<CritiqueSeverity>,
    /// Mandatory concrete evidence reference (e.g. `file:line`, test log, artifact ID).
    pub evidence_ref: String,
    #[serde(default)]
    pub tokens_used: i64,
    #[serde(default)]
    pub cost_usd: f64,
    /// Optional task/benchmark difficulty rating in `[100.0, 3000.0]` (defaults to `1500.0`).
    pub difficulty_mu: Option<f64>,
}

fn default_domain() -> String {
    "_general_".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct AgentScoreEvent {
    pub event_id: String,
    pub swarm_id: Option<String>,
    pub task_id: Option<String>,
    pub event_ref: String,
    pub agent_key: String,
    pub scorer_key: String,
    pub domain: String,
    pub model_family: String,
    pub kind: ScoreEventKind,
    pub outcome: bool,
    pub confidence: Option<f64>,
    pub severity: Option<CritiqueSeverity>,
    pub evidence_ref: String,
    pub tokens_used: i64,
    pub cost_usd: f64,
    pub mu_delta: f64,
    pub sigma_after: f64,
    pub brier_score: Option<f64>,
    pub log_score: Option<f64>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct AgentLeaderboardEntry {
    pub agent_key: String,
    pub domain: String,
    pub model_family: String,
    pub mu: f64,
    pub sigma: f64,
    /// Conservative skill rating `mu - 2 * sigma` used for ranking.
    pub conservative_score: f64,
    pub sample_count: i64,
    pub tasks_passed: i64,
    pub tasks_first_pass: i64,
    pub tasks_failed: i64,
    pub first_pass_rate: Option<f64>,
    pub defects_caught: i64,
    pub false_positives: i64,
    pub calibration_count: i64,
    pub mean_brier: Option<f64>,
    pub mean_log_score: Option<f64>,
    pub expected_sensitivity: Option<f64>,
    pub expected_specificity: Option<f64>,
    pub total_tokens: i64,
    pub avg_tokens_per_task: Option<f64>,
    pub total_cost_usd: f64,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct RecordScoreResult {
    pub event: AgentScoreEvent,
    pub rating: AgentLeaderboardEntry,
    pub idempotent_replay: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct BlindVoteEntry {
    pub vote_id: String,
    pub swarm_id: String,
    pub target_id: String,
    pub round: i64,
    pub voter_id: String,
    pub model_family: String,
    pub commitment_hash: String,
    pub revealed_vote: Option<bool>,
    pub revealed_confidence: Option<f64>,
    pub revealed_at: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct BlindVoteCommitRequest {
    pub swarm_id: String,
    pub target_id: String,
    #[serde(default = "default_round")]
    pub round: u32,
    pub voter_id: String,
    pub model_family: String,
    /// 64-char lowercase hex SHA-256 commitment hash generated before seeing peer verdicts.
    pub commitment_hash: String,
}

fn default_round() -> u32 {
    1
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct BlindVoteRevealRequest {
    pub swarm_id: String,
    pub target_id: String,
    #[serde(default = "default_round")]
    pub round: u32,
    pub voter_id: String,
    pub vote: bool,
    pub confidence: f64,
    pub nonce: String,
    #[serde(default)]
    pub salt: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct BlindVoteEvaluateRequest {
    pub swarm_id: String,
    pub target_id: String,
    #[serde(default = "default_round")]
    pub round: u32,
    #[serde(default = "default_domain")]
    pub domain: String,
    #[serde(default = "default_prior_prob")]
    pub prior_prob: f64,
    /// Optional predicted peer means per voter_id (only scored when all revealed voters provide valid [0,1] values).
    #[serde(default)]
    pub predicted_peer_means: std::collections::HashMap<String, f64>,
    /// Allow evaluating an incomplete blind-vote round (defaults to false so late voters cannot peek at partial posteriors).
    #[serde(default)]
    pub allow_partial: bool,
}

fn default_prior_prob() -> f64 {
    0.5
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct BlindVoteEvaluation {
    pub eval: ReliabilityEvalSnapshot,
    pub revealed_count: usize,
    pub total_committed: usize,
    pub aggregation: BayesianAggregation,
    pub sprt: SprtEvaluation,
    pub peer_scores: Vec<PeerPredictionScore>,
}

fn require_non_empty(field: &str, value: &str) -> Result<String, CoreError> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(CoreError::InvalidArgument(format!(
            "{field} must be non-empty"
        )));
    }
    Ok(trimmed.to_string())
}

fn normalize_key(field: &str, value: &str) -> Result<String, CoreError> {
    Ok(require_non_empty(field, value)?.to_ascii_lowercase())
}

fn validate_round(round: u32) -> Result<u32, CoreError> {
    if round < 1 {
        return Err(CoreError::InvalidArgument("round must be >= 1".into()));
    }
    Ok(round)
}

fn validate_hex_sha256(raw: &str) -> Result<String, CoreError> {
    let trimmed = raw.trim().to_ascii_lowercase();
    if trimmed.len() != 64 || !trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(CoreError::InvalidArgument(
            "commitment_hash must be a 64-character hex SHA-256 digest".into(),
        ));
    }
    Ok(trimmed)
}

fn round2(x: f64) -> f64 {
    (x * 100.0).round() / 100.0
}

fn round4(x: f64) -> f64 {
    (x * 10_000.0).round() / 10_000.0
}

fn event_weight(kind: ScoreEventKind, severity: Option<CritiqueSeverity>) -> f64 {
    match kind {
        ScoreEventKind::TaskFirstPass => 1.3,
        ScoreEventKind::TaskPass => 1.0,
        ScoreEventKind::TaskRework => 0.8,
        ScoreEventKind::DefectCaught => match severity.unwrap_or(CritiqueSeverity::Major) {
            CritiqueSeverity::Blocker => 1.8,
            CritiqueSeverity::Major => 1.3,
            CritiqueSeverity::Minor => 0.8,
            CritiqueSeverity::Info => 0.4,
        },
        ScoreEventKind::FalsePositive => match severity.unwrap_or(CritiqueSeverity::Major) {
            CritiqueSeverity::Blocker => 1.6,
            CritiqueSeverity::Major => 1.2,
            CritiqueSeverity::Minor => 0.7,
            CritiqueSeverity::Info => 0.3,
        },
        ScoreEventKind::PredictionOutcome => 1.0,
    }
}

fn map_score_event(row: &Row<'_>) -> rusqlite::Result<AgentScoreEvent> {
    let kind_s: String = row.get("kind")?;
    let sev_s: Option<String> = row.get("severity")?;
    Ok(AgentScoreEvent {
        event_id: row.get("event_id")?,
        swarm_id: row.get("swarm_id")?,
        task_id: row.get("task_id")?,
        event_ref: row.get("event_ref")?,
        agent_key: row.get("agent_key")?,
        scorer_key: row.get("scorer_key")?,
        domain: row.get("domain")?,
        model_family: row.get("model_family")?,
        kind: ScoreEventKind::parse(&kind_s).unwrap_or(ScoreEventKind::TaskPass),
        outcome: row.get::<_, i64>("outcome")? != 0,
        confidence: row.get("confidence")?,
        severity: sev_s.as_deref().and_then(CritiqueSeverity::parse),
        evidence_ref: row.get("evidence_ref")?,
        tokens_used: row.get("tokens_used")?,
        cost_usd: row.get("cost_usd")?,
        mu_delta: row.get("mu_delta")?,
        sigma_after: row.get("sigma_after")?,
        brier_score: row.get("brier_score")?,
        log_score: row.get("log_score")?,
        created_at: row.get("created_at")?,
    })
}

fn map_leaderboard_row(row: &Row<'_>) -> rusqlite::Result<AgentLeaderboardEntry> {
    let mu: f64 = row.get("mu")?;
    let sigma: f64 = row.get("sigma")?;
    let brier_sum: f64 = row.get("brier_sum")?;
    let log_score_sum: f64 = row.get("log_score_sum")?;
    let calibration_count: i64 = row.get("calibration_count")?;
    let tasks_passed: i64 = row.get("tasks_passed")?;
    let tasks_first_pass: i64 = row.get("tasks_first_pass")?;
    let tasks_failed: i64 = row.get("tasks_failed")?;
    let total_tokens: i64 = row.get("total_tokens")?;
    let alpha_sens: Option<f64> = row.get("alpha_sens")?;
    let beta_sens: Option<f64> = row.get("beta_sens")?;
    let alpha_spec: Option<f64> = row.get("alpha_spec")?;
    let beta_spec: Option<f64> = row.get("beta_spec")?;

    let total_task_attempts = tasks_passed + tasks_failed;
    let first_pass_rate = (total_task_attempts > 0)
        .then(|| round4(tasks_first_pass as f64 / total_task_attempts as f64));
    let mean_brier = (calibration_count > 0).then(|| round4(brier_sum / calibration_count as f64));
    let mean_log_score =
        (calibration_count > 0).then(|| round4(log_score_sum / calibration_count as f64));
    let expected_sensitivity = match (alpha_sens, beta_sens) {
        (Some(a), Some(b)) if a + b > 0.0 => Some(round4(a / (a + b))),
        _ => None,
    };
    let expected_specificity = match (alpha_spec, beta_spec) {
        (Some(a), Some(b)) if a + b > 0.0 => Some(round4(a / (a + b))),
        _ => None,
    };
    let avg_tokens_per_task =
        (tasks_passed > 0 && total_tokens > 0).then(|| round2(total_tokens as f64 / tasks_passed as f64));

    Ok(AgentLeaderboardEntry {
        agent_key: row.get("agent_key")?,
        domain: row.get("domain")?,
        model_family: row.get("model_family")?,
        mu: round2(mu),
        sigma: round2(sigma),
        conservative_score: round2(mu - CONSERVATIVE_Z * sigma),
        sample_count: row.get("sample_count")?,
        tasks_passed,
        tasks_first_pass,
        tasks_failed,
        first_pass_rate,
        defects_caught: row.get("defects_caught")?,
        false_positives: row.get("false_positives")?,
        calibration_count,
        mean_brier,
        mean_log_score,
        expected_sensitivity,
        expected_specificity,
        total_tokens,
        avg_tokens_per_task,
        total_cost_usd: (row.get::<_, f64>("total_cost_usd")? * 1_000_000.0).round() / 1_000_000.0,
        updated_at: row.get("updated_at")?,
    })
}

fn fetch_leaderboard_entry(
    conn: &Connection,
    agent_key: &str,
    domain: &str,
    model_family: &str,
) -> Result<AgentLeaderboardEntry, CoreError> {
    conn.query_row(
        "SELECT r.agent_key, r.domain, r.model_family, r.mu, r.sigma,
                r.brier_sum, r.log_score_sum, r.calibration_count,
                r.tasks_passed, r.tasks_first_pass, r.tasks_failed,
                r.defects_caught, r.false_positives, r.total_tokens,
                r.total_cost_usd, r.sample_count, r.updated_at,
                c.alpha_sens, c.beta_sens, c.alpha_spec, c.beta_spec
         FROM agent_ratings r
         LEFT JOIN agent_calibration c
           ON c.agent_key = r.agent_key
          AND c.domain = r.domain
          AND c.model_family = r.model_family
         WHERE r.agent_key = ?1 AND r.domain = ?2 AND r.model_family = ?3",
        params![agent_key, domain, model_family],
        map_leaderboard_row,
    )
    .map_err(CoreError::from)
}

fn load_calibration(
    conn: &Connection,
    agent_key: &str,
    domain: &str,
    model_family: &str,
) -> Result<BetaBinomialCalibration, CoreError> {
    let row = conn
        .query_row(
            "SELECT alpha_sens, beta_sens, alpha_spec, beta_spec, sample_count
             FROM agent_calibration
             WHERE agent_key = ?1 AND domain = ?2 AND model_family = ?3",
            params![agent_key, domain, model_family],
            |r| {
                Ok(BetaBinomialCalibration {
                    alpha_sens: r.get(0)?,
                    beta_sens: r.get(1)?,
                    alpha_spec: r.get(2)?,
                    beta_spec: r.get(3)?,
                    sample_count: r.get::<_, i64>(4)?.max(0) as u64,
                })
            },
        )
        .optional()?;
    Ok(row.unwrap_or_else(BetaBinomialCalibration::weakly_informative))
}

fn save_calibration(
    conn: &Connection,
    agent_key: &str,
    domain: &str,
    model_family: &str,
    cal: &BetaBinomialCalibration,
    now: &str,
) -> Result<(), CoreError> {
    conn.execute(
        "INSERT INTO agent_calibration (
            agent_key, domain, model_family,
            alpha_sens, beta_sens, alpha_spec, beta_spec, sample_count, updated_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
         ON CONFLICT(agent_key, domain, model_family) DO UPDATE SET
            alpha_sens = excluded.alpha_sens,
            beta_sens = excluded.beta_sens,
            alpha_spec = excluded.alpha_spec,
            beta_spec = excluded.beta_spec,
            sample_count = excluded.sample_count,
            updated_at = excluded.updated_at",
        params![
            agent_key,
            domain,
            model_family,
            cal.alpha_sens,
            cal.beta_sens,
            cal.alpha_spec,
            cal.beta_spec,
            i64::try_from(cal.sample_count).unwrap_or(i64::MAX),
            now,
        ],
    )?;
    Ok(())
}

fn ensure_swarm_exists(conn: &Connection, swarm_id: &str) -> Result<(), CoreError> {
    let exists: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM swarms WHERE swarm_id = ?1",
            params![swarm_id],
            |r| r.get(0),
        )
        .optional()?;
    if exists.is_none() {
        return Err(CoreError::SwarmNotFound(swarm_id.to_string()));
    }
    Ok(())
}

/// Record a verified, swarm-scoped idempotent, non-self-scored agent score event and atomically
/// update `agent_ratings` (TrueSkill/Elo `mu`/`sigma` + proper scores) and `agent_calibration`.
pub fn record_score_event(
    db: &SwarmDb,
    req: &RecordScoreRequest,
) -> Result<RecordScoreResult, CoreError> {
    let event_ref = require_non_empty("event_ref", &req.event_ref)?;
    let agent_key = normalize_key("agent_key", &req.agent_key)?;
    let scorer_key = normalize_key("scorer_key", &req.scorer_key)?;
    let domain = normalize_key("domain", &req.domain)?;
    let model_family = normalize_key("model_family", &req.model_family)?;
    let evidence_ref = require_non_empty("evidence_ref", &req.evidence_ref)?;
    let swarm_id = req
        .swarm_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    if scorer_key == agent_key {
        return Err(CoreError::InvalidArgument(
            "self-scoring is forbidden: scorer_key must differ from agent_key".into(),
        ));
    }

    let expected_outcome = match req.kind {
        ScoreEventKind::TaskPass | ScoreEventKind::TaskFirstPass | ScoreEventKind::DefectCaught => {
            Some(true)
        }
        ScoreEventKind::TaskRework | ScoreEventKind::FalsePositive => Some(false),
        ScoreEventKind::PredictionOutcome => None,
    };
    if let Some(exp) = expected_outcome
        && req.outcome != exp
    {
        return Err(CoreError::InvalidArgument(format!(
            "score kind '{}' requires outcome={exp}",
            req.kind.as_str()
        )));
    }
    if req.kind == ScoreEventKind::PredictionOutcome && req.confidence.is_none() {
        return Err(CoreError::InvalidArgument(
            "prediction_outcome requires explicit confidence in [0.0, 1.0]".into(),
        ));
    }

    if let Some(conf) = req.confidence
        && (!conf.is_finite() || !(0.0..=1.0).contains(&conf))
    {
        return Err(CoreError::InvalidArgument(
            "confidence must be finite and in [0.0, 1.0]".into(),
        ));
    }
    if req.tokens_used < 0 {
        return Err(CoreError::InvalidArgument(
            "tokens_used must be >= 0".into(),
        ));
    }
    if !req.cost_usd.is_finite() || req.cost_usd < 0.0 || req.cost_usd > MAX_COST_USD {
        return Err(CoreError::InvalidArgument(
            "cost_usd must be finite and in [0.0, 1e9]".into(),
        ));
    }
    let difficulty_mu = req.difficulty_mu.unwrap_or(DEFAULT_MU);
    if !difficulty_mu.is_finite() || !(MIN_MU..=MAX_MU).contains(&difficulty_mu) {
        return Err(CoreError::InvalidArgument(format!(
            "difficulty_mu must be finite and in [{MIN_MU}, {MAX_MU}]"
        )));
    }

    let brier = match req.confidence {
        Some(c) => Some(brier_score(c, req.outcome)?),
        None => None,
    };
    let lscore = match req.confidence {
        Some(c) => Some(log_score(c, req.outcome, PROB_EPS)?),
        None => None,
    };

    let now = now_rfc3339();
    db.write(|tx| {
        if let Some(ref sid) = swarm_id {
            ensure_swarm_exists(tx, sid)?;
        }
        let scope_swarm = swarm_id.as_deref().unwrap_or("");
        if let Some(existing) = tx
            .query_row(
                "SELECT * FROM agent_score_events
                 WHERE COALESCE(swarm_id, '') = ?1 AND event_ref = ?2",
                params![scope_swarm, event_ref],
                map_score_event,
            )
            .optional()?
        {
            let conf_match = match (existing.confidence, req.confidence) {
                (Some(a), Some(b)) => (a - b).abs() < 1e-12,
                (None, None) => true,
                _ => false,
            };
            let matches_payload = existing.agent_key == agent_key
                && existing.task_id == req.task_id
                && existing.scorer_key == scorer_key
                && existing.domain == domain
                && existing.model_family == model_family
                && existing.kind == req.kind
                && existing.outcome == req.outcome
                && existing.severity == req.severity
                && existing.evidence_ref == evidence_ref
                && existing.tokens_used == req.tokens_used
                && (existing.cost_usd - req.cost_usd).abs() < 1e-12
                && conf_match;
            if !matches_payload {
                return Err(CoreError::Conflict(format!(
                    "event_ref '{event_ref}' already exists with a different payload"
                )));
            }
            let rating = fetch_leaderboard_entry(
                tx,
                &existing.agent_key,
                &existing.domain,
                &existing.model_family,
            )?;
            return Ok(RecordScoreResult {
                event: existing,
                rating,
                idempotent_replay: true,
            });
        }

        let cur = tx
            .query_row(
                "SELECT mu, sigma, brier_sum, log_score_sum, calibration_count,
                        tasks_passed, tasks_first_pass, tasks_failed,
                        defects_caught, false_positives, total_tokens,
                        total_cost_usd, sample_count
                 FROM agent_ratings
                 WHERE agent_key = ?1 AND domain = ?2 AND model_family = ?3",
                params![agent_key, domain, model_family],
                |r| {
                    Ok((
                        r.get::<_, f64>(0)?,
                        r.get::<_, f64>(1)?,
                        r.get::<_, f64>(2)?,
                        r.get::<_, f64>(3)?,
                        r.get::<_, i64>(4)?,
                        r.get::<_, i64>(5)?,
                        r.get::<_, i64>(6)?,
                        r.get::<_, i64>(7)?,
                        r.get::<_, i64>(8)?,
                        r.get::<_, i64>(9)?,
                        r.get::<_, i64>(10)?,
                        r.get::<_, f64>(11)?,
                        r.get::<_, i64>(12)?,
                    ))
                },
            )
            .optional()?
            .unwrap_or((
                DEFAULT_MU,
                DEFAULT_SIGMA,
                0.0,
                0.0,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
                0.0,
                0,
            ));

        let (
            mu,
            sigma,
            mut brier_sum,
            mut log_score_sum,
            mut calibration_count,
            mut tasks_passed,
            mut tasks_first_pass,
            mut tasks_failed,
            mut defects_caught,
            mut false_positives,
            mut total_tokens,
            mut total_cost_usd,
            mut sample_count,
        ) = cur;

        let w = event_weight(req.kind, req.severity);
        let k = ((sigma / DEFAULT_SIGMA) * 32.0 * w).clamp(8.0, 72.0);
        let (mu_delta, sigma_after) = if req.kind == ScoreEventKind::PredictionOutcome {
            // Reward calibration quality (1 - Brier) against the coin-flip baseline (0.75) so a
            // miscalibrated lucky prediction (e.g. confidence=0.0, outcome=true) lowers rating.
            // Use strict `< 0.25` so constant coin-flipping (confidence=0.5, brier=0.25) cannot
            // shrink sigma and artificially inflate conservative_score (mu - 2*sigma).
            let b = brier.unwrap_or(0.25);
            let actual = (1.0 - b).clamp(0.0, 1.0);
            let delta = k * (actual - 0.75);
            let next_sigma = if b < 0.25 {
                (sigma * 0.94_f64.powf(w.min(1.5))).clamp(MIN_SIGMA, MAX_SIGMA)
            } else {
                sigma
            };
            (delta, next_sigma)
        } else {
            let expected = 1.0 / (1.0 + 10.0_f64.powf((difficulty_mu - mu) / 400.0));
            let actual = if req.outcome { 1.0 } else { 0.0 };
            let delta = k * (actual - expected);
            // Only tighten uncertainty on positive outcomes so failures never raise conservative_score (mu - 2*sigma).
            let next_sigma = if req.outcome {
                (sigma * 0.94_f64.powf(w.min(1.5))).clamp(MIN_SIGMA, MAX_SIGMA)
            } else {
                sigma
            };
            (delta, next_sigma)
        };
        let mu_after = (mu + mu_delta).clamp(MIN_MU, MAX_MU);
        let applied_mu_delta = mu_after - mu;

        if let (Some(b), Some(ls)) = (brier, lscore) {
            brier_sum += b;
            log_score_sum += ls;
            calibration_count += 1;
        }
        match req.kind {
            ScoreEventKind::TaskFirstPass => {
                tasks_passed += 1;
                tasks_first_pass += 1;
            }
            ScoreEventKind::TaskPass => {
                tasks_passed += 1;
            }
            ScoreEventKind::TaskRework => {
                tasks_failed += 1;
            }
            ScoreEventKind::DefectCaught => {
                defects_caught += 1;
            }
            ScoreEventKind::FalsePositive => {
                false_positives += 1;
            }
            ScoreEventKind::PredictionOutcome => {}
        }
        total_tokens = total_tokens.saturating_add(req.tokens_used);
        total_cost_usd += req.cost_usd;
        if !total_cost_usd.is_finite() {
            return Err(CoreError::InvalidArgument(
                "accumulated total_cost_usd overflowed".into(),
            ));
        }
        sample_count += 1;

        tx.execute(
            "INSERT INTO agent_ratings (
                agent_key, domain, model_family, mu, sigma,
                brier_sum, log_score_sum, calibration_count,
                tasks_passed, tasks_first_pass, tasks_failed,
                defects_caught, false_positives,
                total_tokens, total_cost_usd, sample_count, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)
             ON CONFLICT(agent_key, domain, model_family) DO UPDATE SET
                mu = excluded.mu,
                sigma = excluded.sigma,
                brier_sum = excluded.brier_sum,
                log_score_sum = excluded.log_score_sum,
                calibration_count = excluded.calibration_count,
                tasks_passed = excluded.tasks_passed,
                tasks_first_pass = excluded.tasks_first_pass,
                tasks_failed = excluded.tasks_failed,
                defects_caught = excluded.defects_caught,
                false_positives = excluded.false_positives,
                total_tokens = excluded.total_tokens,
                total_cost_usd = excluded.total_cost_usd,
                sample_count = excluded.sample_count,
                updated_at = excluded.updated_at",
            params![
                agent_key,
                domain,
                model_family,
                mu_after,
                sigma_after,
                brier_sum,
                log_score_sum,
                calibration_count,
                tasks_passed,
                tasks_first_pass,
                tasks_failed,
                defects_caught,
                false_positives,
                total_tokens,
                total_cost_usd,
                sample_count,
                now,
            ],
        )?;

        if matches!(
            req.kind,
            ScoreEventKind::DefectCaught
                | ScoreEventKind::FalsePositive
                | ScoreEventKind::PredictionOutcome
        ) {
            let mut cal = load_calibration(tx, &agent_key, &domain, &model_family)?;
            match req.confidence {
                Some(conf) => {
                    let _ = update_calibration_with_proper_score(&mut cal, conf, req.outcome, 0.0)?;
                }
                None => {
                    // Only DefectCaught and FalsePositive reach here (PredictionOutcome requires confidence).
                    cal.update(true, req.outcome);
                }
            }
            save_calibration(tx, &agent_key, &domain, &model_family, &cal, &now)?;
        }

        let event_id = generate_prefixed_id("scr");
        tx.execute(
            "INSERT INTO agent_score_events (
                event_id, swarm_id, task_id, event_ref, agent_key, scorer_key,
                domain, model_family, kind, outcome, confidence, severity,
                evidence_ref, tokens_used, cost_usd, mu_delta, sigma_after,
                brier_score, log_score, created_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20)",
            params![
                event_id,
                swarm_id,
                req.task_id,
                event_ref,
                agent_key,
                scorer_key,
                domain,
                model_family,
                req.kind.as_str(),
                i64::from(req.outcome),
                req.confidence,
                req.severity.map(|s| s.as_str()),
                evidence_ref,
                req.tokens_used,
                req.cost_usd,
                applied_mu_delta,
                sigma_after,
                brier,
                lscore,
                now,
            ],
        )?;

        let event = AgentScoreEvent {
            event_id,
            swarm_id: swarm_id.clone(),
            task_id: req.task_id.clone(),
            event_ref: event_ref.clone(),
            agent_key: agent_key.clone(),
            scorer_key: scorer_key.clone(),
            domain: domain.clone(),
            model_family: model_family.clone(),
            kind: req.kind,
            outcome: req.outcome,
            confidence: req.confidence,
            severity: req.severity,
            evidence_ref: evidence_ref.clone(),
            tokens_used: req.tokens_used,
            cost_usd: req.cost_usd,
            mu_delta: round2(applied_mu_delta),
            sigma_after: round2(sigma_after),
            brier_score: brier.map(round4),
            log_score: lscore.map(round4),
            created_at: now.clone(),
        };
        let rating = fetch_leaderboard_entry(tx, &agent_key, &domain, &model_family)?;
        Ok(RecordScoreResult {
            event,
            rating,
            idempotent_replay: false,
        })
    })
}

pub fn agent_leaderboard(
    db: &SwarmDb,
    domain: Option<&str>,
    limit: usize,
) -> Result<Vec<AgentLeaderboardEntry>, CoreError> {
    let lim = limit.clamp(1, 200) as i64;
    let dom = domain
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_ascii_lowercase());
    db.read(|conn| {
        let mut stmt = conn.prepare(
            "SELECT r.agent_key, r.domain, r.model_family, r.mu, r.sigma,
                    r.brier_sum, r.log_score_sum, r.calibration_count,
                    r.tasks_passed, r.tasks_first_pass, r.tasks_failed,
                    r.defects_caught, r.false_positives, r.total_tokens,
                    r.total_cost_usd, r.sample_count, r.updated_at,
                    c.alpha_sens, c.beta_sens, c.alpha_spec, c.beta_spec
             FROM agent_ratings r
             LEFT JOIN agent_calibration c
               ON c.agent_key = r.agent_key
              AND c.domain = r.domain
              AND c.model_family = r.model_family
             WHERE (?1 IS NULL OR r.domain = ?1)
             ORDER BY (r.mu - 2.0 * r.sigma) DESC, r.sample_count DESC, r.agent_key ASC
             LIMIT ?2",
        )?;
        let rows = stmt
            .query_map(params![dom, lim], map_leaderboard_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    })
}

pub fn list_score_events(
    db: &SwarmDb,
    agent_key: Option<&str>,
    domain: Option<&str>,
    swarm_id: Option<&str>,
    limit: usize,
) -> Result<Vec<AgentScoreEvent>, CoreError> {
    let lim = limit.clamp(1, 200) as i64;
    let agent = agent_key
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_ascii_lowercase());
    let dom = domain
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_ascii_lowercase());
    let sid = swarm_id.map(str::trim).filter(|s| !s.is_empty());
    db.read(|conn| {
        let mut stmt = conn.prepare(
            "SELECT * FROM agent_score_events
             WHERE (?1 IS NULL OR agent_key = ?1)
               AND (?2 IS NULL OR domain = ?2)
               AND (?3 IS NULL OR swarm_id = ?3)
             ORDER BY created_at DESC, event_id DESC
             LIMIT ?4",
        )?;
        let rows = stmt
            .query_map(params![agent, dom, sid, lim], map_score_event)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    })
}

fn map_blind_vote(row: &Row<'_>) -> rusqlite::Result<BlindVoteEntry> {
    Ok(BlindVoteEntry {
        vote_id: row.get("vote_id")?,
        swarm_id: row.get("swarm_id")?,
        target_id: row.get("target_id")?,
        round: row.get("round")?,
        voter_id: row.get("voter_id")?,
        model_family: row.get("model_family")?,
        commitment_hash: row.get("commitment_hash")?,
        revealed_vote: row.get::<_, Option<i64>>("revealed_vote")?.map(|v| v != 0),
        revealed_confidence: row.get("revealed_confidence")?,
        revealed_at: row.get("revealed_at")?,
        created_at: row.get("created_at")?,
    })
}

pub fn blind_vote_commit(
    db: &SwarmDb,
    req: &BlindVoteCommitRequest,
) -> Result<BlindVoteEntry, CoreError> {
    let swarm_id = require_non_empty("swarm_id", &req.swarm_id)?;
    let target_id = require_non_empty("target_id", &req.target_id)?;
    let voter_id = normalize_key("voter_id", &req.voter_id)?;
    let model_family = normalize_key("model_family", &req.model_family)?;
    let commitment_hash = validate_hex_sha256(&req.commitment_hash)?;
    let round = i64::from(validate_round(req.round)?);
    let vote_id = generate_prefixed_id("blv");
    let now = now_rfc3339();

    db.write(|tx| {
        ensure_swarm_exists(tx, &swarm_id)?;
        if let Some(existing) = tx
            .query_row(
                "SELECT * FROM blind_votes
                 WHERE swarm_id = ?1 AND target_id = ?2 AND round = ?3 AND voter_id = ?4",
                params![swarm_id, target_id, round, voter_id],
                map_blind_vote,
            )
            .optional()?
        {
            if existing.commitment_hash == commitment_hash
                && existing.model_family == model_family
            {
                return Ok(existing);
            }
            return Err(CoreError::Conflict(format!(
                "voter '{voter_id}' already committed a different vote for round {round}"
            )));
        }

        // Reject mirrored commitments (same voter hash copied by another peer or replayed in another round/target).
        let duplicate_commitment: bool = tx.query_row(
            "SELECT EXISTS(
                SELECT 1 FROM blind_votes
                WHERE swarm_id = ?1 AND commitment_hash = ?2
                  AND NOT (target_id = ?3 AND round = ?4 AND voter_id = ?5)
            )",
            params![swarm_id, commitment_hash, target_id, round, voter_id],
            |r| r.get(0),
        )?;
        if duplicate_commitment {
            return Err(CoreError::Conflict(
                "duplicate blind vote commitment_hash detected in this swarm; use a fresh unique nonce/salt per ballot".into(),
            ));
        }

        // Prevent late commits after any peer in this round has already revealed.
        let any_revealed: bool = tx.query_row(
            "SELECT EXISTS(
                SELECT 1 FROM blind_votes
                WHERE swarm_id = ?1 AND target_id = ?2 AND round = ?3 AND revealed_at IS NOT NULL
            )",
            params![swarm_id, target_id, round],
            |r| r.get(0),
        )?;
        if any_revealed {
            return Err(CoreError::Conflict(format!(
                "commit phase closed for '{target_id}' round {round}: a peer vote was already revealed"
            )));
        }

        tx.execute(
            "INSERT INTO blind_votes (
                vote_id, swarm_id, target_id, round, voter_id, model_family, commitment_hash, created_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                vote_id,
                swarm_id,
                target_id,
                round,
                voter_id,
                model_family,
                commitment_hash,
                now
            ],
        )?;
        Ok(BlindVoteEntry {
            vote_id: vote_id.clone(),
            swarm_id: swarm_id.clone(),
            target_id: target_id.clone(),
            round,
            voter_id: voter_id.clone(),
            model_family: model_family.clone(),
            commitment_hash: commitment_hash.clone(),
            revealed_vote: None,
            revealed_confidence: None,
            revealed_at: None,
            created_at: now.clone(),
        })
    })
}

pub fn blind_vote_reveal(
    db: &SwarmDb,
    req: &BlindVoteRevealRequest,
) -> Result<BlindVoteEntry, CoreError> {
    let swarm_id = require_non_empty("swarm_id", &req.swarm_id)?;
    let target_id = require_non_empty("target_id", &req.target_id)?;
    let voter_id = normalize_key("voter_id", &req.voter_id)?;
    let nonce = require_non_empty("nonce", &req.nonce)?;
    let round = validate_round(req.round)?;
    let now = now_rfc3339();

    db.write(|tx| {
        ensure_swarm_exists(tx, &swarm_id)?;
        let existing = tx
            .query_row(
                "SELECT * FROM blind_votes
                 WHERE swarm_id = ?1 AND target_id = ?2 AND round = ?3 AND voter_id = ?4",
                params![swarm_id, target_id, i64::from(round), voter_id],
                map_blind_vote,
            )
            .optional()?
            .ok_or_else(|| {
                CoreError::InvalidArgument(format!(
                    "no blind vote commitment found for voter '{voter_id}' on '{target_id}' round {round}"
                ))
            })?;

        let commitment = BlindVoteCommitment {
            voter_id: existing.voter_id.clone(),
            model_family: existing.model_family.clone(),
            commitment_hash: existing.commitment_hash.clone(),
        };
        let reveal = BlindVoteReveal {
            voter_id: voter_id.clone(),
            model_family: existing.model_family.clone(),
            vote: req.vote,
            confidence: req.confidence,
            nonce: nonce.clone(),
            salt: req.salt.clone(),
        };
        verify_blind_reveal(&commitment, &reveal)?;

        if let (Some(prev_vote), Some(prev_conf)) =
            (existing.revealed_vote, existing.revealed_confidence)
        {
            if prev_vote == req.vote && (prev_conf - req.confidence).abs() < 1e-12 {
                return Ok(existing);
            }
            return Err(CoreError::Conflict(
                "blind vote already revealed with different values".into(),
            ));
        }

        tx.execute(
            "UPDATE blind_votes
             SET revealed_vote = ?2, revealed_confidence = ?3, revealed_nonce = ?4, revealed_at = ?5
             WHERE vote_id = ?1",
            params![
                existing.vote_id,
                i64::from(req.vote),
                req.confidence,
                nonce,
                now
            ],
        )?;
        Ok(BlindVoteEntry {
            revealed_vote: Some(req.vote),
            revealed_confidence: Some(req.confidence),
            revealed_at: Some(now.clone()),
            ..existing
        })
    })
}

pub fn blind_vote_evaluate(
    db: &SwarmDb,
    req: &BlindVoteEvaluateRequest,
) -> Result<BlindVoteEvaluation, CoreError> {
    let swarm_id = require_non_empty("swarm_id", &req.swarm_id)?;
    let target_id = require_non_empty("target_id", &req.target_id)?;
    let domain = normalize_key("domain", &req.domain)?;
    let round = i64::from(validate_round(req.round)?);
    let now = now_rfc3339();

    for (k, v) in &req.predicted_peer_means {
        if !v.is_finite() || !(0.0..=1.0).contains(v) {
            return Err(CoreError::InvalidArgument(format!(
                "predicted_peer_means['{k}'] must be finite and in [0.0, 1.0]"
            )));
        }
    }

    db.write(|tx| {
        ensure_swarm_exists(tx, &swarm_id)?;
        let mut stmt = tx.prepare(
            "SELECT * FROM blind_votes
             WHERE swarm_id = ?1 AND target_id = ?2 AND round = ?3
             ORDER BY voter_id ASC",
        )?;
        let entries = stmt
            .query_map(params![swarm_id, target_id, round], map_blind_vote)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        drop(stmt);

        let total_committed = entries.len();
        let revealed: Vec<&BlindVoteEntry> = entries
            .iter()
            .filter(|e| e.revealed_vote.is_some() && e.revealed_confidence.is_some())
            .collect();
        if revealed.is_empty() {
            return Err(CoreError::InvalidArgument(
                "no revealed blind votes available to evaluate".into(),
            ));
        }
        let is_partial = revealed.len() < total_committed;
        if is_partial && !req.allow_partial {
            return Err(CoreError::Conflict(format!(
                "blind vote round {round} is incomplete ({}/{total_committed} revealed); wait for all voters to reveal or pass allow_partial=true",
                revealed.len()
            )));
        }

        let mut calibrated_votes = Vec::with_capacity(revealed.len());
        let mut peer_reports = Vec::new();
        let all_have_peer_pred = !req.predicted_peer_means.is_empty()
            && revealed.iter().all(|e| {
                req.predicted_peer_means
                    .iter()
                    .any(|(k, _)| k.trim().eq_ignore_ascii_case(&e.voter_id))
            });

        for entry in &revealed {
            let cal = load_calibration(tx, &entry.voter_id, &domain, &entry.model_family)?;
            let vote = entry.revealed_vote.unwrap_or(false);
            let conf = entry.revealed_confidence.unwrap_or(0.5);
            let prob_true = if vote { conf } else { 1.0 - conf };
            calibrated_votes.push(CalibratedVote {
                voter_id: entry.voter_id.clone(),
                model_family: entry.model_family.clone(),
                vote,
                calibration: cal,
            });
            if all_have_peer_pred
                && let Some((_, &pred_peer)) = req
                    .predicted_peer_means
                    .iter()
                    .find(|(k, _)| k.trim().eq_ignore_ascii_case(&entry.voter_id))
            {
                peer_reports.push(PeerReport {
                    agent_id: entry.voter_id.clone(),
                    reported_prob: prob_true.clamp(0.0, 1.0),
                    predicted_peer_mean: pred_peer,
                });
            }
        }

        let aggregation =
            dawid_skene_family_discounted_posterior(req.prior_prob, &calibrated_votes)?;
        let sprt_cfg = SprtConfig {
            alpha: 0.05,
            beta: 0.10,
            prior_prob: req.prior_prob,
            cost_fp: 2.0,
            cost_fn: 1.0,
        };
        let sprt = evaluate_sprt_votes(&sprt_cfg, &calibrated_votes, true)?;
        let peer_scores = if peer_reports.is_empty() {
            Vec::new()
        } else {
            peer_prediction_bonus(&peer_reports, PROB_EPS)?
        };

        // Run live Split-Conformal abstention check from historical Brier nonconformity scores
        // scoped strictly to this domain to prevent cross-domain calibration poisoning/reset.
        let cal_scores: Vec<f64> = {
            let mut cs = tx.prepare(
                "SELECT brier_score FROM agent_score_events
                 WHERE domain = ?1 AND brier_score IS NOT NULL
                 ORDER BY created_at DESC, rowid DESC LIMIT 200",
            )?;
            cs.query_map(params![domain], |r| r.get::<_, f64>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?
        };
        let cal_scope = "domain";
        let (conformal_checked, conformal_abstain, conformal_quantile) = if cal_scores.is_empty() {
            // Fail closed when no empirical calibration scores exist yet.
            (false, true, None)
        } else {
            let decision =
                crate::reliability::conformal_binary_decision(aggregation.posterior_prob, &cal_scores, 0.10)?;
            (true, decision.should_abstain, Some(decision.quantile))
        };

        let eval_id = generate_prefixed_id("rel");
        let meta = serde_json::json!({
            "round": round,
            "domain": domain,
            "revealed_count": revealed.len(),
            "total_committed": total_committed,
            "partial": is_partial,
            "conformal_checked": conformal_checked,
            "conformal_cal_scope": cal_scope,
            "conformal_cal_count": cal_scores.len(),
            "conformal_quantile": conformal_quantile,
            "peer_scores": peer_scores,
            "effective_multiplier": aggregation.effective_multiplier,
        });
        let meta_json = serde_json::to_string(&meta)?;

        tx.execute(
            "INSERT INTO reliability_evals (
                eval_id, swarm_id, target_id, method,
                posterior_prob, n_eff, sprt_llr, sprt_decision,
                conformal_abstain, absorption_prob, metadata_json, created_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, NULL, ?10, ?11)",
            params![
                eval_id,
                swarm_id,
                target_id,
                ReliabilityMethod::Composite.as_str(),
                aggregation.posterior_prob,
                aggregation.kish_n_eff,
                sprt.cumulative_llr,
                sprt.decision.as_str(),
                i64::from(conformal_abstain),
                meta_json,
                now,
            ],
        )?;

        Ok(BlindVoteEvaluation {
            eval: ReliabilityEvalSnapshot {
                eval_id,
                swarm_id: swarm_id.clone(),
                target_id: target_id.clone(),
                method: ReliabilityMethod::Composite,
                posterior_prob: Some(aggregation.posterior_prob),
                n_eff: Some(aggregation.kish_n_eff),
                sprt_llr: Some(sprt.cumulative_llr),
                sprt_decision: Some(sprt.decision),
                conformal_abstain,
                absorption_prob: None,
                metadata_json: meta_json,
                created_at: now.clone(),
            },
            revealed_count: revealed.len(),
            total_committed,
            aggregation,
            sprt,
            peer_scores,
        })
    })
}

/// Lists blind votes for a swarm, redacting `revealed_vote`/`revealed_confidence` for rounds
/// that still have unrevealed committed ballots so late peers cannot peek before reveal completes.
pub fn list_blind_votes(
    db: &SwarmDb,
    swarm_id: &str,
    target_id: Option<&str>,
    round: Option<u32>,
) -> Result<Vec<BlindVoteEntry>, CoreError> {
    let round_i64 = match round {
        Some(r) => Some(i64::from(validate_round(r)?)),
        None => None,
    };
    let target = target_id.map(str::trim).filter(|s| !s.is_empty());
    db.read(|conn| {
        ensure_swarm_exists(conn, swarm_id)?;
        // Single SQL statement prevents TOCTOU races between checking incomplete rounds
        // and returning ballots while a peer commits reveal concurrently.
        let mut stmt = conn.prepare(
            "SELECT bv.vote_id, bv.swarm_id, bv.target_id, bv.round, bv.voter_id, bv.model_family,
                    bv.commitment_hash,
                    CASE WHEN EXISTS (
                        SELECT 1 FROM blind_votes inc
                        WHERE inc.swarm_id = bv.swarm_id
                          AND inc.target_id = bv.target_id
                          AND inc.round = bv.round
                          AND inc.revealed_at IS NULL
                    ) THEN NULL ELSE bv.revealed_vote END AS revealed_vote,
                    CASE WHEN EXISTS (
                        SELECT 1 FROM blind_votes inc
                        WHERE inc.swarm_id = bv.swarm_id
                          AND inc.target_id = bv.target_id
                          AND inc.round = bv.round
                          AND inc.revealed_at IS NULL
                    ) THEN NULL ELSE bv.revealed_confidence END AS revealed_confidence,
                    bv.revealed_at, bv.created_at
             FROM blind_votes bv
             WHERE bv.swarm_id = ?1
               AND (?2 IS NULL OR bv.target_id = ?2)
               AND (?3 IS NULL OR bv.round = ?3)
             ORDER BY bv.round DESC, bv.target_id ASC, bv.voter_id ASC
             LIMIT 200",
        )?;
        let rows = stmt
            .query_map(params![swarm_id, target, round_i64], map_blind_vote)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    })
}

pub fn list_reliability_evals(
    db: &SwarmDb,
    swarm_id: &str,
    limit: usize,
) -> Result<Vec<ReliabilityEvalSnapshot>, CoreError> {
    let lim = limit.clamp(1, 200) as i64;
    db.read(|conn| {
        ensure_swarm_exists(conn, swarm_id)?;
        let mut stmt = conn.prepare(
            "SELECT eval_id, swarm_id, target_id, method, posterior_prob, n_eff,
                    sprt_llr, sprt_decision, conformal_abstain, absorption_prob,
                    metadata_json, created_at
             FROM reliability_evals
             WHERE swarm_id = ?1
             ORDER BY created_at DESC, rowid DESC
             LIMIT ?2",
        )?;
        let rows = stmt
            .query_map(params![swarm_id, lim], |r| {
                let method_s: String = r.get("method")?;
                let method = match method_s.as_str() {
                    "dawid_skene" => ReliabilityMethod::DawidSkene,
                    "sprt" => ReliabilityMethod::Sprt,
                    "conformal" => ReliabilityMethod::Conformal,
                    "absorbing_dtmc" => ReliabilityMethod::AbsorbingDtmc,
                    _ => ReliabilityMethod::Composite,
                };
                let dec_s: Option<String> = r.get("sprt_decision")?;
                let sprt_decision = dec_s.as_deref().and_then(|s| match s {
                    "accept" => Some(SprtDecision::Accept),
                    "reject" => Some(SprtDecision::Reject),
                    "continue" => Some(SprtDecision::Continue),
                    _ => None,
                });
                Ok(ReliabilityEvalSnapshot {
                    eval_id: r.get("eval_id")?,
                    swarm_id: r.get("swarm_id")?,
                    target_id: r.get("target_id")?,
                    method,
                    posterior_prob: r.get("posterior_prob")?,
                    n_eff: r.get("n_eff")?,
                    sprt_llr: r.get("sprt_llr")?,
                    sprt_decision,
                    conformal_abstain: r.get::<_, i64>("conformal_abstain")? != 0,
                    absorption_prob: r.get("absorption_prob")?,
                    metadata_json: r.get("metadata_json")?,
                    created_at: r.get("created_at")?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::repo::{init_swarm, InitSwarmRequest};
    use crate::reliability::commit_vote;

    #[test]
    fn scoring_enforces_anti_gaming_idempotency_and_conservative_ranking() {
        let db = SwarmDb::open_in_memory().unwrap();

        // Self-scoring rejected (case/whitespace insensitive)
        assert!(record_score_event(
            &db,
            &RecordScoreRequest {
                swarm_id: None,
                task_id: None,
                event_ref: "evt-self".into(),
                agent_key: "worker-a".into(),
                scorer_key: " Worker-A ".into(),
                domain: "backend".into(),
                model_family: "anthropic".into(),
                kind: ScoreEventKind::TaskFirstPass,
                outcome: true,
                confidence: None,
                severity: None,
                evidence_ref: "test:ok".into(),
                tokens_used: 100,
                cost_usd: 0.01,
                difficulty_mu: None,
            },
        )
        .is_err());

        // PredictionOutcome without confidence rejected
        assert!(record_score_event(
            &db,
            &RecordScoreRequest {
                swarm_id: None,
                task_id: None,
                event_ref: "evt-pred-no-conf".into(),
                agent_key: "worker-a".into(),
                scorer_key: "judge".into(),
                domain: "backend".into(),
                model_family: "anthropic".into(),
                kind: ScoreEventKind::PredictionOutcome,
                outcome: false,
                confidence: None,
                severity: None,
                evidence_ref: "test:ok".into(),
                tokens_used: 0,
                cost_usd: 0.0,
                difficulty_mu: None,
            },
        )
        .is_err());

        // Unbounded difficulty_mu rejected
        assert!(record_score_event(
            &db,
            &RecordScoreRequest {
                swarm_id: None,
                task_id: None,
                event_ref: "evt-diff-oob".into(),
                agent_key: "worker-a".into(),
                scorer_key: "judge".into(),
                domain: "backend".into(),
                model_family: "anthropic".into(),
                kind: ScoreEventKind::TaskRework,
                outcome: false,
                confidence: None,
                severity: None,
                evidence_ref: "test:fail".into(),
                tokens_used: 0,
                cost_usd: 0.0,
                difficulty_mu: Some(10_000.0),
            },
        )
        .is_err());

        // Failures MUST decrease conservative_score (never raise it via sigma decay)
        let fail_res = record_score_event(
            &db,
            &RecordScoreRequest {
                swarm_id: None,
                task_id: None,
                event_ref: "evt-fail-1".into(),
                agent_key: "FailBot".into(),
                scorer_key: "judge".into(),
                domain: "Backend".into(),
                model_family: "OpenAI".into(),
                kind: ScoreEventKind::TaskRework,
                outcome: false,
                confidence: None,
                severity: None,
                evidence_ref: "test:fail".into(),
                tokens_used: 500,
                cost_usd: 0.01,
                difficulty_mu: None,
            },
        )
        .unwrap();
        assert_eq!(fail_res.rating.agent_key, "failbot");
        assert_eq!(fail_res.rating.domain, "backend");
        assert!(fail_res.rating.conservative_score < 1000.0);

        // Veteran gets 6 verified first-pass wins; rookie gets 1.
        for i in 0..6 {
            let res = record_score_event(
                &db,
                &RecordScoreRequest {
                    swarm_id: None,
                    task_id: Some(format!("tsk_{i}")),
                    event_ref: format!("vet-{i}"),
                    agent_key: "Veteran".into(),
                    scorer_key: "verifier".into(),
                    domain: "backend".into(),
                    model_family: "openai".into(),
                    kind: ScoreEventKind::TaskFirstPass,
                    outcome: true,
                    confidence: Some(0.9),
                    severity: None,
                    evidence_ref: format!("cargo test #{i}"),
                    tokens_used: 1500,
                    cost_usd: 0.05,
                    difficulty_mu: None,
                },
            )
            .unwrap();
            assert!(!res.idempotent_replay);
        }

        // Duplicate event_ref with mismatched payload must return Conflict
        let clash = record_score_event(
            &db,
            &RecordScoreRequest {
                swarm_id: None,
                task_id: Some("tsk_0".into()),
                event_ref: "vet-0".into(),
                agent_key: "veteran".into(),
                scorer_key: "verifier".into(),
                domain: "backend".into(),
                model_family: "openai".into(),
                kind: ScoreEventKind::TaskRework,
                outcome: false,
                confidence: None,
                severity: None,
                evidence_ref: "tampered".into(),
                tokens_used: 0,
                cost_usd: 0.0,
                difficulty_mu: None,
            },
        );
        assert!(matches!(clash, Err(CoreError::Conflict(_))));

        // Matching replay returns idempotent_replay: true without double-counting
        let replay = record_score_event(
            &db,
            &RecordScoreRequest {
                swarm_id: None,
                task_id: Some("tsk_0".into()),
                event_ref: "vet-0".into(),
                agent_key: "veteran".into(),
                scorer_key: "verifier".into(),
                domain: "backend".into(),
                model_family: "openai".into(),
                kind: ScoreEventKind::TaskFirstPass,
                outcome: true,
                confidence: Some(0.9),
                severity: None,
                evidence_ref: "cargo test #0".into(),
                tokens_used: 1500,
                cost_usd: 0.05,
                difficulty_mu: None,
            },
        )
        .unwrap();
        assert!(replay.idempotent_replay);
        assert_eq!(replay.rating.sample_count, 6);

        let board = agent_leaderboard(&db, Some("BACKEND"), 10).unwrap();
        assert_eq!(board[0].agent_key, "veteran");
        assert!(board[0].mean_brier.unwrap() < 0.02);
    }

    #[test]
    fn blind_commit_reveal_seals_after_reveal_and_discounts_same_family() {
        let db = SwarmDb::open_in_memory().unwrap();
        let swarm = init_swarm(
            &db,
            &InitSwarmRequest {
                title: "Blind Voting Test".into(),
                goal: "Test commit-reveal scoring".into(),
                ..Default::default()
            },
        )
        .unwrap()
        .data;
        let sid = swarm.swarm_id;

        let r1 = BlindVoteReveal {
            voter_id: "judge-a1".into(),
            model_family: "anthropic".into(),
            vote: true,
            confidence: 0.9,
            nonce: "nonce-a1".into(),
            salt: "salt-1".into(),
        };
        let r2 = BlindVoteReveal {
            voter_id: "judge-a2".into(),
            model_family: "anthropic".into(),
            vote: true,
            confidence: 0.85,
            nonce: "nonce-a2".into(),
            salt: "salt-1".into(),
        };
        let r3 = BlindVoteReveal {
            voter_id: "judge-g1".into(),
            model_family: "google".into(),
            vote: false,
            confidence: 0.7,
            nonce: "nonce-g1".into(),
            salt: "salt-1".into(),
        };

        for r in [&r1, &r2, &r3] {
            let c = commit_vote(r).unwrap();
            blind_vote_commit(
                &db,
                &BlindVoteCommitRequest {
                    swarm_id: sid.clone(),
                    target_id: "tsk_1".into(),
                    round: 1,
                    voter_id: c.voter_id.to_ascii_uppercase(),
                    model_family: c.model_family,
                    commitment_hash: c.commitment_hash,
                },
            )
            .unwrap();
        }

        // Case-insensitive duplicate ballot stuffing rejected
        let c_dup = commit_vote(&BlindVoteReveal {
            voter_id: "JUDGE-A1".into(),
            model_family: "anthropic".into(),
            vote: false,
            confidence: 0.5,
            nonce: "n-dup".into(),
            salt: "salt-1".into(),
        })
        .unwrap();
        assert!(matches!(
            blind_vote_commit(
                &db,
                &BlindVoteCommitRequest {
                    swarm_id: sid.clone(),
                    target_id: "tsk_1".into(),
                    round: 1,
                    voter_id: "JUDGE-A1".into(),
                    model_family: "anthropic".into(),
                    commitment_hash: c_dup.commitment_hash,
                },
            ),
            Err(CoreError::Conflict(_))
        ));

        // Reveal first voter, then verify late commit is blocked and vote is redacted in list!
        blind_vote_reveal(
            &db,
            &BlindVoteRevealRequest {
                swarm_id: sid.clone(),
                target_id: "tsk_1".into(),
                round: 1,
                voter_id: r1.voter_id.clone(),
                vote: r1.vote,
                confidence: r1.confidence,
                nonce: r1.nonce.clone(),
                salt: r1.salt.clone(),
            },
        )
        .unwrap();

        let listed_mid = list_blind_votes(&db, &sid, Some("tsk_1"), Some(1)).unwrap();
        assert!(listed_mid.iter().all(|v| v.revealed_vote.is_none()));

        let late_commit = blind_vote_commit(
            &db,
            &BlindVoteCommitRequest {
                swarm_id: sid.clone(),
                target_id: "tsk_1".into(),
                round: 1,
                voter_id: "late-voter".into(),
                model_family: "openai".into(),
                commitment_hash: "0".repeat(64),
            },
        );
        assert!(matches!(late_commit, Err(CoreError::Conflict(_))));

        for r in [&r2, &r3] {
            blind_vote_reveal(
                &db,
                &BlindVoteRevealRequest {
                    swarm_id: sid.clone(),
                    target_id: "tsk_1".into(),
                    round: 1,
                    voter_id: r.voter_id.clone(),
                    vote: r.vote,
                    confidence: r.confidence,
                    nonce: r.nonce.clone(),
                    salt: r.salt.clone(),
                },
            )
            .unwrap();
        }

        // Partial reveal must be rejected unless allow_partial is explicitly requested.
        let partial_err = blind_vote_evaluate(
            &db,
            &BlindVoteEvaluateRequest {
                swarm_id: sid.clone(),
                target_id: "tsk_1".into(),
                round: 1,
                domain: "backend".into(),
                prior_prob: 0.5,
                predicted_peer_means: Default::default(),
                allow_partial: false,
            },
        );
        // Note: all 3 already revealed above; also test partial blocking on a fresh round below.
        assert!(partial_err.is_ok());
        assert_eq!(partial_err.unwrap().revealed_count, 3);

        // Fresh round with 2 commits and only 1 reveal -> blocked unless allow_partial=true
        for (voter, fam, vote, conf, nonce, salt) in [
            ("v1", "openai", true, 0.9, "np1", "sp1"),
            ("v2", "anthropic", true, 0.85, "np2", "sp2"),
        ] {
            let hash = crate::reliability::compute_commitment_hash(vote, conf, nonce, salt).unwrap();
            blind_vote_commit(
                &db,
                &BlindVoteCommitRequest {
                    swarm_id: sid.clone(),
                    target_id: "tsk_partial".into(),
                    round: 1,
                    voter_id: voter.into(),
                    model_family: fam.into(),
                    commitment_hash: hash,
                },
            )
            .unwrap();
        }
        blind_vote_reveal(
            &db,
            &BlindVoteRevealRequest {
                swarm_id: sid.clone(),
                target_id: "tsk_partial".into(),
                round: 1,
                voter_id: "v1".into(),
                vote: true,
                confidence: 0.9,
                nonce: "np1".into(),
                salt: "sp1".into(),
            },
        )
        .unwrap();
        assert!(matches!(
            blind_vote_evaluate(
                &db,
                &BlindVoteEvaluateRequest {
                    swarm_id: sid.clone(),
                    target_id: "tsk_partial".into(),
                    round: 1,
                    domain: "backend".into(),
                    prior_prob: 0.5,
                    predicted_peer_means: Default::default(),
                    allow_partial: false,
                },
            ),
            Err(CoreError::Conflict(_))
        ));
        let partial_ok = blind_vote_evaluate(
            &db,
            &BlindVoteEvaluateRequest {
                swarm_id: sid.clone(),
                target_id: "tsk_partial".into(),
                round: 1,
                domain: "backend".into(),
                prior_prob: 0.5,
                predicted_peer_means: Default::default(),
                allow_partial: true,
            },
        )
        .unwrap();
        assert_eq!(partial_ok.revealed_count, 1);
        assert_eq!(partial_ok.total_committed, 2);
        // No historical calibration Brier scores exist in this DB -> fails closed to abstain=true.
        assert!(partial_ok.eval.conformal_abstain);

        // Miscalibrated lucky PredictionOutcome (confidence=0.0, outcome=true) must LOWER mu and NOT shrink sigma
        let miscal = record_score_event(
            &db,
            &RecordScoreRequest {
                swarm_id: Some(sid.clone()),
                task_id: None,
                event_ref: "pred-miscal-1".into(),
                agent_key: "oracle".into(),
                scorer_key: "verifier-1".into(),
                domain: "backend".into(),
                model_family: "openai".into(),
                kind: ScoreEventKind::PredictionOutcome,
                outcome: true,
                confidence: Some(0.0),
                severity: None,
                evidence_ref: "eval:miscal".into(),
                tokens_used: 0,
                cost_usd: 0.0,
                difficulty_mu: None,
            },
        )
        .unwrap();
        assert!(miscal.event.mu_delta < 0.0, "lucky miscalibrated prediction must lower mu");
        assert!((miscal.rating.sigma - DEFAULT_SIGMA).abs() < 1e-6, "miscalibrated prediction must not tighten sigma");

        // Now verify Tier 2 gate enforcement against live reliability_evals row
        let gates = crate::v2_repo::init_factory_pipeline(
            &db,
            &sid,
            Some("custom"),
            Some(&[crate::v2_domain::CustomStageSpec {
                stage: "tsk_partial".into(),
                name: "Conformal Tier 2 Gate".into(),
                requires_human_approval: true,
            }]),
        )
        .unwrap();
        assert_eq!(gates.len(), 1);
        let blocked = crate::v2_repo::update_stage_gate(
            &db,
            &sid,
            "tsk_partial",
            crate::v2_domain::StageGateStatus::Passed,
            None,
            None,
            Some("Trying to pass despite conformal abstain"),
            true,
        );
        assert!(matches!(blocked, Err(CoreError::Conflict(_))), "conformal abstain must block Passed: {blocked:?}");
        let waived = crate::v2_repo::update_stage_gate(
            &db,
            &sid,
            "tsk_partial",
            crate::v2_domain::StageGateStatus::Waived,
            None,
            None,
            Some("Human reviewed abstention and waived explicitly"),
            true,
        )
        .unwrap();
        assert_eq!(waived.status, crate::v2_domain::StageGateStatus::Waived);

        let eval = blind_vote_evaluate(
            &db,
            &BlindVoteEvaluateRequest {
                swarm_id: sid.clone(),
                target_id: "tsk_1".into(),
                round: 1,
                domain: "backend".into(),
                prior_prob: 0.5,
                predicted_peer_means: Default::default(),
                allow_partial: false,
            },
        )
        .unwrap();
        assert_eq!(eval.revealed_count, 3);
        assert!(eval.peer_scores.is_empty());
        assert!(eval.aggregation.per_vote_weights.iter().any(|&w| (w - std::f64::consts::FRAC_1_SQRT_2).abs() < 1e-6));
        assert!(list_reliability_evals(&db, &sid, 10).unwrap().len() >= 2);

        // Regression: coin-flip PredictionOutcome (confidence=0.5, brier=0.25) must NOT shrink sigma.
        let coin = record_score_event(
            &db,
            &RecordScoreRequest {
                swarm_id: Some(sid.clone()),
                task_id: None,
                event_ref: "pred-coin-1".into(),
                agent_key: "coinflipper".into(),
                scorer_key: "verifier-1".into(),
                domain: "backend".into(),
                model_family: "openai".into(),
                kind: ScoreEventKind::PredictionOutcome,
                outcome: true,
                confidence: Some(0.5),
                severity: None,
                evidence_ref: "eval:coin".into(),
                tokens_used: 0,
                cost_usd: 0.0,
                difficulty_mu: None,
            },
        )
        .unwrap();
        assert!((coin.event.mu_delta).abs() < 1e-9);
        assert!(
            (coin.rating.sigma - DEFAULT_SIGMA).abs() < 1e-6,
            "coin-flip brier=0.25 must not tighten sigma"
        );

        // Regression: duplicate commitment_hash across voters/rounds in same swarm must fail.
        let dup_hash = crate::reliability::compute_commitment_hash(true, 0.8, "uniq-n", "uniq-s").unwrap();
        blind_vote_commit(
            &db,
            &BlindVoteCommitRequest {
                swarm_id: sid.clone(),
                target_id: "tsk_dup".into(),
                round: 1,
                voter_id: "v-a".into(),
                model_family: "openai".into(),
                commitment_hash: dup_hash.clone(),
            },
        )
        .unwrap();
        assert!(matches!(
            blind_vote_commit(
                &db,
                &BlindVoteCommitRequest {
                    swarm_id: sid.clone(),
                    target_id: "tsk_dup".into(),
                    round: 1,
                    voter_id: "v-b".into(),
                    model_family: "anthropic".into(),
                    commitment_hash: dup_hash.clone(),
                },
            ),
            Err(CoreError::Conflict(_))
        ));
        assert!(matches!(
            blind_vote_commit(
                &db,
                &BlindVoteCommitRequest {
                    swarm_id: sid.clone(),
                    target_id: "tsk_dup".into(),
                    round: 2,
                    voter_id: "v-a".into(),
                    model_family: "openai".into(),
                    commitment_hash: dup_hash,
                },
            ),
            Err(CoreError::Conflict(_))
        ));

        // Regression: single-query list_blind_votes masks incomplete round ballots.
        let masked = list_blind_votes(&db, &sid, Some("tsk_partial"), Some(1)).unwrap();
        assert_eq!(masked.len(), 2);
        assert!(masked.iter().all(|v| v.revealed_vote.is_none() && v.revealed_confidence.is_none()));
    }
}
