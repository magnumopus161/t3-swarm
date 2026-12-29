import { useEffect, useMemo, useRef, useState } from 'preact/hooks';
import {
  POST_KINDS,
  type BoardPost,
  type Member,
  type MemberId,
  type MemberName,
  type PostKind,
  type PostSeq,
  type SwarmStatus,
  type Task,
  type TaskId,
} from '../../types/domain';
import type { BoardFilterState } from '../../state/store';
import { formatRelativeTime } from '../../utils/format';
import {
  extractActiveMentionQuery,
  splitBodyBlocks,
  tokenizeInlineBody,
} from '../../utils/mentions';
import { BeeAvatar } from '../Shared/BeeAvatar';
import { KindPill, ProviderChip, RoleBadge } from '../Shared/Badges';
import { MentionChip } from '../Shared/MentionChip';
import { ArrowDownIcon, CopyIcon, SearchIcon, SendIcon } from '../Shared/Icons';
import styles from '../../styles/app.module.css';

export interface BoardTabProps {
  swarmStatus: SwarmStatus;
  posts: BoardPost[];
  members: Member[];
  tasks: Task[];
  filter: BoardFilterState;
  lastReadPostSeq: PostSeq;
  follow: boolean;
  isReplayMode: boolean;
  highlightedPostSeq: PostSeq | null;
  busy: boolean;
  onFilterChange(patch: Partial<BoardFilterState>): void;
  onClearFilters(): void;
  onFollowChange(follow: boolean): void;
  onMarkReadUpTo(seq: PostSeq): void;
  onFocusMemberOnGraph(name: MemberName): void;
  onSendUserPost(payload: {
    body: string;
    kind: PostKind;
    task_id?: TaskId;
  }): Promise<void>;
}

function CollapsibleCodeBlock({
  content,
  lang,
  isDiff,
}: {
  content: string;
  lang?: string;
  isDiff: boolean;
}) {
  const lines = content.split(/\r?\n/);
  const shouldCollapse = lines.length > 12;
  const [expanded, setExpanded] = useState(!shouldCollapse);
  const [copied, setCopied] = useState(false);

  const stats = useMemo(() => {
    if (!isDiff) return null;
    let added = 0;
    let removed = 0;
    for (const l of lines) {
      if (l.startsWith('+') && !l.startsWith('+++')) added += 1;
      else if (l.startsWith('-') && !l.startsWith('---')) removed += 1;
    }
    return { added, removed };
  }, [isDiff, content]);

  const visibleLines = expanded ? lines : lines.slice(0, 8);

  const handleCopy = () => {
    void navigator.clipboard?.writeText(content).then(() => {
      setCopied(true);
      setTimeout(() => setCopied(false), 1200);
    });
  };

  return (
    <div class={styles.codeBlockWrap}>
      <div class={styles.codeBlockHead}>
        <span>
          {isDiff ? 'diff' : lang || 'code'} ({lines.length} lines)
          {stats && (
            <>
              {' '}
              <span style={{ color: 'var(--success)' }}>+{stats.added}</span>{' '}
              <span style={{ color: 'var(--destructive)' }}>-{stats.removed}</span>
            </>
          )}
        </span>
        <div style={{ display: 'flex', gap: '4px' }}>
          {shouldCollapse && (
            <button
              type="button"
              class={`${styles.btn} ${styles.btnSm} ${styles.btnGhost}`}
              onClick={() => setExpanded((v) => !v)}
            >
              {expanded ? 'Collapse' : `Expand (${lines.length})`}
            </button>
          )}
          <button
            type="button"
            class={`${styles.btn} ${styles.btnSm} ${styles.btnGhost}`}
            onClick={handleCopy}
          >
            <CopyIcon size={12} />
            {copied ? 'Copied' : 'Copy'}
          </button>
        </div>
      </div>
      <pre class={styles.codeBlockPre}>
        {visibleLines.map((line, idx) => {
          if (isDiff) {
            if (line.startsWith('+') && !line.startsWith('+++')) {
              return (
                <span key={idx} class={styles.diffAdd}>
                  {line}
                </span>
              );
            }
            if (line.startsWith('-') && !line.startsWith('---')) {
              return (
                <span key={idx} class={styles.diffDel}>
                  {line}
                </span>
              );
            }
            if (line.startsWith('@@')) {
              return (
                <span key={idx} class={styles.diffHunk}>
                  {line}
                </span>
              );
            }
          }
          return `${line}${idx < visibleLines.length - 1 ? '\n' : ''}`;
        })}
        {!expanded && shouldCollapse && (
          <span style={{ display: 'block', color: 'var(--muted-foreground)', marginTop: '4px' }}>
            … {lines.length - 8} more lines hidden
          </span>
        )}
      </pre>
    </div>
  );
}

