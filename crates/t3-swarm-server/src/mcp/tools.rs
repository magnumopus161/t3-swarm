use std::collections::{HashMap, HashSet};

use rmcp::{
    handler::server::{
        router::tool::ToolRouter,
        tool::ToolCallContext,
        wrapper::Parameters,
    },
    model::{
        CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation,
        ListResourceTemplatesResult, ListResourcesResult, ListToolsResult, MetaObject,
        PaginatedRequestParams, ProtocolVersion, ReadResourceRequestParams, ReadResourceResponse,
        ServerCapabilities, ServerConfig, Tool,
    },
    service::{RequestContext, RoleServer},
    tool, tool_router, ErrorData as McpError, ServerHandler,
};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};
use t3_swarm_core::{
    domain_packs::{self, DomainPack},
    delivery::{DeliveryScope, SkillEvalCase, evaluate_skill},
    repo::{self, *},
    resource_governor::{self, GovernorPolicy, HostResourcesReport, ScheduledTaskSpec},
    scoring_repo::{
        self, BlindVoteCommitRequest, BlindVoteEvaluateRequest, BlindVoteRevealRequest,
        RecordScoreRequest, ScoreEventKind,
    },
    v2_repo::{self, *},
    ArtifactKind, ControlAction, CoreError, CritiqueSeverity, CritiqueStance, CritiqueStatus,
    CustomStageSpec, MemberRole, MemberState, MemoryTier, PostKind, QuotaRouteTarget,
    QuotaStatus, SkillSourceType, StageGateStatus, SwarmStatus, TaskStatus, WorkspaceMode,
};

use crate::mcp::resources::{
    list_resource_templates_impl, list_resources_impl, read_resource_impl, UI_DASHBOARD_URI,
    UI_MIME_TYPE,
};
use crate::state::AppState;

fn ok_result(summary: String, value: Value) -> Result<CallToolResult, McpError> {
    let json_text = serde_json::to_string(&value).unwrap_or_else(|_| "{}".to_string());
    let mut res = CallToolResult::structured(value);
    res.content = vec![ContentBlock::text(summary), ContentBlock::text(json_text)];
    Ok(res)
}

fn err_result(err: CoreError) -> Result<CallToolResult, McpError> {
    let mut res = CallToolResult::structured_error(err.to_error_envelope());
    res.content = vec![ContentBlock::text(format!("[{}] {}", err.code(), err))];
    Ok(res)
}

const PACK_MATCH_THRESHOLD: f64 = 0.35;

fn factory_gate_enforcement() -> Value {
    json!({
        "human_approval": "daemon_enforced_when_required",
        "implementation_readiness": "daemon_enforced_when_configured",
        "statistical_checks": "daemon_enforced_when_eval_present",
        "pack_artifact_requirements": "coordinator_review",
    })
}

fn builtin_pack(pack_id: &str) -> Result<DomainPack, CoreError> {
    domain_packs::builtin_domain_packs()
        .into_iter()
        .find(|p| p.pack_id == pack_id)
        .ok_or_else(|| CoreError::InvalidArgument(format!("unknown domain pack '{pack_id}'")))
}

fn parse_enum_opt<T, F>(raw: Option<String>, field: &str, f: F) -> Result<Option<T>, CoreError>
where
    F: FnOnce(&str) -> Option<T>,
{
    match raw {
        Some(s) => f(&s)
            .map(Some)
            .ok_or_else(|| CoreError::InvalidArgument(format!("invalid {field}: '{s}'"))),
        None => Ok(None),
    }
}

fn normalize_quota_policy(raw: Option<Value>) -> Option<Value> {
    raw.map(|v| match v {
        Value::Array(arr) => json!({ "default": arr }),
        other => other,
    })
}

