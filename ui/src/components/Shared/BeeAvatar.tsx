import type { MemberRole, MemberState } from '../../types/domain';

export interface BeePalette {
  bg: string;
  border: string;
  wing: string;
  accent: string;
  crown?: string;
}

const WORKER_PALETTES: readonly BeePalette[] = [
  { bg: '#341B4F', border: 'rgba(192, 132, 252, 0.42)', wing: '#E9D5FF', accent: '#C084FC' }, // purple (@stats)
  { bg: '#133522', border: 'rgba(52, 211, 153, 0.42)', wing: '#D1FAE5', accent: '#34D399' },  // emerald (@dedupe)
  { bg: '#3F192B', border: 'rgba(251, 113, 133, 0.42)', wing: '#FFE4E6', accent: '#FB7185' }, // rose
  { bg: '#132C44', border: 'rgba(56, 189, 248, 0.42)', wing: '#E0F2FE', accent: '#38BDF8' },  // sky
  { bg: '#3C2312', border: 'rgba(251, 146, 60, 0.42)', wing: '#FFEDD5', accent: '#FB923C' },  // tangerine
  { bg: '#241D4C', border: 'rgba(129, 140, 248, 0.42)', wing: '#E0E7FF', accent: '#818CF8' }, // indigo
];

function hashName(name: string): number {
  let h = 2166136261;
  const clean = name.replace(/^@/, '').toLowerCase();
  for (let i = 0; i < clean.length; i++) {
    h ^= clean.charCodeAt(i);
    h = Math.imul(h, 16777619);
  }
  return h >>> 0;
}

export function getMemberBeePalette(
  name: string,
  role: MemberRole | 'user' | 'system' = 'worker',
): BeePalette {
  const clean = name.replace(/^@/, '').toLowerCase();
  if (role === 'coordinator' || clean === 'coordinator') {
    return {
      bg: '#292011',
      border: 'rgba(245, 184, 46, 0.45)',
      wing: '#FEF3C7',
      accent: '#F5B82E',
      crown: '#FDE047',
    };
  }
  if (role === 'verifier' || clean === 'verifier') {
    return {
      bg: '#162347',
      border: 'rgba(96, 165, 250, 0.42)',
      wing: '#DBEAFE',
      accent: '#60A5FA',
    };
  }
  if (role === 'monitor' || clean === 'monitor') {
    return {
      bg: '#102A2E',
      border: 'rgba(45, 212, 191, 0.42)',
      wing: '#CCFBF1',
      accent: '#2DD4BF',
    };
  }
  if (role === 'user' || clean === 'user') {
    return {
      bg: '#3B1B30',
      border: 'rgba(244, 114, 182, 0.42)',
      wing: '#FCE7F3',
      accent: '#F472B6',
    };
  }
  if (role === 'system' || clean === 'system') {
    return {
      bg: '#1F1F24',
      border: 'rgba(161, 161, 170, 0.35)',
      wing: '#E4E4E7',
      accent: '#A1A1AA',
    };
  }
  return WORKER_PALETTES[hashName(clean) % WORKER_PALETTES.length];
}

/**
 * Pure SVG pixel-art bee sprite pixels in a 16x16 grid (crispEdges).
 * Designed to match Antigravity's charming pixel bee mascot inside dark jewel tiles.
 */