export function BoardTab({
  swarmStatus,
  posts,
  members,
  tasks,
  filter,
  lastReadPostSeq,
  follow,
  isReplayMode,
  highlightedPostSeq,
  busy,
  onFilterChange,
  onClearFilters,
  onFollowChange,
  onMarkReadUpTo,
  onFocusMemberOnGraph,
  onSendUserPost,
}: BoardTabProps) {
  const feedRef = useRef<HTMLDivElement | null>(null);
  const composerRef = useRef<HTMLTextAreaElement | null>(null);
  const [searchDraft, setSearchDraft] = useState(filter.query);
  const lastEmittedQueryRef = useRef(filter.query);
  const [body, setBody] = useState('');
  const [kind, setKind] = useState<PostKind>('user');
  const [taskId, setTaskId] = useState<TaskId | ''>('');
  const [mentionQuery, setMentionQuery] = useState<string | null>(null);

  const memberById = useMemo(() => {
    const map = new Map<MemberId, Member>();
    for (const m of members) map.set(m.member_id, m);
    return map;
  }, [members]);

  useEffect(() => {
    if (filter.query !== lastEmittedQueryRef.current) {
      lastEmittedQueryRef.current = filter.query;
      setSearchDraft(filter.query);
    }
  }, [filter.query]);

  useEffect(() => {
    const timer = setTimeout(() => {
      if (searchDraft !== filter.query) {
        lastEmittedQueryRef.current = searchDraft;
        onFilterChange({ query: searchDraft });
      }
    }, 150);
    return () => clearTimeout(timer);
  }, [searchDraft]);

  const authorOptions = useMemo(() => {
    const set = new Set<string>();
    for (const p of posts) {
      const m = p.author_member_id ? memberById.get(p.author_member_id) : undefined;
      set.add(m ? m.name : p.author_label.replace(/^@/, ''));
    }
    return Array.from(set).sort();
  }, [posts, memberById]);

  const filteredPosts = useMemo(() => {
    const q = filter.query.trim().toLowerCase();
    return posts.filter((p) => {
      const authorMember = p.author_member_id ? memberById.get(p.author_member_id) : undefined;
      const authorName = (authorMember ? authorMember.name : p.author_label.replace(/^@/, '')).toLowerCase();
      if (filter.from && authorName !== filter.from.toLowerCase()) return false;
      if (filter.to) {
        const target = filter.to.toLowerCase();
        const mentioned = p.mentions.some((m) => m.replace(/^@/, '').toLowerCase() === target);
        if (!mentioned) return false;
      }
      if (filter.kinds.length > 0 && !filter.kinds.includes(p.kind)) return false;
      if (filter.taskId && p.task_id !== filter.taskId) return false;
      if (q) {
        const hay = `${p.body} ${p.task_id ?? ''} ${authorName} ${p.mentions.join(' ')}`.toLowerCase();
        if (!hay.includes(q)) return false;
      }
      return true;
    });
  }, [posts, filter, memberById]);

  const unreadCount = useMemo(
    () => posts.filter((p) => p.post_seq > lastReadPostSeq).length,
    [posts, lastReadPostSeq],
  );

  const firstUnreadSeq = useMemo(() => {
    const found = filteredPosts.find((p) => p.post_seq > lastReadPostSeq);
    return found?.post_seq ?? null;
  }, [filteredPosts, lastReadPostSeq]);

  useEffect(() => {
    if (!follow || !feedRef.current) return;
    feedRef.current.scrollTop = feedRef.current.scrollHeight;
    if (!isReplayMode && posts.length > 0) {
      const maxSeq = posts[posts.length - 1].post_seq;
      if (maxSeq > lastReadPostSeq) {
        onMarkReadUpTo(maxSeq);
      }
    }
  }, [filteredPosts.length, follow, isReplayMode]);

  useEffect(() => {
    if (!highlightedPostSeq || !feedRef.current) return;
    const el = feedRef.current.querySelector(`[data-post-seq="${highlightedPostSeq}"]`);
    if (el) {
      el.scrollIntoView({ block: 'center', behavior: 'smooth' });
    }
  }, [highlightedPostSeq, filteredPosts.length]);

  const handleScroll = () => {
    const el = feedRef.current;
    if (!el) return;
    const distFromBottom = el.scrollHeight - el.scrollTop - el.clientHeight;
    if (distFromBottom > 64 && follow) {
      onFollowChange(false);
    } else if (distFromBottom <= 16) {
      if (!follow) onFollowChange(true);
      if (!isReplayMode && posts.length > 0) {
        onMarkReadUpTo(posts[posts.length - 1].post_seq);
      }
    }
  };

  const scrollToLatest = () => {
    onFollowChange(true);
    if (feedRef.current) {
      feedRef.current.scrollTop = feedRef.current.scrollHeight;
    }
    if (!isReplayMode && posts.length > 0) {
      onMarkReadUpTo(posts[posts.length - 1].post_seq);
    }
  };

  const mentionSuggestions = useMemo(() => {
    if (mentionQuery === null) return [];
    const options = ['all', ...members.filter((m) => m.state !== 'killed').map((m) => m.name)];
    return options.filter((name) => name.toLowerCase().startsWith(mentionQuery)).slice(0, 6);
  }, [mentionQuery, members]);

  const insertMention = (name: string) => {
    const el = composerRef.current;
    if (!el) return;
    const pos = el.selectionStart ?? body.length;
    const before = body.slice(0, pos).replace(/@[a-z0-9_-]*$/i, `@${name} `);
    const after = body.slice(pos);
    setBody(`${before}${after}`);
    setMentionQuery(null);
    setTimeout(() => {
      el.focus();
      el.setSelectionRange(before.length, before.length);
    }, 0);
  };

  const composerDisabled = busy || isReplayMode || swarmStatus === 'closed';

  const handleSubmit = async () => {
    const trimmed = body.trim();
    if (!trimmed || composerDisabled) return;
    try {
      await onSendUserPost({
        body: trimmed,
        kind,
        ...(taskId ? { task_id: taskId } : {}),
      });
      setBody('');
      setMentionQuery(null);
      onFollowChange(true);
    } catch {
      // Error displayed in root banner
    }
  };

  const hasActiveFilters = Boolean(
    filter.query || filter.from || filter.to || filter.kinds.length > 0 || filter.taskId,
  );

  return (
    <div class={styles.boardShell}>
      {/* Antigravity sleek Search & compact Filter Bar */}
      <div class={styles.filterBar}>
        <div class={styles.searchRow}>
          <div style={{ position: 'relative', display: 'flex', alignItems: 'center', flex: '1 1 180px', minWidth: '120px' }}>
            <span style={{ position: 'absolute', left: '10px', color: 'var(--muted-foreground)', display: 'inline-flex', pointerEvents: 'none' }}>
              <SearchIcon size={13} />
            </span>
            <input
              type="search"
              class={`${styles.input} ${styles.searchInput}`}
              style={{ paddingLeft: '30px' }}
              placeholder="Search posts, tasks, mentions…"
              value={searchDraft}
              onInput={(e) => setSearchDraft((e.target as HTMLInputElement).value)}
            />
          </div>

          <button
            type="button"
            class={`${styles.btn} ${styles.btnSm} ${follow ? styles.btnFollowActive : styles.btnGhost}`}
            onClick={() => (follow ? onFollowChange(false) : scrollToLatest())}
          >
            Follow: {follow ? 'On' : 'Off'}
          </button>

          {hasActiveFilters && (
            <button type="button" class={`${styles.btn} ${styles.btnSm} ${styles.btnGhost}`} onClick={onClearFilters}>
              Clear
            </button>
          )}
        </div>

        <div class={styles.filterSubRow}>
          <select
            class={styles.selectCompact}
            aria-label="Filter by author"
            value={filter.from ?? ''}
            onChange={(e) =>
              onFilterChange({ from: (e.target as HTMLSelectElement).value || null })
            }
          >
            <option value="">From: all</option>
            {authorOptions.map((a) => (
              <option key={a} value={a}>
                From: {a}
              </option>
            ))}
          </select>

          <select
            class={styles.selectCompact}
            aria-label="Filter by mention"
            value={filter.to ?? ''}
            onChange={(e) =>
              onFilterChange({ to: (e.target as HTMLSelectElement).value || null })
            }
          >
            <option value="">To: all</option>
            <option value="all">@all</option>
            {members.map((m) => (
              <option key={m.member_id} value={m.name}>
                @{m.name}
              </option>
            ))}
          </select>

          <select
            class={styles.selectCompact}
            aria-label="Filter by kind"
            value={filter.kinds[0] ?? ''}
            onChange={(e) => {
              const v = (e.target as HTMLSelectElement).value as PostKind | '';
              onFilterChange({ kinds: v ? [v] : [] });
            }}
          >
            <option value="">Kind: all</option>
            {POST_KINDS.map((k) => (
              <option key={k} value={k}>
                {k}
              </option>
            ))}
          </select>

          <select
            class={styles.selectCompact}
            aria-label="Filter by task"
            value={filter.taskId ?? ''}
            onChange={(e) =>
              onFilterChange({ taskId: (e.target as HTMLSelectElement).value || null })
            }
          >
            <option value="">Task: all</option>
            {tasks.map((t) => (
              <option key={t.task_id} value={t.task_id}>
                {t.task_id}
              </option>
            ))}
          </select>
        </div>
      </div>

      {/* Feed */}
      <div ref={feedRef} class={styles.boardFeed} onScroll={handleScroll}>
        {filteredPosts.length === 0 ? (
          <div class={styles.emptyState}>
            <div class={styles.emptyTitle}>
              {posts.length === 0 ? 'No board posts yet' : 'No posts match current filters'}
            </div>
            <div>
              {posts.length === 0
                ? 'Agent updates, reviews, verdicts, and user steers will stream here.'
                : 'Try clearing or widening your filters.'}
            </div>
          </div>
        ) : (
          filteredPosts.map((post) => {
            const authorMember = post.author_member_id
              ? memberById.get(post.author_member_id)
              : undefined;
            const authorName = authorMember ? authorMember.name : post.author_label.replace(/^@/, '');
            const blocks = splitBodyBlocks(post.body);
            const showDivider = firstUnreadSeq !== null && post.post_seq === firstUnreadSeq;
            const isHighlighted = post.post_seq === highlightedPostSeq;

            return (
              <div key={post.post_seq}>
                {showDivider && (
                  <div class={styles.unreadDivider}>New</div>
                )}
                <article
                  data-post-seq={post.post_seq}
                  class={`${styles.postCard} ${isHighlighted ? styles.postCardHighlighted : ''}`}
                >
                  <div class={styles.postAvatarCol}>
                    <BeeAvatar
                      name={authorName}
                      role={
                        authorMember
                          ? authorMember.role
                          : post.kind === 'user'
                            ? 'user'
                            : 'system'
                      }
                      state={authorMember?.state ?? 'active'}
                      size={28}
                    />
                  </div>

                  <div class={styles.postContentCol}>
                    <div class={styles.postHead}>
                      <span class={styles.postAuthor}>
                        {authorMember ? `@${authorName}` : authorName}
                      </span>
                      {post.mentions.length > 0 && (
                        <>
                          <span class={styles.postArrow} aria-hidden="true">→</span>
                          {post.mentions.slice(0, 4).map((m) => {
                            const clean = m.replace(/^@/, '');
                            return (
                              <span key={clean} class={styles.recipientChip}>
                                @{clean}
                              </span>
                            );
                          })}
                        </>
                      )}
                      <KindPill kind={post.kind} />
                      {authorMember && <RoleBadge role={authorMember.role} />}
                      {authorMember && (
                        <ProviderChip
                          provider={authorMember.provider}
                          model={authorMember.model}
                          className={styles.postProviderQuiet}
                        />
                      )}
                      {post.task_id && (
                        <button
                          type="button"
                          class={`${styles.badge} ${styles.monoBadge}`}
                          onClick={() => onFilterChange({ taskId: post.task_id })}
                          title={`Filter board by ${post.task_id}`}
                        >
                          {post.task_id}
                        </button>
                      )}
                      {post.bounce_exceeded && (
                        <span
                          class={styles.badge}
                          style={{
                            color: 'var(--destructive)',
                            background: 'var(--destructive-surface)',
                            borderColor: 'color-mix(in srgb, var(--destructive) 40%, transparent)',
                          }}
                        >
                          bounce limit
                        </span>
                      )}
                      <span class={styles.postMetaRight}>
                        <span class={styles.postSeq}>#{post.post_seq}</span>
                        <span>·</span>
                        <span class={styles.postTime} title={post.created_at}>
                          {formatRelativeTime(post.created_at)}
                        </span>
                      </span>
                    </div>

                    <div class={styles.postBody}>
                      {blocks.map((block, bIdx) => {
                        if (block.type === 'code' || block.type === 'diff') {
                          return (
                            <CollapsibleCodeBlock
                              key={bIdx}
                              content={block.content}
                              lang={block.lang}
                              isDiff={block.type === 'diff'}
                            />
                          );
                        }
                        const segments = tokenizeInlineBody(block.content);
                        return (
                          <div key={bIdx}>
                            {segments.map((seg, sIdx) => {
                              if (seg.type === 'mention') {
                                return (
                                  <MentionChip
                                    key={sIdx}
                                    name={seg.target}
                                    onFilter={(name) => onFilterChange({ to: name })}
                                    onFocusGraph={onFocusMemberOnGraph}
                                  />
                                );
                              }
                              if (seg.type === 'code') {
                                return (
                                  <code key={sIdx} class={styles.inlineCode}>
                                    {seg.value}
                                  </code>
                                );
                              }
                              return <span key={sIdx}>{seg.value}</span>;
                            })}
                          </div>
                        );
                      })}
                    </div>
                  </div>
                </article>
              </div>
            );
          })
        )}
      </div>

      {!follow && unreadCount > 0 && (
        <button
          type="button"
          class={`${styles.btn} ${styles.btnPrimary} ${styles.newJumpBtn}`}
          onClick={scrollToLatest}
        >
          <ArrowDownIcon size={13} />
          {unreadCount} new
        </button>
      )}

      {/* QuickSteerComposer */}
      <div class={styles.composer}>
        {mentionSuggestions.length > 0 && (
          <div class={styles.mentionSuggest}>
            {mentionSuggestions.map((name) => (
              <button
                key={name}
                type="button"
                class={styles.mentionChip}
                onClick={() => insertMention(name)}
              >
                @{name}
              </button>
            ))}
          </div>
        )}
        <textarea
          ref={composerRef}
          class={styles.textarea}
          disabled={composerDisabled}
          placeholder={
            swarmStatus === 'closed'
              ? 'Swarm is closed — posting is disabled.'
              : isReplayMode
                ? 'Exit Replay mode (Go Live) to send a steer post.'
                : 'Post a steer or message to the board… use @name or @all (Ctrl+Enter to send)'
          }
          value={body}
          onInput={(e) => {
            const el = e.target as HTMLTextAreaElement;
            setBody(el.value);
            setMentionQuery(extractActiveMentionQuery(el.value, el.selectionStart ?? el.value.length));
          }}
          onKeyDown={(e) => {
            if ((e.ctrlKey || e.metaKey) && e.key === 'Enter') {
              e.preventDefault();
              void handleSubmit();
            }
          }}
        />
        <div class={styles.composerRow}>
          <select
            class={styles.select}
            disabled={composerDisabled}
            aria-label="Post kind"
            value={kind}
            onChange={(e) => setKind((e.target as HTMLSelectElement).value as PostKind)}
          >
            <option value="user">kind: user</option>
            <option value="brief">kind: brief</option>
            <option value="alert">kind: alert</option>
          </select>
          <select
            class={styles.select}
            disabled={composerDisabled}
            aria-label="Link task"
            value={taskId}
            onChange={(e) => setTaskId((e.target as HTMLSelectElement).value)}
          >
            <option value="">No task link</option>
            {tasks.map((t) => (
              <option key={t.task_id} value={t.task_id}>
                {t.task_id}: {t.title.slice(0, 28)}
              </option>
            ))}
          </select>
          <button
            type="button"
            class={`${styles.btn} ${styles.btnPrimary}`}
            style={{ marginLeft: 'auto' }}
            disabled={composerDisabled || body.trim().length === 0}
            onClick={() => void handleSubmit()}
          >
            <SendIcon size={13} />
            Send
          </button>
        </div>
      </div>
    </div>
  );
}
