// Exact canonical enums, entity contracts, and 17 EventType values aligned with t3-swarm-core.

export type SwarmId = string;
export type MemberId = string;
export type MemberName = string;
export type TaskId = string;
export type PostSeq = number;
export type EventSeq = number;
export type IsoTimestamp = string;

// 6 canonical enums
export type SwarmStatus = 'active' | 'paused' | 'completed' | 'closed';
export type MemberRole = 'coordinator' | 'worker' | 'verifier' | 'monitor';
export type MemberState = 'active' | 'waiting' | 'paused_quota' | 'killed';
export type WorkspaceMode = 'shared' | 'worktree';
export type PostKind =
  | 'brief'
  | 'update'
  | 'question'
  | 'review'
  | 'verdict'
  | 'alert'
  | 'user'
  | 'system';
export type TaskStatus =
  | 'pending'
  | 'in_progress'
  | 'in_review'
  | 'blocked'
  | 'done'
  | 'cancelled';

export const SWARM_STATUSES: readonly SwarmStatus[] = ['active', 'paused', 'completed', 'closed'];
export const MEMBER_ROLES: readonly MemberRole[] = ['coordinator', 'worker', 'verifier', 'monitor'];
export const MEMBER_STATES: readonly MemberState[] = ['active', 'waiting', 'paused_quota', 'killed'];
export const WORKSPACE_MODES: readonly WorkspaceMode[] = ['shared', 'worktree'];
export const POST_KINDS: readonly PostKind[] = [
  'brief',
  'update',
  'question',
  'review',
  'verdict',
  'alert',
  'user',
  'system',
];
export const TASK_STATUSES: readonly TaskStatus[] = [
  'pending',
  'in_progress',
  'in_review',
  'blocked',
  'done',
  'cancelled',
];

// All 17 canonical EventType values
export type EventType =
  | 'swarm.created'
  | 'swarm.updated'
  | 'swarm.paused'
  | 'swarm.resumed'
  | 'swarm.closed'
  | 'member.added'
  | 'member.updated'
  | 'member.state_changed'
  | 'member.model_switched'
  | 'member.killed'
  | 'board.posted'
  | 'task.created'
  | 'task.updated'
  | 'task.dep_added'
  | 'task.dep_removed'
  | 'monitor.nudged'
  | 'budget.exceeded';

export const EVENT_TYPES: readonly EventType[] = [
  'swarm.created',
  'swarm.updated',
  'swarm.paused',
  'swarm.resumed',
  'swarm.closed',
  'member.added',
  'member.updated',
  'member.state_changed',
  'member.model_switched',
  'member.killed',
  'board.posted',
  'task.created',
  'task.updated',
  'task.dep_added',
  'task.dep_removed',
  'monitor.nudged',
  'budget.exceeded',
];

export interface Swarm {
  swarm_id: SwarmId;
  title: string;
  goal: string;
  status: SwarmStatus;
  repo_root: string | null;
  base_branch: string | null;
  max_bounce_budget: number;
  bounce_window_secs: number;
  monitor_idle_secs: number;
  auto_monitor_enabled: boolean;
  default_workspace_mode: WorkspaceMode;
  next_post_seq: number;
  next_event_seq: number;
  next_task_num: number;
  metadata: Record<string, unknown>;
  created_at: IsoTimestamp;
  updated_at: IsoTimestamp;
  closed_at: IsoTimestamp | null;
  max_spawn_depth?: number;
  max_active_members?: number;
  cost_budget_usd?: number | null;
  token_budget?: number | null;
  quota_policy?: Record<string, unknown>;
  pipeline_template?: string | null;
}

export interface Member {
  member_id: MemberId;
  swarm_id: SwarmId;
  name: MemberName;
  group_name: string | null;
  role: MemberRole;
  state: MemberState;
  workspace_mode: WorkspaceMode;
  worktree_path: string | null;
  worktree_branch: string | null;
  has_unlanded_changes: boolean;
  provider: string | null;
  model: string | null;
  model_options: Record<string, unknown>;
  t3_thread_id: string | null;
  t3_task_id: string | null;
  brief: string | null;
  brief_post_seq: number | null;
  last_read_post_seq: number;
  pending_approval_count: number;
  quota_reason: string | null;
  metadata: Record<string, unknown>;
  last_active_at: IsoTimestamp | null;
  created_at: IsoTimestamp;
  updated_at: IsoTimestamp;
  killed_at: IsoTimestamp | null;
  parent_member_id?: MemberId | null;
  spawn_depth?: number;
  can_spawn_helpers?: boolean;
  profile_id?: string | null;
  forked_from_member_id?: MemberId | null;
}

