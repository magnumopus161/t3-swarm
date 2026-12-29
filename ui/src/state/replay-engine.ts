import type { SwarmSnapshotResponse } from '../types/api';
import type {
  BoardPost,
  EventEnvelope,
  EventSeq,
  Member,
  MemberId,
  MemberName,
  MemberRole,
  MemberState,
  PostKind,
  PostSeq,
  Swarm,
  SwarmStatus,
  Task,
  TaskDependency,
  TaskId,
  TaskStatus,
  WorkspaceMode,
} from '../types/domain';

export interface MemberSnapshotState {
  member: Member;
  isAlive: boolean;
  sentCount: number;
  receivedCount: number;
  broadcastCount: number;
  nudgedCount: number;
  lastPostSeq: PostSeq;
  lastActiveEventSeq: EventSeq;
}

export interface GraphEdgeState {
  id: string; // `${from}->${to}`
  from: MemberName;
  to: MemberName;
  count: number;
  postSeqs: PostSeq[];
  lastPostSeq: PostSeq;
  lastEventSeq: EventSeq;
  lastKind: PostKind;
}

export interface HighlightedPostState {
  post_seq: PostSeq;
  event_seq: EventSeq;
  from: MemberName;
  fromMemberId: MemberId | null;
  to: MemberName[];
  isBroadcast: boolean;
  kind: PostKind;
  task_id: TaskId | null;
  excerpt: string;
}

export interface ActivePulse {
  edgeId: string;
  from: MemberName;
  to: MemberName;
  post_seq: PostSeq;
  startedAtEventSeq: EventSeq;
  kind: PostKind;
}

export interface MonitorNudgeItem {
  event_seq: EventSeq;
  reason: string;
  targetNames: MemberName[];
  created_at: string;
}

export interface BudgetAlertItem {
  event_seq: EventSeq;
  scope: string;
  summary: string;
  limit: number | null;
  current: number | null;
  taskId: TaskId | null;
  created_at: string;
}

export interface ReplayState {
  targetSeq: EventSeq;
  appliedSeq: EventSeq;
  swarm: Swarm | null;
  members: Record<MemberName, MemberSnapshotState>;
  memberIdToName: Record<MemberId, MemberName>;
  posts: BoardPost[];
  tasks: Record<TaskId, Task>;
  task_dependencies: TaskDependency[];
  edges: Record<string, GraphEdgeState>;
  highlightedPost: HighlightedPostState | null;
  activePulses: ActivePulse[];
  unreadCounts: Record<MemberName, number>;
  lastEvent: EventEnvelope | null;
  monitorNudges: MonitorNudgeItem[];
  budgetAlerts: BudgetAlertItem[];
}

export const CHECKPOINT_INTERVAL = 100;

function isRecord(value: unknown): value is Record<string, unknown> {
  return Boolean(value && typeof value === 'object' && !Array.isArray(value));
}

function asRecord(value: unknown): Record<string, unknown> {
  return isRecord(value) ? value : {};
}

function asString(value: unknown): string | undefined {
  return typeof value === 'string' ? value : undefined;
}

function asNumber(value: unknown): number | undefined {
  return typeof value === 'number' && Number.isFinite(value) ? value : undefined;
}

function asBool(value: unknown): boolean | undefined {
  return typeof value === 'boolean' ? value : undefined;
}

function asStringArray(value: unknown): string[] | undefined {
  if (!Array.isArray(value)) return undefined;
  return value.filter((item): item is string => typeof item === 'string');
}

function stripAt(label: string): string {
  return label.startsWith('@') ? label.slice(1) : label;
}

export function initialReplayState(targetSeq: EventSeq = 0): ReplayState {
  return {
    targetSeq: Math.max(0, targetSeq),
    appliedSeq: 0,
    swarm: null,
    members: {},
    memberIdToName: {},
    posts: [],
    tasks: {},
    task_dependencies: [],
    edges: {},
    highlightedPost: null,
    activePulses: [],
    unreadCounts: {},
    lastEvent: null,
    monitorNudges: [],
    budgetAlerts: [],
  };
}

export function normalizeEvents(events: readonly EventEnvelope[]): EventEnvelope[] {
  const bySeq = new Map<EventSeq, EventEnvelope>();
  for (const ev of events) {
    if (!bySeq.has(ev.event_seq)) {
      bySeq.set(ev.event_seq, ev);
    }
  }
  return Array.from(bySeq.values()).sort((a, b) => a.event_seq - b.event_seq);
}

