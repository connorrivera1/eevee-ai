// "While you were away" return brief.
//
// The reel's JARVIS notices the owner left the desk and, on their return,
// reports what happened in the gap. This module is the decision layer for
// that: it decides whether an absence was long enough to be worth reporting,
// and assembles the brief strictly from things the runtime actually observed.
//
// Honesty rules (Constitution §10/§11, and HUD-STATE.md H-D2):
//   * Nothing here composes new facts. Every item quotes a runtime or ambient
//     record and carries that record's own provenance.
//   * External content (news) is tagged `untrusted_external` and can never be
//     promoted to an instruction or a memory by being in this brief.
//   * An empty gap produces an explicit "nothing observed" brief. It never
//     invents filler to look busy.

import type { AmbientHudSnapshot } from "./ambientHud";
import type { GoalExecutionSummary, MissionControlSnapshot } from "./types";

/** An absence shorter than this is just a stretch, not an absence. */
export const AWAY_THRESHOLD_MS = 5 * 60 * 1000;

/** Beyond this the gap is reported as a coarse duration, not exact minutes. */
export const AWAY_LONG_MS = 12 * 60 * 60 * 1000;

export type AwayBriefKind =
  | "goal_completed"
  | "goal_blocked"
  | "approval_waiting"
  | "headline";

export type AwayBriefTrust = "runtime_observed" | "untrusted_external";

export interface AwayBriefItem {
  id: string;
  kind: AwayBriefKind;
  /** One line, quoted or derived directly from the source record. */
  text: string;
  /** Where the claim came from, shown to the owner verbatim. */
  source: string;
  trust: AwayBriefTrust;
  at_unix_ms: number;
  /** True when the owner has to do something before work can continue. */
  needs_owner: boolean;
}

export interface AwayBrief {
  /** False when the gap was too short to report at all. */
  briefable: boolean;
  away_since_unix_ms: number;
  away_ms: number;
  /** Human duration, e.g. "18 minutes" / "over 3 hours". */
  away_label: string;
  items: AwayBriefItem[];
  /** Count of items that need the owner, precomputed for the orb badge. */
  attention_count: number;
  /** Honest single line for the HUD; states absence plainly when empty. */
  headline: string;
}

export interface AwayBriefInput {
  now_unix_ms: number;
  /** Last moment presence was actually observed, or null if never seen. */
  last_present_unix_ms: number | null;
  snapshot: MissionControlSnapshot | null;
  ambient: AmbientHudSnapshot | null;
  threshold_ms?: number;
}

/**
 * True when the owner has been gone long enough that a return brief is worth
 * showing. A null last-present reading is not an absence — it means presence
 * was never established, which is a different (and unreportable) thing.
 */
export function isAwayLongEnough(
  nowMs: number,
  lastPresentMs: number | null,
  thresholdMs: number = AWAY_THRESHOLD_MS,
): boolean {
  if (lastPresentMs === null) return false;
  if (nowMs <= lastPresentMs) return false;
  return nowMs - lastPresentMs >= thresholdMs;
}

/** Coarse, non-false-precision duration wording. */
export function describeAwayDuration(awayMs: number): string {
  if (awayMs < 60_000) return "under a minute";
  const minutes = Math.floor(awayMs / 60_000);
  if (minutes < 60) return `${minutes} minute${minutes === 1 ? "" : "s"}`;
  const hours = Math.floor(minutes / 60);
  if (awayMs >= AWAY_LONG_MS) return `over ${hours} hours`;
  const rem = minutes % 60;
  if (rem === 0) return `${hours} hour${hours === 1 ? "" : "s"}`;
  return `${hours}h ${rem}m`;
}

function goalEndedAt(goal: GoalExecutionSummary): number | null {
  const steps = goal.completed_steps ?? [];
  let latest: number | null = null;
  for (const step of steps) {
    const at = (step as { completed_at_unix_ms?: number }).completed_at_unix_ms;
    if (typeof at === "number" && (latest === null || at > latest)) latest = at;
  }
  if (latest !== null) return latest;
  const created = goal.created_at_unix_ms;
  return typeof created === "number" ? created : null;
}

