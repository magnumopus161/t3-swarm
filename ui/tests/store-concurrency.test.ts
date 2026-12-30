import { afterEach, describe, expect, it, vi } from 'vitest';
import type { SwarmSnapshotResponse } from '../src/types/api';
import type { SwarmV2Bundle } from '../src/types/domain';
import type { SwarmTransport, TransportHandlers } from '../src/transport/interface';
import { McpAppTransport } from '../src/transport/mcp-app-transport';
import { jumpToTaskOverview, selectedTaskId, taskViewMode } from '../src/state/store';
import { activeSwarmId, activeTab, bootstrapTransport, connectionDetail, disposeStore, errorMessage, latestSnapshot, mode, refreshV2Bundle, selectSwarm, v2Bundle, v2Error, v2Loading } from '../src/state/store';

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (error: Error) => void;
  const promise = new Promise<T>((yes, no) => { resolve = yes; reject = no; });
  return { promise, resolve, reject };
}
function snapshot(id: string): SwarmSnapshotResponse {
  return { swarm: { swarm_id: id }, events: [], posts: [], members: [], tasks: [], task_dependencies: [], latest_event_seq: 0, stats: {} } as unknown as SwarmSnapshotResponse;
}
function bundle(id: string, marker: string): SwarmV2Bundle {
  return { swarm_id: id, stage_gates: [{ stage: 'implementation_readiness', status: marker }] } as SwarmV2Bundle;
}
function transport(surface: 'web' | 'mcp-app' = 'web') {
  const subscriptions: TransportHandlers[] = [];
  return {
    surface, subscriptions,
    listSwarms: vi.fn().mockResolvedValue([]),
    getSnapshot: vi.fn(async (id: string) => snapshot(id)),
    getEvents: vi.fn().mockResolvedValue({ events: [] }),
    getV2Bundle: vi.fn().mockResolvedValue(null),
    subscribe: vi.fn((_id: string, _seq: number, handlers: TransportHandlers) => { subscriptions.push(handlers); return vi.fn(); }),
    dispose: vi.fn(),
  } as unknown as SwarmTransport & { subscriptions: TransportHandlers[]; getSnapshot: ReturnType<typeof vi.fn>; getV2Bundle: ReturnType<typeof vi.fn>; subscribe: ReturnType<typeof vi.fn> };
}

afterEach(() => { disposeStore(); vi.useRealTimers(); vi.restoreAllMocks(); window.history.replaceState({}, '', '/'); activeTab.value = 'overview'; mode.value = 'live'; });