function createMemberFromPayload(
  swarmId: string,
  entityId: string | null,
  payload: Record<string, unknown>,
  ts: string,
): Member | null {
  const embedded = payload.member;
  if (embedded && typeof embedded === 'object') {
    const m = embedded as Partial<Member>;
    if (m.name) {
      const base: Member = {
        member_id: m.member_id ?? entityId ?? `mem_${m.name}`,
        swarm_id: m.swarm_id ?? swarmId,
        name: m.name,
        group_name: m.group_name ?? null,
        role: m.role ?? 'worker',
        state: m.state ?? 'active',
        workspace_mode: m.workspace_mode ?? 'shared',
        worktree_path: m.worktree_path ?? null,
        worktree_branch: m.worktree_branch ?? null,
        has_unlanded_changes: m.has_unlanded_changes ?? false,
        provider: m.provider ?? null,
        model: m.model ?? null,
        model_options: m.model_options ? { ...m.model_options } : {},
        t3_thread_id: m.t3_thread_id ?? null,
        t3_task_id: m.t3_task_id ?? null,
        brief: m.brief ?? null,
        brief_post_seq: m.brief_post_seq ?? null,
        last_read_post_seq: m.last_read_post_seq ?? 0,
        pending_approval_count: m.pending_approval_count ?? 0,
        quota_reason: m.quota_reason ?? null,
        metadata: m.metadata ? { ...m.metadata } : {},
        last_active_at: m.last_active_at ?? ts,
        created_at: m.created_at ?? ts,
        updated_at: m.updated_at ?? ts,
        killed_at: m.killed_at ?? null,
      };
      if (m.parent_member_id !== undefined) base.parent_member_id = m.parent_member_id;
      if (m.spawn_depth !== undefined) base.spawn_depth = m.spawn_depth;
      if (m.can_spawn_helpers !== undefined) base.can_spawn_helpers = m.can_spawn_helpers;
      if (m.profile_id !== undefined) base.profile_id = m.profile_id;
      if (m.forked_from_member_id !== undefined) {
        base.forked_from_member_id = m.forked_from_member_id;
      }
      return base;
    }
  }

  const name = asString(payload.name);
  if (!name) return null;
  const memberId = asString(payload.member_id) ?? entityId ?? `mem_${name}`;
  const base: Member = {
    member_id: memberId,
    swarm_id: asString(payload.swarm_id) ?? swarmId,
    name,
    group_name: asString(payload.group_name) ?? null,
    role: (asString(payload.role) as MemberRole | undefined) ?? 'worker',
    state: (asString(payload.state) as MemberState | undefined) ?? 'active',
    workspace_mode: (asString(payload.workspace_mode) as WorkspaceMode | undefined) ?? 'shared',
    worktree_path: asString(payload.worktree_path) ?? null,
    worktree_branch: asString(payload.worktree_branch) ?? null,
    has_unlanded_changes: asBool(payload.has_unlanded_changes) ?? false,
    provider: asString(payload.provider) ?? null,
    model: asString(payload.model) ?? null,
    model_options: asRecord(payload.model_options),
    t3_thread_id: asString(payload.t3_thread_id) ?? null,
    t3_task_id: asString(payload.t3_task_id) ?? null,
    brief: asString(payload.brief) ?? null,
    brief_post_seq: asNumber(payload.brief_post_seq) ?? null,
    last_read_post_seq: asNumber(payload.last_read_post_seq) ?? 0,
    pending_approval_count: asNumber(payload.pending_approval_count) ?? 0,
    quota_reason: asString(payload.quota_reason) ?? null,
    metadata: asRecord(payload.metadata),
    last_active_at: asString(payload.last_active_at) ?? ts,
    created_at: asString(payload.created_at) ?? ts,
    updated_at: asString(payload.updated_at) ?? ts,
    killed_at: asString(payload.killed_at) ?? null,
  };
  if ('parent_member_id' in payload && payload.parent_member_id !== undefined) {
    base.parent_member_id = asString(payload.parent_member_id) ?? null;
  }
  if ('spawn_depth' in payload && asNumber(payload.spawn_depth) !== undefined) {
    base.spawn_depth = asNumber(payload.spawn_depth);
  }
  if ('can_spawn_helpers' in payload && asBool(payload.can_spawn_helpers) !== undefined) {
    base.can_spawn_helpers = asBool(payload.can_spawn_helpers);
  }
  if ('profile_id' in payload && payload.profile_id !== undefined) {
    base.profile_id = asString(payload.profile_id) ?? null;
  }
  if ('forked_from_member_id' in payload && payload.forked_from_member_id !== undefined) {
    base.forked_from_member_id = asString(payload.forked_from_member_id) ?? null;
  }
  return base;
}