function inWindow(at: number | null, from: number, to: number): boolean {
  return at !== null && at >= from && at <= to;
}

/**
 * Assemble the brief. Ordering is deliberate: anything blocking the owner
 * comes first, then everything else newest-first, so the top of the list is
 * always the thing that most deserves their attention.
 */
export function buildAwayBrief(input: AwayBriefInput): AwayBrief {
  const threshold = input.threshold_ms ?? AWAY_THRESHOLD_MS;
  const lastPresent = input.last_present_unix_ms;
  const briefable = isAwayLongEnough(input.now_unix_ms, lastPresent, threshold);
  const awaySince = lastPresent ?? input.now_unix_ms;
  const awayMs = briefable ? input.now_unix_ms - awaySince : 0;

  if (!briefable) {
    return {
      briefable: false,
      away_since_unix_ms: awaySince,
      away_ms: 0,
      away_label: describeAwayDuration(0),
      items: [],
      attention_count: 0,
      headline: "No reportable absence.",
    };
  }

  const items: AwayBriefItem[] = [];
  const snapshot = input.snapshot;

  if (snapshot !== null) {
    for (const goal of snapshot.goals ?? []) {
      const at = goalEndedAt(goal);
      if (!inWindow(at, awaySince, input.now_unix_ms)) continue;
      if (goal.status === "completed") {
        items.push({
          id: `goal-${goal.goal_id}`,
          kind: "goal_completed",
          text: `Completed: ${goal.objective}`,
          source: "Runtime goal execution",
          trust: "runtime_observed",
          at_unix_ms: at as number,
          needs_owner: false,
        });
      } else if (goal.status === "blocked" || goal.status === "failed") {
        const blocker = goal.blockers?.[0];
        const why =
          blocker !== undefined
            ? (blocker as { summary?: string }).summary ?? goal.status
            : goal.status;
        items.push({
          id: `goal-${goal.goal_id}`,
          kind: "goal_blocked",
          text: `${goal.status === "failed" ? "Failed" : "Blocked"}: ${goal.objective} — ${why}`,
          source: "Runtime goal execution",
          trust: "runtime_observed",
          at_unix_ms: at as number,
          needs_owner: true,
        });
      }
    }

    for (const approval of snapshot.pending_approvals ?? []) {
      items.push({
        id: `approval-${approval.id}`,
        kind: "approval_waiting",
        text: `Waiting on you: ${approval.capability} — ${approval.reason}`,
        source: `Requested by ${approval.actor}`,
        trust: "runtime_observed",
        at_unix_ms: awaySince,
        needs_owner: true,
      });
    }
  }

  const news = input.ambient?.news;
  if (news !== undefined && news !== null && news.status.state !== "offline") {
    for (const item of news.items ?? []) {
      if (!inWindow(item.published_at_unix_ms, awaySince, input.now_unix_ms)) {
        continue;
      }
      items.push({
        id: `news-${item.published_at_unix_ms}-${item.title}`,
        kind: "headline",
        text: item.title,
        source: item.source,
        trust: "untrusted_external",
        at_unix_ms: item.published_at_unix_ms,
        needs_owner: false,
      });
    }
  }

  items.sort((a, b) => {
    if (a.needs_owner !== b.needs_owner) return a.needs_owner ? -1 : 1;
    return b.at_unix_ms - a.at_unix_ms;
  });

  const attention = items.filter((i) => i.needs_owner).length;
  const label = describeAwayDuration(awayMs);
  const headline =
    items.length === 0
      ? `You were away ${label}. Nothing was observed while you were gone.`
      : attention > 0
        ? `You were away ${label}. ${items.length} update${items.length === 1 ? "" : "s"}, ${attention} waiting on you.`
        : `You were away ${label}. ${items.length} update${items.length === 1 ? "" : "s"}, none need you.`;

  return {
    briefable: true,
    away_since_unix_ms: awaySince,
    away_ms: awayMs,
    away_label: label,
    items,
    attention_count: attention,
    headline,
  };
}
