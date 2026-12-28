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
    repo::{self, *},
    ControlAction, CoreError, MemberRole, MemberState, PostKind, SwarmStatus, TaskStatus,
    WorkspaceMode,
};

use crate::mcp::resources::{
    list_resource_templates_impl, list_resources_impl, read_resource_impl, UI_DASHBOARD_URI,
    UI_MIME_TYPE,
};
use crate::state::AppState;

fn ok_result(summary: String, value: Value) -> Result<CallToolResult, McpError> {
    let mut res = CallToolResult::structured(value);
    res.content = vec![ContentBlock::text(summary)];
    Ok(res)
}

fn err_result(err: CoreError) -> Result<CallToolResult, McpError> {
    let mut res = CallToolResult::structured_error(err.to_error_envelope());
    res.content = vec![ContentBlock::text(format!("[{}] {}", err.code(), err))];
    Ok(res)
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

// ============================================================================
// Tool Input DTOs (all 17 canonical MCP tools)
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
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SwarmTaskUpdateParams {
    pub swarm_id: String,
    pub task_id: String,
    pub title: Option<String>,
    pub description: Option<String>,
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
            max_spawn_depth: None,
            max_active_members: None,
            cost_budget_usd: None,
            token_budget: None,
            quota_policy: None,
            pipeline_template: None,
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
            max_spawn_depth: None,
            max_active_members: None,
            cost_budget_usd: None,
            token_budget: None,
            quota_policy: None,
            pipeline_template: None,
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
                if is_user_post && !out.idempotent_replay {
                    if let Ok(post_res) =
                        serde_json::from_value::<PostBoardResult>(out.data.clone())
                    {
                        self.state.wake_dispatcher.enqueue_from_post(
                            &self.state.db,
                            Some(&self.state.event_hub),
                            &post_res.post,
                            &post_res.wake_targets,
                        );
                    }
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
            parent_member: None,
            can_spawn_helpers: None,
            profile_id: None,
            forked_from_member: None,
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

    #[tool(name = "swarm_update_member", description = "Update member state (active/waiting/paused_quota), provider/model, T3 thread/task binding, or worktree info.")]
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
            actor_member: None,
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
            stage: None,
            merge_status: None,
            branch_name: None,
            head_sha: None,
            pr_url: None,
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
            stage: None,
            merge_status: None,
            branch_name: None,
            head_sha: None,
            pr_url: None,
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
            "Use swarm_* tools to coordinate multi-agent swarms on a shared board with Task DAG and deterministic event replay. Call swarm_open_ui to display the interactive dashboard."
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
