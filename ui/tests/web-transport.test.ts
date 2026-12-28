import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { SwarmSnapshotResponse, SwarmSummary } from '../src/types/api';
import type { EventEnvelope } from '../src/types/domain';
import type { ConnectionState, TransportHandlers } from '../src/transport/interface';
import { WebTransport } from '../src/transport/web-transport';

const SWARM_ID = 'swm_0123456789ab';
const BASE_URL = 'http://127.0.0.1:4731';
const TOKEN = 'secret-tok';

type WsListener = (evt: Event | MessageEvent | CloseEvent) => void;

class MockWebSocket {
  static readonly CONNECTING = 0;
  static readonly OPEN = 1;
  static readonly CLOSING = 2;
  static readonly CLOSED = 3;
  static instances: MockWebSocket[] = [];

  readonly url: string;
  readyState: number = MockWebSocket.CONNECTING;
  sent: string[] = [];
  closeCalled = false;
  private listeners = new Map<string, Set<WsListener>>();

  constructor(url: string) {
    this.url = url;
    MockWebSocket.instances.push(this);
  }

  addEventListener(type: string, listener: WsListener): void {
    const set = this.listeners.get(type) ?? new Set<WsListener>();
    set.add(listener);
    this.listeners.set(type, set);
  }

  removeEventListener(type: string, listener: WsListener): void {
    this.listeners.get(type)?.delete(listener);
  }

  send(data: string): void {
    this.sent.push(data);
  }

  close(): void {
    this.closeCalled = true;
    this.readyState = MockWebSocket.CLOSED;
  }

  open(): void {
    this.readyState = MockWebSocket.OPEN;
    this.dispatch('open', new Event('open'));
  }

  receiveJson(payload: unknown): void {
    this.dispatch('message', new MessageEvent('message', { data: JSON.stringify(payload) }));
  }

  serverClose(): void {
    this.readyState = MockWebSocket.CLOSED;
    this.dispatch('close', new CloseEvent('close'));
  }

  private dispatch(type: string, event: Event | MessageEvent | CloseEvent): void {
    for (const listener of this.listeners.get(type) ?? []) {
      listener(event);
    }
  }
}

function makeEvent(seq: number): EventEnvelope {
  return {
    swarm_id: SWARM_ID,
    event_seq: seq,
    event_type: 'board.posted',
    actor_member_id: 'mem_api',
    entity_id: String(seq),
    payload: {
      post_seq: seq,
      author_label: '@api',
      kind: 'update',
      body: `event ${seq}`,
      mentions: [],
    },
    created_at: `2026-12-28T15:00:${String(seq % 60).padStart(2, '0')}Z`,
  };
}

function makeResponse(body: unknown, status = 200, statusText = 'OK'): Response {
  return new Response(JSON.stringify(body), {
    status,
    statusText,
    headers: { 'Content-Type': 'application/json' },
  });
}

function makeHandlers() {
  const states: ConnectionState[] = [];
  const receivedEvents: EventEnvelope[] = [];
  const errors: Error[] = [];
  const handlers: TransportHandlers = {
    onStateChange: vi.fn((state: ConnectionState) => {
      states.push(state);
    }),
    onEvents: vi.fn((events: EventEnvelope[]) => {
      receivedEvents.push(...events);
    }),
    onSnapshotRefreshRequired: vi.fn(),
    onError: vi.fn((err: Error) => {
      errors.push(err);
    }),
  };
  return { handlers, states, receivedEvents, errors };
}

