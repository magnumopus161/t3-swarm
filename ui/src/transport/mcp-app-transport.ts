import type {
  ApproveStageGateResponse,
  ControlAction,
  ControlResponse,
  EventsResponse,
  MemorySearchOptions,
  SwarmSnapshotResponse,
  SwarmSummary,
} from '../types/api';
import type {
  BoardPost,
  EventEnvelope,
  EventSeq,
  Member,
  MemoryEntry,
  ProviderQuota,
  SkillCatalogEntry,
  Swarm,
  SwarmId,
  SwarmStats,
  SwarmV2Bundle,
  SystemResources,
  Task,
  TaskDependency,
} from '../types/domain';
import type {
  JsonRpcMessage,
  JsonRpcNotification,
  JsonRpcRequest,
  McpHostContext,
  McpInitializeResult,
  McpToolCallResult,
} from '../types/mcp-app';
import { applyHostContextTheme } from '../utils/theme';
import type { SwarmTransport, TransportHandlers, Unsubscribe } from './interface';

const PROTOCOL_VERSION = '2025-11-01';
const REQUEST_TIMEOUT_MS = 8_000;
const ACTIVE_POLL_MS = 2_000;
const IDLE_POLL_MS = 10_000;
const MAX_CONSECUTIVE_FAILURES = 3;

interface PendingRequest {
  resolve(value: unknown): void;
  reject(err: Error): void;
  timer: ReturnType<typeof setTimeout>;
}

function parseToolPayload(result: unknown): unknown {
  if (!result || typeof result !== 'object') return result;
  const r = result as McpToolCallResult;
  if (r.isError) {
    const errText = r.content?.find((c) => c.type === 'text')?.text ?? 'MCP tool call failed';
    throw new Error(errText);
  }
  if (r.structuredContent !== undefined) {
    return r.structuredContent;
  }
  const textBlocks = r.content?.filter(
    (c): c is { type: 'text'; text: string } => c.type === 'text' && typeof c.text === 'string',
  ) ?? [];
  for (let i = textBlocks.length - 1; i >= 0; i--) {
    const trimmed = textBlocks[i].text.trim();
    if (trimmed.startsWith('{') || trimmed.startsWith('[')) {
      try {
        return JSON.parse(trimmed);
      } catch {
        // Continue scanning earlier text blocks.
      }
    }
  }
  if (textBlocks.length > 0) {
    try {
      return JSON.parse(textBlocks[0].text);
    } catch {
      return { ok: true, message: textBlocks[0].text };
    }
  }
  return result;
}

/**
 * SEP-1865 sandbox-safe MCP App transport.
 * Strictly communicates only via window.postMessage JSON-RPC 2.0.
 * Never calls fetch(), XMLHttpRequest, or WebSocket().
 */
export class McpAppTransport implements SwarmTransport {
  readonly surface = 'mcp-app' as const;
  private nextId = 1;
  private pending = new Map<number | string, PendingRequest>();
  private hostOrigin: string | null = null;
  private initPromise: Promise<void> | null = null;
  private initialized = false;
  private disposed = false;
  private activeHandlers: TransportHandlers | null = null;
  private activeCleanup: (() => void) | null = null;
  private lastSizeSent = 0;
  private sizeTimer: ReturnType<typeof setTimeout> | null = null;

  private readonly onMessage = (event: MessageEvent) => {
    if (this.disposed) return;
    if (event.source !== window.parent) return;
    if (this.hostOrigin && this.hostOrigin !== 'null' && event.origin && event.origin !== this.hostOrigin) {
      return;
    }
    const data = event.data as JsonRpcMessage | undefined;
    if (!data || typeof data !== 'object' || data.jsonrpc !== '2.0') return;

    if (!this.hostOrigin && event.origin) {
      this.hostOrigin = event.origin;
    }

    // Response to one of our outgoing requests
    if ('id' in data && data.id !== undefined && !('method' in data)) {
      const pending = this.pending.get(data.id);
      if (!pending) return;
      this.pending.delete(data.id);
      clearTimeout(pending.timer);
      if ('error' in data) {
        pending.reject(new Error(`RPC ${data.error.code}: ${data.error.message}`));
      } else {
        pending.resolve(data.result);
      }
      return;
    }

    // Notification from host
    if ('method' in data && !('id' in data)) {
      this.handleNotification(data as JsonRpcNotification);
    }
  };

