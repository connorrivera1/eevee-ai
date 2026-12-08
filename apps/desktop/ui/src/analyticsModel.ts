import type {
  AnalyticsEvaluationView,
  AnalyticsSnapshotView,
  AnalyticsSourceView,
  AnalyticsSummaryView,
} from "./types";

export const EMPTY_ANALYTICS_SUMMARY: AnalyticsSummaryView = {
  sources: [],
  snapshots: [],
  evaluations: [],
};

export function analyticsWireLabel(value: string): string {
  return value
    .split(/[_:]/)
    .filter(Boolean)
    .map((part) => `${part[0]?.toUpperCase() ?? ""}${part.slice(1)}`)
    .join(" ");
}

export function latestAnalyticsEvaluation(
  evaluations: readonly AnalyticsEvaluationView[],
): AnalyticsEvaluationView | undefined {
  return [...evaluations].sort(
    (left, right) =>
      right.evaluated_at_unix_ms - left.evaluated_at_unix_ms ||
      right.evaluation_id.localeCompare(left.evaluation_id),
  )[0];
}

export function latestSnapshotForMetric(
  snapshots: readonly AnalyticsSnapshotView[],
  metricId: string,
): AnalyticsSnapshotView | undefined {
  return snapshots
    .filter((snapshot) => snapshot.metric_id === metricId)
    .sort(
      (left, right) =>
        right.captured_at_unix_ms - left.captured_at_unix_ms ||
        right.snapshot_id.localeCompare(left.snapshot_id),
    )[0];
}

export function sourceStatusLabel(source: AnalyticsSourceView): string {
  switch (source.availability) {
    case "available":
      return "Available";
    case "missing_credentials":
      return "Credentials required";
    case "disabled":
      return "Disabled";
    default:
      return "Unavailable";
  }
}

export function analyticsConfidenceLabel(basisPoints?: number | null): string {
  if (basisPoints === undefined || basisPoints === null) return "Unverified";
  const bounded = Math.min(10_000, Math.max(0, Math.round(basisPoints)));
  return `${(bounded / 100).toFixed(0)}% confidence`;
}

export function exactAnalyticsWindow(snapshot: AnalyticsSnapshotView): string {
  const start = new Date(snapshot.window_start_unix_ms).toLocaleString();
  const end = new Date(snapshot.window_end_unix_ms).toLocaleString();
  return `${start} – ${end}`;
}

export function analyticsCausationNotice(
  evaluation: AnalyticsEvaluationView,
): string {
  if (evaluation.causation.startsWith("verified_causal:")) {
    return `Verified causal method: ${evaluation.causation.slice("verified_causal:".length)}.`;
  }
  return "Correlation only — no cause has been established.";
}