describe('WebTransport', () => {
  const originalWebSocket = globalThis.WebSocket;
  const originalFetch = globalThis.fetch;
  let transports: WebTransport[] = [];

  beforeEach(() => {
    MockWebSocket.instances = [];
    transports = [];
    globalThis.WebSocket = MockWebSocket as unknown as typeof WebSocket;
  });

  afterEach(() => {
    for (const t of transports) t.dispose();
    transports = [];
    globalThis.WebSocket = originalWebSocket;
    globalThis.fetch = originalFetch;
    vi.restoreAllMocks();
    vi.useRealTimers();
  });

  function createTransport() {
    const t = new WebTransport({ baseUrl: BASE_URL, token: TOKEN });
    transports.push(t);
    return t;
  }

  it('loads swarm list, initial snapshot, sends control POST with auth header, and throws on HTTP error', async () => {
    const summary: SwarmSummary = {
      swarm: {
        swarm_id: SWARM_ID,
        title: 'Demo',
        goal: 'Test WebTransport',
        status: 'active',
        repo_root: null,
        base_branch: null,
        max_bounce_budget: 6,
        bounce_window_secs: 600,
        monitor_idle_secs: 180,
        auto_monitor_enabled: true,
        default_workspace_mode: 'shared',
        next_post_seq: 1,
        next_event_seq: 3,
        next_task_num: 1,
        metadata: {},
        created_at: '2026-12-28T15:00:00Z',
        updated_at: '2026-12-28T15:00:00Z',
        closed_at: null,
      },
      stats: {
        members_total: 1,
        members_active: 1,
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
        latest_event_seq: 2,
        bounce_alerts: 0,
      },
    };
    const snapshot: SwarmSnapshotResponse = {
      swarm: summary.swarm,
      stats: summary.stats,
      members: [],
      posts: [],
      tasks: [],
      task_dependencies: [],
      events: [makeEvent(1), makeEvent(2)],
      latest_event_seq: 2,
    };

    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      if (url === `${BASE_URL}/api/v1/swarms`) {
        return makeResponse({ swarms: [summary] });
      }
      if (url === `${BASE_URL}/api/v1/swarms/${SWARM_ID}/snapshot`) {
        return makeResponse(snapshot);
      }
      if (url === `${BASE_URL}/api/v1/swarms/${SWARM_ID}/control` && init?.method === 'POST') {
        return makeResponse({ ok: true, latest_event_seq: 3 });
      }
      return new Response('boom', { status: 500, statusText: 'Internal Server Error' });
    });
    globalThis.fetch = fetchMock as unknown as typeof fetch;

    const transport = createTransport();
    const list = await transport.listSwarms();
    expect(list).toEqual([summary]);

    const snap = await transport.getSnapshot(SWARM_ID);
    expect(snap).toEqual(snapshot);

    const ctrl = await transport.sendControl(
      SWARM_ID,
      { type: 'user_post', body: 'hi', kind: 'user' },
      'req_1',
    );
    expect(ctrl).toEqual({ ok: true, latest_event_seq: 3 });

    const listHeaders = fetchMock.mock.calls[0][1]?.headers as Record<string, string>;
    expect(listHeaders.Authorization).toBe(`Bearer ${TOKEN}`);

    const ctrlCall = fetchMock.mock.calls[2];
    const ctrlHeaders = ctrlCall[1]?.headers as Record<string, string>;
    expect(ctrlHeaders.Authorization).toBe(`Bearer ${TOKEN}`);
    expect(ctrlHeaders['Content-Type']).toBe('application/json');
    expect(JSON.parse(String(ctrlCall[1]?.body))).toEqual({
      client_request_id: 'req_1',
      action: { type: 'user_post', body: 'hi', kind: 'user' },
    });

    await expect(transport.getSnapshot('swm_missing')).rejects.toThrow(/HTTP 500/);
  });

  it('delivers in-order live WebSocket events', () => {
    const transport = createTransport();
    const { handlers, states, receivedEvents } = makeHandlers();

    const unsub = transport.subscribe(SWARM_ID, 2, handlers);
    expect(MockWebSocket.instances).toHaveLength(1);
    const ws = MockWebSocket.instances[0];
    expect(ws.url).toBe(
      `ws://127.0.0.1:4731/api/v1/swarms/${SWARM_ID}/ws?since_seq=2&token=${TOKEN}`,
    );
    expect(states).toEqual(['connecting']);

    ws.open();
    expect(states).toEqual(['connecting', 'connected']);

    ws.receiveJson({ type: 'event', event: makeEvent(3) });
    ws.receiveJson({ type: 'event', event: makeEvent(4) });
    expect(receivedEvents.map((e) => e.event_seq)).toEqual([3, 4]);
    expect(handlers.onEvents).toHaveBeenCalledTimes(2);

    unsub();
    expect(ws.closeCalled).toBe(true);
    expect(states[states.length - 1]).toBe('disconnected');
  });

  it('buffers out-of-order events and catches up via GET /events?since_seq=<n> without duplicates', async () => {
    let resolveCatchUp!: (res: Response) => void;
    const catchUpPromise = new Promise<Response>((resolve) => {
      resolveCatchUp = resolve;
    });
    const fetchMock = vi.fn((_input: RequestInfo | URL) => catchUpPromise);
    globalThis.fetch = fetchMock as unknown as typeof fetch;

    const transport = createTransport();
    const { handlers, states, receivedEvents } = makeHandlers();

    transport.subscribe(SWARM_ID, 2, handlers);
    const ws = MockWebSocket.instances[0];
    ws.open();

    // Gap: receive seq 5 before 3 and 4
    ws.receiveJson({ type: 'event', event: makeEvent(5) });
    // Second out-of-order event arrives while catch-up request is in flight
    ws.receiveJson({ type: 'event', event: makeEvent(6) });

    expect(states).toContain('catching_up');
    expect(fetchMock).toHaveBeenCalledTimes(1);
    expect(String(fetchMock.mock.calls[0][0])).toBe(
      `${BASE_URL}/api/v1/swarms/${SWARM_ID}/events?since_seq=2`,
    );
    expect(receivedEvents).toHaveLength(0);

    // Resolve catch-up with overlapping events (includes already-applied 2 and buffered 5)
    resolveCatchUp(
      makeResponse({
        swarm_id: SWARM_ID,
        since_seq: 2,
        latest_event_seq: 5,
        events: [makeEvent(2), makeEvent(3), makeEvent(4), makeEvent(5)],
      }),
    );
    await vi.waitFor(() => {
      expect(receivedEvents.map((e) => e.event_seq)).toEqual([3, 4, 5, 6]);
    });
    expect(states[states.length - 1]).toBe('connected');
  });

  it('deduplicates events with event_seq <= lastAppliedSeq', () => {
    const transport = createTransport();
    const { handlers, receivedEvents } = makeHandlers();

    transport.subscribe(SWARM_ID, 2, handlers);
    const ws = MockWebSocket.instances[0];
    ws.open();

    ws.receiveJson({ type: 'event', event: makeEvent(3) });
    ws.receiveJson({ type: 'event', event: makeEvent(2) });
    ws.receiveJson({ type: 'event', event: makeEvent(3) });
    ws.receiveJson({ type: 'event', event: makeEvent(1) });

    expect(receivedEvents.map((e) => e.event_seq)).toEqual([3]);
    expect(handlers.onEvents).toHaveBeenCalledTimes(1);
  });

  it('replies with { type: "pong" } when server sends { type: "ping" }', () => {
    const transport = createTransport();
    const { handlers } = makeHandlers();

    transport.subscribe(SWARM_ID, 0, handlers);
    const ws = MockWebSocket.instances[0];
    ws.open();

    ws.receiveJson({ type: 'ping', ts: '2026-12-28T15:00:00Z' });
    expect(ws.sent).toEqual([JSON.stringify({ type: 'pong' })]);
    expect(handlers.onEvents).not.toHaveBeenCalled();
  });

  it('reconnects with exponential backoff, enters degraded polling after 5 failures, resets on open, and cleans up on unsubscribe', async () => {
    vi.useFakeTimers();
    vi.spyOn(Math, 'random').mockReturnValue(0.5); // jitter factor = 1.0

    const fetchMock = vi.fn(async (_input: RequestInfo | URL) =>
      makeResponse({
        swarm_id: SWARM_ID,
        since_seq: 3,
        latest_event_seq: 3,
        events: [],
      }),
    );
    globalThis.fetch = fetchMock as unknown as typeof fetch;

    const transport = createTransport();
    const { handlers, states } = makeHandlers();

    const unsub = transport.subscribe(SWARM_ID, 2, handlers);
    const ws1 = MockWebSocket.instances[0];
    ws1.open();
    ws1.receiveJson({ type: 'event', event: makeEvent(3) });

    // Failure 1 -> 500ms
    ws1.serverClose();
    expect(states[states.length - 1]).toBe('reconnecting');
    await vi.advanceTimersByTimeAsync(499);
    expect(MockWebSocket.instances).toHaveLength(1);
    await vi.advanceTimersByTimeAsync(1);
    expect(MockWebSocket.instances).toHaveLength(2);
    expect(MockWebSocket.instances[1].url).toContain('since_seq=3');

    // Failure 2 -> 1000ms
    MockWebSocket.instances[1].serverClose();
    await vi.advanceTimersByTimeAsync(999);
    expect(MockWebSocket.instances).toHaveLength(2);
    await vi.advanceTimersByTimeAsync(1);
    expect(MockWebSocket.instances).toHaveLength(3);

    // Failure 3 -> 2000ms
    MockWebSocket.instances[2].serverClose();
    await vi.advanceTimersByTimeAsync(1999);
    expect(MockWebSocket.instances).toHaveLength(3);
    await vi.advanceTimersByTimeAsync(1);
    expect(MockWebSocket.instances).toHaveLength(4);

    // Failure 4 -> 4000ms
    MockWebSocket.instances[3].serverClose();
    await vi.advanceTimersByTimeAsync(3999);
    expect(MockWebSocket.instances).toHaveLength(4);
    await vi.advanceTimersByTimeAsync(1);
    expect(MockWebSocket.instances).toHaveLength(5);

    // Failure 5 -> enters degraded_polling (5s interval) and schedules WS #6 at 8000ms
    MockWebSocket.instances[4].serverClose();
    expect(states).toContain('degraded_polling');
    await vi.advanceTimersByTimeAsync(5000);
    expect(fetchMock).toHaveBeenCalledTimes(1);
    expect(String(fetchMock.mock.calls[0][0])).toBe(
      `${BASE_URL}/api/v1/swarms/${SWARM_ID}/events?since_seq=3`,
    );
    await vi.advanceTimersByTimeAsync(3000);
    expect(MockWebSocket.instances).toHaveLength(6);

    // Failure 6 -> capped at 15000ms
    MockWebSocket.instances[5].serverClose();
    await vi.advanceTimersByTimeAsync(14999);
    expect(MockWebSocket.instances).toHaveLength(6);
    await vi.advanceTimersByTimeAsync(1);
    expect(MockWebSocket.instances).toHaveLength(7);

    // Reconnect succeeds -> resets backoff to 500ms and stops degraded polling
    const fetchCountBeforeOpen = fetchMock.mock.calls.length;
    MockWebSocket.instances[6].open();
    expect(states[states.length - 1]).toBe('connected');
    await vi.advanceTimersByTimeAsync(10000);
    expect(fetchMock.mock.calls.length).toBe(fetchCountBeforeOpen);

    // Abrupt close after successful open uses base 500ms delay again
    MockWebSocket.instances[6].serverClose();
    await vi.advanceTimersByTimeAsync(499);
    expect(MockWebSocket.instances).toHaveLength(7);
    await vi.advanceTimersByTimeAsync(1);
    expect(MockWebSocket.instances).toHaveLength(8);

    // Unsubscribe closes active WS and stops further reconnects
    unsub();
    expect(MockWebSocket.instances[7].closeCalled).toBe(true);
    expect(states[states.length - 1]).toBe('disconnected');
    await vi.advanceTimersByTimeAsync(30000);
    expect(MockWebSocket.instances).toHaveLength(8);
  });
});