export interface Task {
  swarm_id: SwarmId;
  task_id: TaskId;
  parent_task_id: TaskId | null;
  title: string;
  description: string | null;
  status: TaskStatus;
  priority: number;
  owner_member_id: MemberId | null;
  reviewer_member_id: MemberId | null;
  owned_paths: string[];
  verification_cmd: string | null;
  attempt_count: number;
  max_attempts: number;
  blocked_reason: string | null;
  auto_blocked_by_dep: boolean;
  result_summary: string | null;
  metadata: Record<string, unknown>;
  created_at: IsoTimestamp;
  updated_at: IsoTimestamp;
  started_at: IsoTimestamp | null;
  completed_at: IsoTimestamp | null;
  stage?: string | null;
  merge_status?: string;
  branch_name?: string | null;
  head_sha?: string | null;
  pr_url?: string | null;
}

export interface TaskDependency {
  swarm_id: SwarmId;
  task_id: TaskId;
  depends_on_task_id: TaskId;
  created_at: IsoTimestamp;
}

export interface BoardPost {
  swarm_id: SwarmId;
  post_seq: PostSeq;
  author_member_id: MemberId | null;
  author_label: string;
  kind: PostKind;
  body: string;
  task_id: TaskId | null;
  reply_to_seq: PostSeq | null;
  mentions: string[];
  resolved_member_ids: MemberId[];
  bounce_exceeded: boolean;
  idempotency_key: string | null;
  metadata: Record<string, unknown>;
  created_at: IsoTimestamp;
}

export interface EventEnvelope {
  swarm_id: SwarmId;
  event_seq: EventSeq;
  event_type: EventType;
  actor_member_id: MemberId | null;
  entity_id: string | null;
  payload: Record<string, unknown>;
  created_at: IsoTimestamp;
}

export interface SwarmStats {
  members_total: number;
  members_active: number;
  members_waiting: number;
  members_paused_quota: number;
  members_killed: number;
  pending_approvals_total: number;
  posts_total: number;
  tasks_total: number;
  tasks_done: number;
  tasks_in_progress: number;
  tasks_in_review: number;
  tasks_blocked: number;
  tasks_pending: number;
  latest_post_seq: PostSeq;
  latest_event_seq: EventSeq;
  bounce_alerts: number;
}

// v2.0 Universal Multi-Domain Factory contracts (aligned with v2_domain.rs).
// These do NOT alter EVENT_TYPES, which remains strictly at 17 entries.

export type ArtifactKind =
  | 'screenshot'
  | 'diff'
  | 'spec'
  | 'test_report'
  | 'proof_report'
  | 'benchmark'
  | 'pr'
  | 'log'
  | 'other';

export interface Artifact {
  artifact_id: string;
  swarm_id: SwarmId;
  task_id: TaskId | null;
  member_id: MemberId | null;
  kind: ArtifactKind;
  title: string;
  path_or_url: string;
  mime_type: string | null;
  caption: string | null;
  metadata: Record<string, unknown>;
  event_seq: EventSeq | null;
  created_at: IsoTimestamp;
}

export interface UsageEntry {
  usage_id: number;
  swarm_id: SwarmId;
  member_id: MemberId | null;
  task_id: TaskId | null;
  provider: string | null;
  model: string | null;
  source: string;
  turn_ref: string | null;
  input_tokens: number;
  cache_read_tokens: number;
  cache_write_tokens: number;
  output_tokens: number;
  reasoning_tokens: number;
  cost_usd: number;
  created_at: IsoTimestamp;
}

export interface MemberTelemetry {
  member_id: MemberId | null;
  member_name: MemberName;
  role: string | null;
  provider: string | null;
  model: string | null;
  turns: number;
  input_tokens: number;
  cache_read_tokens: number;
  cache_write_tokens: number;
  output_tokens: number;
  reasoning_tokens: number;
  total_tokens: number;
  cache_hit_pct: number;
  cost_usd: number;
}

export interface OptimizationHint {
  code: string;
  severity: string;
  target_member: MemberName | null;
  message: string;
}

export interface SwarmTelemetry {
  swarm_id: SwarmId;
  turns: number;
  input_tokens: number;
  cache_read_tokens: number;
  cache_write_tokens: number;
  output_tokens: number;
  reasoning_tokens: number;
  total_tokens: number;
  cache_hit_pct: number;
  total_cost_usd: number;
  cost_budget_usd: number | null;
  cost_budget_pct: number | null;
  token_budget: number | null;
  token_budget_pct: number | null;
  by_member: MemberTelemetry[];
  optimization_hints: OptimizationHint[];
}

export type CritiqueStance = 'critique' | 'rebuttal' | 'ruling';
export type CritiqueSeverity = 'blocker' | 'major' | 'minor' | 'info';
export type CritiqueStatus = 'open' | 'accepted' | 'rebutted' | 'overruled' | 'resolved';

export interface Critique {
  critique_id: string;
  swarm_id: SwarmId;
  task_id: TaskId | null;
  post_seq: PostSeq | null;
  author_member_id: MemberId | null;
  author_name: MemberName | null;
  target_member_id: MemberId | null;
  target_name: MemberName | null;
  stance: CritiqueStance;
  severity: CritiqueSeverity;
  evidence_ref: string;
  claim: string;
  repro_or_fix: string | null;
  round: number;
  status: CritiqueStatus;
  parent_critique_id: string | null;
  created_at: IsoTimestamp;
  resolved_at: IsoTimestamp | null;
}

