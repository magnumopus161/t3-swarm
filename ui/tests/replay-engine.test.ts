import { describe, expect, it } from 'vitest';
import {
  EVENT_TYPES,
  type EventEnvelope,
  type EventType,
  type Member,
  type Swarm,
  type Task,
} from '../src/types/domain';
import { reduceEvents, type ReplayState } from '../src/state/replay-engine';

const SWARM_ID = 'swm_0123456789ab';

function makeSwarm(): Swarm {
  return {
    swarm_id: SWARM_ID,
    title: 'Auth Refactor',
    goal: 'Refactor auth middleware',
    status: 'active',
    repo_root: 'C:/repo',
    base_branch: 'main',
    max_bounce_budget: 6,
    bounce_window_secs: 600,
    monitor_idle_secs: 180,
    auto_monitor_enabled: true,
    default_workspace_mode: 'worktree',
    next_post_seq: 1,
    next_event_seq: 1,
    next_task_num: 1,
    metadata: {},
    created_at: '2026-12-28T15:00:00Z',
    updated_at: '2026-12-28T15:00:00Z',
    closed_at: null,
  };
}

function makeMember(id: string, name: string, role: Member['role']): Member {
  return {
    member_id: id,
    swarm_id: SWARM_ID,
    name,
    group_name: null,
    role,
    state: 'active',
    workspace_mode: role === 'worker' ? 'worktree' : 'shared',
    worktree_path: role === 'worker' ? `C:/wt/${name}` : null,
    worktree_branch: role === 'worker' ? `feat/${name}` : null,
    has_unlanded_changes: false,
    provider: 'openai',
    model: 'gpt-5',
    model_options: {},
    t3_thread_id: `thr_${name}`,
    t3_task_id: null,
    brief: null,
    brief_post_seq: null,
    last_read_post_seq: 0,
    pending_approval_count: 0,
    quota_reason: null,
    metadata: {},
    last_active_at: '2026-12-28T15:00:00Z',
    created_at: '2026-12-28T15:00:00Z',
    updated_at: '2026-12-28T15:00:00Z',
    killed_at: null,
  };
}

function makeTask(id: string, title: string): Task {
  return {
    swarm_id: SWARM_ID,
    task_id: id,
    parent_task_id: null,
    title,
    description: null,
    status: 'pending',
    priority: 50,
    owner_member_id: null,
    reviewer_member_id: null,
    owned_paths: [`src/${id}.rs`],
    verification_cmd: 'cargo test',
    attempt_count: 0,
    max_attempts: 3,
    blocked_reason: null,
    auto_blocked_by_dep: false,
    result_summary: null,
    metadata: {},
    created_at: '2026-12-28T15:00:00Z',
    updated_at: '2026-12-28T15:00:00Z',
    started_at: null,
    completed_at: null,
  };
}

function deepFreeze<T>(obj: T): T {
  if (obj && typeof obj === 'object') {
    Object.freeze(obj);
    for (const value of Object.values(obj as Record<string, unknown>)) {
      deepFreeze(value);
    }
  }
  return obj;
}

