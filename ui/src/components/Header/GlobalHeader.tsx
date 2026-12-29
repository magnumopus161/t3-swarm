import { Button } from '../controls/Button';
import { Badge } from '../controls/Badge';
import { useEffect, useState } from 'preact/hooks';
import type { ControlAction, SwarmSummary } from '../../types/api';
import type { EventSeq, Swarm, SwarmId, SwarmStats } from '../../types/domain';
import type { ConnectionState } from '../../transport/interface';
import type { MemberFilterGroup } from '../../state/store';
import { BeeAvatar } from '../Shared/BeeAvatar';
import { TriangleAlert, ChevronDown, X, Ellipsis, Pause, Play } from 'lucide-preact';
import { SwarmStatusBadge } from '../Shared/Badges';
import { ConfirmModal } from '../Shared/ConfirmModal';
import styles from '../../styles/app.module.css';

export interface GlobalHeaderProps {
  swarms: SwarmSummary[];
  activeSwarm: Swarm | null;
  stats: SwarmStats;
  mode: 'live' | 'replay';
  replaySeq: EventSeq;
  latestEventSeq: EventSeq;
  connectionState: ConnectionState;
  hasUnlandedMembers: boolean;
  busy: boolean;
  onSelectSwarm(swarmId: SwarmId): void;
  onExitReplay(): void;
  onJumpToMembersFilter(filter: MemberFilterGroup): void;
  onControlAction(action: ControlAction): Promise<void>;
}

