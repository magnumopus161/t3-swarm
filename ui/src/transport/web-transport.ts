import type {
  ApproveStageGateRequest,
  ApproveStageGateResponse,
  ControlAction,
  ControlRequestBody,
  ControlResponse,
  EventsResponse,
  ListSwarmsResponse,
  MemorySearchOptions,
  MemorySearchResponse,
  QuotasListResponse,
  SkillCatalogPage,
  SkillSearchOptions,
  SkillsSearchResponse,
  SwarmSnapshotResponse,
  SwarmSummary,
  WsClientMessage,
  WsServerMessage,
} from '../types/api';
import type {
  AgentLeaderboardEntry,
  EventEnvelope,
  EventSeq,
  MemoryEntry,
  ProviderQuota,
  SkillCatalogEntry,
  SwarmId,
  SwarmV2Bundle,
  SystemResources,
} from '../types/domain';
import { generateRequestId } from '../utils/format';
import { readTokenFromUrl } from './detect';
import type { SwarmTransport, TransportHandlers, Unsubscribe } from './interface';

const MAX_BACKOFF_MS = 15_000;
const BASE_BACKOFF_MS = 500;
const DEGRADED_AFTER_ATTEMPTS = 5;
const DEGRADED_POLL_MS = 5_000;

class HttpStatusError extends Error {
  readonly status: number;

  constructor(status: number, statusText: string, detail: string) {
    super(`HTTP ${status} ${statusText}: ${detail}`);
    this.name = 'HttpStatusError';
    this.status = status;
  }
}

function isNotSupportedStatus(err: unknown): boolean {
  return err instanceof HttpStatusError && (err.status === 404 || err.status === 501);
}

function unwrapList<T>(raw: unknown, key: string): T[] {
  if (Array.isArray(raw)) return raw as T[];
  if (raw && typeof raw === 'object') {
    const val = (raw as Record<string, unknown>)[key];
    if (Array.isArray(val)) return val as T[];
  }
  return [];
}

function readHumanApprovalToken(): string | null {
  if (typeof document === 'undefined') return null;
  const meta = document.querySelector('meta[name="t3-swarm-human-token"]');
  const val = meta?.getAttribute('content')?.trim();
  return val ? val : null;
}

function isHumanPassphraseRequired(): boolean {
  if (typeof document === 'undefined') return false;
  const meta = document.querySelector('meta[name="t3-swarm-human-passphrase-required"]');
  return meta?.getAttribute('content')?.trim() === '1';
}

export class WebTransport implements SwarmTransport {
  readonly surface = 'web' as const;
  private readonly baseUrl: string;
  private readonly token: string | null;
  private activeCleanup: (() => void) | null = null;
  private disposed = false;

  constructor(options?: { baseUrl?: string; token?: string | null }) {
    this.baseUrl = options?.baseUrl ?? '';
    this.token = options?.token !== undefined ? options.token : readTokenFromUrl();
  }

  private headers(json = false): HeadersInit {
    const h: Record<string, string> = {};
    if (json) h['Content-Type'] = 'application/json';
    if (this.token) h['Authorization'] = `Bearer ${this.token}`;
    return h;
  }

  private async fetchJson<T>(path: string, init?: RequestInit): Promise<T> {
    const res = await fetch(`${this.baseUrl}${path}`, {
      ...init,
      credentials: 'same-origin',
      headers: {
        ...this.headers(Boolean(init?.body)),
        ...(init?.headers ?? {}),
      },
    });
    if (!res.ok) {
      const text = await res.text().catch(() => '');
      let detail = text || path;
      if (text) {
        try {
          const parsed = JSON.parse(text) as { error?: { message?: unknown } };
          if (typeof parsed?.error?.message === 'string' && parsed.error.message.trim()) {
            detail = parsed.error.message.trim();
          }
        } catch {
          // Keep raw text when response is not JSON.
        }
      }
      const retryAfter = res.status === 429 ? res.headers.get('Retry-After')?.trim() : null;
      if (retryAfter && !detail.toLowerCase().includes('retry')) {
        detail = `${detail} (retry in ${retryAfter}s)`;
      }
      throw new HttpStatusError(res.status, res.statusText, detail);
    }
    return (await res.json()) as T;
  }

  async listSwarms(): Promise<SwarmSummary[]> {
    const data = await this.fetchJson<ListSwarmsResponse>('/api/v1/swarms');
    return Array.isArray(data.swarms) ? data.swarms : [];
  }

  async getSnapshot(swarmId: SwarmId): Promise<SwarmSnapshotResponse> {
    return this.fetchJson<SwarmSnapshotResponse>(
      `/api/v1/swarms/${encodeURIComponent(swarmId)}/snapshot`,
    );
  }

