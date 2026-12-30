import { useEffect, useLayoutEffect, useMemo, useRef, useState } from 'preact/hooks';
import { Lock, RefreshCw, ShieldCheck, X, ZoomIn } from 'lucide-preact';
import type { ControlAction } from '../../types/api';
import {
  TASK_STATUSES,
  type Artifact,
  type Member,
  type MemberId,
  type MemberName,
  type Swarm,
  type SwarmStats,
  type SwarmV2Bundle,
  type Task,
  type TaskDependency,
  type TaskId,
  type TaskStatus,
} from '../../types/domain';
import type { TaskViewMode } from '../../state/store';
import { computeDagLayout, DAG_NODE_HEIGHT, DAG_NODE_WIDTH } from '../../state/dag-layout';
import {
  buildGateDossier,
  buildTaskDossier,
  formatEvidenceBadge,
  parseArtifactMeta,
  partitionScreenshots,
  type BeforeAfterGroup,
  type TaskDossier,
} from '../../utils/evidence';
import {
  formatRelativeTime,
  stageGateStatusColorVar,
  taskStatusColorVar,
  truncatePath,
} from '../../utils/format';
import { BeeAvatar } from '../Shared/BeeAvatar';
import { TaskStatusBadge } from '../Shared/Badges';
import { AlertIcon, CheckIcon } from '../Shared/Icons';
import shared from '../../styles/app.module.css';
import styles from './Overview.module.css';

export interface OverviewTabProps {
  swarm: Swarm;
  stats: SwarmStats;
  tasks: Task[];
  dependencies: TaskDependency[];
  members: Member[];
  viewMode: TaskViewMode;
  statusFilter?: TaskStatus | 'all';
  onChangeStatusFilter?(status: TaskStatus | 'all'): void;
  selectedTaskId: TaskId | null;
  isReplayMode?: boolean;
  busy?: boolean;
  v2Bundle?: SwarmV2Bundle | null;
  v2Loading?: boolean;
  v2Error?: string | null;
  approvingGateId?: string | null;
  approveGateError?: string | null;
  artifactUrlBuilder?: (artifactId: string) => string;
  onApproveStageGate?: (gateId: string) => Promise<void>;
  onRefreshV2Bundle?: () => void;
  onChangeViewMode(mode: TaskViewMode): void;
  onSelectTask(taskId: TaskId | null): void;
  onOpenBoardForTask(taskId: TaskId): void;
  onFocusMemberOnGraph(name: MemberName): void;
  onControlAction?(action: ControlAction): Promise<void>;
}

function readMetaCount(meta: Record<string, unknown>, keys: readonly string[]): number | null {
  for (const key of keys) {
    const val = meta[key];
    if (typeof val === 'number' && Number.isFinite(val)) return val;
    if (Array.isArray(val)) return val.length;
  }
  return null;
}

function defaultArtifactUrl(artifactId: string): string {
  return `/api/v1/artifacts/${encodeURIComponent(artifactId)}/file`;
}

function updateQuery(key: 'taskView' | 'taskStatus', value: string) {
  const url = new URL(window.location.href);
  if (value === 'all') url.searchParams.delete(key);
  else url.searchParams.set(key, value);
  try {
    window.history.replaceState(window.history.state, '', url);
  } catch {
    // Embedded dashboards may have an opaque origin.
  }
}

function computeOverlaps(tasks: readonly Task[]): Map<TaskId, Set<string>> {
  const active = tasks.filter((t) => t.status !== 'done' && t.status !== 'cancelled');
  const pathToTasks = new Map<string, TaskId[]>();
  for (const t of active) {
    for (const raw of t.owned_paths) {
      const norm = raw.trim().replace(/\\/g, '/');
      if (!norm) continue;
      const list = pathToTasks.get(norm) ?? [];
      list.push(t.task_id);
      pathToTasks.set(norm, list);
    }
  }
  const overlaps = new Map<TaskId, Set<string>>();
  for (const [path, ids] of pathToTasks.entries()) {
    if (ids.length > 1) {
      for (const id of ids) {
        const set = overlaps.get(id) ?? new Set<string>();
        set.add(path);
        overlaps.set(id, set);
      }
    }
  }
  return overlaps;
}

