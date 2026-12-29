import { computed, signal } from '@preact/signals';
import type {
  ControlAction,
  MemorySearchOptions,
  SwarmSnapshotResponse,
  SwarmSummary,
} from '../types/api';
import type {
  EventEnvelope,
  EventSeq,
  MemberName,
  MemoryEntry,
  PostKind,
  PostSeq,
  ProviderQuota,
  SkillCatalogEntry,
  SwarmId,
  SwarmStats,
  SwarmV2Bundle,
  SystemResources,
  TaskId,
} from '../types/domain';
import { parseSwarmIdFromPathname } from '../transport/detect';
import type { ConnectionState, SwarmTransport, Unsubscribe } from '../transport/interface';
import {
  applyThemePreference,
  getInitialThemePreference,
  type ThemePreference,
} from '../utils/theme';
import { ReplayController, type PlaybackSpeed } from './replay-controller';
import {
  buildReplayStateFromSnapshot,
  initialReplayState,
  normalizeEvents,
  reduceEvents,
  type ReplayState,
} from './replay-engine';

export type ActiveTab = 'overview' | 'board' | 'members' | 'graph' | 'factory';
export type TaskViewMode = 'checklist' | 'kanban' | 'dag';
export type MemberFilterGroup =
  | 'coordinator'
  | 'active'
  | 'waiting'
  | 'paused_quota'
  | 'killed'
  | 'approvals'
  | null;

export interface BoardFilterState {
  query: string;
  from: string | null;
  to: string | null;
  kinds: PostKind[];
  taskId: TaskId | null;
}

const DEFAULT_FILTER: BoardFilterState = {
  query: '',
  from: null,
  to: null,
  kinds: [],
  taskId: null,
};

export const swarms = signal<SwarmSummary[]>([]);
export const activeSwarmId = signal<SwarmId | null>(null);
export const activeTab = signal<ActiveTab>('overview');
export const taskViewMode = signal<TaskViewMode>('checklist');
export const selectedTaskId = signal<TaskId | null>(null);
export const selectedNodeName = signal<MemberName | null>(null);
export const selectedEdgeId = signal<string | null>(null);
export const memberFilterGroup = signal<MemberFilterGroup>(null);
export const boardFilter = signal<BoardFilterState>({ ...DEFAULT_FILTER });
export const boardFollow = signal<boolean>(true);
export const highlightedPostSeq = signal<PostSeq | null>(null);
export const lastReadPostBySwarm = signal<Record<SwarmId, PostSeq>>({});

export const events = signal<EventEnvelope[]>([]);
export const latestSnapshot = signal<SwarmSnapshotResponse | null>(null);
export const connectionState = signal<ConnectionState>('connecting');
export const connectionDetail = signal<string | null>(null);
export const loading = signal<boolean>(true);
export const errorMessage = signal<string | null>(null);
export const controlBusy = signal<boolean>(false);
export const v2Bundle = signal<SwarmV2Bundle | null>(null);
export const v2Loading = signal<boolean>(false);
export const v2Error = signal<string | null>(null);
export const approvingGateId = signal<string | null>(null);

export const mode = signal<'live' | 'replay'>('live');
export const replaySeq = signal<EventSeq>(0);
export const isPlaying = signal<boolean>(false);
export const playbackSpeed = signal<PlaybackSpeed>(1);
export const themePreference = signal<ThemePreference>(getInitialThemePreference());

const checkpointCache = new Map<EventSeq, ReplayState>();
let currentTransport: SwarmTransport | null = null;
let unsubscribeStream: Unsubscribe | null = null;

export const latestEventSeq = computed<EventSeq>(() => {
  const evs = events.value;
  const maxEv = evs.length > 0 ? evs[evs.length - 1].event_seq : 0;
  const snapSeq = latestSnapshot.value?.latest_event_seq ?? 0;
  return Math.max(maxEv, snapSeq);
});

export const replayState = computed<ReplayState>(() => {
  const evs = events.value;
  const snap = latestSnapshot.value;
  const maxSeq = latestEventSeq.value;

  if (mode.value === 'replay' && evs.length > 0) {
    return reduceEvents(evs, replaySeq.value, checkpointCache);
  }

  if (evs.length > 0 && maxSeq > 0) {
    const reduced = reduceEvents(evs, maxSeq, checkpointCache);
    if (reduced.swarm) return reduced;
  }

  if (snap) {
    return buildReplayStateFromSnapshot(snap);
  }

  return initialReplayState(0);
});

