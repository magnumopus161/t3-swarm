import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/preact';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { OverviewTab } from '../src/components/Overview/OverviewTab';
import { MembersTab } from '../src/components/Members/MembersTab';
import { FactoryTab } from '../src/components/Factory/FactoryTab';
import { DeliveryPipeline } from '../src/components/Factory/DeliveryPipeline';
import { partitionScreenshots } from '../src/utils/evidence';
import { McpAppTransport } from '../src/transport/mcp-app-transport';
import { WebTransport } from '../src/transport/web-transport';
import {
  EVENT_TYPES,
  type Artifact,
  type Critique,
  type Member,
  type MemberTelemetry,
  type MemoryEntry,
  type ProviderQuota,
  type SkillCatalogEntry,
  type StageGate,
  type Swarm,
  type SwarmStats,
  type SwarmV2Bundle,
  type SystemResources,
  type Task,
} from '../src/types/domain';

const SWARM_ID = 'swm_v2factory01';

function makeSwarm(overrides: Partial<Swarm> = {}): Swarm {
  return {
    swarm_id: SWARM_ID,
    title: 'Factory v2 Swarm',
    goal: 'Validate v2 dashboard features',
    status: 'active',
    repo_root: 'repo/t3-swarm',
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
    pipeline_template: 'trading_quant',
    cost_budget_usd: 10,
    token_budget: 100_000,
    quota_policy: {
      worker: [
        { provider: 'openai', model: 'gpt-5' },
        { provider: 'anthropic', model: 'claude-sonnet-4' },
      ],
    },
    ...overrides,
  };
}

function makeStats(): SwarmStats {
  return {
    members_total: 2,
    members_active: 2,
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
    bounce_alerts: 0,
  };
}

function makeMember(id: string, name: string, overrides: Partial<Member> = {}): Member {
  return {
    member_id: id,
    swarm_id: SWARM_ID,
    name,
    group_name: null,
    role: 'worker',
    state: 'active',
    workspace_mode: 'worktree',
    worktree_path: null,
    worktree_branch: null,
    has_unlanded_changes: false,
    provider: 'anthropic',
    model: 'claude-sonnet-4',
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
    ...overrides,
  };
}

const SAMPLE_GATES: StageGate[] = [
  {
    gate_id: 'gat_01',
    swarm_id: SWARM_ID,
    stage: 'spec',
    name: 'Architecture & Spec',
    status: 'passed',
    requires_human_approval: false,
    approved_by_human: false,
    required_cmd: null,
    evidence_artifact_id: null,
    checked_by_member_id: null,
    notes: 'Spec accepted',
    updated_at: '2026-12-28T15:01:00Z',
  },
  {
    gate_id: 'gat_02',
    swarm_id: SWARM_ID,
    stage: 'human_approval_gate',
    name: 'Human Sign-Off',
    status: 'pending',
    requires_human_approval: true,
    approved_by_human: false,
    required_cmd: null,
    evidence_artifact_id: null,
    checked_by_member_id: null,
    notes: 'Awaiting operator review',
    updated_at: '2026-12-28T15:02:00Z',
  },
  {
    gate_id: 'gat_03',
    swarm_id: SWARM_ID,
    stage: 'release_approval',
    name: 'Release Clearance',
    status: 'passed',
    requires_human_approval: true,
    approved_by_human: true,
    required_cmd: null,
    evidence_artifact_id: null,
    checked_by_member_id: null,
    notes: null,
    updated_at: '2026-12-28T15:03:00Z',
  },
];

const SAMPLE_ARTIFACTS: Artifact[] = [
  {
    artifact_id: 'art_shot_1',
    swarm_id: SWARM_ID,
    task_id: 'tsk_01',
    member_id: 'mem_ui',
    kind: 'screenshot',
    title: 'Overview dark theme',
    path_or_url: 'artifacts/overview.png',
    mime_type: 'image/png',
    caption: 'Stage gates rendered cleanly',
    metadata: {},
    event_seq: 12,
    created_at: '2026-12-28T15:04:00Z',
  },
  {
    artifact_id: 'art_proof_1',
    swarm_id: SWARM_ID,
    task_id: 'tsk_02',
    member_id: 'mem_prover',
    kind: 'proof_report',
    title: 'Auth invariant proof',
    path_or_url: 'artifacts/proof.md',
    mime_type: 'text/markdown',
    caption: 'Verus trust trail verified',
    metadata: {
      proven: 14,
      tested: 9,
      trusted_assumptions: ['tokio runtime scheduler', 'sqlite wal durability'],
    },
    event_seq: 15,
    created_at: '2026-12-28T15:05:00Z',
  },
];

const SAMPLE_TELEMETRY: MemberTelemetry[] = [
  {
    member_id: 'mem_low',
    member_name: 'builder',
    role: 'worker',
    provider: 'openai',
    model: 'gpt-5',
    turns: 4,
    input_tokens: 18_000,
    cache_read_tokens: 2_000,
    cache_write_tokens: 0,
    output_tokens: 1_500,
    reasoning_tokens: 0,
    total_tokens: 21_500,
    cache_hit_pct: 10,
    cost_usd: 0.42,
  },
  {
    member_id: 'mem_ok',
    member_name: 'reviewer',
    role: 'verifier',
    provider: 'anthropic',
    model: 'claude-sonnet-4',
    turns: 3,
    input_tokens: 4_000,
    cache_read_tokens: 16_000,
    cache_write_tokens: 0,
    output_tokens: 1_000,
    reasoning_tokens: 0,
    total_tokens: 21_000,
    cache_hit_pct: 80,
    cost_usd: 0.18,
  },
];

const SAMPLE_CRITIQUES: Critique[] = [
  {
    critique_id: 'crt_1',
    swarm_id: SWARM_ID,
    task_id: 'tsk_01',
    post_seq: 7,
    author_member_id: 'mem_ok',
    author_name: 'reviewer',
    target_member_id: 'mem_low',
    target_name: 'builder',
    stance: 'critique',
    severity: 'blocker',
    evidence_ref: 'src/auth.rs:42',
    claim: 'Missing CSRF header check on gate approval endpoint',
    repro_or_fix: 'Require X-T3-Swarm-Human: 1',
    round: 1,
    status: 'open',
    parent_critique_id: null,
    created_at: '2026-12-28T15:06:00Z',
    resolved_at: null,
  },
  {
    critique_id: 'crt_2',
    swarm_id: SWARM_ID,
    task_id: 'tsk_01',
    post_seq: 8,
    author_member_id: 'mem_low',
    author_name: 'builder',
    target_member_id: 'mem_ok',
    target_name: 'reviewer',
    stance: 'rebuttal',
    severity: 'minor',
    evidence_ref: 'src/http/api.rs:88',
    claim: 'Added header check and integration test',
    repro_or_fix: null,
    round: 2,
    status: 'rebutted',
    parent_critique_id: 'crt_1',
    created_at: '2026-12-28T15:07:00Z',
    resolved_at: null,
  },
];