function createSwarmFromPayload(
  swarmId: string,
  payload: Record<string, unknown>,
  ts: string,
): Swarm {
  const src =
    payload.swarm && typeof payload.swarm === 'object'
      ? (payload.swarm as Record<string, unknown>)
      : payload;
  return {
    swarm_id: asString(src.swarm_id) ?? swarmId,
    title: asString(src.title) ?? 'Untitled Swarm',
    goal: asString(src.goal) ?? '',
    status: (asString(src.status) as SwarmStatus | undefined) ?? 'active',
    repo_root: asString(src.repo_root) ?? null,
    base_branch: asString(src.base_branch) ?? null,
    max_bounce_budget: asNumber(src.max_bounce_budget) ?? 6,
    bounce_window_secs: asNumber(src.bounce_window_secs) ?? 600,
    monitor_idle_secs: asNumber(src.monitor_idle_secs) ?? 180,
    auto_monitor_enabled: asBool(src.auto_monitor_enabled) ?? true,
    default_workspace_mode:
      (asString(src.default_workspace_mode) as WorkspaceMode | undefined) ?? 'shared',
    next_post_seq: asNumber(src.next_post_seq) ?? 1,
    next_event_seq: asNumber(src.next_event_seq) ?? 1,
    next_task_num: asNumber(src.next_task_num) ?? 1,
    metadata: asRecord(src.metadata),
    created_at: asString(src.created_at) ?? ts,
    updated_at: asString(src.updated_at) ?? ts,
    closed_at: asString(src.closed_at) ?? null,
  };
}

function createTaskFromPayload(
  swarmId: string,
  entityId: string | null,
  payload: Record<string, unknown>,
  ts: string,
): Task | null {
  const src =
    payload.task && typeof payload.task === 'object'
      ? (payload.task as Record<string, unknown>)
      : payload;
  const taskId = asString(src.task_id) ?? entityId;
  if (!taskId) return null;
  return {
    swarm_id: asString(src.swarm_id) ?? swarmId,
    task_id: taskId,
    parent_task_id: asString(src.parent_task_id) ?? null,
    title: asString(src.title) ?? taskId,
    description: asString(src.description) ?? null,
    status: (asString(src.status) as TaskStatus | undefined) ?? 'pending',
    priority: asNumber(src.priority) ?? 50,
    owner_member_id: asString(src.owner_member_id) ?? null,
    reviewer_member_id: asString(src.reviewer_member_id) ?? null,
    owned_paths: asStringArray(src.owned_paths) ?? [],
    verification_cmd: asString(src.verification_cmd) ?? null,
    attempt_count: asNumber(src.attempt_count) ?? 0,
    max_attempts: asNumber(src.max_attempts) ?? 3,
    blocked_reason: asString(src.blocked_reason) ?? null,
    auto_blocked_by_dep: asBool(src.auto_blocked_by_dep) ?? false,
    result_summary: asString(src.result_summary) ?? null,
    metadata: asRecord(src.metadata),
    created_at: asString(src.created_at) ?? ts,
    updated_at: asString(src.updated_at) ?? ts,
    started_at: asString(src.started_at) ?? null,
    completed_at: asString(src.completed_at) ?? null,
    stage: asString(src.stage) ?? null,
  };
}

function createPostFromPayload(
  swarmId: string,
  entityId: string | null,
  actorMemberId: MemberId | null,
  payload: Record<string, unknown>,
  ts: string,
  fallbackPostSeq: number,
  memberIdToName: Record<MemberId, MemberName>,
): BoardPost {
  const src =
    payload.post && typeof payload.post === 'object'
      ? (payload.post as Record<string, unknown>)
      : payload;
  const authorMemberId = asString(src.author_member_id) ?? actorMemberId ?? null;
  const mappedName = authorMemberId ? memberIdToName[authorMemberId] : undefined;
  const authorLabel = asString(src.author_label) ?? mappedName ?? 'system';
  const parsedSeq =
    asNumber(src.post_seq) ?? (entityId && /^\d+$/.test(entityId) ? Number(entityId) : undefined);

  return {
    swarm_id: asString(src.swarm_id) ?? swarmId,
    post_seq: parsedSeq ?? fallbackPostSeq,
    author_member_id: authorMemberId,
    author_label: authorLabel,
    kind: (asString(src.kind) as PostKind | undefined) ?? 'update',
    body: asString(src.body) ?? '',
    task_id: asString(src.task_id) ?? null,
    reply_to_seq: asNumber(src.reply_to_seq) ?? null,
    mentions: asStringArray(src.mentions) ?? [],
    resolved_member_ids: asStringArray(src.resolved_member_ids) ?? [],
    bounce_exceeded: asBool(src.bounce_exceeded) ?? false,
    idempotency_key: asString(src.idempotency_key) ?? null,
    metadata: asRecord(src.metadata),
    created_at: asString(src.created_at) ?? ts,
  };
}