  async getEvents(swarmId: SwarmId, sinceSeq: EventSeq): Promise<EventsResponse> {
    return this.fetchJson<EventsResponse>(
      `/api/v1/swarms/${encodeURIComponent(swarmId)}/events?since_seq=${Math.max(0, Math.floor(sinceSeq))}`,
    );
  }

  async sendControl(
    swarmId: SwarmId,
    action: ControlAction,
    clientRequestId?: string,
  ): Promise<ControlResponse> {
    const body: ControlRequestBody = {
      client_request_id: clientRequestId ?? generateRequestId('ctrl'),
      action,
    };
    return this.fetchJson<ControlResponse>(
      `/api/v1/swarms/${encodeURIComponent(swarmId)}/control`,
      {
        method: 'POST',
        body: JSON.stringify(body),
      },
    );
  }

  getArtifactFileUrl(artifactId: string): string {
    const base = `${this.baseUrl}/api/v1/artifacts/${encodeURIComponent(artifactId)}/file`;
    if (this.token) {
      return `${base}?token=${encodeURIComponent(this.token)}`;
    }
    return base;
  }

  async getV2Bundle(swarmId: SwarmId): Promise<SwarmV2Bundle | null> {
    try {
      return await this.fetchJson<SwarmV2Bundle>(
        `/api/v1/swarms/${encodeURIComponent(swarmId)}/v2`,
      );
    } catch (err) {
      if (isNotSupportedStatus(err)) return null;
      throw err;
    }
  }

  async approveStageGate(
    swarmId: SwarmId,
    gateId: string,
    notes?: string,
  ): Promise<ApproveStageGateResponse> {
    const trimmedNotes = notes?.trim();
    const payload: ApproveStageGateRequest = {
      status: 'passed',
      ...(trimmedNotes ? { notes: trimmedNotes } : {}),
    };
    const passphraseRequired = isHumanPassphraseRequired();
    let passphrase: string | null = null;
    if (passphraseRequired) {
      passphrase =
        typeof window !== 'undefined' && typeof window.prompt === 'function'
          ? window.prompt('Enter human approval passphrase to unlock this gate:')
          : null;
      if (!passphrase || !passphrase.trim()) {
        throw new Error('Human gate approval cancelled: passphrase is required.');
      }
      const trimmedPassphrase = passphrase.trim();
      if (!/^[\x20-\x7e]+$/.test(trimmedPassphrase)) {
        throw new Error('Human approval passphrase must contain only printable ASCII characters.');
      }
      passphrase = trimmedPassphrase;
    }
    const humanToken = passphraseRequired ? null : readHumanApprovalToken();
    try {
      return await this.fetchJson<ApproveStageGateResponse>(
        `/api/v1/swarms/${encodeURIComponent(swarmId)}/gates/${encodeURIComponent(gateId)}/approve`,
        {
          method: 'POST',
          headers: {
            'Content-Type': 'application/json',
            'X-T3-Swarm-Human': '1',
            ...(passphrase ? { 'X-T3-Swarm-Human-Passphrase': passphrase } : {}),
            ...(humanToken ? { 'X-T3-Swarm-Human-Token': humanToken } : {}),
          },
          body: JSON.stringify(payload),
        },
      );
    } catch (err) {
      if (isNotSupportedStatus(err) && err instanceof HttpStatusError) {
        throw new Error(`Stage gate approval is not supported by this daemon (HTTP ${err.status}).`);
      }
      throw err;
    }
  }

  async searchMemory(query: string, opts?: MemorySearchOptions): Promise<MemoryEntry[]> {
    const params = new URLSearchParams();
    params.set('q', query.trim());
    if (opts?.repo_scope) params.set('repo_scope', opts.repo_scope);
    if (opts?.tier) params.set('tier', opts.tier);
    if (opts?.limit !== undefined) params.set('limit', String(opts.limit));
    try {
      const data = await this.fetchJson<MemorySearchResponse>(
        `/api/v1/memory/search?${params.toString()}`,
      );
      return unwrapList<MemoryEntry>(data, 'memories');
    } catch (err) {
      if (isNotSupportedStatus(err)) return [];
      throw err;
    }
  }

  async searchSkills(query: string): Promise<SkillCatalogEntry[]> {
    const page = await this.searchSkillsPage(query);
    return page.skills;
  }

