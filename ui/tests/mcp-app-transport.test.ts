import { afterEach, describe, expect, it, vi } from 'vitest';
import { McpAppTransport } from '../src/transport/mcp-app-transport';

class MockMcpHost {
  public received: Array<Record<string, unknown>> = [];

  private readonly listener = (event: MessageEvent) => {
    const msg = event.data as Record<string, unknown> | undefined;
    if (!msg || msg.jsonrpc !== '2.0') return;
    if (!('method' in msg)) return;

    this.received.push(msg);

    if (msg.method === 'ui/initialize') {
      window.dispatchEvent(
        new MessageEvent('message', {
          source: window.parent,
          origin: window.location.origin,
          data: {
            jsonrpc: '2.0',
            id: msg.id,
            result: {
              protocolVersion: '2025-11-01',
              hostContext: {
                theme: 'dark',
                styles: { variables: { '--primary': '#60a5fa' } },
              },
            },
          },
        }),
      );
    } else if (msg.method === 'tools/call') {
      const params = msg.params as { name: string; arguments: Record<string, unknown> };
      let payload: unknown = { ok: true };
      let omitStructured = false;
      if (params.name === 'swarm_list') {
        payload = { swarms: [] };
      } else if (params.name === 'swarm_get') {
        payload = {
          swarm: { swarm_id: params.arguments.swarm_id, status: 'active' },
          tasks: [{ task_id: 'tsk_1' }],
          task_dependencies: [{ task_id: 'tsk_1', depends_on_task_id: 'tsk_0' }],
          posts: [{ post_seq: 1 }],
        };
      } else if (params.name === 'swarm_control') {
        payload = { ok: true, latest_event_seq: 12 };
      } else if (params.name === 'swarm_telemetry') {
        omitStructured = true;
        payload = {
          swarm_id: params.arguments.swarm_id,
          turns: 2,
          input_tokens: 1000,
          cache_read_tokens: 500,
          cache_write_tokens: 0,
          output_tokens: 200,
          reasoning_tokens: 0,
          total_tokens: 1700,
          cache_hit_pct: 33.3,
          total_cost_usd: 0.05,
          cost_budget_usd: 10,
          cost_budget_pct: 0.5,
          token_budget: 100000,
          token_budget_pct: 1.7,
          by_member: [],
          optimization_hints: [],
        };
      } else if (params.name === 'swarm_critique' && params.arguments.action === 'list') {
        omitStructured = true;
        payload = { critiques: [{ critique_id: 'crt_1' }] };
      } else if (params.name === 'swarm_checkpoint' && params.arguments.action === 'list') {
        omitStructured = true;
        payload = { checkpoints: [{ checkpoint_id: 'chk_1' }] };
      } else if (params.name === 'swarm_factory_gate' && params.arguments.action === 'list') {
        omitStructured = true;
        payload = { stage_gates: [{ gate_id: 'gat_1', stage: 'spec', status: 'pending' }] };
      } else if (params.name === 'swarm_quota_route' && params.arguments.action === 'list') {
        omitStructured = true;
        payload = { quotas: [{ provider: 'openai', model: 'gpt-5', status: 'available' }] };
      }
      window.dispatchEvent(
        new MessageEvent('message', {
          source: window.parent,
          origin: window.location.origin,
          data: {
            jsonrpc: '2.0',
            id: msg.id,
            result: omitStructured
              ? {
                  content: [
                    { type: 'text', text: 'Summary line' },
                    { type: 'text', text: JSON.stringify(payload) },
                  ],
                }
              : {
                  content: [{ type: 'text', text: JSON.stringify(payload) }],
                  structuredContent: payload,
                },
          },
        }),
      );
    }
  };

  attach() {
    window.addEventListener('message', this.listener);
  }

  detach() {
    window.removeEventListener('message', this.listener);
  }
}