  constructor() {
    if (typeof window !== 'undefined') {
      window.addEventListener('message', this.onMessage);
    }
  }

  private postToHost(msg: JsonRpcRequest | JsonRpcNotification): void {
    if (typeof window === 'undefined' || !window.parent) return;
    const targetOrigin = this.hostOrigin && this.hostOrigin !== 'null' ? this.hostOrigin : '*';
    window.parent.postMessage(msg, targetOrigin);
  }

  private sendRequest<T>(method: string, params?: Record<string, unknown>): Promise<T> {
    if (this.disposed) {
      return Promise.reject(new Error('McpAppTransport disposed'));
    }
    const id = this.nextId++;
    return new Promise<T>((resolve, reject) => {
      const timer = setTimeout(() => {
        this.pending.delete(id);
        reject(new Error(`MCP App RPC timeout for ${method}`));
      }, REQUEST_TIMEOUT_MS);

      this.pending.set(id, {
        resolve: (val) => resolve(val as T),
        reject,
        timer,
      });

      this.postToHost({
        jsonrpc: '2.0',
        id,
        method,
        ...(params ? { params } : {}),
      });
    });
  }

  private ensureInitialized(): Promise<void> {
    if (this.initialized) return Promise.resolve();
    if (this.initPromise) return this.initPromise;

    this.initPromise = this.sendRequest<McpInitializeResult>('ui/initialize', {
      protocolVersion: PROTOCOL_VERSION,
      appInfo: { name: 't3-swarm-dashboard', version: '1.0.0' },
      capabilities: {},
    })
      .then((res) => {
        this.initialized = true;
        if (res?.hostContext) {
          applyHostContextTheme(res.hostContext);
          this.activeHandlers?.onHostContextChange?.(res.hostContext);
        }
        this.postToHost({
          jsonrpc: '2.0',
          method: 'ui/notifications/initialized',
        });
      })
      .catch((err) => {
        this.initPromise = null;
        throw err;
      });

    return this.initPromise;
  }

  private handleNotification(note: JsonRpcNotification): void {
    const params = note.params ?? {};
    if (note.method === 'ui/notifications/host-context-changed') {
      const ctx = params as McpHostContext;
      applyHostContextTheme(ctx);
      this.activeHandlers?.onHostContextChange?.(ctx);
      return;
    }
    if (note.method === 'ui/notifications/tool-input') {
      const swarmId = typeof params.swarm_id === 'string' ? params.swarm_id : undefined;
      if (swarmId) this.activeHandlers?.onSwarmHint?.(swarmId);
      return;
    }
    if (note.method === 'ui/notifications/tool-result') {
      const parsed = parseToolPayload(params);
      if (parsed && typeof parsed === 'object') {
        const obj = parsed as Record<string, unknown>;
        if (obj.swarm && typeof obj.swarm === 'object') {
          const snap = this.normalizeSnapshot(obj);
          if (snap) {
            this.activeHandlers?.onSwarmHint?.(snap.swarm.swarm_id);
            this.activeHandlers?.onSnapshot?.(snap);
          }
        }
      }
    }
  }

  private async callTool(name: string, args: Record<string, unknown>): Promise<unknown> {
    await this.ensureInitialized();
    const res = await this.sendRequest<McpToolCallResult>('tools/call', {
      name,
      arguments: args,
    });
    return parseToolPayload(res);
  }

