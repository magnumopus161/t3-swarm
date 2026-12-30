import type { Artifact, StageGate, Task } from '../types/domain';

export type EvidenceSlot = 'before' | 'after';
export type EvidenceViewport = 'desktop' | 'mobile' | 'tablet' | 'cli';

export interface ParsedArtifactMeta {
  slot: EvidenceSlot | null;
  viewport: EvidenceViewport | null;
  comparisonGroup: string;
  howToTest: string | null;
  scopeSummary: string | null;
  implementationNotes: string | null;
}

export interface BeforeAfterRow {
  viewportKey: string;
  viewportLabel: string;
  before: Artifact | null;
  after: Artifact | null;
}

export interface BeforeAfterGroup {
  key: string;
  label: string;
  taskId: string | null;
  rows: BeforeAfterRow[];
}

export interface TaskDossier {
  task: Task;
  artifacts: Artifact[];
  beforeAfterGroups: BeforeAfterGroup[];
  otherArtifacts: Artifact[];
  unslottedScreenshots: Artifact[];
  hasBeforeAfter: boolean;
  scope: string | null;
  implementation: string | null;
  howToTest: string | null;
  evidenceCount: number;
}

export interface GateDossier {
  linkedArtifact: Artifact | null;
  beforeAfterGroups: BeforeAfterGroup[];
  hasBeforeAfter: boolean;
  howToTest: string | null;
}

const VIEWPORT_ORDER = ['desktop', 'mobile', 'tablet', 'cli', 'default'] as const;
const HEADING_RE = /^#{2,3}\s+(.+?)\s*$/;
const STEM_TOKENS_RE = /\b(?:before|after|desktop|mobile|tablet|cli)\b/gi;
const vpLabel = (v: string) =>
  v === 'cli' ? 'CLI' : v === 'default' ? 'Preview' : v[0].toUpperCase() + v.slice(1);

function readMetaString(meta: Record<string, unknown> | undefined, key: string): string | null {
  if (!meta) return null;
  let raw = meta[key];
  if (raw === undefined) {
    const target = key.toLowerCase();
    for (const [k, v] of Object.entries(meta)) {
      if (k.toLowerCase() === target) {
        raw = v;
        break;
      }
    }
  }
  if (typeof raw !== 'string') return null;
  const trimmed = raw.trim();
  return trimmed ? trimmed : null;
}

function stripTitleStem(title: string): string {
  return title
    .replace(STEM_TOKENS_RE, ' ')
    .replace(/[()[\]{}:/_|·-]+/g, ' ')
    .replace(/\s+/g, ' ')
    .trim();
}

export function parseArtifactMeta(artifact: Artifact): ParsedArtifactMeta {
  const meta = artifact.metadata;
  const rawSlot = readMetaString(meta, 'slot')?.toLowerCase();
  const slot: EvidenceSlot | null = rawSlot === 'before' || rawSlot === 'after' ? rawSlot : null;
  const rawViewport = readMetaString(meta, 'viewport')?.toLowerCase();
  const viewport: EvidenceViewport | null =
    rawViewport === 'desktop' || rawViewport === 'mobile' || rawViewport === 'tablet' || rawViewport === 'cli'
      ? rawViewport
      : null;
  const explicitGroup = readMetaString(meta, 'comparison_group');
  const stem = stripTitleStem(artifact.title);
  const comparisonGroup =
    explicitGroup ??
    (artifact.task_id?.trim() || null) ??
    (stem || artifact.title.trim() || artifact.artifact_id);

  return {
    slot,
    viewport,
    comparisonGroup,
    howToTest: readMetaString(meta, 'how_to_test'),
    scopeSummary: readMetaString(meta, 'scope_summary'),
    implementationNotes: readMetaString(meta, 'implementation_notes'),
  };
}

export function formatEvidenceBadge(artifact: Artifact): string | null {
  const meta = parseArtifactMeta(artifact);
  const parts: string[] = [];
  if (meta.slot) parts.push(meta.slot.toUpperCase());
  if (meta.viewport) parts.push(meta.viewport.toUpperCase());
  return parts.length > 0 ? parts.join(' · ') : null;
}