describe('McpAppTransport SEP-1865 sandbox isolation', () => {
  afterEach(() => {
    vi.useRealTimers();
    vi.restoreAllMocks();
    delete document.documentElement.dataset.theme;
    document.documentElement.style.removeProperty('--primary');
  });

  it('uses postMessage JSON-RPC 2.0 exclusively with zero fetch or WebSocket calls', async () => {
    const fetchSpy = vi.spyOn(globalThis, 'fetch');
    const wsSpy = vi.spyOn(globalThis, 'WebSocket');
    const host = new MockMcpHost();
    host.attach();

    const transport = new McpAppTransport();
    const res = await transport.sendControl('swm_0123456789ab', {
      type: 'pause',
      reason: 'test pause',
    });
    const list = await transport.listSwarms();

    expect(res.ok).toBe(true);
    expect(res.latest_event_seq).toBe(12);
    expect(list).toEqual([]);
    expect(fetchSpy).not.toHaveBeenCalled();
    expect(wsSpy).not.toHaveBeenCalled();
    expect(host.received.some((m) => m.method === 'ui/initialize')).toBe(true);
    expect(host.received.some((m) => m.method === 'ui/notifications/initialized')).toBe(true);
    expect(
      host.received.some(
        (m) =>
          m.method === 'tools/call' &&
          (m.params as { name: string }).name === 'swarm_control',
      ),
    ).toBe(true);
    expect(document.documentElement.dataset.theme).toBe('dark');
    expect(document.documentElement.style.getPropertyValue('--primary')).toBe('#60a5fa');

    transport.dispose();
    host.detach();
  });

  it('reads a complete snapshot once and sends no scheduled approval requests', async () => {
    const host = new MockMcpHost();
    host.attach();
    const transport = new McpAppTransport();
    const swarmId = 'swm_0123456789ab';
    try {
      const snapshot = await transport.getSnapshot(swarmId);
      expect(snapshot.tasks).toHaveLength(1);
      expect(snapshot.task_dependencies).toHaveLength(1);
      expect(snapshot.posts).toHaveLength(1);

      vi.useFakeTimers();
      const onStateChange = vi.fn();
      transport.subscribe(swarmId, 0, {
        onStateChange,
        onEvents: vi.fn(),
        onSnapshotRefreshRequired: vi.fn(),
        onError: vi.fn(),
      });
      await vi.advanceTimersByTimeAsync(60_000);
      expect(onStateChange).toHaveBeenCalledWith('snapshot');
      const calledTools = host.received
        .filter((message) => message.method === 'tools/call')
        .map((message) => (message.params as { name: string }).name);
      expect(calledTools).toEqual(['swarm_get']);
    } finally {
      transport.dispose();
      host.detach();
    }
  });

  it('applies live theme changes from ui/notifications/host-context-changed', async () => {
    const host = new MockMcpHost();
    host.attach();
    const transport = new McpAppTransport();

    await transport.listSwarms();
    window.dispatchEvent(
      new MessageEvent('message', {
        source: window.parent,
        origin: window.location.origin,
        data: {
          jsonrpc: '2.0',
          method: 'ui/notifications/host-context-changed',
          params: {
            theme: 'light',
            styles: { variables: { '--primary': '#2563eb' } },
          },
        },
      }),
    );

    expect(document.documentElement.dataset.theme).toBe('light');
    expect(document.documentElement.style.getPropertyValue('--primary')).toBe('#2563eb');

    transport.dispose();
    host.detach();
  });

  it('composes v2 bundle and quotas from valid MCP tool names with multi-block JSON fallback', async () => {
    const host = new MockMcpHost();
    host.attach();
    const transport = new McpAppTransport();

    const quotas = await transport.listQuotas();
    const bundle = await transport.getV2Bundle('swm_0123456789ab');

    expect(quotas).toHaveLength(1);
    expect(quotas[0].provider).toBe('openai');
    expect(bundle).not.toBeNull();
    expect(bundle?.swarm_id).toBe('swm_0123456789ab');
    expect(bundle?.telemetry.total_tokens).toBe(1700);
    expect(bundle?.critiques).toHaveLength(1);
    expect(bundle?.checkpoints).toHaveLength(1);
    expect(bundle?.stage_gates).toHaveLength(1);
    expect(bundle?.quotas).toHaveLength(1);

    const calledTools = host.received
      .filter((m) => m.method === 'tools/call')
      .map((m) => (m.params as { name: string }).name);
    expect(calledTools).not.toContain('swarm_v2_bundle');
    expect(calledTools).not.toContain('swarm_quota_list');
    expect(calledTools).toContain('swarm_quota_route');

    transport.dispose();
    host.detach();
  });
});
