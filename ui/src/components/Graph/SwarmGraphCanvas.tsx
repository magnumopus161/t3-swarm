import type { ComponentType } from 'preact';
import { useEffect, useMemo, useRef, useState } from 'preact/hooks';
import {
  Handle, Position, ReactFlow, type Edge, type EdgeProps, type EdgeTypes,
  type Node, type NodeProps, type NodeTypes, type ReactFlowInstance, type ReactFlowProps,
  type XYPosition,
} from '@xyflow/react';
import '@xyflow/react/dist/style.css';
import './swarm-flow.css';
import type { Member, MemberName } from '../../types/domain';
import type { ActivePulse, ReplayState } from '../../state/replay-engine';
import { stateColorVar } from '../../utils/format';
import { BeeAvatar } from '../Shared/BeeAvatar';
import { FitIcon, ResetIcon } from '../Shared/Icons';
import styles from '../../styles/app.module.css';

type Agent = Node<{ member: Member; unread: number; broadcast?: number; nudged: boolean }, 'agent'>;
type Mention = Edge<{ count: number; broadcast: boolean; reverse: boolean; active: boolean;
  dim: boolean; pulse?: ActivePulse }, 'mention'>;

// Vite aliases React to preact/compat. Keep the JSX type boundary local.
const Flow = ReactFlow as unknown as ComponentType<ReactFlowProps<Agent, Mention>>;
const Port = Handle as unknown as ComponentType<{ type: 'source' | 'target'; position: Position; className: string }>;
const WIDTH = 208;
const HEIGHT = 72;
const fitOptions = { padding: 0.18, maxZoom: 1.2 };

function AgentCard({ data, selected }: NodeProps<Agent>) {
  const { member, unread, broadcast, nudged } = data;
  const { name, role, state, pending_approval_count: approvals } = member;
  return (
    <div class="hive-agent" data-node-name={name} data-role={role} data-state={state}
      data-selected={selected ? 'yes' : undefined} title={`@${name} · ${role} · ${state.replaceAll('_', ' ')}`}>
      <Port type="source" position={Position.Bottom} className="hive-port" />
      <Port type="target" position={Position.Top} className="hive-port" />
      {broadcast != null && <span key={broadcast} class="hive-ripple" />}
      <BeeAvatar name={name} role={role} state={state} size={38} />
      <div class="hive-identity">
        <strong>@{name}</strong>
        <small><i style={{ background: stateColorVar(state) }} />{role} · {state.replaceAll('_', ' ')}</small>
      </div>
      <span class="hive-flags">
        {nudged && <span class="hive-flag-nudged">Nudged</span>}
        {approvals > 0 && (
          <span class="hive-flag-approvals" title={`${approvals} pending approvals`}>
            ! {approvals}
          </span>
        )}
        {unread > 0 && (
          <span class="hive-flag-unread" title={`${unread} unread`}>
            {unread > 99 ? '99+' : unread}
          </span>
        )}
      </span>
    </div>
  );
}