function resolveMemberEntry(
  state: ReplayState,
  payload: Record<string, unknown>,
  entityId: string | null,
): MemberSnapshotState | undefined {
  const embedded = isRecord(payload.member) ? payload.member : null;
  const byName = asString(payload.name) ?? (embedded ? asString(embedded.name) : undefined);
  if (byName && state.members[byName]) return state.members[byName];
  const byId =
    asString(payload.member_id) ??
    (embedded ? asString(embedded.member_id) : undefined) ??
    entityId;
  if (byId && state.memberIdToName[byId]) {
    return state.members[state.memberIdToName[byId]];
  }
  return undefined;
}

function recomputeUnreadForMember(state: ReplayState, memberName: MemberName): number {
  const entry = state.members[memberName];
  if (!entry || !entry.isAlive) return 0;
  const lastRead = entry.member.last_read_post_seq;
  const memberId = entry.member.member_id;
  const groupLower = entry.member.group_name?.toLowerCase();
  let count = 0;
  for (const p of state.posts) {
    if (p.post_seq <= lastRead) continue;
    const authorName =
      (p.author_member_id && state.memberIdToName[p.author_member_id]) ||
      stripAt(p.author_label);
    if (authorName === memberName) continue;
    if (p.resolved_member_ids.includes(memberId)) {
      count += 1;
      continue;
    }
    const targeted = p.mentions.some((raw) => {
      const tok = stripAt(raw).toLowerCase();
      return tok === 'all' || tok === memberName || (Boolean(groupLower) && tok === groupLower);
    });
    if (targeted) count += 1;
  }
  return count;
}

function pickDefinedPatch(
  src: Record<string, unknown>,
  keys: readonly string[],
): Record<string, unknown> {
  const out: Record<string, unknown> = {};
  for (const k of keys) {
    if (k in src && src[k] !== undefined) {
      out[k] = src[k];
    }
  }
  return out;
}

const SWARM_PATCH_KEYS = [
  'title',
  'goal',
  'status',
  'repo_root',
  'base_branch',
  'max_bounce_budget',
  'bounce_window_secs',
  'monitor_idle_secs',
  'auto_monitor_enabled',
  'default_workspace_mode',
  'metadata',
  'pipeline_template',
  'cost_budget_usd',
  'token_budget',
  'quota_policy',
] as const;

const MEMBER_PATCH_KEYS = [
  'group_name',
  'role',
  'state',
  'workspace_mode',
  'worktree_path',
  'worktree_branch',
  'has_unlanded_changes',
  'provider',
  'model',
  'model_options',
  't3_thread_id',
  't3_task_id',
  'brief',
  'brief_post_seq',
  'last_read_post_seq',
  'pending_approval_count',
  'quota_reason',
  'metadata',
  'parent_member_id',
  'spawn_depth',
  'can_spawn_helpers',
  'profile_id',
  'forked_from_member_id',
] as const;

const TASK_PATCH_KEYS = [
  'parent_task_id',
  'title',
  'description',
  'status',
  'priority',
  'owner_member_id',
  'reviewer_member_id',
  'owned_paths',
  'verification_cmd',
  'attempt_count',
  'max_attempts',
  'blocked_reason',
  'auto_blocked_by_dep',
  'result_summary',
  'metadata',
  'started_at',
  'completed_at',
  'stage',
] as const;