export function OverviewTab({
  swarm,
  stats,
  tasks,
  dependencies,
  members,
  viewMode,
  statusFilter: controlledStatusFilter,
  onChangeStatusFilter,
  selectedTaskId,
  isReplayMode = false,
  busy = false,
  v2Bundle: liveV2Bundle = null,
  v2Loading = false,
  v2Error = null,
  approvingGateId = null,
  approveGateError = null,
  artifactUrlBuilder = defaultArtifactUrl,
  onApproveStageGate,
  onRefreshV2Bundle,
  onChangeViewMode,
  onSelectTask,
  onOpenBoardForTask,
  onFocusMemberOnGraph,
  onControlAction,
}: OverviewTabProps) {
  const [localStatusFilter, setLocalStatusFilter] = useState<TaskStatus | 'all'>('all');
  const statusFilter = controlledStatusFilter ?? localStatusFilter;
  const setStatusFilter = (next: TaskStatus | 'all') => {
    setLocalStatusFilter(next);
    onChangeStatusFilter?.(next);
  };
  const [zoomedArtifact, setZoomedArtifact] = useState<Artifact | null>(null);
  const zoomDialogRef = useRef<HTMLDivElement>(null);
  // Factory bundles describe current state and are not part of deterministic replay.
  const v2Bundle = isReplayMode ? null : liveV2Bundle;
  const zoomOpen = zoomedArtifact !== null;

  useLayoutEffect(() => {
    if (!zoomOpen) return;
    const dialog = zoomDialogRef.current;
    if (!dialog) return;
    const opener = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    const controls = () => Array.from(dialog.querySelectorAll<HTMLElement>(
      'button:not([disabled]), a[href], input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex="0"]',
    ));
    const focusFirst = () => (controls()[0] ?? dialog).focus();
    focusFirst();
    const containFocus = (event: FocusEvent) => {
      if (event.target instanceof Node && !dialog.contains(event.target)) focusFirst();
    };
    const trapTab = (event: KeyboardEvent) => {
      if (event.key !== 'Tab') return;
      const targets = controls();
      const first = targets[0] ?? dialog;
      const last = targets[targets.length - 1] ?? dialog;
      if (event.shiftKey && (document.activeElement === first || !dialog.contains(document.activeElement))) {
        event.preventDefault();
        last.focus();
      } else if (!event.shiftKey && (document.activeElement === last || !dialog.contains(document.activeElement))) {
        event.preventDefault();
        first.focus();
      }
    };
    document.addEventListener('keydown', trapTab, true);
    document.addEventListener('focusin', containFocus);
    return () => {
      document.removeEventListener('keydown', trapTab, true);
      document.removeEventListener('focusin', containFocus);
      if (opener?.isConnected) {
        opener.focus();
      } else {
        const fallback =
          document.getElementById('stage-gates') ??
          document.querySelector<HTMLElement>('[aria-label="Dashboard sections"] button');
        fallback?.focus();
      }
    };
  }, [zoomOpen]);

  useEffect(() => {
    if (isReplayMode) setZoomedArtifact(null);
  }, [isReplayMode]);

  const stageGates = v2Bundle?.stage_gates ?? [];
  const gateStatusUnknown = v2Loading || !!v2Error;
  const readinessGate = stageGates.find((gate) => gate.stage === 'implementation_readiness');
  const readinessState = v2Loading
    ? 'loading'
    : v2Error
      ? 'unavailable'
      : !v2Bundle
        ? 'unknown'
        : !readinessGate
      ? 'unconfigured'
      : readinessGate.status === 'passed'
        ? 'passed'
        : 'waiting';
  const artifacts = v2Bundle?.artifacts ?? [];
  const screenshots = useMemo(
    () => artifacts.filter((a) => a.kind === 'screenshot'),
    [artifacts],
  );
  const { groups: beforeAfterGroups, timelineScreenshots } = useMemo(
    () => partitionScreenshots(screenshots),
    [screenshots],
  );
  const tasksByStage = useMemo(() => {
    const map = new Map<string, Task[]>();
    for (const t of tasks) {
      if (!t.stage) continue;
      const list = map.get(t.stage) ?? [];
      list.push(t);
      map.set(t.stage, list);
    }
    return map;
  }, [tasks]);
  const taskDossiers = useMemo(() => {
    const map = new Map<TaskId, TaskDossier>();
    for (const t of tasks) map.set(t.task_id, buildTaskDossier(t, artifacts));
    return map;
  }, [tasks, artifacts]);
  const selectedTask = useMemo(
    () => (selectedTaskId ? (tasks.find((t) => t.task_id === selectedTaskId) ?? null) : null),
    [selectedTaskId, tasks],
  );
  const selectedDossier = selectedTaskId ? (taskDossiers.get(selectedTaskId) ?? null) : null;
  const zoomedBadge = zoomedArtifact ? formatEvidenceBadge(zoomedArtifact) : null;
  const zoomedMeta = zoomedArtifact ? parseArtifactMeta(zoomedArtifact) : null;
  const proofReports = useMemo(
    () => artifacts.filter((a) => a.kind === 'proof_report'),
    [artifacts],
  );
  const latestProof = proofReports.length > 0 ? proofReports[proofReports.length - 1] : null;
  const proofSummary = useMemo(() => {
    if (!latestProof) return null;
    const meta = latestProof.metadata ?? {};
    const proven = readMetaCount(meta, ['proven', 'proven_count', 'invariants_proven']);
    const tested = readMetaCount(meta, ['tested', 'tested_count', 'mutants_killed']);
    const trusted = readMetaCount(meta, ['trusted_assumptions', 'trusted', 'assumptions']);
    return {
      artifact: latestProof,
      proven,
      tested,
      trusted,
      hasCounts: proven !== null || tested !== null || trusted !== null,
    };
  }, [latestProof]);

  useEffect(() => {
    if (!zoomedArtifact) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        setZoomedArtifact(null);
      } else if (e.altKey || e.ctrlKey || e.metaKey) {
        return;
      } else if (e.key === 'ArrowRight' && screenshots.length > 1) {
        const idx = screenshots.findIndex((s) => s.artifact_id === zoomedArtifact.artifact_id);
        if (idx >= 0) setZoomedArtifact(screenshots[(idx + 1) % screenshots.length]);
      } else if (e.key === 'ArrowLeft' && screenshots.length > 1) {
        const idx = screenshots.findIndex((s) => s.artifact_id === zoomedArtifact.artifact_id);
        if (idx >= 0) {
          setZoomedArtifact(screenshots[(idx - 1 + screenshots.length) % screenshots.length]);
        }
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [zoomedArtifact, screenshots]);

  const zoomedIndex = zoomedArtifact
    ? screenshots.findIndex((s) => s.artifact_id === zoomedArtifact.artifact_id)
    : -1;

  useEffect(() => {
    const restore = () => {
      const params = new URLSearchParams(window.location.search);
      const mode = params.get('taskView');
      if (mode === 'checklist' || mode === 'kanban' || mode === 'dag') {
        onChangeViewMode(mode);
      }
      setStatusFilter(TASK_STATUSES.find((status) => status === params.get('taskStatus')) ?? 'all');
    };
    restore();
    window.addEventListener('popstate', restore);
    return () => window.removeEventListener('popstate', restore);
  }, []);

  useEffect(() => {
    if (!selectedTaskId || viewMode !== 'checklist') return;
    const esc = typeof CSS !== 'undefined' && typeof CSS.escape === 'function'
      ? CSS.escape(selectedTaskId)
      : selectedTaskId.replace(/"/g, '\\"');
    const el = document.querySelector<HTMLElement>(`[data-task-id="${esc}"]`);
    el?.scrollIntoView?.({ block: 'nearest' });
  }, [selectedTaskId, viewMode]);

  const memberById = useMemo(() => {
    const map = new Map<MemberId, Member>();
    for (const m of members) map.set(m.member_id, m);
    return map;
  }, [members]);

  const overlaps = useMemo(() => computeOverlaps(tasks), [tasks]);

  const filteredTasks = useMemo(() => {
    const base = statusFilter === 'all' ? tasks : tasks.filter((t) => t.status === statusFilter);
    return [...base].sort((a, b) => a.task_id.localeCompare(b.task_id));
  }, [tasks, statusFilter]);

  const counts = useMemo(() => {
    const c: Record<TaskStatus, number> = {
      pending: 0,
      in_progress: 0,
      in_review: 0,
      blocked: 0,
      done: 0,
      cancelled: 0,
    };
    for (const t of tasks) c[t.status] += 1;
    return c;
  }, [tasks]);

  const totalTasks = tasks.length;
  const donePct = totalTasks > 0 ? Math.round((counts.done / totalTasks) * 100) : 0;
  const bounceCurrent = stats.bounce_alerts;
  const bounceLimit = Math.max(1, swarm.max_bounce_budget);
  const bouncePct = Math.min(100, Math.round((bounceCurrent / bounceLimit) * 100));
  const bounceColor =
    bouncePct >= 100
      ? 'var(--destructive)'
      : bouncePct >= 75
        ? 'var(--warning)'
        : 'var(--success)';

  const dag = useMemo(
    () => (viewMode === 'dag' ? computeDagLayout(tasks, dependencies) : null),
    [viewMode, tasks, dependencies],
  );

  const selectedRelated = useMemo(() => {
    const set = new Set<TaskId>();
    if (!selectedTaskId) return set;
    set.add(selectedTaskId);
    for (const d of dependencies) {
      if (d.task_id === selectedTaskId) set.add(d.depends_on_task_id);
      if (d.depends_on_task_id === selectedTaskId) set.add(d.task_id);
    }
    return set;
  }, [selectedTaskId, dependencies]);

  const renderBeforeAfterGroups = (groups: readonly BeforeAfterGroup[]) =>
    groups.map((group) => (
      <div key={group.key} class={styles.baGroup}>
        <div class={styles.baGroupHead}>
          <span class={styles.baGroupLabel}>{group.label}</span>
          {group.taskId && <span class={styles.pathTag}>{group.taskId}</span>}
        </div>
        <div class={styles.baMatrix}>
          <div class={styles.baHead} aria-hidden="true">
            <span>Viewport</span>
            <span>Before</span>
            <span>After</span>
          </div>
          {group.rows.map((row) => (
            <div key={row.viewportKey} class={styles.baRow}>
              <div class={styles.baViewport}>{row.viewportLabel}</div>
              {(['before', 'after'] as const).map((slot) => {
                const art = row[slot];
                const label = slot === 'before' ? 'Before' : 'After';
                return art ? (
                  <button
                    key={slot}
                    type="button"
                    class={styles.baThumbBtn}
                    onClick={(e) => {
                      e.stopPropagation();
                      setZoomedArtifact(art);
                    }}
                    aria-label={`Inspect ${slot} ${row.viewportLabel} screenshot: ${art.title}`}
                  >
                    <span class={styles.baSlotLabel}>{label}</span>
                    <span class={styles.baThumbFrame}>
                      <img
                        src={artifactUrlBuilder(art.artifact_id)}
                        alt={art.title}
                        class={styles.thumbImg}
                        loading="lazy"
                      />
                      <span class={styles.thumbZoomHint} aria-hidden="true">
                        <ZoomIn size={13} />
                      </span>
                    </span>
                    <span class={styles.baThumbTitle}>{art.title}</span>
                  </button>
                ) : (
                  <div key={slot} class={styles.baEmpty}>
                    <span class={styles.baSlotLabel}>{label}</span>
                    <span>No {slot} image</span>
                  </div>
                );
              })}
            </div>
          ))}
        </div>
      </div>
    ));

  const renderTaskPills = (dossier: TaskDossier | undefined) => {
    if (!dossier || (!dossier.hasBeforeAfter && dossier.evidenceCount === 0 && !dossier.howToTest)) {
      return null;
    }
    return (
      <>
        {dossier.hasBeforeAfter ? (
          <span class={styles.evidencePill}>Before/After</span>
        ) : dossier.evidenceCount > 0 ? (
          <span class={styles.evidencePill}>{dossier.evidenceCount} evidence</span>
        ) : null}
        {dossier.howToTest && <span class={styles.evidencePill}>How to Test</span>}
      </>
    );
  };

  const renderTaskDossier = (dossier: TaskDossier) => {
    const hasContent =
      dossier.scope ||
      dossier.implementation ||
      dossier.howToTest ||
      dossier.hasBeforeAfter ||
      dossier.otherArtifacts.length > 0 ||
      dossier.unslottedScreenshots.length > 0;
    if (!hasContent) return null;
    return (
      <div class={styles.dossierPanel} onClick={(e) => e.stopPropagation()}>
        <div class={styles.dossierHead}>Evidence Dossier</div>
        {dossier.scope && (
          <div class={styles.dossierBlock}>
            <span class={styles.dossierLabel}>Scope</span>
            <p class={styles.dossierText}>{dossier.scope}</p>
          </div>
        )}
        {dossier.implementation && (
          <div class={styles.dossierBlock}>
            <span class={styles.dossierLabel}>Implementation &amp; Tradeoffs</span>
            <p class={styles.dossierText}>{dossier.implementation}</p>
          </div>
        )}
        {dossier.hasBeforeAfter && renderBeforeAfterGroups(dossier.beforeAfterGroups)}
        {(dossier.otherArtifacts.length > 0 || dossier.unslottedScreenshots.length > 0) && (
          <div class={styles.dossierArtifacts}>
            {dossier.unslottedScreenshots.map((art) => (
              <button
                key={art.artifact_id}
                type="button"
                class={styles.dossierArtifactChip}
                onClick={() => setZoomedArtifact(art)}
              >
                <span>{art.title}</span>
                <span class={styles.pathTag}>{art.kind}</span>
              </button>
            ))}
            {dossier.otherArtifacts.map((art) => (
              <span key={art.artifact_id} class={styles.dossierArtifactChip} title={art.path_or_url}>
                <span>{art.title}</span>
                <span class={styles.pathTag}>{art.kind}</span>
              </span>
            ))}
          </div>
        )}
        {dossier.howToTest && (
          <div class={styles.howToTestBox}>
            <strong>How to Test</strong>
            <code>{dossier.howToTest}</code>
          </div>
        )}
      </div>
    );
  };

  return (
    <div class={styles.overview}>
      {/* Goal Card */}
      <section class={styles.summary}>
        <div class={styles.goalHeader}>
          <div style={{ minWidth: 0, flex: '1 1 240px' }}>
            <h2 class={styles.goalTitle}>{swarm.title}</h2>
            <p class={styles.goalText}>{swarm.goal || 'No goal description provided.'}</p>
            <div class={styles.goalMeta}>
              <span>id: {swarm.swarm_id}</span>
              {swarm.repo_root && <span title={swarm.repo_root}>repo: {truncatePath(swarm.repo_root, 40)}</span>}
              {swarm.base_branch && <span>branch: {swarm.base_branch}</span>}
              <span>workspace: {swarm.default_workspace_mode}</span>
              <span title={swarm.updated_at}>updated {formatRelativeTime(swarm.updated_at)}</span>
            </div>
          </div>
          <div class={styles.flight} aria-hidden="true">
            <svg viewBox="0 0 300 110" fill="none" width="100%" height="100%">
              <defs>
                <pattern id="comb" width="54" height="31.18" patternUnits="userSpaceOnUse">
                  <path d="M9 0h18l9 15.59-9 15.59H9L0 15.59ZM36 15.59h18" stroke="var(--primary)" opacity=".22"/>
                </pattern>
              </defs>
              <rect width="300" height="110" fill="url(#comb)"/>
              <path d="M2 79Q50 120 117 56T189 31C216 75 156 84 162 52S243 27 286 80" stroke="var(--primary)" opacity=".65" strokeWidth="1.6" strokeDasharray="4 5"/>
            </svg>
            <span><BeeAvatar name="worker" role="worker" size={35} showTile={false}/></span>
            <span><BeeAvatar name="coordinator" role="coordinator" size={58} showTile={false}/></span>
            <span><BeeAvatar name="verifier" role="verifier" size={36} showTile={false}/></span>
          </div>
        </div>

        <div class={styles.meterGrid}>
          <div>
            <div class={styles.meterLabel}>
              <span>Task Progress</span>
              <span style={{ fontFamily: 'var(--font-mono)' }}>
                {counts.done}/{totalTasks} done ({donePct}%)
              </span>
            </div>
            <div class={styles.progressTrack} role="progressbar" aria-label="Task progress" aria-valuemin={0} aria-valuemax={100} aria-valuenow={donePct}>
              <div style={{width: donePct + '%', background: 'var(--primary)'}} />
            </div>
            <div class={styles.progressLegend}>
              <span>done: {counts.done}</span>
              <span>review: {counts.in_review}</span>
              <span>in progress: {counts.in_progress}</span>
              <span>blocked: {counts.blocked}</span>
              <span>pending: {counts.pending}</span>
            </div>
          </div>

          <div>
            <div class={styles.meterLabel}>
              <span>Bounce Budget</span>
              <span style={{ fontFamily: 'var(--font-mono)', color: bounceColor }}>
                {bounceCurrent}/{swarm.max_bounce_budget} alerts
              </span>
            </div>
            <div class={styles.progressTrack} role="progressbar" aria-label="Bounce budget" aria-valuemin={0} aria-valuemax={100} aria-valuenow={bouncePct}>
              <div
                style={{
                  width: `${bouncePct}%`,
                  background: bounceColor,
                }}
              />
            </div>
            <div class={styles.progressLegend}>
              <span>window: {swarm.bounce_window_secs}s</span>
              <span>monitor idle: {swarm.monitor_idle_secs}s</span>
              <span>auto-monitor: {swarm.auto_monitor_enabled ? 'on' : 'off'}</span>
            </div>
          </div>
        </div>
      </section>

      {/* PDD Proof Report Badge */}
      {proofSummary && (
        <section
          class={styles.proofStrip}
          data-testid="pdd-proof-badge"
          aria-label="PDD Proof Report summary"
        >
          <span class={styles.proofLead}>
            <ShieldCheck size={14} aria-hidden="true" />
            <strong>PDD Proof Report</strong>
          </span>
          <span class={styles.proofTitle} title={proofSummary.artifact.path_or_url}>
            {proofSummary.artifact.title}
          </span>
          {proofReports.length > 1 && (
            <span class={styles.proofPill}>{proofReports.length} reports</span>
          )}
          {proofSummary.hasCounts ? (
            <span class={styles.proofCounts}>
              {proofSummary.proven !== null && (
                <span class={`${styles.proofPill} ${styles.proofPillOk}`}>
                  Proven: {proofSummary.proven}
                </span>
              )}
              {proofSummary.tested !== null && (
                <span class={`${styles.proofPill} ${styles.proofPillInfo}`}>
                  Tested: {proofSummary.tested}
                </span>
              )}
              {proofSummary.trusted !== null && (
                <span class={`${styles.proofPill} ${styles.proofPillWarn}`}>
                  Trusted: {proofSummary.trusted}
                </span>
              )}
            </span>
          ) : (
            <span class={styles.proofCaption}>
              {proofSummary.artifact.caption ?? 'Formal trust trail recorded'}
            </span>
          )}
        </section>
      )}

      {/* Stage-Gate Strip */}
      <section
        class={styles.readinessSection}
        aria-label="Implementation readiness"
        aria-live="polite"
        data-readiness-status={readinessState}
      >
        <div class={styles.readinessCopy}>
          <div class={styles.readinessTitle}>Implementation readiness</div>
          {isReplayMode ? (
            <p>Readiness and Factory data are not part of event replay. Return to Live to view current gate status.</p>
          ) : v2Loading ? (
            <p>
              {v2Bundle
                ? 'Refreshing readiness status. The previous result is not confirmed yet.'
                : 'Checking the latest readiness status…'}
            </p>
          ) : v2Error ? (
            <p>Readiness status is unavailable. {v2Error}</p>
          ) : !v2Bundle ? (
            <p>Readiness status is unknown until gate data loads.</p>
          ) : !readinessGate ? (
            <p>No implementation readiness gate is configured. The dashboard cannot confirm that new tasks are protected by this gate.</p>
          ) : readinessGate.status === 'passed' ? (
            <p>Implementation readiness passed. New tasks can start when their other dependencies are ready.</p>
          ) : (
            <p>
              <strong>Waiting for implementation readiness.</strong>{' '}
              New tasks stay pending until the gate passes. Current gate status: {readinessGate.status}.
            </p>
          )}
          {!v2Loading && !v2Error && readinessGate?.notes && (
            <p class={styles.readinessNotes}>{readinessGate.notes}</p>
          )}
          {!isReplayMode && <p class={styles.readinessFreshness}>Status uses the latest gate data loaded in this dashboard.</p>}
          {!v2Loading && !v2Error && readinessGate && (
            <a class={styles.readinessLink} href="#stage-gates">View Stage Gates</a>
          )}
        </div>
        {!isReplayMode && onRefreshV2Bundle && (
          <button
            type="button"
            class={`${shared.btn} ${shared.btnSm}`}
            disabled={isReplayMode || busy || v2Loading}
            onClick={onRefreshV2Bundle}
          >
            <RefreshCw size={13} aria-hidden="true" />
            {v2Loading ? 'Refreshing…' : 'Refresh gate status'}
          </button>
        )}
      </section>

      {stageGates.length > 0 && (
        <section id="stage-gates" tabIndex={-1} class={styles.v2Section} aria-label="Stage gates">
          <div class={styles.v2SectionHead}>
            <div class={styles.v2SectionTitle}>
              <span>Stage Gates</span>
              {swarm.pipeline_template && (
                <span class={`${shared.badge} ${shared.monoBadge}`}>
                  {swarm.pipeline_template}
                </span>
              )}
            </div>
            <span class={styles.taskId}>
              {gateStatusUnknown ? 'Status unknown' : `${stageGates.filter((g) => g.status === 'passed').length}/${stageGates.length} passed`}
            </span>
          </div>
          {approveGateError && (
            <div role="alert" style={{ color: 'var(--danger, #e5484d)', fontSize: '12px', marginBottom: '8px' }}>
              {approveGateError}
            </div>
          )}
          <div class={styles.gateStrip}>
            {stageGates.map((gate, idx) => {
              const statusColor = gateStatusUnknown ? 'var(--muted-foreground)' : stageGateStatusColorVar(gate.status);
              const gateDossier = buildGateDossier(gate, artifacts, tasksByStage.get(gate.stage) ?? []);
              const linkedArtifact = gateDossier.linkedArtifact;
              const needsHuman =
                gate.requires_human_approval &&
                !gate.approved_by_human &&
                gate.status !== 'passed' &&
                gate.status !== 'waived';
              const isApproving = approvingGateId === gate.gate_id;
              return (
                <article
                  key={gate.gate_id}
                  class={`${styles.gateCard} ${needsHuman ? styles.gateCardHuman : ''}`}
                  data-gate-stage={gate.stage}
                  data-gate-status={gateStatusUnknown ? undefined : gate.status}
                >
                  <div class={styles.gateTop}>
                    <span class={`${styles.gateOrder} ${!gateStatusUnknown && gate.status === 'passed' ? styles.gateOrderPassed : ''}`}>
                      {!gateStatusUnknown && gate.status === 'passed' ? <CheckIcon size={11} /> : idx + 1}
                    </span>
                    <span
                      class={shared.badge}
                      style={{
                        color: statusColor,
                        background: `color-mix(in srgb, ${statusColor} 12%, transparent)`,
                        borderColor: `color-mix(in srgb, ${statusColor} 34%, transparent)`,
                      }}
                    >
                      {gateStatusUnknown ? 'unknown' : gate.status}
                    </span>
                  </div>
                  <div class={styles.gateName}>{gate.name}</div>
                  <div class={styles.gateStage}>{gate.stage}</div>
                  {(linkedArtifact || gateDossier.hasBeforeAfter) && (
                    <div class={styles.gateEvidenceRow}>
                      {linkedArtifact &&
                        (linkedArtifact.kind === 'screenshot' ? (
                          <button
                            type="button"
                            class={styles.dossierArtifactChip}
                            onClick={() => setZoomedArtifact(linkedArtifact)}
                          >
                            <span>{linkedArtifact.title}</span>
                            <span class={styles.pathTag}>{linkedArtifact.kind}</span>
                          </button>
                        ) : (
                          <span class={styles.dossierArtifactChip} title={linkedArtifact.path_or_url}>
                            <span>{linkedArtifact.title}</span>
                            <span class={styles.pathTag}>{linkedArtifact.kind}</span>
                          </span>
                        ))}
                      {gateDossier.hasBeforeAfter && <span class={styles.evidencePill}>Before/After</span>}
                    </div>
                  )}
                  {gateDossier.howToTest && (
                    <div class={styles.howToTestBox}>
                      <strong>How to Test</strong>
                      <code>{gateDossier.howToTest}</code>
                    </div>
                  )}
                  {!gateStatusUnknown && gate.requires_human_approval && gate.approved_by_human && (
                    <span class={styles.gateHumanApproved}>
                      <ShieldCheck size={12} aria-hidden="true" />
                      Human approved
                    </span>
                  )}
                  {needsHuman && (
                    <div class={styles.gateHumanActions}>
                      <span class={styles.gateHumanFlag}>
                        <Lock size={11} aria-hidden="true" />
                        Human gate
                      </span>
                      <button
                        type="button"
                        class={`${shared.btn} ${shared.btnSm} ${shared.btnPrimary}`}
                        disabled={isReplayMode || busy || isApproving || !onApproveStageGate}
                        aria-disabled={gateStatusUnknown || undefined}
                        onClick={() => {
                          if (!gateStatusUnknown && onApproveStageGate) {
                            void onApproveStageGate(gate.gate_id).catch(() => {});
                          }
                        }}
                      >
                        {isApproving ? 'Approving…' : 'Approve Gate'}
                      </button>
                    </div>
                  )}
                  {!gateStatusUnknown && gate.notes && (
                    <div class={styles.gateNotes} title={gate.notes}>
                      {gate.notes}
                    </div>
                  )}
                </article>
              );
            })}
          </div>
        </section>
      )}

      {/* Before / After Visual Comparison Matrix */}
      {beforeAfterGroups.length > 0 && (
        <section class={styles.v2Section} aria-label="Before and after visual comparison">
          <div class={styles.v2SectionHead}>
            <div class={styles.v2SectionTitle}>
              <span>Before / After Evidence</span>
              <span class={styles.tabCount}>{beforeAfterGroups.length}</span>
            </div>
            <span class={styles.taskId}>Click a thumbnail to zoom</span>
          </div>
          <div class={styles.baGroups}>{renderBeforeAfterGroups(beforeAfterGroups)}</div>
        </section>
      )}

      {/* Visual Screenshot / Chart Timeline Strip */}
      {timelineScreenshots.length > 0 && (
        <section class={styles.v2Section} aria-label="Visual screenshot timeline">
          <div class={styles.v2SectionHead}>
            <div class={styles.v2SectionTitle}>
              <span>Visual Timeline</span>
              <span class={styles.tabCount}>{timelineScreenshots.length}</span>
            </div>
            <span class={styles.taskId}>Click a thumbnail to zoom</span>
          </div>
          <div class={styles.timelineStrip}>
            {timelineScreenshots.map((art) => (
              <button
                key={art.artifact_id}
                type="button"
                class={styles.thumbCard}
                onClick={() => setZoomedArtifact(art)}
                aria-label={`Inspect screenshot: ${art.title}`}
              >
                <div class={styles.thumbFrame}>
                  <img
                    src={artifactUrlBuilder(art.artifact_id)}
                    alt={art.title}
                    class={styles.thumbImg}
                    loading="lazy"
                  />
                  <span class={styles.thumbZoomHint} aria-hidden="true">
                    <ZoomIn size={13} />
                  </span>
                </div>
                <div class={styles.thumbMeta}>
                  <span class={styles.thumbTitle}>{art.title}</span>
                  {art.caption && <span class={styles.thumbCaption}>{art.caption}</span>}
                  <span class={styles.thumbSub}>
                    {art.event_seq !== null ? `#${art.event_seq} · ` : ''}
                    {formatRelativeTime(art.created_at)}
                  </span>
                </div>
              </button>
            ))}
          </div>
        </section>
      )}

      {/* View Switcher */}
      <div class={styles.segmentedBar}>
        <div class={styles.segmented} role="tablist" aria-label="Task view mode">
          {(['checklist', 'kanban', 'dag'] as TaskViewMode[]).map((m) => (
            <button
              key={m}
              id={`task-tab-${m}`}
              type="button"
              role="tab"
              aria-selected={viewMode === m}
              aria-controls="task-view-panel"
              class={`${styles.segBtn} ${viewMode === m ? styles.segBtnActive : ''}`}
              onClick={() => {
                updateQuery('taskView', m);
                onChangeViewMode(m);
              }}
            >
              <svg aria-hidden="true" width="15" height="15" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.35" strokeLinecap="round" strokeLinejoin="round">
                <path d={m === 'checklist' ? 'M1 4l1.5 1.5L5 2.5M7 4h8M1 11l1.5 1.5L5 9.5M7 11h8'
                  : m === 'kanban' ? 'M2 2h3v11H2zM7 2h3v7H7zM12 2h3v9h-3z'
                  : 'M6 1h4v4H6zM8 5v3M3 11V8h10v3M1 11h4v4H1zM11 11h4v4h-4z'} />
              </svg>
              {m === 'checklist' ? 'Checklist' : m === 'kanban' ? 'Kanban' : 'Dependency DAG'}
            </button>
          ))}
        </div>

        {viewMode === 'checklist' && (
          <select
            class={styles.select}
            aria-label="Filter tasks by status"
            value={statusFilter}
            onChange={(e) => {
              const status = e.currentTarget.value as TaskStatus | 'all';
              updateQuery('taskStatus', status);
              setStatusFilter(status);
            }}
          >
            <option value="all">All statuses ({tasks.length})</option>
            {TASK_STATUSES.map((st) => (
              <option key={st} value={st}>
                {st.replace('_', ' ')} ({counts[st]})
              </option>
            ))}
          </select>
        )}
      </div>

      <div id="task-view-panel" role="tabpanel" aria-labelledby={`task-tab-${viewMode}`}>
      {tasks.length === 0 ? (
        <div class={shared.emptyState}>
          <div class={shared.emptyTitle}>No tasks yet</div>
          <div>Tasks created by the coordinator will appear in Checklist, Kanban, and DAG views.</div>
        </div>
      ) : viewMode === 'checklist' ? (
        <div class={styles.taskList}>
          {filteredTasks.length === 0 && <div class={shared.emptyState}>No tasks match this status.</div>}
          {filteredTasks.map((task) => {
            const owner = task.owner_member_id ? memberById.get(task.owner_member_id) : undefined;
            const reviewer = task.reviewer_member_id
              ? memberById.get(task.reviewer_member_id)
              : undefined;
            const taskOverlaps = overlaps.get(task.task_id);
            const selected = task.task_id === selectedTaskId;
            const dossier = taskDossiers.get(task.task_id);
            const attemptWarn = task.attempt_count >= task.max_attempts && task.status !== 'done';
            return (
              <div
                key={task.task_id}
                data-task-id={task.task_id}
                class={`${styles.taskRow} ${selected ? styles.taskRowSelected : ''}`}
                onClick={() => onSelectTask(selected ? null : task.task_id)}
              >
                <div class={styles.taskRowMain}>
                  <div class={styles.taskRowTitle}>
                    <span
                      style={{
                        color: taskStatusColorVar(task.status),
                        display: 'inline-flex',
                        flexShrink: 0,
                      }}
                    >
                      {task.status === 'done' ? <CheckIcon size={14} /> : <span aria-hidden="true" style={{ fontFamily: 'var(--font-mono)' }}>●</span>}
                    </span>
                    <span class={styles.taskId}>{task.task_id}</span>
                    <TaskStatusBadge status={task.status} />
                    <button type="button" class={styles.taskTitle} aria-pressed={selected}>{task.title}</button>
                    {renderTaskPills(dossier)}
                  </div>

                  {task.blocked_reason && (
                    <div style={{ fontSize: '13px', color: 'var(--warning)' }}>
                      Blocked: {task.blocked_reason}
                    </div>
                  )}

                  {task.result_summary && (
                    <div style={{ fontSize: '12px', color: 'var(--muted-foreground)' }}>
                      Summary: {task.result_summary}
                    </div>
                  )}

                  {selected && (task.description || (task.verification_cmd && !dossier?.howToTest) || onControlAction) && (
                    <div
                      style={{
                        display: 'flex',
                        flexWrap: 'wrap',
                        gap: '8px',
                        alignItems: 'center',
                        marginTop: '4px',
                        fontSize: '12px',
                        color: 'var(--muted-foreground)',
                      }}
                      onClick={(e) => e.stopPropagation()}
                    >
                      {task.description && <span>{task.description}</span>}
                      {task.verification_cmd && !dossier?.howToTest && (
                        <code class={styles.pathTag}>{task.verification_cmd}</code>
                      )}
                      {onControlAction && (
                        <select
                          class={styles.select}
                          aria-label={`Update status for ${task.task_id}`}
                          value={task.status}
                          disabled={busy || isReplayMode}
                          onChange={(e) => {
                            const status = e.currentTarget.value as TaskStatus;
                            if (status !== task.status) {
                              void onControlAction({
                                type: 'update_task',
                                task_id: task.task_id,
                                status,
                              });
                            }
                          }}
                        >
                          {TASK_STATUSES.map((st) => (
                            <option key={st} value={st}>
                              {st.replace('_', ' ')}
                            </option>
                          ))}
                        </select>
                      )}
                    </div>
                  )}

                  {selected && dossier && renderTaskDossier(dossier)}

                  {task.owned_paths.length > 0 && (
                    <div class={styles.taskPathList}>
                      {task.owned_paths.map((p) => {
                        const norm = p.trim().replace(/\\/g, '/');
                        const isOverlap = taskOverlaps?.has(norm) ?? false;
                        return (
                          <span
                            key={p}
                            class={`${styles.pathTag} ${isOverlap ? styles.pathTagOverlap : ''}`}
                            title={isOverlap ? `${p} (overlaps another active task)` : p}
                          >
                            {truncatePath(p, 30)}
                            {isOverlap ? ' !overlap' : ''}
                          </span>
                        );
                      })}
                    </div>
                  )}
                </div>

                <div class={styles.taskRowActions} onClick={(e) => e.stopPropagation()}>
                  {owner && (
                    <span style={{ display: 'inline-flex', alignItems: 'center', gap: '4px' }}>
                      <BeeAvatar name={owner.name} role={owner.role} state={owner.state} size={30} />
                      <button
                        type="button"
                        class={shared.mentionChip}
                        onClick={() => onFocusMemberOnGraph(owner.name)}
                        title="Focus owner on Graph"
                      >
                        @{owner.name}
                      </button>
                    </span>
                  )}
                  {reviewer && (
                    <button
                      type="button"
                      class={`${shared.badge} ${shared.monoBadge}`}
                      onClick={() => onFocusMemberOnGraph(reviewer.name)}
                      title="Focus reviewer on Graph"
                    >
                      Review &middot; @{reviewer.name}
                    </button>
                  )}
                  <span
                    class={`${shared.badge} ${shared.monoBadge}`}
                    style={
                      attemptWarn
                        ? {
                            color: 'var(--warning)',
                            background: 'var(--warning-surface)',
                            borderColor: 'color-mix(in srgb, var(--warning) 45%, transparent)',
                          }
                        : undefined
                    }
                    title="Attempt count / max attempts"
                  >
                    {task.attempt_count}/{task.max_attempts}
                  </span>
                  <button
                    type="button"
                    class={`${shared.btn} ${shared.btnSm}`}
                    onClick={() => onOpenBoardForTask(task.task_id)}
                  >
                    Board
                  </button>
                  {owner && (
                    <button
                      type="button"
                      class={`${shared.btn} ${shared.btnSm}`}
                      onClick={() => onFocusMemberOnGraph(owner.name)}
                    >
                      Graph
                    </button>
                  )}
                </div>
              </div>
            );
          })}
        </div>
      ) : viewMode === 'kanban' ? (
        <div class={styles.kanbanGrid}>
          {TASK_STATUSES.map((status) => {
            const colTasks = tasks
              .filter((t) => t.status === status)
              .sort((a, b) => a.task_id.localeCompare(b.task_id));
            return (
              <div key={status} class={styles.kanbanCol}>
                <div class={styles.kanbanHead}>
                  <span style={{ color: taskStatusColorVar(status) }}>
                    {status.replace('_', ' ')}
                  </span>
                  <span class={styles.tabCount}>{colTasks.length}</span>
                </div>
                {colTasks.map((task) => {
                  const owner = task.owner_member_id
                    ? memberById.get(task.owner_member_id)
                    : undefined;
                  const reviewer = task.reviewer_member_id
                    ? memberById.get(task.reviewer_member_id)
                    : undefined;
                  const dossier = taskDossiers.get(task.task_id);
                  return (
                    <div
                      key={task.task_id}
                      class={styles.kanbanCard}
                      onClick={() => onSelectTask(task.task_id)}
                      style={
                        task.task_id === selectedTaskId
                          ? { borderColor: 'var(--primary)' }
                          : undefined
                      }
                    >
                      <div style={{ display: 'flex', justifyContent: 'space-between', gap: '4px' }}>
                        <span class={styles.taskId}>{task.task_id}</span>
                        <span class={styles.taskId}>
                          {task.attempt_count}/{task.max_attempts}
                        </span>
                      </div>
                      <button type="button" class={styles.taskTitle} aria-pressed={task.task_id === selectedTaskId}>{task.title}</button>
                      {(dossier?.hasBeforeAfter || (dossier?.evidenceCount ?? 0) > 0 || dossier?.howToTest) && (
                        <div class={styles.pillRow}>{renderTaskPills(dossier)}</div>
                      )}
                      <div style={{ display: 'flex', flexWrap: 'wrap', gap: '4px', alignItems: 'center' }}>
                        {owner && (
                          <span style={{ display: 'inline-flex', alignItems: 'center', gap: '4px' }}>
                            <BeeAvatar name={owner.name} role={owner.role} state={owner.state} size={23} />
                            <button
                              type="button"
                              class={shared.mentionChip}
                              onClick={(e) => {
                                e.stopPropagation();
                                onFocusMemberOnGraph(owner.name);
                              }}
                            >
                              @{owner.name}
                            </button>
                          </span>
                        )}
                        {reviewer && (
                          <span class={styles.taskId}>Review &middot; @{reviewer.name}</span>
                        )}
                        <button
                          type="button"
                          class={`${shared.btn} ${shared.btnSm} ${shared.btnGhost}`}
                          style={{ marginLeft: 'auto' }}
                          onClick={(e) => {
                            e.stopPropagation();
                            onOpenBoardForTask(task.task_id);
                          }}
                        >
                          Board
                        </button>
                      </div>
                    </div>
                  );
                })}
              </div>
            );
          })}
        </div>
      ) : (
        dag && (
          <div style={{ display: 'flex', flexDirection: 'column', gap: '8px' }}>
            {dag.hasCycle && (
              <div class={`${shared.banner} ${shared.bannerError}`}>
                <span style={{ display: 'inline-flex', alignItems: 'center', gap: '6px' }}>
                  <AlertIcon size={14} />
                  Cycle detected involving: {dag.cycleTaskIds.join(', ')}
                </span>
              </div>
            )}
            <div class={styles.dagWrap}>
              <svg
                width={dag.width}
                height={dag.height}
                viewBox={`0 0 ${dag.width} ${dag.height}`}
                role="img"
                aria-label="Task dependency DAG"
              >
                <defs>
                  <marker
                    id="dag-arrow"
                    viewBox="0 0 10 10"
                    refX="9"
                    refY="5"
                    markerWidth="6"
                    markerHeight="6"
                    orient="auto-start-reverse"
                  >
                    <path d="M 0 1 L 10 5 L 0 9 z" fill="var(--muted-foreground)" />
                  </marker>
                  <marker
                    id="dag-arrow-cycle"
                    viewBox="0 0 10 10"
                    refX="9"
                    refY="5"
                    markerWidth="6"
                    markerHeight="6"
                    orient="auto-start-reverse"
                  >
                    <path d="M 0 1 L 10 5 L 0 9 z" fill="var(--destructive)" />
                  </marker>
                </defs>

                {dag.edges.map((edge) => {
                  const fromNode = dag.nodes.find((n) => n.taskId === edge.from);
                  const toNode = dag.nodes.find((n) => n.taskId === edge.to);
                  if (!fromNode || !toNode) return null;
                  const x1 = fromNode.x + DAG_NODE_WIDTH;
                  const y1 = fromNode.y + DAG_NODE_HEIGHT / 2;
                  const x2 = toNode.x;
                  const y2 = toNode.y + DAG_NODE_HEIGHT / 2;
                  const cx = (x1 + x2) / 2;
                  const active =
                    selectedTaskId &&
                    (edge.from === selectedTaskId || edge.to === selectedTaskId);
                  return (
                    <path
                      key={`${edge.from}->${edge.to}`}
                      d={`M ${x1} ${y1} C ${cx} ${y1}, ${cx} ${y2}, ${x2} ${y2}`}
                      fill="none"
                      stroke={
                        edge.inCycle
                          ? 'var(--destructive)'
                          : active
                            ? 'var(--primary)'
                            : 'var(--border)'
                      }
                      stroke-width={active || edge.inCycle ? 2.2 : 1.5}
                      marker-end={edge.inCycle ? 'url(#dag-arrow-cycle)' : 'url(#dag-arrow)'}
                    />
                  );
                })}

                {dag.nodes.map((node) => {
                  const color = taskStatusColorVar(node.task.status);
                  const isSel = node.taskId === selectedTaskId;
                  const dim = selectedTaskId && !selectedRelated.has(node.taskId);
                  const owner = node.task.owner_member_id
                    ? memberById.get(node.task.owner_member_id)
                    : undefined;
                  return (
                    <g
                      key={node.taskId}
                      role="button"
                      tabIndex={0}
                      aria-label={node.task.title}
                      aria-pressed={isSel}
                      onKeyDown={(event) => {
                        if (event.key === 'Enter' || event.key === ' ') {
                          event.preventDefault();
                          onSelectTask(isSel ? null : node.taskId);
                        }
                      }}
                      transform={`translate(${node.x}, ${node.y})`}
                      style={{ cursor: 'pointer', opacity: dim ? 0.35 : 1 }}
                      onClick={() => onSelectTask(isSel ? null : node.taskId)}
                    >
                      <rect
                        width={DAG_NODE_WIDTH}
                        height={DAG_NODE_HEIGHT}
                        rx="8"
                        fill={isSel ? 'var(--accent)' : 'var(--background)'}
                        stroke={node.inCycle ? 'var(--destructive)' : isSel ? 'var(--primary)' : 'var(--border)'}
                        stroke-width={isSel || node.inCycle ? 2 : 1.4}
                      />
                      <rect width="3" height={DAG_NODE_HEIGHT} rx="2" fill={color} />
                      <text
                        x="12"
                        y="18"
                        fill="var(--muted-foreground)"
                        font-size="11"
                        font-family="var(--font-mono)"
                      >
                        {node.taskId} · {node.task.attempt_count}/{node.task.max_attempts}
                      </text>
                      <text
                        x="12"
                        y="35"
                        fill="var(--foreground)"
                        font-size="12"
                        font-weight="600"
                      >
                        {node.task.title.length > 21
                          ? `${node.task.title.slice(0, 20)}…`
                          : node.task.title}
                      </text>
                      <text
                        x="12"
                        y="50"
                        fill="var(--muted-foreground)"
                        font-size="11"
                        font-family="var(--font-mono)"
                      >
                        {node.task.status}
                        {owner ? ` · @${owner.name}` : ''}
                      </text>
                    </g>
                  );
                })}
              </svg>
            </div>
          </div>
        )
      )}

      {/* Selected Task Evidence Dossier panel for Kanban & DAG */}
      {viewMode !== 'checklist' && selectedTask && selectedDossier && (
        <section class={styles.v2Section} aria-label="Selected task evidence dossier">
          <div class={styles.v2SectionHead}>
            <div class={styles.v2SectionTitle}>
              <span class={styles.taskId}>{selectedTask.task_id}</span>
              <span>{selectedTask.title}</span>
              <TaskStatusBadge status={selectedTask.status} />
            </div>
            <button
              type="button"
              class={shared.iconBtn}
              aria-label="Close dossier"
              onClick={() => onSelectTask(null)}
            >
              <X size={15} aria-hidden="true" />
            </button>
          </div>
          <div class={styles.selectedDossierBody}>
            {selectedTask.description && <p class={styles.dossierText}>{selectedTask.description}</p>}
            {renderTaskDossier(selectedDossier)}
          </div>
        </section>
      )}
      </div>

      {/* Screenshot Zoom Modal */}
      {zoomedArtifact && (
        <div
          class={shared.modalBackdrop}
          ref={zoomDialogRef}
          tabIndex={-1}
          role="dialog"
          aria-modal="true"
          aria-label={zoomedArtifact.title}
          onClick={(e) => {
            if (e.target === e.currentTarget) setZoomedArtifact(null);
          }}
        >
          <div class={styles.zoomDialog}>
            <div class={styles.zoomHeader}>
              <div style={{ minWidth: 0 }}>
                <div class={styles.zoomTitleRow}>
                  <h3 class={shared.modalTitle}>{zoomedArtifact.title}</h3>
                  {zoomedBadge && <span class={styles.evidencePill}>{zoomedBadge}</span>}
                </div>
                <div class={styles.taskId}>
                  {zoomedArtifact.task_id ? `${zoomedArtifact.task_id} · ` : ''}
                  {zoomedArtifact.event_seq !== null ? `event #${zoomedArtifact.event_seq} · ` : ''}
                  {formatRelativeTime(zoomedArtifact.created_at)}
                </div>
              </div>
              <button
                type="button"
                class={shared.iconBtn}
                aria-label="Close preview"
                onClick={() => setZoomedArtifact(null)}
              >
                <X size={16} aria-hidden="true" />
              </button>
            </div>
            <div class={styles.zoomImageWrap}>
              <img
                src={artifactUrlBuilder(zoomedArtifact.artifact_id)}
                alt={zoomedArtifact.title}
                class={styles.zoomImg}
              />
            </div>
            {zoomedArtifact.caption && (
              <p class={styles.zoomCaption}>{zoomedArtifact.caption}</p>
            )}
            {zoomedMeta?.howToTest && (
              <div class={styles.howToTestBox}>
                <strong>How to Test</strong>
                <code>{zoomedMeta.howToTest}</code>
              </div>
            )}
            <div class={styles.zoomFooter}>
              {screenshots.length > 1 && zoomedIndex >= 0 && (
                <div style={{ display: 'flex', gap: '6px', marginRight: 'auto' }}>
                  <button
                    type="button"
                    class={`${shared.btn} ${shared.btnSm}`}
                    onClick={() =>
                      setZoomedArtifact(
                        screenshots[(zoomedIndex - 1 + screenshots.length) % screenshots.length],
                      )
                    }
                  >
                    Prev
                  </button>
                  <span class={styles.taskId} style={{ alignSelf: 'center' }}>
                    {zoomedIndex + 1}/{screenshots.length}
                  </span>
                  <button
                    type="button"
                    class={`${shared.btn} ${shared.btnSm}`}
                    onClick={() =>
                      setZoomedArtifact(screenshots[(zoomedIndex + 1) % screenshots.length])
                    }
                  >
                    Next
                  </button>
                </div>
              )}
              <button
                type="button"
                class={shared.btn}
                onClick={() => setZoomedArtifact(null)}
              >
                Close
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
