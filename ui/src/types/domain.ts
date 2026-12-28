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
