import { useMemo, useState } from 'preact/hooks';
import type { ControlAction } from '../../types/api';
import type { Member, MemberName, MemberTelemetry, Task, TaskId } from '../../types/domain';
import type { MemberFilterGroup } from '../../state/store';
import {
  formatCompactTokens,
  formatRelativeTime,
  formatUsd,
  truncatePath,
} from '../../utils/format';
import { BeeAvatar } from '../Shared/BeeAvatar';
import { ProviderChip, RoleBadge, StateBadge } from '../Shared/Badges';
import { ConfirmModal } from '../Shared/ConfirmModal';
import { AlertIcon, CopyIcon, ExternalLinkIcon, SwitchIcon, TrashIcon } from '../Shared/Icons';
import styles from '../../styles/app.module.css';

export interface MembersTabProps {
  members: Member[];
  tasks: Task[];
  filterGroup: MemberFilterGroup;
  isReplayMode: boolean;
  busy: boolean;
  memberTelemetry?: MemberTelemetry[];
  onFilterGroupChange(group: MemberFilterGroup): void;
  onOpenBoardForMember(name: MemberName): void;
  onOpenTask(taskId: TaskId): void;
  onFocusOnGraph(name: MemberName): void;
  onOpenThreadLink(url: string): Promise<void>;
  onControlAction(action: ControlAction): Promise<void>;
}

const GROUPS: Array<{ key: Exclude<MemberFilterGroup, null | 'approvals'>; label: string }> = [
  { key: 'coordinator', label: 'Coordinator' },
  { key: 'active', label: 'Active' },
  { key: 'waiting', label: 'Waiting (0-token)' },
  { key: 'paused_quota', label: 'Paused (Quota)' },
  { key: 'killed', label: 'Retired (Killed)' },
];