  async searchSkillsPage(query: string, opts?: SkillSearchOptions): Promise<SkillCatalogPage> {
    const params = new URLSearchParams();
    const trimmed = query.trim();
    if (trimmed) params.set('q', trimmed);
    if (opts?.domain) params.set('domain', opts.domain);
    if (opts?.limit !== undefined) params.set('limit', String(opts.limit));
    if (opts?.offset !== undefined && opts.offset > 0) params.set('offset', String(opts.offset));
    const qs = params.toString();
    const path = qs ? `/api/v1/skills?${qs}` : '/api/v1/skills';
    try {
      const data = await this.fetchJson<SkillsSearchResponse>(path);
      const skills = unwrapList<SkillCatalogEntry>(data, 'skills');
      const nextOffset =
        !Array.isArray(data) && typeof data?.next_offset === 'number'
          ? data.next_offset
          : null;
      return { skills, next_offset: nextOffset };
    } catch (err) {
      if (isNotSupportedStatus(err)) return { skills: [], next_offset: null };
      throw err;
    }
  }

  async listQuotas(): Promise<ProviderQuota[]> {
    try {
      const data = await this.fetchJson<QuotasListResponse>('/api/v1/quotas');
      return unwrapList<ProviderQuota>(data, 'quotas');
    } catch (err) {
      if (isNotSupportedStatus(err)) return [];
      throw err;
    }
  }

  async getSystemResources(): Promise<SystemResources | null> {
    try {
      return await this.fetchJson<SystemResources>('/api/v1/system/resources');
    } catch (err) {
      if (isNotSupportedStatus(err)) return null;
      throw err;
    }
  }

  async getLeaderboard(domain?: string): Promise<AgentLeaderboardEntry[]> {
    const q = domain?.trim() ? `?domain=${encodeURIComponent(domain.trim())}` : '';
    try {
      const data = await this.fetchJson<{ entries?: AgentLeaderboardEntry[] }>(`/api/v1/scoring/leaderboard${q}`);
      return Array.isArray(data?.entries) ? data.entries : [];
    } catch (err) {
      if (isNotSupportedStatus(err)) return [];
      throw err;
    }
  }

