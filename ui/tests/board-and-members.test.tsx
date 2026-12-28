import { useState } from 'preact/hooks';
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from '@testing-library/preact';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { BoardTab } from '../src/components/Board/BoardTab';
import { MembersTab } from '../src/components/Members/MembersTab';
import type { BoardFilterState, MemberFilterGroup } from '../src/state/store';
import type { ControlAction } from '../src/types/api';
import type { BoardPost, Member, PostKind, Task, TaskId } from '../src/types/domain';

const SWARM_ID = 'swm_0123456789ab';

const DEFAULT_FILTER: BoardFilterState = {
  query: '',
  from: null,
  to: null,
  kinds: [],
  taskId: null,
};

function makeMember(id: string, name: string, overrides: Partial<Member> = {}): Member {
  return {
    member_id: id,
    swarm_id: SWARM_ID,
    name,
    group_name: null,
    role: 'worker',
    state: 'active',
    workspace_mode: 'shared',
    worktree_path: null,
    worktree_branch: null,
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
    ...overrides,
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

function makePost(seq: number, overrides: Partial<BoardPost> = {}): BoardPost {
  return {
    swarm_id: SWARM_ID,
    post_seq: seq,
    author_member_id: 'mem_api',
    author_label: '@api',
    kind: 'update',
    body: `Post #${seq}`,
    task_id: null,
    reply_to_seq: null,
    mentions: [],
    resolved_member_ids: [],
    bounce_exceeded: false,
    idempotency_key: null,
    metadata: {},
    created_at: '2026-12-28T15:00:00Z',
    ...overrides,
  };
}

const MEMBERS: Member[] = [
  makeMember('mem_coord', 'coordinator', {
    role: 'coordinator',
    state: 'active',
    last_read_post_seq: 3,
  }),
  makeMember('mem_api', 'api', {
    role: 'worker',
    state: 'active',
    workspace_mode: 'worktree',
    worktree_path: 'C:/wt/api',
    worktree_branch: 'feat/api',
    has_unlanded_changes: true,
    pending_approval_count: 2,
    last_read_post_seq: 2,
  }),
  makeMember('mem_ui', 'ui', {
    role: 'worker',
    state: 'waiting',
    workspace_mode: 'shared',
    last_read_post_seq: 1,
  }),
  makeMember('mem_verif', 'verifier', {
    role: 'verifier',
    state: 'paused_quota',
    provider: 'google',
    model: 'gemini-2.5-pro',
    quota_reason: '429 rate limit',
    last_read_post_seq: 3,
  }),
  makeMember('mem_old', 'old-worker', {
    role: 'worker',
    state: 'killed',
    killed_at: '2026-12-28T15:05:00Z',
    last_read_post_seq: 0,
  }),
];

const TASKS: Task[] = [
  makeTask('tsk_01', 'API endpoint', { status: 'in_progress', owner_member_id: 'mem_api' }),
  makeTask('tsk_02', 'Auth review', { status: 'in_review', owner_member_id: 'mem_verif' }),
];

const LONG_DIFF_LINES = [
  '--- a/src/auth.rs',
  '+++ b/src/auth.rs',
  '@@ -1,6 +1,8 @@',
  ' fn verify(tok: &str) -> bool {',
  '-    !tok.is_empty()',
  '+    tok.len() > 8',
  '+    && tok.starts_with("t3_")',
  ' }',
  ' fn line_09() {}',
  ' fn line_10() {}',
  ' fn line_11() {}',
  ' fn line_12() {}',
  ' fn line_13() {}',
  ' fn line_14() {}',
  '+fn line_15_secret() {}',
  ' fn line_16() {}',
];

const POSTS: BoardPost[] = [
  makePost(1, {
    author_member_id: 'mem_coord',
    author_label: '@coordinator',
    kind: 'brief',
    body: 'Kickoff @all for auth milestone',
    mentions: ['all'],
    task_id: 'tsk_01',
  }),
  makePost(2, {
    author_member_id: 'mem_api',
    author_label: '@api',
    kind: 'review',
    body: [
      '@verifier please check this patch:',
      '```diff',
      ...LONG_DIFF_LINES,
      '```',
      '```ts',
      'const ok = true;',
      'const count = 2;',
      'const mode = "strict";',
      'export { ok, count, mode };',
      '```',
    ].join('\n'),
    mentions: ['verifier'],
    task_id: 'tsk_01',
  }),
  makePost(3, {
    author_member_id: 'mem_verif',
    author_label: '@verifier',
    kind: 'verdict',
    body: '@api looks good after token check update',
    mentions: ['api'],
    task_id: 'tsk_02',
  }),
];

interface BoardHarnessProps {
  posts?: BoardPost[];
  members?: Member[];
  tasks?: Task[];
  initialFilter?: BoardFilterState;
  lastReadPostSeq?: number;
  follow?: boolean;
  isReplayMode?: boolean;
  swarmStatus?: 'active' | 'paused' | 'completed' | 'closed';
  onFilterChange?: (patch: Partial<BoardFilterState>) => void;
  onFocusMemberOnGraph?: (name: string) => void;
  onSendUserPost?: (payload: { body: string; kind: PostKind; task_id?: TaskId }) => Promise<void>;
}

function BoardHarness({
  posts = POSTS,
  members = MEMBERS,
  tasks = TASKS,
  initialFilter = DEFAULT_FILTER,
  lastReadPostSeq = 10,
  follow = true,
  isReplayMode = false,
  swarmStatus = 'active',
  onFilterChange = vi.fn(),
  onFocusMemberOnGraph = vi.fn(),
  onSendUserPost = vi.fn().mockResolvedValue(undefined),
}: BoardHarnessProps) {
  const [filter, setFilter] = useState<BoardFilterState>(initialFilter);
  const [followState, setFollowState] = useState(follow);

  return (
    <BoardTab
      swarmStatus={swarmStatus}
      posts={posts}
      members={members}
      tasks={tasks}
      filter={filter}
      lastReadPostSeq={lastReadPostSeq}
      follow={followState}
      isReplayMode={isReplayMode}
      highlightedPostSeq={null}
      busy={false}
      onFilterChange={(patch) => {
        setFilter((prev) => ({ ...prev, ...patch }));
        onFilterChange(patch);
      }}
      onClearFilters={() => {
        setFilter({ ...DEFAULT_FILTER });
      }}
      onFollowChange={setFollowState}
      onMarkReadUpTo={vi.fn()}
      onFocusMemberOnGraph={onFocusMemberOnGraph}
      onSendUserPost={onSendUserPost}
    />
  );
}

interface MembersHarnessProps {
  members?: Member[];
  tasks?: Task[];
  initialFilterGroup?: MemberFilterGroup;
  isReplayMode?: boolean;
  onOpenBoardForMember?: (name: string) => void;
  onOpenTask?: (taskId: TaskId) => void;
  onFocusOnGraph?: (name: string) => void;
  onControlAction?: (action: ControlAction) => Promise<void>;
}

function MembersHarness({
  members = MEMBERS,
  tasks = TASKS,
  initialFilterGroup = null,
  isReplayMode = false,
  onOpenBoardForMember = vi.fn(),
  onOpenTask = vi.fn(),
  onFocusOnGraph = vi.fn(),
  onControlAction = vi.fn().mockResolvedValue(undefined),
}: MembersHarnessProps) {
  const [filterGroup, setFilterGroup] = useState<MemberFilterGroup>(initialFilterGroup);

  return (
    <MembersTab
      members={members}
      tasks={tasks}
      filterGroup={filterGroup}
      isReplayMode={isReplayMode}
      busy={false}
      onFilterGroupChange={setFilterGroup}
      onOpenBoardForMember={onOpenBoardForMember}
      onOpenTask={onOpenTask}
      onFocusOnGraph={onFocusOnGraph}
      onOpenThreadLink={vi.fn().mockResolvedValue(undefined)}
      onControlAction={onControlAction}
    />
  );
}

function visiblePostSeqs(container: Element): string[] {
  return Array.from(container.querySelectorAll('[data-post-seq]')).map(
    (el) => el.getAttribute('data-post-seq') ?? '',
  );
}

describe('BoardTab', () => {
  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
    vi.useRealTimers();
  });

  it('shows empty state when there are no board posts', () => {
    render(<BoardHarness posts={[]} />);
    expect(screen.getByText('No board posts yet')).toBeTruthy();
  });

  it('filters posts by kind, author, mention, task, debounced search, and Clear button', async () => {
    const { container } = render(<BoardHarness />);
    expect(visiblePostSeqs(container)).toEqual(['1', '2', '3']);

    // Filter by kind
    fireEvent.change(screen.getByLabelText('Filter by kind'), { target: { value: 'review' } });
    expect(visiblePostSeqs(container)).toEqual(['2']);

    fireEvent.click(screen.getByRole('button', { name: 'Clear' }));
    expect(visiblePostSeqs(container)).toEqual(['1', '2', '3']);

    // Filter by author
    fireEvent.change(screen.getByLabelText('Filter by author'), { target: { value: 'verifier' } });
    expect(visiblePostSeqs(container)).toEqual(['3']);

    // Combine with Clear and filter by mention
    fireEvent.click(screen.getByRole('button', { name: 'Clear' }));
    fireEvent.change(screen.getByLabelText('Filter by mention'), { target: { value: 'verifier' } });
    expect(visiblePostSeqs(container)).toEqual(['2']);

    // Clear and filter by task
    fireEvent.click(screen.getByRole('button', { name: 'Clear' }));
    fireEvent.change(screen.getByLabelText('Filter by task'), { target: { value: 'tsk_02' } });
    expect(visiblePostSeqs(container)).toEqual(['3']);

    // Clear and test debounced search input
    fireEvent.click(screen.getByRole('button', { name: 'Clear' }));
    expect(visiblePostSeqs(container)).toEqual(['1', '2', '3']);
    const searchInput = screen.getByPlaceholderText('Search posts, tasks, mentions…') as HTMLInputElement;
    fireEvent.input(searchInput, { target: { value: 'token check' } });

    await waitFor(() => {
      expect(visiblePostSeqs(container)).toEqual(['3']);
    });

    fireEvent.input(searchInput, { target: { value: 'nonexistent-xyz-token' } });
    await waitFor(() => {
      expect(screen.getByText('No posts match current filters')).toBeTruthy();
    });
  });

  it('handles unread divider, clickable @mention chips, and shift-click Graph focus', () => {
    const onFilterChange = vi.fn();
    const onFocusMemberOnGraph = vi.fn();

    const { container } = render(
      <BoardHarness
        follow={false}
        lastReadPostSeq={1}
        onFilterChange={onFilterChange}
        onFocusMemberOnGraph={onFocusMemberOnGraph}
      />,
    );

    expect(screen.getByText('New')).toBeTruthy();
    expect(screen.getByRole('button', { name: '2 new' })).toBeTruthy();

    // Click @api chip in post #3 to filter by mention
    const post3 = container.querySelector('[data-post-seq="3"]')!;
    const apiChip = within(post3 as HTMLElement).getByRole('button', { name: '@api' });
    fireEvent.click(apiChip);
    expect(onFilterChange).toHaveBeenCalledWith({ to: 'api' });
    expect(visiblePostSeqs(container)).toEqual(['3']);

    // Clear filter and shift+click @api chip to focus on Graph instead of filtering
    fireEvent.click(screen.getByRole('button', { name: 'Clear' }));
    onFilterChange.mockClear();
    const post3AfterClear = container.querySelector('[data-post-seq="3"]')!;
    const apiChipAgain = within(post3AfterClear as HTMLElement).getByRole('button', {
      name: '@api',
    });
    fireEvent.click(apiChipAgain, { shiftKey: true });
    expect(onFocusMemberOnGraph).toHaveBeenCalledWith('api');
    expect(onFilterChange).not.toHaveBeenCalled();

    // Shift+click @all filters to @all and does NOT focus Graph
    onFocusMemberOnGraph.mockClear();
    const post1 = container.querySelector('[data-post-seq="1"]')!;
    const allChip = within(post1 as HTMLElement).getByRole('button', { name: '@all' });
    fireEvent.click(allChip, { shiftKey: true });
    expect(onFilterChange).toHaveBeenCalledWith({ to: 'all' });
    expect(onFocusMemberOnGraph).not.toHaveBeenCalled();
  });

  it('collapses diff blocks over 12 lines and expands short code blocks inline', () => {
    render(<BoardHarness />);

    // 16-line diff block (+ trailing newline from fenced block parser = 17 lines) starts collapsed
    expect(screen.getByText(/diff \(17 lines\)/)).toBeTruthy();
    expect(screen.getByText('+3')).toBeTruthy();
    expect(screen.getByText('-1')).toBeTruthy();
    expect(screen.getByText('… 9 more lines hidden')).toBeTruthy();
    expect(screen.queryByText('+fn line_15_secret() {}')).toBeNull();

    const expandBtn = screen.getByRole('button', { name: 'Expand (17)' });
    fireEvent.click(expandBtn);
    expect(screen.getByRole('button', { name: 'Collapse' })).toBeTruthy();
    expect(screen.queryByText('… 9 more lines hidden')).toBeNull();
    expect(screen.getByText('+fn line_15_secret() {}')).toBeTruthy();

    fireEvent.click(screen.getByRole('button', { name: 'Collapse' }));
    expect(screen.getByText('… 9 more lines hidden')).toBeTruthy();
    expect(screen.queryByText('+fn line_15_secret() {}')).toBeNull();

    // 4-line ts block (+ trailing newline from fenced block parser = 5 lines) is never collapsed
    expect(screen.getByText(/ts \(5 lines\)/)).toBeTruthy();
    expect(screen.getByText(/export \{ ok, count, mode \};/)).toBeTruthy();
    expect(screen.queryByRole('button', { name: /Expand \(5\)/ })).toBeNull();
  });

  it('supports QuickSteerComposer mention autocomplete, user_post send, Ctrl+Enter, and disabled states', async () => {
    const sentActions: ControlAction[] = [];
    const onSendUserPost = vi.fn(
      async (payload: { body: string; kind: PostKind; task_id?: TaskId }) => {
        sentActions.push({
          type: 'user_post',
          body: payload.body,
          kind: payload.kind,
          ...(payload.task_id ? { task_id: payload.task_id } : {}),
        });
      },
    );

    const { unmount } = render(<BoardHarness onSendUserPost={onSendUserPost} />);

    const sendBtn = screen.getByRole('button', { name: 'Send' }) as HTMLButtonElement;
    expect(sendBtn.disabled).toBe(true);

    const textarea = screen.getByPlaceholderText(
      /Post a steer or message to the board/,
    ) as HTMLTextAreaElement;

    // Trigger @mention autocomplete
    textarea.value = '@ve';
    textarea.setSelectionRange(3, 3);
    fireEvent.input(textarea, { target: { value: '@ve' } });

    const suggestBtn = within(textarea.parentElement!).getByRole('button', { name: '@verifier' });
    fireEvent.click(suggestBtn);
    expect(textarea.value).toBe('@verifier ');

    // Fill message, kind, and linked task then send via button
    fireEvent.input(textarea, { target: { value: '@verifier please double check' } });
    fireEvent.change(screen.getByLabelText('Post kind'), { target: { value: 'alert' } });
    fireEvent.change(screen.getByLabelText('Link task'), { target: { value: 'tsk_02' } });
    expect(sendBtn.disabled).toBe(false);

    fireEvent.click(sendBtn);
    await waitFor(() => {
      expect(onSendUserPost).toHaveBeenCalledWith({
        body: '@verifier please double check',
        kind: 'alert',
        task_id: 'tsk_02',
      });
    });
    expect(sentActions[0]).toEqual({
      type: 'user_post',
      body: '@verifier please double check',
      kind: 'alert',
      task_id: 'tsk_02',
    });
    await waitFor(() => {
      expect(textarea.value).toBe('');
    });

    // Submit with Ctrl+Enter using default kind 'user'
    fireEvent.change(screen.getByLabelText('Post kind'), { target: { value: 'user' } });
    fireEvent.change(screen.getByLabelText('Link task'), { target: { value: '' } });
    fireEvent.input(textarea, { target: { value: 'Shortcut steer' } });
    fireEvent.keyDown(textarea, { key: 'Enter', ctrlKey: true });
    await waitFor(() => {
      expect(onSendUserPost).toHaveBeenCalledWith({
        body: 'Shortcut steer',
        kind: 'user',
      });
    });

    unmount();

    // Replay mode disables composer
    const { unmount: unmountReplay } = render(<BoardHarness isReplayMode={true} />);
    const replayTextarea = screen.getByPlaceholderText(
      /Exit Replay mode \(Go Live\)/,
    ) as HTMLTextAreaElement;
    expect(replayTextarea.disabled).toBe(true);
    expect((screen.getByRole('button', { name: 'Send' }) as HTMLButtonElement).disabled).toBe(true);
    unmountReplay();

    // Closed swarm disables composer
    render(<BoardHarness swarmStatus="closed" />);
    const closedTextarea = screen.getByPlaceholderText(
      /Swarm is closed — posting is disabled/,
    ) as HTMLTextAreaElement;
    expect(closedTextarea.disabled).toBe(true);
    expect((screen.getByRole('button', { name: 'Send' }) as HTMLButtonElement).disabled).toBe(true);
  });
});

