import { quickSkip, thresholds } from "./bandit.ts";

export class ListeningProgress {
  started = false;
  seconds = 0;
  counted = false;
  private previous = 0;

  reset(at: number, elapsed = 0, counted = false) {
    this.started = false;
    this.previous = at;
    this.seconds = Number.isFinite(elapsed) && elapsed >= 0 ? elapsed : 0;
    this.counted = counted === true;
  }

  seek(at: number) {
    this.previous = at;
  }

  advance(at: number, duration: number, seeking: boolean) {
    const delta = at - this.previous;
    this.previous = at;
    if (!this.started || seeking) return false;
    if (delta > 0 && delta < 1.5) this.seconds += delta;
    if (
      this.counted ||
      !(duration > 0) ||
      this.seconds <= 0 ||
      this.seconds < thresholds(duration).heard
    )
      return false;
    this.counted = true;
    return true;
  }

  quickSkip(duration: number) {
    return quickSkip(this.seconds, duration);
  }

  finished(duration: number) {
    return this.started && this.seconds >= thresholds(duration).finish;
  }
}
