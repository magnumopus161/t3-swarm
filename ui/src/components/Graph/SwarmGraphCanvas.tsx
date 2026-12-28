import { useEffect, useMemo, useRef, useState } from 'preact/hooks';
import {
  forceCenter,
  forceCollide,
  forceLink,
  forceManyBody,
  forceSimulation,
  type Simulation,
  type SimulationLinkDatum,
  type SimulationNodeDatum,
} from 'd3-force';
import { drag } from 'd3-drag';
import { select } from 'd3-selection';
import { zoom, zoomIdentity, type ZoomBehavior } from 'd3-zoom';
import type { MemberName, MemberRole } from '../../types/domain';
import type { ActivePulse, GraphEdgeState, ReplayState } from '../../state/replay-engine';
import { stateColorVar } from '../../utils/format';
import { BeeSvgGlyph, getMemberBeePalette } from '../Shared/BeeAvatar';
import { FitIcon, ResetIcon } from '../Shared/Icons';
import styles from '../../styles/app.module.css';

interface SimNode extends SimulationNodeDatum {
  id: MemberName;
  role: MemberRole;
  w: number;
  h: number;
  x: number;
  y: number;
}

interface SimLink extends SimulationLinkDatum<SimNode> {
  id: string;
  count: number;
}

export interface SwarmGraphCanvasProps {
  replayState: ReplayState;
  selectedNodeName: MemberName | null;
  selectedEdgeId: string | null;
  onSelectNode(name: MemberName | null): void;
  onSelectEdge(edgeId: string | null): void;
}

const CAPSULE_H = 34;

function capsuleWidth(name: string): number {
  return Math.max(106, Math.min(200, 56 + name.length * 7.6));
}

function edgeStrokeWidth(postCount: number): number {
  return Math.min(4.8, Math.max(1.3, 1.1 + Math.log2(1 + postCount) * 1.1));
}

/**
 * Ray intersection distance from capsule center to its rounded-rectangle boundary,
 * ensuring curved mention arrows always terminate crisply at the capsule edge.
 */
function capsuleAnchor(
  center: { x: number; y: number },
  target: { x: number; y: number },
  w: number,
  h: number,
  extraPad: number,
): { x: number; y: number } {
  const dx = target.x - center.x;
  const dy = target.y - center.y;
  const dist = Math.hypot(dx, dy);
  if (dist < 1) return center;
  const ux = dx / dist;
  const uy = dy / dist;
  const rx = w / 2 + extraPad;
  const ry = h / 2 + extraPad;
  // Smooth ellipse approximation of a pill capsule feels natural on curved arrows
  const t = 1 / Math.hypot(ux / rx, uy / ry);
  return { x: center.x + ux * t, y: center.y + uy * t };
}

function hashSeed(str: string): number {
  let h = 2166136261;
  for (let i = 0; i < str.length; i++) {
    h ^= str.charCodeAt(i);
    h = Math.imul(h, 16777619);
  }
  return (h >>> 0) / 4294967295;
}

interface ComputedEdgeGeom {
  edge: GraphEdgeState;
  pathD: string;
  midX: number;
  midY: number;
  isBroadcast: boolean;
}

function computeEdgeGeometry(
  edge: GraphEdgeState,
  fromPos: { x: number; y: number },
  toPos: { x: number; y: number },
  fromW: number,
  toW: number,
  hasReverse: boolean,
  isBroadcast: boolean,
): ComputedEdgeGeom | null {
  const dx = toPos.x - fromPos.x;
  const dy = toPos.y - fromPos.y;
  const dist = Math.hypot(dx, dy);
  if (dist < 1) return null;

  const start = capsuleAnchor(fromPos, toPos, fromW, CAPSULE_H, 4);
  const end = capsuleAnchor(toPos, fromPos, toW, CAPSULE_H, 9);

  const nx = -dy / dist;
  const ny = dx / dist;
  const offset = hasReverse
    ? Math.max(26, Math.min(58, dist * 0.22))
    : Math.max(14, Math.min(34, dist * 0.13));

  const cx = (start.x + end.x) / 2 + nx * offset;
  const cy = (start.y + end.y) / 2 + ny * offset;
  const midX = 0.25 * start.x + 0.5 * cx + 0.25 * end.x;
  const midY = 0.25 * start.y + 0.5 * cy + 0.25 * end.y;

  return {
    edge,
    pathD: `M ${start.x.toFixed(1)} ${start.y.toFixed(1)} Q ${cx.toFixed(1)} ${cy.toFixed(1)} ${end.x.toFixed(1)} ${end.y.toFixed(1)}`,
    midX,
    midY,
    isBroadcast,
  };
}