  private normalizeSnapshot(raw: Record<string, unknown>): SwarmSnapshotResponse | null {
    const swarm = raw.swarm as Swarm | undefined;
    if (!swarm || !swarm.swarm_id) return null;
    const stats = (raw.stats ?? {
      members_total: 0,
      members_active: 0,
      members_waiting: 0,
      members_paused_quota: 0,
      members_killed: 0,
      pending_approvals_total: 0,
      posts_total: 0,
      tasks_total: 0,
      tasks_done: 0,
      tasks_in_progress: 0,
      tasks_in_review: 0,
      tasks_blocked: 0,
      tasks_pending: 0,
      latest_post_seq: 0,
      latest_event_seq: 0,
      bounce_alerts: 0,
    }) as SwarmStats;

    return {
      swarm,
      stats,
      members: Array.isArray(raw.members) ? (raw.members as Member[]) : [],
      posts: Array.isArray(raw.posts)
        ? (raw.posts as BoardPost[])
        : Array.isArray(raw.recent_posts)
          ? (raw.recent_posts as BoardPost[])
          : [],
      tasks: Array.isArray(raw.tasks) ? (raw.tasks as Task[]) : [],
      task_dependencies: Array.isArray(raw.task_dependencies)
        ? (raw.task_dependencies as TaskDependency[])
        : Array.isArray(raw.dependencies)
          ? (raw.dependencies as TaskDependency[])
          : [],
      events: Array.isArray(raw.events) ? (raw.events as EventEnvelope[]) : [],
      latest_event_seq:
        typeof raw.latest_event_seq === 'number'
          ? raw.latest_event_seq
          : stats.latest_event_seq ?? 0,
    };
  }

  async listSwarms(): Promise<SwarmSummary[]> {
    const payload = await this.callTool('swarm_list', {});
    if (Array.isArray(payload)) {
      return payload as SwarmSummary[];
    }
    if (payload && typeof payload === 'object') {
      const obj = payload as Record<string, unknown>;
      if (Array.isArray(obj.swarms)) return obj.swarms as SwarmSummary[];
    }
    return [];
  }

  async getSnapshot(swarmId: SwarmId): Promise<SwarmSnapshotResponse> {
    const [getRes, boardRes, taskRes] = await Promise.all([
      this.callTool('swarm_get', { swarm_id: swarmId }),
      this.callTool('swarm_board_read', { swarm_id: swarmId, since_seq: 0, limit: 200 }).catch(
        () => null,
      ),
      this.callTool('swarm_task_list', { swarm_id: swarmId }).catch(() => null),
    ]);

    const raw = (getRes && typeof getRes === 'object' ? getRes : {}) as Record<string, unknown>;
    const snap = this.normalizeSnapshot(raw);
    if (!snap) {
      throw new Error(`Invalid swarm_get response for ${swarmId}`);
    }

    if (boardRes && typeof boardRes === 'object') {
      const b = boardRes as Record<string, unknown>;
      if (Array.isArray(b.posts)) snap.posts = b.posts as BoardPost[];
    }
    if (taskRes && typeof taskRes === 'object') {
      const t = taskRes as Record<string, unknown>;
      if (Array.isArray(t.tasks)) snap.tasks = t.tasks as Task[];
      if (Array.isArray(t.task_dependencies)) {
        snap.task_dependencies = t.task_dependencies as TaskDependency[];
      } else if (Array.isArray(t.dependencies)) {
        snap.task_dependencies = t.dependencies as TaskDependency[];
      }
    }
    return snap;
  }

  async getEvents(swarmId: SwarmId, sinceSeq: EventSeq): Promise<EventsResponse> {
    const payload = await this.callTool('swarm_get', {
      swarm_id: swarmId,
      include_events: true,
      since_seq: sinceSeq,
    });
    const obj = (payload && typeof payload === 'object' ? payload : {}) as Record<string, unknown>;
    const events = Array.isArray(obj.events) ? (obj.events as EventEnvelope[]) : [];
    const latest =
      typeof obj.latest_event_seq === 'number' ? obj.latest_event_seq : sinceSeq;
    return {
      swarm_id: swarmId,
      since_seq: sinceSeq,
      latest_event_seq: latest,
      events: events.filter((e) => e.event_seq > sinceSeq),
    };
  }