export const activeStats = computed<SwarmStats>(() => {
  const snap = latestSnapshot.value;
  const rs = replayState.value;
  if (mode.value === 'live' && snap) {
    return snap.stats;
  }
  const memberEntries = Object.values(rs.members);
  const taskEntries = Object.values(rs.tasks);
  return {
    members_total: memberEntries.length,
    members_active: memberEntries.filter((e) => e.member.state === 'active').length,
    members_waiting: memberEntries.filter((e) => e.member.state === 'waiting').length,
    members_paused_quota: memberEntries.filter((e) => e.member.state === 'paused_quota').length,
    members_killed: memberEntries.filter((e) => e.member.state === 'killed').length,
    pending_approvals_total: memberEntries.reduce(
      (sum, e) => sum + (e.member.pending_approval_count ?? 0),
      0,
    ),
    posts_total: rs.posts.length,
    tasks_total: taskEntries.length,
    tasks_done: taskEntries.filter((t) => t.status === 'done').length,
    tasks_in_progress: taskEntries.filter((t) => t.status === 'in_progress').length,
    tasks_in_review: taskEntries.filter((t) => t.status === 'in_review').length,
    tasks_blocked: taskEntries.filter((t) => t.status === 'blocked').length,
    tasks_pending: taskEntries.filter((t) => t.status === 'pending').length,
    latest_post_seq: rs.posts.length > 0 ? rs.posts[rs.posts.length - 1].post_seq : 0,
    latest_event_seq: rs.appliedSeq,
    bounce_alerts: rs.budgetAlerts.length,
  };
});

export const unreadBoardCount = computed<number>(() => {
  const sid = activeSwarmId.value;
  if (!sid) return 0;
  const lastRead = lastReadPostBySwarm.value[sid] ?? 0;
  const posts = replayState.value.posts;
  return posts.filter((p) => p.post_seq > lastRead).length;
});

export const replayController = new ReplayController({
  getLatestSeq: () => latestEventSeq.value,
  getCurrentSeq: () => (mode.value === 'live' ? latestEventSeq.value : replaySeq.value),
  onSetReplaySeq: (seq) => {
    replaySeq.value = seq;
  },
  onSetMode: (nextMode) => {
    mode.value = nextMode;
  },
  onPlayingChange: (playing) => {
    isPlaying.value = playing;
  },
  onSpeedChange: (speed) => {
    playbackSpeed.value = speed;
  },
});

export function setThemePreference(pref: ThemePreference): void {
  themePreference.value = pref;
  applyThemePreference(pref, true);
}

export function cycleTheme(): void {
  const order: ThemePreference[] = ['system', 'dark', 'light'];
  const idx = order.indexOf(themePreference.value);
  setThemePreference(order[(idx + 1) % order.length]);
}

function mergeIncomingEvents(incoming: EventEnvelope[]): void {
  if (incoming.length === 0) return;
  const merged = normalizeEvents([...events.value, ...incoming]);
  events.value = merged;
  const maxSeq = merged[merged.length - 1]?.event_seq ?? 0;
  if (mode.value === 'live') {
    replaySeq.value = maxSeq;
  }
}

export function markBoardReadUpTo(seq: PostSeq): void {
  const sid = activeSwarmId.value;
  if (!sid) return;
  const prev = lastReadPostBySwarm.value[sid] ?? 0;
  if (seq > prev) {
    lastReadPostBySwarm.value = { ...lastReadPostBySwarm.value, [sid]: seq };
  }
}

export async function refreshSwarmList(): Promise<SwarmSummary[]> {
  if (!currentTransport) return [];
  const list = await currentTransport.listSwarms();
  swarms.value = list;
  return list;
}

