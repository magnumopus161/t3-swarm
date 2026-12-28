import { describe, expect, it } from 'vitest';
import type { Task, TaskDependency } from '../src/types/domain';
import { computeDagLayout } from '../src/state/dag-layout';

function task(id: string): Task {
  return {
    swarm_id: 'swm_0123456789ab',
    task_id: id,
    parent_task_id: null,
    title: id,
    description: null,
    status: 'pending',
    priority: 50,
    owner_member_id: null,
    reviewer_member_id: null,
    owned_paths: [],
    verification_cmd: null,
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

function dep(taskId: string, dependsOn: string): TaskDependency {
  return {
    swarm_id: 'swm_0123456789ab',
    task_id: taskId,
    depends_on_task_id: dependsOn,
    created_at: '2026-12-28T15:00:00Z',
  };
}

describe('computeDagLayout (Kahn layering + cycle-safe fallback)', () => {
  it('assigns diamond DAG tasks to exact topological layers', () => {
    const tasks = [task('tsk_01'), task('tsk_02'), task('tsk_03'), task('tsk_04')];
    const deps = [
      dep('tsk_02', 'tsk_01'),
      dep('tsk_03', 'tsk_01'),
      dep('tsk_04', 'tsk_02'),
      dep('tsk_04', 'tsk_03'),
    ];

    const layout = computeDagLayout(tasks, deps);
    const layerOf = (id: string) => layout.nodes.find((n) => n.taskId === id)?.layer;

    expect(layout.hasCycle).toBe(false);
    expect(layout.layers).toBe(3);
    expect(layerOf('tsk_01')).toBe(0);
    expect(layerOf('tsk_02')).toBe(1);
    expect(layerOf('tsk_03')).toBe(1);
    expect(layerOf('tsk_04')).toBe(2);
    expect(layout.edges).toHaveLength(4);
  });

  it('handles cycles safely without infinite loops and flags cycle nodes', () => {
    const tasks = [task('tsk_01'), task('tsk_02'), task('tsk_03')];
    const deps = [
      dep('tsk_02', 'tsk_01'),
      dep('tsk_03', 'tsk_02'),
      dep('tsk_01', 'tsk_03'),
    ];

    const layout = computeDagLayout(tasks, deps);
    expect(layout.hasCycle).toBe(true);
    expect(layout.cycleTaskIds.sort()).toEqual(['tsk_01', 'tsk_02', 'tsk_03']);
    expect(layout.nodes).toHaveLength(3);
    expect(layout.nodes.every((n) => n.inCycle)).toBe(true);
    expect(layout.edges.every((e) => e.inCycle)).toBe(true);
  });
});
