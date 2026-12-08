/**
 * Timings measured from the Reel references. Keeping these numbers in one
 * module prevents React retention timers from cutting off the CSS sequences
 * they are meant to hold on screen.
 */
export const REEL_WIDGET_MOTION = {
  enterMs: 520,
  /** Spotify is visible first; Chat starts roughly half a second later. */
  musicEnterDelayMs: 0,
  chatEnterDelayMs: 500,
  closeMs: 380,
} as const;

export const NEWS_HUD_MOTION = {
  /** The shell sweep is shorter than the full content assembly. */
  assemblyTransitMs: 820,
  /** Outline → fill → copy → chart → footage, with one paint-frame margin. */
  enteringRetentionMs: 1_700,
  outlineMs: 260,
  castOutlineDelayMs: 0,
  chartOutlineDelayMs: 80,
  castFillDelayMs: 240,
  chartFillDelayMs: 320,
  copyDelayMs: 420,
  chartDelayMs: 900,
  videoDelayMs: 1_550,
} as const;

export type SurfaceTransitKind = "dolly" | "assembly";

export function surfaceEnteringRetentionMs(
  kind: SurfaceTransitKind,
  destination: string,
): number {
  if (kind === "dolly") return 1_150;
  return destination === "news"
    ? NEWS_HUD_MOTION.enteringRetentionMs
    : NEWS_HUD_MOTION.assemblyTransitMs;
}