function MentionArc({ sourceX, sourceY, targetX, targetY, data }: EdgeProps<Mention>) {
  if (!data) return null;
  const dx = targetX - sourceX;
  const dy = targetY - sourceY;
  const distance = Math.hypot(dx, dy);
  if (!distance) return null;
  const bend = Math.min(distance * 0.24, data.reverse ? 78 : 30);
  const cx = (sourceX + targetX) / 2 - dy / distance * bend;
  const cy = (sourceY + targetY) / 2 + dx / distance * bend;
  // Intersect each card with the tangent toward the quadratic control point.
  function anchor(x: number, y: number) {
    const scale = 1 / Math.max(Math.abs(cx - x) / (WIDTH / 2 + 4), Math.abs(cy - y) / (HEIGHT / 2 + 4));
    return { x: x + (cx - x) * scale, y: y + (cy - y) * scale };
  }
  const a = anchor(sourceX, sourceY);
  const b = anchor(targetX, targetY);
  const angle = Math.atan2(b.y - cy, b.x - cx) * 180 / Math.PI;
  const path = `M${a.x},${a.y} Q${cx},${cy} ${b.x},${b.y}`;
  const { pulse, active, count } = data;
  const lx = (a.x + 2 * cx + b.x) / 4;
  const ly = (a.y + 2 * cy + b.y) / 4;
  const pillW = count >= 10 ? 24 : 18;
  return (
    <g opacity={data.dim ? 0.22 : 1}
      class={active ? 'hive-arc hive-arc-active' : 'hive-arc'}>
      <path d={path} fill="none" stroke="transparent" strokeWidth={20} />
      <path d={path} fill="none" stroke="currentColor" strokeWidth={Math.min(4, 1 + Math.log2(count + 1) * 0.65)}
        strokeDasharray={data.broadcast ? '5 5' : undefined} />
      <path transform={`translate(${b.x} ${b.y}) rotate(${angle})`} d="M1 0 -9 -5 -7 0 -9 5Z" fill="currentColor" />
      {count > 1 && (
        <g transform={`translate(${lx} ${ly})`}>
          <rect
            x={-pillW / 2}
            y={-8}
            width={pillW}
            height={16}
            rx={8}
            fill="var(--capsule-bg)"
            stroke={active ? 'var(--primary)' : 'var(--capsule-stroke)'}
            stroke-width="1"
          />
          <text textAnchor="middle" dominantBaseline="central">{count}</text>
        </g>
      )}
      {pulse && <circle key={pulse.startedAtEventSeq} class="hive-pollen" r="4.5" style={{ offsetPath: `path('${path}')` }}
        fill={pulse.kind === 'alert' ? 'var(--destructive)' : 'var(--primary)'} />}
    </g>
  );
}

const nodeTypes = { agent: AgentCard } as unknown as NodeTypes;
const edgeTypes = { mention: MentionArc } as unknown as EdgeTypes;

export interface SwarmGraphCanvasProps {
  replayState: ReplayState;
  selectedNodeName: MemberName | null;
  selectedEdgeId: string | null;
  onSelectNode(name: MemberName | null): void;
  onSelectEdge(edgeId: string | null): void;
}