export async function selectSwarm(swarmId: SwarmId, updateUrl = true): Promise<void> {
  if (!currentTransport) return;
  if (unsubscribeStream) {
    unsubscribeStream();
    unsubscribeStream = null;
  }

  replayController.pause();
  checkpointCache.clear();
  activeSwarmId.value = swarmId;
  mode.value = 'live';
  replaySeq.value = 0;
  selectedTaskId.value = null;
  selectedNodeName.value = null;
  selectedEdgeId.value = null;
  highlightedPostSeq.value = null;
  boardFilter.value = { ...DEFAULT_FILTER };
  errorMessage.value = null;
  v2Bundle.value = null;
  v2Error.value = null;
  loading.value = true;

  if (updateUrl && currentTransport.surface === 'web' && typeof window !== 'undefined') {
    const desired = `/swarm/${encodeURIComponent(swarmId)}`;
    if (window.location.pathname !== desired) {
      window.history.pushState({ swarmId }, '', desired + window.location.search);
    }
  }

  try {
    const snap = await currentTransport.getSnapshot(swarmId);
    latestSnapshot.value = snap;
    const normalized = normalizeEvents(snap.events ?? []);
    events.value = normalized;
    const maxSeq = Math.max(
      snap.latest_event_seq ?? 0,
      normalized.length > 0 ? normalized[normalized.length - 1].event_seq : 0,
    );
    replaySeq.value = maxSeq;

    if (lastReadPostBySwarm.value[swarmId] === undefined) {
      const latestPost =
        snap.posts.length > 0 ? Math.max(...snap.posts.map((p) => p.post_seq)) : 0;
      lastReadPostBySwarm.value = { ...lastReadPostBySwarm.value, [swarmId]: latestPost };
    }

    loading.value = false;
    if (currentTransport.surface === 'web') void refreshV2Bundle(swarmId);

    // Fetch full historical events in background if snapshot only included a slice
    if (currentTransport.surface === 'web' && (normalized.length === 0 || normalized[0].event_seq > 1)) {
      void currentTransport
        .getEvents(swarmId, 0)
        .then((evRes) => {
          if (activeSwarmId.value === swarmId && evRes.events.length > 0) {
            checkpointCache.clear();
            mergeIncomingEvents(evRes.events);
          }
        })
        .catch(() => {});
    }

    unsubscribeStream = currentTransport.subscribe(swarmId, maxSeq, {
      onStateChange: (state, detail) => {
        connectionState.value = state;
        connectionDetail.value = detail ?? null;
      },
      onEvents: (batch) => {
        mergeIncomingEvents(batch);
      },
      onSnapshot: (updatedSnap) => {
        latestSnapshot.value = updatedSnap;
        if (updatedSnap.events.length > 0) {
          mergeIncomingEvents(updatedSnap.events);
        }
      },
      onSnapshotRefreshRequired: () => {
        void selectSwarm(swarmId, false);
      },
      onSwarmHint: (hintId) => {
        if (hintId && hintId !== activeSwarmId.value) {
          void selectSwarm(hintId, false);
        }
      },
      onError: (err) => {
        errorMessage.value = err.message;
      },
    });
  } catch (err) {
    loading.value = false;
    errorMessage.value = err instanceof Error ? err.message : String(err);
  }
}

export async function bootstrapTransport(transport: SwarmTransport): Promise<void> {
  currentTransport = transport;
  applyThemePreference(themePreference.value, false);
  loading.value = true;
  errorMessage.value = null;

  try {
    const list = await transport.listSwarms();
    swarms.value = list;

    const urlSwarmId = transport.surface === 'web' ? parseSwarmIdFromPathname() : null;
    if (urlSwarmId) {
      await selectSwarm(urlSwarmId, false);
      return;
    }

    if (list.length > 0) {
      const preferred =
        list.find((s) => s.swarm.status === 'active') ??
        [...list].sort((a, b) => b.swarm.updated_at.localeCompare(a.swarm.updated_at))[0];
      await selectSwarm(preferred.swarm.swarm_id, transport.surface === 'web');
    } else {
      loading.value = false;
      connectionState.value = 'connected';
    }
  } catch (err) {
    loading.value = false;
    connectionState.value = 'disconnected';
    errorMessage.value = err instanceof Error ? err.message : String(err);
  }
}

export async function refreshSwarmSnapshot(): Promise<void> {
  const sid = activeSwarmId.value;
  const transport = currentTransport;
  if (!sid || !transport || loading.value) return;

  loading.value = true;
  errorMessage.value = null;
  try {
    const snap = await transport.getSnapshot(sid);
    if (activeSwarmId.value === sid && currentTransport === transport) {
      latestSnapshot.value = snap;
      mergeIncomingEvents(snap.events);
    }
  } catch (err) {
    if (activeSwarmId.value === sid) {
      errorMessage.value = err instanceof Error ? err.message : String(err);
    }
  } finally {
    if (activeSwarmId.value === sid) loading.value = false;
  }
}