  subscribe(swarmId: SwarmId, sinceSeq: EventSeq, handlers: TransportHandlers): Unsubscribe {
    if (this.activeCleanup) {
      this.activeCleanup();
      this.activeCleanup = null;
    }

    let closed = false;
    let lastAppliedSeq = Math.max(0, sinceSeq);
    let reconnectAttempt = 0;
    let socket: WebSocket | null = null;
    let reconnectTimer: ReturnType<typeof setTimeout> | null = null;
    let pollTimer: ReturnType<typeof setInterval> | null = null;
    let catchingUp = false;
    const gapBuffer = new Map<EventSeq, EventEnvelope>();

    const stopTimers = () => {
      if (reconnectTimer !== null) {
        clearTimeout(reconnectTimer);
        reconnectTimer = null;
      }
      if (pollTimer !== null) {
        clearInterval(pollTimer);
        pollTimer = null;
      }
    };

    const flushInOrder = (incoming: EventEnvelope[]) => {
      const fresh: EventEnvelope[] = [];
      for (const ev of incoming) {
        if (ev.event_seq <= lastAppliedSeq) continue;
        gapBuffer.set(ev.event_seq, ev);
      }
      while (gapBuffer.has(lastAppliedSeq + 1)) {
        const next = gapBuffer.get(lastAppliedSeq + 1)!;
        gapBuffer.delete(lastAppliedSeq + 1);
        lastAppliedSeq = next.event_seq;
        fresh.push(next);
      }
      if (fresh.length > 0) {
        handlers.onEvents(fresh);
      }
    };

    const runCatchUp = async () => {
      if (catchingUp || closed) return;
      catchingUp = true;
      handlers.onStateChange('catching_up');
      try {
        const res = await this.getEvents(swarmId, lastAppliedSeq);
        if (closed) return;
        const sorted = [...res.events].sort((a, b) => a.event_seq - b.event_seq);
        const appliedBatch: EventEnvelope[] = [];
        for (const ev of sorted) {
          if (ev.event_seq <= lastAppliedSeq) continue;
          gapBuffer.delete(ev.event_seq);
          lastAppliedSeq = ev.event_seq;
          appliedBatch.push(ev);
        }
        if (appliedBatch.length > 0) {
          handlers.onEvents(appliedBatch);
        }
        // Drain any consecutive buffered events that arrived during catch-up
        flushInOrder([]);
        if (gapBuffer.size === 0) {
          handlers.onStateChange(
            socket && socket.readyState === WebSocket.OPEN ? 'connected' : 'degraded_polling',
          );
        }
      } catch (err) {
        if (!closed) {
          handlers.onError(err instanceof Error ? err : new Error(String(err)));
        }
      } finally {
        catchingUp = false;
      }
    };

    const startDegradedPolling = () => {
      if (pollTimer !== null || closed) return;
      handlers.onStateChange('degraded_polling');
      pollTimer = setInterval(() => {
        if (!closed) {
          void runCatchUp();
        }
      }, DEGRADED_POLL_MS);
    };

    const stopDegradedPolling = () => {
      if (pollTimer !== null) {
        clearInterval(pollTimer);
        pollTimer = null;
      }
    };

    const buildWsUrl = () => {
      const origin = this.baseUrl || (typeof window !== 'undefined' ? window.location.origin : '');
      const wsOrigin = origin.replace(/^http/i, 'ws');
      const params = new URLSearchParams({ since_seq: String(lastAppliedSeq) });
      if (this.token) params.set('token', this.token);
      return `${wsOrigin}/api/v1/swarms/${encodeURIComponent(swarmId)}/ws?${params.toString()}`;
    };

    const scheduleReconnect = () => {
      if (closed || reconnectTimer !== null) return;
      const exp = Math.min(MAX_BACKOFF_MS, BASE_BACKOFF_MS * Math.pow(2, reconnectAttempt));
      const jitter = 0.8 + Math.random() * 0.4;
      const delay = Math.round(exp * jitter);
      reconnectAttempt += 1;
      if (reconnectAttempt >= DEGRADED_AFTER_ATTEMPTS) {
        startDegradedPolling();
      } else {
        handlers.onStateChange('reconnecting', `retry in ${Math.round(delay / 1000)}s`);
      }
      reconnectTimer = setTimeout(() => {
        reconnectTimer = null;
        connect();
      }, delay);
    };

    const connect = () => {
      if (closed || this.disposed || typeof WebSocket === 'undefined') return;
      if (socket && (socket.readyState === WebSocket.OPEN || socket.readyState === WebSocket.CONNECTING)) {
        return;
      }
      handlers.onStateChange(reconnectAttempt === 0 ? 'connecting' : 'reconnecting');
      let ws: WebSocket;
      try {
        ws = new WebSocket(buildWsUrl());
      } catch (err) {
        handlers.onError(err instanceof Error ? err : new Error(String(err)));
        scheduleReconnect();
        return;
      }
      socket = ws;

      ws.addEventListener('open', () => {
        if (closed) {
          ws.close();
          return;
        }
        reconnectAttempt = 0;
        stopDegradedPolling();
        handlers.onStateChange('connected');
      });

      ws.addEventListener('message', (evt) => {
        if (closed || typeof evt.data !== 'string') return;
        let msg: WsServerMessage;
        try {
          msg = JSON.parse(evt.data) as WsServerMessage;
        } catch {
          return;
        }
        if (msg.type === 'ping') {
          const reply: WsClientMessage = { type: 'pong' };
          if (ws.readyState === WebSocket.OPEN) {
            ws.send(JSON.stringify(reply));
          }
          return;
        }
        if (msg.type === 'event' && msg.event) {
          reconnectAttempt = 0;
          const seq = msg.event.event_seq;
          if (seq <= lastAppliedSeq) return;
          if (seq === lastAppliedSeq + 1) {
            flushInOrder([msg.event]);
          } else {
            gapBuffer.set(seq, msg.event);
            void runCatchUp();
          }
        }
      });

      ws.addEventListener('close', () => {
        if (socket === ws) socket = null;
        if (!closed) {
          scheduleReconnect();
        }
      });

      ws.addEventListener('error', () => {
        // Error is followed by close; reconnect is handled there.
      });
    };

    const handleOnline = () => {
      if (closed) return;
      if (reconnectTimer !== null) {
        clearTimeout(reconnectTimer);
        reconnectTimer = null;
      }
      reconnectAttempt = 0;
      connect();
      void runCatchUp();
    };

    const handleVisibility = () => {
      if (closed || document.visibilityState !== 'visible') return;
      if (!socket || socket.readyState !== WebSocket.OPEN) {
        handleOnline();
      }
    };

    if (typeof window !== 'undefined') {
      window.addEventListener('online', handleOnline);
      document.addEventListener('visibilitychange', handleVisibility);
    }

    connect();

    const cleanup = () => {
      if (closed) return;
      closed = true;
      stopTimers();
      if (typeof window !== 'undefined') {
        window.removeEventListener('online', handleOnline);
        document.removeEventListener('visibilitychange', handleVisibility);
      }
      if (socket) {
        socket.close();
        socket = null;
      }
      handlers.onStateChange('disconnected');
    };

    this.activeCleanup = cleanup;
    return cleanup;
  }

  async openExternalLink(url: string): Promise<void> {
    if (typeof window !== 'undefined') {
      try {
        const parsed = new URL(url, window.location.href);
        if (parsed.protocol === 'http:' || parsed.protocol === 'https:') {
          window.open(parsed.toString(), '_blank', 'noopener,noreferrer');
        }
      } catch {
        // Ignore malformed or disallowed URL schemes
      }
    }
  }

  dispose(): void {
    this.disposed = true;
    if (this.activeCleanup) {
      this.activeCleanup();
      this.activeCleanup = null;
    }
  }
}