export function parseSummarySections(summary: string | null | undefined): {
  scope: string | null;
  implementation: string | null;
  howToTest: string | null;
} {
  let scope: string | null = null;
  let implementation: string | null = null;
  let howToTest: string | null = null;
  if (!summary) return { scope, implementation, howToTest };

  let active: 'scope' | 'implementation' | 'howToTest' | null = null;
  const buf: string[] = [];
  const flush = () => {
    if (!active) return;
    const text = buf.join('\n').trim();
    if (text) {
      if (active === 'scope' && !scope) scope = text;
      else if (active === 'implementation' && !implementation) implementation = text;
      else if (active === 'howToTest' && !howToTest) howToTest = text;
    }
    buf.length = 0;
  };

  let inFence = false;
  for (const line of summary.split(/\r?\n/)) {
    if (/^\s*```/.test(line)) {
      inFence = !inFence;
      if (active) buf.push(line);
      continue;
    }
    const match = !inFence ? HEADING_RE.exec(line) : null;
    if (match) {
      flush();
      const heading = match[1].toLowerCase().replace(/\s+/g, ' ').replace(/:$/, '');
      if (heading === 'scope') active = 'scope';
      else if (
        heading === 'implementation' ||
        heading.startsWith('implementation &') ||
        heading.startsWith('implementation and')
      ) {
        active = 'implementation';
      } else if (heading === 'how to test') active = 'howToTest';
      else active = null;
    } else if (active) {
      buf.push(line);
    }
  }
  flush();
  return { scope, implementation, howToTest };
}

export function partitionScreenshots(screenshots: readonly Artifact[]): {
  groups: BeforeAfterGroup[];
  timelineScreenshots: Artifact[];
} {
  const timelineScreenshots: Artifact[] = [];
  const groupMap = new Map<
    string,
    { label: string; taskId: string | null; rowsByViewport: Map<string, BeforeAfterRow> }
  >();

  for (const artifact of screenshots) {
    const meta = parseArtifactMeta(artifact);
    if (!meta.slot) {
      timelineScreenshots.push(artifact);
      continue;
    }
    const normalizedTaskId = artifact.task_id?.trim() || null;
    const key = JSON.stringify([normalizedTaskId, meta.comparisonGroup.toLowerCase()]);
    let entry = groupMap.get(key);
    if (!entry) {
      const explicitGroup = readMetaString(artifact.metadata, 'comparison_group');
      const stem = stripTitleStem(artifact.title);
      entry = {
        label: explicitGroup ?? (stem || normalizedTaskId || artifact.title),
        taskId: normalizedTaskId,
        rowsByViewport: new Map(),
      };
      groupMap.set(key, entry);
    }

    const viewportKey = meta.viewport ?? 'default';
    let row = entry.rowsByViewport.get(viewportKey);
    if (!row) {
      row = {
        viewportKey,
        viewportLabel: vpLabel(viewportKey),
        before: null,
        after: null,
      };
      entry.rowsByViewport.set(viewportKey, row);
    }
    if (meta.slot === 'before') {
      if (row.before) timelineScreenshots.push(row.before);
      row.before = artifact;
    } else {
      if (row.after) timelineScreenshots.push(row.after);
      row.after = artifact;
    }
  }

  const groups: BeforeAfterGroup[] = [];
  for (const [key, entry] of groupMap.entries()) {
    const rows = Array.from(entry.rowsByViewport.values()).sort(
      (a, b) => VIEWPORT_ORDER.indexOf(a.viewportKey as typeof VIEWPORT_ORDER[number]) - VIEWPORT_ORDER.indexOf(b.viewportKey as typeof VIEWPORT_ORDER[number]),
    );
    groups.push({ key, label: entry.label, taskId: entry.taskId, rows });
  }

  return { groups, timelineScreenshots };
}

export function buildTaskDossier(task: Task, artifacts: readonly Artifact[]): TaskDossier {
  const targetTaskId = task.task_id.trim();
  const linked = artifacts.filter((a) => (a.task_id?.trim() || null) === targetTaskId);
  const taskScreenshots: Artifact[] = [];
  const otherArtifacts: Artifact[] = [];
  let metaScope: string | null = null;
  let metaImpl: string | null = null;
  let metaHow: string | null = null;

  for (const art of linked) {
    if (art.kind === 'screenshot') taskScreenshots.push(art);
    else otherArtifacts.push(art);
    const meta = parseArtifactMeta(art);
    if (!metaScope && meta.scopeSummary) metaScope = meta.scopeSummary;
    if (!metaImpl && meta.implementationNotes) metaImpl = meta.implementationNotes;
    if (!metaHow && meta.howToTest) metaHow = meta.howToTest;
  }

  const { groups: beforeAfterGroups, timelineScreenshots: unslottedScreenshots } =
    partitionScreenshots(taskScreenshots);
  const sections = parseSummarySections(task.result_summary);

  return {
    task,
    artifacts: linked,
    beforeAfterGroups,
    otherArtifacts,
    unslottedScreenshots,
    hasBeforeAfter: beforeAfterGroups.length > 0,
    scope: metaScope ?? sections.scope,
    implementation: metaImpl ?? sections.implementation,
    howToTest: metaHow ?? sections.howToTest ?? (task.verification_cmd?.trim() || null),
    evidenceCount: linked.length,
  };
}

export function buildGateDossier(
  gate: StageGate,
  artifacts: readonly Artifact[],
  stageTasks: readonly Task[],
): GateDossier {
  const linkedArtifact = gate.evidence_artifact_id
    ? (artifacts.find((a) => a.artifact_id === gate.evidence_artifact_id) ?? null)
    : null;
  const stageTaskIds = new Set(stageTasks.map((t) => t.task_id.trim()));
  const seen = new Set<string>();
  const candidates: Artifact[] = [];

  for (const art of artifacts) {
    if (art.kind !== 'screenshot') continue;
    const artTaskId = art.task_id?.trim() || null;
    const matchTask = artTaskId !== null && stageTaskIds.has(artTaskId);
    const matchLinked = linkedArtifact?.artifact_id === art.artifact_id;
    if ((matchTask || matchLinked) && !seen.has(art.artifact_id)) {
      seen.add(art.artifact_id);
      candidates.push(art);
    }
  }

  const { groups: beforeAfterGroups } = partitionScreenshots(candidates);

  let howToTest = linkedArtifact ? parseArtifactMeta(linkedArtifact).howToTest : null;
  if (!howToTest) {
    for (const task of stageTasks) {
      const candidate = buildTaskDossier(task, artifacts).howToTest;
      if (candidate) {
        howToTest = candidate;
        break;
      }
    }
  }
  if (!howToTest) howToTest = gate.required_cmd?.trim() || null;

  return {
    linkedArtifact,
    beforeAfterGroups,
    hasBeforeAfter: beforeAfterGroups.length > 0,
    howToTest,
  };
}
