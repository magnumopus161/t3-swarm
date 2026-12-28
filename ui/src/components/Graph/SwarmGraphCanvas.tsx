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
import { roleColorVar, stateColorVar } from '../../utils/format';
import { FitIcon, ResetIcon } from '../Shared/Icons';
import styles from '../../styles/app.module.css';

interface SimNode extends SimulationNodeDatum {
  id: MemberName;
  role: MemberRole;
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

function roleRadius(role: MemberRole): number {
  switch (role) {
    case 'coordinator':
      return 28;
    case 'verifier':
      return 26;
    case 'worker':
      return 24;
    case 'monitor':
      return 22;
  }
}

function regularPolygonPoints(sides: number, radius: number, rotOffsetRad = -Math.PI / 2): string {
  const pts: string[] = [];
  for (let i = 0; i < sides; i++) {
    const a = rotOffsetRad + (i * Math.PI * 2) / sides;
    pts.push(`${(Math.cos(a) * radius).toFixed(2)},${(Math.sin(a) * radius).toFixed(2)}`);
  }
  return pts.join(' ');
}

function diamondShieldPath(r: number): string {
  // Crisp rounded diamond / shield silhouette
  return `M 0 ${-r} L ${r * 0.88} ${-r * 0.12} L ${r * 0.56} ${r * 0.72} L 0 ${r} L ${-r * 0.56} ${r * 0.72} L ${-r * 0.88} ${-r * 0.12} Z`;
}

function edgeStrokeWidth(postCount: number): number {
  return Math.min(6.5, Math.max(1.5, 1.5 + Math.log2(1 + postCount) * 1.35));
}

function hashSeed(str: string): number {
  let h = 2166136261;
  for (let i = 0; i < str.length; i++) {
    h ^= str.charCodeAt(i);
    h = Math.imul(h, 16777619);
  }
  return (h >>> 0) / 4294967295;
}

function renderRoleShape(
  role: MemberRole,
  r: number,
  stroke: string,
  fill: string,
  strokeWidth: number,
  dashArray?: string,
) {
  const common = {
    fill,
    stroke,
    'stroke-width': strokeWidth,
    'stroke-dasharray': dashArray,
  };
  switch (role) {
    case 'coordinator':
      return <polygon points={regularPolygonPoints(6, r, 0)} {...common} />;
    case 'verifier':
      return <path d={diamondShieldPath(r)} {...common} />;
    case 'monitor':
      return <polygon points={regularPolygonPoints(8, r, Math.PI / 8)} {...common} />;
    case 'worker':
    default:
      return <circle r={r} {...common} />;
  }
}

interface ComputedEdgeGeom {
  edge: GraphEdgeState;
  pathD: string;
  midX: number;
  midY: number;
}

function computeEdgeGeometry(
  edge: GraphEdgeState,
  fromPos: { x: number; y: number },
  toPos: { x: number; y: number },
  fromRole: MemberRole,
  toRole: MemberRole,
  hasReverse: boolean,
): ComputedEdgeGeom | null {
  const dx = toPos.x - fromPos.x;
  const dy = toPos.y - fromPos.y;
  const dist = Math.hypot(dx, dy);
  if (dist < 1) return null;

  const ux = dx / dist;
  const uy = dy / dist;
  const nx = -uy;
  const ny = ux;

  const startPad = roleRadius(fromRole) + 4;
  const endPad = roleRadius(toRole) + 9;
  const sx = fromPos.x + ux * startPad;
  const sy = fromPos.y + uy * startPad;
  const tx = toPos.x - ux * endPad;
  const ty = toPos.y - uy * endPad;

  const offset = hasReverse
    ? Math.max(24, Math.min(56, dist * 0.22))
    : Math.max(14, Math.min(36, dist * 0.12));

  const cx = (sx + tx) / 2 + nx * offset;
  const cy = (sy + ty) / 2 + ny * offset;

  const midX = 0.25 * sx + 0.5 * cx + 0.25 * tx;
  const midY = 0.25 * sy + 0.5 * cy + 0.25 * ty;

  return {
    edge,
    pathD: `M ${sx.toFixed(1)} ${sy.toFixed(1)} Q ${cx.toFixed(1)} ${cy.toFixed(1)} ${tx.toFixed(1)} ${ty.toFixed(1)}`,
    midX,
    midY,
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
  const [showLabels, setShowLabels] = useState(true);
  const [hoveredNode, setHoveredNode] = useState<MemberName | null>(null);
  const [hoveredEdge, setHoveredEdge] = useState<string | null>(null);
  const [pulseDots, setPulseDots] = useState<Array<{ key: string; x: number; y: number; color: string }>>([]);
  const [broadcastNode, setBroadcastNode] = useState<MemberName | null>(null);

  const memberEntries = useMemo(
    () => Object.values(replayState.members).sort((a, b) => a.member.name.localeCompare(b.member.name)),
    [replayState.members],
  );
  const edgeList = useMemo(
    () => Object.values(replayState.edges).sort((a, b) => a.id.localeCompare(b.id)),
    [replayState.edges],
  );

  const memberKey = memberEntries.map((m) => m.member.name).join(',');
  const edgeKey = edgeList.map((e) => e.id).join(',');

  // Setup d3-zoom once
  useEffect(() => {
    const svgEl = svgRef.current;
    const gEl = gRef.current;
    if (!svgEl || !gEl) return;

    const behavior = zoom<SVGSVGElement, unknown>()
      .scaleExtent([0.35, 3])
      .on('zoom', (event) => {
        select(gEl).attr('transform', event.transform.toString());
      });

    zoomRef.current = behavior;
    select(svgEl).call(behavior);

    // Center initially
    const rect = svgEl.getBoundingClientRect();
    const cx = rect.width > 0 ? rect.width / 2 : 360;
    const cy = rect.height > 0 ? rect.height / 2 : 240;
    select(svgEl).call(behavior.transform, zoomIdentity.translate(cx, cy));

    return () => {
      select(svgEl).on('.zoom', null);
    };
  }, []);

  // Run D3-force simulation deterministically when topology changes
  useEffect(() => {
    if (memberEntries.length === 0) {
      setPositions({});
      return;
    }

    const nodes: SimNode[] = memberEntries.map((entry, idx) => {
      const existing = nodePosRef.current.get(entry.member.name);
      if (existing) {
        existing.role = entry.member.role;
        return existing;
      }
      const isCoord = entry.member.role === 'coordinator';
      const angle = (hashSeed(entry.member.member_id) * 0.4 + idx / Math.max(1, memberEntries.length)) * Math.PI * 2;
      const dist = isCoord ? 0 : 120 + (idx % 3) * 32;
      const node: SimNode = {
        id: entry.member.name,
        role: entry.member.role,
        x: Math.cos(angle) * dist,
        y: Math.sin(angle) * dist,
        fx: isCoord ? 0 : undefined,
        fy: isCoord ? 0 : undefined,
      };
      nodePosRef.current.set(entry.member.name, node);
      return node;
    });

    const nodeIds = new Set(nodes.map((n) => n.id));
    const links: SimLink[] = edgeList
      .filter((e) => nodeIds.has(e.from) && nodeIds.has(e.to))
      .map((e) => ({
        id: e.id,
        source: e.from,
        target: e.to,
        count: e.count,
      }));

    if (simRef.current) {
      simRef.current.stop();
    }

    const sim = forceSimulation<SimNode>(nodes)
      .force(
        'link',
        forceLink<SimNode, SimLink>(links)
          .id((d) => d.id)
          .distance(155)
          .strength(0.45),
      )
      .force('charge', forceManyBody<SimNode>().strength(-360))
      .force('center', forceCenter<SimNode>(0, 0).strength(0.08))
      .force('collide', forceCollide<SimNode>().radius((d) => roleRadius(d.role) + 26));

    simRef.current = sim;

    const flushPositions = () => {
      const next: Record<MemberName, { x: number; y: number }> = {};
      for (const n of nodes) {
        next[n.id] = { x: n.x, y: n.y };
      }
      setPositions(next);
    };

    sim.on('tick', flushPositions);
    flushPositions();

    return () => {
      sim.stop();
    };
  }, [memberKey, edgeKey]);

  // Wire d3-drag onto rendered node groups
  useEffect(() => {
    const gEl = gRef.current;
    if (!gEl) return;

    const dragBehavior = drag<SVGGElement, unknown>()
      .on('start', function (event) {
        event.sourceEvent?.stopPropagation();
        const name = this.getAttribute('data-node-name');
        const simNode = name ? nodePosRef.current.get(name) : undefined;
        if (!simNode || !simRef.current) return;
        if (!event.active) simRef.current.alphaTarget(0.25).restart();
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

  // Animate packet pulses along curved paths when board.posted occurs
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

    const durationMs = 650;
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
          color: p.kind === 'alert' ? 'var(--warning)' : 'var(--chart-5)',
        });
      }

      setPulseDots(dots);
      if (rawT < 1) {
        rafId = requestAnimationFrame(tick);
      } else {
        setPulseDots([]);
      }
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
      const fm = replayState.members[edge.from]?.member;
      const tm = replayState.members[edge.to]?.member;
      if (!fp || !tp || !fm || !tm) continue;
      const hasReverse = edgeSet.has(`${edge.to}->${edge.from}`);
      const geom = computeEdgeGeometry(edge, fp, tp, fm.role, tm.role, hasReverse);
      if (geom) out.push(geom);
    }
    return out;
  }, [edgeList, positions, replayState.members, edgeSet]);

