import { Injectable, signal } from '@angular/core';

/** How a timeline draws the MIDI: notes (piano roll) or note density bars. */
export type TimelineMode = 'roll' | 'activity';

const KEY_TIMELINE_MODE = 'piano-tracker.timelineMode';
const KEY_SIDEBAR_COLLAPSED = 'piano-tracker.sidebarCollapsed';
const KEY_SCORE_SCALE = 'piano-tracker.scoreScale';

/** Zoom levels of the score editor: the size the whole score is drawn at (1 = 100 %). */
export const SCORE_SCALE_STEPS = [0.6, 0.7, 0.8, 0.9, 1, 1.15, 1.3, 1.5, 1.75, 2] as const;

/**
 * View preferences of this machine (not vault data): kept in `localStorage`, which may be
 * unavailable, so every access is guarded and the defaults apply.
 */
@Injectable({ providedIn: 'root' })
export class UiPrefsStore {
  readonly timelineMode = signal<TimelineMode>(readMode());
  /** The app's side menu shows only its icons, to leave room for the content. */
  readonly sidebarCollapsed = signal(readFlag(KEY_SIDEBAR_COLLAPSED));
  /** Zoom of the score editor, one of `SCORE_SCALE_STEPS`. */
  readonly scoreScale = signal(readScale());

  /** One step bigger or smaller, within the limits. */
  zoomScore(direction: 1 | -1): void {
    const steps: readonly number[] = SCORE_SCALE_STEPS;
    this.setScoreScale(steps[Math.min(steps.length - 1, Math.max(0, steps.indexOf(this.scoreScale()) + direction))]);
  }

  resetScoreScale(): void {
    this.setScoreScale(1);
  }

  private setScoreScale(scale: number): void {
    this.scoreScale.set(scale);
    try {
      localStorage.setItem(KEY_SCORE_SCALE, String(scale));
    } catch {
      // Without storage the preference only lasts this session.
    }
  }

  toggleSidebar(): void {
    const next = !this.sidebarCollapsed();
    this.sidebarCollapsed.set(next);
    try {
      localStorage.setItem(KEY_SIDEBAR_COLLAPSED, next ? '1' : '0');
    } catch {
      // Without storage the preference only lasts this session.
    }
  }

  setTimelineMode(mode: TimelineMode): void {
    this.timelineMode.set(mode);
    try {
      localStorage.setItem(KEY_TIMELINE_MODE, mode);
    } catch {
      // Without storage the preference only lasts this session.
    }
  }

  toggleTimelineMode(): void {
    this.setTimelineMode(this.timelineMode() === 'roll' ? 'activity' : 'roll');
  }
}

function readFlag(key: string): boolean {
  try {
    return localStorage.getItem(key) === '1';
  } catch {
    return false;
  }
}

function readScale(): number {
  try {
    const stored = Number(localStorage.getItem(KEY_SCORE_SCALE));
    return (SCORE_SCALE_STEPS as readonly number[]).includes(stored) ? stored : 1;
  } catch {
    return 1;
  }
}

function readMode(): TimelineMode {
  try {
    return localStorage.getItem(KEY_TIMELINE_MODE) === 'activity' ? 'activity' : 'roll';
  } catch {
    return 'roll';
  }
}