function BeePixelLayers({
  palette,
  role,
  active,
}: {
  palette: BeePalette;
  role: MemberRole | 'user' | 'system';
  active: boolean;
}) {
  const tipColor = role === 'monitor' ? '#2DD4BF' : '#18181B';
  return (
    <g shape-rendering="crispEdges">
      {/* Antennae */}
      <rect x="5" y="2" width="1" height="2" fill={tipColor} />
      <rect x="10" y="2" width="1" height="2" fill={tipColor} />
      <rect x="4" y="2" width="1" height="1" fill={role === 'monitor' ? '#5EEAD4' : palette.accent} />
      <rect x="11" y="2" width="1" height="1" fill={role === 'monitor' ? '#5EEAD4' : palette.accent} />

      {/* Coordinator tiny golden crown */}
      {palette.crown && (
        <g>
          <rect x="6" y="1" width="1" height="2" fill={palette.crown} />
          <rect x="7" y="2" width="2" height="1" fill={palette.accent} />
          <rect x="9" y="1" width="1" height="2" fill={palette.crown} />
          <rect x="6" y="3" width="4" height="1" fill={palette.accent} />
        </g>
      )}

      {/* Fluttering pixel wings */}
      <g
        style={
          active
            ? {
                transformOrigin: '8px 6px',
                animation: 'beeWingFlutter 0.42s ease-in-out infinite alternate',
              }
            : undefined
        }
      >
        <rect x="1" y="5" width="3" height="2" fill={palette.wing} opacity="0.92" />
        <rect x="2" y="4" width="2" height="1" fill={palette.wing} opacity="0.72" />
        <rect x="12" y="5" width="3" height="2" fill={palette.wing} opacity="0.92" />
        <rect x="12" y="4" width="2" height="1" fill={palette.wing} opacity="0.72" />
      </g>

      {/* Body silhouette outline */}
      <rect x="5" y="4" width="6" height="1" fill="#18181B" />
      <rect x="4" y="5" width="8" height="7" fill="#18181B" />
      <rect x="5" y="12" width="6" height="1" fill="#18181B" />
      <rect x="7" y="13" width="2" height="1" fill="#18181B" />

      {/* Honey yellow body bands */}
      <rect x="5" y="5" width="6" height="2" fill="#FCD34D" />
      <rect x="4" y="6" width="8" height="2" fill="#FBBF24" />
      {/* Dark stripe 1 */}
      <rect x="4" y="8" width="8" height="1" fill="#272017" />
      {/* Honey yellow stripe */}
      <rect x="4" y="9" width="8" height="1" fill="#F59E0B" />
      {/* Dark stripe 2 */}
      <rect x="4" y="10" width="8" height="1" fill="#272017" />
      {/* Lower tail tip */}
      <rect x="5" y="11" width="6" height="1" fill="#F59E0B" />
      <rect x="7" y="12" width="2" height="1" fill="#3F3320" />

      {/* Highlight pixel on head */}
      <rect x="6" y="5" width="2" height="1" fill="#FEF08A" />

      {/* Cute dark pixel eyes + verifier sapphire visor shimmer */}
      <rect x="5" y="6" width="1" height="2" fill="#111114" />
      <rect x="10" y="6" width="1" height="2" fill="#111114" />
      {role === 'verifier' ? (
        <>
          <rect x="5" y="6" width="6" height="1" fill="#60A5FA" opacity="0.85" />
          <rect x="6" y="6" width="1" height="1" fill="#DBEAFE" />
        </>
      ) : (
        <>
          <rect x="5" y="6" width="1" height="1" fill="#FFFFFF" opacity="0.45" />
          <rect x="10" y="6" width="1" height="1" fill="#FFFFFF" opacity="0.45" />
        </>
      )}

      {/* Subtle blush cheeks */}
      <rect x="4" y="7" width="1" height="1" fill="#FB7185" opacity="0.55" />
      <rect x="11" y="7" width="1" height="1" fill="#FB7185" opacity="0.55" />
    </g>
  );
}

export interface BeeAvatarProps {
  name: string;
  role?: MemberRole | 'user' | 'system';
  state?: MemberState;
  size?: number;
  showTile?: boolean;
  className?: string;
}

export function BeeAvatar({
  name,
  role = 'worker',
  state = 'active',
  size = 26,
  showTile = true,
  className,
}: BeeAvatarProps) {
  const palette = getMemberBeePalette(name, role);
  const isKilled = state === 'killed';
  const isWaiting = state === 'waiting';
  const isActive = state === 'active';
  const radius = Math.max(5, Math.round(size * 0.28));
  const innerSize = showTile ? Math.round(size * 0.78) : size;

  return (
    <span
      class={className}
      aria-hidden="true"
      style={{
        display: 'inline-flex',
        alignItems: 'center',
        justifyContent: 'center',
        width: `${size}px`,
        height: `${size}px`,
        borderRadius: `${radius}px`,
        background: showTile ? palette.bg : 'transparent',
        border: showTile ? `1px solid ${palette.border}` : 'none',
        boxShadow: showTile && isActive ? `0 0 0 1px rgba(255,255,255,0.03) inset` : undefined,
        opacity: isKilled ? 0.42 : isWaiting ? 0.78 : 1,
        filter: isKilled ? 'grayscale(0.85)' : undefined,
        flexShrink: 0,
        lineHeight: 0,
        overflow: 'hidden',
      }}
    >
      <svg
        width={innerSize}
        height={innerSize}
        viewBox="0 0 16 16"
        style={{ display: 'block', overflow: 'visible' }}
      >
        <BeePixelLayers palette={palette} role={role} active={isActive} />
      </svg>
    </span>
  );
}

export interface BeeSvgGlyphProps {
  x: number;
  y: number;
  size?: number;
  name: string;
  role: MemberRole;
  state: MemberState;
}

/**
 * Pure SVG `<g>` pixel-art bee icon rendered inside Graph capsule pill nodes.
 */
export function BeeSvgGlyph({ x, y, size = 18, name, role, state }: BeeSvgGlyphProps) {
  const palette = getMemberBeePalette(name, role);
  const scale = size / 16;
  const isKilled = state === 'killed';
  const isActive = state === 'active';

  return (
    <g
      transform={`translate(${(x - size / 2).toFixed(1)}, ${(y - size / 2).toFixed(1)}) scale(${scale.toFixed(4)})`}
      opacity={isKilled ? 0.45 : 1}
      style={isKilled ? { filter: 'grayscale(0.9)' } : undefined}
      pointer-events="none"
    >
      <rect
        x="-1"
        y="-1"
        width="18"
        height="18"
        rx="4.5"
        fill={palette.bg}
        stroke={palette.border}
        stroke-width="0.9"
      />
      <BeePixelLayers palette={palette} role={role} active={isActive} />
    </g>
  );
}