export function SwarmGraphCanvas({
  replayState,
  selectedNodeName,
  selectedEdgeId,
  onSelectNode,
  onSelectEdge,
}: SwarmGraphCanvasProps) {
  const svgRef = useRef<SVGSVGElement | null>(null);
  const gRef = useRef<SVGGElement | null>(null);
  const simRef = useRef<Simulation<SimNode, SimLink> | null>(null);
  const zoomRef = useRef<ZoomBehavior<SVGSVGElement, unknown> | null>(null);
  const nodePosRef = useRef<Map<MemberName, SimNode>>(new Map());
  const pathRefs = useRef<Map<string, SVGPathElement>>(new Map());

  const [positions, setPositions] = useState<Record<MemberName, { x: number; y: number }>>({});
  const [hideInactive, setHideInactive] = useState(false);
  const [expandAll, setExpandAll] = useState(true);
  const [hoveredNode, setHoveredNode] = useState<MemberName | null>(null);
  const [hoveredEdge, setHoveredEdge] = useState<string | null>(null);
  const [pulseDots, setPulseDots] = useState<Array<{ key: string; x: number; y: number; color: string }>>([]);
  const [broadcastNode, setBroadcastNode] = useState<MemberName | null>(null);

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

  const memberKey = memberEntries.map((m) => m.member.name).join(',');
  const edgeKey = edgeList.map((e) => e.id).join(',');

  // Setup d3-zoom once
  useEffect(() => {
    const svgEl = svgRef.current;
    const gEl = gRef.current;
    if (!svgEl || !gEl) return;

    const behavior = zoom<SVGSVGElement, unknown>()
      .scaleExtent([0.4, 2.8])
      .on('zoom', (event) => {
        select(gEl).attr('transform', event.transform.toString());
      });

    zoomRef.current = behavior;
    select(svgEl).call(behavior);

    const rect = svgEl.getBoundingClientRect();
    const cx = rect.width > 0 ? rect.width / 2 : 340;
    const cy = rect.height > 0 ? rect.height / 2 : 200;
    select(svgEl).call(behavior.transform, zoomIdentity.translate(cx, cy).scale(Math.min(1.32, Math.max(0.65, rect.width / 680), Math.max(0.65, rect.height / 370))));

    return () => {
      select(svgEl).on('.zoom', null);
    };
  }, []);

  // Deterministic D3-force layout with coordinator pinned gracefully at top-center
  useEffect(() => {
    if (memberEntries.length === 0) {
      setPositions({});
      return;
    }

    const nodes: SimNode[] = memberEntries.map((entry, idx) => {
      const w = capsuleWidth(entry.member.name);
      const existing = nodePosRef.current.get(entry.member.name);
      if (existing) {
        existing.role = entry.member.role;
        existing.w = w;
        return existing;
      }
      const isCoord = entry.member.role === 'coordinator';
      const othersCount = Math.max(1, memberEntries.length - 1);
      const arcAngle = ((idx - 0.5) / othersCount) * Math.PI * 0.85 + Math.PI * 0.08;
      const jitter = (hashSeed(entry.member.member_id) - 0.5) * 0.25;
      const node: SimNode = {
        id: entry.member.name,
        role: entry.member.role,
        w,
        h: CAPSULE_H,
        x: isCoord ? 0 : Math.cos(arcAngle + jitter) * 185,
        y: isCoord ? -105 : Math.sin(arcAngle + jitter) * 115 + 15,
        fx: isCoord ? 0 : undefined,
        fy: isCoord ? -105 : undefined,
      };
      nodePosRef.current.set(entry.member.name, node);
      return node;
    });

    const nodeIds = new Set(nodes.map((n) => n.id));
    const links: SimLink[] = edgeList
      .filter((e) => nodeIds.has(e.from) && nodeIds.has(e.to))
      .map((e) => ({ id: e.id, source: e.from, target: e.to, count: e.count }));

    if (simRef.current) simRef.current.stop();

    const sim = forceSimulation<SimNode>(nodes)
      .force(
        'link',
        forceLink<SimNode, SimLink>(links)
          .id((d) => d.id)
          .distance(195)
          .strength(0.32),
      )
      .force('charge', forceManyBody<SimNode>().strength(-520))
      .force('center', forceCenter<SimNode>(0, -10).strength(0.05))
      .force('collide', forceCollide<SimNode>().radius((d) => d.w * 0.52 + 24));

    simRef.current = sim;

    const flushPositions = () => {
      const next: Record<MemberName, { x: number; y: number }> = {};
      for (const n of nodes) next[n.id] = { x: n.x, y: n.y };
      setPositions(next);
    };

    sim.on('tick', flushPositions);
    flushPositions();

    return () => {
      sim.stop();
    };
  }, [memberKey, edgeKey]);

  // Wire d3-drag onto rendered capsule groups
  useEffect(() => {
    const gEl = gRef.current;
    if (!gEl) return;

    const dragBehavior = drag<SVGGElement, unknown>()
      .on('start', function (event) {
        event.sourceEvent?.stopPropagation();
        const name = this.getAttribute('data-node-name');
        const simNode = name ? nodePosRef.current.get(name) : undefined;
        if (!simNode || !simRef.current) return;
        if (!event.active) simRef.current.alphaTarget(0.22).restart();
        simNode.fx = simNode.x;
        simNode.fy = simNode.y;
      })
      .on('drag', function (event) {
        const name = this.getAttribute('data-node-name');
        const simNode = name ? nodePosRef.current.get(name) : undefined;
        if (!simNode) return;
        simNode.fx = event.x;
        simNode.fy = event.y;
        simNode.x = event.x;
        simNode.y = event.y;
        setPositions((prev) => ({ ...prev, [simNode.id]: { x: event.x, y: event.y } }));
      })
      .on('end', function (event) {
        const name = this.getAttribute('data-node-name');
        const simNode = name ? nodePosRef.current.get(name) : undefined;
        if (!simNode || !simRef.current) return;
        if (!event.active) simRef.current.alphaTarget(0);
        if (simNode.role !== 'coordinator') {
          simNode.fx = null;
          simNode.fy = null;
        }
      });

    select(gEl)
      .selectAll<SVGGElement, unknown>('g[data-node-name]')
      .call(dragBehavior);
  }, [memberKey, Object.keys(positions).length]);

  // Animate golden pollen / bee spark pulses along curved edges on board.posted
  const pulseSignature = replayState.activePulses
    .map((p) => `${p.edgeId}:${p.post_seq}:${p.startedAtEventSeq}`)
    .join('|');
  const broadcastSignature = replayState.highlightedPost?.isBroadcast
    ? `${replayState.highlightedPost.from}:${replayState.highlightedPost.event_seq}`
    : '';

  useEffect(() => {
    if (broadcastSignature && replayState.highlightedPost) {
      setBroadcastNode(replayState.highlightedPost.from);
      const t = setTimeout(() => setBroadcastNode(null), 750);
      return () => clearTimeout(t);
    }
  }, [broadcastSignature]);

  useEffect(() => {
    const pulses: ActivePulse[] = replayState.activePulses.slice(0, 12);
    if (pulses.length === 0) {
      setPulseDots([]);
      return;
    }

    const durationMs = 700;
    const start = performance.now();
    let rafId = 0;

    const tick = (now: number) => {
      const rawT = Math.min(1, (now - start) / durationMs);
      const eased = 1 - Math.pow(1 - rawT, 3);
      const dots: Array<{ key: string; x: number; y: number; color: string }> = [];

      for (const p of pulses) {
        const pathEl = pathRefs.current.get(p.edgeId);
        if (!pathEl || typeof pathEl.getTotalLength !== 'function') continue;
        const len = pathEl.getTotalLength();
        const pt = pathEl.getPointAtLength(len * eased);
        dots.push({
          key: `${p.edgeId}-${p.post_seq}`,
          x: pt.x,
          y: pt.y,
          color: p.kind === 'alert' ? 'var(--destructive)' : 'var(--primary)',
        });
      }

      setPulseDots(dots);
      if (rawT < 1) rafId = requestAnimationFrame(tick);
      else setPulseDots([]);
    };

    rafId = requestAnimationFrame(tick);
    return () => cancelAnimationFrame(rafId);
  }, [pulseSignature]);

  const edgeSet = useMemo(() => new Set(edgeList.map((e) => e.id)), [edgeList]);

  const edgeGeoms = useMemo(() => {
    const out: ComputedEdgeGeom[] = [];
    for (const edge of edgeList) {
      const fp = positions[edge.from];
      const tp = positions[edge.to];
      if (!fp || !tp) continue;
      const hasReverse = edgeSet.has(`${edge.to}->${edge.from}`);
      const geom = computeEdgeGeometry(
        edge,
        fp,
        tp,
        capsuleWidth(edge.from),
        capsuleWidth(edge.to),
        hasReverse,
        broadcastEdgeIds.has(edge.id),
      );
      if (geom) out.push(geom);
    }
    return out;
  }, [edgeList, positions, edgeSet, broadcastEdgeIds]);

  const handleFit = () => {
    const svgEl = svgRef.current;
    const behavior = zoomRef.current;
    if (!svgEl || !behavior) return;
    const rect = svgEl.getBoundingClientRect();
    const w = rect.width || 640;
    const h = rect.height || 380;
    const pts = Object.entries(positions);
    if (pts.length === 0) {
      select(svgEl).call(behavior.transform, zoomIdentity.translate(w / 2, h / 2));
      return;
    }
    let minX = Infinity;
    let maxX = -Infinity;
    let minY = Infinity;
    let maxY = -Infinity;
    for (const [name, p] of pts) {
      const hw = capsuleWidth(name) / 2 + 24;
      minX = Math.min(minX, p.x - hw);
      maxX = Math.max(maxX, p.x + hw);
      minY = Math.min(minY, p.y - 44);
      maxY = Math.max(maxY, p.y + 44);
    }
    const bw = Math.max(160, maxX - minX);
    const bh = Math.max(120, maxY - minY);
    const scale = Math.max(0.45, Math.min(1.4, Math.min(w / bw, h / bh) * 0.86));
    const cx = (minX + maxX) / 2;
    const cy = (minY + maxY) / 2;
    select(svgEl).call(
      behavior.transform,
      zoomIdentity.translate(w / 2 - cx * scale, h / 2 - cy * scale).scale(scale),
    );
  };

  const handleReset = () => {
    nodePosRef.current.clear();
    if (simRef.current) simRef.current.alpha(1).restart();
    setTimeout(handleFit, 120);
  };

  const focusNode = hoveredNode ?? selectedNodeName;
  const highlightedEdge = hoveredEdge ?? selectedEdgeId;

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
              aria-checked={hideInactive}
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
              aria-checked={expandAll}
              class={`${styles.toggleSwitch} ${expandAll ? styles.toggleSwitchOn : ''}`}
              onClick={() => setExpandAll((v) => !v)}
            >
              <span class={styles.toggleThumb} />
            </button>
            <span>Expand @all</span>
          </label>
        </div>
      </div>

      <svg
        ref={svgRef}
        class={styles.graphSvg}
        role="img"
        aria-label="Swarm topology graph"
        onClick={() => {
          onSelectNode(null);
          onSelectEdge(null);
        }}
      >
        <defs>
          <marker
            id="swarm-arrow"
            viewBox="0 0 10 10"
            refX="8.5"
            refY="5"
            markerWidth="5.5"
            markerHeight="5.5"
            orient="auto-start-reverse"
          >
            <path d="M 0 1.2 L 9.5 5 L 0 8.8 z" fill="var(--edge-stroke)" />
          </marker>
          <marker
            id="swarm-arrow-active"
            viewBox="0 0 10 10"
            refX="8.5"
            refY="5"
            markerWidth="6"
            markerHeight="6"
            orient="auto-start-reverse"
          >
            <path d="M 0 1.2 L 9.5 5 L 0 8.8 z" fill="var(--primary)" />
          </marker>
          <filter id="pollen-glow" x="-80%" y="-80%" width="260%" height="260%">
            <feGaussianBlur stdDeviation="2.5" result="blur" />
            <feMerge>
              <feMergeNode in="blur" />
              <feMergeNode in="SourceGraphic" />
            </feMerge>
          </filter>
        </defs>

        <g ref={gRef}>
          {/* Curved Directed @mention Edges */}
          {edgeGeoms.map(({ edge, pathD, midX, midY, isBroadcast }) => {
            const isSelected = edge.id === highlightedEdge;
            const isConnectedToNode =
              focusNode !== null && (edge.from === focusNode || edge.to === focusNode);
            const isHighlightedPostEdge =
              replayState.highlightedPost !== null &&
              edge.lastPostSeq === replayState.highlightedPost.post_seq;
            const active = isSelected || isConnectedToNode || isHighlightedPostEdge;
            const dim = focusNode !== null && !isConnectedToNode && !isSelected;

            return (
              <g
                key={edge.id}
                style={{ cursor: 'pointer', opacity: dim ? 0.14 : active ? 1 : 0.72, transition: 'opacity 140ms ease' }}
                onMouseEnter={() => setHoveredEdge(edge.id)}
                onMouseLeave={() => setHoveredEdge(null)}
                onClick={(e) => {
                  e.stopPropagation();
                  onSelectNode(null);
                  onSelectEdge(edge.id);
                }}
              >
                <path
                  d={pathD}
                  fill="none"
                  stroke="transparent"
                  stroke-width={Math.max(14, edgeStrokeWidth(edge.count) + 8)}
                />
                <path
                  ref={(el) => {
                    if (el) pathRefs.current.set(edge.id, el);
                    else pathRefs.current.delete(edge.id);
                  }}
                  d={pathD}
                  fill="none"
                  stroke={isSelected || isHighlightedPostEdge ? 'var(--primary)' : 'var(--edge-stroke)'}
                  stroke-width={edgeStrokeWidth(edge.count)}
                  stroke-dasharray={isBroadcast ? '4 4' : undefined}
                  marker-end={
                    isSelected || isHighlightedPostEdge
                      ? 'url(#swarm-arrow-active)'
                      : 'url(#swarm-arrow)'
                  }
                />
                {/* Clean floating count label with background halo (no bulky box) */}
                {edge.count > 1 && (
                  <text
                    x={midX.toFixed(1)}
                    y={midY.toFixed(1)}
                    text-anchor="middle"
                    dominant-baseline="central"
                    font-size="10.5"
                    font-weight="600"
                    font-family="var(--font-mono)"
                    fill={active ? 'var(--primary)' : 'var(--muted-foreground)'}
                    stroke="var(--edge-halo)"
                    stroke-width="4"
                    paint-order="stroke"
                  >
                    {edge.count}
                  </text>
                )}
              </g>
            );
          })}

          {/* Golden Pollen Packet Pulses */}
          {pulseDots.map((dot) => (
            <circle
              key={dot.key}
              cx={dot.x}
              cy={dot.y}
              r="4.5"
              fill={dot.color}
              filter="url(#pollen-glow)"
              pointer-events="none"
            />
          ))}

          {/* Antigravity Capsule Pill Member Nodes with Pixel-Art Bee Icons */}
          {memberEntries.map((entry) => {
            const { member } = entry;
            const pos = positions[member.name];
            if (!pos) return null;
            const w = capsuleWidth(member.name);
            const hw = w / 2;
            const hh = CAPSULE_H / 2;
            const palette = getMemberBeePalette(member.name, member.role);
            const stateColor = stateColorVar(member.state);
            const isSelected = selectedNodeName === member.name;
            const isCoord = member.role === 'coordinator';
            const isKilled = member.state === 'killed';
            const isWaiting = member.state === 'waiting';
            const isQuota = member.state === 'paused_quota';
            const isActive = member.state === 'active';
            const unread = replayState.unreadCounts[member.name] ?? 0;
            const isBroadcasting = broadcastNode === member.name;
            const hasDashedHalo = isCoord || isQuota || isSelected;
            const wasNudged =
              replayState.lastEvent?.event_type === 'monitor.nudged' &&
              replayState.monitorNudges[replayState.monitorNudges.length - 1]?.targetNames.includes(member.name);

            const labelText = member.name.length > 16 ? `${member.name.slice(0, 15)}…` : member.name;

            return (
              <g
                key={member.member_id}
                data-node-name={member.name}
                transform={`translate(${pos.x.toFixed(1)}, ${pos.y.toFixed(1)})`}
                style={{
                  cursor: 'pointer',
                  opacity: isKilled ? 0.42 : isWaiting ? 0.78 : 1,
                }}
                onMouseEnter={() => setHoveredNode(member.name)}
                onMouseLeave={() => setHoveredNode(null)}
                onClick={(e) => {
                  e.stopPropagation();
                  onSelectEdge(null);
                  onSelectNode(member.name);
                }}
              >
                <title>{`@${member.name} (${member.role} · ${member.state})`}</title>

                {/* Broadcast ripple */}
                {isBroadcasting && (
                  <rect
                    x={-hw - 5}
                    y={-hh - 5}
                    width={w + 10}
                    height={CAPSULE_H + 10}
                    rx={hh + 5}
                    fill="none"
                    stroke="var(--primary)"
                    stroke-width="1.5"
                    class={styles.graphBroadcastRing}
                    pointer-events="none"
                  />
                )}

                {/* Antigravity signature outer dashed halo capsule */}
                {(hasDashedHalo || isActive || wasNudged) && (
                  <rect
                    x={-hw - 4.5}
                    y={-hh - 4.5}
                    width={w + 9}
                    height={CAPSULE_H + 9}
                    rx={hh + 4.5}
                    fill="none"
                    stroke={
                      isSelected
                        ? 'var(--primary)'
                        : wasNudged
                          ? 'var(--chart-6)'
                          : isQuota
                            ? 'var(--warning)'
                            : isCoord
                              ? palette.accent
                              : 'var(--capsule-halo)'
                    }
                    stroke-width={isSelected ? '1.6' : '1'}
                    stroke-dasharray={isSelected ? undefined : '3 3'}
                    class={isActive && !isSelected ? styles.graphPulseRing : undefined}
                    pointer-events="none"
                  />
                )}

                {/* Main Capsule Pill Body */}
                <rect
                  x={-hw}
                  y={-hh}
                  width={w}
                  height={CAPSULE_H}
                  rx={hh}
                  fill={isSelected ? 'var(--accent)' : 'var(--capsule-bg)'}
                  stroke={isSelected ? 'var(--primary)' : isQuota ? 'var(--warning)' : 'var(--capsule-stroke)'}
                  stroke-width={isSelected ? '1.6' : '1.1'}
                  stroke-dasharray={isKilled ? '4 3' : undefined}
                />

                {/* Cute Pixel-Art Bee Avatar inside Capsule */}
                <BeeSvgGlyph
                  x={-hw + 17}
                  y={0}
                  size={23}
                  name={member.name}
                  role={member.role}
                  state={member.state}
                />

                {/* Antigravity State Ring / Dot */}
                <circle
                  cx={-hw + 35}
                  cy={0}
                  r="3"
                  fill={isWaiting ? 'transparent' : stateColor}
                  stroke={isWaiting ? 'var(--muted-foreground)' : stateColor}
                  stroke-width="1.3"
                />

                {/* Crisp Bold Member Handle */}
                <text
                  x={-hw + 44}
                  y={0.5}
                  dominant-baseline="central"
                  font-size="12"
                  font-weight="600"
                  font-family="var(--font-sans)"
                  fill="var(--foreground)"
                >
                  {labelText}
                </text>

                {/* Unread Badge */}
                {unread > 0 && (
                  <g transform={`translate(${hw - 4}, ${-hh + 1})`}>
                    <circle r="8.5" fill="var(--primary)" stroke="var(--background)" stroke-width="1.5" />
                    <text
                      text-anchor="middle"
                      dominant-baseline="central"
                      font-size="9"
                      font-weight="700"
                      font-family="var(--font-mono)"
                      fill="var(--primary-foreground)"
                    >
                      {unread > 9 ? '9+' : unread}
                    </text>
                  </g>
                )}

                {/* Pending approvals dot */}
                {member.pending_approval_count > 0 && (
                  <circle
                    cx={-hw + 6}
                    cy={-hh + 2}
                    r="5"
                    fill="var(--warning)"
                    stroke="var(--background)"
                    stroke-width="1.5"
                  />
                )}
              </g>
            );
          })}
        </g>
      </svg>

      {/* Antigravity clean footer legend */}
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
          <span>coordinator / active</span>
        </span>
      </div>
    </div>
  );
}
