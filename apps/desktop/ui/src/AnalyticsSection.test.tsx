import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import { AnalyticsSection } from "./AnalyticsSection";
import {
  analyticsCausationNotice,
  exactAnalyticsWindow,
  latestAnalyticsEvaluation,
  sourceStatusLabel,
} from "./analyticsModel";
import type {
  AnalyticsEvaluationView,
  AnalyticsSnapshotView,
  AnalyticsSummaryView,
} from "./types";

const snapshot: AnalyticsSnapshotView = {
  snapshot_id: "snapshot-current",
  source_id: "eevee.youtube-analytics",
  metric_id: "audience-retention",
  metric_name: "Audience retention",
  unit: "basis_points",
  window_start_unix_ms: Date.UTC(2026, 6, 1),
  window_end_unix_ms: Date.UTC(2026, 6, 8),
  value: "4000",
  sample_size: 100,
  availability: "available",
  availability_detail: "Exact query returned verified data.",
  confidence_basis_points: 9000,
  receipt_verified: true,
  fixture: true,
  captured_at_unix_ms: Date.UTC(2026, 6, 8, 1),
};

const evaluation: AnalyticsEvaluationView = {
  evaluation_id: "evaluation-current",
  metric_id: "audience-retention",
  outcome: "anomaly_detected",
  outcome_detail:
    "A material metric change was verified against its recorded baseline.",
  classification: "drop",
  current_value: "4000",
  baseline_value: "8000",
  relative_delta_basis_points: -5000,
  confidence_basis_points: 9000,
  causation: "correlation_only",
  evaluated_at_unix_ms: Date.UTC(2026, 6, 8, 2),
};

function summary(): AnalyticsSummaryView {
  return {
    sources: [
      {
        source_id: "eevee.local-application",
        provider: "local_application",
        description: "Durable Eevee runtime analytics",
        availability: "available",
        availability_detail: "Authorized source is available.",
        expected_lag_ms: 0,
      },
      {
        source_id: "eevee.youtube-analytics",
        provider: "youtube_analytics",
        description: "Authorized YouTube Analytics query results",
        availability: "missing_credentials",
        availability_detail:
          "Missing required credential: youtube-analytics-oauth.",
        expected_lag_ms: 172_800_000,
      },
    ],
    snapshots: [snapshot],
    evaluations: [evaluation],
  };
}

describe("AnalyticsSection", () => {
  it("shows exact metric evidence, receipt state, fixture status, and correlation-safe wording", () => {
    const html = renderToStaticMarkup(
      <AnalyticsSection
        summary={summary()}
        onRefreshLocal={vi.fn()}
      />,
    );

    expect(html).toContain('aria-label="Analytics"');
    expect(html).toContain("Audience retention");
    expect(html).toContain("Current");
    expect(html).toContain("4000");
    expect(html).toContain("Baseline");
    expect(html).toContain("8000");
    expect(html).toContain("90% confidence");
    expect(html).toContain("Receipt verified");
    expect(html).toContain("Fixture");
    expect(html).toContain(
      "Correlation only — no cause has been established.",
    );
    expect(html).toContain(exactAnalyticsWindow(snapshot));
  });

  it("labels unavailable connectors honestly without implying live access", () => {
    const view = summary();
    const html = renderToStaticMarkup(
      <AnalyticsSection
        summary={view}
        onRefreshLocal={vi.fn()}
      />,
    );

    expect(sourceStatusLabel(view.sources[1])).toBe("Credentials required");
    expect(html).toContain("Credentials required");
    expect(html).toContain(
      "Missing required credential: youtube-analytics-oauth.",
    );
    expect(html).not.toContain("YouTube connected");
  });

  it("keeps refresh disabled when the runtime snapshot is unavailable", () => {
    const html = renderToStaticMarkup(
      <AnalyticsSection
        summary={{ sources: [], snapshots: [], evaluations: [] }}
        disabled
        onRefreshLocal={vi.fn()}
      />,
    );

    expect(html).toContain("No analytics evaluation has been recorded.");
    expect(html).toContain("No analytics sources registered.");
    expect(html).toContain("disabled");
  });

  it("sorts evaluations by observed time and never upgrades unverified causation", () => {
    const older = {
      ...evaluation,
      evaluation_id: "evaluation-older",
      evaluated_at_unix_ms: evaluation.evaluated_at_unix_ms - 1,
    };
    expect(latestAnalyticsEvaluation([older, evaluation])).toBe(evaluation);
    expect(
      analyticsCausationNotice({
        ...evaluation,
        causation: "unverified_causal:screen-correlation",
      }),
    ).toBe("Correlation only — no cause has been established.");
  });
});
