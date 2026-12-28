import { useEffect, useMemo } from 'preact/hooks';
import type { EventEnvelope, EventSeq, EventType } from '../../types/domain';
import type { PlaybackSpeed } from '../../state/replay-controller';
import { PauseIcon, PlayIcon, StepBackIcon, StepForwardIcon } from '../Shared/Icons';
import styles from '../../styles/app.module.css';

export interface ReplayScrubberProps {
  events: EventEnvelope[];
  latestEventSeq: EventSeq;
  mode: 'live' | 'replay';
  replaySeq: EventSeq;
  isPlaying: boolean;
  playbackSpeed: PlaybackSpeed;
  onTogglePlay(): void;
  onStepBack(): void;
  onStepForward(): void;
  onScrub(seq: EventSeq): void;
  onSpeedChange(speed: PlaybackSpeed): void;
  onGoLive(): void;
}

function markerColor(type: EventType): string {
  if (type === 'board.posted') return 'var(--primary)';
  if (type === 'monitor.nudged' || type === 'budget.exceeded') return 'var(--destructive)';
  if (type.startsWith('member.')) return 'var(--success)';
  if (type.startsWith('task.')) return 'var(--info)';
  return 'var(--muted-foreground)';
}

export function ReplayScrubber({
  events,
  latestEventSeq,
  mode,
  replaySeq,
  isPlaying,
  playbackSpeed,
  onTogglePlay,
  onStepBack,
  onStepForward,
  onScrub,
  onSpeedChange,
  onGoLive,
}: ReplayScrubberProps) {
  const maxSeq = Math.max(0, latestEventSeq);
  const currentSeq = mode === 'live' ? maxSeq : Math.max(1, Math.min(maxSeq, replaySeq));

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      const target = e.target as HTMLElement | null;
      if (
        target &&
        (target.tagName === 'INPUT' ||
          target.tagName === 'TEXTAREA' ||
          target.tagName === 'SELECT' ||
          target.isContentEditable)
      ) {
        return;
      }
      if (e.key === ' ') {
        e.preventDefault();
        onTogglePlay();
      } else if (e.key === 'ArrowLeft') {
        e.preventDefault();
        onStepBack();
      } else if (e.key === 'ArrowRight') {
        e.preventDefault();
        onStepForward();
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [onTogglePlay, onStepBack, onStepForward]);

  const markers = useMemo(() => {
    if (maxSeq <= 1) return [];
    const stride = events.length > 90 ? Math.ceil(events.length / 90) : 1;
    const out: Array<{ seq: number; pct: number; color: string; type: EventType }> = [];
    for (let i = 0; i < events.length; i += stride) {
      const ev = events[i];
      out.push({
        seq: ev.event_seq,
        pct: ((ev.event_seq - 1) / Math.max(1, maxSeq - 1)) * 100,
        color: markerColor(ev.event_type),
        type: ev.event_type,
      });
    }
    return out;
  }, [events, maxSeq]);

  const activeEvent = useMemo(
    () => events.find((e) => e.event_seq === currentSeq) ?? null,
    [events, currentSeq],
  );

  const postCount = useMemo(
    () => events.filter((e) => e.event_type === 'board.posted').length,
    [events],
  );

  return (
    <div class={styles.scrubber}>
      <div class={styles.scrubberRow}>
        <button
          type="button"
          class={styles.iconBtn}
          aria-label="Step back"
          title="Step back (ArrowLeft)"
          disabled={maxSeq === 0 || currentSeq <= 1}
          onClick={onStepBack}
        >
          <StepBackIcon size={13} />
        </button>

        <button
          type="button"
          class={`${styles.iconBtn}`}
          style={
            isPlaying
              ? { color: 'var(--primary)', background: 'var(--accent)' }
              : { color: 'var(--foreground)' }
          }
          disabled={maxSeq === 0}
          onClick={onTogglePlay}
          aria-label={isPlaying ? 'Pause' : 'Play'}
          title="Play / Pause replay (Space)"
        >
          {isPlaying ? <PauseIcon size={13} /> : <PlayIcon size={13} />}
        </button>

        <button
          type="button"
          class={styles.iconBtn}
          aria-label="Step forward"
          title="Step forward (ArrowRight)"
          disabled={maxSeq === 0 || currentSeq >= maxSeq}
          onClick={onStepForward}
        >
          <StepForwardIcon size={13} />
        </button>

        <div class={styles.scrubberTrackWrap}>
          <input
            type="range"
            class={styles.scrubberRange}
            aria-label="Replay event sequence"
            min={maxSeq > 0 ? 1 : 0}
            max={Math.max(1, maxSeq)}
            value={currentSeq}
            disabled={maxSeq === 0}
            onInput={(e) => onScrub(Number((e.target as HTMLInputElement).value))}
          />
          {markers.length > 0 && (
            <div class={styles.scrubberMarkers} aria-hidden="true">
              {markers.map((m) => (
                <span
                  key={m.seq}
                  class={styles.scrubberMarker}
                  style={{ left: `${m.pct}%`, background: m.color }}
                  title={`#${m.seq} ${m.type}`}
                />
              ))}
            </div>
          )}
        </div>

        <button
          type="button"
          class={`${styles.modePill} ${mode === 'live' ? styles.modeLive : styles.modeReplay}`}
          onClick={onGoLive}
          title={mode === 'live' ? 'Following live events' : 'Return to Live'}
        >
          <span class={mode === 'live' ? styles.liveDot : undefined} />
          Live
        </button>
      </div>

      <div class={styles.scrubberMetaRow}>
        <div style={{ display: 'flex', alignItems: 'center', gap: '8px', flexWrap: 'wrap' }}>
          <strong style={{ color: 'var(--foreground)', fontWeight: 600 }}>
            {events.length} events
          </strong>
          <span>·</span>
          <span>{postCount} posts</span>
          {activeEvent && (
            <>
              <span>·</span>
              <span style={{ fontFamily: 'var(--font-mono)', fontSize: '10.5px' }}>
                #{activeEvent.event_seq} {activeEvent.event_type}
              </span>
            </>
          )}
        </div>

        <div style={{ display: 'flex', alignItems: 'center', gap: '6px' }}>
          <span style={{ fontFamily: 'var(--font-mono)', fontSize: '10.5px' }}>
            #{currentSeq} / #{maxSeq}
          </span>
          <select
            class={styles.selectCompact}
            aria-label="Replay speed"
            value={String(playbackSpeed)}
            onChange={(e) =>
              onSpeedChange(Number((e.target as HTMLSelectElement).value) as PlaybackSpeed)
            }
          >
            <option value="1">1x</option>
            <option value="2">2x</option>
            <option value="5">5x</option>
          </select>
        </div>
      </div>
    </div>
  );
}