export function applyEvent(state: ReplayState, event: EventEnvelope): void {
  const payload = asRecord(event.payload);
  state.appliedSeq = event.event_seq;
  state.lastEvent = event;
  state.activePulses = [];

  const eventType = event.event_type;
  switch (eventType) {
    case 'swarm.created': {
      state.swarm = createSwarmFromPayload(event.swarm_id, payload, event.created_at);
      break;
    }

    case 'swarm.updated': {
      if (state.swarm) {
        const rawPatch = isRecord(payload.patch)
          ? payload.patch
          : isRecord(payload.swarm)
            ? pickDefinedPatch(payload.swarm, [...SWARM_PATCH_KEYS, 'closed_at'])
            : pickDefinedPatch(payload, SWARM_PATCH_KEYS);
        state.swarm = {
          ...state.swarm,
          ...rawPatch,
          metadata: rawPatch.metadata
            ? { ...state.swarm.metadata, ...asRecord(rawPatch.metadata) }
            : state.swarm.metadata,
          updated_at: event.created_at,
        };
      }
      break;
    }

    case 'swarm.paused': {
      if (state.swarm) {
        state.swarm = { ...state.swarm, status: 'paused', updated_at: event.created_at };
      }
      break;
    }

    case 'swarm.resumed': {
      if (state.swarm) {
        state.swarm = { ...state.swarm, status: 'active', updated_at: event.created_at };
      }
      break;
    }

    case 'swarm.closed': {
      if (state.swarm) {
        const status: SwarmStatus =
          asString(payload.status) === 'completed' ? 'completed' : 'closed';
        state.swarm = {
          ...state.swarm,
          status,
          closed_at: event.created_at,
          updated_at: event.created_at,
        };
      }
      break;
    }

    case 'member.added': {
      const member = createMemberFromPayload(
        event.swarm_id,
        event.entity_id,
        payload,
        event.created_at,
      );
      if (member) {
        state.members[member.name] = {
          member,
          isAlive: member.state !== 'killed',
          sentCount: 0,
          receivedCount: 0,
          broadcastCount: 0,
          nudgedCount: 0,
          lastPostSeq: 0,
          lastActiveEventSeq: event.event_seq,
        };
        state.memberIdToName[member.member_id] = member.name;
        state.unreadCounts[member.name] = 0;
      }
      break;
    }

    case 'member.updated': {
      const entry = resolveMemberEntry(state, payload, event.entity_id);
      if (entry) {
        const rawPatch = isRecord(payload.patch)
          ? payload.patch
          : isRecord(payload.member)
            ? pickDefinedPatch(payload.member, MEMBER_PATCH_KEYS)
            : pickDefinedPatch(payload, MEMBER_PATCH_KEYS);
        entry.member = {
          ...entry.member,
          ...rawPatch,
          model_options: rawPatch.model_options
            ? { ...asRecord(rawPatch.model_options) }
            : entry.member.model_options,
          metadata: rawPatch.metadata
            ? { ...entry.member.metadata, ...asRecord(rawPatch.metadata) }
            : entry.member.metadata,
          updated_at: event.created_at,
        };
        entry.isAlive = entry.member.state !== 'killed';
        entry.lastActiveEventSeq = event.event_seq;
        if ('last_read_post_seq' in rawPatch) {
          state.unreadCounts[entry.member.name] = recomputeUnreadForMember(
            state,
            entry.member.name,
          );
        }
      }
      break;
    }

    case 'member.state_changed': {
      const entry = resolveMemberEntry(state, payload, event.entity_id);
      if (entry) {
        const embedded = isRecord(payload.member) ? payload.member : null;
        const toState = (asString(payload.to_state) ??
          asString(payload.state) ??
          asString(payload.new_state) ??
          (embedded ? asString(embedded.state) : undefined) ??
          entry.member.state) as MemberState;
        const reason =
          asString(payload.quota_reason) ??
          asString(payload.reason) ??
          (embedded ? asString(embedded.quota_reason) : undefined);
        entry.member = {
          ...entry.member,
          state: toState,
          quota_reason:
            toState === 'paused_quota' ? (reason ?? entry.member.quota_reason) : null,
          updated_at: event.created_at,
          last_active_at: event.created_at,
          killed_at: toState === 'killed' ? event.created_at : entry.member.killed_at,
        };
        entry.isAlive = toState !== 'killed';
        entry.lastActiveEventSeq = event.event_seq;
        if (toState === 'waiting' || toState === 'killed') {
          state.unreadCounts[entry.member.name] = 0;
        }
      }
      break;
    }

    case 'member.model_switched': {
      const entry = resolveMemberEntry(state, payload, event.entity_id);
      if (entry) {
        const embedded = isRecord(payload.member) ? payload.member : null;
        const nextProvider =
          asString(payload.to_provider) ??
          asString(payload.provider) ??
          (embedded ? asString(embedded.provider) : undefined) ??
          entry.member.provider;
        const nextModel =
          asString(payload.to_model) ??
          asString(payload.model) ??
          (embedded ? asString(embedded.model) : undefined) ??
          entry.member.model;
        const nextModelOptions = payload.model_options ?? embedded?.model_options;
        entry.member = {
          ...entry.member,
          provider: nextProvider,
          model: nextModel,
          model_options: isRecord(nextModelOptions)
            ? { ...nextModelOptions }
            : entry.member.model_options,
          updated_at: event.created_at,
        };
        entry.lastActiveEventSeq = event.event_seq;
      }
      break;
    }

    case 'member.killed': {
      const entry = resolveMemberEntry(state, payload, event.entity_id);
      if (entry) {
        const hadUnlanded =
          asBool(payload.had_unlanded_changes) ??
          asBool(payload.has_unlanded_changes) ??
          entry.member.has_unlanded_changes;
        entry.member = {
          ...entry.member,
          state: 'killed',
          has_unlanded_changes: hadUnlanded,
          killed_at: event.created_at,
          updated_at: event.created_at,
        };
        entry.isAlive = false;
        entry.lastActiveEventSeq = event.event_seq;
        state.unreadCounts[entry.member.name] = 0;
      }
      break;
    }

    case 'board.posted': {
      const post = createPostFromPayload(
        event.swarm_id,
        event.entity_id,
        event.actor_member_id,
        payload,
        event.created_at,
        state.posts.length + 1,
        state.memberIdToName,
      );
      state.posts.push(post);
      if (state.swarm) {
        state.swarm = {
          ...state.swarm,
          next_post_seq: Math.max(state.swarm.next_post_seq, post.post_seq + 1),
          updated_at: event.created_at,
        };
      }

      const authorName =
        (post.author_member_id && state.memberIdToName[post.author_member_id]) ||
        stripAt(post.author_label);
      const authorEntry = state.members[authorName];
      if (authorEntry) {
        authorEntry.sentCount += 1;
        authorEntry.lastPostSeq = Math.max(authorEntry.lastPostSeq, post.post_seq);
        authorEntry.member = {
          ...authorEntry.member,
          last_read_post_seq: Math.max(authorEntry.member.last_read_post_seq, post.post_seq),
          last_active_at: event.created_at,
        };
        authorEntry.lastActiveEventSeq = event.event_seq;
        state.unreadCounts[authorName] = 0;
      }

      // Resolve mention targets from mentions[] and resolved_member_ids[]
      let isBroadcast = false;
      const notifiedTargets = new Set<MemberName>();

      for (const rawMention of post.mentions) {
        const token = stripAt(rawMention).toLowerCase();
        if (token === 'all') {
          isBroadcast = true;
          if (authorEntry) authorEntry.broadcastCount += 1;
          for (const [name, entry] of Object.entries(state.members)) {
            if (name !== authorName && entry.isAlive) {
              notifiedTargets.add(name);
            }
          }
          continue;
        }
        if (token !== authorName && state.members[token]) {
          notifiedTargets.add(token);
        } else {
          // Group mention support
          for (const [name, entry] of Object.entries(state.members)) {
            if (
              name !== authorName &&
              entry.isAlive &&
              entry.member.group_name?.toLowerCase() === token
            ) {
              notifiedTargets.add(name);
            }
          }
        }
      }

      for (const memberId of post.resolved_member_ids) {
        const targetName = state.memberIdToName[memberId];
        if (targetName && targetName !== authorName && state.members[targetName]) {
          notifiedTargets.add(targetName);
        }
      }

      for (const targetName of notifiedTargets) {
        const targetEntry = state.members[targetName];
        if (targetEntry && targetEntry.isAlive) {
          targetEntry.receivedCount += 1;
          state.unreadCounts[targetName] = (state.unreadCounts[targetName] ?? 0) + 1;
        }
        if (authorEntry && !isBroadcast) {
          const edgeId = `${authorName}->${targetName}`;
          const prev = state.edges[edgeId];
          state.edges[edgeId] = prev
            ? {
                ...prev,
                count: prev.count + 1,
                postSeqs: [...prev.postSeqs, post.post_seq],
                lastPostSeq: post.post_seq,
                lastEventSeq: event.event_seq,
                lastKind: post.kind,
              }
            : {
                id: edgeId,
                from: authorName,
                to: targetName,
                count: 1,
                postSeqs: [post.post_seq],
                lastPostSeq: post.post_seq,
                lastEventSeq: event.event_seq,
                lastKind: post.kind,
              };
          state.activePulses.push({
            edgeId,
            from: authorName,
            to: targetName,
            post_seq: post.post_seq,
            startedAtEventSeq: event.event_seq,
            kind: post.kind,
          });
        } else if (authorEntry && isBroadcast) {
          const edgeId = `${authorName}->${targetName}`;
          const prev = state.edges[edgeId];
          state.edges[edgeId] = prev
            ? {
                ...prev,
                count: prev.count + 1,
                postSeqs: [...prev.postSeqs, post.post_seq],
                lastPostSeq: post.post_seq,
                lastEventSeq: event.event_seq,
                lastKind: post.kind,
              }
            : {
                id: edgeId,
                from: authorName,
                to: targetName,
                count: 1,
                postSeqs: [post.post_seq],
                lastPostSeq: post.post_seq,
                lastEventSeq: event.event_seq,
                lastKind: post.kind,
              };
        }
      }

      if (post.bounce_exceeded) {
        state.budgetAlerts.push({
          event_seq: event.event_seq,
          scope: 'board_post',
          summary: `Bounce budget exceeded on post #${post.post_seq}`,
          limit: state.swarm?.max_bounce_budget ?? null,
          current: null,
          taskId: post.task_id,
          created_at: event.created_at,
        });
      }

      state.highlightedPost = {
        post_seq: post.post_seq,
        event_seq: event.event_seq,
        from: authorName,
        fromMemberId: post.author_member_id,
        to: Array.from(notifiedTargets),
        isBroadcast,
        kind: post.kind,
        task_id: post.task_id,
        excerpt: post.body.slice(0, 140),
      };
      break;
    }

    case 'task.created': {
      const task = createTaskFromPayload(
        event.swarm_id,
        event.entity_id,
        payload,
        event.created_at,
      );
      if (task) {
        state.tasks[task.task_id] = {
          ...task,
          owned_paths: [...task.owned_paths],
        };
      }
      break;
    }

    case 'task.updated': {
      const embeddedTask = isRecord(payload.task) ? payload.task : null;
      const taskId =
        asString(payload.task_id) ??
        (embeddedTask ? asString(embeddedTask.task_id) : undefined) ??
        event.entity_id;
      if (taskId) {
        const existing = state.tasks[taskId];
        if (existing) {
          const rawPatch = isRecord(payload.patch)
            ? { ...payload.patch }
            : embeddedTask
              ? pickDefinedPatch(embeddedTask, TASK_PATCH_KEYS)
              : pickDefinedPatch(payload, TASK_PATCH_KEYS);
          if (rawPatch.status === undefined) {
            const toStatus = asString(payload.to_status);
            if (toStatus !== undefined) rawPatch.status = toStatus;
          }
          const nextOwned = asStringArray(rawPatch.owned_paths);
          state.tasks[taskId] = {
            ...existing,
            ...rawPatch,
            owned_paths: nextOwned ? [...nextOwned] : existing.owned_paths,
            metadata: rawPatch.metadata
              ? { ...existing.metadata, ...asRecord(rawPatch.metadata) }
              : existing.metadata,
            updated_at: event.created_at,
          };
        } else {
          const created = createTaskFromPayload(event.swarm_id, taskId, payload, event.created_at);
          if (created) state.tasks[taskId] = created;
        }
      }
      break;
    }

    case 'task.dep_added': {
      const taskId = asString(payload.task_id) ?? event.entity_id;
      const dependsOn = asString(payload.depends_on_task_id);
      if (taskId && dependsOn) {
        const exists = state.task_dependencies.some(
          (d) => d.task_id === taskId && d.depends_on_task_id === dependsOn,
        );
        if (!exists) {
          state.task_dependencies.push({
            swarm_id: event.swarm_id,
            task_id: taskId,
            depends_on_task_id: dependsOn,
            created_at: event.created_at,
          });
        }
      }
      break;
    }

    case 'task.dep_removed': {
      const taskId = asString(payload.task_id) ?? event.entity_id;
      const dependsOn = asString(payload.depends_on_task_id);
      if (taskId && dependsOn) {
        state.task_dependencies = state.task_dependencies.filter(
          (d) => !(d.task_id === taskId && d.depends_on_task_id === dependsOn),
        );
      }
      break;
    }

    case 'monitor.nudged': {
      const targets = new Set<MemberName>();
      for (const n of asStringArray(payload.target_names) ?? []) {
        targets.add(stripAt(n));
      }
      for (const n of asStringArray(payload.targets) ?? []) {
        const mapped = state.memberIdToName[n];
        targets.add(mapped ?? stripAt(n));
      }
      for (const id of asStringArray(payload.target_member_ids) ?? []) {
        const mapped = state.memberIdToName[id];
        if (mapped) targets.add(mapped);
      }
      const targetMember = asString(payload.target_member);
      if (targetMember) {
        const mapped = state.memberIdToName[targetMember];
        targets.add(mapped ?? stripAt(targetMember));
      }
      const singleId = asString(payload.member_id) ?? event.entity_id;
      if (singleId) {
        const mapped = state.memberIdToName[singleId];
        if (mapped) {
          targets.add(mapped);
        } else if (state.members[stripAt(singleId)]) {
          targets.add(stripAt(singleId));
        }
      }

      const targetList = Array.from(targets);
      for (const name of targetList) {
        const entry = state.members[name];
        if (entry) {
          entry.nudgedCount += 1;
          entry.lastActiveEventSeq = event.event_seq;
        }
      }
      state.monitorNudges.push({
        event_seq: event.event_seq,
        reason: asString(payload.reason) ?? 'Stalled member nudged by monitor',
        targetNames: targetList,
        created_at: event.created_at,
      });
      break;
    }

    case 'budget.exceeded': {
      const a = asString(payload.a);
      const b = asString(payload.b);
      const scope = asString(payload.scope) ?? (a && b ? 'pair' : 'swarm');
      const limit =
        asNumber(payload.limit) ??
        asNumber(payload.max_bounce_budget) ??
        state.swarm?.max_bounce_budget ??
        null;
      const current =
        asNumber(payload.current) ??
        asNumber(payload.count) ??
        asNumber(payload.reversals) ??
        null;
      const taskId = asString(payload.task_id) ?? null;
      const pairLabel = a && b ? ` @${stripAt(a)} <-> @${stripAt(b)}` : '';
      const summary =
        asString(payload.reason) ??
        (limit !== null && current !== null
          ? `Bounce budget exceeded (${scope}${pairLabel}): ${current}/${limit}`
          : `Bounce budget exceeded (${scope}${pairLabel})`);
      state.budgetAlerts.push({
        event_seq: event.event_seq,
        scope,
        summary,
        limit,
        current,
        taskId,
        created_at: event.created_at,
      });
      break;
    }

    default: {
      const _exhaustive: never = eventType;
      throw new Error(`Unhandled EventType: ${String(_exhaustive)}`);
    }
  }
}

