import type { EventSeq } from '../types/domain';

export type PlaybackSpeed = 1 | 2 | 5;

const SPEED_INTERVAL_MS: Record<PlaybackSpeed, number> = {
  1: 900,
  2: 450,
  5: 180,
};

export interface ReplayControllerCallbacks {
  getLatestSeq(): EventSeq;
  getCurrentSeq(): EventSeq;
  onSetReplaySeq(seq: EventSeq): void;
  onSetMode(mode: 'live' | 'replay'): void;
  onPlayingChange(playing: boolean): void;
  onSpeedChange(speed: PlaybackSpeed): void;
}

export class ReplayController {
  private timerId: ReturnType<typeof setInterval> | null = null;
  private speed: PlaybackSpeed = 1;
  private playing = false;

  constructor(private readonly cb: ReplayControllerCallbacks) {}

  get isPlaying(): boolean {
    return this.playing;
  }

  get currentSpeed(): PlaybackSpeed {
    return this.speed;
  }

  play(): void {
    const latest = this.cb.getLatestSeq();
    if (latest <= 0) return;
    if (this.cb.getCurrentSeq() >= latest) {
      this.cb.onSetReplaySeq(1);
    }
    this.cb.onSetMode('replay');
    this.playing = true;
    this.cb.onPlayingChange(true);
    this.restartTimer();
  }

  pause(): void {
    this.stopTimer();
    if (this.playing) {
      this.playing = false;
      this.cb.onPlayingChange(false);
    }
  }

  togglePlay(): void {
    if (this.playing) {
      this.pause();
    } else {
      this.play();
    }
  }

  setSpeed(speed: PlaybackSpeed): void {
    this.speed = speed;
    this.cb.onSpeedChange(speed);
    if (this.playing) {
      this.restartTimer();
    }
  }

  stepForward(): void {
    this.pause();
    const latest = this.cb.getLatestSeq();
    if (latest <= 0) return;
    const next = Math.min(latest, this.cb.getCurrentSeq() + 1);
    this.cb.onSetMode(next >= latest ? 'live' : 'replay');
    this.cb.onSetReplaySeq(next);
  }

  stepBack(): void {
    this.pause();
    const latest = this.cb.getLatestSeq();
    if (latest <= 0) return;
    const prev = Math.max(1, this.cb.getCurrentSeq() - 1);
    this.cb.onSetMode('replay');
    this.cb.onSetReplaySeq(prev);
  }

  scrubTo(seq: EventSeq): void {
    this.pause();
    const latest = this.cb.getLatestSeq();
    if (latest <= 0) return;
    const clamped = Math.max(1, Math.min(latest, Math.round(seq)));
    this.cb.onSetMode(clamped >= latest ? 'live' : 'replay');
    this.cb.onSetReplaySeq(clamped);
  }

  goLive(): void {
    this.pause();
    const latest = this.cb.getLatestSeq();
    this.cb.onSetMode('live');
    this.cb.onSetReplaySeq(latest);
  }

  dispose(): void {
    this.stopTimer();
    this.playing = false;
  }

  private restartTimer(): void {
    this.stopTimer();
    const intervalMs = SPEED_INTERVAL_MS[this.speed];
    this.timerId = setInterval(() => {
      const latest = this.cb.getLatestSeq();
      const curr = this.cb.getCurrentSeq();
      if (curr >= latest) {
        this.pause();
        return;
      }
      this.cb.onSetReplaySeq(curr + 1);
    }, intervalMs);
  }

  private stopTimer(): void {
    if (this.timerId !== null) {
      clearInterval(this.timerId);
      this.timerId = null;
    }
  }
}