const SAMPLE_QUOTAS: ProviderQuota[] = [
  {
    provider: 'openai',
    model: 'gpt-5',
    status: 'exhausted',
    reason: 'HTTP 429 rate limit',
    reset_at: '2099-01-01T00:00:00Z',
    scheduled_resume_task_id: null,
    updated_at: '2026-12-28T15:08:00Z',
  },
  {
    provider: 'anthropic',
    model: 'claude-sonnet-4',
    status: 'available',
    reason: null,
    reset_at: null,
    scheduled_resume_task_id: null,
    updated_at: '2026-12-28T15:08:00Z',
  },
];

const SAMPLE_MEMORIES: MemoryEntry[] = [
  {
    memory_id: 'memy_1',
    repo_scope: 't3-swarm',
    tier: 'lesson',
    title: 'PowerShell 5.1 syntax',
    content: 'Use semicolons instead of && on Windows PowerShell 5.1.',
    tags: ['windows', 'powershell'],
    touched_paths: [],
    verified_commit: '67a091d',
    confidence: 0.95,
    hit_count: 3,
    stale: false,
    source_swarm_id: SWARM_ID,
    created_at: '2026-12-28T15:00:00Z',
    updated_at: '2026-12-28T15:00:00Z',
  },
];

const SAMPLE_SKILLS: SkillCatalogEntry[] = [
  {
    skill_id: 'profile-prover',
    domain: 'verification',
    title: 'Formal Verification / PDD Prover',
    source_type: 'builtin_profile',
    source_uri: 'builtin://profiles',
    content_md: 'Verify invariants and mutants.',
    tags: ['pdd-kit', 'verus', 'lean'],
    recommended_role: 'verifier',
    recommended_model_tier: 'strong',
    installed_path: null,
    created_at: '2026-12-28T15:00:00Z',
    updated_at: '2026-12-28T15:00:00Z',
  },
];

function makeBundle(overrides: Partial<SwarmV2Bundle> = {}): SwarmV2Bundle {
  return {
    swarm_id: SWARM_ID,
    telemetry: {
      swarm_id: SWARM_ID,
      turns: 7,
      input_tokens: 22_000,
      cache_read_tokens: 18_000,
      cache_write_tokens: 0,
      output_tokens: 2_500,
      reasoning_tokens: 0,
      total_tokens: 42_500,
      cache_hit_pct: 45,
      total_cost_usd: 0.6,
      cost_budget_usd: 10,
      cost_budget_pct: 6,
      token_budget: 100_000,
      token_budget_pct: 42.5,
      by_member: SAMPLE_TELEMETRY,
      optimization_hints: [
        {
          code: 'low_cache_hit',
          severity: 'major',
          target_member: 'builder',
          message: 'Pin system prefix to lift cache hit rate above 40%.',
        },
      ],
    },
    artifacts: SAMPLE_ARTIFACTS,
    critiques: SAMPLE_CRITIQUES,
    checkpoints: [],
    stage_gates: SAMPLE_GATES,
    quotas: SAMPLE_QUOTAS,
    kv: [],
    memories: SAMPLE_MEMORIES,
    ...overrides,
  };
}

function makeTask(overrides: Partial<Task> = {}): Task {
  return {
    swarm_id: SWARM_ID,
    task_id: 'tsk_running',
    parent_task_id: null,
    title: 'Existing running task',
    description: null,
    status: 'in_progress',
    priority: 1,
    owner_member_id: null,
    reviewer_member_id: null,
    owned_paths: [],
    verification_cmd: null,
    attempt_count: 1,
    max_attempts: 3,
    blocked_reason: null,
    auto_blocked_by_dep: false,
    result_summary: null,
    metadata: {},
    created_at: '2026-12-28T15:00:00Z',
    updated_at: '2026-12-28T15:00:00Z',
    started_at: '2026-12-28T15:01:00Z',
    completed_at: null,
    ...overrides,
  };
}

const SAMPLE_RESOURCES: SystemResources = {
  logical_cpus: 12,
  physical_cpus: 6,
  total_ram_mb: 16384,
  available_ram_mb: 6144,
  ram_used_pct: 62.5,
  load_avg_1m: null,
  recommended_slots: {
    light_io: 8,
    medium_dev: 4,
    heavy_build: 1,
    heavy_lto_release: 1,
    max_total_agents: 6,
  },
  recommended_env: {
    CARGO_BUILD_JOBS: '2',
    NODE_OPTIONS: '--max-old-space-size=1024',
    RAYON_NUM_THREADS: '4',
  },
  pressure: 'normal',
};

