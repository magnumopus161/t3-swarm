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
      if (params.name === 'swarm_list') {
        payload = { swarms: [] };
      } else if (params.name === 'swarm_control') {
        payload = { ok: true, latest_event_seq: 12 };
      }
      window.dispatchEvent(
        new MessageEvent('message', {
          source: window.parent,
          origin: window.location.origin,
          data: {
            jsonrpc: '2.0',
            id: msg.id,
            result: {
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
});