export function MembersTab({
  members,
  tasks,
  filterGroup,
  isReplayMode,
  busy,
  memberTelemetry,
  onFilterGroupChange,
  onOpenBoardForMember,
  onOpenTask,
  onFocusOnGraph,
  onOpenThreadLink,
  onControlAction,
}: MembersTabProps) {
  const [copiedId, setCopiedId] = useState<string | null>(null);
  const [switchTarget, setSwitchTarget] = useState<Member | null>(null);
  const [switchProvider, setSwitchProvider] = useState('');
  const [switchModel, setSwitchModel] = useState('');

  const [killTarget, setKillTarget] = useState<Member | null>(null);
  const [killReason, setKillReason] = useState('');
  const [worktreeLanded, setWorktreeLanded] = useState(false);
  const [forceKill, setForceKill] = useState(false);

  const taskByOwner = useMemo(() => {
    const map = new Map<string, Task>();
    for (const t of tasks) {
      if (t.owner_member_id && (t.status === 'in_progress' || t.status === 'in_review')) {
        map.set(t.owner_member_id, t);
      }
    }
    return map;
  }, [tasks]);

  const telemetryLookup = useMemo(() => {
    const byId = new Map<string, MemberTelemetry>();
    const byName = new Map<string, MemberTelemetry>();
    for (const tel of memberTelemetry ?? []) {
      if (tel.member_id) byId.set(tel.member_id, tel);
      byName.set(tel.member_name, tel);
    }
    return { byId, byName };
  }, [memberTelemetry]);

  const grouped = useMemo(() => {
    const buckets: Record<Exclude<MemberFilterGroup, null | 'approvals'>, Member[]> = {
      coordinator: [],
      active: [],
      waiting: [],
      paused_quota: [],
      killed: [],
    };
    const filtered =
      filterGroup === 'approvals'
        ? members.filter((m) => m.pending_approval_count > 0)
        : members;

    for (const m of filtered) {
      if (m.state === 'killed') {
        buckets.killed.push(m);
      } else if (m.role === 'coordinator') {
        buckets.coordinator.push(m);
      } else if (m.state === 'paused_quota') {
        buckets.paused_quota.push(m);
      } else if (m.state === 'waiting') {
        buckets.waiting.push(m);
      } else {
        buckets.active.push(m);
      }
    }
    return buckets;
  }, [members, filterGroup]);

  const openSwitchModal = (member: Member) => {
    setSwitchTarget(member);
    setSwitchProvider(member.provider ?? '');
    setSwitchModel(member.model ?? '');
  };

  const confirmSwitch = async () => {
    if (!switchTarget || !switchModel.trim()) return;
    try {
      await onControlAction({
        type: 'switch_model',
        name: switchTarget.name,
        ...(switchProvider.trim() ? { provider: switchProvider.trim() } : {}),
        model: switchModel.trim(),
      });
      setSwitchTarget(null);
    } catch {
      // Displayed at root banner
    }
  };

  const openKillModal = (member: Member) => {
    setKillTarget(member);
    setKillReason('');
    setWorktreeLanded(false);
    setForceKill(false);
  };

  const confirmKill = async () => {
    if (!killTarget) return;
    try {
      await onControlAction({
        type: 'kill_member',
        name: killTarget.name,
        ...(killReason.trim() ? { reason: killReason.trim() } : {}),
        worktree_landed: worktreeLanded,
        force: forceKill,
      });
      setKillTarget(null);
    } catch {
      // Displayed at root banner
    }
  };

  const copyThreadId = (member: Member) => {
    if (!member.t3_thread_id) return;
    void navigator.clipboard?.writeText(member.t3_thread_id).then(() => {
      setCopiedId(member.member_id);
      setTimeout(() => setCopiedId(null), 1200);
    });
  };

  const killLocked =
    Boolean(killTarget?.has_unlanded_changes) && !worktreeLanded && !forceKill;

  return (
    <div style={{ display: 'flex', flexDirection: 'column', gap: '14px' }}>
      <div class={styles.segmentedBar}>
        <div style={{ display: 'flex', flexWrap: 'wrap', gap: '6px' }}>
          <button
            type="button"
            class={`${styles.btn} ${styles.btnSm} ${filterGroup === null ? styles.btnPrimary : ''}`}
            onClick={() => onFilterGroupChange(null)}
          >
            All ({members.length})
          </button>
          {GROUPS.map((g) => (
            <button
              key={g.key}
              type="button"
              class={`${styles.btn} ${styles.btnSm} ${filterGroup === g.key ? styles.btnPrimary : ''}`}
              onClick={() => onFilterGroupChange(filterGroup === g.key ? null : g.key)}
            >
              {g.label} ({grouped[g.key].length})
            </button>
          ))}
          <button
            type="button"
            class={`${styles.btn} ${styles.btnSm} ${filterGroup === 'approvals' ? styles.btnWarning : ''}`}
            onClick={() => onFilterGroupChange(filterGroup === 'approvals' ? null : 'approvals')}
          >
            Pending approvals ({members.filter((m) => m.pending_approval_count > 0).length})
          </button>
        </div>
      </div>

      {members.length === 0 ? (
        <div class={styles.emptyState}>
          <div class={styles.emptyTitle}>No members yet</div>
          <div>Added coordinator, worker, verifier, and monitor agents will appear here.</div>
        </div>
      ) : (
        GROUPS.map((group) => {
          if (filterGroup && filterGroup !== 'approvals' && filterGroup !== group.key) {
            return null;
          }
          const list = grouped[group.key];
          if (list.length === 0 && filterGroup !== group.key) return null;

          return (
            <section key={group.key} class={styles.groupSection}>
              <h3 class={styles.groupTitle}>
                <span>{group.label}</span>
                <span class={styles.tabCount}>{list.length}</span>
              </h3>
              {list.length === 0 ? (
                <div class={styles.emptyState} style={{ padding: '18px' }}>
                  No members in {group.label}.
                </div>
              ) : (
                <div class={styles.membersGrid}>
                  {list.map((member) => {
                    const currentTask = taskByOwner.get(member.member_id);
                    const isKilled = member.state === 'killed';
                    const tel =
                      telemetryLookup.byId.get(member.member_id) ??
                      telemetryLookup.byName.get(member.name);
                    const showTel =
                      tel && (tel.turns > 0 || tel.total_tokens > 0 || tel.cost_usd > 0);
                    const lowCache =
                      Boolean(showTel && tel) &&
                      tel!.cache_hit_pct < 40 &&
                      tel!.input_tokens + tel!.cache_read_tokens > 0;
                    return (
                      <div
                        key={member.member_id}
                        class={`${styles.memberCard} ${isKilled ? styles.memberCardKilled : ''}`}
                      >
                        <div class={styles.memberTop}>
                          <BeeAvatar
                            name={member.name}
                            role={member.role}
                            state={member.state}
                            size={32}
                          />
                          <span class={styles.memberName}>@{member.name}</span>
                          <RoleBadge role={member.role} />
                          <StateBadge state={member.state} />
                          {member.pending_approval_count > 0 && (
                            <span class={styles.approvalPill}>
                              <AlertIcon size={11} />
                              {member.pending_approval_count}
                            </span>
                          )}
                        </div>

                        <div class={styles.memberMeta}>
                          <ProviderChip provider={member.provider} model={member.model} />
                          {member.profile_id && (
                            <span
                              class={`${styles.badge} ${styles.monoBadge}`}
                              style={{
                                color: 'var(--info)',
                                background: 'var(--info-surface)',
                                borderColor: 'color-mix(in srgb, var(--info) 34%, transparent)',
                              }}
                              title="Specialist profile"
                            >
                              {member.profile_id}
                            </span>
                          )}
                          {typeof member.spawn_depth === 'number' && member.spawn_depth > 0 && (
                            <span
                              class={`${styles.badge} ${styles.monoBadge}`}
                              title={`Spawn depth: ${member.spawn_depth}`}
                            >
                              d{member.spawn_depth}
                            </span>
                          )}
                          {showTel && tel && (
                            <span
                              class={`${styles.badge} ${styles.monoBadge}`}
                              data-cache-warning={lowCache ? 'true' : undefined}
                              style={
                                lowCache
                                  ? {
                                      color: 'var(--warning)',
                                      background: 'var(--warning-surface)',
                                      borderColor: 'color-mix(in srgb, var(--warning) 45%, transparent)',
                                    }
                                  : undefined
                              }
                              title={
                                lowCache
                                  ? 'Low prompt cache hit rate (< 40%)'
                                  : 'Token usage, cost, and prompt cache hit rate'
                              }
                            >
                              {lowCache && <AlertIcon size={11} />}
                              {formatCompactTokens(tel.total_tokens)} tok · {formatUsd(tel.cost_usd)} ·{' '}
                              {Math.round(tel.cache_hit_pct)}% cache
                            </span>
                          )}
                          <span class={`${styles.badge} ${styles.monoBadge}`}>
                            {member.workspace_mode}
                          </span>
                          {member.worktree_branch && (
                            <span class={`${styles.badge} ${styles.monoBadge}`} title={member.worktree_path ?? member.worktree_branch}>
                              {member.worktree_branch}
                            </span>
                          )}
                          {member.has_unlanded_changes && (
                            <span
                              class={styles.badge}
                              style={{
                                color: 'var(--warning)',
                                background: 'var(--warning-surface)',
                                borderColor: 'color-mix(in srgb, var(--warning) 45%, transparent)',
                              }}
                              title={member.worktree_path ?? 'Unlanded changes'}
                            >
                              <AlertIcon size={11} />
                              unlanded changes
                            </span>
                          )}
                        </div>

                        {member.state === 'paused_quota' && member.quota_reason && (
                          <div class={`${styles.banner} ${styles.bannerWarn}`} style={{ padding: '6px 8px' }}>
                            <span>Quota: {member.quota_reason}</span>
                          </div>
                        )}

                        <div class={styles.memberMeta} style={{ fontFamily: 'var(--font-mono)' }}>
                          <button
                            type="button"
                            class={`${styles.btn} ${styles.btnSm} ${styles.btnGhost}`}
                            onClick={() => onOpenBoardForMember(member.name)}
                            title="Filter Board posts from this member"
                          >
                            last read #{member.last_read_post_seq}
                          </button>
                          {currentTask && (
                            <button
                              type="button"
                              class={`${styles.btn} ${styles.btnSm} ${styles.btnGhost}`}
                              onClick={() => onOpenTask(currentTask.task_id)}
                            >
                              {currentTask.task_id}
                            </button>
                          )}
                          {member.killed_at && (
                            <span title={member.killed_at}>
                              killed {formatRelativeTime(member.killed_at)}
                            </span>
                          )}
                          {!member.killed_at && member.last_active_at && (
                            <span title={member.last_active_at}>
                              active {formatRelativeTime(member.last_active_at)}
                            </span>
                          )}
                        </div>

                        {member.worktree_path && (
                          <div class={styles.taskId} title={member.worktree_path}>
                            worktree: {truncatePath(member.worktree_path, 38)}
                          </div>
                        )}

                        <div class={styles.memberActions}>
                          <button
                            type="button"
                            class={`${styles.btn} ${styles.btnSm}`}
                            onClick={() => onFocusOnGraph(member.name)}
                          >
                            Graph
                          </button>
                          {member.t3_thread_id && (
                            <>
                              <button
                                type="button"
                                class={`${styles.btn} ${styles.btnSm}`}
                                onClick={() => copyThreadId(member)}
                                title={member.t3_thread_id}
                              >
                                <CopyIcon size={11} />
                                {copiedId === member.member_id ? 'Copied' : 'Copy Thread ID'}
                              </button>
                              {member.t3_thread_id.startsWith('http') && (
                                <button
                                  type="button"
                                  class={`${styles.btn} ${styles.btnSm}`}
                                  onClick={() => void onOpenThreadLink(member.t3_thread_id!)}
                                >
                                  <ExternalLinkIcon size={11} />
                                  Open
                                </button>
                              )}
                            </>
                          )}
                          {!isKilled && (
                            <>
                              <button
                                type="button"
                                class={`${styles.btn} ${styles.btnSm} ${member.state === 'paused_quota' ? styles.btnWarning : ''}`}
                                disabled={busy || isReplayMode}
                                onClick={() => openSwitchModal(member)}
                              >
                                <SwitchIcon size={11} />
                                Switch Model
                              </button>
                              {member.role !== 'coordinator' && (
                                <button
                                  type="button"
                                  class={`${styles.btn} ${styles.btnSm} ${styles.btnDangerOutline}`}
                                  disabled={busy || isReplayMode}
                                  onClick={() => openKillModal(member)}
                                >
                                  <TrashIcon size={11} />
                                  Kill
                                </button>
                              )}
                            </>
                          )}
                        </div>
                      </div>
                    );
                  })}
                </div>
              )}
            </section>
          );
        })
      )}

      {/* Switch Model Modal */}
      <ConfirmModal
        open={switchTarget !== null}
        title={switchTarget ? `Switch model for @${switchTarget.name}` : 'Switch model'}
        confirmLabel="Switch Model"
        confirmDisabled={!switchModel.trim()}
        busy={busy}
        onConfirm={() => void confirmSwitch()}
        onClose={() => setSwitchTarget(null)}
      >
        <label class={styles.field}>
          <span class={styles.fieldLabel}>Provider (optional)</span>
          <input
            type="text"
            class={styles.input}
            placeholder="e.g. anthropic, openai, google"
            value={switchProvider}
            onInput={(e) => setSwitchProvider((e.target as HTMLInputElement).value)}
          />
        </label>
        <label class={styles.field}>
          <span class={styles.fieldLabel}>Model</span>
          <input
            type="text"
            class={styles.input}
            placeholder="e.g. claude-sonnet-4, gpt-5, gemini-2.5-pro"
            value={switchModel}
            onInput={(e) => setSwitchModel((e.target as HTMLInputElement).value)}
          />
        </label>
      </ConfirmModal>

      {/* Kill Member Modal */}
      <ConfirmModal
        open={killTarget !== null}
        title={killTarget ? `Kill @${killTarget.name}` : 'Kill member'}
        confirmLabel={forceKill ? 'Force Kill Member' : 'Kill Member'}
        danger
        confirmDisabled={killLocked}
        busy={busy}
        onConfirm={() => void confirmKill()}
        onClose={() => setKillTarget(null)}
      >
        {killTarget?.has_unlanded_changes && (
          <div class={`${styles.banner} ${styles.bannerError}`} style={{ flexDirection: 'column', alignItems: 'flex-start' }}>
            <strong style={{ display: 'inline-flex', alignItems: 'center', gap: '6px' }}>
              <AlertIcon size={14} />
              Warning: unlanded worktree changes detected
            </strong>
            <span>
              {killTarget.worktree_branch ? `Branch: ${killTarget.worktree_branch}. ` : ''}
              {killTarget.worktree_path ? `Path: ${killTarget.worktree_path}` : ''}
            </span>
          </div>
        )}

        <label class={styles.field}>
          <span class={styles.fieldLabel}>Reason (optional)</span>
          <input
            type="text"
            class={styles.input}
            placeholder="e.g. Work landed or member replaced"
            value={killReason}
            onInput={(e) => setKillReason((e.target as HTMLInputElement).value)}
          />
        </label>

        {killTarget?.workspace_mode === 'worktree' && (
          <label class={styles.checkLabel}>
            <input
              type="checkbox"
              checked={worktreeLanded}
              onChange={(e) => setWorktreeLanded((e.target as HTMLInputElement).checked)}
            />
            <span>Worktree changes have already been landed/merged (`worktree_landed: true`).</span>
          </label>
        )}

        {killTarget?.has_unlanded_changes && (
          <label class={styles.checkLabel}>
            <input
              type="checkbox"
              checked={forceKill}
              onChange={(e) => setForceKill((e.target as HTMLInputElement).checked)}
            />
            <span style={{ color: 'var(--destructive)' }}>
              Force kill despite unlanded changes (`force: true`).
            </span>
          </label>
        )}
      </ConfirmModal>
    </div>
  );
}
