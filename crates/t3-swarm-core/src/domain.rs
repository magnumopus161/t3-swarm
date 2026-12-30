use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SwarmStatus {
    Active,
    Paused,
    Completed,
    Closed,
}

impl SwarmStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Paused => "paused",
            Self::Completed => "completed",
            Self::Closed => "closed",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "active" => Some(Self::Active),
            "paused" => Some(Self::Paused),
            "completed" => Some(Self::Completed),
            "closed" => Some(Self::Closed),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MemberRole {
    Coordinator,
    Worker,
    Verifier,
    Monitor,
}

impl MemberRole {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Coordinator => "coordinator",
            Self::Worker => "worker",
            Self::Verifier => "verifier",
            Self::Monitor => "monitor",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "coordinator" => Some(Self::Coordinator),
            "worker" => Some(Self::Worker),
            "verifier" => Some(Self::Verifier),
            "monitor" => Some(Self::Monitor),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MemberState {
    Active,
    Waiting,
    PausedQuota,
    Killed,
}

impl MemberState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Waiting => "waiting",
            Self::PausedQuota => "paused_quota",
            Self::Killed => "killed",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "active" => Some(Self::Active),
            "waiting" => Some(Self::Waiting),
            "paused_quota" => Some(Self::PausedQuota),
            "killed" => Some(Self::Killed),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WorkspaceMode {
    #[default]
    Shared,
    Worktree,
}

impl WorkspaceMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Shared => "shared",
            Self::Worktree => "worktree",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "shared" => Some(Self::Shared),
            "worktree" => Some(Self::Worktree),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PostKind {
    Brief,
    Update,
    Question,
    Review,
    Verdict,
    Alert,
    User,
    System,
}

impl PostKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Brief => "brief",
            Self::Update => "update",
            Self::Question => "question",
            Self::Review => "review",
            Self::Verdict => "verdict",
            Self::Alert => "alert",
            Self::User => "user",
            Self::System => "system",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "brief" => Some(Self::Brief),
            "update" => Some(Self::Update),
            "question" => Some(Self::Question),
            "review" => Some(Self::Review),
            "verdict" => Some(Self::Verdict),
            "alert" => Some(Self::Alert),
            "user" => Some(Self::User),
            "system" => Some(Self::System),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    Pending,
    InProgress,
    InReview,
    Blocked,
    Done,
    Cancelled,
}

impl TaskStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::InProgress => "in_progress",
            Self::InReview => "in_review",
            Self::Blocked => "blocked",
            Self::Done => "done",
            Self::Cancelled => "cancelled",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "pending" => Some(Self::Pending),
            "in_progress" => Some(Self::InProgress),
            "in_review" => Some(Self::InReview),
            "blocked" => Some(Self::Blocked),
            "done" => Some(Self::Done),
            "cancelled" => Some(Self::Cancelled),
            _ => None,
        }
    }

    pub fn is_terminal(&self) -> bool {
        matches!(self, Self::Done | Self::Cancelled)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub enum EventType {
    #[serde(rename = "swarm.created")]
    SwarmCreated,
    #[serde(rename = "swarm.updated")]
    SwarmUpdated,
    #[serde(rename = "swarm.paused")]
    SwarmPaused,
    #[serde(rename = "swarm.resumed")]
    SwarmResumed,
    #[serde(rename = "swarm.closed")]
    SwarmClosed,
    #[serde(rename = "member.added")]
    MemberAdded,
    #[serde(rename = "member.updated")]
    MemberUpdated,
    #[serde(rename = "member.state_changed")]
    MemberStateChanged,
    #[serde(rename = "member.model_switched")]
    MemberModelSwitched,
    #[serde(rename = "member.killed")]
    MemberKilled,
    #[serde(rename = "board.posted")]
    BoardPosted,
    #[serde(rename = "task.created")]
    TaskCreated,
    #[serde(rename = "task.updated")]
    TaskUpdated,
    #[serde(rename = "task.dep_added")]
    TaskDepAdded,
    #[serde(rename = "task.dep_removed")]
    TaskDepRemoved,
    #[serde(rename = "monitor.nudged")]
    MonitorNudged,
    #[serde(rename = "budget.exceeded")]
    BudgetExceeded,
}

impl EventType {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::SwarmCreated => "swarm.created",
            Self::SwarmUpdated => "swarm.updated",
            Self::SwarmPaused => "swarm.paused",
            Self::SwarmResumed => "swarm.resumed",
            Self::SwarmClosed => "swarm.closed",
            Self::MemberAdded => "member.added",
            Self::MemberUpdated => "member.updated",
            Self::MemberStateChanged => "member.state_changed",
            Self::MemberModelSwitched => "member.model_switched",
            Self::MemberKilled => "member.killed",
            Self::BoardPosted => "board.posted",
            Self::TaskCreated => "task.created",
            Self::TaskUpdated => "task.updated",
            Self::TaskDepAdded => "task.dep_added",
            Self::TaskDepRemoved => "task.dep_removed",
            Self::MonitorNudged => "monitor.nudged",
            Self::BudgetExceeded => "budget.exceeded",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "swarm.created" => Some(Self::SwarmCreated),
            "swarm.updated" => Some(Self::SwarmUpdated),
            "swarm.paused" => Some(Self::SwarmPaused),
            "swarm.resumed" => Some(Self::SwarmResumed),
            "swarm.closed" => Some(Self::SwarmClosed),
            "member.added" => Some(Self::MemberAdded),
            "member.updated" => Some(Self::MemberUpdated),
            "member.state_changed" => Some(Self::MemberStateChanged),
            "member.model_switched" => Some(Self::MemberModelSwitched),
            "member.killed" => Some(Self::MemberKilled),
            "board.posted" => Some(Self::BoardPosted),
            "task.created" => Some(Self::TaskCreated),
            "task.updated" => Some(Self::TaskUpdated),
            "task.dep_added" => Some(Self::TaskDepAdded),
            "task.dep_removed" => Some(Self::TaskDepRemoved),
            "monitor.nudged" => Some(Self::MonitorNudged),
            "budget.exceeded" => Some(Self::BudgetExceeded),
            _ => None,
        }
    }
}