export function GlobalHeader({
  swarms,
  activeSwarm,
  stats,
  mode,
  replaySeq,
  latestEventSeq,
  connectionState,
  hasUnlandedMembers,
  busy,
  onSelectSwarm,
  onExitReplay,
  onJumpToMembersFilter,
  onControlAction,
}: GlobalHeaderProps) {
  const [switcherOpen, setSwitcherOpen] = useState(false);
  const [overflowOpen, setOverflowOpen] = useState(false);
  const [closeModalOpen, setCloseModalOpen] = useState(false);
  const [closeAction, setCloseAction] = useState<'completed' | 'closed'>('closed');
  const [closeNote, setCloseNote] = useState('');
  const [narrow, setNarrow] = useState(
    typeof window !== 'undefined' ? window.innerWidth < 680 : false,
  );

  useEffect(() => {
    const onResize = () => setNarrow(window.innerWidth < 680);
    window.addEventListener('resize', onResize);
    return () => window.removeEventListener('resize', onResize);
  }, []);

  useEffect(() => {
    const onDocClick = () => {
      setSwitcherOpen(false);
      setOverflowOpen(false);
    };
    window.addEventListener('click', onDocClick);
    return () => window.removeEventListener('click', onDocClick);
  }, []);

  const isReplay = mode === 'replay';
  const isDisconnected = connectionState === 'disconnected';
  const pillClass = isReplay
    ? `${styles.modePill} ${styles.modeReplay}`
    : isDisconnected
      ? `${styles.modePill} ${styles.modeDisconnected}`
      : `${styles.modePill} ${styles.modeLive}`;

  const pillLabel = isReplay
    ? `Replay (#${replaySeq})`
    : connectionState === 'snapshot'
      ? 'Snapshot'
    : connectionState === 'reconnecting'
      ? 'Reconnecting'
      : connectionState === 'catching_up'
        ? 'Catching up'
        : connectionState === 'degraded_polling'
          ? 'Polling'
          : isDisconnected
            ? 'Offline'
            : 'Live';

  const handleCloseConfirm = async () => {
    try {
      if (closeAction === 'completed') {
        await onControlAction({
          type: 'complete',
          ...(closeNote.trim() ? { summary: closeNote.trim() } : {}),
        });
      } else {
        await onControlAction({
          type: 'close',
          ...(closeNote.trim() ? { reason: closeNote.trim() } : {}),
        });
      }
      setCloseModalOpen(false);
      setCloseNote('');
    } catch {
      // Error surfaced via store banner
    }
  };

  return (
    <header class={styles.header}>
      <div class={styles.headerLeft}>
        <span class={styles.brandMark} title="t3-swarm">
          <BeeAvatar name="coordinator" role="coordinator" state="active" size={22} />
        </span>

        <div
          class={styles.switcherWrap}
          onClick={(e) => e.stopPropagation()}
        >
          <Button
            variant="plain"
            size="plain"
            className={styles.switcherBtn}
            aria-haspopup="listbox"
            aria-expanded={switcherOpen}
            onClick={() => {
              setOverflowOpen(false);
              setSwitcherOpen((v) => !v);
            }}
          >
            <span class={styles.switcherTitle}>
              {activeSwarm ? activeSwarm.title : 'No swarm selected'}
            </span>
            <ChevronDown aria-hidden="true" size={14} />
          </Button>

          {switcherOpen && (
            <div class={styles.switcherMenu} role="listbox" aria-label="Switch swarm">
              {swarms.length === 0 ? (
                <div style={{ padding: '8px 10px', color: 'var(--muted-foreground)' }}>
                  No swarms yet
                </div>
              ) : (
                swarms.map((item) => {
                  const selected = item.swarm.swarm_id === activeSwarm?.swarm_id;
                  return (
                    <Button
                      variant="plain"
                      size="plain"
                      key={item.swarm.swarm_id}
                      type="button"
                      role="option"
                      aria-selected={selected}
                      className={`${styles.switcherOption} ${selected ? styles.switcherOptionActive : ''}`}
                      onClick={() => {
                        setSwitcherOpen(false);
                        onSelectSwarm(item.swarm.swarm_id);
                      }}
                    >
                      <div class={styles.switcherOptTop}>
                        <span class={styles.switcherTitle}>{item.swarm.title}</span>
                        <SwarmStatusBadge status={item.swarm.status} />
                      </div>
                      <div class={styles.switcherOptMeta}>
                        <span>
                          {item.stats.tasks_done}/{item.stats.tasks_total} done
                        </span>
                        <span>{item.stats.members_active} active</span>
                        {item.stats.pending_approvals_total > 0 && (
                          <span style={{ color: 'var(--warning)' }}>
                            ! {item.stats.pending_approvals_total}
                          </span>
                        )}
                      </div>
                    </Button>
                  );
                })
              )}
            </div>
          )}
        </div>

        <Badge variant="outline" className={pillClass} title={`Latest event #${latestEventSeq}`}>
          {!isReplay && !isDisconnected && <span class={styles.liveDot} />}
          {pillLabel}
        </Badge>

        {isReplay && (
          <Button
            variant="outline"
            size="sm"
            onClick={onExitReplay}
          >
            Go Live
          </Button>
        )}
      </div>

      {activeSwarm && (
        <div class={styles.headerCounters}>
          <Button
            variant="plain"
            size="plain"
            className={styles.counterPill}
            title={`Active members: ${stats.members_active}`}
            onClick={() => onJumpToMembersFilter('active')}
          >
            <span class={styles.counterDot} style={{ background: 'var(--success)' }} />
            {narrow ? `A:${stats.members_active}` : `active ${stats.members_active}`}
          </Button>
          <Button
            variant="plain"
            size="plain"
            className={styles.counterPill}
            title={`Waiting (0-token sleep): ${stats.members_waiting}`}
            onClick={() => onJumpToMembersFilter('waiting')}
          >
            <span class={styles.counterDot} style={{ background: 'var(--muted-foreground)' }} />
            {narrow ? `W:${stats.members_waiting}` : `waiting ${stats.members_waiting}`}
          </Button>
          <Button
            variant="plain"
            size="plain"
            className={styles.counterPill}
            title={`Paused (Quota): ${stats.members_paused_quota}`}
            onClick={() => onJumpToMembersFilter('paused_quota')}
          >
            <span class={styles.counterDot} style={{ background: 'var(--warning)' }} />
            {narrow ? `Q:${stats.members_paused_quota}` : `quota ${stats.members_paused_quota}`}
          </Button>
          <Button
            variant="plain"
            size="plain"
            className={styles.counterPill}
            title={`Retired / Killed: ${stats.members_killed}`}
            onClick={() => onJumpToMembersFilter('killed')}
          >
            <span class={styles.counterDot} style={{ background: 'var(--destructive)' }} />
            {narrow ? `K:${stats.members_killed}` : `killed ${stats.members_killed}`}
          </Button>
          {stats.pending_approvals_total > 0 && (
            <Button
              variant="plain"
              size="plain"
              className={styles.approvalPill}
              title="Members waiting for approval"
              onClick={() => onJumpToMembersFilter('approvals')}
            >
              <TriangleAlert aria-hidden="true" size={12} />
              {stats.pending_approvals_total}
              {!narrow && (stats.pending_approvals_total === 1 ? ' approval' : ' approvals')}
            </Button>
          )}
        </div>
      )}

      {activeSwarm && activeSwarm.status !== 'closed' && (
        <div class={styles.headerActions}>
          {activeSwarm.status === 'active' && (
            <Button
              variant="outline"
              size="sm"
              disabled={busy || isReplay}
              onClick={() => void onControlAction({ type: 'pause', reason: 'Paused from UI' })}
              title="Pause all members"
            >
              <Pause aria-hidden="true" size={13} />
              {narrow ? 'Pause' : 'Pause All'}
            </Button>
          )}
          {activeSwarm.status === 'paused' && (
            <Button
              variant="default"
              size="sm"
              disabled={busy || isReplay}
              onClick={() => void onControlAction({ type: 'resume' })}
              title="Resume swarm"
            >
              <Play aria-hidden="true" size={13} />
              Resume
            </Button>
          )}

          {narrow ? (
            <div class={styles.overflowWrap} onClick={(e) => e.stopPropagation()}>
              <Button
                variant="ghost"
                size="icon"
                aria-label="More swarm controls"
                aria-expanded={overflowOpen}
                onClick={() => {
                  setSwitcherOpen(false);
                  setOverflowOpen((v) => !v);
                }}
              >
                <Ellipsis aria-hidden="true" size={14} />
              </Button>
              {overflowOpen && (
                <div class={styles.overflowMenu}>
                  <Button
                    variant="destructive"
                    size="sm"
                    disabled={busy || isReplay}
                    onClick={() => {
                      setOverflowOpen(false);
                      setCloseModalOpen(true);
                    }}
                  >
                    <X aria-hidden="true" size={13} />
                    Close Swarm
                  </Button>
                </div>
              )}
            </div>
          ) : (
            <Button
              variant="destructive"
              size="sm"
              disabled={busy || isReplay}
              onClick={() => setCloseModalOpen(true)}
            >
              <X aria-hidden="true" size={13} />
              Close
            </Button>
          )}
        </div>
      )}

      <ConfirmModal
        open={closeModalOpen}
        title="Finalize swarm"
        confirmLabel={closeAction === 'completed' ? 'Mark Completed' : 'Close Swarm'}
        danger={closeAction === 'closed'}
        busy={busy}
        onConfirm={() => void handleCloseConfirm()}
        onClose={() => setCloseModalOpen(false)}
      >
        {hasUnlandedMembers && (
          <div class={`${styles.banner} ${styles.bannerWarn}`}>
            <span>One or more members still have unlanded worktree changes.</span>
          </div>
        )}
        <label class={styles.field}>
          <span class={styles.fieldLabel}>Final state</span>
          <select
            class={styles.select}
            value={closeAction}
            onChange={(e) =>
              setCloseAction((e.target as HTMLSelectElement).value as 'completed' | 'closed')
            }
          >
            <option value="completed">Completed (goal met)</option>
            <option value="closed">Closed (stop / archive)</option>
          </select>
        </label>
        <label class={styles.field}>
          <span class={styles.fieldLabel}>
            {closeAction === 'completed' ? 'Summary (optional)' : 'Reason (optional)'}
          </span>
          <textarea
            class={styles.textarea}
            value={closeNote}
            placeholder="Optional final note..."
            onInput={(e) => setCloseNote((e.target as HTMLTextAreaElement).value)}
          />
        </label>
      </ConfirmModal>
    </header>
  );
}