  async sendControl(
    swarmId: SwarmId,
    action: ControlAction,
    clientRequestId?: string,
  ): Promise<ControlResponse> {
    const args: Record<string, unknown> = {
      swarm_id: swarmId,
      action,
      ...(clientRequestId ? { client_request_id: clientRequestId } : {}),
    };
    const payload = await this.callTool('swarm_control', args);
    if (payload && typeof payload === 'object') {
      return { ok: true, ...(payload as Record<string, unknown>) };
    }
    return { ok: true };
  }

  async getV2Bundle(swarmId: SwarmId): Promise<SwarmV2Bundle | null> {
    try {
      const [telemetry, critiquesRes, checkpointsRes, gatesRes, quotasRes] = await Promise.all([
        this.callTool('swarm_telemetry', { swarm_id: swarmId }),
        this.callTool('swarm_critique', { swarm_id: swarmId, action: 'list' }).catch(() => null),
        this.callTool('swarm_checkpoint', { swarm_id: swarmId, action: 'list' }).catch(() => null),
        this.callTool('swarm_factory_gate', { swarm_id: swarmId, action: 'list' }).catch(() => null),
        this.callTool('swarm_quota_route', { action: 'list' }).catch(() => null),
      ]);
      if (!telemetry || typeof telemetry !== 'object' || !('total_tokens' in telemetry)) {
        return null;
      }
      const listField = <T>(raw: unknown, key: string): T[] => {
        if (Array.isArray(raw)) return raw as T[];
        if (raw && typeof raw === 'object') {
          const val = (raw as Record<string, unknown>)[key];
          if (Array.isArray(val)) return val as T[];
        }
        return [];
      };
      return {
        swarm_id: swarmId,
        telemetry: telemetry as SwarmV2Bundle['telemetry'],
        artifacts: [],
        critiques: listField(critiquesRes, 'critiques'),
        checkpoints: listField(checkpointsRes, 'checkpoints'),
        stage_gates: listField(gatesRes, 'stage_gates'),
        quotas: listField(quotasRes, 'quotas'),
        kv: [],
      };
    } catch {
      return null;
    }
  }

  async approveStageGate(
    _swarmId: SwarmId,
    _gateId: string,
    _notes?: string,
  ): Promise<ApproveStageGateResponse> {
    throw new Error('Human stage-gate approval must be completed from the Web Dashboard.');
  }

  async searchMemory(query: string, opts?: MemorySearchOptions): Promise<MemoryEntry[]> {
    try {
      const payload = await this.callTool('swarm_memory_search', {
        query: query.trim(),
        ...(opts?.repo_scope ? { repo_scope: opts.repo_scope } : {}),
        ...(opts?.tier ? { tier: opts.tier } : {}),
        ...(opts?.limit !== undefined ? { limit: opts.limit } : {}),
      });
      if (Array.isArray(payload)) return payload as MemoryEntry[];
      if (payload && typeof payload === 'object') {
        const obj = payload as Record<string, unknown>;
        if (Array.isArray(obj.memories)) return obj.memories as MemoryEntry[];
      }
      return [];
    } catch {
      return [];
    }
  }

  async searchSkills(query: string): Promise<SkillCatalogEntry[]> {
    try {
      const payload = await this.callTool('swarm_skill_search', { query: query.trim() });
      if (Array.isArray(payload)) return payload as SkillCatalogEntry[];
      if (payload && typeof payload === 'object') {
        const obj = payload as Record<string, unknown>;
        if (Array.isArray(obj.skills)) return obj.skills as SkillCatalogEntry[];
      }
      return [];
    } catch {
      return [];
    }
  }

  async listQuotas(): Promise<ProviderQuota[]> {
    try {
      const payload = await this.callTool('swarm_quota_route', { action: 'list' });
      if (Array.isArray(payload)) return payload as ProviderQuota[];
      if (payload && typeof payload === 'object') {
        const obj = payload as Record<string, unknown>;
        if (Array.isArray(obj.quotas)) return obj.quotas as ProviderQuota[];
      }
      return [];
    } catch {
      return [];
    }
  }