fn default_max_spawn_depth() -> u32 {
    2
}

fn default_max_active_members() -> u32 {
    16
}

fn default_merge_status() -> String {
    "none".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Swarm {
    pub swarm_id: String,
    pub title: String,
    pub goal: String,
    pub status: SwarmStatus,
    pub repo_root: Option<String>,
    pub base_branch: Option<String>,
    pub max_bounce_budget: u32,
    pub bounce_window_secs: u32,
    pub monitor_idle_secs: u32,
    pub auto_monitor_enabled: bool,
    pub default_workspace_mode: WorkspaceMode,
    pub next_post_seq: i64,
    pub next_event_seq: i64,
    pub next_task_num: i64,
    pub metadata: Value,
    pub created_at: String,
    pub updated_at: String,
    pub closed_at: Option<String>,
    #[serde(default = "default_max_spawn_depth")]
    pub max_spawn_depth: u32,
    #[serde(default = "default_max_active_members")]
    pub max_active_members: u32,
    #[serde(default)]
    pub cost_budget_usd: Option<f64>,
    #[serde(default)]
    pub token_budget: Option<i64>,
    #[serde(default)]
    pub quota_policy: Value,
    #[serde(default)]
    pub pipeline_template: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Member {
    pub member_id: String,
    pub swarm_id: String,
    pub name: String,
    pub group_name: Option<String>,
    pub role: MemberRole,
    pub state: MemberState,
    pub workspace_mode: WorkspaceMode,
    pub worktree_path: Option<String>,
    pub worktree_branch: Option<String>,
    pub has_unlanded_changes: bool,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub model_options: Value,
    pub t3_thread_id: Option<String>,
    pub t3_task_id: Option<String>,
    pub brief: String,
    pub brief_post_seq: Option<i64>,
    pub last_read_post_seq: i64,
    pub pending_approval_count: u32,
    pub quota_reason: Option<String>,
    pub metadata: Value,
    pub last_active_at: String,
    pub created_at: String,
    pub updated_at: String,
    pub killed_at: Option<String>,
    #[serde(default)]
    pub parent_member_id: Option<String>,
    #[serde(default)]
    pub spawn_depth: u32,
    #[serde(default)]
    pub can_spawn_helpers: bool,
    #[serde(default)]
    pub profile_id: Option<String>,
    #[serde(default)]
    pub forked_from_member_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Task {
    pub swarm_id: String,
    pub task_id: String,
    pub parent_task_id: Option<String>,
    pub title: String,
    pub description: String,
    pub status: TaskStatus,
    pub priority: u8,
    pub owner_member_id: Option<String>,
    pub reviewer_member_id: Option<String>,
    pub owned_paths: Vec<String>,
    pub verification_cmd: Option<String>,
    pub attempt_count: u32,
    pub max_attempts: u32,
    pub blocked_reason: Option<String>,
    pub auto_blocked_by_dep: bool,
    pub result_summary: Option<String>,
    pub metadata: Value,
    pub created_at: String,
    pub updated_at: String,
    pub started_at: Option<String>,
    pub completed_at: Option<String>,
    #[serde(default)]
    pub stage: Option<String>,
    #[serde(default = "default_merge_status")]
    pub merge_status: String,
    #[serde(default)]
    pub branch_name: Option<String>,
    #[serde(default)]
    pub head_sha: Option<String>,
    #[serde(default)]
    pub pr_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct TaskDependency {
    pub swarm_id: String,
    pub task_id: String,
    pub depends_on_task_id: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct BoardPost {
    pub swarm_id: String,
    pub post_seq: i64,
    pub author_member_id: Option<String>,
    pub author_label: String,
    pub kind: PostKind,
    pub body: String,
    pub task_id: Option<String>,
    pub reply_to_seq: Option<i64>,
    pub mentions: Vec<String>,
    pub resolved_member_ids: Vec<String>,
    pub bounce_exceeded: bool,
    pub idempotency_key: Option<String>,
    pub metadata: Value,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct EventEnvelope {
    pub swarm_id: String,
    pub event_seq: i64,
    pub event_type: EventType,
    pub actor_member_id: Option<String>,
    pub entity_id: Option<String>,
    pub payload: Value,
    pub created_at: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct SwarmStats {
    pub members_total: usize,
    pub members_active: usize,
    pub members_waiting: usize,
    pub members_paused_quota: usize,
    pub members_killed: usize,
    pub pending_approvals_total: u32,
    pub posts_total: usize,
    pub tasks_total: usize,
    pub tasks_done: usize,
    pub tasks_in_progress: usize,
    pub tasks_in_review: usize,
    pub tasks_blocked: usize,
    pub tasks_pending: usize,
    pub latest_post_seq: i64,
    pub latest_event_seq: i64,
    pub bounce_alerts: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SwarmSummary {
    pub swarm: Swarm,
    pub stats: SwarmStats,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SwarmSnapshot {
    pub swarm: Swarm,
    pub stats: SwarmStats,
    pub members: Vec<Member>,
    pub posts: Vec<BoardPost>,
    pub tasks: Vec<Task>,
    pub task_dependencies: Vec<TaskDependency>,
    pub events: Vec<EventEnvelope>,
    pub latest_event_seq: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct WakeTarget {
    pub member_id: String,
    pub name: String,
    pub role: MemberRole,
    pub state: MemberState,
    pub t3_thread_id: Option<String>,
    pub t3_task_id: Option<String>,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ControlAction {
    Pause {
        #[serde(default)]
        reason: Option<String>,
    },
    Resume,
    Complete {
        #[serde(default)]
        summary: Option<String>,
    },
    Close {
        #[serde(default)]
        reason: Option<String>,
    },
    UserPost {
        body: String,
        #[serde(default)]
        kind: Option<PostKind>,
        #[serde(default)]
        task_id: Option<String>,
        #[serde(default)]
        reply_to_seq: Option<i64>,
    },
    KillMember {
        name: String,
        #[serde(default)]
        reason: Option<String>,
        #[serde(default)]
        worktree_landed: bool,
        #[serde(default)]
        force: bool,
    },
    SwitchModel {
        name: String,
        #[serde(default)]
        provider: Option<String>,
        model: String,
        #[serde(default)]
        model_options: Option<Value>,
    },
    UpdateTask {
        task_id: String,
        #[serde(default)]
        status: Option<TaskStatus>,
        #[serde(default)]
        owner: Option<String>,
        #[serde(default)]
        reviewer: Option<String>,
        #[serde(default)]
        result_summary: Option<String>,
        #[serde(default)]
        blocked_reason: Option<String>,
    },
}

pub fn now_rfc3339() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

pub fn compute_stats(
    swarm: &Swarm,
    members: &[Member],
    posts: &[BoardPost],
    tasks: &[Task],
    events: &[EventEnvelope],
) -> SwarmStats {
    let mut s = SwarmStats {
        members_total: members.len(),
        posts_total: posts.len(),
        tasks_total: tasks.len(),
        latest_post_seq: swarm.next_post_seq,
        latest_event_seq: swarm.next_event_seq,
        ..Default::default()
    };
    for m in members {
        match m.state {
            MemberState::Active => s.members_active += 1,
            MemberState::Waiting => s.members_waiting += 1,
            MemberState::PausedQuota => s.members_paused_quota += 1,
            MemberState::Killed => s.members_killed += 1,
        }
        s.pending_approval_count_add(m.pending_approval_count);
    }
    for t in tasks {
        match t.status {
            TaskStatus::Done => s.tasks_done += 1,
            TaskStatus::InProgress => s.tasks_in_progress += 1,
            TaskStatus::InReview => s.tasks_in_review += 1,
            TaskStatus::Blocked => s.tasks_blocked += 1,
            TaskStatus::Pending => s.tasks_pending += 1,
            TaskStatus::Cancelled => {}
        }
    }
    s.bounce_alerts = events
        .iter()
        .filter(|e| e.event_type == EventType::BudgetExceeded)
        .count();
    s
}

impl SwarmStats {
    fn pending_approval_count_add(&mut self, n: u32) {
        self.pending_approvals_total = self.pending_approvals_total.saturating_add(n);
    }
}
