import { useState } from 'preact/hooks';
import { cleanup, fireEvent, render, screen, within } from '@testing-library/preact';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { OverviewTab } from '../src/components/Overview/OverviewTab';
import type { ControlAction } from '../src/types/api';
import type { TaskViewMode } from '../src/state/store';
import {
  TASK_STATUSES,
  type Member,
  type Swarm,
  type SwarmStats,
  type Task,
  type TaskDependency,
  type TaskId,
} from '../src/types/domain';

const SWARM_ID = 'swm_0123456789ab';

function makeSwarm(overrides: Partial<Swarm> = {}): Swarm {
  return {
    swarm_id: SWARM_ID,
    title: 'UI Test Swarm',
    goal: 'Validate overview task views',
    status: 'active',
    repo_root: 'C:/repo/t3-swarm',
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
    ...overrides,
  };
}

function makeStats(overrides: Partial<SwarmStats> = {}): SwarmStats {
  return {
    members_total: 3,
    members_active: 3,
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
    latest_event_seq: 1,
    bounce_alerts: 2,
    ...overrides,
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

function makeTask(id: string, title: string, overrides: Partial<Task> = {}): Task {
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
    ...overrides,
  };
}

function makeDep(taskId: string, dependsOn: string): TaskDependency {
  return {
    swarm_id: SWARM_ID,
    task_id: taskId,
    depends_on_task_id: dependsOn,
    created_at: '2026-12-28T15:00:00Z',
  };
}

const MEMBERS: Member[] = [
  makeMember('mem_api', 'api', 'worker'),
  makeMember('mem_ui', 'ui', 'worker'),
  makeMember('mem_verif', 'verifier', 'verifier'),
];

const SAMPLE_TASKS: Task[] = [
  makeTask('tsk_01', 'Schema migration', {
    status: 'done',
    owner_member_id: 'mem_api',
    reviewer_member_id: 'mem_verif',
    owned_paths: ['src/auth.rs', 'src/done_only.rs'],
    attempt_count: 1,
    max_attempts: 3,
  }),
  makeTask('tsk_02', 'Auth middleware', {
    status: 'in_progress',
    owner_member_id: 'mem_api',
    reviewer_member_id: 'mem_verif',
    owned_paths: ['src/auth.rs'],
    attempt_count: 2,
    max_attempts: 4,
  }),
  makeTask('tsk_03', 'API contract tests', {
    status: 'in_review',
    owner_member_id: 'mem_ui',
    reviewer_member_id: 'mem_verif',
    owned_paths: ['src\\auth.rs'],
    attempt_count: 1,
    max_attempts: 3,
  }),
  makeTask('tsk_04', 'Rate limiter', {
    status: 'blocked',
    owner_member_id: 'mem_api',
    owned_paths: ['src/rate_limit.rs'],
    attempt_count: 3,
    max_attempts: 3,
    blocked_reason: 'Waiting for Redis config',
  }),
  makeTask('tsk_05', 'Docs update', {
    status: 'pending',
    owner_member_id: 'mem_ui',
    owned_paths: ['src/done_only.rs'],
    attempt_count: 0,
    max_attempts: 2,
  }),
  makeTask('tsk_06', 'Legacy adapter', {
    status: 'cancelled',
    attempt_count: 1,
    max_attempts: 3,
  }),
];

const ACYCLIC_DEPS: TaskDependency[] = [
  makeDep('tsk_02', 'tsk_01'),
  makeDep('tsk_03', 'tsk_01'),
  makeDep('tsk_04', 'tsk_02'),
  makeDep('tsk_04', 'tsk_03'),
];

interface HarnessProps {
  tasks: Task[];
  dependencies: TaskDependency[];
  members?: Member[];
  stats?: SwarmStats;
  initialViewMode?: TaskViewMode;
  initialSelectedTaskId?: TaskId | null;
  onChangeViewMode?: (mode: TaskViewMode) => void;
  onSelectTask?: (taskId: TaskId | null) => void;
  onOpenBoardForTask?: (taskId: TaskId) => void;
  onFocusMemberOnGraph?: (name: string) => void;
  isReplayMode?: boolean;
  busy?: boolean;
  onControlAction?: (action: ControlAction) => Promise<void>;
}

function OverviewHarness({
  tasks,
  dependencies,
  members = MEMBERS,
  stats = makeStats({ tasks_total: tasks.length, bounce_alerts: 2 }),
  initialViewMode = 'checklist',
  initialSelectedTaskId = null,
  isReplayMode = false,
  busy = false,
  onChangeViewMode = vi.fn(),
  onSelectTask = vi.fn(),
  onOpenBoardForTask = vi.fn(),
  onFocusMemberOnGraph = vi.fn(),
  onControlAction,
}: HarnessProps) {
  const [viewMode, setViewMode] = useState<TaskViewMode>(initialViewMode);
  const [selectedTaskId, setSelectedTaskId] = useState<TaskId | null>(initialSelectedTaskId);

  return (
    <OverviewTab
      swarm={makeSwarm()}
      stats={stats}
      tasks={tasks}
      dependencies={dependencies}
      members={members}
      viewMode={viewMode}
      selectedTaskId={selectedTaskId}
      isReplayMode={isReplayMode}
      busy={busy}
      onChangeViewMode={(next) => {
        setViewMode(next);
        onChangeViewMode(next);
      }}
      onSelectTask={(id) => {
        setSelectedTaskId(id);
        onSelectTask(id);
      }}
      onOpenBoardForTask={onOpenBoardForTask}
      onFocusMemberOnGraph={onFocusMemberOnGraph}
      onControlAction={onControlAction}
    />
  );
}

describe('OverviewTab task views', () => {
  afterEach(() => {
    cleanup();
    window.history.replaceState(null, '', '/');
    vi.restoreAllMocks();
  });

  it('renders empty state and 0% progress when there are no tasks', () => {
    render(<OverviewHarness tasks={[]} dependencies={[]} />);

    expect(screen.getByText('No tasks yet')).toBeTruthy();
    expect(
      screen.getByText(
        'Tasks created by the coordinator will appear in Checklist, Kanban, and DAG views.',
      ),
    ).toBeTruthy();
    expect(screen.getByText('0/0 done (0%)')).toBeTruthy();
  });

  it('renders goal progress meters, attempts, normalized owned_paths overlaps, and Checklist interactions', () => {
    const onSelectTask = vi.fn();
    const onOpenBoardForTask = vi.fn();
    const onFocusMemberOnGraph = vi.fn();

    render(
      <OverviewHarness
        tasks={SAMPLE_TASKS}
        dependencies={ACYCLIC_DEPS}
        onSelectTask={onSelectTask}
        onOpenBoardForTask={onOpenBoardForTask}
        onFocusMemberOnGraph={onFocusMemberOnGraph}
      />,
    );

    // Goal card progress meters & legend
    expect(screen.getByText('1/6 done (17%)')).toBeTruthy();
    expect(screen.getByText('2/6 alerts')).toBeTruthy();
    const progressTrack = screen.getByRole('progressbar', { name: 'Task progress' });
    expect(progressTrack.getAttribute('aria-valuenow')).toBe('17');
    expect((progressTrack.firstElementChild as HTMLElement).style.width).toBe('17%');
    expect(screen.getByText('done: 1')).toBeTruthy();
    expect(screen.getByText('review: 1')).toBeTruthy();
    expect(screen.getByText('in progress: 1')).toBeTruthy();
    expect(screen.getByText('blocked: 1')).toBeTruthy();
    expect(screen.getByText('pending: 1')).toBeTruthy();

    // Attempts & blocked reason
    expect(screen.getByText('2/4')).toBeTruthy();
    expect(screen.getByText('3/3')).toBeTruthy();
    expect(screen.getByText('0/2')).toBeTruthy();
    expect(screen.getByText('Blocked: Waiting for Redis config')).toBeTruthy();

    // Normalized owned_paths overlap detection:
    // tsk_02 (src/auth.rs) and tsk_03 (src\auth.rs) overlap as active tasks.
    // tsk_01 (done) shares src/auth.rs and src/done_only.rs, so neither tsk_01 nor tsk_05 should be flagged.
    expect(screen.getByText('src/auth.rs !overlap')).toBeTruthy();
    expect(screen.getByText('src\\auth.rs !overlap')).toBeTruthy();
    expect(screen.getAllByText(/!overlap/)).toHaveLength(2);
    expect(screen.queryByText(/done_only\.rs !overlap/)).toBeNull();
    expect(screen.getAllByText('src/done_only.rs')).toHaveLength(2);

    // Status filter dropdown
    const statusFilter = screen.getByLabelText('Filter tasks by status') as HTMLSelectElement;
    fireEvent.change(statusFilter, { target: { value: 'blocked' } });
    expect(screen.getByText('Rate limiter')).toBeTruthy();
    expect(screen.queryByText('Auth middleware')).toBeNull();

    // Interactions on the filtered blocked task row
    fireEvent.click(screen.getByText('@api'));
    expect(onFocusMemberOnGraph).toHaveBeenCalledWith('api');

    fireEvent.click(screen.getByRole('button', { name: 'Board' }));
    expect(onOpenBoardForTask).toHaveBeenCalledWith('tsk_04');

    fireEvent.click(screen.getByRole('button', { name: 'Graph' }));
    expect(onFocusMemberOnGraph).toHaveBeenCalledTimes(2);
    expect(onFocusMemberOnGraph).toHaveBeenLastCalledWith('api');

    fireEvent.click(screen.getByText('Rate limiter'));
    expect(onSelectTask).toHaveBeenCalledWith('tsk_04');

    // Switch back to all and test reviewer chip
    fireEvent.change(statusFilter, { target: { value: 'all' } });
    expect(screen.getByText('Auth middleware')).toBeTruthy();
    const reviewerChips = screen.getAllByText('Review · @verifier');
    expect(reviewerChips.length).toBeGreaterThanOrEqual(1);
    fireEvent.click(reviewerChips[0]);
    expect(onFocusMemberOnGraph).toHaveBeenLastCalledWith('verifier');
  });

  it('switches to Kanban view with all 6 TaskStatus columns and card callbacks', () => {
    const onChangeViewMode = vi.fn();
    const onSelectTask = vi.fn();
    const onOpenBoardForTask = vi.fn();
    const onFocusMemberOnGraph = vi.fn();

    render(
      <OverviewHarness
        tasks={SAMPLE_TASKS}
        dependencies={ACYCLIC_DEPS}
        onChangeViewMode={onChangeViewMode}
        onSelectTask={onSelectTask}
        onOpenBoardForTask={onOpenBoardForTask}
        onFocusMemberOnGraph={onFocusMemberOnGraph}
      />,
    );

    const kanbanTab = screen.getByRole('tab', { name: 'Kanban' });
    fireEvent.click(kanbanTab);

    expect(onChangeViewMode).toHaveBeenCalledWith('kanban');
    expect(kanbanTab.getAttribute('aria-selected')).toBe('true');
    expect(screen.queryByLabelText('Filter tasks by status')).toBeNull();

    // All 6 canonical TaskStatus columns exist with expected counts
    for (const status of TASK_STATUSES) {
      const label = status.replace('_', ' ');
      const headerLabel = screen.getByText(label);
      const col = headerLabel.closest('div')?.parentElement;
      expect(col).toBeTruthy();
      expect(within(col!).getByText('1')).toBeTruthy();
    }

    // Verify card content and callbacks on Auth middleware (tsk_02)
    const cardTitle = screen.getByText('Auth middleware');
    const card = cardTitle.parentElement!;
    expect(within(card).getByText('tsk_02')).toBeTruthy();
    expect(within(card).getByText('2/4')).toBeTruthy();

    fireEvent.click(within(card).getByText('@api'));
    expect(onFocusMemberOnGraph).toHaveBeenCalledWith('api');
    expect(onSelectTask).not.toHaveBeenCalled();

    fireEvent.click(within(card).getByRole('button', { name: 'Board' }));
    expect(onOpenBoardForTask).toHaveBeenCalledWith('tsk_02');
    expect(onSelectTask).not.toHaveBeenCalled();

    fireEvent.click(card);
    expect(onSelectTask).toHaveBeenCalledWith('tsk_02');
  });

  it('switches to Dependency DAG view, highlights selection neighbors, and warns on cycles', () => {
    const onChangeViewMode = vi.fn();
    const onSelectTask = vi.fn();

    const { container, unmount } = render(
      <OverviewHarness
        tasks={SAMPLE_TASKS.slice(0, 4)}
        dependencies={ACYCLIC_DEPS}
        onChangeViewMode={onChangeViewMode}
        onSelectTask={onSelectTask}
      />,
    );

    const dagTab = screen.getByRole('tab', { name: 'Dependency DAG' });
    fireEvent.click(dagTab);
    expect(onChangeViewMode).toHaveBeenCalledWith('dag');
    expect(dagTab.getAttribute('aria-selected')).toBe('true');

    expect(screen.queryByText(/Cycle detected involving:/)).toBeNull();
    const svg = screen.getByRole('img', { name: 'Task dependency DAG' });
    expect(svg).toBeTruthy();

    const paths = Array.from(svg.querySelectorAll('path')).filter((p) =>
      p.hasAttribute('marker-end'),
    );
    expect(paths).toHaveLength(4);
    expect(paths.every((p) => p.getAttribute('marker-end') === 'url(#dag-arrow)')).toBe(true);

    expect(container.textContent).toContain('tsk_01 · 1/3');
    expect(container.textContent).toContain('tsk_02 · 2/4');
    expect(container.textContent).toContain('Schema migration');
    expect(container.textContent).toContain('in_progress · @api');

    // Click tsk_01 node group and verify selection dims non-related tsk_04
    const nodeGroups = Array.from(svg.querySelectorAll('g'));
    const tsk01Node = nodeGroups.find((g) => g.textContent?.includes('tsk_01'));
    const tsk04Node = nodeGroups.find((g) => g.textContent?.includes('tsk_04'));
    expect(tsk01Node).toBeTruthy();
    expect(tsk04Node).toBeTruthy();

    fireEvent.click(tsk01Node!);
    expect(onSelectTask).toHaveBeenCalledWith('tsk_01');
    expect((tsk04Node as SVGGElement).style.opacity).toBe('0.35');
    expect((tsk01Node as SVGGElement).style.opacity).toBe('1');

    unmount();

    // Render cyclic DAG directly
    const cyclicTasks = [
      makeTask('tsk_01', 'Alpha', { status: 'in_progress' }),
      makeTask('tsk_02', 'Beta', { status: 'blocked' }),
    ];
    const cyclicDeps = [makeDep('tsk_02', 'tsk_01'), makeDep('tsk_01', 'tsk_02')];

    render(
      <OverviewHarness
        tasks={cyclicTasks}
        dependencies={cyclicDeps}
        initialViewMode="dag"
      />,
    );

    expect(screen.getByText('Cycle detected involving: tsk_01, tsk_02')).toBeTruthy();
    const cyclicSvg = screen.getByRole('img', { name: 'Task dependency DAG' });
    const cyclicPaths = Array.from(cyclicSvg.querySelectorAll('path')).filter((p) =>
      p.hasAttribute('marker-end'),
    );
    expect(cyclicPaths).toHaveLength(2);
    expect(
      cyclicPaths.every((p) => p.getAttribute('marker-end') === 'url(#dag-arrow-cycle)'),
    ).toBe(true);
  });

  it('shows result_summary, expands selected task details, and triggers update_task unless in replay mode', () => {
    const onControlAction = vi.fn(async () => {});
    const task = makeTask('tsk_09', 'Polish dashboard', {
      status: 'in_progress',
      description: 'Verify live task transitions',
      verification_cmd: 'pnpm run test',
      result_summary: 'Ready for final check',
    });

    const { unmount } = render(
      <OverviewHarness
        tasks={[task]}
        dependencies={[]}
        onControlAction={onControlAction}
      />,
    );

    expect(screen.getByText('Summary: Ready for final check')).toBeTruthy();
    expect(screen.queryByText('Verify live task transitions')).toBeNull();

    fireEvent.click(screen.getByText('Polish dashboard'));
    expect(screen.getByText('Verify live task transitions')).toBeTruthy();
    expect(screen.getByText('pnpm run test')).toBeTruthy();

    const select = screen.getByLabelText('Update status for tsk_09') as HTMLSelectElement;
    expect(select.disabled).toBe(false);
    fireEvent.change(select, { target: { value: 'done' } });
    expect(onControlAction).toHaveBeenCalledWith({
      type: 'update_task',
      task_id: 'tsk_09',
      status: 'done',
    });

    unmount();

    render(
      <OverviewHarness
        tasks={[task]}
        dependencies={[]}
        initialSelectedTaskId="tsk_09"
        isReplayMode
        onControlAction={onControlAction}
      />,
    );
    expect((screen.getByLabelText('Update status for tsk_09') as HTMLSelectElement).disabled).toBe(
      true,
    );
  });
});
