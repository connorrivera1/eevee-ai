import { useMemo, useState } from "react";
import {
  analyticsCausationNotice,
  analyticsConfidenceLabel,
  analyticsWireLabel,
  exactAnalyticsWindow,
  latestAnalyticsEvaluation,
  latestSnapshotForMetric,
  sourceStatusLabel,
} from "./analyticsModel";
import type { AnalyticsSummaryView } from "./types";

export interface AnalyticsSectionProps {
  summary: AnalyticsSummaryView;
  disabled?: boolean;
  onRefreshLocal: () => void | Promise<void>;
}

export function AnalyticsSection({
  summary,
  disabled = false,
  onRefreshLocal,
}: AnalyticsSectionProps) {
  const [refreshing, setRefreshing] = useState(false);
  const [error, setError] = useState<string>();
  const latestEvaluation = useMemo(
    () => latestAnalyticsEvaluation(summary.evaluations),
    [summary.evaluations],
  );
  const latestSnapshot = latestEvaluation
    ? latestSnapshotForMetric(summary.snapshots, latestEvaluation.metric_id)
    : summary.snapshots[0];

  const refresh = async () => {
    if (disabled || refreshing) return;
    setRefreshing(true);
    setError(undefined);
    try {
      await onRefreshLocal();
    } catch (refreshError) {
      setError(
        refreshError instanceof Error
          ? refreshError.message
          : String(refreshError),
      );
    } finally {
      setRefreshing(false);
    }
  };

  return (
    <section className="drawer-section analytics-section" aria-label="Analytics">
      <header className="drawer-section-heading">
        <span>Analytics</span>
        <button
          type="button"
          className="analytics-refresh"
          disabled={disabled || refreshing}
          onClick={() => void refresh()}
        >
          {refreshing ? "Refreshing…" : "Refresh local"}
        </button>
      </header>

      {latestEvaluation && latestSnapshot ? (
        <article className="analytics-brief">
          <span
            className={`analytics-outcome is-${latestEvaluation.outcome}`}
          >
            {analyticsWireLabel(latestEvaluation.outcome)}
          </span>
          <strong>{latestSnapshot.metric_name}</strong>
          <p>{latestEvaluation.outcome_detail}</p>
          {latestEvaluation.current_value != null &&
            latestEvaluation.baseline_value != null && (
              <dl className="analytics-comparison">
                <div>
                  <dt>Current</dt>
                  <dd>{latestEvaluation.current_value}</dd>
                </div>
                <div>
                  <dt>Baseline</dt>
                  <dd>{latestEvaluation.baseline_value}</dd>
                </div>
              </dl>
            )}
          <small>{exactAnalyticsWindow(latestSnapshot)}</small>
          <small>
            {analyticsConfidenceLabel(
              latestEvaluation.confidence_basis_points ??
                latestSnapshot.confidence_basis_points,
            )}
            {" · "}
            {latestSnapshot.receipt_verified
              ? "Receipt verified"
              : "No verified receipt"}
            {latestSnapshot.fixture ? " · Fixture" : ""}
          </small>
          <small>{analyticsCausationNotice(latestEvaluation)}</small>
        </article>
      ) : (
        <p className="conversation-empty">
          No analytics evaluation has been recorded.
        </p>
      )}

      <details className="analytics-sources">
        <summary>Authorized sources</summary>
        <div className="analytics-source-list">
          {summary.sources.map((source) => (
            <article key={source.source_id}>
              <span>
                <strong>{analyticsWireLabel(source.provider)}</strong>
                <small>{source.description}</small>
              </span>
              <span className={`analytics-source-state is-${source.availability}`}>
                {sourceStatusLabel(source)}
              </span>
              <small>{source.availability_detail}</small>
            </article>
          ))}
          {summary.sources.length === 0 && (
            <p className="conversation-empty">No analytics sources registered.</p>
          )}
        </div>
      </details>

      {error && (
        <p className="drawer-error" role="alert">
          {error}
        </p>
      )}
    </section>
  );
}