function buildAll17Events(): EventEnvelope[] {
  const ts = (s: number) => `2026-12-28T15:00:${String(s).padStart(2, '0')}Z`;
  const list: EventEnvelope[] = [
    // 1. swarm.created
    {
      swarm_id: SWARM_ID,
      event_seq: 1,
      event_type: 'swarm.created',
      actor_member_id: null,
      entity_id: SWARM_ID,
      payload: { swarm: makeSwarm() },
      created_at: ts(1),
    },
    // 2. swarm.updated
    {
      swarm_id: SWARM_ID,
      event_seq: 2,
      event_type: 'swarm.updated',
      actor_member_id: null,
      entity_id: SWARM_ID,
      payload: { patch: { goal: 'Refactor auth middleware + tests' } },
      created_at: ts(2),
    },
    // 6. member.added (coordinator, worker, verifier, monitor)
    {
      swarm_id: SWARM_ID,
      event_seq: 3,
      event_type: 'member.added',
      actor_member_id: null,
      entity_id: 'mem_coord0000001',
      payload: { member: makeMember('mem_coord0000001', 'coordinator', 'coordinator') },
      created_at: ts(3),
    },
    {
      swarm_id: SWARM_ID,
      event_seq: 4,
      event_type: 'member.added',
      actor_member_id: 'mem_coord0000001',
      entity_id: 'mem_api000000002',
      payload: { member: makeMember('mem_api000000002', 'api', 'worker') },
      created_at: ts(4),
    },
    {
      swarm_id: SWARM_ID,
      event_seq: 5,
      event_type: 'member.added',
      actor_member_id: 'mem_coord0000001',
      entity_id: 'mem_verif0000003',
      payload: { member: makeMember('mem_verif0000003', 'verifier', 'verifier') },
      created_at: ts(5),
    },
    {
      swarm_id: SWARM_ID,
      event_seq: 6,
      event_type: 'member.added',
      actor_member_id: 'mem_coord0000001',
      entity_id: 'mem_mon000000004',
      payload: { member: makeMember('mem_mon000000004', 'monitor', 'monitor') },
      created_at: ts(6),
    },
    // 7. member.updated
    {
      swarm_id: SWARM_ID,
      event_seq: 7,
      event_type: 'member.updated',
      actor_member_id: 'mem_coord0000001',
      entity_id: 'mem_api000000002',
      payload: { name: 'api', patch: { has_unlanded_changes: true, pending_approval_count: 1 } },
      created_at: ts(7),
    },
    // 12. task.created (2 tasks)
    {
      swarm_id: SWARM_ID,
      event_seq: 8,
      event_type: 'task.created',
      actor_member_id: 'mem_coord0000001',
      entity_id: 'tsk_01',
      payload: { task: makeTask('tsk_01', 'Schema migration') },
      created_at: ts(8),
    },
    {
      swarm_id: SWARM_ID,
      event_seq: 9,
      event_type: 'task.created',
      actor_member_id: 'mem_coord0000001',
      entity_id: 'tsk_02',
      payload: { task: makeTask('tsk_02', 'Auth guard') },
      created_at: ts(9),
    },
    // 14. task.dep_added
    {
      swarm_id: SWARM_ID,
      event_seq: 10,
      event_type: 'task.dep_added',
      actor_member_id: 'mem_coord0000001',
      entity_id: 'tsk_02',
      payload: { task_id: 'tsk_02', depends_on_task_id: 'tsk_01' },
      created_at: ts(10),
    },
    // 13. task.updated
    {
      swarm_id: SWARM_ID,
      event_seq: 11,
      event_type: 'task.updated',
      actor_member_id: 'mem_api000000002',
      entity_id: 'tsk_02',
      payload: { task_id: 'tsk_02', patch: { status: 'in_progress', owner_member_id: 'mem_api000000002', attempt_count: 1 } },
      created_at: ts(11),
    },
    // 11. board.posted (api -> verifier twice, verifier -> api once)
    {
      swarm_id: SWARM_ID,
      event_seq: 12,
      event_type: 'board.posted',
      actor_member_id: 'mem_api000000002',
      entity_id: '1',
      payload: {
        post_seq: 1,
        author_member_id: 'mem_api000000002',
        author_label: '@api',
        kind: 'review',
        body: '@verifier please review tsk_02',
        task_id: 'tsk_02',
        mentions: ['verifier'],
        resolved_member_ids: ['mem_verif0000003'],
      },
      created_at: ts(12),
    },
    {
      swarm_id: SWARM_ID,
      event_seq: 13,
      event_type: 'board.posted',
      actor_member_id: 'mem_verif0000003',
      entity_id: '2',
      payload: {
        post_seq: 2,
        author_member_id: 'mem_verif0000003',
        author_label: '@verifier',
        kind: 'verdict',
        body: '@api please fix nil check',
        task_id: 'tsk_02',
        mentions: ['api'],
        resolved_member_ids: ['mem_api000000002'],
      },
      created_at: ts(13),
    },
    {
      swarm_id: SWARM_ID,
      event_seq: 14,
      event_type: 'board.posted',
      actor_member_id: 'mem_api000000002',
      entity_id: '3',
      payload: {
        post_seq: 3,
        author_member_id: 'mem_api000000002',
        author_label: '@api',
        kind: 'review',
        body: '@verifier updated nil check',
        task_id: 'tsk_02',
        mentions: ['verifier'],
        resolved_member_ids: ['mem_verif0000003'],
      },
      created_at: ts(14),
    },
    // 16. monitor.nudged
    {
      swarm_id: SWARM_ID,
      event_seq: 15,
      event_type: 'monitor.nudged',
      actor_member_id: 'mem_mon000000004',
      entity_id: 'mem_verif0000003',
      payload: { target_names: ['verifier'], reason: 'Idle for 200s' },
      created_at: ts(15),
    },
    // 17. budget.exceeded
    {
      swarm_id: SWARM_ID,
      event_seq: 16,
      event_type: 'budget.exceeded',
      actor_member_id: null,
      entity_id: SWARM_ID,
      payload: { scope: 'pair', limit: 6, current: 6, task_id: 'tsk_02' },
      created_at: ts(16),
    },
    // 8. member.state_changed
    {
      swarm_id: SWARM_ID,
      event_seq: 17,
      event_type: 'member.state_changed',
      actor_member_id: null,
      entity_id: 'mem_api000000002',
      payload: { name: 'api', to_state: 'paused_quota', reason: '429 rate limit' },
      created_at: ts(17),
    },
    // 9. member.model_switched
    {
      swarm_id: SWARM_ID,
      event_seq: 18,
      event_type: 'member.model_switched',
      actor_member_id: null,
      entity_id: 'mem_api000000002',
      payload: { name: 'api', to_provider: 'anthropic', to_model: 'claude-sonnet-4' },
      created_at: ts(18),
    },
    // 3. swarm.paused
    {
      swarm_id: SWARM_ID,
      event_seq: 19,
      event_type: 'swarm.paused',
      actor_member_id: null,
      entity_id: SWARM_ID,
      payload: { reason: 'User paused' },
      created_at: ts(19),
    },
    // 4. swarm.resumed
    {
      swarm_id: SWARM_ID,
      event_seq: 20,
      event_type: 'swarm.resumed',
      actor_member_id: null,
      entity_id: SWARM_ID,
      payload: {},
      created_at: ts(20),
    },
    // 15. task.dep_removed
    {
      swarm_id: SWARM_ID,
      event_seq: 21,
      event_type: 'task.dep_removed',
      actor_member_id: 'mem_coord0000001',
      entity_id: 'tsk_02',
      payload: { task_id: 'tsk_02', depends_on_task_id: 'tsk_01' },
      created_at: ts(21),
    },
    // 10. member.killed
    {
      swarm_id: SWARM_ID,
      event_seq: 22,
      event_type: 'member.killed',
      actor_member_id: null,
      entity_id: 'mem_api000000002',
      payload: { name: 'api', reason: 'done', had_unlanded_changes: false },
      created_at: ts(22),
    },
    // 5. swarm.closed
    {
      swarm_id: SWARM_ID,
      event_seq: 23,
      event_type: 'swarm.closed',
      actor_member_id: null,
      entity_id: SWARM_ID,
      payload: { status: 'completed', summary: 'All done' },
      created_at: ts(23),
    },
  ];
  return list;
}

