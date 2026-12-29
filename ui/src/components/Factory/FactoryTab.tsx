import { useEffect, useMemo, useState } from 'preact/hooks';
import { BookOpen, Database, Gauge, RefreshCw, Scale, Search, Sparkles } from 'lucide-preact';
import type { MemorySearchOptions } from '../../types/api';
import type {
  Critique,
  MemoryEntry,
  MemoryTier,
  ProviderQuota,
  SkillCatalogEntry,
  Swarm,
  SwarmV2Bundle,
} from '../../types/domain';
import { formatCompactTokens, formatRelativeTime, formatUsd } from '../../utils/format';
import shared from '../../styles/app.module.css';
import styles from './Factory.module.css';

export interface FactoryTabProps {
  swarm: Swarm;
  bundle: SwarmV2Bundle | null;
  loading?: boolean;
  error?: string | null;
  onRefresh?: () => void;
  onSearchMemory: (query: string, opts?: MemorySearchOptions) => Promise<MemoryEntry[]>;
  onSearchSkills: (query: string) => Promise<SkillCatalogEntry[]>;
  onListQuotas: () => Promise<ProviderQuota[]>;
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

function orderCritiques(critiques: readonly Critique[]): Array<{ item: Critique; isChild: boolean }> {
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
  const ordered: Array<{ item: Critique; isChild: boolean }> = [];
  const visit = (item: Critique, isChild: boolean) => {
    ordered.push({ item, isChild });
    for (const child of childrenByParent.get(item.critique_id) ?? []) {
      visit(child, true);
    }
  };
  for (const root of roots) visit(root, false);
  return ordered;
}

export function FactoryTab({
  swarm,
  bundle,
  loading = false,
  error = null,
  onRefresh,
  onSearchMemory,
  onSearchSkills,
  onListQuotas,
}: FactoryTabProps) {
  const [memoryQuery, setMemoryQuery] = useState('');
  const [memoryTier, setMemoryTier] = useState<MemoryTier | ''>('');
  const [memories, setMemories] = useState<MemoryEntry[]>(bundle?.memories ?? []);
  const [memoryBusy, setMemoryBusy] = useState(false);

  const [skillQuery, setSkillQuery] = useState('');
  const [skills, setSkills] = useState<SkillCatalogEntry[]>([]);
  const [skillsBusy, setSkillsBusy] = useState(false);

  const [liveQuotas, setLiveQuotas] = useState<ProviderQuota[]>(bundle?.quotas ?? []);
  const [quotasBusy, setQuotasBusy] = useState(false);

  const runMemorySearch = async (q: string, tier: MemoryTier | '') => {
    setMemoryBusy(true);
    try {
      const results = await onSearchMemory(q, tier ? { tier } : undefined);
      setMemories(results);
    } catch {
      // Keep prior results if endpoint fails or is unavailable
    } finally {
      setMemoryBusy(false);
    }
  };

  const runSkillsSearch = async (q: string) => {
    setSkillsBusy(true);
    try {
      const results = await onSearchSkills(q);
      setSkills(results);
    } catch {
      // Keep prior results if endpoint fails or is unavailable
    } finally {
      setSkillsBusy(false);
    }
  };

  const runQuotaRefresh = async () => {
    setQuotasBusy(true);
    try {
      const results = await onListQuotas();
      setLiveQuotas(results);
    } catch {
      // Fall back to bundle quotas
    } finally {
      setQuotasBusy(false);
    }
  };

  useEffect(() => {
    void runMemorySearch('', '');
    void runSkillsSearch('');
    void runQuotaRefresh();
  }, [swarm.swarm_id]);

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

  return (
    <div class={styles.factory}>
      <div class={styles.topBar}>
        <h2 class={styles.topTitle}>
          <span>Factory Control</span>
          {swarm.pipeline_template && (
            <span class={`${shared.badge} ${shared.monoBadge}`}>{swarm.pipeline_template}</span>
          )}
        </h2>
        {onRefresh && (
          <button
            type="button"
            class={`${shared.btn} ${shared.btnSm}`}
            disabled={loading || quotasBusy}
            onClick={() => {
              onRefresh();
              void runQuotaRefresh();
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
                        return (
                          <tr key={row.member_id ?? row.member_name}>
                            <td style={{ fontWeight: 600 }}>@{row.member_name}</td>
                            <td class={styles.kpiSub}>
                              {row.provider && row.model
                                ? `${row.provider}/${row.model}`
                                : (row.model ?? row.provider ?? '—')}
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
                            <td class={styles.numCell}>{formatUsd(row.cost_usd)}</td>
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

      {/* 2. Debate & Critiques */}
      <section class={styles.section} aria-label="Debate and critiques">
        <div class={styles.sectionHead}>
          <h3 class={styles.sectionTitle}>
            <Scale size={14} aria-hidden="true" />
            <span>Debate &amp; Critiques</span>
          </h3>
          <span class={styles.kpiSub}>
            {critiques.filter((c) => c.stance === 'critique' && c.status === 'open').length} open / {critiques.length} total
          </span>
        </div>
        <div class={styles.sectionBody}>
          {orderedCritiques.length === 0 ? (
            <div class={styles.mutedNote}>No adversarial critiques recorded yet.</div>
          ) : (
            <div class={styles.critiqueList}>
              {orderedCritiques.map(({ item, isChild }) => (
                <article
                  key={item.critique_id}
                  class={`${styles.critiqueCard} ${isChild ? styles.critiqueChild : ''}`}
                >
                  <div class={styles.critiqueHead}>
                    <span class={shared.badge} style={badgeTone('var(--info)')}>
                      {item.stance}
                    </span>
                    <span class={shared.badge} style={badgeTone(severityColor(item.severity))}>
                      {item.severity}
                    </span>
                    <span class={shared.badge}>{item.status}</span>
                    <span class={styles.kpiSub}>R{item.round}</span>
                    {item.author_name && <span class={shared.mentionChip}>@{item.author_name}</span>}
                    {item.target_name && (
                      <>
                        <span class={styles.kpiSub}>&rarr;</span>
                        <span class={shared.mentionChip}>@{item.target_name}</span>
                      </>
                    )}
                    <span class={styles.evidenceChip} title="Evidence reference">
                      {item.evidence_ref}
                    </span>
                  </div>
                  <p class={styles.critiqueClaim}>{item.claim}</p>
                  {item.repro_or_fix && (
                    <div class={styles.critiqueFix}>Suggested fix: {item.repro_or_fix}</div>
                  )}
                </article>
              ))}
            </div>
          )}
        </div>
      </section>

      {/* 3. Memory & Skills */}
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
                  class={shared.select}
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
                <button type="submit" class={`${shared.btn} ${shared.btnPrimary}`} disabled={memoryBusy}>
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
                <span class={styles.kpiSub}>{skills.length}</span>
              </div>
              <form
                class={styles.searchForm}
                onSubmit={(e) => {
                  e.preventDefault();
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
                <button type="submit" class={`${shared.btn} ${shared.btnPrimary}`} disabled={skillsBusy}>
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
              </div>
            </div>
          </div>
        </div>
      </section>

      {/* 4. Quotas & Failover */}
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
                    <div class={styles.quotaTitle}>
                      {quota.provider}/{quota.model}
                    </div>
                    <div class={styles.itemMeta}>
                      <span class={shared.badge} style={badgeTone(statusTone)}>
                        {quota.status}
                      </span>
                      <span class={`${shared.badge} ${shared.monoBadge}`}>{cooldown}</span>
                    </div>
                    <div class={styles.quotaDetail}>
                      <span>
                        Reset:{' '}
                        {quota.reset_at
                          ? `${quota.reset_at} (${formatRelativeTime(quota.reset_at, nowMs)})`
                          : 'n/a'}
                      </span>
                      <span>Fallback: {fallback ?? 'none configured'}</span>
                      {quota.reason && <span>Reason: {quota.reason}</span>}
                    </div>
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
