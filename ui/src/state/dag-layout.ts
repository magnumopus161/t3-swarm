import type { Task, TaskDependency, TaskId } from '../types/domain';

export interface DagNodeLayout {
  taskId: TaskId;
  task: Task;
  layer: number;
  order: number;
  x: number;
  y: number;
  inCycle: boolean;
}

export interface DagEdgeLayout {
  from: TaskId; // depends_on_task_id (upstream)
  to: TaskId;   // task_id (downstream)
  inCycle: boolean;
}

export interface DagLayoutResult {
  nodes: DagNodeLayout[];
  edges: DagEdgeLayout[];
  layers: number;
  width: number;
  height: number;
  hasCycle: boolean;
  cycleTaskIds: TaskId[];
}

export const DAG_NODE_WIDTH = 176;
export const DAG_NODE_HEIGHT = 60;
const LAYER_GAP_X = 56;
const NODE_GAP_Y = 24;
const PADDING_X = 24;
const PADDING_Y = 24;

/**
 * Kahn topological layering with barycenter ordering and cycle-safe fallback.
 * Edges run from `depends_on_task_id` (upstream) -> `task_id` (downstream).
 */
export function computeDagLayout(
  tasks: readonly Task[],
  dependencies: readonly TaskDependency[],
): DagLayoutResult {
  if (tasks.length === 0) {
    return {
      nodes: [],
      edges: [],
      layers: 0,
      width: 320,
      height: 160,
      hasCycle: false,
      cycleTaskIds: [],
    };
  }

  const taskMap = new Map<TaskId, Task>();
  for (const t of tasks) {
    taskMap.set(t.task_id, t);
  }

  const outgoing = new Map<TaskId, TaskId[]>();
  const incoming = new Map<TaskId, TaskId[]>();
  const inDegree = new Map<TaskId, number>();

  for (const t of tasks) {
    outgoing.set(t.task_id, []);
    incoming.set(t.task_id, []);
    inDegree.set(t.task_id, 0);
  }

  const validDeps: Array<{ from: TaskId; to: TaskId }> = [];
  const seenEdge = new Set<string>();
  for (const dep of dependencies) {
    if (!taskMap.has(dep.task_id) || !taskMap.has(dep.depends_on_task_id)) continue;
    const key = `${dep.depends_on_task_id}->${dep.task_id}`;
    if (seenEdge.has(key)) continue;
    seenEdge.add(key);
    validDeps.push({ from: dep.depends_on_task_id, to: dep.task_id });
    outgoing.get(dep.depends_on_task_id)!.push(dep.task_id);
    incoming.get(dep.task_id)!.push(dep.depends_on_task_id);
    inDegree.set(dep.task_id, (inDegree.get(dep.task_id) ?? 0) + 1);
  }

  // Deterministic tie-breaking by task_id
  const sortedIds = Array.from(taskMap.keys()).sort();
  const queue: TaskId[] = [];
  const layerMap = new Map<TaskId, number>();

  for (const id of sortedIds) {
    if ((inDegree.get(id) ?? 0) === 0) {
      queue.push(id);
      layerMap.set(id, 0);
    }
  }

  const visited = new Set<TaskId>();
  let head = 0;
  while (head < queue.length) {
    const curr = queue[head++];
    visited.add(curr);
    const currLayer = layerMap.get(curr) ?? 0;
    const nexts = (outgoing.get(curr) ?? []).slice().sort();
    for (const next of nexts) {
      const candidateLayer = currLayer + 1;
      if ((layerMap.get(next) ?? 0) < candidateLayer) {
        layerMap.set(next, candidateLayer);
      }
      const nextDeg = (inDegree.get(next) ?? 0) - 1;
      inDegree.set(next, nextDeg);
      if (nextDeg === 0) {
        queue.push(next);
      }
    }
  }

  // Cycle-safe fallback for any unvisited nodes
  const cycleTaskIds: TaskId[] = [];
  const cycleSet = new Set<TaskId>();
  let maxAcyclicLayer = -1;
  for (const l of layerMap.values()) {
    if (l > maxAcyclicLayer) maxAcyclicLayer = l;
  }
  const cycleBaseLayer = maxAcyclicLayer + 1;

  for (const id of sortedIds) {
    if (!visited.has(id)) {
      cycleTaskIds.push(id);
      cycleSet.add(id);
      layerMap.set(id, cycleBaseLayer);
    }
  }

  const layerBuckets = new Map<number, TaskId[]>();
  let maxLayer = 0;
  for (const id of sortedIds) {
    const l = layerMap.get(id) ?? 0;
    if (l > maxLayer) maxLayer = l;
    let bucket = layerBuckets.get(l);
    if (!bucket) {
      bucket = [];
      layerBuckets.set(l, bucket);
    }
    bucket.push(id);
  }

  // Simple barycenter ordering pass per layer to reduce edge crossings
  const orderInLayer = new Map<TaskId, number>();
  let maxNodesInLayer = 1;
  for (let l = 0; l <= maxLayer; l++) {
    const bucket = layerBuckets.get(l) ?? [];
    if (l > 0) {
      bucket.sort((a, b) => {
        const incA = (incoming.get(a) ?? []).filter((p) => (layerMap.get(p) ?? 0) < l);
        const incB = (incoming.get(b) ?? []).filter((p) => (layerMap.get(p) ?? 0) < l);
        const avgA =
          incA.length > 0
            ? incA.reduce((acc, p) => acc + (orderInLayer.get(p) ?? 0), 0) / incA.length
            : Number.MAX_SAFE_INTEGER;
        const avgB =
          incB.length > 0
            ? incB.reduce((acc, p) => acc + (orderInLayer.get(p) ?? 0), 0) / incB.length
            : Number.MAX_SAFE_INTEGER;
        if (avgA !== avgB) return avgA - avgB;
        return a.localeCompare(b);
      });
    } else {
      bucket.sort();
    }
    bucket.forEach((id, idx) => orderInLayer.set(id, idx));
    if (bucket.length > maxNodesInLayer) maxNodesInLayer = bucket.length;
  }

  const layerCount = maxLayer + 1;
  const totalWidth =
    PADDING_X * 2 + layerCount * DAG_NODE_WIDTH + Math.max(0, layerCount - 1) * LAYER_GAP_X;
  const totalHeight =
    PADDING_Y * 2 +
    maxNodesInLayer * DAG_NODE_HEIGHT +
    Math.max(0, maxNodesInLayer - 1) * NODE_GAP_Y;

  const nodes: DagNodeLayout[] = [];
  for (let l = 0; l <= maxLayer; l++) {
    const bucket = layerBuckets.get(l) ?? [];
    const colHeight =
      bucket.length * DAG_NODE_HEIGHT + Math.max(0, bucket.length - 1) * NODE_GAP_Y;
    const startY = (totalHeight - colHeight) / 2;
    bucket.forEach((id, idx) => {
      nodes.push({
        taskId: id,
        task: taskMap.get(id)!,
        layer: l,
        order: idx,
        x: PADDING_X + l * (DAG_NODE_WIDTH + LAYER_GAP_X),
        y: startY + idx * (DAG_NODE_HEIGHT + NODE_GAP_Y),
        inCycle: cycleSet.has(id),
      });
    });
  }

  const edges: DagEdgeLayout[] = validDeps.map((d) => ({
    from: d.from,
    to: d.to,
    inCycle: cycleSet.has(d.from) && cycleSet.has(d.to),
  }));

  return {
    nodes,
    edges,
    layers: layerCount,
    width: Math.max(320, totalWidth),
    height: Math.max(160, totalHeight),
    hasCycle: cycleTaskIds.length > 0,
    cycleTaskIds,
  };
}
