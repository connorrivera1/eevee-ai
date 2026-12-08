/**
 * Shaping for the trail panel — what Eevee actually did, newest first.
 *
 * Pure on purpose. Every function here takes `now` rather than reading the
 * clock, so the labels can be tested at an exact instant instead of being
 * asserted around whatever the test machine's wall clock happened to be.
 */

export type TrailKind =
  | "machine"
  | "goal"
  | "agent"
  | "recommendation"
  | "scheduler"
  | "heard"
  | "session"
  | "other";

export type TrailOutcome = "succeeded" | "refused" | "failed" | "noted";

export type TrailSignificance = "consequential" | "routine";

export interface TrailEntry {
  readonly id: string;
  readonly at_unix_ms: number;
  readonly kind: TrailKind;
  readonly actor: string;
  readonly headline: string;
  readonly detail?: string;
  readonly outcome: TrailOutcome;
  readonly significance: TrailSignificance;
  readonly repeated: number;
  readonly earliest_at_unix_ms: number;
}

export interface Trail {
  readonly entries: readonly TrailEntry[];
  readonly routine_withheld: number;
  readonly total_recorded: number;
}

export const EMPTY_TRAIL: Trail = {
  entries: [],
  routine_withheld: 0,
  total_recorded: 0,
};

const MINUTE = 60_000;
const HOUR = 60 * MINUTE;
const DAY = 24 * HOUR;

/**
 * How long ago, in the fewest characters that still mean something.
 *
 * No "ago" suffix and no seconds. The column is scanned down, not read as
 * sentences, and a stack of "37 seconds ago" is noise pretending to be
 * precision.
 */
export function relativeTime(atUnixMs: number, nowUnixMs: number): string {
  const elapsed = nowUnixMs - atUnixMs;
  // A clock that moved backwards, or an event stamped in the future. Saying
  // "now" is honest enough and beats rendering a negative duration.
  if (elapsed < MINUTE) return "now";
  if (elapsed < HOUR) return `${Math.floor(elapsed / MINUTE)}m`;
  if (elapsed < DAY) return `${Math.floor(elapsed / HOUR)}h`;
  return `${Math.floor(elapsed / DAY)}d`;
}

/** A duration between two trail stamps, for a collapsed run. */
export function spanLabel(entry: TrailEntry): string | null {
  const span = entry.at_unix_ms - entry.earliest_at_unix_ms;
  if (span < MINUTE) return null;
  if (span < HOUR) return `${Math.floor(span / MINUTE)}m`;
  if (span < DAY) return `${Math.floor(span / HOUR)}h`;
  return `${Math.floor(span / DAY)}d`;
}

/**
 * `×9 over 3h`, or `×2`, or nothing at all.
 *
 * The span is the part that matters. A bare "×9" reads as nine things at once,
 * which is exactly the fact a collapse is at risk of destroying.
 */
export function repeatLabel(entry: TrailEntry): string | null {
  if (entry.repeated <= 1) return null;
  const span = spanLabel(entry);
  return span ? `×${entry.repeated} over ${span}` : `×${entry.repeated}`;
}

export function kindLabel(kind: TrailKind): string {
  switch (kind) {
    case "machine":
      return "machine";
    case "goal":
      return "goal";
    case "agent":
      return "agent";
    case "recommendation":
      return "judged";
    case "scheduler":
      return "tick";
    case "heard":
      return "heard";
    case "session":
      return "session";
    default:
      return "event";
  }
}

/**
 * The one-word status, or nothing.
 *
 * `succeeded` and `noted` render as nothing at all. Most of the trail is things
 * that worked, and a column of green "SUCCEEDED" badges trains the eye to skip
 * the column — which is the column where "REFUSED" lives.
 */
export function outcomeLabel(outcome: TrailOutcome): string | null {
  if (outcome === "refused") return "refused";
  if (outcome === "failed") return "failed";
  return null;
}

/** How the panel describes itself when there is nothing consequential to show. */
export function emptyMessage(trail: Trail): string {
  if (trail.total_recorded === 0) return "Nothing recorded yet.";
  if (trail.routine_withheld > 0) {
    return `Nothing of consequence. ${trail.routine_withheld} routine ${
      trail.routine_withheld === 1 ? "entry" : "entries"
    } hidden.`;
  }
  return "Nothing of consequence.";
}

/**
 * The line under the heading.
 *
 * Always names the total, because the most misleading thing a bounded view can
 * do is look complete.
 */
export function trailSummary(trail: Trail): string {
  const shown = trail.entries.length;
  const parts = [`${shown} of ${trail.total_recorded}`];
  if (trail.routine_withheld > 0) parts.push(`${trail.routine_withheld} routine`);
  return parts.join(" · ");
}