export function SwarmGraphCanvas({
  replayState,
  selectedNodeName,
  selectedEdgeId,
  onSelectNode,
  onSelectEdge,
}: SwarmGraphCanvasProps) {
  const flow = useRef<ReactFlowInstance<Agent, Mention> | null>(null);
  const [positions, setPositions] = useState(new Map<string, XYPosition>());
  const [reset, setReset] = useState(0);
  const [hideInactive, setHideInactive] = useState(false);
  const [expandAll, setExpandAll] = useState(true);
  const [hoveredNode, setHoveredNode] = useState<MemberName | null>(null);
  const [hoveredEdge, setHoveredEdge] = useState<string | null>(null);
  const broadcastEdgeIds = useMemo(() => {
    const set = new Set<string>();
    for (const p of replayState.posts) {
      if (!p.mentions.some((m) => m.replace(/^@/, '').toLowerCase() === 'all')) continue;
      const authorMember = p.author_member_id
        ? Object.values(replayState.members).find((e) => e.member.member_id === p.author_member_id)?.member
        : undefined;
      const fromName = authorMember ? authorMember.name : p.author_label.replace(/^@/, '');
      for (const m of Object.values(replayState.members)) {
        if (m.member.name !== fromName) set.add(`${fromName}->${m.member.name}`);
      }
    }
    return set;
  }, [replayState.posts, replayState.members]);

  const broadcastPostCount = useMemo(
    () => replayState.posts.filter((p) => p.mentions.some((m) => m.replace(/^@/, '').toLowerCase() === 'all')).length,
    [replayState.posts],
  );

  const memberEntries = useMemo(() => {
    const all = Object.values(replayState.members).sort((a, b) => a.member.name.localeCompare(b.member.name));
    if (!hideInactive) return all;
    return all.filter((e) => e.member.state !== 'killed' || e.member.role === 'coordinator');
  }, [replayState.members, hideInactive]);

  const visibleMemberNames = useMemo(() => new Set(memberEntries.map((m) => m.member.name)), [memberEntries]);

  const edgeList = useMemo(
    () =>
      Object.values(replayState.edges)
        .filter((e) => visibleMemberNames.has(e.from) && visibleMemberNames.has(e.to))
        .filter((e) => expandAll || !broadcastEdgeIds.has(e.id))
        .sort((a, b) => a.id.localeCompare(b.id)),
    [replayState.edges, visibleMemberNames, expandAll, broadcastEdgeIds],
  );

  const memberKey = JSON.stringify(memberEntries.map(({ member }) => [member.name, member.role]));
  const stage = useRef<HTMLDivElement>(null);
  const handleFit = () => { void flow.current?.fitView(fitOptions); };
  const handleReset = () => {
    setPositions(new Map());
    setReset(value => value + 1);
  };
  useEffect(() => {
    if (!stage.current) return;
    const observer = new ResizeObserver(handleFit);
    observer.observe(stage.current);
    const frame = requestAnimationFrame(handleFit);
    return () => {
      observer.disconnect();
      cancelAnimationFrame(frame);
    };
  }, [memberKey, reset]);

  const coordinator = memberEntries.find(({ member }) => member.role === 'coordinator');
  const workers = memberEntries.filter(entry => entry !== coordinator);
  const columns = Math.max(1, Math.ceil(Math.sqrt(workers.length * 0.85)));
  const nodes: Agent[] = memberEntries.map(entry => {
    const { member } = entry;
    const id = member.name;
    const index = workers.indexOf(entry);
    const row = Math.floor(index / columns);
    const rowSize = Math.min(columns, workers.length - row * columns);
    const position = index < 0 ? { x: 0, y: -190 } : {
      x: (index % columns - (rowSize - 1) / 2) * 304,
      y: row * 188,
    };
    const unread = replayState.unreadCounts[id] ?? 0;
    const post = replayState.highlightedPost;
    const nudged = replayState.lastEvent?.event_type === 'monitor.nudged' &&
      !!replayState.monitorNudges.at(-1)?.targetNames.includes(id);
    return {
      id, type: 'agent', position: positions.get(id) ?? position, width: WIDTH, height: HEIGHT,
      selected: id === selectedNodeName, ariaRole: 'button',
      ariaLabel: `@${id}, ${member.role}, ${member.state.replaceAll('_', ' ')}, ${unread} unread, ${member.pending_approval_count} pending approvals${nudged ? ', nudged' : ''}`,
      data: { member, unread, nudged, broadcast: post?.isBroadcast && post.from === id ? post.event_seq : undefined },
    };
  });
  const edgeIds = new Set(edgeList.map(edge => edge.id));
  const focus = hoveredNode ?? selectedNodeName;
  const pulses = new Map(replayState.activePulses.slice(0, 12).map(pulse => [pulse.edgeId, pulse]));
  const edges: Mention[] = edgeList.map(({ id, from, to, count, lastPostSeq }) => {
    const broadcast = broadcastEdgeIds.has(id);
    const active = id === selectedEdgeId || id === hoveredEdge || from === focus || to === focus ||
      lastPostSeq === replayState.highlightedPost?.post_seq;
    return {
      id, type: 'mention', source: from, target: to, selected: selectedEdgeId === id,
      ariaRole: 'button', ariaLabel: `@${from} to @${to}, ${count} mentions${broadcast ? ' via @all' : ''}`,
      data: { count, broadcast, active, dim: !!focus && !active,
        reverse: edgeIds.has(`${to}->${from}`), pulse: pulses.get(id) },
    };
  });
  function selectNode(id: string | null) {
    onSelectEdge(null);
    onSelectNode(id);
  }
  function selectEdge(id: string) {
    onSelectNode(null);
    onSelectEdge(id);
  }

  if (memberEntries.length === 0) {
    return (
      <div class={styles.graphCanvasPane} style={{ alignItems: 'center', justifyContent: 'center', padding: '24px' }}>
        <div class={styles.emptyState}>
          <div class={styles.emptyTitle}>No graph nodes yet</div>
          <div>Add members to visualize the hive topology and @mention flows.</div>
        </div>
      </div>
    );
  }

  return (
    <div class={styles.graphCanvasPane}>
      {/* Antigravity slim toggle bar */}
      <div class={styles.graphUtilityBar}>
        <div style={{ display: 'flex', gap: '4px', alignItems: 'center' }}>
          <button type="button" class={`${styles.btn} ${styles.btnSm} ${styles.btnGhost}`} onClick={handleFit}>
            <FitIcon size={12} />
            Fit
          </button>
          <button type="button" class={`${styles.btn} ${styles.btnSm} ${styles.btnGhost}`} onClick={handleReset}>
            <ResetIcon size={12} />
            Reset
          </button>
        </div>

        <div class={styles.graphToggleGroup}>
          <label class={styles.toggleLabel}>
            <button
              type="button"
              role="switch"
              aria-label="Hide inactive" aria-checked={hideInactive}
              class={`${styles.toggleSwitch} ${hideInactive ? styles.toggleSwitchOn : ''}`}
              onClick={() => setHideInactive((v) => !v)}
            >
              <span class={styles.toggleThumb} />
            </button>
            <span>Hide inactive</span>
          </label>
          <label class={styles.toggleLabel}>
            <button
              type="button"
              role="switch"
              aria-label="Expand @all" aria-checked={expandAll}
              class={`${styles.toggleSwitch} ${expandAll ? styles.toggleSwitchOn : ''}`}
              onClick={() => setExpandAll((v) => !v)}
            >
              <span class={styles.toggleThumb} />
            </button>
            <span>Expand @all</span>
          </label>
        </div>
      </div>

      <div ref={stage} class="hive-stage" onKeyDownCapture={event => {
        if (event.key === 'Escape') return selectNode(null);
        if (event.key !== 'Enter' && event.key !== ' ') return;
        const item = (event.target as Element).closest('.react-flow__node, .react-flow__edge');
        const id = item?.getAttribute('data-id');
        if (!item || !id) return;
        event.preventDefault();
        event.stopPropagation();
        if (item.classList.contains('react-flow__node')) selectNode(id);
        else selectEdge(id);
      }}>
        <Flow aria-label="Swarm topology graph" nodes={nodes} edges={edges}
          nodeTypes={nodeTypes} edgeTypes={edgeTypes} fitView fitViewOptions={fitOptions}
          minZoom={0.1} maxZoom={2.8} nodesConnectable={false} edgesReconnectable={false}
          deleteKeyCode={null} multiSelectionKeyCode={null} selectionKeyCode={null}
          onInit={instance => { flow.current = instance; }}
          onNodesChange={changes => {
            const moved = changes.applyTo(nodes).filter((node, i) => node.position !== nodes[i]?.position);
            if (moved.length) setPositions(previous => {
              const next = new Map(previous);
              for (const node of moved) next.set(node.id, node.position);
              return next;
            });
          }}
          onNodeClick={(_, node) => selectNode(node.id)}
          onEdgeClick={(_, edge) => selectEdge(edge.id)}
          onPaneClick={() => selectNode(null)}
          onNodeMouseEnter={(_, node) => setHoveredNode(node.id)}
          onNodeMouseLeave={() => setHoveredNode(null)}
          onEdgeMouseEnter={(_, edge) => setHoveredEdge(edge.id)}
          onEdgeMouseLeave={() => setHoveredEdge(null)}
        />
      </div>

      <div class={styles.graphLegend}>
        <span class={styles.legendItem}>
          <svg width="18" height="8" viewBox="0 0 18 8" aria-hidden="true">
            <line x1="0" y1="4" x2="13" y2="4" stroke="var(--edge-stroke)" stroke-width="1.4" />
            <path d="M12 1.5L17 4L12 6.5Z" fill="var(--edge-stroke)" />
          </svg>
          <span>@mention, width = count</span>
        </span>
        <span class={styles.legendItem}>
          <svg width="18" height="8" viewBox="0 0 18 8" aria-hidden="true">
            <line x1="0" y1="4" x2="13" y2="4" stroke="var(--edge-stroke)" stroke-width="1.4" stroke-dasharray="3 2.5" />
            <path d="M12 1.5L17 4L12 6.5Z" fill="var(--edge-stroke)" />
          </svg>
          <span>via @all ({broadcastPostCount})</span>
        </span>
        <span class={styles.legendItem}>
          <svg width="14" height="12" viewBox="0 0 14 12" aria-hidden="true">
            <rect x="1" y="2" width="12" height="8" rx="4" fill="none" stroke="var(--primary)" stroke-width="1" stroke-dasharray="2.2 2" />
          </svg>
          <span>coordinator</span>
        </span>
      </div>
    </div>
  );
}