  const handleFit = () => {
    const svgEl = svgRef.current;
    const behavior = zoomRef.current;
    if (!svgEl || !behavior) return;
    const rect = svgEl.getBoundingClientRect();
    const w = rect.width || 640;
    const h = rect.height || 420;
    const pts = Object.values(positions);
    if (pts.length === 0) {
      select(svgEl).call(behavior.transform, zoomIdentity.translate(w / 2, h / 2));
      return;
    }
    let minX = Infinity;
    let maxX = -Infinity;
    let minY = Infinity;
    let maxY = -Infinity;
    for (const p of pts) {
      minX = Math.min(minX, p.x - 50);
      maxX = Math.max(maxX, p.x + 50);
      minY = Math.min(minY, p.y - 50);
      maxY = Math.max(maxY, p.y + 50);
    }
    const bw = Math.max(120, maxX - minX);
    const bh = Math.max(120, maxY - minY);
    const scale = Math.max(0.4, Math.min(1.6, Math.min(w / bw, h / bh) * 0.85));
    const cx = (minX + maxX) / 2;
    const cy = (minY + maxY) / 2;
    select(svgEl).call(
      behavior.transform,
      zoomIdentity.translate(w / 2 - cx * scale, h / 2 - cy * scale).scale(scale),
    );
  };