describe('MembersTab', () => {
  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
  });

  it('shows empty state when there are no members', () => {
    render(<MembersHarness members={[]} />);
    expect(screen.getByText('No members yet')).toBeTruthy();
  });

  it('groups members by role/state, filters groups, and triggers cross-link callbacks', () => {
    const onOpenBoardForMember = vi.fn();
    const onOpenTask = vi.fn();
    const onFocusOnGraph = vi.fn();

    render(
      <MembersHarness
        onOpenBoardForMember={onOpenBoardForMember}
        onOpenTask={onOpenTask}
        onFocusOnGraph={onFocusOnGraph}
      />,
    );

    const checkSectionContains = (heading: string, memberHandle: string) => {
      const h = screen.getByRole('heading', { name: new RegExp(`^${heading.replace(/[()]/g, '\\$&')}`) });
      const section = h.closest('section')!;
      expect(within(section).getByText(memberHandle)).toBeTruthy();
      return section;
    };

    const coordSection = checkSectionContains('Coordinator', '@coordinator');
    expect(within(coordSection).queryByRole('button', { name: 'Kill' })).toBeNull();

    const activeSection = checkSectionContains('Active', '@api');
    expect(within(activeSection).getByText('unlanded changes')).toBeTruthy();
    fireEvent.click(within(activeSection).getByRole('button', { name: 'last read #2' }));
    expect(onOpenBoardForMember).toHaveBeenCalledWith('api');
    fireEvent.click(within(activeSection).getByRole('button', { name: 'tsk_01' }));
    expect(onOpenTask).toHaveBeenCalledWith('tsk_01');
    fireEvent.click(within(activeSection).getByRole('button', { name: 'Graph' }));
    expect(onFocusOnGraph).toHaveBeenCalledWith('api');

    checkSectionContains('Waiting (0-token)', '@ui');

    const quotaSection = checkSectionContains('Paused (Quota)', '@verifier');
    expect(within(quotaSection).getByText('Quota: 429 rate limit')).toBeTruthy();

    const killedSection = checkSectionContains('Retired (Killed)', '@old-worker');
    expect(within(killedSection).queryByRole('button', { name: 'Switch Model' })).toBeNull();
    expect(within(killedSection).queryByRole('button', { name: 'Kill' })).toBeNull();

    // Filter by Paused (Quota)
    fireEvent.click(screen.getByRole('button', { name: 'Paused (Quota) (1)' }));
    expect(screen.getByText('@verifier')).toBeTruthy();
    expect(screen.queryByText('@api')).toBeNull();

    // Filter by Pending approvals
    fireEvent.click(screen.getByRole('button', { name: 'Pending approvals (1)' }));
    expect(screen.getByText('@api')).toBeTruthy();
    expect(screen.queryByText('@verifier')).toBeNull();

    // Reset to All
    fireEvent.click(screen.getByRole('button', { name: 'All (5)' }));
    expect(screen.getByText('@coordinator')).toBeTruthy();
    expect(screen.getByText('@old-worker')).toBeTruthy();
  });

  it('blocks KillMemberModal when has_unlanded_changes is true until worktree_landed or force is checked', async () => {
    const onControlAction = vi.fn().mockResolvedValue(undefined);
    render(<MembersHarness onControlAction={onControlAction} />);

    // Open Kill modal for @api (worktree mode, has_unlanded_changes: true)
    const apiCard = screen.getByText('@api').closest('div')!.parentElement!;
    fireEvent.click(within(apiCard).getByRole('button', { name: 'Kill' }));

    const dialog = screen.getByRole('dialog', { name: 'Kill @api' });
    expect(within(dialog).getByText('Warning: unlanded worktree changes detected')).toBeTruthy();
    expect(within(dialog).getByText(/Branch: feat\/api/)).toBeTruthy();
    expect(within(dialog).getByText(/Path: C:\/wt\/api/)).toBeTruthy();

    const confirmBtn = within(dialog).getByRole('button', {
      name: 'Kill Member',
    }) as HTMLButtonElement;
    expect(confirmBtn.disabled).toBe(true);
    fireEvent.click(confirmBtn);
    expect(onControlAction).not.toHaveBeenCalled();

    const reasonInput = within(dialog).getByPlaceholderText('e.g. Work landed or member replaced');
    fireEvent.input(reasonInput, { target: { value: 'Merged to main' } });

    const checkboxes = within(dialog).getAllByRole('checkbox') as HTMLInputElement[];
    expect(checkboxes).toHaveLength(2);
    const [landedCheckbox, forceCheckbox] = checkboxes;

    // Tick worktree_landed -> unlocks kill button
    fireEvent.click(landedCheckbox);
    expect(landedCheckbox.checked).toBe(true);
    expect(confirmBtn.disabled).toBe(false);

    // Untick worktree_landed -> locks again
    fireEvent.click(landedCheckbox);
    expect(landedCheckbox.checked).toBe(false);
    expect(confirmBtn.disabled).toBe(true);

    // Tick worktree_landed again and confirm
    fireEvent.click(landedCheckbox);
    fireEvent.click(confirmBtn);
    await waitFor(() => {
      expect(onControlAction).toHaveBeenCalledWith({
        type: 'kill_member',
        name: 'api',
        reason: 'Merged to main',
        worktree_landed: true,
        force: false,
      });
    });
    expect(screen.queryByRole('dialog', { name: 'Kill @api' })).toBeNull();

    // Re-open Kill modal for @api and confirm using force checkbox
    onControlAction.mockClear();
    fireEvent.click(within(apiCard).getByRole('button', { name: 'Kill' }));
    const dialog2 = screen.getByRole('dialog', { name: 'Kill @api' });
    const confirmBtn2 = within(dialog2).getByRole('button', {
      name: 'Kill Member',
    }) as HTMLButtonElement;
    expect(confirmBtn2.disabled).toBe(true);

    const [, forceCheckbox2] = within(dialog2).getAllByRole('checkbox') as HTMLInputElement[];
    fireEvent.click(forceCheckbox2);
    expect(forceCheckbox2.checked).toBe(true);
    const forceBtn = within(dialog2).getByRole('button', {
      name: 'Force Kill Member',
    }) as HTMLButtonElement;
    expect(forceBtn.disabled).toBe(false);
    fireEvent.click(forceBtn);
    await waitFor(() => {
      expect(onControlAction).toHaveBeenCalledWith({
        type: 'kill_member',
        name: 'api',
        worktree_landed: false,
        force: true,
      });
    });

    // Clean member (@ui, has_unlanded_changes: false) is killable immediately
    onControlAction.mockClear();
    const uiCard = screen.getByText('@ui').closest('div')!.parentElement!;
    fireEvent.click(within(uiCard).getByRole('button', { name: 'Kill' }));
    const uiDialog = screen.getByRole('dialog', { name: 'Kill @ui' });
    expect(within(uiDialog).queryByText(/Warning: unlanded worktree changes/)).toBeNull();
    const uiConfirm = within(uiDialog).getByRole('button', {
      name: 'Kill Member',
    }) as HTMLButtonElement;
    expect(uiConfirm.disabled).toBe(false);
    fireEvent.click(uiConfirm);
    await waitFor(() => {
      expect(onControlAction).toHaveBeenCalledWith({
        type: 'kill_member',
        name: 'ui',
        worktree_landed: false,
        force: false,
      });
    });
    expect(forceCheckbox).toBeTruthy();
  });

  it('supports SwitchModelModal and disables mutation controls in replay mode', async () => {
    const onControlAction = vi.fn().mockResolvedValue(undefined);
    const { unmount } = render(<MembersHarness onControlAction={onControlAction} />);

    const verifierCard = screen.getByText('@verifier').closest('div')!.parentElement!;
    fireEvent.click(within(verifierCard).getByRole('button', { name: 'Switch Model' }));

    const dialog = screen.getByRole('dialog', { name: 'Switch model for @verifier' });
    const providerInput = within(dialog).getByPlaceholderText(
      'e.g. anthropic, openai, google',
    ) as HTMLInputElement;
    const modelInput = within(dialog).getByPlaceholderText(
      'e.g. claude-sonnet-4, gpt-5, gemini-2.5-pro',
    ) as HTMLInputElement;
    const confirmBtn = within(dialog).getByRole('button', {
      name: 'Switch Model',
    }) as HTMLButtonElement;

    expect(providerInput.value).toBe('google');
    expect(modelInput.value).toBe('gemini-2.5-pro');
    expect(confirmBtn.disabled).toBe(false);

    // Clearing model disables confirm
    fireEvent.input(modelInput, { target: { value: '' } });
    expect(confirmBtn.disabled).toBe(true);

    // Fill provider and model and confirm
    fireEvent.input(providerInput, { target: { value: 'anthropic' } });
    fireEvent.input(modelInput, { target: { value: 'claude-sonnet-4' } });
    expect(confirmBtn.disabled).toBe(false);
    fireEvent.click(confirmBtn);
    await waitFor(() => {
      expect(onControlAction).toHaveBeenCalledWith({
        type: 'switch_model',
        name: 'verifier',
        provider: 'anthropic',
        model: 'claude-sonnet-4',
      });
    });

    // Re-open and omit optional provider when cleared
    onControlAction.mockClear();
    fireEvent.click(within(verifierCard).getByRole('button', { name: 'Switch Model' }));
    const dialog2 = screen.getByRole('dialog', { name: 'Switch model for @verifier' });
    const providerInput2 = within(dialog2).getByPlaceholderText(
      'e.g. anthropic, openai, google',
    ) as HTMLInputElement;
    const modelInput2 = within(dialog2).getByPlaceholderText(
      'e.g. claude-sonnet-4, gpt-5, gemini-2.5-pro',
    ) as HTMLInputElement;
    fireEvent.input(providerInput2, { target: { value: '' } });
    fireEvent.input(modelInput2, { target: { value: 'gemini-2.5-pro' } });
    fireEvent.click(within(dialog2).getByRole('button', { name: 'Switch Model' }));
    await waitFor(() => {
      expect(onControlAction).toHaveBeenCalledWith({
        type: 'switch_model',
        name: 'verifier',
        model: 'gemini-2.5-pro',
      });
    });

    unmount();

    // Replay mode disables all Switch Model and Kill buttons
    render(<MembersHarness isReplayMode={true} />);
    const switchButtons = screen.getAllByRole('button', {
      name: 'Switch Model',
    }) as HTMLButtonElement[];
    const killButtons = screen.getAllByRole('button', { name: 'Kill' }) as HTMLButtonElement[];
    expect(switchButtons.length).toBeGreaterThan(0);
    expect(killButtons.length).toBeGreaterThan(0);
    expect(switchButtons.every((b) => b.disabled)).toBe(true);
    expect(killButtons.every((b) => b.disabled)).toBe(true);
  });
});