// ============================================================================
// Tool Input DTOs (all 37 canonical MCP tools)
// ============================================================================

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SwarmInitParams {
    pub title: String,
    #[serde(default)]
    pub goal: String,
    pub repo_root: Option<String>,
    pub base_branch: Option<String>,
    pub max_bounce_budget: Option<u32>,
    pub bounce_window_secs: Option<u32>,
    pub monitor_idle_secs: Option<u32>,
    pub auto_monitor_enabled: Option<bool>,
    pub default_workspace_mode: Option<WorkspaceMode>,
    pub metadata: Option<Value>,
    pub client_request_id: Option<String>,
    pub max_spawn_depth: Option<u32>,
    #[serde(alias = "max_active_workers")]
    pub max_active_members: Option<u32>,
    #[serde(alias = "budget_usd")]
    pub cost_budget_usd: Option<f64>,
    #[serde(alias = "budget_tokens")]
    pub token_budget: Option<i64>,
    #[serde(alias = "fallback_models")]
    pub quota_policy: Option<Value>,
    pub pipeline_template: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SwarmUpdateParams {
    pub swarm_id: String,
    pub title: Option<String>,
    pub goal: Option<String>,
    pub repo_root: Option<String>,
    pub base_branch: Option<String>,
    pub max_bounce_budget: Option<u32>,
    pub bounce_window_secs: Option<u32>,
    pub monitor_idle_secs: Option<u32>,
    pub auto_monitor_enabled: Option<bool>,
    pub default_workspace_mode: Option<WorkspaceMode>,
    pub metadata: Option<Value>,
    pub client_request_id: Option<String>,
    pub max_spawn_depth: Option<u32>,
    #[serde(alias = "max_active_workers")]
    pub max_active_members: Option<u32>,
    #[serde(alias = "budget_usd")]
    pub cost_budget_usd: Option<f64>,
    #[serde(alias = "budget_tokens")]
    pub token_budget: Option<i64>,
    #[serde(alias = "fallback_models")]
    pub quota_policy: Option<Value>,
    pub pipeline_template: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SwarmIdParams {
    pub swarm_id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SwarmListParams {
    pub status: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SwarmControlParams {
    pub swarm_id: String,
    pub action: ControlAction,
    pub client_request_id: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SwarmAddMemberParams {
    pub swarm_id: String,
    pub name: String,
    pub role: MemberRole,
    pub group_name: Option<String>,
    pub count: Option<u32>,
    pub tasks: Option<Vec<String>>,
    pub workspace_mode: Option<WorkspaceMode>,
    pub worktree_path: Option<String>,
    pub worktree_branch: Option<String>,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub model_options: Option<Value>,
    pub t3_thread_id: Option<String>,
    pub t3_task_id: Option<String>,
    #[serde(default)]
    pub brief: String,
    pub post_brief: Option<bool>,
    pub metadata: Option<Value>,
    pub client_request_id: Option<String>,
    pub parent_member: Option<String>,
    pub can_spawn_helpers: Option<bool>,
    pub profile_id: Option<String>,
    #[serde(alias = "forked_from")]
    pub forked_from_member: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SwarmUpdateMemberParams {
    pub swarm_id: String,
    pub member: String,
    pub state: Option<MemberState>,
    pub group_name: Option<String>,
    pub workspace_mode: Option<WorkspaceMode>,
    pub worktree_path: Option<String>,
    pub worktree_branch: Option<String>,
    pub has_unlanded_changes: Option<bool>,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub model_options: Option<Value>,
    pub t3_thread_id: Option<String>,
    pub t3_task_id: Option<String>,
    pub pending_approval_count: Option<u32>,
    pub quota_reason: Option<String>,
    pub brief: Option<String>,
    pub metadata: Option<Value>,
    pub profile_id: Option<String>,
    pub client_request_id: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SwarmKillMemberParams {
    pub swarm_id: String,
    pub member: String,
    pub reason: Option<String>,
    #[serde(default)]
    pub worktree_landed: bool,
    #[serde(default)]
    pub force: bool,
    pub client_request_id: Option<String>,
    pub actor_member: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SwarmPostParams {
    pub swarm_id: String,
    pub author: Option<String>,
    pub kind: PostKind,
    pub body: String,
    pub task_id: Option<String>,
    pub reply_to_seq: Option<i64>,
    pub metadata: Option<Value>,
    pub client_request_id: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SwarmBoardReadParams {
    pub swarm_id: String,
    pub since_seq: Option<i64>,
    pub limit: Option<usize>,
    pub kind: Option<PostKind>,
    pub task_id: Option<String>,
    pub reader_member: Option<String>,
    #[serde(default)]
    pub advance_cursor: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SkillEvaluateParams {
    pub cases: Vec<SkillEvalCase>,
    #[serde(default)]
    pub review_blockers: Vec<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SwarmTaskCreateParams {
    pub swarm_id: String,
    pub task_id: Option<String>,
    pub parent_task_id: Option<String>,
    pub title: String,
    #[serde(default)]
    pub description: String,
    pub priority: Option<u8>,
    pub owner: Option<String>,
    pub reviewer: Option<String>,
    #[serde(default)]
    pub owned_paths: Vec<String>,
    pub verification_cmd: Option<String>,
    pub max_attempts: Option<u32>,
    #[serde(default)]
    pub depends_on: Vec<String>,
    pub metadata: Option<Value>,
    pub client_request_id: Option<String>,
    pub stage: Option<String>,
    pub merge_status: Option<String>,
    pub branch_name: Option<String>,
    pub head_sha: Option<String>,
    pub pr_url: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SwarmTaskUpdateParams {
    pub swarm_id: String,
    pub task_id: String,
    pub title: Option<String>,
    pub description: Option<String>,
    /// Reject the update if the task's current status differs. Use pending to claim ready work.
    pub expected_status: Option<TaskStatus>,
    pub status: Option<TaskStatus>,
    pub priority: Option<u8>,
    pub owner: Option<String>,
    pub reviewer: Option<String>,
    pub owned_paths: Option<Vec<String>>,
    pub verification_cmd: Option<String>,
    pub attempt_count: Option<u32>,
    pub max_attempts: Option<u32>,
    pub blocked_reason: Option<String>,
    pub result_summary: Option<String>,
    pub metadata: Option<Value>,
    pub client_request_id: Option<String>,
    pub stage: Option<String>,
    pub merge_status: Option<String>,
    pub branch_name: Option<String>,
    pub head_sha: Option<String>,
    pub pr_url: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SwarmTaskListParams {
    pub swarm_id: String,
    pub status: Option<TaskStatus>,
    pub owner: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SwarmTaskDepParams {
    pub swarm_id: String,
    pub task_id: String,
    pub depends_on_task_id: String,
    pub op: String,
    pub client_request_id: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SwarmOpenUiParams {
    pub swarm_id: Option<String>,
    #[serde(default = "default_tab")]
    pub initial_tab: String,
    pub focus_member: Option<String>,
    pub focus_task_id: Option<String>,
    pub replay_at_seq: Option<i64>,
}

fn default_tab() -> String {
    "graph".to_string()
}

fn default_memory_limit() -> usize {
    10
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SwarmArtifactAddParams {
    pub swarm_id: String,
    pub task_id: Option<String>,
    pub member: Option<String>,
    pub kind: ArtifactKind,
    pub title: String,
    pub path_or_url: String,
    pub mime_type: Option<String>,
    pub caption: Option<String>,
    pub metadata: Option<Value>,
    pub event_seq: Option<i64>,
    /// Evidence Dossier capture slot: "before" or "after".
    pub slot: Option<String>,
    /// Evidence Dossier viewport: "desktop", "mobile", "tablet", or "cli".
    pub viewport: Option<String>,
    /// Shared identifier grouping paired before/after artifacts.
    pub comparison_group: Option<String>,
    /// Concrete verification steps or command with expected output.
    pub how_to_test: Option<String>,
    /// Concise summary of the change scope.
    pub scope_summary: Option<String>,
    /// Key implementation notes, contributors, and tradeoffs.
    pub implementation_notes: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SwarmUsageReportParams {
    pub swarm_id: String,
    pub member: Option<String>,
    pub task_id: Option<String>,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub source: Option<String>,
    pub turn_ref: Option<String>,
    #[serde(default)]
    pub input_tokens: i64,
    #[serde(default)]
    pub cache_read_tokens: i64,
    #[serde(default)]
    pub cache_write_tokens: i64,
    #[serde(default)]
    pub output_tokens: i64,
    #[serde(default)]
    pub reasoning_tokens: i64,
    pub cost_usd: Option<f64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SwarmCritiqueParams {
    pub swarm_id: String,
    /// Action to perform: "post" (default) or "list".
    pub action: Option<String>,
    pub task_id: Option<String>,
    pub author: Option<String>,
    pub target: Option<String>,
    pub stance: Option<CritiqueStance>,
    pub severity: Option<CritiqueSeverity>,
    pub evidence_ref: Option<String>,
    pub claim: Option<String>,
    pub repro_or_fix: Option<String>,
    pub round: Option<u32>,
    pub parent_critique_id: Option<String>,
    pub resolution_status: Option<CritiqueStatus>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SwarmCheckpointParams {
    pub swarm_id: String,
    /// Action to perform: "save" (default) or "list".
    pub action: Option<String>,
    pub member: Option<String>,
    pub task_id: Option<String>,
    pub reason: Option<String>,
    pub summary: Option<String>,
    #[serde(default)]
    pub touched_files: Vec<String>,
    #[serde(default)]
    pub verified_cmds: Vec<String>,
    #[serde(default)]
    pub next_steps: Vec<String>,
    pub git_branch: Option<String>,
    pub git_head_sha: Option<String>,
    pub est_context_tokens: Option<i64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SwarmMemoryPutParams {
    pub repo_scope: Option<String>,
    pub tier: MemoryTier,
    pub title: String,
    pub content: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub touched_paths: Vec<String>,
    pub verified_commit: Option<String>,
    pub confidence: Option<f64>,
    pub source_swarm_id: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SwarmMemorySearchParams {
    #[serde(default)]
    pub query: String,
    pub repo_scope: Option<String>,
    pub tier: Option<MemoryTier>,
    #[serde(default = "default_memory_limit")]
    pub limit: usize,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SwarmSkillSearchParams {
    pub query: Option<String>,
    pub domain: Option<String>,
    pub limit: Option<usize>,
    pub offset: Option<usize>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SwarmSkillUpsertParams {
    pub skill_id: String,
    pub domain: String,
    pub title: String,
    pub source_type: SkillSourceType,
    pub source_uri: Option<String>,
    pub content_md: String,
    #[serde(default)]
    pub tags: Vec<String>,
    pub recommended_role: Option<String>,
    pub recommended_model_tier: Option<String>,
    pub installed_path: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SwarmQuotaRouteParams {
    /// Action to perform: "route" (default), "report", or "list".
    pub action: Option<String>,
    pub swarm_id: Option<String>,
    pub role_or_profile: Option<String>,
    #[serde(default)]
    pub fallback_candidates: Vec<QuotaRouteTarget>,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub status: Option<QuotaStatus>,
    pub reason: Option<String>,
    pub reset_at: Option<String>,
    pub scheduled_resume_task_id: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SwarmFactoryInitParams {
    pub swarm_id: String,
    pub template: Option<String>,
    pub custom_stages: Option<Vec<CustomStageSpec>>,
    /// Built-in domain pack whose stages to use (see swarm_domain_pack). Exclusive with template/custom_stages.
    pub pack_id: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SwarmDomainPackParams {
    /// Task description: selects the best built-in pack, or synthesizes one for an unseen domain.
    pub task: Option<String>,
    /// Fetch one built-in pack by id.
    pub pack_id: Option<String>,
    /// MCP tool names to bind into a synthesized pack.
    #[serde(default)]
    pub available_mcp_tools: Vec<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SwarmFactoryGateParams {
    pub swarm_id: String,
    /// Action to perform: "update" (default) or "list".
    pub action: Option<String>,
    #[serde(alias = "gate_id", alias = "stage_or_id")]
    pub stage: Option<String>,
    pub status: Option<StageGateStatus>,
    pub evidence_artifact_id: Option<String>,
    pub member: Option<String>,
    pub notes: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SwarmResourcePlanParams {
    /// Optional swarm ID used to auto-load open tasks and DAG edges when `tasks` is omitted.
    pub swarm_id: Option<String>,
    /// Optional explicit task specs to pack into safe CPU+RAM dispatch waves.
    pub tasks: Option<Vec<ScheduledTaskSpec>>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SwarmScoreRecordParams {
    pub swarm_id: Option<String>,
    pub task_id: Option<String>,
    /// Idempotency key preventing duplicate score replay for one verified event.
    pub event_ref: String,
    pub agent_key: String,
    /// Must differ from agent_key (self-scoring forbidden).
    pub scorer_key: String,
    pub domain: Option<String>,
    pub model_family: String,
    pub kind: ScoreEventKind,
    pub outcome: bool,
    /// Optional predicted probability `[0, 1]` used for Brier/Log proper scoring.
    pub confidence: Option<f64>,
    pub severity: Option<CritiqueSeverity>,
    /// Mandatory concrete evidence reference (`file:line`, test output, artifact ID).
    pub evidence_ref: String,
    #[serde(default)]
    pub tokens_used: i64,
    #[serde(default)]
    pub cost_usd: f64,
    pub difficulty_mu: Option<f64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SwarmBlindVoteParams {
    /// Action: "commit", "reveal", "evaluate", or "list".
    pub action: String,
    pub swarm_id: String,
    pub target_id: Option<String>,
    pub round: Option<u32>,
    pub voter_id: Option<String>,
    pub model_family: Option<String>,
    pub commitment_hash: Option<String>,
    pub vote: Option<bool>,
    pub confidence: Option<f64>,
    pub nonce: Option<String>,
    #[serde(default)]
    pub salt: String,
    pub domain: Option<String>,
    pub prior_prob: Option<f64>,
    #[serde(default)]
    pub predicted_peer_means: HashMap<String, f64>,
    /// Allow evaluating an incomplete blind-vote round (defaults to false).
    #[serde(default)]
    pub allow_partial: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SwarmLeaderboardParams {
    pub domain: Option<String>,
    pub swarm_id: Option<String>,
    pub limit: Option<usize>,
    /// Optional agent_key to include recent audited score events for.
    pub include_events_for: Option<String>,
}

// ============================================================================
// MCP Server
// ============================================================================

#[derive(Clone)]
pub struct SwarmMcpServer {
    state: AppState,
    tool_router: ToolRouter<Self>,
}

#[tool_router]
impl SwarmMcpServer {
    pub fn new(state: AppState) -> Self {
        Self {
            state,
            tool_router: Self::tool_router(),
        }
    }

    // --- Lifecycle (5) ---

    #[tool(name = "swarm_init", description = "Create a new persistent swarm in SQLite WAL.")]
    async fn swarm_init(&self, Parameters(p): Parameters<SwarmInitParams>) -> Result<CallToolResult, McpError> {
        let req = InitSwarmRequest {
            title: p.title,
            goal: p.goal,
            repo_root: p.repo_root,
            base_branch: p.base_branch,
            max_bounce_budget: p.max_bounce_budget,
            bounce_window_secs: p.bounce_window_secs,
            monitor_idle_secs: p.monitor_idle_secs,
            auto_monitor_enabled: p.auto_monitor_enabled,
            default_workspace_mode: p.default_workspace_mode,
            metadata: p.metadata,
            client_request_id: p.client_request_id,
            max_spawn_depth: p.max_spawn_depth,
            max_active_members: p.max_active_members,
            cost_budget_usd: p.cost_budget_usd,
            token_budget: p.token_budget,
            quota_policy: normalize_quota_policy(p.quota_policy),
            pipeline_template: p.pipeline_template,
        };
        match repo::init_swarm(&self.state.db, &req) {
            Ok(out) => {
                self.state.publish_events(&out.events);
                let sid = out.data.swarm_id.clone();
                let port = self.state.port();
                let summary = format!("Created swarm `{sid}` ({}) — Dashboard: http://127.0.0.1:{port}/swarm/{sid}", out.data.title);
                ok_result(summary, json!({ "swarm": out.data, "idempotent_replay": out.idempotent_replay }))
            }
            Err(e) => err_result(e),
        }
    }

    #[tool(name = "swarm_update", description = "Update swarm metadata, goal, or guard configuration.")]
    async fn swarm_update(&self, Parameters(p): Parameters<SwarmUpdateParams>) -> Result<CallToolResult, McpError> {
        let req = UpdateSwarmRequest {
            swarm_id: p.swarm_id,
            title: p.title,
            goal: p.goal,
            repo_root: p.repo_root,
            base_branch: p.base_branch,
            max_bounce_budget: p.max_bounce_budget,
            bounce_window_secs: p.bounce_window_secs,
            monitor_idle_secs: p.monitor_idle_secs,
            auto_monitor_enabled: p.auto_monitor_enabled,
            default_workspace_mode: p.default_workspace_mode,
            metadata: p.metadata,
            client_request_id: p.client_request_id,
            max_spawn_depth: p.max_spawn_depth,
            max_active_members: p.max_active_members,
            cost_budget_usd: p.cost_budget_usd,
            token_budget: p.token_budget,
            quota_policy: normalize_quota_policy(p.quota_policy),
            pipeline_template: p.pipeline_template,
        };
        match repo::update_swarm(&self.state.db, &req) {
            Ok(out) => {
                self.state.publish_events(&out.events);
                ok_result(
                    format!("Updated swarm `{}`.", out.data.swarm_id),
                    json!({ "swarm": out.data, "idempotent_replay": out.idempotent_replay }),
                )
            }
            Err(e) => err_result(e),
        }
    }

    #[tool(name = "swarm_get", description = "Get full snapshot of a swarm (members, board posts, tasks, DAG, events, stats).")]
    async fn swarm_get(&self, Parameters(p): Parameters<SwarmIdParams>) -> Result<CallToolResult, McpError> {
        match repo::get_snapshot(&self.state.db, &p.swarm_id) {
            Ok(snap) => ok_result(
                format!(
                    "Swarm `{}` ({}) — {} members, {} posts, {}/{} tasks done, seq={}",
                    snap.swarm.swarm_id,
                    snap.swarm.status.as_str(),
                    snap.stats.members_total,
                    snap.stats.posts_total,
                    snap.stats.tasks_done,
                    snap.stats.tasks_total,
                    snap.latest_event_seq,
                ),
                serde_json::to_value(snap).unwrap(),
            ),
            Err(e) => err_result(e),
        }
    }

    #[tool(name = "swarm_list", description = "List all swarms with summary statistics.")]
    async fn swarm_list(&self, Parameters(p): Parameters<SwarmListParams>) -> Result<CallToolResult, McpError> {
        let filter = match parse_enum_opt(p.status, "status", SwarmStatus::parse) {
            Ok(f) => f,
            Err(e) => return err_result(e),
        };
        match repo::list_swarms(&self.state.db, filter) {
            Ok(swarms) => ok_result(
                format!("Found {} swarm(s).", swarms.len()),
                json!({ "swarms": swarms }),
            ),
            Err(e) => err_result(e),
        }
    }

    #[tool(name = "swarm_control", description = "Apply lifecycle or steering control action (pause, resume, complete, close, user_post, kill_member, switch_model, update_task).")]
    async fn swarm_control(&self, Parameters(p): Parameters<SwarmControlParams>) -> Result<CallToolResult, McpError> {
        let is_user_post = matches!(p.action, ControlAction::UserPost { .. });
        let req = ControlRequest {
            swarm_id: p.swarm_id.clone(),
            action: p.action,
            client_request_id: p.client_request_id,
        };
        match repo::apply_control(&self.state.db, &req) {
            Ok(out) => {
                self.state.publish_events(&out.events);
                if is_user_post
                    && !out.idempotent_replay
                    && let Ok(post_res) =
                        serde_json::from_value::<PostBoardResult>(out.data.clone())
                {
                    self.state.wake_dispatcher.enqueue_from_post(
                        &self.state.db,
                        Some(&self.state.event_hub),
                        &post_res.post,
                        &post_res.wake_targets,
                    );
                }
                ok_result(
                    format!("Applied control action to `{}` ({} events emitted).", p.swarm_id, out.events.len()),
                    json!({ "ok": true, "result": out.data, "events_emitted": out.events.len(), "idempotent_replay": out.idempotent_replay }),
                )
            }
            Err(e) => err_result(e),
        }
    }

    // --- Members (4) ---

    #[tool(name = "swarm_add_member", description = "Add a named member, homogeneous pool (count), or sharded pool (tasks) and optionally post public brief.")]
    async fn swarm_add_member(&self, Parameters(p): Parameters<SwarmAddMemberParams>) -> Result<CallToolResult, McpError> {
        let req = AddMemberRequest {
            swarm_id: p.swarm_id,
            name: p.name,
            role: p.role,
            group_name: p.group_name,
            count: p.count,
            tasks: p.tasks,
            workspace_mode: p.workspace_mode,
            worktree_path: p.worktree_path,
            worktree_branch: p.worktree_branch,
            provider: p.provider,
            model: p.model,
            model_options: p.model_options,
            t3_thread_id: p.t3_thread_id,
            t3_task_id: p.t3_task_id,
            brief: p.brief,
            post_brief: p.post_brief,
            metadata: p.metadata,
            client_request_id: p.client_request_id,
            parent_member: p.parent_member,
            can_spawn_helpers: p.can_spawn_helpers,
            profile_id: p.profile_id,
            forked_from_member: p.forked_from_member,
        };
        match repo::add_members(&self.state.db, &req) {
            Ok(out) => {
                self.state.publish_events(&out.events);
                let names: Vec<&str> = out.data.iter().map(|m| m.name.as_str()).collect();
                ok_result(
                    format!("Added {} member(s): {}", out.data.len(), names.join(", ")),
                    json!({ "members": out.data, "idempotent_replay": out.idempotent_replay }),
                )
            }
            Err(e) => err_result(e),
        }
    }

    #[tool(name = "swarm_update_member", description = "Update member state (active/waiting/paused_quota), provider/model, profile_id, T3 thread/task binding, or worktree info.")]
    async fn swarm_update_member(&self, Parameters(p): Parameters<SwarmUpdateMemberParams>) -> Result<CallToolResult, McpError> {
        let req = UpdateMemberRequest {
            swarm_id: p.swarm_id,
            member: p.member,
            state: p.state,
            group_name: p.group_name,
            workspace_mode: p.workspace_mode,
            worktree_path: p.worktree_path,
            worktree_branch: p.worktree_branch,
            has_unlanded_changes: p.has_unlanded_changes,
            provider: p.provider,
            model: p.model,
            model_options: p.model_options,
            t3_thread_id: p.t3_thread_id,
            t3_task_id: p.t3_task_id,
            pending_approval_count: p.pending_approval_count,
            quota_reason: p.quota_reason,
            brief: p.brief,
            metadata: p.metadata,
            profile_id: p.profile_id,
            client_request_id: p.client_request_id,
        };
        match repo::update_member(&self.state.db, &req) {
            Ok(out) => {
                self.state.publish_events(&out.events);
                ok_result(
                    format!("Updated member `{}` (state={}).", out.data.name, out.data.state.as_str()),
                    json!({ "member": out.data, "idempotent_replay": out.idempotent_replay }),
                )
            }
            Err(e) => err_result(e),
        }
    }

    #[tool(name = "swarm_kill_member", description = "Permanently retire a member (guards worktree members unless worktree_landed=true or force=true).")]
    async fn swarm_kill_member(&self, Parameters(p): Parameters<SwarmKillMemberParams>) -> Result<CallToolResult, McpError> {
        let req = KillMemberRequest {
            swarm_id: p.swarm_id,
            member: p.member,
            reason: p.reason,
            worktree_landed: p.worktree_landed,
            force: p.force,
            client_request_id: p.client_request_id,
            actor_member: p.actor_member,
        };
        match repo::kill_member(&self.state.db, &req) {
            Ok(out) => {
                self.state.publish_events(&out.events);
                ok_result(
                    format!("Killed member `{}`.", out.data.name),
                    json!({ "member": out.data, "idempotent_replay": out.idempotent_replay }),
                )
            }
            Err(e) => err_result(e),
        }
    }

    #[tool(name = "swarm_status", description = "Quick status roster with unread counts, state breakdown, and pending approvals.")]
    async fn swarm_status(&self, Parameters(p): Parameters<SwarmIdParams>) -> Result<CallToolResult, McpError> {
        match repo::get_snapshot(&self.state.db, &p.swarm_id) {
            Ok(snap) => {
                let latest_post = snap.swarm.next_post_seq;
                let roster: Vec<Value> = snap
                    .members
                    .iter()
                    .map(|m| {
                        json!({
                            "member_id": m.member_id,
                            "name": m.name,
                            "group_name": m.group_name,
                            "role": m.role,
                            "state": m.state,
                            "workspace_mode": m.workspace_mode,
                            "provider": m.provider,
                            "model": m.model,
                            "t3_thread_id": m.t3_thread_id,
                            "t3_task_id": m.t3_task_id,
                            "has_unlanded_changes": m.has_unlanded_changes,
                            "pending_approval_count": m.pending_approval_count,
                            "unread_count": (latest_post - m.last_read_post_seq).max(0),
                            "parent_member_id": m.parent_member_id,
                            "spawn_depth": m.spawn_depth,
                            "can_spawn_helpers": m.can_spawn_helpers,
                            "profile_id": m.profile_id,
                            "forked_from_member_id": m.forked_from_member_id,
                        })
                    })
                    .collect();
                ok_result(
                    format!(
                        "Swarm `{}`: {} active, {} waiting, {} paused_quota, {} killed | {}/{} tasks done",
                        snap.swarm.swarm_id,
                        snap.stats.members_active,
                        snap.stats.members_waiting,
                        snap.stats.members_paused_quota,
                        snap.stats.members_killed,
                        snap.stats.tasks_done,
                        snap.stats.tasks_total
                    ),
                    json!({
                        "swarm_id": snap.swarm.swarm_id,
                        "status": snap.swarm.status,
                        "stats": snap.stats,
                        "members": roster,
                    }),
                )
            }
            Err(e) => err_result(e),
        }
    }

    // --- Shared Board (2) ---

    #[tool(name = "swarm_post", description = "Post a message to the shared board, resolve @mentions, enforce anti-ping-pong budget, and return wake_targets.")]
    async fn swarm_post(&self, Parameters(p): Parameters<SwarmPostParams>) -> Result<CallToolResult, McpError> {
        let req = PostBoardRequest {
            swarm_id: p.swarm_id,
            author: p.author,
            kind: p.kind,
            body: p.body,
            task_id: p.task_id,
            reply_to_seq: p.reply_to_seq,
            metadata: p.metadata,
            client_request_id: p.client_request_id,
        };
        match repo::post_board(&self.state.db, &req) {
            Ok(out) => {
                self.state.publish_events(&out.events);
                if !out.idempotent_replay {
                    self.state.wake_dispatcher.enqueue_from_post(
                        &self.state.db,
                        Some(&self.state.event_hub),
                        &out.data.post,
                        &out.data.wake_targets,
                    );
                }
                let wakes: Vec<&str> = out.data.wake_targets.iter().map(|w| w.name.as_str()).collect();
                let summary = format!(
                    "Posted #{} ({}) by @{} — wake_targets: [{}]{}",
                    out.data.post.post_seq,
                    out.data.post.kind.as_str(),
                    out.data.post.author_label,
                    wakes.join(", "),
                    if out.data.bounce_exceeded { " [BUDGET EXCEEDED — escalated to @coordinator]" } else { "" }
                );
                ok_result(
                    summary,
                    json!({
                        "post": out.data.post,
                        "wake_targets": out.data.wake_targets,
                        "bounce_exceeded": out.data.bounce_exceeded,
                        "idempotent_replay": out.idempotent_replay,
                    }),
                )
            }
            Err(e) => err_result(e),
        }
    }

    #[tool(name = "swarm_board_read", description = "Read posts from the shared board since a given post_seq, with optional filtering and cursor advance.")]
    async fn swarm_board_read(&self, Parameters(p): Parameters<SwarmBoardReadParams>) -> Result<CallToolResult, McpError> {
        match repo::read_board(
            &self.state.db,
            &p.swarm_id,
            p.since_seq,
            p.limit,
            p.kind,
            p.task_id.as_deref(),
            p.reader_member.as_deref(),
            p.advance_cursor,
        ) {
            Ok((posts, latest_post_seq)) => ok_result(
                format!("Read {} board post(s) (latest_post_seq={latest_post_seq}).", posts.len()),
                json!({ "posts": posts, "latest_post_seq": latest_post_seq }),
            ),
            Err(e) => err_result(e),
        }
    }

    // --- Task List & DAG (5) ---

    #[tool(
        name = "swarm_apply_plan",
        description = "Atomically validate and create a delivery task DAG from a coordinator's plan. Dependencies reference local task keys. Use a stable client_request_id to retry without creating duplicate tasks. Returns assigned task IDs. This tool does not launch or assign workers."
    )]
    async fn swarm_apply_plan(
        &self,
        Parameters(req): Parameters<ApplyPlanRequest>,
    ) -> Result<CallToolResult, McpError> {
        match repo::apply_plan(&self.state.db, &req) {
            Ok(out) => {
                self.state.publish_events(&out.events);
                ok_result(
                    format!("Applied a delivery plan with {} tasks.", out.data.tasks.len()),
                    json!({
                        "tasks": out.data.tasks,
                        "task_ids": out.data.task_ids,
                        "idempotent_replay": out.idempotent_replay,
                    }),
                )
            }
            Err(e) => err_result(e),
        }
    }

    #[tool(name = "swarm_task_create", description = "Create a task in the swarm DAG with optional dependencies.")]
    async fn swarm_task_create(&self, Parameters(p): Parameters<SwarmTaskCreateParams>) -> Result<CallToolResult, McpError> {
        let req = CreateTaskRequest {
            swarm_id: p.swarm_id,
            task_id: p.task_id,
            parent_task_id: p.parent_task_id,
            title: p.title,
            description: p.description,
            priority: p.priority,
            owner: p.owner,
            reviewer: p.reviewer,
            owned_paths: p.owned_paths,
            verification_cmd: p.verification_cmd,
            max_attempts: p.max_attempts,
            depends_on: p.depends_on,
            metadata: p.metadata,
            client_request_id: p.client_request_id,
            stage: p.stage,
            merge_status: p.merge_status,
            branch_name: p.branch_name,
            head_sha: p.head_sha,
            pr_url: p.pr_url,
        };
        match repo::create_task(&self.state.db, &req) {
            Ok(out) => {
                self.state.publish_events(&out.events);
                ok_result(
                    format!("Created task `{}` ({}).", out.data.task_id, out.data.title),
                    json!({ "task": out.data, "idempotent_replay": out.idempotent_replay }),
                )
            }
            Err(e) => err_result(e),
        }
    }

    #[tool(name = "swarm_task_update", description = "Update task status, owner, reviewer, paths, or result summary.")]
    async fn swarm_task_update(&self, Parameters(p): Parameters<SwarmTaskUpdateParams>) -> Result<CallToolResult, McpError> {
        let req = UpdateTaskRequest {
            swarm_id: p.swarm_id,
            task_id: p.task_id,
            title: p.title,
            description: p.description,
            expected_status: p.expected_status,
            status: p.status,
            priority: p.priority,
            owner: p.owner,
            reviewer: p.reviewer,
            owned_paths: p.owned_paths,
            verification_cmd: p.verification_cmd,
            attempt_count: p.attempt_count,
            max_attempts: p.max_attempts,
            blocked_reason: p.blocked_reason,
            result_summary: p.result_summary,
            metadata: p.metadata,
            client_request_id: p.client_request_id,
            stage: p.stage,
            merge_status: p.merge_status,
            branch_name: p.branch_name,
            head_sha: p.head_sha,
            pr_url: p.pr_url,
        };
        match repo::update_task(&self.state.db, &req) {
            Ok(out) => {
                self.state.publish_events(&out.events);
                ok_result(
                    format!("Updated task `{}` (status={}).", out.data.task_id, out.data.status.as_str()),
                    json!({ "task": out.data, "idempotent_replay": out.idempotent_replay }),
                )
            }
            Err(e) => err_result(e),
        }
    }

    #[tool(name = "swarm_task_list", description = "List tasks and dependency edges for a swarm.")]
    async fn swarm_task_list(&self, Parameters(p): Parameters<SwarmTaskListParams>) -> Result<CallToolResult, McpError> {
        match repo::list_tasks(&self.state.db, &p.swarm_id, p.status, p.owner.as_deref()) {
            Ok((tasks, task_dependencies)) => ok_result(
                format!("Found {} task(s), {} dependency edge(s).", tasks.len(), task_dependencies.len()),
                json!({ "tasks": tasks, "task_dependencies": task_dependencies }),
            ),
            Err(e) => err_result(e),
        }
    }

    #[tool(name = "swarm_task_dep", description = "Add or remove a dependency edge in the task DAG (enforces cycle detection).")]
    async fn swarm_task_dep(&self, Parameters(p): Parameters<SwarmTaskDepParams>) -> Result<CallToolResult, McpError> {
        let req = TaskDepRequest {
            swarm_id: p.swarm_id,
            task_id: p.task_id,
            depends_on_task_id: p.depends_on_task_id,
            op: p.op,
            client_request_id: p.client_request_id,
        };
        match repo::update_task_dep(&self.state.db, &req) {
            Ok(out) => {
                self.state.publish_events(&out.events);
                ok_result(
                    format!("Updated DAG dependencies ({} total edge(s)).", out.data.len()),
                    json!({ "task_dependencies": out.data, "idempotent_replay": out.idempotent_replay }),
                )
            }
            Err(e) => err_result(e),
        }
    }

    #[tool(name = "swarm_task_ready", description = "Return pending tasks whose upstream dependencies are all done or cancelled.")]
    async fn swarm_task_ready(&self, Parameters(p): Parameters<SwarmIdParams>) -> Result<CallToolResult, McpError> {
        match repo::get_ready_tasks(&self.state.db, &p.swarm_id) {
            Ok(ready) => {
                let ids: Vec<&str> = ready.iter().map(|t| t.task_id.as_str()).collect();
                ok_result(
                    format!("{} ready task(s): [{}]", ready.len(), ids.join(", ")),
                    json!({ "tasks": ready }),
                )
            }
            Err(e) => err_result(e),
        }
    }

    // --- UI / MCP App (1) ---

    #[tool(name = "swarm_open_ui", description = "Open the interactive t3-swarm dashboard (Board, Roster, Tasks/DAG, Graph Replay).")]
    async fn swarm_open_ui(&self, Parameters(p): Parameters<SwarmOpenUiParams>) -> Result<CallToolResult, McpError> {
        let swarm_id = match p.swarm_id {
            Some(id) => id,
            None => match repo::list_swarms(&self.state.db, None) {
                Ok(list) if !list.is_empty() => list[0].swarm.swarm_id.clone(),
                Ok(_) => return err_result(CoreError::SwarmNotFound("no swarms exist yet".into())),
                Err(e) => return err_result(e),
            },
        };
        let snap = match repo::get_snapshot(&self.state.db, &swarm_id) {
            Ok(s) => s,
            Err(e) => return err_result(e),
        };
        let port = self.state.port();
        let ui_url = format!("http://127.0.0.1:{port}/swarm/{swarm_id}?tab={}", p.initial_tab);
        let inline_html_url = format!("http://127.0.0.1:{port}/api/v1/swarms/{swarm_id}/inline-html");
        let summary = format!(
            "### t3-swarm Dashboard — {} (`{}`)\n\
             - **Status:** `{}` | **Members:** {}/{} active ({} quota-paused) | **Tasks:** {}/{} done | **Events:** `seq={}`\n\
             - **Preview Panel / Browser UI:** {}\n\
             - **Static Inline HTML:** {}\n\
             - **MCP App Resource:** `{}` (`{}`)",
            snap.swarm.title,
            swarm_id,
            snap.swarm.status.as_str(),
            snap.stats.members_active,
            snap.stats.members_total,
            snap.stats.members_paused_quota,
            snap.stats.tasks_done,
            snap.stats.tasks_total,
            snap.latest_event_seq,
            ui_url,
            inline_html_url,
            UI_DASHBOARD_URI,
            UI_MIME_TYPE,
        );
        ok_result(
            summary,
            json!({
                "swarm_id": swarm_id,
                "resource_uri": UI_DASHBOARD_URI,
                "ui_url": ui_url,
                "inline_html_url": inline_html_url,
                "initial_tab": p.initial_tab,
                "focus_member": p.focus_member,
                "focus_task_id": p.focus_task_id,
                "replay_at_seq": p.replay_at_seq,
                "latest_event_seq": snap.latest_event_seq,
                "snapshot": snap,
            }),
        )
    }

    // --- v2 Factory, Telemetry, Memory, Skills, Quotas, Scoring & Stage Gates (19) ---

    #[tool(name = "swarm_artifact_add", description = "Register a swarm artifact (screenshot, diff, spec, test_report, proof_report, benchmark, pr, log, or other) with optional Evidence Dossier fields (slot, viewport, comparison_group, how_to_test, scope_summary, implementation_notes).")]
    async fn swarm_artifact_add(&self, Parameters(p): Parameters<SwarmArtifactAddParams>) -> Result<CallToolResult, McpError> {
        let req = AddArtifactRequest {
            swarm_id: p.swarm_id,
            task_id: p.task_id,
            member: p.member,
            kind: p.kind,
            title: p.title,
            path_or_url: p.path_or_url,
            mime_type: p.mime_type,
            caption: p.caption,
            metadata: p.metadata,
            event_seq: p.event_seq,
            slot: p.slot,
            viewport: p.viewport,
            comparison_group: p.comparison_group,
            how_to_test: p.how_to_test,
            scope_summary: p.scope_summary,
            implementation_notes: p.implementation_notes,
        };
        match v2_repo::add_artifact(&self.state.db, &req) {
            Ok(art) => ok_result(
                format!("Added artifact `{}` ({}) for swarm `{}`.", art.artifact_id, art.kind.as_str(), art.swarm_id),
                json!({ "artifact": art }),
            ),
            Err(e) => err_result(e),
        }
    }

    #[tool(name = "swarm_usage_report", description = "Record token and USD cost usage telemetry for a swarm member or task (deduplicated by turn_ref).")]
    async fn swarm_usage_report(&self, Parameters(p): Parameters<SwarmUsageReportParams>) -> Result<CallToolResult, McpError> {
        let req = RecordUsageRequest {
            swarm_id: p.swarm_id,
            member: p.member,
            task_id: p.task_id,
            provider: p.provider,
            model: p.model,
            source: p.source,
            turn_ref: p.turn_ref,
            input_tokens: p.input_tokens,
            cache_read_tokens: p.cache_read_tokens,
            cache_write_tokens: p.cache_write_tokens,
            output_tokens: p.output_tokens,
            reasoning_tokens: p.reasoning_tokens,
            cost_usd: p.cost_usd,
        };
        match v2_repo::record_usage(&self.state.db, &req) {
            Ok(entry) => ok_result(
                format!("Recorded usage entry `{}` (${:.6}) for swarm `{}`.", entry.usage_id, entry.cost_usd, entry.swarm_id),
                json!({ "usage": entry }),
            ),
            Err(e) => err_result(e),
        }
    }

    #[tool(name = "swarm_telemetry", description = "Get aggregated token, cache-hit, cost, budget utilization, and optimization hints for a swarm.")]
    async fn swarm_telemetry(&self, Parameters(p): Parameters<SwarmIdParams>) -> Result<CallToolResult, McpError> {
        match v2_repo::get_swarm_telemetry(&self.state.db, &p.swarm_id) {
            Ok(tel) => ok_result(
                format!(
                    "Telemetry `{}`: {} turns, {} tokens, {:.1}% cache hit, ${:.4} spent, {} hint(s).",
                    tel.swarm_id,
                    tel.turns,
                    tel.total_tokens,
                    tel.cache_hit_pct,
                    tel.total_cost_usd,
                    tel.optimization_hints.len()
                ),
                serde_json::to_value(tel).unwrap(),
            ),
            Err(e) => err_result(e),
        }
    }

    #[tool(name = "swarm_critique", description = "Post an evidence-backed adversarial critique, rebuttal, or ruling (and wake targets), or list critiques for a swarm.")]
    async fn swarm_critique(&self, Parameters(p): Parameters<SwarmCritiqueParams>) -> Result<CallToolResult, McpError> {
        let action = p.action.as_deref().unwrap_or("post").trim().to_ascii_lowercase();
        match action.as_str() {
            "list" => match v2_repo::list_critiques(&self.state.db, &p.swarm_id) {
                Ok(critiques) => ok_result(
                    format!("Found {} critique(s) for swarm `{}`.", critiques.len(), p.swarm_id),
                    json!({ "critiques": critiques }),
                ),
                Err(e) => err_result(e),
            },
            "post" => {
                let stance = match p.stance {
                    Some(v) => v,
                    None => return err_result(CoreError::InvalidArgument("missing required field 'stance' for critique post".into())),
                };
                let severity = match p.severity {
                    Some(v) => v,
                    None => return err_result(CoreError::InvalidArgument("missing required field 'severity' for critique post".into())),
                };
                let evidence_ref = match p.evidence_ref {
                    Some(v) => v,
                    None => return err_result(CoreError::InvalidArgument("missing required field 'evidence_ref' for critique post".into())),
                };
                let claim = match p.claim {
                    Some(v) => v,
                    None => return err_result(CoreError::InvalidArgument("missing required field 'claim' for critique post".into())),
                };
                let req = PostCritiqueRequest {
                    swarm_id: p.swarm_id,
                    task_id: p.task_id,
                    author: p.author,
                    target: p.target,
                    stance,
                    severity,
                    evidence_ref,
                    claim,
                    repro_or_fix: p.repro_or_fix,
                    round: p.round,
                    parent_critique_id: p.parent_critique_id,
                    resolution_status: p.resolution_status,
                };
                match v2_repo::post_critique(&self.state.db, &req) {
                    Ok((critique, board_res, events)) => {
                        self.state.publish_events(&events);
                        self.state.wake_dispatcher.enqueue_from_post(
                            &self.state.db,
                            Some(&self.state.event_hub),
                            &board_res.post,
                            &board_res.wake_targets,
                        );
                        ok_result(
                            format!(
                                "Posted critique `{}` ({} / {}) at board #{}.",
                                critique.critique_id,
                                critique.stance.as_str(),
                                critique.severity.as_str(),
                                board_res.post.post_seq
                            ),
                            json!({
                                "critique": critique,
                                "post": board_res.post,
                                "wake_targets": board_res.wake_targets,
                                "bounce_exceeded": board_res.bounce_exceeded,
                            }),
                        )
                    }
                    Err(e) => err_result(e),
                }
            }
            other => err_result(CoreError::InvalidArgument(format!("invalid swarm_critique action '{other}'; expected 'post' or 'list'"))),
        }
    }

    #[tool(name = "swarm_checkpoint", description = "Save a compact handoff checkpoint with a rehydration prompt, or list recent checkpoints for a swarm.")]
    async fn swarm_checkpoint(&self, Parameters(p): Parameters<SwarmCheckpointParams>) -> Result<CallToolResult, McpError> {
        let action = p.action.as_deref().unwrap_or("save").trim().to_ascii_lowercase();
        match action.as_str() {
            "list" => match v2_repo::list_checkpoints(&self.state.db, &p.swarm_id) {
                Ok(checkpoints) => ok_result(
                    format!("Found {} checkpoint(s) for swarm `{}`.", checkpoints.len(), p.swarm_id),
                    json!({ "checkpoints": checkpoints }),
                ),
                Err(e) => err_result(e),
            },
            "save" => {
                let summary = match p.summary {
                    Some(v) => v,
                    None => return err_result(CoreError::InvalidArgument("missing required field 'summary' for checkpoint save".into())),
                };
                let req = SaveCheckpointRequest {
                    swarm_id: p.swarm_id,
                    member: p.member,
                    task_id: p.task_id,
                    reason: p.reason,
                    summary,
                    touched_files: p.touched_files,
                    verified_cmds: p.verified_cmds,
                    next_steps: p.next_steps,
                    git_branch: p.git_branch,
                    git_head_sha: p.git_head_sha,
                    est_context_tokens: p.est_context_tokens,
                };
                match v2_repo::save_checkpoint(&self.state.db, &req) {
                    Ok(ck) => ok_result(
                        format!("Saved checkpoint `{}` for swarm `{}`.", ck.checkpoint_id, ck.swarm_id),
                        json!({
                            "checkpoint": ck,
                            "rehydration_prompt": ck.rehydration_prompt,
                        }),
                    ),
                    Err(e) => err_result(e),
                }
            }
            other => err_result(CoreError::InvalidArgument(format!("invalid swarm_checkpoint action '{other}'; expected 'save' or 'list'"))),
        }
    }

    #[tool(name = "swarm_memory_put", description = "Store a persistent memory entry (semantic, episodic, lesson, or decision) indexed by FTS5.")]
    async fn swarm_memory_put(&self, Parameters(p): Parameters<SwarmMemoryPutParams>) -> Result<CallToolResult, McpError> {
        let req = MemoryPutRequest {
            repo_scope: p.repo_scope,
            tier: p.tier,
            title: p.title,
            content: p.content,
            tags: p.tags,
            touched_paths: p.touched_paths,
            verified_commit: p.verified_commit,
            confidence: p.confidence,
            source_swarm_id: p.source_swarm_id,
        };
        match v2_repo::memory_put(&self.state.db, &req) {
            Ok(entry) => ok_result(
                format!("Stored memory `{}` ({}) in scope `{}`.", entry.memory_id, entry.tier.as_str(), entry.repo_scope),
                json!({ "memory": entry }),
            ),
            Err(e) => err_result(e),
        }
    }

    #[tool(name = "swarm_memory_search", description = "Search persistent memories using FTS5 full-text matching with safe fallback.")]
    async fn swarm_memory_search(&self, Parameters(p): Parameters<SwarmMemorySearchParams>) -> Result<CallToolResult, McpError> {
        match v2_repo::memory_search(&self.state.db, &p.query, p.repo_scope.as_deref(), p.tier, p.limit) {
            Ok(memories) => ok_result(
                format!("Found {} memory entr{}.", memories.len(), if memories.len() == 1 { "y" } else { "ies" }),
                json!({ "memories": memories }),
            ),
            Err(e) => err_result(e),
        }
    }

    #[tool(name = "swarm_skill_search", description = "Search catalog summaries by query or domain (100 results by default). Use next_offset to page and the exact skill_id as query to read full instructions.")]
    async fn swarm_skill_search(&self, Parameters(p): Parameters<SwarmSkillSearchParams>) -> Result<CallToolResult, McpError> {
        match v2_repo::skill_search_page(&self.state.db, p.query.as_deref(), p.domain.as_deref(), p.limit, p.offset) {
            Ok((skills, next_offset)) => {
                ok_result(
                    format!("Found {} skill/profile entr{}.", skills.len(), if skills.len() == 1 { "y" } else { "ies" }),
                    json!({ "skills": skills, "next_offset": next_offset }),
                )
            }
            Err(e) => err_result(e),
        }
    }

    #[tool(name = "swarm_skill_upsert", description = "Insert or update a skill or specialist profile entry in the skills catalog.")]
    async fn swarm_skill_upsert(&self, Parameters(p): Parameters<SwarmSkillUpsertParams>) -> Result<CallToolResult, McpError> {
        let req = UpsertSkillRequest {
            skill_id: p.skill_id,
            domain: p.domain,
            title: p.title,
            source_type: p.source_type,
            source_uri: p.source_uri,
            content_md: p.content_md,
            tags: p.tags,
            recommended_role: p.recommended_role,
            recommended_model_tier: p.recommended_model_tier,
            installed_path: p.installed_path,
        };
        match v2_repo::skill_upsert(&self.state.db, &req) {
            Ok(entry) => ok_result(
                format!("Upserted skill `{}` ({}).", entry.skill_id, entry.domain),
                json!({ "skill": entry }),
            ),
            Err(e) => err_result(e),
        }
    }

    #[tool(name = "swarm_quota_route", description = "Report provider/model quota state, list active quotas, or compute the next failover/pause-and-schedule route.")]
    async fn swarm_quota_route(&self, Parameters(p): Parameters<SwarmQuotaRouteParams>) -> Result<CallToolResult, McpError> {
        let explicit_action = p.action.as_deref().map(|s| s.trim().to_ascii_lowercase());
        let report_quota = |provider: String, model: String| {
            if provider.trim().is_empty() || model.trim().is_empty() {
                return Err(CoreError::InvalidArgument("provider and model must be non-empty".into()));
            }
            v2_repo::quota_report(
                &self.state.db,
                &QuotaReportRequest {
                    provider,
                    model,
                    status: p.status.unwrap_or(QuotaStatus::Exhausted),
                    reason: p.reason.clone(),
                    reset_at: p.reset_at.clone(),
                    scheduled_resume_task_id: p.scheduled_resume_task_id.clone(),
                },
            )
        };

        match explicit_action.as_deref() {
            Some("list") => match v2_repo::quota_list(&self.state.db) {
                Ok(quotas) => ok_result(
                    format!("Found {} tracked quota entr{}.", quotas.len(), if quotas.len() == 1 { "y" } else { "ies" }),
                    json!({ "quotas": quotas }),
                ),
                Err(e) => err_result(e),
            },
            Some("report") => {
                let (Some(provider), Some(model)) = (p.provider.clone(), p.model.clone()) else {
                    return err_result(CoreError::InvalidArgument("quota report requires 'provider' and 'model'".into()));
                };
                match report_quota(provider, model) {
                    Ok(q) => ok_result(
                        format!("Reported quota for `{}/{}` as `{}`.", q.provider, q.model, q.status.as_str()),
                        json!({ "quota": q }),
                    ),
                    Err(e) => err_result(e),
                }
            }
            Some("route") | None => {
                if explicit_action.is_none() && p.swarm_id.is_none() {
                    if let (Some(provider), Some(model)) = (p.provider.clone(), p.model.clone()) {
                        return match report_quota(provider, model) {
                            Ok(q) => ok_result(
                                format!("Reported quota for `{}/{}` as `{}`.", q.provider, q.model, q.status.as_str()),
                                json!({ "quota": q }),
                            ),
                            Err(e) => err_result(e),
                        };
                    }
                    return match v2_repo::quota_list(&self.state.db) {
                        Ok(quotas) => ok_result(
                            format!("Found {} tracked quota entr{}.", quotas.len(), if quotas.len() == 1 { "y" } else { "ies" }),
                            json!({ "quotas": quotas }),
                        ),
                        Err(e) => err_result(e),
                    };
                }

                let Some(swarm_id) = p.swarm_id.as_deref() else {
                    return err_result(CoreError::InvalidArgument("quota route requires 'swarm_id'".into()));
                };
                let reported = match (p.provider.clone(), p.model.clone()) {
                    (Some(provider), Some(model)) => match report_quota(provider, model) {
                        Ok(q) => Some(q),
                        Err(e) => return err_result(e),
                    },
                    (None, None) => None,
                    _ => {
                        return err_result(CoreError::InvalidArgument(
                            "both 'provider' and 'model' must be provided when reporting quota".into(),
                        ));
                    }
                };
                let role = p.role_or_profile.as_deref().unwrap_or("default");
                match v2_repo::quota_next_route(&self.state.db, swarm_id, role, &p.fallback_candidates) {
                    Ok(decision) => ok_result(
                        format!("Computed quota route decision for swarm `{swarm_id}` (role `{role}`)."),
                        json!({
                            "route": decision,
                            "reported_quota": reported,
                        }),
                    ),
                    Err(e) => err_result(e),
                }
            }
            Some(other) => err_result(CoreError::InvalidArgument(format!("invalid swarm_quota_route action '{other}'; expected 'route', 'report', or 'list'"))),
        }
    }

    #[tool(name = "swarm_domain_pack", description = "List built-in domain packs (no arguments), fetch one (pack_id), or find the best pack for a task and synthesize one for an unseen domain (task). Returns roles, stages, risk tier and verification rubric.")]
    async fn swarm_domain_pack(&self, Parameters(p): Parameters<SwarmDomainPackParams>) -> Result<CallToolResult, McpError> {
        let pack_id_opt = p.pack_id.as_deref().map(str::trim);
        let task_opt = p.task.as_deref().map(str::trim).filter(|s| !s.is_empty());
        if pack_id_opt.is_some() && task_opt.is_some() {
            return err_result(CoreError::InvalidArgument(
                "pass either 'pack_id' or 'task', not both".into(),
            ));
        }
        if let Some(pack_id) = pack_id_opt {
            if pack_id.is_empty() {
                return err_result(CoreError::InvalidArgument(
                    "pack_id must not be empty".into(),
                ));
            }
            return match builtin_pack(pack_id) {
                Ok(pack) => ok_result(format!("Domain pack `{pack_id}`."), json!({
                    "pack": pack,
                    "gate_enforcement": factory_gate_enforcement(),
                })),
                Err(e) => err_result(e),
            };
        }
        let builtins = domain_packs::builtin_domain_packs();
        let Some(task) = task_opt else {
            let packs: Vec<Value> = builtins
                .iter()
                .map(|pack| {
                    json!({
                        "pack_id": pack.pack_id,
                        "name": pack.name,
                        "description": pack.description,
                        "default_risk_tier": pack.default_risk_tier,
                    })
                })
                .collect();
            return ok_result(format!("{} built-in domain pack(s).", packs.len()), json!({ "packs": packs }));
        };

        let selection = match domain_packs::select_or_synthesize_pack(task, &p.available_mcp_tools, PACK_MATCH_THRESHOLD) {
            Ok(s) => s,
            Err(e) => return err_result(e.into()),
        };
        let mut scored: Vec<(f64, &str)> = builtins
            .iter()
            .map(|pack| (domain_packs::score_pack(pack, task), pack.pack_id.as_str()))
            .filter(|(score, _)| *score > 0.0)
            .collect();
        // Stable sort keeps builtin order on ties, matching select_or_synthesize_pack.
        scored.sort_by(|a, b| b.0.total_cmp(&a.0));
        let candidates: Vec<Value> = scored
            .into_iter()
            .take(3)
            .map(|(score, pack_id)| json!({ "pack_id": pack_id, "score": score }))
            .collect();
        let next = if selection.matched_builtin {
            "Call swarm_factory_init with pack_id."
        } else {
            "Synthesized pack: call swarm_factory_init with custom_stages."
        };
        ok_result(
            format!("Domain pack `{}` (matched_builtin={}). {next}", selection.pack.pack_id, selection.matched_builtin),
            json!({
                "pack": selection.pack,
                "custom_stages": selection.pack.to_custom_stage_specs(),
                "score": selection.score,
                "matched_builtin": selection.matched_builtin,
                "candidates": candidates,
                "gate_enforcement": factory_gate_enforcement(),
            }),
        )
    }

    #[tool(name = "swarm_delivery_route", description = "Choose quick flow or full factory from verified task scope and risk flags.")]
    async fn swarm_delivery_route(
        &self,
        Parameters(scope): Parameters<DeliveryScope>,
    ) -> Result<CallToolResult, McpError> {
        ok_result("Delivery route selected.".into(), json!({ "route": scope.route() }))
    }

    #[tool(name = "swarm_skill_evaluate", description = "Score observed baseline and candidate skill cases without executing content or publishing a skill.")]
    async fn swarm_skill_evaluate(
        &self,
        Parameters(p): Parameters<SkillEvaluateParams>,
    ) -> Result<CallToolResult, McpError> {
        match evaluate_skill(&p.cases, &p.review_blockers) {
            Ok(verdict) => ok_result("Skill evaluation scored.".into(), json!(verdict)),
            Err(error) => err_result(error),
        }
    }

    #[tool(name = "swarm_factory_init", description = "Initialize a stage-gate pipeline for a swarm (software_factory, trading_quant, content_automation, math_research, custom_stages, or a built-in domain pack_id).")]
    async fn swarm_factory_init(&self, Parameters(p): Parameters<SwarmFactoryInitParams>) -> Result<CallToolResult, McpError> {
        let (template, custom_stages) = match p.pack_id {
            Some(_) if p.template.is_some() || p.custom_stages.is_some() => {
                return err_result(CoreError::InvalidArgument(
                    "'pack_id' cannot be combined with 'template' or 'custom_stages'".into(),
                ));
            }
            Some(pack_id) => match builtin_pack(&pack_id) {
                Ok(pack) => (Some(pack_id), Some(pack.to_custom_stage_specs())),
                Err(e) => return err_result(e),
            },
            None => (p.template, p.custom_stages),
        };
        match v2_repo::init_factory_pipeline(
            &self.state.db,
            &p.swarm_id,
            template.as_deref(),
            custom_stages.as_deref(),
        ) {
            Ok(gates) => ok_result(
                format!("Initialized {} stage gate(s) for swarm `{}`.", gates.len(), p.swarm_id),
                json!({ "stage_gates": gates, "gate_enforcement": factory_gate_enforcement() }),
            ),
            Err(e) => err_result(e),
        }
    }

    #[tool(name = "swarm_factory_gate", description = "Update or list stage gates for a swarm. Always enforces human_approved=false so agents cannot self-approve human approval gates.")]
    async fn swarm_factory_gate(&self, Parameters(p): Parameters<SwarmFactoryGateParams>) -> Result<CallToolResult, McpError> {
        let action = p.action.as_deref().unwrap_or("update").trim().to_ascii_lowercase();
        match action.as_str() {
            "list" => match v2_repo::list_stage_gates(&self.state.db, &p.swarm_id) {
                Ok(gates) => ok_result(
                    format!("Found {} stage gate(s) for swarm `{}`.", gates.len(), p.swarm_id),
                    json!({ "stage_gates": gates }),
                ),
                Err(e) => err_result(e),
            },
            "update" => {
                let stage = match p.stage.as_deref().filter(|s| !s.trim().is_empty()) {
                    Some(s) => s,
                    None => return err_result(CoreError::InvalidArgument("missing required field 'stage' for gate update".into())),
                };
                let status = match p.status {
                    Some(s) => s,
                    None => return err_result(CoreError::InvalidArgument("missing required field 'status' for gate update".into())),
                };
                // SECURITY INVARIANT: MCP callers are agents and must never self-approve human gates.
                // Core blocks `passed`; waiving would skip the gate just the same.
                if status == StageGateStatus::Waived {
                    let gates = match v2_repo::list_stage_gates(&self.state.db, &p.swarm_id) {
                        Ok(g) => g,
                        Err(e) => return err_result(e),
                    };
                    if gates.iter().any(|g| {
                        (g.stage == stage || g.gate_id == stage)
                            && g.requires_human_approval
                            && !g.approved_by_human
                    }) {
                        return err_result(CoreError::Conflict(
                            "stage gate requires explicit human approval and cannot be waived by an agent".into(),
                        ));
                    }
                }
                match v2_repo::update_stage_gate(
                    &self.state.db,
                    &p.swarm_id,
                    stage,
                    status,
                    p.evidence_artifact_id.as_deref(),
                    p.member.as_deref(),
                    p.notes.as_deref(),
                    false,
                ) {
                    Ok(gate) => ok_result(
                        format!("Updated stage gate `{}` to `{}`.", gate.stage, gate.status.as_str()),
                        json!({ "stage_gate": gate }),
                    ),
                    Err(e) => err_result(e),
                }
            }
            other => err_result(CoreError::InvalidArgument(format!("invalid swarm_factory_gate action '{other}'; expected 'update' or 'list'"))),
        }
    }

    // --- Host Resource Admission & Wave Scheduler (1) ---

    #[tool(name = "swarm_resource_plan", description = "Probe live host CPU/RAM telemetry, compute safe concurrency slots and env limits, and pack DAG tasks into CPU+RAM dispatch waves.")]
    async fn swarm_resource_plan(&self, Parameters(p): Parameters<SwarmResourcePlanParams>) -> Result<CallToolResult, McpError> {
        let (specs, source): (Vec<ScheduledTaskSpec>, &'static str) = match p.tasks {
            Some(explicit) => (explicit, "explicit_tasks"),
            None => match p.swarm_id.as_deref() {
                Some(swarm_id) => {
                    let (tasks, deps) = match repo::list_tasks(&self.state.db, swarm_id, None, None) {
                        Ok(pair) => pair,
                        Err(e) => return err_result(e),
                    };
                    let open_tasks: Vec<_> = tasks
                        .into_iter()
                        .filter(|t| !t.status.is_terminal())
                        .collect();
                    let open_ids: HashSet<String> =
                        open_tasks.iter().map(|t| t.task_id.clone()).collect();
                    let mut dep_map: HashMap<String, Vec<String>> = HashMap::new();
                    for edge in deps {
                        if open_ids.contains(&edge.task_id)
                            && open_ids.contains(&edge.depends_on_task_id)
                        {
                            dep_map
                                .entry(edge.task_id)
                                .or_default()
                                .push(edge.depends_on_task_id);
                        }
                    }
                    let inferred = open_tasks
                        .into_iter()
                        .map(|t| {
                            let tier = resource_governor::infer_workload_tier(
                                &t.title,
                                &t.description,
                                t.verification_cmd.as_deref(),
                                &t.metadata,
                            );
                            let est_duration_secs = t
                                .metadata
                                .get("est_duration_secs")
                                .and_then(|v| v.as_f64())
                                .filter(|v| v.is_finite() && *v >= 0.0)
                                .unwrap_or_else(|| tier.default_duration_secs());
                            let mut depends_on = dep_map.remove(&t.task_id).unwrap_or_default();
                            depends_on.sort();
                            ScheduledTaskSpec {
                                task_id: t.task_id,
                                tier,
                                est_duration_secs,
                                depends_on,
                            }
                        })
                        .collect();
                    (inferred, "swarm_tasks")
                }
                None => (Vec::new(), "host_only"),
            },
        };

        let host = match tokio::task::spawn_blocking(resource_governor::probe_host_resources).await {
            Ok(h) => h,
            Err(e) => return err_result(CoreError::Io(std::io::Error::other(format!("failed to probe host resources: {e}")))),
        };
        let policy = GovernorPolicy::default();
        let admission = resource_governor::compute_concurrency_slots(&host, &policy);
        let plan = match resource_governor::plan_dispatch_waves(&host, &policy, &specs) {
            Ok(pl) => pl,
            Err(e) => return err_result(e.into()),
        };
        let host_report = HostResourcesReport::from_host_and_admission(&host, &admission);
        let summary = format!(
            "Host pressure={} ({}/{} MB free, {}p/{}t) — slots: light_io={}, medium_dev={}, heavy_build={}, lto={} | {} wave(s) planned from {} ({} warning(s)).",
            host_report.pressure.as_str(),
            host_report.available_ram_mb,
            host_report.total_ram_mb,
            host_report.physical_cpus,
            host_report.logical_cpus,
            host_report.recommended_slots.light_io,
            host_report.recommended_slots.medium_dev,
            host_report.recommended_slots.heavy_build,
            host_report.recommended_slots.heavy_lto_release,
            plan.waves.len(),
            source,
            plan.warnings.len(),
        );
        ok_result(
            summary,
            json!({
                "logical_cpus": host_report.logical_cpus,
                "physical_cpus": host_report.physical_cpus,
                "total_ram_mb": host_report.total_ram_mb,
                "available_ram_mb": host_report.available_ram_mb,
                "ram_used_pct": host_report.ram_used_pct,
                "load_avg_1m": host_report.load_avg_1m,
                "pressure": host_report.pressure,
                "usable_cpus": plan.usable_cpus,
                "usable_ram_mb": plan.usable_ram_mb,
                "recommended_slots": host_report.recommended_slots,
                "recommended_env": plan.recommended_env,
                "cpm_makespan_secs": plan.cpm_makespan_secs,
                "estimated_wave_makespan_secs": plan.estimated_wave_makespan_secs,
                "waves": plan.waves,
                "warnings": plan.warnings,
                "source": source,
            }),
        )
    }

    // --- Anti-Gaming Agent Scoring & Blind Voting (3) ---

    #[tool(name = "swarm_score_record", description = "Record an evidence-backed, idempotent, non-self-scored agent evaluation event updating TrueSkill/Elo (mu/sigma), Brier/Log proper scores, and Dawid-Skene calibration.")]
    async fn swarm_score_record(&self, Parameters(p): Parameters<SwarmScoreRecordParams>) -> Result<CallToolResult, McpError> {
        let req = RecordScoreRequest {
            swarm_id: p.swarm_id,
            task_id: p.task_id,
            event_ref: p.event_ref,
            agent_key: p.agent_key,
            scorer_key: p.scorer_key,
            domain: p.domain.unwrap_or_else(|| "_general_".to_string()),
            model_family: p.model_family,
            kind: p.kind,
            outcome: p.outcome,
            confidence: p.confidence,
            severity: p.severity,
            evidence_ref: p.evidence_ref,
            tokens_used: p.tokens_used,
            cost_usd: p.cost_usd,
            difficulty_mu: p.difficulty_mu,
        };
        match scoring_repo::record_score_event(&self.state.db, &req) {
            Ok(res) => ok_result(
                format!(
                    "{} `{}` ({}) -> conservative={:.1} (mu={:.1}, sigma={:.1}, n={}).",
                    if res.idempotent_replay { "Replayed score event for" } else { "Scored" },
                    res.rating.agent_key,
                    res.rating.domain,
                    res.rating.conservative_score,
                    res.rating.mu,
                    res.rating.sigma,
                    res.rating.sample_count,
                ),
                json!(res),
            ),
            Err(e) => err_result(e),
        }
    }

    #[tool(name = "swarm_blind_vote", description = "Commit, reveal, evaluate (family-discounted Dawid-Skene + SPRT + peer prediction), or list blind peer votes in `blind_votes` and `reliability_evals`.")]
    async fn swarm_blind_vote(&self, Parameters(p): Parameters<SwarmBlindVoteParams>) -> Result<CallToolResult, McpError> {
        match p.action.trim().to_ascii_lowercase().as_str() {
            "commit" => {
                let (Some(target_id), Some(voter_id), Some(model_family), Some(commitment_hash)) =
                    (p.target_id, p.voter_id, p.model_family, p.commitment_hash)
                else {
                    return err_result(CoreError::InvalidArgument(
                        "commit requires target_id, voter_id, model_family, and commitment_hash".into(),
                    ));
                };
                match scoring_repo::blind_vote_commit(
                    &self.state.db,
                    &BlindVoteCommitRequest {
                        swarm_id: p.swarm_id,
                        target_id,
                        round: p.round.unwrap_or(1),
                        voter_id,
                        model_family,
                        commitment_hash,
                    },
                ) {
                    Ok(vote) => ok_result(
                        format!("Committed blind vote `{}` for `{}`.", vote.vote_id, vote.voter_id),
                        json!({ "vote": vote }),
                    ),
                    Err(e) => err_result(e),
                }
            }
            "reveal" => {
                let (Some(target_id), Some(voter_id), Some(vote), Some(confidence), Some(nonce)) =
                    (p.target_id, p.voter_id, p.vote, p.confidence, p.nonce)
                else {
                    return err_result(CoreError::InvalidArgument(
                        "reveal requires target_id, voter_id, vote, confidence, and nonce".into(),
                    ));
                };
                match scoring_repo::blind_vote_reveal(
                    &self.state.db,
                    &BlindVoteRevealRequest {
                        swarm_id: p.swarm_id,
                        target_id,
                        round: p.round.unwrap_or(1),
                        voter_id,
                        vote,
                        confidence,
                        nonce,
                        salt: p.salt,
                    },
                ) {
                    Ok(entry) => ok_result(
                        format!("Verified and revealed blind vote `{}` for `{}`.", entry.vote_id, entry.voter_id),
                        json!({ "vote": entry }),
                    ),
                    Err(e) => err_result(e),
                }
            }
            "evaluate" => {
                let Some(target_id) = p.target_id else {
                    return err_result(CoreError::InvalidArgument(
                        "evaluate requires target_id".into(),
                    ));
                };
                match scoring_repo::blind_vote_evaluate(
                    &self.state.db,
                    &BlindVoteEvaluateRequest {
                        swarm_id: p.swarm_id,
                        target_id,
                        round: p.round.unwrap_or(1),
                        domain: p.domain.unwrap_or_else(|| "_general_".to_string()),
                        prior_prob: p.prior_prob.unwrap_or(0.5),
                        predicted_peer_means: p.predicted_peer_means,
                        allow_partial: p.allow_partial,
                    },
                ) {
                    Ok(ev) => ok_result(
                        format!(
                            "Evaluated {} revealed vote(s): posterior={:.3}, n_eff={:.2}, sprt={}.",
                            ev.revealed_count,
                            ev.aggregation.posterior_prob,
                            ev.aggregation.kish_n_eff,
                            ev.sprt.decision.as_str(),
                        ),
                        json!(ev),
                    ),
                    Err(e) => err_result(e),
                }
            }
            "list" => match scoring_repo::list_blind_votes(
                &self.state.db,
                &p.swarm_id,
                p.target_id.as_deref(),
                p.round,
            ) {
                Ok(votes) => ok_result(
                    format!("Found {} blind vote(s).", votes.len()),
                    json!({ "votes": votes }),
                ),
                Err(e) => err_result(e),
            },
            other => err_result(CoreError::InvalidArgument(format!(
                "invalid swarm_blind_vote action '{other}'; expected 'commit', 'reveal', 'evaluate', or 'list'"
            ))),
        }
    }

    #[tool(name = "swarm_leaderboard", description = "Query the anti-gaming agent leaderboard ranked by conservative score (mu - 2*sigma) with Brier/Log calibration and Dawid-Skene sensitivity/specificity.")]
    async fn swarm_leaderboard(&self, Parameters(p): Parameters<SwarmLeaderboardParams>) -> Result<CallToolResult, McpError> {
        let limit = p.limit.unwrap_or(50);
        let entries = match scoring_repo::agent_leaderboard(&self.state.db, p.domain.as_deref(), limit) {
            Ok(e) => e,
            Err(e) => return err_result(e),
        };
        let events = match p.include_events_for.as_deref() {
            Some(agent_key) => match scoring_repo::list_score_events(&self.state.db, Some(agent_key), p.domain.as_deref(), p.swarm_id.as_deref(), 20) {
                Ok(ev) => Some(ev),
                Err(e) => return err_result(e),
            },
            None => None,
        };
        ok_result(
            format!("Returned {} rated agent(s) ranked by conservative mu - 2*sigma.", entries.len()),
            json!({
                "ranking_rule": "conservative_mu_minus_2_sigma",
                "entries": entries,
                "events": events,
            }),
        )
    }
}

impl ServerHandler for SwarmMcpServer {
    fn get_info(&self) -> ServerConfig {
        let mut info = ServerConfig::default();
        info.protocol_version = ProtocolVersion::V_2025_11_25;
        info.capabilities = ServerCapabilities::builder()
            .enable_tools()
            .enable_resources()
            .build();
        info.server_info = Implementation::new("t3-swarm", env!("CARGO_PKG_VERSION"));
        info.instructions = Some(
            "Use swarm_* tools to coordinate multi-agent swarms with a shared board, Task DAG, deterministic event replay, telemetry, critiques, checkpoints, memory, skills, quota routing, and factory stage gates. Use swarm_apply_plan to atomically register a delivery DAG. Call swarm_open_ui to display the interactive dashboard."
                .to_string(),
        );
        info
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, McpError> {
        self.state.touch_activity();
        self.tool_router
            .call(ToolCallContext::new(self, request, context))
            .await
    }

    fn get_tool(&self, name: &str) -> Option<Tool> {
        self.tool_router.get(name).cloned()
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, McpError> {
        let mut tools = self.tool_router.list_all();
        for tool in &mut tools {
            if tool.name == "swarm_open_ui" {
                let mut meta_map = serde_json::Map::new();
                meta_map.insert(
                    "ui".to_string(),
                    json!({
                        "resourceUri": UI_DASHBOARD_URI,
                        "visibility": ["model", "app"]
                    }),
                );
                tool.meta = Some(MetaObject(meta_map));
            }
        }
        Ok(ListToolsResult {
            tools,
            ..Default::default()
        })
    }

    async fn list_resources(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListResourcesResult, McpError> {
        Ok(list_resources_impl())
    }

    async fn list_resource_templates(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListResourceTemplatesResult, McpError> {
        Ok(list_resource_templates_impl())
    }

    async fn read_resource(
        &self,
        request: ReadResourceRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<ReadResourceResponse, McpError> {
        read_resource_impl(&self.state, &request.uri)
    }
}