export function reduceEvents(
  events: readonly EventEnvelope[],
  targetSeq: EventSeq,
  checkpointCache?: Map<EventSeq, ReplayState>,
): ReplayState {
  const ordered = normalizeEvents(events);
  const clampedTarget = Math.max(0, targetSeq);

  let baseSeq = 0;
  let state = initialReplayState(clampedTarget);

  if (checkpointCache && checkpointCache.size > 0) {
    for (const [ckSeq, ckState] of checkpointCache.entries()) {
      if (ckSeq <= clampedTarget && ckSeq > baseSeq) {
        baseSeq = ckSeq;
        state = structuredClone(ckState);
        state.targetSeq = clampedTarget;
      }
    }
  }

  for (const ev of ordered) {
    if (ev.event_seq <= baseSeq) continue;
    if (ev.event_seq > clampedTarget) break;
    applyEvent(state, ev);
    if (
      checkpointCache &&
      ev.event_seq % CHECKPOINT_INTERVAL === 0 &&
      !checkpointCache.has(ev.event_seq)
    ) {
      checkpointCache.set(ev.event_seq, structuredClone(state));
    }
  }

  return state;
}

/**
 * Fallback helper when a surface (such as MCP App polling) has a current snapshot
 * without the complete historical event log.
 */
export function buildReplayStateFromSnapshot(snapshot: SwarmSnapshotResponse): ReplayState {
  const state = initialReplayState(snapshot.latest_event_seq);
  state.appliedSeq = snapshot.latest_event_seq;
  state.swarm = { ...snapshot.swarm };

  for (const m of snapshot.members) {
    state.members[m.name] = {
      member: { ...m },
      isAlive: m.state !== 'killed',
      sentCount: 0,
      receivedCount: 0,
      broadcastCount: 0,
      nudgedCount: 0,
      lastPostSeq: 0,
      lastActiveEventSeq: snapshot.latest_event_seq,
    };
    state.memberIdToName[m.member_id] = m.name;
    state.unreadCounts[m.name] = 0;
  }

  for (const t of snapshot.tasks) {
    state.tasks[t.task_id] = { ...t, owned_paths: [...t.owned_paths] };
  }
  state.task_dependencies = snapshot.task_dependencies.map((d) => ({ ...d }));

  const orderedPosts = [...snapshot.posts].sort((a, b) => a.post_seq - b.post_seq);
  for (const post of orderedPosts) {
    state.posts.push({ ...post, mentions: [...post.mentions] });
    const authorName =
      (post.author_member_id && state.memberIdToName[post.author_member_id]) ||
      stripAt(post.author_label);
    const authorEntry = state.members[authorName];
    if (authorEntry) {
      authorEntry.sentCount += 1;
      authorEntry.lastPostSeq = Math.max(authorEntry.lastPostSeq, post.post_seq);
    }

    const targets = new Set<MemberName>();
    for (const raw of post.mentions) {
      const tok = stripAt(raw).toLowerCase();
      if (tok === 'all') {
        if (authorEntry) authorEntry.broadcastCount += 1;
        for (const [n, e] of Object.entries(state.members)) {
          if (n !== authorName && e.isAlive) targets.add(n);
        }
      } else if (tok !== authorName && state.members[tok]) {
        targets.add(tok);
      }
    }
    for (const id of post.resolved_member_ids) {
      const n = state.memberIdToName[id];
      if (n && n !== authorName && state.members[n]) targets.add(n);
    }

    for (const targetName of targets) {
      const tEntry = state.members[targetName];
      if (tEntry && tEntry.isAlive) {
        tEntry.receivedCount += 1;
        if (post.post_seq > tEntry.member.last_read_post_seq) {
          state.unreadCounts[targetName] = (state.unreadCounts[targetName] ?? 0) + 1;
        }
      }
      if (authorEntry) {
        const edgeId = `${authorName}->${targetName}`;
        const prev = state.edges[edgeId];
        state.edges[edgeId] = prev
          ? {
              ...prev,
              count: prev.count + 1,
              postSeqs: [...prev.postSeqs, post.post_seq],
              lastPostSeq: post.post_seq,
              lastEventSeq: snapshot.latest_event_seq,
              lastKind: post.kind,
            }
          : {
              id: edgeId,
              from: authorName,
              to: targetName,
              count: 1,
              postSeqs: [post.post_seq],
              lastPostSeq: post.post_seq,
              lastEventSeq: snapshot.latest_event_seq,
              lastKind: post.kind,
            };
      }
    }
  }

  return state;
}