  const handleReset = () => {
    nodePosRef.current.clear();
    if (simRef.current) {
      simRef.current.alpha(1).restart();
    }
    setTimeout(handleFit, 120);
  };

  const focusNode = hoveredNode ?? selectedNodeName;
  const highlightedEdge = hoveredEdge ?? selectedEdgeId;

  if (memberEntries.length === 0) {
    return (
      <div class={styles.graphCanvasPane} style={{ display: 'flex', alignItems: 'center', justifyContent: 'center', padding: '24px' }}>
        <div class={styles.emptyState}>
          <div class={styles.emptyTitle}>No graph nodes yet</div>
          <div>Add members to visualize topology and @mention message flows.</div>
        </div>
      </div>
    );
  }

  return (
    <div class={styles.graphCanvasPane}>
      <div class={styles.graphToolbar}>
        <button type="button" class={`${styles.btn} ${styles.btnSm}`} onClick={handleFit}>
          <FitIcon size={12} />
          Fit
        </button>
        <button type="button" class={`${styles.btn} ${styles.btnSm}`} onClick={handleReset}>
          <ResetIcon size={12} />
          Reset
        </button>
        <button
          type="button"
          class={`${styles.btn} ${styles.btnSm} ${showLabels ? styles.btnPrimary : ''}`}
          onClick={() => setShowLabels((v) => !v)}
        >
          Labels
        </button>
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
            <path d="M 0 1 L 10 5 L 0 9 z" fill="var(--chart-5)" />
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
            <path d="M 0 1 L 10 5 L 0 9 z" fill="var(--primary)" />
          </marker>
        </defs>

        <g ref={gRef}>
          {/* Directed @mention edges */}
          {edgeGeoms.map(({ edge, pathD, midX, midY }) => {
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
                style={{ cursor: 'pointer', opacity: dim ? 0.16 : active ? 1 : 0.62 }}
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
                  stroke={isSelected || isHighlightedPostEdge ? 'var(--primary)' : 'var(--chart-5)'}
                  stroke-width={edgeStrokeWidth(edge.count)}
                  marker-end={
                    isSelected || isHighlightedPostEdge
                      ? 'url(#swarm-arrow-active)'
                      : 'url(#swarm-arrow)'
                  }
                />
                <g transform={`translate(${midX.toFixed(1)}, ${midY.toFixed(1)})`}>
                  <rect
                    x="-11"
                    y="-8"
                    width="22"
                    height="16"
                    rx="8"
                    fill="var(--popover)"
                    stroke={active ? 'var(--primary)' : 'var(--border)'}
                    stroke-width="1"
                  />
                  <text
                    text-anchor="middle"
                    dominant-baseline="central"
                    font-size="10"
                    font-weight="600"
                    font-family="var(--font-mono)"
                    fill="var(--foreground)"
                  >
                    {edge.count}
                  </text>
                </g>
              </g>
            );
          })}

