import type { SwarmId } from '../types/domain';
import type { TransportSurface } from './interface';

export function detectSurface(): TransportSurface {
  if (typeof __T3_SWARM_SURFACE__ !== 'undefined' && __T3_SWARM_SURFACE__ === 'mcp-app') {
    return 'mcp-app';
  }
  if (typeof window !== 'undefined') {
    try {
      const params = new URLSearchParams(window.location.search);
      if (params.get('surface') === 'mcp-app') {
        return 'mcp-app';
      }
    } catch {
      // Ignore URL parse errors
    }
  }
  return 'web';
}

export function parseSwarmIdFromPathname(pathname?: string): SwarmId | null {
  const path = pathname ?? (typeof window !== 'undefined' ? window.location.pathname : '/');
  const match = /^\/swarm\/([^/?#]+)/.exec(path);
  if (!match) return null;
  try {
    return decodeURIComponent(match[1]);
  } catch {
    return match[1];
  }
}

export function readTokenFromUrl(): string | null {
  if (typeof window === 'undefined') return null;
  try {
    const params = new URLSearchParams(window.location.search);
    return params.get('token');
  } catch {
    return null;
  }
}
