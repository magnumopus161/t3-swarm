import { useEffect, useMemo, useRef, useState } from 'preact/hooks';
import {
  BookOpen,
  Check,
  Copy,
  Cpu,
  Database,
  Gauge,
  RefreshCw,
  Scale,
  Search,
  Sparkles,
} from 'lucide-preact';
import type { MemorySearchOptions, SkillCatalogPage, SkillSearchOptions } from '../../types/api';
import type {
  AgentLeaderboardEntry,
  Critique,
  MemoryEntry,
  MemoryTier,
  ProviderQuota,
  ResourcePressure,
  SkillCatalogEntry,
  Swarm,
  SwarmV2Bundle,
  SystemResources,
  Task,
} from '../../types/domain';
import { formatCompactTokens, formatRelativeTime, formatUsd } from '../../utils/format';
import { DeliveryPipeline } from './DeliveryPipeline';
import shared from '../../styles/app.module.css';
import styles from './Factory.module.css';

export interface FactoryTabProps {
  swarm: Swarm;
  bundle: SwarmV2Bundle | null;
  loading?: boolean;
  error?: string | null;
  tasks?: Task[];
  onOpenTask?: (id: string) => void;
  onOpenStageGates?: () => void;
  onRefresh?: () => void;
  onSearchMemory: (query: string, opts?: MemorySearchOptions) => Promise<MemoryEntry[]>;
  onSearchSkills: (query: string) => Promise<SkillCatalogEntry[]>;
  onSearchSkillsPage?: (query: string, opts?: SkillSearchOptions) => Promise<SkillCatalogPage>;
  onListQuotas: () => Promise<ProviderQuota[]>;
  onGetSystemResources?: () => Promise<SystemResources | null>;
  onGetLeaderboard?: (domain?: string) => Promise<AgentLeaderboardEntry[]>;
}

const MEMORY_TIERS: readonly MemoryTier[] = ['semantic', 'episodic', 'lesson', 'decision'];

function badgeTone(colorVar: string) {
  return {
    color: colorVar,
    background: `color-mix(in srgb, ${colorVar} 12%, transparent)`,
    borderColor: `color-mix(in srgb, ${colorVar} 34%, transparent)`,
  };
}

function severityColor(severity: string): string {
  switch (severity) {
    case 'blocker':
      return 'var(--destructive)';
    case 'major':
      return 'var(--warning)';
    case 'minor':
      return 'var(--info)';
    default:
      return 'var(--muted-foreground)';
  }
}

function stanceColor(stance: Critique['stance']): string {
  switch (stance) {
    case 'critique':
      return 'var(--warning)';
    case 'rebuttal':
      return 'var(--info)';
    case 'ruling':
      return 'var(--success)';
  }
}

function critiqueStatusColor(status: Critique['status']): string {
  switch (status) {
    case 'open':
      return 'var(--warning)';
    case 'resolved':
    case 'accepted':
      return 'var(--success)';
    case 'rebutted':
      return 'var(--info)';
    case 'overruled':
      return 'var(--muted-foreground)';
  }
}

function pressureColor(pressure: ResourcePressure): string {
  switch (pressure) {
    case 'low':
      return 'var(--success)';
    case 'normal':
      return 'var(--info)';
    case 'high':
      return 'var(--warning)';
    case 'critical':
      return 'var(--destructive)';
  }
}

function pressureGuidance(pressure: ResourcePressure): string {
  switch (pressure) {
    case 'low':
      return 'Headroom healthy';
    case 'normal':
      return 'Balanced load';
    case 'high':
      return 'Throttle heavy builds';
    case 'critical':
      return 'Critical reserve';
  }
}

function ramBarColor(usedPct: number): string {
  if (usedPct >= 90) return 'var(--destructive)';
  if (usedPct >= 80) return 'var(--warning)';
  if (usedPct >= 65) return 'var(--primary)';
  return 'var(--success)';
}

function formatRam(mb: number): string {
  if (!Number.isFinite(mb) || mb < 0) return '0 MB';
  if (mb >= 1024) return `${(mb / 1024).toFixed(1)} GB`;
  return `${Math.round(mb)} MB`;
}

function quotaStatusColor(status: ProviderQuota['status']): string {
  switch (status) {
    case 'available':
      return 'var(--success)';
    case 'degraded':
      return 'var(--warning)';
    case 'exhausted':
      return 'var(--destructive)';
  }
}

function resolveCooldownLabel(quota: ProviderQuota, nowMs: number): string {
  if (quota.status === 'available') return 'Ready';
  if (quota.status === 'degraded') return 'Degraded';
  if (!quota.reset_at) return 'Cooldown active';
  const ts = Date.parse(quota.reset_at);
  if (Number.isNaN(ts)) return 'Cooldown active';
  if (ts > nowMs) return 'Cooldown active';
  return 'Reset elapsed';
}