export async function sendControlAction(action: ControlAction): Promise<void> {
  const sid = activeSwarmId.value;
  if (!sid || !currentTransport) return;
  controlBusy.value = true;
  errorMessage.value = null;
  try {
    await currentTransport.sendControl(sid, action);
    // Refresh snapshot on MCP App or as immediate reconciliation
    if (currentTransport.surface === 'mcp-app') {
      const snap = await currentTransport.getSnapshot(sid);
      latestSnapshot.value = snap;
    }
    void refreshSwarmList().catch(() => {});
  } catch (err) {
    errorMessage.value = err instanceof Error ? err.message : String(err);
    throw err;
  } finally {
    controlBusy.value = false;
  }
}

export async function refreshV2Bundle(swarmId?: SwarmId): Promise<SwarmV2Bundle | null> {
  const sid = swarmId ?? activeSwarmId.value;
  if (!sid || !currentTransport) return null;
  v2Loading.value = true;
  v2Error.value = null;
  try {
    const bundle = await currentTransport.getV2Bundle(sid);
    if (activeSwarmId.value === sid) {
      v2Bundle.value = bundle;
    }
    return bundle;
  } catch (err) {
    if (activeSwarmId.value === sid) {
      v2Error.value = err instanceof Error ? err.message : String(err);
    }
    return null;
  } finally {
    if (activeSwarmId.value === sid) {
      v2Loading.value = false;
    }
  }
}

export async function approveStageGate(gateId: string, notes?: string): Promise<void> {
  const sid = activeSwarmId.value;
  if (!sid || !currentTransport) return;
  approvingGateId.value = gateId;
  v2Error.value = null;
  try {
    await currentTransport.approveStageGate(sid, gateId, notes);
    await refreshV2Bundle(sid);
  } catch (err) {
    v2Error.value = err instanceof Error ? err.message : String(err);
    throw err;
  } finally {
    if (approvingGateId.value === gateId) {
      approvingGateId.value = null;
    }
  }
}

export async function searchMemory(
  query: string,
  opts?: MemorySearchOptions,
): Promise<MemoryEntry[]> {
  if (!currentTransport) return [];
  return currentTransport.searchMemory(query, opts);
}

export async function searchSkills(query: string): Promise<SkillCatalogEntry[]> {
  if (!currentTransport) return [];
  return currentTransport.searchSkills(query);
}

export async function listQuotas(): Promise<ProviderQuota[]> {
  if (!currentTransport) return [];
  return currentTransport.listQuotas();
}

export async function getSystemResources(): Promise<SystemResources | null> {
  if (!currentTransport) return null;
  return currentTransport.getSystemResources();
}

export function getArtifactFileUrl(artifactId: string): string {
  if (currentTransport?.getArtifactFileUrl) {
    return currentTransport.getArtifactFileUrl(artifactId);
  }
  return `/api/v1/artifacts/${encodeURIComponent(artifactId)}/file`;
}

export async function openExternalLink(url: string): Promise<void> {
  if (!currentTransport) return;
  await currentTransport.openExternalLink(url);
}

export function notifyHostSize(heightPx: number): void {
  currentTransport?.notifySizeChanged?.(heightPx);
}

export function disposeStore(): void {
  replayController.dispose();
  v2Bundle.value = null;
  v2Loading.value = false;
  v2Error.value = null;
  approvingGateId.value = null;
  if (unsubscribeStream) {
    unsubscribeStream();
    unsubscribeStream = null;
  }
  if (currentTransport) {
    currentTransport.dispose();
    currentTransport = null;
  }
}

export function jumpToBoard(patch: Partial<BoardFilterState>, postSeq?: PostSeq): void {
  boardFilter.value = { ...DEFAULT_FILTER, ...patch };
  highlightedPostSeq.value = postSeq ?? null;
  if (postSeq) boardFollow.value = false;
  activeTab.value = 'board';
}

export function focusMemberOnGraph(name: MemberName): void {
  selectedEdgeId.value = null;
  selectedNodeName.value = name;
  activeTab.value = 'graph';
}

export function jumpToMembersFilter(group: MemberFilterGroup): void {
  memberFilterGroup.value = group;
  activeTab.value = 'members';
}

export function jumpToTaskOverview(taskId: TaskId): void {
  selectedTaskId.value = taskId;
  activeTab.value = 'overview';
}

export function updateBoardFilter(patch: Partial<BoardFilterState>): void {
  boardFilter.value = { ...boardFilter.value, ...patch };
}

export function clearBoardFilter(): void {
  boardFilter.value = { ...DEFAULT_FILTER };
  highlightedPostSeq.value = null;
}
