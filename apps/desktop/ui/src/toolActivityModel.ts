import type {
  ToolActivityEvidenceLink,
  ToolActivityStatus,
  ToolActivityView,
} from "./types";

const MAX_VISIBLE_TOOL_ACTIVITY = 12;

const STATUS_PRIORITY: Record<ToolActivityStatus, number> = {
  failed: 0,
  timed_out: 0,
  interrupted: 1,
  running: 2,
  verifying: 2,
  verified: 3,
  cancelled: 3,
};

export function toolActivityStatusLabel(status: ToolActivityStatus): string {
  return status.replaceAll("_", " ").toUpperCase();
}

export function orderedToolActivity(
  activity: readonly ToolActivityView[],
): ToolActivityView[] {
  return [...activity].sort((left, right) => {
    const priority =
      STATUS_PRIORITY[left.status] - STATUS_PRIORITY[right.status];
    if (priority !== 0) return priority;
    const leftTime = left.completed_at_unix_ms ?? left.started_at_unix_ms;
    const rightTime = right.completed_at_unix_ms ?? right.started_at_unix_ms;
    return rightTime - leftTime || left.invocation_id.localeCompare(right.invocation_id);
  });
}

export function visibleToolActivity(
  activity: readonly ToolActivityView[],
): {
  activity: ToolActivityView[];
  hiddenCount: number;
} {
  const ordered = orderedToolActivity(activity);
  return {
    activity: ordered.slice(0, MAX_VISIBLE_TOOL_ACTIVITY),
    hiddenCount: Math.max(0, ordered.length - MAX_VISIBLE_TOOL_ACTIVITY),
  };
}

export function confirmedEvidenceCount(
  evidence: readonly ToolActivityEvidenceLink[],
): number {
  return evidence.filter(
    (record) => record.verdict === "verified" && record.basis === "direct",
  ).length;
}

export function toolActivityTimeLabel(
  activity: Pick<
    ToolActivityView,
    "started_at_unix_ms" | "completed_at_unix_ms"
  >,
): string {
  if (activity.completed_at_unix_ms === undefined) return "In progress";
  const duration = Math.max(
    0,
    activity.completed_at_unix_ms - activity.started_at_unix_ms,
  );
  return duration < 1_000
    ? `${duration} ms`
    : `${(duration / 1_000).toFixed(1)} s`;
}

export function toolActivityStartedLabel(startedAtUnixMs: number): string {
  return new Date(startedAtUnixMs).toISOString().replace("T", " ").slice(0, 19);
}
