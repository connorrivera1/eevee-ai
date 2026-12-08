import type { NarrationKind, NarrationView } from "./types";

/** How many narration lines the ambient feed shows at once. */
export const VISIBLE_NARRATION_LINES = 3;

/**
 * How long a settled line stays on the ambient feed before it drops back to
 * the Intel drawer. Live work is never aged out.
 */
export const SETTLED_NARRATION_TTL_MS = 20_000;

export const NARRATION_KIND_LABELS: Record<NarrationKind, string> = {
  planning: "PLANNING",
  working: "WORKING",
  verifying: "VERIFYING",
  awaiting_approval: "NEEDS YOU",
  completed: "DONE",
  blocked: "BLOCKED",
  failed: "STOPPED",
  cancelled: "CANCELLED",
};

export function narrationKindLabel(kind: NarrationKind): string {
  return NARRATION_KIND_LABELS[kind] ?? "WORKING";
}

/**
 * A line needs the owner's attention when work cannot continue without them.
 * This drives emphasis only; the approval gate itself lives in the runtime.
 */
export function needsOwner(entry: NarrationView): boolean {
  return (
    entry.kind === "awaiting_approval" ||
    entry.kind === "blocked" ||
    entry.approval_gated
  );
}

/**
 * A completion line may only be presented as success when verified evidence
 * backs it. Everything else renders as an unverified stop.
 */
export function isVerifiedSuccess(entry: NarrationView): boolean {
  return entry.kind === "completed" && entry.evidence_backed;
}

export interface AmbientNarration {
  lines: NarrationView[];
  /** Entries suppressed from the ambient feed but still in the drawer. */
  hiddenCount: number;
}

/**
 * The ambient feed shows live work first, then anything still awaiting the
 * owner, then recently settled outcomes. Older settled lines fade out so the
 * HUD stays unobtrusive rather than accumulating history.
 */
export function ambientNarration(
  narration: readonly NarrationView[],
  nowMs: number,
): AmbientNarration {
  const eligible = narration.filter((entry) => {
    if (entry.active || needsOwner(entry)) {
      return true;
    }
    return nowMs - entry.at_unix_ms < SETTLED_NARRATION_TTL_MS;
  });

  const ranked = [...eligible].sort((left, right) => {
    const leftRank = rank(left);
    const rightRank = rank(right);
    if (leftRank !== rightRank) {
      return leftRank - rightRank;
    }
    return right.at_unix_ms - left.at_unix_ms;
  });

  return {
    lines: ranked.slice(0, VISIBLE_NARRATION_LINES),
    hiddenCount: Math.max(0, narration.length - VISIBLE_NARRATION_LINES),
  };
}

function rank(entry: NarrationView): number {
  if (entry.active) {
    return 0;
  }
  if (needsOwner(entry)) {
    return 1;
  }
  return 2;
}