          {/* Animated Packet Pulses */}
          {pulseDots.map((dot) => (
            <circle
              key={dot.key}
              cx={dot.x}
              cy={dot.y}
              r="5"
              fill={dot.color}
              stroke="var(--background)"
              stroke-width="1.5"
              pointer-events="none"
            />
          ))}

          {/* Member Nodes */}
          {memberEntries.map((entry) => {
            const { member } = entry;
            const pos = positions[member.name];
            if (!pos) return null;
            const r = roleRadius(member.role);
            const roleColor = roleColorVar(member.role);
            const stateColor = stateColorVar(member.state);
            const isSelected = selectedNodeName === member.name;
            const isKilled = member.state === 'killed';
            const isWaiting = member.state === 'waiting';
            const isQuota = member.state === 'paused_quota';
            const isActive = member.state === 'active';
            const unread = replayState.unreadCounts[member.name] ?? 0;
            const isBroadcasting = broadcastNode === member.name;
            const wasNudged =
              replayState.lastEvent?.event_type === 'monitor.nudged' &&
              replayState.monitorNudges[replayState.monitorNudges.length - 1]?.targetNames.includes(
                member.name,
              );

            return (
              <g
                key={member.member_id}
                data-node-name={member.name}
                transform={`translate(${pos.x.toFixed(1)}, ${pos.y.toFixed(1)})`}
                style={{
                  cursor: 'pointer',
                  opacity: isKilled ? 0.44 : isWaiting ? 0.65 : 1,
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

                {isBroadcasting && (
                  <circle
                    r={r + 4}
                    fill="none"
                    stroke="var(--chart-5)"
                    stroke-width="2"
                    class={styles.graphBroadcastRing}
                    pointer-events="none"
                  />
                )}

                {isActive && (
                  <circle
                    r={r + 5}
                    fill="none"
                    stroke="var(--success)"
                    stroke-width="2"
                    class={styles.graphPulseRing}
                    pointer-events="none"
                  />
                )}

                {isQuota && (
                  <circle
                    r={r + 7}
                    fill="none"
                    stroke="var(--warning)"
                    stroke-width="2.2"
                    pointer-events="none"
                  />
                )}

                {wasNudged && (
                  <circle
                    r={r + 10}
                    fill="none"
                    stroke="var(--chart-6)"
                    stroke-width="2"
                    stroke-dasharray="3 2"
                    pointer-events="none"
                  />
                )}

                {isSelected && (
                  <circle
                    r={r + 11}
                    fill="none"
                    stroke="var(--primary)"
                    stroke-width="2"
                    pointer-events="none"
                  />
                )}

                {/* Role glyph */}
                {renderRoleShape(
                  member.role,
                  r,
                  isKilled ? 'var(--destructive)' : stateColor,
                  isSelected ? 'var(--accent)' : 'var(--card)',
                  isSelected ? 2.6 : 2,
                  isKilled ? '4 3' : undefined,
                )}

                {/* Inner role accent dot */}
                <circle r="7" fill={roleColor} opacity={isKilled ? 0.5 : 0.9} />

                {/* Waiting 0-token badge */}
                {isWaiting && (
                  <g transform={`translate(${r * 0.72}, ${r * 0.72})`}>
                    <rect x="-10" y="-7" width="20" height="14" rx="7" fill="var(--muted)" stroke="var(--border)" />
                    <text
                      text-anchor="middle"
                      dominant-baseline="central"
                      font-size="8.5"
                      font-weight="700"
                      font-family="var(--font-mono)"
                      fill="var(--muted-foreground)"
                    >
                      0t
                    </text>
                  </g>
                )}

                {/* Unread badge */}
                {unread > 0 && (
                  <g transform={`translate(${r * 0.78}, ${-r * 0.72})`}>
                    <circle r="9" fill="var(--primary)" stroke="var(--background)" stroke-width="1.5" />
                    <text
                      text-anchor="middle"
                      dominant-baseline="central"
                      font-size="9.5"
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
                    cx={-r * 0.76}
                    cy={r * 0.72}
                    r="6"
                    fill="var(--warning)"
                    stroke="var(--background)"
                    stroke-width="1.5"
                  />
                )}

                {/* Node label */}
                {showLabels && (
                  <text
                    y={r + 16}
                    text-anchor="middle"
                    font-size="11"
                    font-weight="600"
                    font-family="var(--font-mono)"
                    fill="var(--foreground)"
                  >
                    @{member.name}
                  </text>
                )}
              </g>
            );
          })}
        </g>
      </svg>
    </div>
  );
}