describe('v2.0 Factory UI', () => {
  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
  });

  it('keeps EVENT_TYPES strictly at 17 canonical entries', () => {
    expect(EVENT_TYPES).toHaveLength(17);
  });

  it('renders Stage-Gate strip, PDD proof_report badge, and Screenshot timeline with zoom modal in OverviewTab', async () => {
    const onApproveStageGate = vi.fn().mockResolvedValue(undefined);
    const { container } = render(
      <OverviewTab
        swarm={makeSwarm()}
        stats={makeStats()}
        tasks={[]}
        dependencies={[]}
        members={[]}
        viewMode="checklist"
        selectedTaskId={null}
        v2Bundle={makeBundle()}
        onApproveStageGate={onApproveStageGate}
        onChangeViewMode={vi.fn()}
        onSelectTask={vi.fn()}
        onOpenBoardForTask={vi.fn()}
        onFocusMemberOnGraph={vi.fn()}
      />,
    );

    // PDD Proof Report badge summarizes proven / tested / trusted assumptions
    const proofBadge = screen.getByTestId('pdd-proof-badge');
    expect(within(proofBadge).getByText('PDD Proof Report')).toBeTruthy();
    expect(within(proofBadge).getByText('Auth invariant proof')).toBeTruthy();
    expect(within(proofBadge).getByText('Proven: 14')).toBeTruthy();
    expect(within(proofBadge).getByText('Tested: 9')).toBeTruthy();
    expect(within(proofBadge).getByText('Trusted: 2')).toBeTruthy();

    // Stage-Gate strip renders ordered gates and Approve Gate ONLY for pending human gate
    expect(screen.getByText('2/3 passed')).toBeTruthy();
    const specCard = container.querySelector('[data-gate-stage="spec"]')!;
    const humanCard = container.querySelector('[data-gate-stage="human_approval_gate"]')!;
    const approvedCard = container.querySelector('[data-gate-stage="release_approval"]')!;
    expect(specCard.getAttribute('data-gate-status')).toBe('passed');
    expect(humanCard.getAttribute('data-gate-status')).toBe('pending');
    expect(approvedCard.getAttribute('data-gate-status')).toBe('passed');
    expect(within(specCard as HTMLElement).queryByRole('button', { name: 'Approve Gate' })).toBeNull();
    expect(within(approvedCard as HTMLElement).queryByRole('button', { name: 'Approve Gate' })).toBeNull();
    expect(within(approvedCard as HTMLElement).getByText('Human approved')).toBeTruthy();
    expect(
      within(screen.getByRole('region', { name: 'Implementation readiness' })).getByText(
        /No implementation readiness gate is configured/,
      ),
    ).toBeTruthy();

    const approveBtn = within(humanCard as HTMLElement).getByRole('button', { name: 'Approve Gate' });
    fireEvent.click(approveBtn);
    await waitFor(() => {
      expect(onApproveStageGate).toHaveBeenCalledWith('gat_02');
    });

    // Screenshot timeline renders thumbnail from /api/v1/artifacts/{id}/file
    const thumbImg = screen.getByAltText('Overview dark theme') as HTMLImageElement;
    expect(thumbImg.getAttribute('src')).toBe('/api/v1/artifacts/art_shot_1/file');

    // Clicking opens zoom modal; Escape closes it
    const opener = screen.getByRole('button', { name: 'Inspect screenshot: Overview dark theme' });
    opener.focus();
    fireEvent.click(opener);
    expect(screen.getByRole('dialog', { name: 'Overview dark theme' })).toBeTruthy();
    const closePreview = screen.getByRole('button', { name: 'Close preview' });
    expect(document.activeElement).toBe(closePreview);
    fireEvent.keyDown(closePreview, { key: 'Tab', shiftKey: true });
    expect(document.activeElement).toBe(screen.getByRole('button', { name: 'Close' }));
    fireEvent.keyDown(document.activeElement!, { key: 'Tab' });
    expect(document.activeElement).toBe(closePreview);
    opener.focus();
    expect(document.activeElement).toBe(closePreview);
    fireEvent.keyDown(document.body, { key: 'Escape' });
    expect(screen.queryByRole('dialog', { name: 'Overview dark theme' })).toBeNull();
    expect(document.activeElement).toBe(opener);

    // Reopen and close via Close preview button
    fireEvent.click(screen.getByRole('button', { name: 'Inspect screenshot: Overview dark theme' }));
    fireEvent.click(screen.getByRole('button', { name: 'Close preview' }));
    expect(screen.queryByRole('dialog', { name: 'Overview dark theme' })).toBeNull();
  });

  it('does not combine current Factory gates with historical task replay', () => {
    render(
      <OverviewTab
        swarm={makeSwarm()}
        stats={makeStats()}
        tasks={[]}
        dependencies={[]}
        members={[]}
        viewMode="checklist"
        selectedTaskId={null}
        isReplayMode
        v2Bundle={makeBundle()}
        onRefreshV2Bundle={vi.fn()}
        onChangeViewMode={vi.fn()}
        onSelectTask={vi.fn()}
        onOpenBoardForTask={vi.fn()}
        onFocusMemberOnGraph={vi.fn()}
      />,
    );
    expect(screen.getByText(/not part of event replay/)).toBeTruthy();
    expect(screen.queryByRole('region', { name: 'Stage gates' })).toBeNull();
    expect(screen.queryByText('Human approved')).toBeNull();
    expect(screen.queryByRole('button', { name: 'Refresh gate status' })).toBeNull();
    expect(screen.queryByRole('region', { name: 'PDD Proof Report summary' })).toBeNull();
  });

  it('shows shared readiness waiting state, refresh, and leaves running task status intact', () => {
    const refresh = vi.fn();
    const readinessGate: StageGate = {
      ...SAMPLE_GATES[0],
      gate_id: 'gat_readiness',
      stage: 'implementation_readiness',
      name: 'Implementation readiness',
      status: 'pending',
      notes: 'Acceptance criteria need test evidence',
    };
    const runningTask = makeTask();
    render(
      <OverviewTab
        swarm={makeSwarm()}
        stats={makeStats()}
        tasks={[runningTask]}
        dependencies={[]}
        members={[]}
        viewMode="checklist"
        selectedTaskId={null}
        v2Bundle={makeBundle({ stage_gates: [readinessGate] })}
        onRefreshV2Bundle={refresh}
        onChangeViewMode={vi.fn()}
        onSelectTask={vi.fn()}
        onOpenBoardForTask={vi.fn()}
        onFocusMemberOnGraph={vi.fn()}
      />,
    );

    const readiness = screen.getByRole('region', { name: 'Implementation readiness' });
    expect(within(readiness).getByText(/Waiting for implementation readiness/)).toBeTruthy();
    expect(within(readiness).getByText(/New tasks stay pending/)).toBeTruthy();
    expect(within(readiness).getByRole('link', { name: 'View Stage Gates' }).getAttribute('href')).toBe('#stage-gates');
    expect(screen.getByText('in progress')).toBeTruthy();
    fireEvent.click(within(readiness).getByRole('button', { name: 'Refresh gate status' }));
    expect(refresh).toHaveBeenCalledOnce();
  });

  it('clears the wait only when the loaded readiness gate passes', () => {
    const readinessGate: StageGate = {
      ...SAMPLE_GATES[0],
      gate_id: 'gat_readiness',
      stage: 'implementation_readiness',
      name: 'Implementation readiness',
      status: 'passed',
    };
    render(
      <OverviewTab
        swarm={makeSwarm()}
        stats={makeStats()}
        tasks={[]}
        dependencies={[]}
        members={[]}
        viewMode="checklist"
        selectedTaskId={null}
        v2Bundle={makeBundle({ stage_gates: [readinessGate] })}
        onChangeViewMode={vi.fn()}
        onSelectTask={vi.fn()}
        onOpenBoardForTask={vi.fn()}
        onFocusMemberOnGraph={vi.fn()}
      />,
    );

    const readiness = screen.getByRole('region', { name: 'Implementation readiness' });
    expect(within(readiness).getByText(/Implementation readiness passed/)).toBeTruthy();
    expect(within(readiness).queryByText(/Waiting for implementation readiness/)).toBeNull();
  });

  it('keeps unavailable and unconfigured readiness states distinct, refreshes stale data, and offers retry', () => {
    const refresh = vi.fn();
    const { rerender } = render(
      <OverviewTab
        swarm={makeSwarm()}
        stats={makeStats()}
        tasks={[]}
        dependencies={[]}
        members={[]}
        viewMode="checklist"
        selectedTaskId={null}
        v2Bundle={null}
        v2Error="Network down"
        onRefreshV2Bundle={refresh}
        onChangeViewMode={vi.fn()}
        onSelectTask={vi.fn()}
        onOpenBoardForTask={vi.fn()}
        onFocusMemberOnGraph={vi.fn()}
      />,
    );

    let readiness = screen.getByRole('region', { name: 'Implementation readiness' });
    expect(within(readiness).getByText(/Readiness status is unavailable/)).toBeTruthy();
    expect(within(readiness).getByText(/Network down/)).toBeTruthy();

    const passedButStale: StageGate = {
      ...SAMPLE_GATES[0],
      gate_id: 'gat_readiness',
      stage: 'implementation_readiness',
      name: 'Implementation readiness',
      status: 'passed',
    };
    rerender(
      <OverviewTab
        swarm={makeSwarm()}
        stats={makeStats()}
        tasks={[]}
        dependencies={[]}
        members={[]}
        viewMode="checklist"
        selectedTaskId={null}
        v2Bundle={makeBundle({ stage_gates: [passedButStale] })}
        v2Error="Refresh timed out"
        onRefreshV2Bundle={refresh}
        onChangeViewMode={vi.fn()}
        onSelectTask={vi.fn()}
        onOpenBoardForTask={vi.fn()}
        onFocusMemberOnGraph={vi.fn()}
      />,
    );

    readiness = screen.getByRole('region', { name: 'Implementation readiness' });
    expect(within(readiness).getByText(/Readiness status is unavailable/)).toBeTruthy();
    expect(within(readiness).queryByText(/Implementation readiness passed/)).toBeNull();
    expect(within(screen.getByRole('region', { name: 'Stage gates' })).getByText('Status unknown')).toBeTruthy();

    rerender(
      <OverviewTab
        swarm={makeSwarm()}
        stats={makeStats()}
        tasks={[]}
        dependencies={[]}
        members={[]}
        viewMode="checklist"
        selectedTaskId={null}
        v2Bundle={makeBundle({ stage_gates: [passedButStale] })}
        v2Loading
        onRefreshV2Bundle={refresh}
        onChangeViewMode={vi.fn()}
        onSelectTask={vi.fn()}
        onOpenBoardForTask={vi.fn()}
        onFocusMemberOnGraph={vi.fn()}
      />,
    );

    readiness = screen.getByRole('region', { name: 'Implementation readiness' });
    expect(within(readiness).getByText(/previous result is not confirmed/)).toBeTruthy();
    expect(within(readiness).queryByText(/Implementation readiness passed/)).toBeNull();
    expect(within(screen.getByRole('region', { name: 'Stage gates' })).getByText('Status unknown')).toBeTruthy();

    rerender(
      <OverviewTab
        swarm={makeSwarm()}
        stats={makeStats()}
        tasks={[]}
        dependencies={[]}
        members={[]}
        viewMode="checklist"
        selectedTaskId={null}
        v2Bundle={makeBundle({ stage_gates: [] })}
        onRefreshV2Bundle={refresh}
        onChangeViewMode={vi.fn()}
        onSelectTask={vi.fn()}
        onOpenBoardForTask={vi.fn()}
        onFocusMemberOnGraph={vi.fn()}
      />,
    );

    readiness = screen.getByRole('region', { name: 'Implementation readiness' });
    expect(within(readiness).getByText(/No implementation readiness gate is configured/)).toBeTruthy();
    fireEvent.click(within(readiness).getByRole('button', { name: 'Refresh gate status' }));
    expect(refresh).toHaveBeenCalledOnce();
  });

  it('renders profile_id, spawn_depth, and cache hit warning styling in MembersTab', () => {
    const members: Member[] = [
      makeMember('mem_low', 'builder', {
        profile_id: 'profile-backend-rust',
        spawn_depth: 1,
      }),
      makeMember('mem_ok', 'reviewer', {
        role: 'verifier',
        profile_id: 'profile-critic',
        spawn_depth: 2,
      }),
    ];

    render(
      <MembersTab
        members={members}
        tasks={[]}
        filterGroup={null}
        isReplayMode={false}
        busy={false}
        memberTelemetry={SAMPLE_TELEMETRY}
        onFilterGroupChange={vi.fn()}
        onOpenBoardForMember={vi.fn()}
        onOpenTask={vi.fn()}
        onFocusOnGraph={vi.fn()}
        onOpenThreadLink={vi.fn().mockResolvedValue(undefined)}
        onControlAction={vi.fn().mockResolvedValue(undefined)}
      />,
    );

    expect(screen.getByText('profile-backend-rust')).toBeTruthy();
    expect(screen.getByText('d1')).toBeTruthy();
    expect(screen.getByText('profile-critic')).toBeTruthy();
    expect(screen.getByText('d2')).toBeTruthy();

    const lowCachePill = screen.getByText(/21\.5k tok · \$0\.420 · 10% cache/);
    expect(lowCachePill.getAttribute('data-cache-warning')).toBe('true');

    const okCachePill = screen.getByText(/21\.0k tok · \$0\.180 · 80% cache/);
    expect(okCachePill.getAttribute('data-cache-warning')).toBeNull();
  });

  it('renders FactoryTab telemetry, critiques with evidence_ref, memory/skills search, and quotas', async () => {
    const onSearchMemory = vi.fn().mockResolvedValue(SAMPLE_MEMORIES);
    const onSearchSkills = vi.fn().mockResolvedValue(SAMPLE_SKILLS);
    const onListQuotas = vi.fn().mockResolvedValue(SAMPLE_QUOTAS);

    render(
      <FactoryTab
        swarm={makeSwarm()}
        bundle={makeBundle()}
        onSearchMemory={onSearchMemory}
        onSearchSkills={onSearchSkills}
        onListQuotas={onListQuotas}
      />,
    );

    // Telemetry totals, budget bars, breakdown table, and optimization hint
    expect(screen.getByText('$0.600')).toBeTruthy();
    expect(screen.getByText('45%')).toBeTruthy();
    expect(screen.getByText('42.5k')).toBeTruthy();
    expect(screen.getByRole('progressbar', { name: 'Cost budget' })).toBeTruthy();
    expect(screen.getByRole('progressbar', { name: 'Token budget' })).toBeTruthy();
    expect(screen.getByRole('table', { name: 'Per-member telemetry breakdown' })).toBeTruthy();
    expect(screen.getByText('Pin system prefix to lift cache hit rate above 40%.')).toBeTruthy();

    // Debate & Critiques with stance, severity, status, claim, target, and evidence_ref chip
    expect(screen.getByText('critique')).toBeTruthy();
    expect(screen.getByText('blocker')).toBeTruthy();
    expect(screen.getByText('src/auth.rs:42')).toBeTruthy();
    expect(screen.getByText('Missing CSRF header check on gate approval endpoint')).toBeTruthy();
    expect(screen.getByText('rebuttal')).toBeTruthy();
    expect(screen.getByText('src/http/api.rs:88')).toBeTruthy();

    // Initial mount calls memory, skills, and quota loaders
    await waitFor(() => {
      expect(onSearchMemory).toHaveBeenCalledWith('', undefined);
      expect(onSearchSkills).toHaveBeenCalledWith('');
      expect(onListQuotas).toHaveBeenCalledTimes(1);
    });

    expect(screen.getByText('PowerShell 5.1 syntax')).toBeTruthy();
    expect(screen.getByText('Formal Verification / PDD Prover')).toBeTruthy();
    expect(screen.getByText('verification')).toBeTruthy();
    expect(screen.getByText('builtin_profile')).toBeTruthy();
    expect(screen.getByText('pdd-kit')).toBeTruthy();

    // Search memory FTS5
    const memInput = screen.getByLabelText('Search memory');
    fireEvent.input(memInput, { target: { value: 'PowerShell' } });
    fireEvent.submit(memInput.closest('form')!);
    await waitFor(() => {
      expect(onSearchMemory).toHaveBeenCalledWith('PowerShell', undefined);
    });

    // Search skills catalog
    const skillInput = screen.getByLabelText('Search skills');
    fireEvent.input(skillInput, { target: { value: 'prover' } });
    fireEvent.submit(skillInput.closest('form')!);
    await waitFor(() => {
      expect(onSearchSkills).toHaveBeenCalledWith('prover');
    });

    // Quotas & Failover cards
    const quotasRegion = screen.getByRole('region', { name: 'Quotas and failover' });
    expect(within(quotasRegion).getByText('exhausted')).toBeTruthy();
    expect(within(quotasRegion).getByText('Cooldown active')).toBeTruthy();
    const gptQuotaCard = within(quotasRegion).getByText('openai/gpt-5').closest('article')!;
    expect(within(gptQuotaCard).getByText('Fallback')).toBeTruthy();
    expect(within(gptQuotaCard).getByText('anthropic/claude-sonnet-4')).toBeTruthy();
    expect(within(gptQuotaCard).getByText(/2099-01-01T00:00:00Z/)).toBeTruthy();
    expect(within(quotasRegion).getByText('Ready')).toBeTruthy();
  });

  it('counts only open root critiques in Debate header (ignores historical open rebuttals)', () => {
    const resolvedWithLegacyOpenRebuttal: Critique[] = [
      { ...SAMPLE_CRITIQUES[0], status: 'resolved' },
      { ...SAMPLE_CRITIQUES[1], status: 'open' },
    ];
    render(
      <FactoryTab
        swarm={makeSwarm()}
        bundle={{ ...makeBundle(), critiques: resolvedWithLegacyOpenRebuttal }}
        onSearchMemory={vi.fn().mockResolvedValue([])}
        onSearchSkills={vi.fn().mockResolvedValue([])}
        onListQuotas={vi.fn().mockResolvedValue([])}
      />,
    );
    expect(screen.getByText('0 open / 2 total')).toBeTruthy();
  });

  it('implements WebTransport v2 endpoints with 404 fallback, approval header, human token meta, and safe unwrapping', async () => {
    const meta = document.createElement('meta');
    meta.name = 't3-swarm-human-token';
    meta.content = 'human-session-tok-123';
    document.head.appendChild(meta);

    const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      if (url.endsWith('/v2')) {
        return new Response('not found', { status: 404, statusText: 'Not Found' });
      }
      if (url.endsWith('/gates/gat_02/approve') && init?.method === 'POST') {
        const headers = init.headers as Record<string, string>;
        expect(headers['X-T3-Swarm-Human']).toBe('1');
        expect(headers['X-T3-Swarm-Human-Token']).toBe('human-session-tok-123');
        expect(headers['Content-Type']).toBe('application/json');
        expect(JSON.parse(String(init.body))).toEqual({ status: 'passed' });
        return new Response(JSON.stringify({ ok: true }), {
          status: 200,
          headers: { 'Content-Type': 'application/json' },
        });
      }
      if (url.includes('/api/v1/memory/search')) {
        return new Response(JSON.stringify({ memories: SAMPLE_MEMORIES }), {
          status: 200,
          headers: { 'Content-Type': 'application/json' },
        });
      }
      if (url.includes('/api/v1/skills')) {
        return new Response(JSON.stringify({ skills: SAMPLE_SKILLS, next_offset: 50 }), {
          status: 200,
          headers: { 'Content-Type': 'application/json' },
        });
      }
      if (url.endsWith('/api/v1/quotas')) {
        return new Response(JSON.stringify({ quotas: SAMPLE_QUOTAS }), {
          status: 200,
          headers: { 'Content-Type': 'application/json' },
        });
      }
      return new Response('missing', { status: 404, statusText: 'Not Found' });
    });

    const originalFetch = globalThis.fetch;
    globalThis.fetch = fetchMock as unknown as typeof fetch;

    const transport = new WebTransport({ baseUrl: 'http://127.0.0.1:4731', token: 'tok' });
    try {
      expect(await transport.getV2Bundle(SWARM_ID)).toBeNull();
      expect(await transport.approveStageGate(SWARM_ID, 'gat_02')).toEqual({ ok: true });
      expect(await transport.searchMemory('PowerShell')).toEqual(SAMPLE_MEMORIES);
      expect(await transport.searchSkills('prover')).toEqual(SAMPLE_SKILLS);
      expect(await transport.searchSkillsPage('prover', { limit: 50 })).toEqual({
        skills: SAMPLE_SKILLS,
        next_offset: 50,
      });
      expect(await transport.listQuotas()).toEqual(SAMPLE_QUOTAS);
      expect(transport.getArtifactFileUrl('art_shot_1')).toBe(
        'http://127.0.0.1:4731/api/v1/artifacts/art_shot_1/file?token=tok',
      );
      expect(await transport.getSystemResources()).toBeNull();
    } finally {
      meta.remove();
      transport.dispose();
      globalThis.fetch = originalFetch;
    }
  });

  it('renders Host Resources & Concurrency card with slots, env chips, pressure badge, copy env, and 404/offline fallback', async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, 'clipboard', {
      value: { writeText },
      configurable: true,
    });

    const onGetSystemResources = vi.fn().mockResolvedValue(SAMPLE_RESOURCES);
    const { unmount } = render(
      <FactoryTab
        swarm={makeSwarm()}
        bundle={makeBundle()}
        onSearchMemory={vi.fn().mockResolvedValue([])}
        onSearchSkills={vi.fn().mockResolvedValue([])}
        onListQuotas={vi.fn().mockResolvedValue([])}
        onGetSystemResources={onGetSystemResources}
      />,
    );

    const section = screen.getByRole('region', { name: 'Host resources and concurrency' });
    await waitFor(() => {
      expect(within(section).getByText('normal pressure')).toBeTruthy();
    });

    expect(within(section).getByText('6c / 12t')).toBeTruthy();
    expect(within(section).getByText('6.0 GB free of 16.0 GB')).toBeTruthy();
    expect(within(section).getByText('1m load: n/a')).toBeTruthy();
    expect(within(section).getByText('Balanced load')).toBeTruthy();

    const ramBar = within(section).getByRole('progressbar', { name: 'Host memory usage' });
    expect(ramBar.getAttribute('aria-valuenow')).toBe('63');

    const slotsRegion = within(section).getByLabelText('Recommended concurrency slots');
    expect(within(slotsRegion).getByText('Light I/O')).toBeTruthy();
    expect(within(slotsRegion).getByText('8')).toBeTruthy();
    expect(within(slotsRegion).getByText('Medium Dev')).toBeTruthy();
    expect(within(slotsRegion).getByText('4')).toBeTruthy();
    expect(within(slotsRegion).getByText('Heavy Build')).toBeTruthy();
    expect(within(slotsRegion).getByText('LTO Release')).toBeTruthy();
    expect(within(slotsRegion).getByText('Max Total')).toBeTruthy();
    expect(within(slotsRegion).getByText('6')).toBeTruthy();

    expect(within(section).getByText('CARGO_BUILD_JOBS=2')).toBeTruthy();
    expect(within(section).getByText('NODE_OPTIONS=--max-old-space-size=1024')).toBeTruthy();
    expect(within(section).getByText('RAYON_NUM_THREADS=4')).toBeTruthy();

    fireEvent.click(within(section).getByRole('button', { name: 'Copy env' }));
    await waitFor(() => {
      expect(writeText).toHaveBeenCalledWith(
        'CARGO_BUILD_JOBS=2\nNODE_OPTIONS=--max-old-space-size=1024\nRAYON_NUM_THREADS=4',
      );
    });

    unmount();

    // 404 / null fallback shows calm muted note (not an error alert)
    const { unmount: unmountNull } = render(
      <FactoryTab
        swarm={makeSwarm()}
        bundle={makeBundle()}
        onSearchMemory={vi.fn().mockResolvedValue([])}
        onSearchSkills={vi.fn().mockResolvedValue([])}
        onListQuotas={vi.fn().mockResolvedValue([])}
        onGetSystemResources={vi.fn().mockResolvedValue(null)}
      />,
    );
    await waitFor(() => {
      expect(
        screen.getByText(
          'Host resource telemetry unavailable (requires a daemon exposing /api/v1/system/resources).',
        ),
      ).toBeTruthy();
    });
    expect(screen.queryByRole('alert')).toBeNull();
    unmountNull();

    // Offline / rejected fetch falls back cleanly with no alert banner
    render(
      <FactoryTab
        swarm={makeSwarm()}
        bundle={makeBundle()}
        onSearchMemory={vi.fn().mockResolvedValue([])}
        onSearchSkills={vi.fn().mockResolvedValue([])}
        onListQuotas={vi.fn().mockResolvedValue([])}
        onGetSystemResources={vi.fn().mockRejectedValue(new Error('Network down'))}
      />,
    );
    await waitFor(() => {
      expect(
        screen.getByText(
          'Host resource telemetry unavailable (requires a daemon exposing /api/v1/system/resources).',
        ),
      ).toBeTruthy();
    });
    expect(screen.queryByRole('alert')).toBeNull();
  });

  it('fetches /api/v1/system/resources in WebTransport and returns null safely in McpAppTransport', async () => {
    const fetchMock = vi.fn(async (input: RequestInfo | URL) => {
      const url = String(input);
      if (url.endsWith('/api/v1/system/resources')) {
        return new Response(JSON.stringify({ ...SAMPLE_RESOURCES, load_avg_1m: 1.25 }), {
          status: 200,
          headers: { 'Content-Type': 'application/json' },
        });
      }
      return new Response('missing', { status: 404, statusText: 'Not Found' });
    });
    const originalFetch = globalThis.fetch;
    globalThis.fetch = fetchMock as unknown as typeof fetch;

    const web = new WebTransport({ baseUrl: 'http://127.0.0.1:4731', token: 'tok' });
    const mcp = new McpAppTransport();
    try {
      const data = await web.getSystemResources();
      expect(data?.load_avg_1m).toBe(1.25);
      expect(data?.recommended_slots.heavy_build).toBe(1);
      expect(data?.recommended_env.CARGO_BUILD_JOBS).toBe('2');

      const callsBefore = fetchMock.mock.calls.length;
      expect(await mcp.getSystemResources()).toBeNull();
      expect(fetchMock.mock.calls.length).toBe(callsBefore);
    } finally {
      web.dispose();
      mcp.dispose();
      globalThis.fetch = originalFetch;
    }
  });

  it('clamps nested critique thread indentation depth at 3', () => {
    const deepCritiques: Critique[] = [
      { ...SAMPLE_CRITIQUES[0], critique_id: 'c0', parent_critique_id: null },
      { ...SAMPLE_CRITIQUES[1], critique_id: 'c1', parent_critique_id: 'c0', stance: 'rebuttal' },
      { ...SAMPLE_CRITIQUES[1], critique_id: 'c2', parent_critique_id: 'c1', stance: 'rebuttal' },
      { ...SAMPLE_CRITIQUES[1], critique_id: 'c3', parent_critique_id: 'c2', stance: 'rebuttal' },
      { ...SAMPLE_CRITIQUES[1], critique_id: 'c4', parent_critique_id: 'c3', stance: 'ruling' },
    ];
    const { container } = render(
      <FactoryTab
        swarm={makeSwarm()}
        bundle={{ ...makeBundle(), critiques: deepCritiques }}
        onSearchMemory={vi.fn().mockResolvedValue([])}
        onSearchSkills={vi.fn().mockResolvedValue([])}
        onListQuotas={vi.fn().mockResolvedValue([])}
      />,
    );
    const depths = Array.from(container.querySelectorAll('[data-critique-depth]')).map((el) =>
      el.getAttribute('data-critique-depth'),
    );
    expect(depths).toEqual(['0', '1', '2', '3', '3']);
  });

  it('renders Before / After matrix by desktop/mobile while keeping unslotted screenshots in Visual Timeline, and shows zoom badge + how_to_test', () => {
    const artifacts: Artifact[] = [
      {
        ...SAMPLE_ARTIFACTS[0],
        artifact_id: 'art_ba_1',
        task_id: 'tsk_ui',
        title: 'Header before desktop',
        metadata: {
          slot: 'BEFORE',
          viewport: 'DESKTOP',
          comparison_group: 'Header Redesign',
          how_to_test: 'Open /overview at 1280px and check header contrast',
        },
      },
      {
        ...SAMPLE_ARTIFACTS[0],
        artifact_id: 'art_ba_2',
        task_id: 'tsk_ui',
        title: 'Header after desktop',
        metadata: {
          slot: 'after',
          viewport: 'desktop',
          comparison_group: 'Header Redesign',
        },
      },
      {
        ...SAMPLE_ARTIFACTS[0],
        artifact_id: 'art_ba_3',
        task_id: 'tsk_ui',
        title: 'Header after mobile',
        metadata: {
          slot: 'after',
          viewport: 'mobile',
          comparison_group: 'Header Redesign',
        },
      },
      {
        ...SAMPLE_ARTIFACTS[0],
        artifact_id: 'art_timeline_only',
        task_id: 'tsk_other',
        title: 'Timeline snapshot',
        metadata: {},
      },
    ];

    render(
      <OverviewTab
        swarm={makeSwarm()}
        stats={makeStats()}
        tasks={[]}
        dependencies={[]}
        members={[]}
        viewMode="checklist"
        selectedTaskId={null}
        v2Bundle={makeBundle({ artifacts })}
        onChangeViewMode={vi.fn()}
        onSelectTask={vi.fn()}
        onOpenBoardForTask={vi.fn()}
        onFocusMemberOnGraph={vi.fn()}
      />,
    );

    const matrixSection = screen.getByRole('region', { name: 'Before and after visual comparison' });
    expect(within(matrixSection).getByText('Header Redesign')).toBeTruthy();
    expect(within(matrixSection).getByText('Desktop')).toBeTruthy();
    expect(within(matrixSection).getByText('Mobile')).toBeTruthy();
    expect(within(matrixSection).getByText('No before image')).toBeTruthy();
    expect(within(matrixSection).queryByText('Timeline snapshot')).toBeNull();

    const timelineSection = screen.getByRole('region', { name: 'Visual screenshot timeline' });
    expect(within(timelineSection).getByText('Timeline snapshot')).toBeTruthy();
    expect(within(timelineSection).queryByText('Header before desktop')).toBeNull();

    fireEvent.click(
      within(matrixSection).getByRole('button', {
        name: 'Inspect before Desktop screenshot: Header before desktop',
      }),
    );
    const dialog = screen.getByRole('dialog', { name: 'Header before desktop' });
    expect(within(dialog).getByText('BEFORE · DESKTOP')).toBeTruthy();
    expect(within(dialog).getByText('Open /overview at 1280px and check header contrast')).toBeTruthy();
    expect(within(dialog).getByText('1/4')).toBeTruthy();

    fireEvent.click(within(dialog).getByRole('button', { name: 'Next' }));
    expect(screen.getByRole('dialog', { name: 'Header after desktop' })).toBeTruthy();
    fireEvent.click(screen.getByRole('button', { name: 'Next' }));
    const mobileDialog = screen.getByRole('dialog', { name: 'Header after mobile' });
    expect(within(mobileDialog).getByText('AFTER · MOBILE')).toBeTruthy();
  });

  it('displays task Evidence Dossier (Scope, Implementation, How to Test, artifact chips) in Checklist and Kanban', () => {
    const task = makeTask({
      task_id: 'tsk_dos',
      title: 'Evidence matrix task',
      stage: 'implementation',
      result_summary: [
        '## Scope',
        'Add paired visual evidence view.',
        '## Implementation & Tradeoffs',
        'Keep unslotted shots in Visual Timeline for backwards compatibility.',
        '## How to Test',
        'pnpm test tests/v2-factory.test.tsx',
      ].join('\n'),
    });
    const artifacts: Artifact[] = [
      {
        ...SAMPLE_ARTIFACTS[0],
        artifact_id: 'art_dos_before',
        task_id: 'tsk_dos',
        title: 'Matrix before desktop',
        metadata: { slot: 'before', viewport: 'desktop' },
      },
      {
        ...SAMPLE_ARTIFACTS[0],
        artifact_id: 'art_dos_after',
        task_id: 'tsk_dos',
        title: 'Matrix after desktop',
        metadata: { slot: 'after', viewport: 'desktop' },
      },
      {
        ...SAMPLE_ARTIFACTS[1],
        artifact_id: 'art_dos_report',
        task_id: 'tsk_dos',
        kind: 'test_report',
        title: 'Vitest output',
        metadata: {},
      },
    ];

    const onSelectTask = vi.fn();
    const { rerender } = render(
      <OverviewTab
        swarm={makeSwarm()}
        stats={makeStats()}
        tasks={[task]}
        dependencies={[]}
        members={[]}
        viewMode="checklist"
        selectedTaskId="tsk_dos"
        v2Bundle={makeBundle({ artifacts })}
        onChangeViewMode={vi.fn()}
        onSelectTask={onSelectTask}
        onOpenBoardForTask={vi.fn()}
        onFocusMemberOnGraph={vi.fn()}
      />,
    );

    expect(screen.getByText('Evidence Dossier')).toBeTruthy();
    expect(screen.getByText('Add paired visual evidence view.')).toBeTruthy();
    expect(
      screen.getByText('Keep unslotted shots in Visual Timeline for backwards compatibility.'),
    ).toBeTruthy();
    expect(screen.getByText('pnpm test tests/v2-factory.test.tsx')).toBeTruthy();
    expect(screen.getByText('Vitest output')).toBeTruthy();
    expect(screen.getByText('test_report')).toBeTruthy();

    // Clicking a dossier thumbnail opens the zoom dialog without collapsing the task
    const dossierPanel = screen.getByText('Evidence Dossier').parentElement!;
    fireEvent.click(
      within(dossierPanel).getByRole('button', {
        name: 'Inspect before Desktop screenshot: Matrix before desktop',
      }),
    );
    expect(onSelectTask).not.toHaveBeenCalled();
    expect(screen.getByRole('dialog', { name: 'Matrix before desktop' })).toBeTruthy();
    fireEvent.keyDown(document.body, { key: 'Escape' });

    // Switching to Kanban shows task pills on card and Selected task evidence dossier panel below
    rerender(
      <OverviewTab
        swarm={makeSwarm()}
        stats={makeStats()}
        tasks={[task]}
        dependencies={[]}
        members={[]}
        viewMode="kanban"
        selectedTaskId="tsk_dos"
        v2Bundle={makeBundle({ artifacts })}
        onChangeViewMode={vi.fn()}
        onSelectTask={onSelectTask}
        onOpenBoardForTask={vi.fn()}
        onFocusMemberOnGraph={vi.fn()}
      />,
    );
    const selectedPanel = screen.getByRole('region', { name: 'Selected task evidence dossier' });
    expect(within(selectedPanel).getByText('Add paired visual evidence view.')).toBeTruthy();
    expect(within(selectedPanel).getByText('pnpm test tests/v2-factory.test.tsx')).toBeTruthy();
    expect(within(selectedPanel).getByText('Vitest output')).toBeTruthy();
  });

  it('does not pair screenshots from different tasks that share a group name', () => {
    const before: Artifact = {
      ...SAMPLE_ARTIFACTS[0],
      artifact_id: 'art_task_1',
      task_id: 'tsk_1',
      metadata: { slot: 'before', viewport: 'desktop', comparison_group: 'Reader' },
    };
    const after: Artifact = {
      ...before,
      artifact_id: 'art_task_2',
      task_id: 'tsk_2',
      metadata: { ...before.metadata, slot: 'after' },
    };
    const { groups } = partitionScreenshots([before, after]);
    expect(groups).toHaveLength(2);
    expect(groups[0].rows[0]).toMatchObject({ before, after: null });
    expect(groups[1].rows[0]).toMatchObject({ before: null, after });
  });

  it('displays linked evidence on Stage Gates and DeliveryPipeline and retains focus through refresh', () => {
    const task = makeTask({
      task_id: 'tsk_gate',
      title: 'Gate UI task',
      stage: 'qa',
      verification_cmd: 'pnpm run build',
    });
    const artifacts: Artifact[] = [
      {
        ...SAMPLE_ARTIFACTS[0],
        artifact_id: 'art_gate_shot',
        task_id: 'tsk_gate',
        title: 'QA after desktop',
        metadata: {
          slot: 'after',
          viewport: 'desktop',
          how_to_test: 'Check QA screenshot at 1280px',
        },
      },
    ];
    const gates: StageGate[] = [
      {
        ...SAMPLE_GATES[0],
        gate_id: 'gat_qa',
        stage: 'qa',
        name: 'QA Review',
        status: 'pending',
        requires_human_approval: true,
        approved_by_human: false,
        required_cmd: 'pnpm test',
        evidence_artifact_id: 'art_gate_shot',
      },
      {
        ...SAMPLE_GATES[0],
        gate_id: 'gat_build',
        stage: 'build',
        name: 'Build Verification',
        status: 'passed',
        required_cmd: 'cargo check',
        evidence_artifact_id: null,
      },
    ];
    const bundle = makeBundle({ artifacts, stage_gates: gates });

    const approve = vi.fn().mockResolvedValue(undefined);
    const overview = (loading: boolean) => (
      <OverviewTab
        swarm={makeSwarm()}
        stats={makeStats()}
        tasks={[task]}
        dependencies={[]}
        members={[]}
        viewMode="checklist"
        selectedTaskId={null}
        v2Bundle={bundle}
        v2Loading={loading}
        onApproveStageGate={approve}
        onChangeViewMode={vi.fn()}
        onSelectTask={vi.fn()}
        onOpenBoardForTask={vi.fn()}
        onFocusMemberOnGraph={vi.fn()}
      />
    );
    const { unmount, rerender } = render(overview(false));

    const gatesRegion = screen.getByRole('region', { name: 'Stage gates' });
    const qaCard = gatesRegion.querySelector('[data-gate-stage="qa"]') as HTMLElement;
    expect(within(qaCard).getByText('QA after desktop')).toBeTruthy();
    expect(within(qaCard).getByText('screenshot')).toBeTruthy();
    expect(within(qaCard).getByText('Before/After')).toBeTruthy();
    expect(within(qaCard).getByText('How to Test')).toBeTruthy();
    expect(within(qaCard).getByText('Check QA screenshot at 1280px')).toBeTruthy();
    const opener = within(qaCard).getByRole('button', { name: /QA after desktop/ });
    opener.focus();
    fireEvent.click(opener);
    expect(screen.getByRole('dialog', { name: 'QA after desktop' })).toBeTruthy();
    rerender(overview(true));
    fireEvent.keyDown(document.body, { key: 'Escape' });
    expect(document.activeElement).toBe(opener);
    const approveButton = within(qaCard).getByRole('button', { name: 'Approve Gate' });
    expect(approveButton.getAttribute('aria-disabled')).toBe('true');
    fireEvent.click(approveButton);
    expect(approve).not.toHaveBeenCalled();
    rerender(overview(false));
    fireEvent.click(approveButton);
    expect(approve).toHaveBeenCalledWith('gat_qa');
    unmount();

    render(<DeliveryPipeline bundle={bundle} loading={false} error={null} tasks={[task]} />);
    const pipeline = screen.getByRole('region', { name: 'Delivery pipeline' });
    expect(within(pipeline).getByText(/Evidence · QA after desktop/)).toBeTruthy();
    expect(within(pipeline).getByText('screenshot')).toBeTruthy();
    expect(within(pipeline).getByText('Before/After')).toBeTruthy();
    expect(within(pipeline).getByText('Check QA screenshot at 1280px')).toBeTruthy();
    // Build gate falls back to required_cmd once (not duplicated)
    expect(within(pipeline).getAllByText('cargo check')).toHaveLength(1);
  });

  it('prompts for X-T3-Swarm-Human-Passphrase when passphrase meta is required', async () => {
    const meta = document.createElement('meta');
    meta.name = 't3-swarm-human-passphrase-required';
    meta.content = '1';
    document.head.appendChild(meta);
    const promptSpy = vi.spyOn(window, 'prompt').mockReturnValue('my-secret-pass');
    const fetchMock = vi.fn(async (_input: RequestInfo | URL, init?: RequestInit) => {
      const headers = init?.headers as Record<string, string>;
      expect(headers['X-T3-Swarm-Human']).toBe('1');
      expect(headers['X-T3-Swarm-Human-Passphrase']).toBe('my-secret-pass');
      expect(headers['X-T3-Swarm-Human-Token']).toBeUndefined();
      return new Response(JSON.stringify({ ok: true }), {
        status: 200,
        headers: { 'Content-Type': 'application/json' },
      });
    });
    const originalFetch = globalThis.fetch;
    globalThis.fetch = fetchMock as unknown as typeof fetch;
    const transport = new WebTransport({ baseUrl: 'http://127.0.0.1:4731', token: 'tok' });
    try {
      expect(await transport.approveStageGate(SWARM_ID, 'gat_02')).toEqual({ ok: true });
      expect(promptSpy).toHaveBeenCalledOnce();
    } finally {
      meta.remove();
      promptSpy.mockRestore();
      transport.dispose();
      globalThis.fetch = originalFetch;
    }
  });

  it('renders exactly one Skills Load more button and paginates the last submitted query', async () => {
    const onSearchSkillsPage = vi
      .fn()
      .mockResolvedValueOnce({ skills: SAMPLE_SKILLS, next_offset: 50 })
      .mockResolvedValueOnce({ skills: [], next_offset: null });

    render(
      <FactoryTab
        swarm={makeSwarm()}
        bundle={makeBundle()}
        onSearchMemory={vi.fn().mockResolvedValue(SAMPLE_MEMORIES)}
        onSearchSkills={vi.fn().mockResolvedValue([])}
        onSearchSkillsPage={onSearchSkillsPage}
        onListQuotas={vi.fn().mockResolvedValue([])}
      />,
    );

    const loadButtons = await screen.findAllByRole('button', { name: 'Load more' });
    expect(loadButtons).toHaveLength(1);

    // Editing the input without submitting must NOT change the query passed by Load more
    fireEvent.input(screen.getByLabelText('Search skills'), { target: { value: 'draft-only' } });
    fireEvent.click(loadButtons[0]);
    await waitFor(() => {
      expect(onSearchSkillsPage).toHaveBeenNthCalledWith(2, '', { limit: 50, offset: 50 });
    });
  });
});