  async getSystemResources(): Promise<SystemResources | null> {
    return null;
  }

  subscribe(swarmId: SwarmId, _sinceSeq: EventSeq, handlers: TransportHandlers): Unsubscribe {
    if (this.activeCleanup) {
      this.activeCleanup();
      this.activeCleanup = null;
    }

    this.activeHandlers = handlers;
    let closed = false;
    let inFlight = false;
    let failures = 0;
    let timer: ReturnType<typeof setTimeout> | null = null;
    let currentStatus: Swarm['status'] = 'active';

    const scheduleNext = () => {
      if (closed || this.disposed) return;
      if (currentStatus === 'completed' || currentStatus === 'closed') return;
      if (failures >= MAX_CONSECUTIVE_FAILURES) {
        handlers.onStateChange('disconnected', 'Polling stopped after repeated errors');
        return;
      }
      const hidden = typeof document !== 'undefined' && document.visibilityState === 'hidden';
      const delay = hidden || currentStatus === 'paused' ? IDLE_POLL_MS : ACTIVE_POLL_MS;
      timer = setTimeout(() => {
        void pollOnce();
      }, delay);
    };

    const pollOnce = async () => {
      if (closed || this.disposed || inFlight) return;
      inFlight = true;
      try {
        const snap = await this.getSnapshot(swarmId);
        if (closed) return;
        failures = 0;
        currentStatus = snap.swarm.status;
        handlers.onStateChange('connected');
        handlers.onSnapshot?.(snap);
        if (snap.events.length > 0) {
          handlers.onEvents(snap.events);
        }
      } catch (err) {
        failures += 1;
        if (!closed) {
          handlers.onError(err instanceof Error ? err : new Error(String(err)));
        }
      } finally {
        inFlight = false;
        scheduleNext();
      }
    };

    handlers.onStateChange('connecting');
    void this.ensureInitialized()
      .then(() => {
        if (!closed) {
          handlers.onStateChange('connected');
          scheduleNext();
        }
      })
      .catch((err) => {
        if (!closed) {
          handlers.onStateChange('disconnected');
          handlers.onError(err instanceof Error ? err : new Error(String(err)));
        }
      });

    const cleanup = () => {
      closed = true;
      if (timer !== null) {
        clearTimeout(timer);
        timer = null;
      }
      if (this.activeHandlers === handlers) {
        this.activeHandlers = null;
      }
    };
    this.activeCleanup = cleanup;
    return cleanup;
  }

  async openExternalLink(url: string): Promise<void> {
    await this.ensureInitialized();
    await this.sendRequest('ui/open-link', { url }).catch(() => {});
  }

  notifySizeChanged(heightPx: number): void {
    const clamped = Math.max(200, Math.min(2400, Math.round(heightPx)));
    if (Math.abs(clamped - this.lastSizeSent) < 8) return;
    if (this.sizeTimer !== null) clearTimeout(this.sizeTimer);
    this.sizeTimer = setTimeout(() => {
      this.sizeTimer = null;
      this.lastSizeSent = clamped;
      if (!this.disposed && this.initialized) {
        this.postToHost({
          jsonrpc: '2.0',
          method: 'ui/notifications/size-changed',
          params: { height: clamped },
        });
      }
    }, 120);
  }

  dispose(): void {
    this.disposed = true;
    if (this.activeCleanup) {
      this.activeCleanup();
      this.activeCleanup = null;
    }
    if (this.sizeTimer !== null) {
      clearTimeout(this.sizeTimer);
      this.sizeTimer = null;
    }
    for (const req of this.pending.values()) {
      clearTimeout(req.timer);
      req.reject(new Error('McpAppTransport disposed'));
    }
    this.pending.clear();
    if (typeof window !== 'undefined') {
      window.removeEventListener('message', this.onMessage);
    }
  }
}
