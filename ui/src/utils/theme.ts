import type { McpHostContext } from '../types/mcp-app';

export type ThemePreference = 'system' | 'light' | 'dark';

const ALLOWED_CSS_VARS = new Set([
  '--background',
  '--foreground',
  '--muted',
  '--muted-foreground',
  '--card',
  '--card-foreground',
  '--popover',
  '--secondary',
  '--border',
  '--ring',
  '--primary',
  '--primary-foreground',
  '--accent',
  '--accent-foreground',
  '--warning',
  '--warning-surface',
  '--success',
  '--destructive',
  '--destructive-surface',
  '--info',
  '--code-background',
  '--chart-1',
  '--chart-2',
  '--chart-3',
  '--chart-4',
  '--chart-5',
  '--chart-6',
  '--radius',
  '--font-sans',
  '--font-mono',
]);

const STORAGE_KEY = 't3-swarm:theme';

export function getInitialThemePreference(): ThemePreference {
  if (typeof window !== 'undefined') {
    try {
      const params = new URLSearchParams(window.location.search);
      const queryTheme = params.get('theme');
      if (queryTheme === 'light' || queryTheme === 'dark') {
        return queryTheme;
      }
      const saved = window.localStorage.getItem(STORAGE_KEY);
      if (saved === 'light' || saved === 'dark' || saved === 'system') {
        return saved;
      }
    } catch {
      // Ignore storage access errors in sandboxed iframes
    }
  }
  return 'system';
}

export function resolveEffectiveTheme(pref: ThemePreference): 'light' | 'dark' {
  if (pref === 'light' || pref === 'dark') return pref;
  if (typeof window !== 'undefined' && typeof window.matchMedia === 'function') {
    return window.matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light';
  }
  return 'dark';
}

export function applyThemePreference(pref: ThemePreference, persist = true): void {
  if (typeof document === 'undefined') return;
  const root = document.documentElement;
  if (pref === 'system') {
    delete root.dataset.theme;
  } else {
    root.dataset.theme = pref;
  }
  if (persist && typeof window !== 'undefined') {
    try {
      window.localStorage.setItem(STORAGE_KEY, pref);
    } catch {
      // Ignore in sandboxed contexts
    }
  }
}

export function applyHostContextTheme(ctx: McpHostContext): void {
  if (typeof document === 'undefined') return;
  const root = document.documentElement;
  if (ctx.theme === 'light' || ctx.theme === 'dark') {
    root.dataset.theme = ctx.theme;
  }
  const vars = ctx.styles?.variables;
  if (vars) {
    for (const [key, value] of Object.entries(vars)) {
      if (ALLOWED_CSS_VARS.has(key) && typeof value === 'string' && value.length < 200) {
        root.style.setProperty(key, value);
      }
    }
  }
}
