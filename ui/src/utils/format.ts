import type {
  MemberRole,
  MemberState,
  PostKind,
  StageGateStatus,
  TaskStatus,
} from '../types/domain';

export function formatRelativeTime(iso: string | null | undefined, nowMs = Date.now()): string {
  if (!iso) return '—';
  const ts = Date.parse(iso);
  if (Number.isNaN(ts)) return iso;
  const diffSec = Math.round((nowMs - ts) / 1000);
  if (diffSec < 0) return 'just now';
  if (diffSec < 5) return 'just now';
  if (diffSec < 60) return `${diffSec}s ago`;
  const diffMin = Math.floor(diffSec / 60);
  if (diffMin < 60) return `${diffMin}m ago`;
  const diffHr = Math.floor(diffMin / 60);
  if (diffHr < 24) return `${diffHr}h ago`;
  const diffDay = Math.floor(diffHr / 24);
  return `${diffDay}d ago`;
}

export function truncatePath(path: string, maxLen = 34): string {
  if (path.length <= maxLen) return path;
  const normalized = path.replace(/\\/g, '/');
  const parts = normalized.split('/').filter(Boolean);
  if (parts.length <= 2) {
    return `…${path.slice(-(maxLen - 1))}`;
  }
  const tail = parts.slice(-2).join('/');
  if (tail.length + 2 <= maxLen) return `…/${tail}`;
  return `…${tail.slice(-(maxLen - 1))}`;
}

export function roleColorVar(role: MemberRole): string {
  switch (role) {
    case 'coordinator':
      return 'var(--chart-1)';
    case 'worker':
      return 'var(--chart-2)';
    case 'verifier':
      return 'var(--chart-3)';
    case 'monitor':
      return 'var(--chart-4)';
  }
}

export function stateColorVar(state: MemberState): string {
  switch (state) {
    case 'active':
      return 'var(--success)';
    case 'waiting':
      return 'var(--muted-foreground)';
    case 'paused_quota':
      return 'var(--warning)';
    case 'killed':
      return 'var(--destructive)';
  }
}

export function taskStatusColorVar(status: TaskStatus): string {
  switch (status) {
    case 'pending':
      return 'var(--muted-foreground)';
    case 'in_progress':
      return 'var(--primary)';
    case 'in_review':
      return 'var(--chart-3)';
    case 'blocked':
      return 'var(--warning)';
    case 'done':
      return 'var(--success)';
    case 'cancelled':
      return 'var(--destructive)';
  }
}

export function postKindColorVar(kind: PostKind): string {
  switch (kind) {
    case 'brief':
      return 'var(--chart-1)';
    case 'update':
      return 'var(--chart-2)';
    case 'question':
      return 'var(--chart-5)';
    case 'review':
      return 'var(--chart-3)';
    case 'verdict':
      return 'var(--success)';
    case 'alert':
      return 'var(--warning)';
    case 'user':
      return 'var(--chart-6)';
    case 'system':
      return 'var(--muted-foreground)';
  }
}

export function generateRequestId(prefix = 'ui'): string {
  const rand = Math.random().toString(36).slice(2, 10);
  const ts = Date.now().toString(36);
  return `${prefix}-${ts}-${rand}`;
}

export function formatCompactTokens(tokens: number): string {
  if (!Number.isFinite(tokens) || tokens <= 0) return '0';
  if (tokens >= 1_000_000) return `${(tokens / 1_000_000).toFixed(2)}M`;
  if (tokens >= 1_000) return `${(tokens / 1_000).toFixed(1)}k`;
  return String(Math.round(tokens));
}

export function formatUsd(amount: number): string {
  if (!Number.isFinite(amount) || amount <= 0) return '$0.00';
  if (amount < 1) return `$${amount.toFixed(3)}`;
  return `$${amount.toFixed(2)}`;
}

export function stageGateStatusColorVar(status: StageGateStatus): string {
  switch (status) {
    case 'pending':
      return 'var(--muted-foreground)';
    case 'running':
      return 'var(--info)';
    case 'passed':
      return 'var(--success)';
    case 'failed':
      return 'var(--destructive)';
    case 'waived':
      return 'var(--warning)';
  }
}
