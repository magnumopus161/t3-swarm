use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ArtifactKind {
    Screenshot,
    Diff,
    Spec,
    TestReport,
    ProofReport,
    Benchmark,
    Pr,
    Log,
    Other,
}

impl ArtifactKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Screenshot => "screenshot",
            Self::Diff => "diff",
            Self::Spec => "spec",
            Self::TestReport => "test_report",
            Self::ProofReport => "proof_report",
            Self::Benchmark => "benchmark",
            Self::Pr => "pr",
            Self::Log => "log",
            Self::Other => "other",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "screenshot" => Some(Self::Screenshot),
            "diff" => Some(Self::Diff),
            "spec" => Some(Self::Spec),
            "test_report" => Some(Self::TestReport),
            "proof_report" => Some(Self::ProofReport),
            "benchmark" => Some(Self::Benchmark),
            "pr" => Some(Self::Pr),
            "log" => Some(Self::Log),
            "other" => Some(Self::Other),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Artifact {
    pub artifact_id: String,
    pub swarm_id: String,
    pub task_id: Option<String>,
    pub member_id: Option<String>,
    pub kind: ArtifactKind,
    pub title: String,
    pub path_or_url: String,
    pub mime_type: Option<String>,
    pub caption: Option<String>,
    pub metadata: Value,
    pub event_seq: Option<i64>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct UsageEntry {
    pub usage_id: i64,
    pub swarm_id: String,
    pub member_id: Option<String>,
    pub task_id: Option<String>,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub source: String,
    pub turn_ref: Option<String>,
    pub input_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_write_tokens: i64,
    pub output_tokens: i64,
    pub reasoning_tokens: i64,
    pub cost_usd: f64,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct MemberTelemetry {
    pub member_id: Option<String>,
    pub member_name: String,
    pub role: Option<String>,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub turns: i64,
    pub input_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_write_tokens: i64,
    pub output_tokens: i64,
    pub reasoning_tokens: i64,
    pub total_tokens: i64,
    pub cache_hit_pct: f64,
    pub cost_usd: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct OptimizationHint {
    pub code: String,
    pub severity: String,
    pub target_member: Option<String>,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SwarmTelemetry {
    pub swarm_id: String,
    pub turns: i64,
    pub input_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_write_tokens: i64,
    pub output_tokens: i64,
    pub reasoning_tokens: i64,
    pub total_tokens: i64,
    pub cache_hit_pct: f64,
    pub total_cost_usd: f64,
    pub cost_budget_usd: Option<f64>,
    pub cost_budget_pct: Option<f64>,
    pub token_budget: Option<i64>,
    pub token_budget_pct: Option<f64>,
    pub by_member: Vec<MemberTelemetry>,
    pub optimization_hints: Vec<OptimizationHint>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CritiqueStance {
    Critique,
    Rebuttal,
    Ruling,
}

impl CritiqueStance {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Critique => "critique",
            Self::Rebuttal => "rebuttal",
            Self::Ruling => "ruling",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "critique" => Some(Self::Critique),
            "rebuttal" => Some(Self::Rebuttal),
            "ruling" => Some(Self::Ruling),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CritiqueSeverity {
    Blocker,
    Major,
    Minor,
    Info,
}

impl CritiqueSeverity {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Blocker => "blocker",
            Self::Major => "major",
            Self::Minor => "minor",
            Self::Info => "info",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "blocker" => Some(Self::Blocker),
            "major" => Some(Self::Major),
            "minor" => Some(Self::Minor),
            "info" => Some(Self::Info),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CritiqueStatus {
    Open,
    Accepted,
    Rebutted,
    Overruled,
    Resolved,
}

impl CritiqueStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Accepted => "accepted",
            Self::Rebutted => "rebutted",
            Self::Overruled => "overruled",
            Self::Resolved => "resolved",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "open" => Some(Self::Open),
            "accepted" => Some(Self::Accepted),
            "rebutted" => Some(Self::Rebutted),
            "overruled" => Some(Self::Overruled),
            "resolved" => Some(Self::Resolved),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Critique {
    pub critique_id: String,
    pub swarm_id: String,
    pub task_id: Option<String>,
    pub post_seq: Option<i64>,
    pub author_member_id: Option<String>,
    pub author_name: Option<String>,
    pub target_member_id: Option<String>,
    pub target_name: Option<String>,
    pub stance: CritiqueStance,
    pub severity: CritiqueSeverity,
    pub evidence_ref: String,
    pub claim: String,
    pub repro_or_fix: Option<String>,
    pub round: u32,
    pub status: CritiqueStatus,
    pub parent_critique_id: Option<String>,
    pub created_at: String,
    pub resolved_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Checkpoint {
    pub checkpoint_id: String,
    pub swarm_id: String,
    pub member_id: Option<String>,
    pub member_name: Option<String>,
    pub task_id: Option<String>,
    pub reason: String,
    pub summary: String,
    pub touched_files: Vec<String>,
    pub verified_cmds: Vec<String>,
    pub next_steps: Vec<String>,
    pub git_branch: Option<String>,
    pub git_head_sha: Option<String>,
    pub est_context_tokens: Option<i64>,
    pub rehydration_prompt: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MemoryTier {
    Semantic,
    Episodic,
    Lesson,
    Decision,
}

impl MemoryTier {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Semantic => "semantic",
            Self::Episodic => "episodic",
            Self::Lesson => "lesson",
            Self::Decision => "decision",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "semantic" => Some(Self::Semantic),
            "episodic" => Some(Self::Episodic),
            "lesson" => Some(Self::Lesson),
            "decision" => Some(Self::Decision),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct MemoryEntry {
    pub memory_id: String,
    pub repo_scope: String,
    pub tier: MemoryTier,
    pub title: String,
    pub content: String,
    pub tags: Vec<String>,
    pub touched_paths: Vec<String>,
    pub verified_commit: Option<String>,
    pub confidence: f64,
    pub hit_count: i64,
    pub stale: bool,
    pub source_swarm_id: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SwarmKvEntry {
    pub swarm_id: String,
    pub key: String,
    pub value: Value,
    pub updated_by_member_id: Option<String>,
    pub updated_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SkillSourceType {
    BuiltinProfile,
    LocalSkill,
    Harvested,
    LlmsTxt,
    PostMortem,
}

impl SkillSourceType {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::BuiltinProfile => "builtin_profile",
            Self::LocalSkill => "local_skill",
            Self::Harvested => "harvested",
            Self::LlmsTxt => "llms_txt",
            Self::PostMortem => "post_mortem",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "builtin_profile" => Some(Self::BuiltinProfile),
            "local_skill" => Some(Self::LocalSkill),
            "harvested" => Some(Self::Harvested),
            "llms_txt" => Some(Self::LlmsTxt),
            "post_mortem" => Some(Self::PostMortem),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SkillCatalogEntry {
    pub skill_id: String,
    pub domain: String,
    pub title: String,
    pub source_type: SkillSourceType,
    pub source_uri: Option<String>,
    pub content_md: String,
    pub tags: Vec<String>,
    pub recommended_role: Option<String>,
    pub recommended_model_tier: Option<String>,
    pub installed_path: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum QuotaStatus {
    Available,
    Exhausted,
    Degraded,
}

impl QuotaStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Available => "available",
            Self::Exhausted => "exhausted",
            Self::Degraded => "degraded",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "available" => Some(Self::Available),
            "exhausted" => Some(Self::Exhausted),
            "degraded" => Some(Self::Degraded),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ProviderQuota {
    pub provider: String,
    pub model: String,
    pub status: QuotaStatus,
    pub reason: Option<String>,
    pub reset_at: Option<String>,
    pub scheduled_resume_task_id: Option<String>,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct QuotaRouteTarget {
    pub provider: String,
    pub model: String,
    #[serde(default)]
    pub options: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "decision", rename_all = "snake_case")]
pub enum QuotaRouteDecision {
    Failover {
        provider: String,
        model: String,
        options: Value,
        reason: String,
    },
    PauseAndSchedule {
        earliest_reset_at: Option<String>,
        reason: String,
        schedule_task_payload: Value,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StageGateStatus {
    Pending,
    Running,
    Passed,
    Failed,
    Waived,
}

impl StageGateStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Running => "running",
            Self::Passed => "passed",
            Self::Failed => "failed",
            Self::Waived => "waived",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "pending" => Some(Self::Pending),
            "running" => Some(Self::Running),
            "passed" => Some(Self::Passed),
            "failed" => Some(Self::Failed),
            "waived" => Some(Self::Waived),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct CustomStageSpec {
    pub stage: String,
    pub name: String,
    #[serde(default)]
    pub requires_human_approval: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct StageGate {
    pub gate_id: String,
    pub swarm_id: String,
    pub stage: String,
    pub name: String,
    pub status: StageGateStatus,
    #[serde(default)]
    pub requires_human_approval: bool,
    #[serde(default)]
    pub approved_by_human: bool,
    pub required_cmd: Option<String>,
    pub evidence_artifact_id: Option<String>,
    pub checked_by_member_id: Option<String>,
    pub notes: Option<String>,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SwarmV2Bundle {
    pub swarm_id: String,
    pub telemetry: SwarmTelemetry,
    pub artifacts: Vec<Artifact>,
    pub critiques: Vec<Critique>,
    pub checkpoints: Vec<Checkpoint>,
    pub stage_gates: Vec<StageGate>,
    pub quotas: Vec<ProviderQuota>,
    pub kv: Vec<SwarmKvEntry>,
}