function resolveFallbackRoute(
  quota: ProviderQuota,
  policy: Record<string, unknown> | undefined,
): string | null {
  if (policy && typeof policy === 'object') {
    const entries = Object.values(policy);
    for (const entry of entries) {
      if (!Array.isArray(entry)) continue;
      const idx = entry.findIndex((item) => {
        if (!item || typeof item !== 'object') return false;
        const cand = item as { provider?: unknown; model?: unknown };
        return cand.provider === quota.provider && cand.model === quota.model;
      });
      if (idx >= 0 && idx + 1 < entry.length) {
        const next = entry[idx + 1] as { provider?: unknown; model?: unknown };
        if (typeof next?.provider === 'string' && typeof next?.model === 'string') {
          return `${next.provider}/${next.model}`;
        }
      }
    }
  }
  if (quota.scheduled_resume_task_id) {
    return `Resume task: ${quota.scheduled_resume_task_id}`;
  }
  return null;
}

function orderCritiques(critiques: readonly Critique[]): Array<{ item: Critique; depth: number }> {
  const byId = new Set(critiques.map((c) => c.critique_id));
  const childrenByParent = new Map<string, Critique[]>();
  const roots: Critique[] = [];
  for (const c of critiques) {
    if (c.parent_critique_id && byId.has(c.parent_critique_id)) {
      const list = childrenByParent.get(c.parent_critique_id) ?? [];
      list.push(c);
      childrenByParent.set(c.parent_critique_id, list);
    } else {
      roots.push(c);
    }
  }
  const ordered: Array<{ item: Critique; depth: number }> = [];
  const visit = (item: Critique, depth: number) => {
    ordered.push({ item, depth });
    for (const child of childrenByParent.get(item.critique_id) ?? []) {
      visit(child, depth + 1);
    }
  };
  for (const root of roots) visit(root, 0);
  return ordered;
}