describe('store request isolation and refresh lifecycle', () => {
  it('opens a Factory task in the checklist without a stale status filter', () => {
    window.history.replaceState({}, '', '/swarm/a?tab=factory&taskView=dag&taskStatus=pending');
    taskViewMode.value = 'dag';
    jumpToTaskOverview('tsk_done');
    expect(selectedTaskId.value).toBe('tsk_done');
    expect(activeTab.value).toBe('overview');
    expect(taskViewMode.value).toBe('checklist');
    expect(window.location.search).toBe('?tab=overview&taskView=checklist');
  });
  it('ignores a rejected bootstrap from a replaced transport', async () => {
    const old = transport();
    const slowList = deferred<[]>();
    vi.spyOn(old, 'listSwarms').mockReturnValue(slowList.promise);
    const pending = bootstrapTransport(old);
    const fresh = transport();
    await bootstrapTransport(fresh);
    await selectSwarm('fresh');
    slowList.reject(new Error('obsolete bootstrap'));
    await pending;
    expect(errorMessage.value).toBeNull();
    expect(activeSwarmId.value).toBe('fresh');
    expect(latestSnapshot.value?.swarm.swarm_id).toBe('fresh');
  });

  it('ignores a late selection snapshot and old subscription callbacks', async () => {
    const t = transport(); await bootstrapTransport(t);
    await selectSwarm('initial'); const old = t.subscriptions[0];
    const slow = deferred<SwarmSnapshotResponse>();
    t.getSnapshot.mockImplementation((id: string) => id === 'slow' ? slow.promise : Promise.resolve(snapshot(id)));
    const slowSelection = selectSwarm('slow');
    await selectSwarm('new');
    old.onError(new Error('obsolete failure'));
    old.onStateChange('reconnecting', 'obsolete');
    old.onSnapshot?.(snapshot('initial'));
    slow.resolve(snapshot('slow')); await slowSelection;
    expect(activeSwarmId.value).toBe('new'); expect(latestSnapshot.value?.swarm.swarm_id).toBe('new');
    expect(errorMessage.value).toBeNull(); expect(connectionDetail.value).not.toBe('obsolete');
    expect(t.subscribe.mock.calls.map(call => call[0])).toEqual(['initial', 'new']);
  });

  it('only commits the newest bundle request, including loading and error state', async () => {
    const t = transport(); await bootstrapTransport(t); await selectSwarm('a');
    const old = deferred<SwarmV2Bundle>(); const fresh = deferred<SwarmV2Bundle>();
    t.getV2Bundle.mockReturnValueOnce(old.promise).mockReturnValueOnce(fresh.promise);
    const a = refreshV2Bundle(); const b = refreshV2Bundle();
    fresh.resolve(bundle('a', 'passed')); await b;
    old.reject(new Error('obsolete refresh error')); await a;
    expect(v2Bundle.value?.stage_gates[0].status).toBe('passed');
    expect(v2Error.value).toBeNull(); expect(v2Loading.value).toBe(false);
  });

  it('polls web gates only on visible live Overview/Factory and cleans up on dispose', async () => {
    vi.useFakeTimers(); vi.spyOn(document, 'visibilityState', 'get').mockReturnValue('visible');
    const t = transport(); await bootstrapTransport(t); await selectSwarm('a');
    t.getV2Bundle.mockClear();
    await vi.advanceTimersByTimeAsync(15_000); expect(t.getV2Bundle).toHaveBeenCalledTimes(1);
    activeTab.value = 'board'; await vi.advanceTimersByTimeAsync(15_000); expect(t.getV2Bundle).toHaveBeenCalledTimes(1);
    activeTab.value = 'factory'; mode.value = 'replay'; await vi.advanceTimersByTimeAsync(15_000); expect(t.getV2Bundle).toHaveBeenCalledTimes(1);
    mode.value = 'live'; vi.spyOn(document, 'visibilityState', 'get').mockReturnValue('hidden');
    await vi.advanceTimersByTimeAsync(15_000); expect(t.getV2Bundle).toHaveBeenCalledTimes(1);
    disposeStore(); await vi.advanceTimersByTimeAsync(30_000); expect(t.getV2Bundle).toHaveBeenCalledTimes(1);
  });

  it('never polls MCP App tools', async () => {
    vi.useFakeTimers(); const t = transport('mcp-app'); await bootstrapTransport(t); await selectSwarm('a');
    await vi.advanceTimersByTimeAsync(60_000); expect(t.getV2Bundle).not.toHaveBeenCalled();
  });

  it('propagates a gate-list failure instead of reporting an empty gate list', async () => {
    const mcp = new McpAppTransport();
    vi.spyOn(mcp as unknown as { callTool: (name: string) => Promise<unknown> }, 'callTool').mockImplementation(async (name) => {
      if (name === 'swarm_factory_gate') throw new Error('Gate list unavailable');
      if (name === 'swarm_telemetry') return { total_tokens: 0 };
      return {};
    });
    try { await expect(mcp.getV2Bundle('a')).rejects.toThrow('Gate list unavailable'); } finally { mcp.dispose(); }
  });

  it.each([null, {}, { stage_gates: null }, { stage_gates: [{ stage: 'implementation_readiness', status: 'mystery' }] }])('rejects malformed gate data %j', async (gates) => {
    const mcp = new McpAppTransport();
    vi.spyOn(mcp as unknown as { callTool: (name: string) => Promise<unknown> }, 'callTool').mockImplementation(async (name) => {
      if (name === 'swarm_factory_gate') return gates;
      if (name === 'swarm_telemetry') return { total_tokens: 0 };
      return {};
    });
    try { await expect(mcp.getV2Bundle('a')).rejects.toThrow('invalid gate-list response'); } finally { mcp.dispose(); }
  });

});