describe('replay-engine determinism across all 17 EventTypes', () => {
  it('covers every canonical EventType', () => {
    const events = buildAll17Events();
    const seen = new Set<EventType>(events.map((e) => e.event_type));
    expect(EVENT_TYPES.length).toBe(17);
    for (const et of EVENT_TYPES) {
      expect(seen.has(et), `missing event type ${et}`).toBe(true);
    }
  });

  it('produces identical state regardless of scrub direction or input order and never mutates input', () => {
    const events = deepFreeze(buildAll17Events());
    const shuffled = deepFreeze([...events].reverse());

    const forward = reduceEvents(events, 14);
    const fromShuffled = reduceEvents(shuffled, 14);
    const cache = new Map<number, ReplayState>();
    // Scrub ahead to 23, then back to 14
    reduceEvents(events, 23, cache);
    const scrubbedBack = reduceEvents(events, 14, cache);

    expect(fromShuffled).toEqual(forward);
    expect(scrubbedBack).toEqual(forward);

    // Verify edge weight reconstruction at seq 14
    expect(forward.edges['api->verifier']?.count).toBe(2);
    expect(forward.edges['api->verifier']?.postSeqs).toEqual([1, 3]);
    expect(forward.edges['verifier->api']?.count).toBe(1);
    expect(forward.edges['verifier->api']?.postSeqs).toEqual([2]);
    expect(forward.unreadCounts.verifier).toBe(1);
    expect(forward.unreadCounts.api).toBe(0);
    expect(forward.activePulses.length).toBe(1);
    expect(forward.activePulses[0].edgeId).toBe('api->verifier');
  });

  it('applies state transitions accurately up to final event #23', () => {
    const events = buildAll17Events();
    const finalState = reduceEvents(events, 23);

    expect(finalState.swarm?.goal).toBe('Refactor auth middleware + tests');
    expect(finalState.swarm?.status).toBe('completed');
    expect(finalState.swarm?.closed_at).toBe('2026-12-28T15:00:23Z');
    expect(finalState.members.api.member.provider).toBe('anthropic');
    expect(finalState.members.api.member.model).toBe('claude-sonnet-4');
    expect(finalState.members.api.member.state).toBe('killed');
    expect(finalState.members.api.isAlive).toBe(false);
    expect(finalState.members.verifier.nudgedCount).toBe(1);
    expect(finalState.monitorNudges).toHaveLength(1);
    expect(finalState.budgetAlerts).toHaveLength(1);
    expect(finalState.task_dependencies).toHaveLength(0);
    expect(finalState.tasks.tsk_02.status).toBe('in_progress');
    expect(finalState.tasks.tsk_02.attempt_count).toBe(1);
  });

  it('matches full fold when using checkpoint cache past 100 events', () => {
    const base: EventEnvelope[] = [
      {
        swarm_id: SWARM_ID,
        event_seq: 1,
        event_type: 'swarm.created',
        actor_member_id: null,
        entity_id: SWARM_ID,
        payload: { swarm: makeSwarm() },
        created_at: '2026-12-28T15:00:00Z',
      },
      {
        swarm_id: SWARM_ID,
        event_seq: 2,
        event_type: 'member.added',
        actor_member_id: null,
        entity_id: 'mem_a',
        payload: { member: makeMember('mem_a', 'alice', 'worker') },
        created_at: '2026-12-28T15:00:01Z',
      },
      {
        swarm_id: SWARM_ID,
        event_seq: 3,
        event_type: 'member.added',
        actor_member_id: null,
        entity_id: 'mem_b',
        payload: { member: makeMember('mem_b', 'bob', 'verifier') },
        created_at: '2026-12-28T15:00:02Z',
      },
    ];
    for (let seq = 4; seq <= 220; seq++) {
      base.push({
        swarm_id: SWARM_ID,
        event_seq: seq,
        event_type: 'board.posted',
        actor_member_id: seq % 2 === 0 ? 'mem_a' : 'mem_b',
        entity_id: String(seq - 3),
        payload: {
          post_seq: seq - 3,
          author_label: seq % 2 === 0 ? '@alice' : '@bob',
          kind: 'update',
          body: `msg ${seq}`,
          mentions: [seq % 2 === 0 ? 'bob' : 'alice'],
        },
        created_at: `2026-12-28T15:01:00Z`,
      });
    }

    const cache = new Map<number, ReplayState>();
    const full = reduceEvents(base, 175);
    reduceEvents(base, 220, cache);
    const cached = reduceEvents(base, 175, cache);

    expect(cache.has(100)).toBe(true);
    expect(cache.has(200)).toBe(true);
    expect(cached).toEqual(full);
  });

  it('decodes exact Rust repo.rs wire-format nested payloads', () => {
    const wireEvents: EventEnvelope[] = [
      {
        swarm_id: SWARM_ID,
        event_seq: 1,
        event_type: 'swarm.created',
        actor_member_id: null,
        entity_id: SWARM_ID,
        payload: { swarm: makeSwarm() },
        created_at: '2026-12-28T17:00:01Z',
      },
      {
        swarm_id: SWARM_ID,
        event_seq: 2,
        event_type: 'member.added',
        actor_member_id: null,
        entity_id: 'mem_coord',
        payload: { member: makeMember('mem_coord', 'coordinator', 'coordinator') },
        created_at: '2026-12-28T17:00:02Z',
      },
      {
        swarm_id: SWARM_ID,
        event_seq: 3,
        event_type: 'member.added',
        actor_member_id: 'mem_coord',
        entity_id: 'mem_w1',
        payload: { member: makeMember('mem_w1', 'worker-1', 'worker') },
        created_at: '2026-12-28T17:00:03Z',
      },
      {
        swarm_id: SWARM_ID,
        event_seq: 4,
        event_type: 'board.posted',
        actor_member_id: 'mem_coord',
        entity_id: '1',
        payload: {
          post: {
            swarm_id: SWARM_ID,
            post_seq: 1,
            author_member_id: 'mem_coord',
            author_label: 'coordinator',
            kind: 'brief',
            body: '@worker-1 build parser',
            task_id: 'tsk_01',
            mentions: ['worker-1'],
            resolved_member_ids: ['mem_w1'],
            bounce_exceeded: false,
            metadata: {},
            created_at: '2026-12-28T17:00:04Z',
          },
          from: 'coordinator',
          mentions: ['worker-1'],
          resolved_member_ids: ['mem_w1'],
        },
        created_at: '2026-12-28T17:00:04Z',
      },
      {
        swarm_id: SWARM_ID,
        event_seq: 5,
        event_type: 'member.updated',
        actor_member_id: 'mem_w1',
        entity_id: 'mem_w1',
        payload: {
          member: {
            ...makeMember('mem_w1', 'worker-1', 'worker'),
            last_read_post_seq: 1,
          },
        },
        created_at: '2026-12-28T17:00:05Z',
      },
      {
        swarm_id: SWARM_ID,
        event_seq: 6,
        event_type: 'task.created',
        actor_member_id: null,
        entity_id: 'tsk_01',
        payload: { task: { ...makeTask('tsk_01', 'Build parser'), stage: 'implement' } },
        created_at: '2026-12-28T17:00:06Z',
      },
      {
        swarm_id: SWARM_ID,
        event_seq: 7,
        event_type: 'task.updated',
        actor_member_id: null,
        entity_id: 'tsk_01',
        payload: {
          task_id: 'tsk_01',
          from_status: 'pending',
          to_status: 'done',
          task: {
            ...makeTask('tsk_01', 'Build parser'),
            status: 'done',
            attempt_count: 1,
            result_summary: 'Parser finished',
            stage: 'verify',
            completed_at: '2026-12-28T17:00:07Z',
          },
        },
        created_at: '2026-12-28T17:00:07Z',
      },
      {
        swarm_id: SWARM_ID,
        event_seq: 8,
        event_type: 'member.state_changed',
        actor_member_id: 'mem_w1',
        entity_id: 'mem_w1',
        payload: {
          member_id: 'mem_w1',
          name: 'worker-1',
          from_state: 'active',
          to_state: 'paused_quota',
          quota_reason: 'HTTP 429',
          member: {
            ...makeMember('mem_w1', 'worker-1', 'worker'),
            state: 'paused_quota',
            quota_reason: 'HTTP 429',
          },
        },
        created_at: '2026-12-28T17:00:08Z',
      },
      {
        swarm_id: SWARM_ID,
        event_seq: 9,
        event_type: 'monitor.nudged',
        actor_member_id: null,
        entity_id: 'coordinator',
        payload: {
          target_member: 'coordinator',
          reason: 'member_paused_quota_blocking',
          attempt: 1,
          next_backoff_secs: 120,
          stalled_task_ids: ['tsk_01'],
          post_seq: 2,
        },
        created_at: '2026-12-28T17:00:09Z',
      },
      {
        swarm_id: SWARM_ID,
        event_seq: 10,
        event_type: 'budget.exceeded',
        actor_member_id: 'mem_w1',
        entity_id: 'tsk_01',
        payload: {
          a: 'worker-1',
          b: 'verifier',
          task_id: 'tsk_01',
          reversals: 6,
          max_bounce_budget: 6,
          post_seq: 3,
        },
        created_at: '2026-12-28T17:00:10Z',
      },
      {
        swarm_id: SWARM_ID,
        event_seq: 11,
        event_type: 'swarm.updated',
        actor_member_id: null,
        entity_id: SWARM_ID,
        payload: {
          summary: 'All tasks done',
          swarm: {
            ...makeSwarm(),
            status: 'completed',
            closed_at: '2026-12-28T17:00:11Z',
          },
        },
        created_at: '2026-12-28T17:00:11Z',
      },
    ];

    const state = reduceEvents(wireEvents, 11);
    expect(state.tasks.tsk_01.status).toBe('done');
    expect(state.tasks.tsk_01.attempt_count).toBe(1);
    expect(state.tasks.tsk_01.result_summary).toBe('Parser finished');
    expect(state.tasks.tsk_01.stage).toBe('verify');
    expect(state.unreadCounts['worker-1']).toBe(0);
    expect(state.members['worker-1'].member.state).toBe('paused_quota');
    expect(state.members['worker-1'].member.quota_reason).toBe('HTTP 429');
    expect(state.members.coordinator.nudgedCount).toBe(1);
    expect(state.monitorNudges[0].targetNames).toEqual(['coordinator']);
    expect(state.budgetAlerts[0]).toMatchObject({
      scope: 'pair',
      current: 6,
      limit: 6,
      taskId: 'tsk_01',
    });
    expect(state.budgetAlerts[0].summary).toContain('@worker-1 <-> @verifier');
    expect(state.swarm?.status).toBe('completed');
    expect(state.swarm?.closed_at).toBe('2026-12-28T17:00:11Z');
  });
});