export interface Checkpoint {
  checkpoint_id: string;
  swarm_id: SwarmId;
  member_id: MemberId | null;
  member_name: MemberName | null;
  task_id: TaskId | null;
  reason: string;
  summary: string;
  touched_files: string[];
  verified_cmds: string[];
  next_steps: string[];
  git_branch: string | null;
  git_head_sha: string | null;
  est_context_tokens: number | null;
  rehydration_prompt: string;
  created_at: IsoTimestamp;
}

export type MemoryTier = 'semantic' | 'episodic' | 'lesson' | 'decision';

export interface MemoryEntry {
  memory_id: string;
  repo_scope: string;
  tier: MemoryTier;
  title: string;
  content: string;
  tags: string[];
  touched_paths: string[];
  verified_commit: string | null;
  confidence: number;
  hit_count: number;
  stale: boolean;
  source_swarm_id: SwarmId | null;
  created_at: IsoTimestamp;
  updated_at: IsoTimestamp;
}

export interface SwarmKvEntry {
  swarm_id: SwarmId;
  key: string;
  value: unknown;
  updated_by_member_id: MemberId | null;
  updated_at: IsoTimestamp;
}

export type SkillSourceType =
  | 'builtin_profile'
  | 'local_skill'
  | 'harvested'
  | 'llms_txt'
  | 'post_mortem';

export interface SkillCatalogEntry {
  skill_id: string;
  domain: string;
  title: string;
  source_type: SkillSourceType;
  source_uri: string | null;
  content_md: string;
  tags: string[];
  recommended_role: string | null;
  recommended_model_tier: string | null;
  installed_path: string | null;
  created_at: IsoTimestamp;
  updated_at: IsoTimestamp;
}

export type QuotaStatus = 'available' | 'exhausted' | 'degraded';

export interface ProviderQuota {
  provider: string;
  model: string;
  status: QuotaStatus;
  reason: string | null;
  reset_at: IsoTimestamp | null;
  scheduled_resume_task_id: string | null;
  updated_at: IsoTimestamp;
}

export interface QuotaRouteTarget {
  provider: string;
  model: string;
  options: Record<string, unknown>;
}

export type QuotaRouteDecision =
  | {
      decision: 'failover';
      provider: string;
      model: string;
      options: Record<string, unknown>;
      reason: string;
    }
  | {
      decision: 'pause_and_schedule';
      earliest_reset_at: IsoTimestamp | null;
      reason: string;
      schedule_task_payload: Record<string, unknown>;
    };

export type StageGateStatus = 'pending' | 'running' | 'passed' | 'failed' | 'waived';

export interface StageGate {
  gate_id: string;
  swarm_id: SwarmId;
  stage: string;
  name: string;
  status: StageGateStatus;
  requires_human_approval: boolean;
  approved_by_human: boolean;
  required_cmd: string | null;
  evidence_artifact_id: string | null;
  checked_by_member_id: MemberId | null;
  notes: string | null;
  updated_at: IsoTimestamp;
}

export interface SwarmV2Bundle {
  swarm_id: SwarmId;
  telemetry: SwarmTelemetry;
  artifacts: Artifact[];
  critiques: Critique[];
  checkpoints: Checkpoint[];
  stage_gates: StageGate[];
  quotas: ProviderQuota[];
  kv: SwarmKvEntry[];
  memories?: MemoryEntry[];
}

export type ResourcePressure = 'low' | 'normal' | 'high' | 'critical';

export interface RecommendedSlots {
  light_io: number;
  medium_dev: number;
  heavy_build: number;
  heavy_lto_release: number;
  max_total_agents: number;
}

export interface RecommendedEnv {
  CARGO_BUILD_JOBS: string;
  NODE_OPTIONS: string;
  RAYON_NUM_THREADS: string;
}

export interface AgentLeaderboardEntry {
  agent_key: string;
  domain: string;
  model_family: string;
  mu: number;
  sigma: number;
  conservative_score: number;
  sample_count: number;
  tasks_passed: number;
  tasks_first_pass: number;
  tasks_failed: number;
  first_pass_rate: number | null;
  defects_caught: number;
  false_positives: number;
  calibration_count: number;
  mean_brier: number | null;
  mean_log_score: number | null;
  expected_sensitivity: number | null;
  expected_specificity: number | null;
  total_tokens: number;
  avg_tokens_per_task: number | null;
  total_cost_usd: number;
  updated_at: IsoTimestamp;
}

export interface SystemResources {
  logical_cpus: number;
  physical_cpus: number;
  total_ram_mb: number;
  available_ram_mb: number;
  ram_used_pct: number;
  load_avg_1m: number | null;
  recommended_slots: RecommendedSlots;
  recommended_env: RecommendedEnv;
  pressure: ResourcePressure;
}