export function FactoryTab({
  swarm,
  bundle,
  loading = false,
  error = null,
  tasks,
  onOpenTask,
  onOpenStageGates,
  onRefresh,
  onSearchMemory,
  onSearchSkills,
  onSearchSkillsPage,
  onListQuotas,
  onGetSystemResources,
  onGetLeaderboard,
}: FactoryTabProps) {
  const [memoryQuery, setMemoryQuery] = useState('');
  const [memoryTier, setMemoryTier] = useState<MemoryTier | ''>('');
  const [memories, setMemories] = useState<MemoryEntry[]>(bundle?.memories ?? []);
  const [memoryBusy, setMemoryBusy] = useState(false);

  const [skillQuery, setSkillQuery] = useState('');
  const [submittedSkillQuery, setSubmittedSkillQuery] = useState('');
  const [skills, setSkills] = useState<SkillCatalogEntry[]>([]);
  const [skillsNextOffset, setSkillsNextOffset] = useState<number | null>(null);
  const [skillsBusy, setSkillsBusy] = useState(false);

  const [liveQuotas, setLiveQuotas] = useState<ProviderQuota[]>(bundle?.quotas ?? []);
  const [quotasBusy, setQuotasBusy] = useState(false);

  const [resources, setResources] = useState<SystemResources | null>(null);
  const [resourcesBusy, setResourcesBusy] = useState(false);
  const [envCopied, setEnvCopied] = useState(false);
  const [leaderboard, setLeaderboard] = useState<AgentLeaderboardEntry[]>([]);
  const [leaderboardBusy, setLeaderboardBusy] = useState(false);
  const [leaderboardError, setLeaderboardError] = useState<string | null>(null);

  const memReqRef = useRef(0);
  const skillReqRef = useRef(0);
  const quotaReqRef = useRef(0);
  const resReqRef = useRef(0);
  const lbReqRef = useRef(0);

  const runMemorySearch = async (q: string, tier: MemoryTier | '') => {
    const reqId = ++memReqRef.current;
    setMemoryBusy(true);
    try {
      const results = await onSearchMemory(q, tier ? { tier } : undefined);
      if (memReqRef.current === reqId) setMemories(results);
    } catch {
      // Keep prior results if endpoint fails or is unavailable
    } finally {
      if (memReqRef.current === reqId) setMemoryBusy(false);
    }
  };

  const runSkillsSearch = async (q: string, appendOffset?: number) => {
    const reqId = ++skillReqRef.current;
    setSkillsBusy(true);
    try {
      if (onSearchSkillsPage) {
        const page = await onSearchSkillsPage(q, {
          limit: 50,
          ...(appendOffset !== undefined ? { offset: appendOffset } : {}),
        });
        if (skillReqRef.current !== reqId) return;
        if (appendOffset === undefined) {
          setSubmittedSkillQuery(q);
          setSkills(page.skills);
        } else {
          setSkills((prev) => {
            const seen = new Set(prev.map((s) => s.skill_id));
            const next = [...prev];
            for (const item of page.skills) {
              if (!seen.has(item.skill_id)) {
                seen.add(item.skill_id);
                next.push(item);
              }
            }
            return next;
          });
        }
        setSkillsNextOffset(page.next_offset);
      } else {
        const results = await onSearchSkills(q);
        if (skillReqRef.current !== reqId) return;
        setSubmittedSkillQuery(q);
        setSkills(results);
        setSkillsNextOffset(null);
      }
    } catch {
      // Keep prior results and submittedSkillQuery consistent if endpoint fails
    } finally {
      if (skillReqRef.current === reqId) setSkillsBusy(false);
    }
  };

  const runQuotaRefresh = async () => {
    const reqId = ++quotaReqRef.current;
    setQuotasBusy(true);
    try {
      const results = await onListQuotas();
      if (quotaReqRef.current === reqId) setLiveQuotas(results);
    } catch {
      // Fall back to bundle quotas
    } finally {
      if (quotaReqRef.current === reqId) setQuotasBusy(false);
    }
  };

  const runResourcesRefresh = async () => {
    const reqId = ++resReqRef.current;
    if (!onGetSystemResources) {
      setResources(null);
      setResourcesBusy(false);
      return;
    }
    setResourcesBusy(true);
    try {
      const next = await onGetSystemResources();
      if (resReqRef.current === reqId) setResources(next);
    } catch {
      // Show calm unavailable fallback when older daemon or offline
      if (resReqRef.current === reqId) setResources(null);
    } finally {
      if (resReqRef.current === reqId) setResourcesBusy(false);
    }
  };

  const runLeaderboardRefresh = async () => {
    if (!onGetLeaderboard) return;
    const reqId = ++lbReqRef.current;
    setLeaderboardBusy(true);
    setLeaderboardError(null);
    try {
      const rows = await onGetLeaderboard();
      if (lbReqRef.current === reqId) setLeaderboard(rows);
    } catch (err) {
      if (lbReqRef.current === reqId) {
        setLeaderboardError(err instanceof Error ? err.message : String(err));
      }
    } finally {
      if (lbReqRef.current === reqId) setLeaderboardBusy(false);
    }
  };

  useEffect(() => {
    setMemoryQuery('');
    setMemoryTier('');
    setMemories(bundle?.memories ?? []);
    setSkillQuery('');
    setSubmittedSkillQuery('');
    setSkills([]);
    setSkillsNextOffset(null);
    setLiveQuotas(bundle?.quotas ?? []);
    setResources(null);
    setLeaderboard([]);
    setLeaderboardError(null);
    void runMemorySearch('', '');
    void runSkillsSearch('');
    void runQuotaRefresh();
    void runResourcesRefresh();
    void runLeaderboardRefresh();
  }, [swarm.swarm_id, onGetSystemResources, onGetLeaderboard]);

  useEffect(() => {
    if (bundle?.memories && memories.length === 0) {
      setMemories(bundle.memories);
    }
    if (bundle?.quotas && bundle.quotas.length > 0 && liveQuotas.length === 0) {
      setLiveQuotas(bundle.quotas);
    }
  }, [bundle]);

  const telemetry = bundle?.telemetry ?? null;
  const critiques = bundle?.critiques ?? [];
  const orderedCritiques = useMemo(() => orderCritiques(critiques), [critiques]);
  const displayQuotas = liveQuotas.length > 0 ? liveQuotas : (bundle?.quotas ?? []);
  const nowMs = Date.now();

  const lowSwarmCache =
    Boolean(telemetry) &&
    telemetry!.cache_hit_pct < 40 &&
    telemetry!.input_tokens + telemetry!.cache_read_tokens > 0;

  const costPct =
    telemetry?.cost_budget_pct !== null && telemetry?.cost_budget_pct !== undefined
      ? Math.min(100, Math.max(0, Math.round(telemetry.cost_budget_pct)))
      : telemetry?.cost_budget_usd
        ? Math.min(100, Math.round((telemetry.total_cost_usd / telemetry.cost_budget_usd) * 100))
        : null;
  const tokenPct =
    telemetry?.token_budget_pct !== null && telemetry?.token_budget_pct !== undefined
      ? Math.min(100, Math.max(0, Math.round(telemetry.token_budget_pct)))
      : telemetry?.token_budget
        ? Math.min(100, Math.round((telemetry.total_tokens / telemetry.token_budget) * 100))
        : null;

  const mountedRef = useRef(true);
  const copyTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
      if (copyTimerRef.current !== null) clearTimeout(copyTimerRef.current);
    };
  }, []);

  const copyRecommendedEnv = () => {
    if (!resources) return;
    const { recommended_env: env } = resources;
    const text = [
      `CARGO_BUILD_JOBS=${String(env.CARGO_BUILD_JOBS)}`,
      `NODE_OPTIONS=${String(env.NODE_OPTIONS)}`,
      `RAYON_NUM_THREADS=${String(env.RAYON_NUM_THREADS)}`,
    ].join('\n');
    void navigator.clipboard?.writeText(text).then(() => {
      if (!mountedRef.current) return;
      setEnvCopied(true);
      if (copyTimerRef.current !== null) clearTimeout(copyTimerRef.current);
      copyTimerRef.current = setTimeout(() => {
        if (mountedRef.current) setEnvCopied(false);
        copyTimerRef.current = null;
      }, 1200);
    });
  };

  const ramPct = resources ? Math.min(100, Math.max(0, Math.round(resources.ram_used_pct))) : 0;

  return (
    <div class={styles.factory}>
      <div class={styles.topBar}>
        <h2 class={styles.topTitle}>
          <span>Software Factory</span>
          {swarm.pipeline_template && (
            <span class={`${shared.badge} ${shared.monoBadge}`}>{swarm.pipeline_template}</span>
          )}
        </h2>
        {onRefresh && (
          <button
            type="button"
            class={`${shared.btn} ${shared.btnSm}`}
            disabled={loading || quotasBusy || resourcesBusy || leaderboardBusy}
            onClick={() => {
              onRefresh();
              void runQuotaRefresh();
              void runResourcesRefresh();
              void runLeaderboardRefresh();
            }}
          >
            <RefreshCw size={12} aria-hidden="true" />
            {loading ? 'Refreshing…' : 'Refresh'}
          </button>
        )}
      </div>

      {error && (
        <div class={`${shared.banner} ${shared.bannerError}`} role="alert">
          <span>{error}</span>
        </div>
      )}

      {!bundle && !loading && !error && (
        <div class={shared.emptyState}>
          <div class={shared.emptyTitle}>Factory v2 data unavailable</div>
          <div>
            Connect to a v2.0 daemon to view telemetry, adversarial critiques, persistent memory,
            and quota failover state.
          </div>
        </div>
      )}

      {/* 1. Telemetry & Budget */}
      <DeliveryPipeline
        bundle={bundle}
        loading={loading}
        error={error}
        tasks={tasks}
        onOpenTask={onOpenTask}
        onOpenStageGates={onOpenStageGates}
      />

      <h3 class={styles.operationsTitle}>Operations</h3>
      <section class={styles.section} aria-label="Telemetry and budget">
        <div class={styles.sectionHead}>
          <h3 class={styles.sectionTitle}>
            <Gauge size={14} aria-hidden="true" />
            <span>Telemetry &amp; Budget</span>
          </h3>
          {telemetry && (
            <span class={styles.kpiSub}>
              {telemetry.turns} turn{telemetry.turns === 1 ? '' : 's'}
            </span>
          )}
        </div>
        <div class={styles.sectionBody}>
          {!telemetry ? (
            <div class={styles.mutedNote}>No telemetry recorded yet.</div>
          ) : (
            <>
              <div class={styles.kpiGrid}>
                <div class={styles.kpiCard}>
                  <span class={styles.kpiLabel}>Total Cost</span>
                  <span class={styles.kpiValue}>{formatUsd(telemetry.total_cost_usd)}</span>
                  <span class={styles.kpiSub}>
                    {telemetry.cost_budget_usd !== null
                      ? `budget ${formatUsd(telemetry.cost_budget_usd)}`
                      : 'no cost cap'}
                  </span>
                </div>
                <div class={`${styles.kpiCard} ${lowSwarmCache ? styles.kpiCardWarn : ''}`}>
                  <span class={styles.kpiLabel}>Cache Hit Rate</span>
                  <span class={`${styles.kpiValue} ${lowSwarmCache ? styles.warnText : ''}`}>
                    {Math.round(telemetry.cache_hit_pct)}%
                  </span>
                  <span class={styles.kpiSub}>
                    {lowSwarmCache ? 'below 40% target' : 'prompt cache'}
                  </span>
                </div>
                <div class={styles.kpiCard}>
                  <span class={styles.kpiLabel}>Total Tokens</span>
                  <span class={styles.kpiValue}>{formatCompactTokens(telemetry.total_tokens)}</span>
                  <span class={styles.kpiSub}>
                    in {formatCompactTokens(telemetry.input_tokens)} · out{' '}
                    {formatCompactTokens(telemetry.output_tokens)} · cache{' '}
                    {formatCompactTokens(telemetry.cache_read_tokens)}
                  </span>
                </div>
                <div class={styles.kpiCard}>
                  <span class={styles.kpiLabel}>Turns</span>
                  <span class={styles.kpiValue}>{telemetry.turns}</span>
                  <span class={styles.kpiSub}>
                    {telemetry.by_member.length} tracked member
                    {telemetry.by_member.length === 1 ? '' : 's'}
                  </span>
                </div>
              </div>

              {(costPct !== null || tokenPct !== null) && (
                <div class={styles.budgetGrid}>
                  {costPct !== null && telemetry.cost_budget_usd !== null && (
                    <div class={styles.budgetCard}>
                      <div class={styles.budgetHead}>
                        <span>Cost Budget</span>
                        <span class={styles.kpiSub}>
                          {formatUsd(telemetry.total_cost_usd)} /{' '}
                          {formatUsd(telemetry.cost_budget_usd)} ({costPct}%)
                        </span>
                      </div>
                      <div
                        class={styles.progressTrack}
                        role="progressbar"
                        aria-label="Cost budget"
                        aria-valuemin={0}
                        aria-valuemax={100}
                        aria-valuenow={costPct}
                      >
                        <div
                          style={{
                            width: `${costPct}%`,
                            background:
                              costPct >= 90
                                ? 'var(--destructive)'
                                : costPct >= 75
                                  ? 'var(--warning)'
                                  : 'var(--primary)',
                          }}
                        />
                      </div>
                    </div>
                  )}
                  {tokenPct !== null && telemetry.token_budget !== null && (
                    <div class={styles.budgetCard}>
                      <div class={styles.budgetHead}>
                        <span>Token Budget</span>
                        <span class={styles.kpiSub}>
                          {formatCompactTokens(telemetry.total_tokens)} /{' '}
                          {formatCompactTokens(telemetry.token_budget)} ({tokenPct}%)
                        </span>
                      </div>
                      <div
                        class={styles.progressTrack}
                        role="progressbar"
                        aria-label="Token budget"
                        aria-valuemin={0}
                        aria-valuemax={100}
                        aria-valuenow={tokenPct}
                      >
                        <div
                          style={{
                            width: `${tokenPct}%`,
                            background:
                              tokenPct >= 90
                                ? 'var(--destructive)'
                                : tokenPct >= 75
                                  ? 'var(--warning)'
                                  : 'var(--success)',
                          }}
                        />
                      </div>
                    </div>
                  )}
                </div>
              )}

              {telemetry.by_member.length > 0 && (
                <div class={styles.tableWrap}>
                  <table class={styles.table} aria-label="Per-member telemetry breakdown">
                    <thead>
                      <tr>
                        <th>Member</th>
                        <th>Model</th>
                        <th class={styles.numCell}>Turns</th>
                        <th class={styles.numCell}>Input</th>
                        <th class={styles.numCell}>Cache Read</th>
                        <th class={styles.numCell}>Output</th>
                        <th class={styles.numCell}>Cache %</th>
                        <th class={styles.numCell}>Cost</th>
                      </tr>
                    </thead>
                    <tbody>
                      {telemetry.by_member.map((row) => {
                        const rowLowCache =
                          row.cache_hit_pct < 40 && row.input_tokens + row.cache_read_tokens > 0;
                        const modelLabel =
                          row.provider && row.model
                            ? `${row.provider}/${row.model}`
                            : (row.model ?? row.provider ?? '—');
                        return (
                          <tr key={row.member_id ?? row.member_name}>
                            <td class={styles.tableMemberCell}>@{row.member_name}</td>
                            <td class={styles.tableModelCell} title={modelLabel}>
                              {modelLabel}
                            </td>
                            <td class={styles.numCell}>{row.turns}</td>
                            <td class={styles.numCell}>{formatCompactTokens(row.input_tokens)}</td>
                            <td class={styles.numCell}>
                              {formatCompactTokens(row.cache_read_tokens)}
                            </td>
                            <td class={styles.numCell}>{formatCompactTokens(row.output_tokens)}</td>
                            <td class={`${styles.numCell} ${rowLowCache ? styles.warnText : ''}`}>
                              {Math.round(row.cache_hit_pct)}%
                            </td>
                            <td class={`${styles.numCell} ${styles.costCell}`}>
                              {formatUsd(row.cost_usd)}
                            </td>
                          </tr>
                        );
                      })}
                    </tbody>
                  </table>
                </div>
              )}

              {telemetry.optimization_hints.length > 0 && (
                <div class={styles.hintList} aria-label="Optimization hints">
                  {telemetry.optimization_hints.map((hint, idx) => (
                    <div key={`${hint.code}-${idx}`} class={styles.hintRow}>
                      <Sparkles size={13} aria-hidden="true" style={{ color: 'var(--warning)' }} />
                      <span class={`${shared.badge} ${shared.monoBadge}`}>{hint.code}</span>
                      <span class={shared.badge} style={badgeTone(severityColor(hint.severity))}>
                        {hint.severity}
                      </span>
                      {hint.target_member && (
                        <span class={shared.mentionChip}>@{hint.target_member}</span>
                      )}
                      <span>{hint.message}</span>
                    </div>
                  ))}
                </div>
              )}
            </>
          )}
        </div>
      </section>

      {/* 2. Host Resources & Concurrency */}
      <section class={styles.section} aria-label="Host resources and concurrency">
        <div class={styles.sectionHead}>
          <h3 class={styles.sectionTitle}>
            <Cpu size={14} aria-hidden="true" />
            <span>Host Resources &amp; Concurrency</span>
          </h3>
          {resources && (
            <div class={styles.sectionHeadMeta}>
              <span
                class={shared.badge}
                style={badgeTone(pressureColor(resources.pressure))}
                data-pressure={resources.pressure}
              >
                <span class={styles.pressureDot} aria-hidden="true" />
                {resources.pressure} pressure
              </span>
              <span class={styles.kpiSub}>
                {resources.physical_cpus}c / {resources.logical_cpus}t
              </span>
            </div>
          )}
        </div>
        <div class={styles.sectionBody}>
          {!resources ? (
            <div class={styles.mutedNote}>
              {resourcesBusy
                ? 'Loading host resource telemetry…'
                : 'Host resource telemetry unavailable (requires a daemon exposing /api/v1/system/resources).'}
            </div>
          ) : (
            <>
              <div class={styles.resourceMeterGrid}>
                <div class={styles.resourceTile}>
                  <div class={styles.resourceTileHead}>
                    <span class={styles.kpiLabel}>Memory</span>
                    <span class={styles.kpiSub}>{ramPct}% used</span>
                  </div>
                  <div
                    class={styles.resourceValue}
                    title={`${resources.available_ram_mb} MB free of ${resources.total_ram_mb} MB`}
                  >
                    {formatRam(resources.available_ram_mb)} free of{' '}
                    {formatRam(resources.total_ram_mb)}
                  </div>
                  <div
                    class={styles.progressTrack}
                    role="progressbar"
                    aria-label="Host memory usage"
                    aria-valuemin={0}
                    aria-valuemax={100}
                    aria-valuenow={ramPct}
                  >
                    <div
                      style={{
                        width: `${ramPct}%`,
                        background: ramBarColor(resources.ram_used_pct),
                      }}
                    />
                  </div>
                </div>

                <div class={styles.resourceTile}>
                  <div class={styles.resourceTileHead}>
                    <span class={styles.kpiLabel}>CPU &amp; Load</span>
                    <span class={styles.kpiSub}>
                      1m load:{' '}
                      {resources.load_avg_1m !== null ? resources.load_avg_1m.toFixed(2) : 'n/a'}
                    </span>
                  </div>
                  <div class={styles.resourceValue}>
                    {resources.physical_cpus} physical / {resources.logical_cpus} logical cores
                  </div>
                  <span class={styles.kpiSub}>{pressureGuidance(resources.pressure)}</span>
                </div>
              </div>

              <div class={styles.slotGrid} aria-label="Recommended concurrency slots">
                <div class={styles.slotCard}>
                  <span class={styles.kpiLabel}>Light I/O</span>
                  <span class={styles.slotValue}>{resources.recommended_slots.light_io}</span>
                  <span class={styles.slotSub}>research / docs</span>
                </div>
                <div class={styles.slotCard}>
                  <span class={styles.kpiLabel}>Medium Dev</span>
                  <span class={styles.slotValue}>{resources.recommended_slots.medium_dev}</span>
                  <span class={styles.slotSub}>edit / lint / test</span>
                </div>
                <div class={styles.slotCard}>
                  <span class={styles.kpiLabel}>Heavy Build</span>
                  <span class={styles.slotValue}>{resources.recommended_slots.heavy_build}</span>
                  <span class={styles.slotSub}>cargo / vite</span>
                </div>
                <div class={styles.slotCard}>
                  <span class={styles.kpiLabel}>LTO Release</span>
                  <span class={styles.slotValue}>
                    {resources.recommended_slots.heavy_lto_release}
                  </span>
                  <span class={styles.slotSub}>exclusive</span>
                </div>
                <div class={`${styles.slotCard} ${styles.slotCardTotal}`}>
                  <span class={styles.kpiLabel}>Max Total</span>
                  <span class={styles.slotValue}>
                    {resources.recommended_slots.max_total_agents}
                  </span>
                  <span class={styles.slotSub}>concurrent cap</span>
                </div>
              </div>

              <div class={styles.envStrip} aria-label="Recommended environment variables">
                <div class={styles.envChipList}>
                  <code class={styles.envChip}>
                    CARGO_BUILD_JOBS={String(resources.recommended_env.CARGO_BUILD_JOBS)}
                  </code>
                  <code class={styles.envChip}>
                    NODE_OPTIONS={String(resources.recommended_env.NODE_OPTIONS)}
                  </code>
                  <code class={styles.envChip}>
                    RAYON_NUM_THREADS={String(resources.recommended_env.RAYON_NUM_THREADS)}
                  </code>
                </div>
                <button
                  type="button"
                  class={`${shared.btn} ${shared.btnSm} ${shared.btnGhost}`}
                  onClick={copyRecommendedEnv}
                >
                  {envCopied ? <Check size={12} aria-hidden="true" /> : <Copy size={12} aria-hidden="true" />}
                  {envCopied ? 'Copied' : 'Copy env'}
                </button>
              </div>
            </>
          )}
        </div>
      </section>

      {/* 3. Debate & Critiques */}
      <section class={styles.section} aria-label="Debate and critiques">
        <div class={styles.sectionHead}>
          <h3 class={styles.sectionTitle}>
            <Scale size={14} aria-hidden="true" />
            <span>Debate &amp; Critiques</span>
          </h3>
          <span class={styles.kpiSub}>
            {critiques.filter((c) => c.stance === 'critique' && c.status === 'open').length} open /{' '}
            {critiques.length} total
          </span>
        </div>
        <div class={styles.sectionBody}>
          {orderedCritiques.length === 0 ? (
            <div class={styles.mutedNote}>No adversarial critiques recorded yet.</div>
          ) : (
            <div class={styles.critiqueList}>
              {orderedCritiques.map(({ item, depth }) => {
                const visualDepth = Math.min(depth, 3);
                const stanceClass =
                  item.stance === 'rebuttal'
                    ? styles.critiqueRebuttal
                    : item.stance === 'ruling'
                      ? styles.critiqueRuling
                      : item.status === 'open'
                        ? styles.critiqueCritiqueOpen
                        : '';
                return (
                  <article
                    key={item.critique_id}
                    class={`${styles.critiqueCard} ${stanceClass}`}
                    data-critique-depth={visualDepth}
                    style={
                      visualDepth > 0
                        ? ({ '--critique-depth': String(visualDepth) } as Record<string, string>)
                        : undefined
                    }
                  >
                    <div class={styles.critiqueHead}>
                      <span class={shared.badge} style={badgeTone(stanceColor(item.stance))}>
                        {item.stance}
                      </span>
                      <span class={shared.badge} style={badgeTone(severityColor(item.severity))}>
                        {item.severity}
                      </span>
                      <span class={shared.badge} style={badgeTone(critiqueStatusColor(item.status))}>
                        {item.status}
                      </span>
                      <span class={styles.kpiSub}>R{item.round}</span>
                      {item.author_name && (
                        <span class={shared.mentionChip}>@{item.author_name}</span>
                      )}
                      {item.target_name && (
                        <>
                          <span class={styles.kpiSub}>&rarr;</span>
                          <span class={shared.mentionChip}>@{item.target_name}</span>
                        </>
                      )}
                    </div>
                    <div class={styles.critiqueEvidenceRow}>
                      <span class={styles.evidenceChip} title="Evidence reference">
                        {item.evidence_ref}
                      </span>
                    </div>
                    <p class={styles.critiqueClaim}>{item.claim}</p>
                    {item.repro_or_fix && (
                      <div class={styles.critiqueFix}>Suggested fix: {item.repro_or_fix}</div>
                    )}
                  </article>
                );
              })}
            </div>
          )}
        </div>
      </section>

      {/* 4. Memory & Skills */}
      <section class={styles.section} aria-label="Memory and skills">
        <div class={styles.sectionHead}>
          <h3 class={styles.sectionTitle}>
            <Database size={14} aria-hidden="true" />
            <span>Memory &amp; Skills</span>
          </h3>
          <span class={styles.kpiSub}>
            {memories.length} memories · {skills.length} skills
          </span>
        </div>
        <div class={styles.sectionBody}>
          <div class={styles.dualGrid}>
            <div class={styles.subPanel}>
              <div class={styles.subHead}>
                <span>Persistent Memory (FTS5)</span>
                <span class={styles.kpiSub}>{memories.length}</span>
              </div>
              <form
                class={styles.searchForm}
                onSubmit={(e) => {
                  e.preventDefault();
                  void runMemorySearch(memoryQuery, memoryTier);
                }}
              >
                <input
                  type="text"
                  class={`${shared.input} ${styles.searchField}`}
                  aria-label="Search memory"
                  placeholder="Search lessons, decisions…"
                  value={memoryQuery}
                  onInput={(e) => setMemoryQuery((e.target as HTMLInputElement).value)}
                />
                <select
                  class={`${shared.select} ${styles.searchSelect}`}
                  aria-label="Filter memory tier"
                  value={memoryTier}
                  onChange={(e) => {
                    const next = (e.target as HTMLSelectElement).value as MemoryTier | '';
                    setMemoryTier(next);
                    void runMemorySearch(memoryQuery, next);
                  }}
                >
                  <option value="">All tiers</option>
                  {MEMORY_TIERS.map((tier) => (
                    <option key={tier} value={tier}>
                      {tier}
                    </option>
                  ))}
                </select>
                <button
                  type="submit"
                  class={`${shared.btn} ${shared.btnPrimary} ${styles.searchBtn}`}
                  disabled={memoryBusy}
                >
                  <Search size={12} aria-hidden="true" />
                  Search
                </button>
              </form>
              <div class={styles.itemList}>
                {memories.length === 0 ? (
                  <div class={styles.mutedNote}>
                    {memoryBusy ? 'Searching memory…' : 'No matching memory entries.'}
                  </div>
                ) : (
                  memories.map((mem) => (
                    <div key={mem.memory_id} class={styles.itemCard}>
                      <div class={styles.itemTitle}>{mem.title}</div>
                      <div class={styles.itemMeta}>
                        <span class={shared.badge} style={badgeTone('var(--primary)')}>
                          {mem.tier}
                        </span>
                        <span class={`${shared.badge} ${shared.monoBadge}`}>{mem.repo_scope}</span>
                        <span>{Math.round(mem.confidence * 100)}% conf</span>
                        <span>{mem.hit_count} hits</span>
                        {mem.stale && (
                          <span class={shared.badge} style={badgeTone('var(--warning)')}>
                            stale
                          </span>
                        )}
                      </div>
                      <p class={styles.itemContent}>{mem.content}</p>
                      {mem.tags.length > 0 && (
                        <div class={styles.tagRow}>
                          {mem.tags.map((tag) => (
                            <span key={tag} class={shared.pathTag}>
                              #{tag}
                            </span>
                          ))}
                        </div>
                      )}
                    </div>
                  ))
                )}
              </div>
            </div>

            <div class={styles.subPanel}>
              <div class={styles.subHead}>
                <span style={{ display: 'inline-flex', alignItems: 'center', gap: '5px' }}>
                  <BookOpen size={13} aria-hidden="true" />
                  Skills Catalog
                </span>
                <span class={styles.kpiSub}>
                  {skills.length}
                  {skillsNextOffset !== null && ' shown · more available'}
                </span>
              </div>
              <form
                class={styles.searchForm}
                onSubmit={(e) => {
                  e.preventDefault();
                  if (skillsBusy) return;
                  void runSkillsSearch(skillQuery);
                }}
              >
                <input
                  type="text"
                  class={`${shared.input} ${styles.searchField}`}
                  aria-label="Search skills"
                  placeholder="Search profiles, domains, tags…"
                  value={skillQuery}
                  onInput={(e) => setSkillQuery((e.target as HTMLInputElement).value)}
                />
                <button
                  type="submit"
                  class={`${shared.btn} ${shared.btnPrimary} ${styles.searchBtn}`}
                  disabled={skillsBusy}
                >
                  <Search size={12} aria-hidden="true" />
                  Search
                </button>
              </form>
              <div class={styles.itemList}>
                {skills.length === 0 ? (
                  <div class={styles.mutedNote}>
                    {skillsBusy ? 'Searching skills…' : 'No matching skills found.'}
                  </div>
                ) : (
                  skills.map((skill) => (
                    <div key={skill.skill_id} class={styles.itemCard}>
                      <div class={styles.itemTitle}>{skill.title}</div>
                      <div class={styles.itemMeta}>
                        <span class={shared.badge} style={badgeTone('var(--info)')}>
                          {skill.domain}
                        </span>
                        <span class={`${shared.badge} ${shared.monoBadge}`}>
                          {skill.source_type}
                        </span>
                        {skill.recommended_role && <span>role: {skill.recommended_role}</span>}
                        {skill.recommended_model_tier && (
                          <span>tier: {skill.recommended_model_tier}</span>
                        )}
                      </div>
                      {skill.tags.length > 0 && (
                        <div class={styles.tagRow}>
                          {skill.tags.map((tag) => (
                            <span key={tag} class={shared.pathTag}>
                              {tag}
                            </span>
                          ))}
                        </div>
                      )}
                    </div>
                  ))
                )}
                {skillsNextOffset !== null && (
                  <button
                    type="button"
                    class={`${shared.btn} ${shared.btnSm}`}
                    disabled={skillsBusy}
                    onClick={() => void runSkillsSearch(submittedSkillQuery, skillsNextOffset)}
                  >
                    {skillsBusy ? 'Loading…' : 'Load more'}
                  </button>
                )}
              </div>
            </div>
          </div>
        </div>
      </section>

      {/* 5. Agent Scoring & Calibration */}
      {onGetLeaderboard && (
        <section class={styles.section} aria-label="Agent scoring leaderboard">
          <div class={styles.sectionHead}>
            <h3 class={styles.sectionTitle}>
              <Sparkles size={14} aria-hidden="true" />
              <span>Agent Leaderboard</span>
            </h3>
            <span class={styles.kpiSub}>
              Global across swarms · {leaderboard.length} rated · μ - 2σ
            </span>
          </div>
          <div class={styles.sectionBody}>
            {leaderboardError ? (
              <div class={styles.mutedNote} role="alert">
                Leaderboard unavailable: {leaderboardError}
              </div>
            ) : leaderboardBusy && leaderboard.length === 0 ? (
              <div class={styles.mutedNote}>Loading agent leaderboard…</div>
            ) : leaderboard.length === 0 ? (
              <div class={styles.mutedNote}>No verified score events recorded yet.</div>
            ) : (
              <div class={styles.quotaGrid}>
                {leaderboard.map((row) => (
                  <article key={`${row.agent_key}:${row.domain}:${row.model_family}`} class={styles.itemCard}>
                    <div class={styles.itemTitle}>
                      {row.agent_key} · {row.conservative_score.toFixed(0)}
                    </div>
                    <div class={styles.itemMeta}>
                      <span class={shared.badge} style={badgeTone('var(--info)')}>{row.domain}</span>
                      <span class={`${shared.badge} ${shared.monoBadge}`}>{row.model_family}</span>
                      <span>μ {row.mu.toFixed(0)} ± {row.sigma.toFixed(0)}</span>
                      <span>n={row.sample_count}</span>
                      {row.mean_brier !== null && <span>Brier {row.mean_brier.toFixed(3)}</span>}
                      {row.expected_sensitivity !== null && <span>Sens {(row.expected_sensitivity * 100).toFixed(0)}%</span>}
                      {row.expected_specificity !== null && <span>Spec {(row.expected_specificity * 100).toFixed(0)}%</span>}
                    </div>
                  </article>
                ))}
              </div>
            )}
          </div>
        </section>
      )}

      {/* 6. Quotas & Failover */}
      <section class={styles.section} aria-label="Quotas and failover">
        <div class={styles.sectionHead}>
          <h3 class={styles.sectionTitle}>
            <span>Quotas &amp; Failover</span>
          </h3>
          <span class={styles.kpiSub}>{displayQuotas.length} providers</span>
        </div>
        <div class={styles.sectionBody}>
          {displayQuotas.length === 0 ? (
            <div class={styles.mutedNote}>No provider quota records reported yet.</div>
          ) : (
            <div class={styles.quotaGrid}>
              {displayQuotas.map((quota) => {
                const statusTone = quotaStatusColor(quota.status);
                const cooldown = resolveCooldownLabel(quota, nowMs);
                const fallback = resolveFallbackRoute(quota, swarm.quota_policy);
                return (
                  <article
                    key={`${quota.provider}:${quota.model}`}
                    class={`${styles.quotaCard} ${
                      quota.status === 'exhausted'
                        ? styles.quotaCardExhausted
                        : quota.status === 'degraded'
                          ? styles.quotaCardDegraded
                          : ''
                    }`}
                  >
                    <div class={styles.quotaHead}>
                      <div class={styles.quotaTitle}>
                        {quota.provider}/{quota.model}
                      </div>
                      <div class={styles.itemMeta}>
                        <span class={shared.badge} style={badgeTone(statusTone)}>
                          {quota.status}
                        </span>
                        <span class={`${shared.badge} ${shared.monoBadge}`}>{cooldown}</span>
                      </div>
                    </div>
                    <dl class={styles.quotaDetailGrid}>
                      <dt>Reset</dt>
                      <dd>
                        {quota.reset_at
                          ? `${quota.reset_at} (${formatRelativeTime(quota.reset_at, nowMs)})`
                          : 'n/a'}
                      </dd>
                      <dt>Fallback</dt>
                      <dd>{fallback ?? 'none configured'}</dd>
                      {quota.reason && (
                        <>
                          <dt>Reason</dt>
                          <dd>{quota.reason}</dd>
                        </>
                      )}
                    </dl>
                  </article>
                );
              })}
            </div>
          )}
        </div>
      </section>
    </div>
  );
}
