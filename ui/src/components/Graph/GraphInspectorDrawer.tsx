import type { MemberName, PostSeq, TaskId } from '../../types/domain';
import type { ReplayState } from '../../state/replay-engine';
import { formatRelativeTime } from '../../utils/format';
import { KindPill, ProviderChip, RoleBadge, StateBadge, TaskStatusBadge } from '../Shared/Badges';
import { CloseIcon, ExternalLinkIcon } from '../Shared/Icons';
import styles from '../../styles/app.module.css';

export interface GraphInspectorDrawerProps {
  replayState: ReplayState;
  selectedNodeName: MemberName | null;
  selectedEdgeId: string | null;
  onClose(): void;
  onSelectNode(name: MemberName): void;
  onOpenBoard(filter: { from?: string; to?: string; taskId?: TaskId }, postSeq?: PostSeq): void;
  onOpenTask(taskId: TaskId): void;
  onOpenThreadLink(url: string): Promise<void>;
}

export function GraphInspectorDrawer({
  replayState,
  selectedNodeName,
  selectedEdgeId,
  onClose,
  onSelectNode,
  onOpenBoard,
  onOpenTask,
  onOpenThreadLink,
}: GraphInspectorDrawerProps) {
  if (!selectedNodeName && !selectedEdgeId) return null;

  if (selectedEdgeId) {
    const edge = replayState.edges[selectedEdgeId];
    if (!edge) return null;
    const edgePosts = replayState.posts.filter((p) => edge.postSeqs.includes(p.post_seq));

    return (
      <aside class={styles.inspectorDrawer} aria-label="Edge inspector">
        <div class={styles.inspectorHeader}>
          <strong style={{ fontFamily: 'var(--font-mono)' }}>
            @{edge.from} → @{edge.to}
          </strong>
          <button type="button" class={styles.iconBtn} aria-label="Close inspector" onClick={onClose}>
            <CloseIcon size={13} />
          </button>
        </div>

        <div class={styles.memberMeta}>
          <span class={`${styles.badge} ${styles.monoBadge}`}>{edge.count} posts</span>
          <KindPill kind={edge.lastKind} />
          <span class={styles.taskId}>last #{edge.lastPostSeq}</span>
        </div>

        <div style={{ display: 'flex', gap: '6px' }}>
          <button
            type="button"
            class={`${styles.btn} ${styles.btnSm} ${styles.btnPrimary}`}
            onClick={() => onOpenBoard({ from: edge.from, to: edge.to })}
          >
            View on Board
          </button>
          <button
            type="button"
            class={`${styles.btn} ${styles.btnSm}`}
            onClick={() => onSelectNode(edge.from)}
          >
            @{edge.from}
          </button>
          <button
            type="button"
            class={`${styles.btn} ${styles.btnSm}`}
            onClick={() => onSelectNode(edge.to)}
          >
            @{edge.to}
          </button>
        </div>

        <div class={styles.inspectorSection}>
          <span class={styles.fieldLabel}>Messages on edge ({edgePosts.length})</span>
          {edgePosts.map((post) => (
            <button
              key={post.post_seq}
              type="button"
              class={styles.inspectorEdgeRow}
              style={{ flexDirection: 'column', alignItems: 'flex-start', textAlign: 'left', gap: '3px' }}
              onClick={() => onOpenBoard({ from: edge.from, to: edge.to }, post.post_seq)}
            >
              <div style={{ display: 'flex', alignItems: 'center', gap: '6px', width: '100%' }}>
                <span>#{post.post_seq}</span>
                <KindPill kind={post.kind} />
                <span style={{ marginLeft: 'auto', color: 'var(--muted-foreground)' }}>
                  {formatRelativeTime(post.created_at)}
                </span>
              </div>
              <span style={{ fontFamily: 'var(--font-sans)', color: 'var(--foreground)', wordBreak: 'break-word' }}>
                {post.body.slice(0, 110)}
                {post.body.length > 110 ? '…' : ''}
              </span>
            </button>
          ))}
        </div>
      </aside>
    );
  }

  const entry = selectedNodeName ? replayState.members[selectedNodeName] : undefined;
  if (!entry) return null;
  const { member } = entry;
  const unread = replayState.unreadCounts[member.name] ?? 0;

  const outgoing = Object.values(replayState.edges).filter((e) => e.from === member.name);
  const incoming = Object.values(replayState.edges).filter((e) => e.to === member.name);
  const memberTasks = Object.values(replayState.tasks).filter(
    (t) => t.owner_member_id === member.member_id || t.reviewer_member_id === member.member_id,
  );
  const memberPosts = replayState.posts
    .filter((p) => {
      const mName = p.author_member_id ? replayState.memberIdToName[p.author_member_id] : null;
      return mName === member.name || p.author_label.replace(/^@/, '') === member.name;
    })
    .slice(-5)
    .reverse();

  return (
    <aside class={styles.inspectorDrawer} aria-label="Member inspector">
      <div class={styles.inspectorHeader}>
        <strong style={{ fontFamily: 'var(--font-mono)' }}>@{member.name}</strong>
        <button type="button" class={styles.iconBtn} aria-label="Close inspector" onClick={onClose}>
          <CloseIcon size={13} />
        </button>
      </div>

      <div style={{ display: 'flex', flexWrap: 'wrap', gap: '6px' }}>
        <RoleBadge role={member.role} />
        <StateBadge state={member.state} />
        <ProviderChip provider={member.provider} model={member.model} />
      </div>

      <div class={styles.memberMeta} style={{ fontFamily: 'var(--font-mono)' }}>
        <span>sent: {entry.sentCount}</span>
        <span>recv: {entry.receivedCount}</span>
        <span>unread: {unread}</span>
        <span>bcast: {entry.broadcastCount}</span>
        {entry.nudgedCount > 0 && (
          <span style={{ color: 'var(--warning)' }}>nudged: {entry.nudgedCount}</span>
        )}
      </div>

      {member.worktree_branch && (
        <div class={styles.taskId}>
          branch: {member.worktree_branch}
          {member.has_unlanded_changes ? ' (unlanded!)' : ''}
        </div>
      )}

      <div style={{ display: 'flex', flexWrap: 'wrap', gap: '6px' }}>
        <button
          type="button"
          class={`${styles.btn} ${styles.btnSm} ${styles.btnPrimary}`}
          onClick={() => onOpenBoard({ from: member.name })}
        >
          View Board
        </button>
        {member.t3_thread_id && member.t3_thread_id.startsWith('http') && (
          <button
            type="button"
            class={`${styles.btn} ${styles.btnSm}`}
            onClick={() => void onOpenThreadLink(member.t3_thread_id!)}
          >
            <ExternalLinkIcon size={11} />
            Thread
          </button>
        )}
      </div>

      {memberTasks.length > 0 && (
        <div class={styles.inspectorSection}>
          <span class={styles.fieldLabel}>Tasks ({memberTasks.length})</span>
          {memberTasks.map((t) => (
            <button
              key={t.task_id}
              type="button"
              class={styles.inspectorEdgeRow}
              onClick={() => onOpenTask(t.task_id)}
            >
              <span style={{ overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>
                {t.task_id} {t.title}
              </span>
              <TaskStatusBadge status={t.status} />
            </button>
          ))}
        </div>
      )}

      {(outgoing.length > 0 || incoming.length > 0) && (
        <div class={styles.inspectorSection}>
          <span class={styles.fieldLabel}>Edges</span>
          {outgoing.map((e) => (
            <button
              key={e.id}
              type="button"
              class={styles.inspectorEdgeRow}
              onClick={() => onSelectNode(e.to)}
            >
              <span>→ @{e.to}</span>
              <span>{e.count}</span>
            </button>
          ))}
          {incoming.map((e) => (
            <button
              key={e.id}
              type="button"
              class={styles.inspectorEdgeRow}
              onClick={() => onSelectNode(e.from)}
            >
              <span>← @{e.from}</span>
              <span>{e.count}</span>
            </button>
          ))}
        </div>
      )}

      {memberPosts.length > 0 && (
        <div class={styles.inspectorSection}>
          <span class={styles.fieldLabel}>Recent Posts</span>
          {memberPosts.map((p) => (
            <button
              key={p.post_seq}
              type="button"
              class={styles.inspectorEdgeRow}
              style={{ flexDirection: 'column', alignItems: 'flex-start', textAlign: 'left' }}
              onClick={() => onOpenBoard({ from: member.name }, p.post_seq)}
            >
              <div style={{ display: 'flex', gap: '6px', alignItems: 'center' }}>
                <span>#{p.post_seq}</span>
                <KindPill kind={p.kind} />
              </div>
              <span style={{ fontFamily: 'var(--font-sans)', color: 'var(--foreground)' }}>
                {p.body.slice(0, 90)}
                {p.body.length > 90 ? '…' : ''}
              </span>
            </button>
          ))}
        </div>
      )}
    </aside>
  );
}
