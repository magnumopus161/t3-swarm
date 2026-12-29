import type {
  MemberRole,
  MemberState,
  PostKind,
  SwarmStatus,
  TaskStatus,
} from '../../types/domain';
import {
  postKindColorVar,
  roleColorVar,
  stateColorVar,
  taskStatusColorVar,
} from '../../utils/format';
import styles from '../../styles/app.module.css';

function tintedStyle(colorVar: string) {
  return {
    color: colorVar,
    background: `color-mix(in srgb, ${colorVar} 12%, transparent)`,
    borderColor: `color-mix(in srgb, ${colorVar} 34%, transparent)`,
  };
}

export function RoleBadge({ role }: { role: MemberRole }) {
  return (
    <span class={styles.badge} style={tintedStyle(roleColorVar(role))}>
      {role}
    </span>
  );
}

export function StateBadge({ state }: { state: MemberState }) {
  const label = state === 'waiting' ? 'waiting · 0t' : state;
  return (
    <span class={styles.badge} style={tintedStyle(stateColorVar(state))}>
      {label}
    </span>
  );
}

export function SwarmStatusBadge({ status }: { status: SwarmStatus }) {
  const color =
    status === 'active'
      ? 'var(--success)'
      : status === 'paused'
        ? 'var(--warning)'
        : status === 'completed'
          ? 'var(--primary)'
          : 'var(--muted-foreground)';
  return (
    <span class={styles.badge} style={tintedStyle(color)}>
      {status}
    </span>
  );
}

export function KindPill({ kind }: { kind: PostKind }) {
  return (
    <span class={styles.badge} style={tintedStyle(postKindColorVar(kind))}>
      {kind}
    </span>
  );
}

export function TaskStatusBadge({ status }: { status: TaskStatus }) {
  return (
    <span class={styles.badge} style={tintedStyle(taskStatusColorVar(status))}>
      {status.replace('_', ' ')}
    </span>
  );
}

export function ProviderChip({
  provider,
  model,
  className,
}: {
  provider: string | null | undefined;
  model: string | null | undefined;
  className?: string;
}) {
  if (!provider && !model) return null;
  const label = provider && model ? `${provider}/${model}` : (model ?? provider ?? '');
  return (
    <span
      class={`${styles.badge} ${styles.monoBadge}${className ? ` ${className}` : ''}`}
      title={label}
    >
      {label}
    </span>
  );
}
