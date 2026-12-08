import { useMemo, useState } from "react";
import {
  DEFAULT_RECOMMENDATION_PROACTIVITY,
  dispatchRecommendationAction,
  isRecommendationExpired,
  rankedRecommendations,
  recommendationActionDisabledReason,
  recommendationApprovalLabel,
  recommendationEmptyState,
  strongestRecommendationEvidence,
  wireLabel,
} from "./recommendationModel";
import type {
  RecommendationActionName,
  RecommendationCallbacks,
  RecommendationEvaluationView,
  RecommendationProactivity,
  RecommendationView,
} from "./recommendationModel";

export type {
  RecommendationActionName,
  RecommendationApprovalRequirement,
  RecommendationCallbacks,
  RecommendationConfidence,
  RecommendationEvaluationStatus,
  RecommendationEvaluationView,
  RecommendationEvidenceBasis,
  RecommendationEvidenceView,
  RecommendationProactivity,
  RecommendationStatus,
  RecommendationUrgency,
  RecommendationView,
} from "./recommendationModel";

export interface RecommendationSectionProps extends RecommendationCallbacks {
  recommendations: readonly RecommendationView[];
  evaluation: RecommendationEvaluationView;
  proactivity?: RecommendationProactivity;
  nowUnixMs?: number;
  disabled?: boolean;
  onProactivityChange: (
    proactivity: RecommendationProactivity,
  ) => void | Promise<void>;
}

const proactivityOptions: readonly RecommendationProactivity[] = [
  "reactive",
  "balanced",
  "proactive",
  "chief_of_staff",
];

const actionOrder: readonly RecommendationActionName[] = [
  "accept",
  "execute",
  "show_evidence",
  "reject",
  "dismiss",
];

const pendingActionLabels: Record<RecommendationActionName, string> = {
  accept: "Accepting…",
  reject: "Rejecting…",
  dismiss: "Dismissing…",
  execute: "Starting…",
  show_evidence: "Opening evidence…",
};

function actionClassName(action: RecommendationActionName): string {
  return action === "accept" || action === "execute"
    ? "button-primary"
    : "button-secondary";
}

function actionLabel(action: RecommendationActionName): string {
  return wireLabel(action);
}

export function RecommendationSection({
  recommendations,
  evaluation,
  proactivity = DEFAULT_RECOMMENDATION_PROACTIVITY,
  nowUnixMs = Date.now(),
  disabled = false,
  onProactivityChange,
  onAccept,
  onReject,
  onDismiss,
  onExecute,
  onShowEvidence,
}: RecommendationSectionProps) {
  const ranked = useMemo(
    () => rankedRecommendations(recommendations),
    [recommendations],
  );
  const callbacks = useMemo<RecommendationCallbacks>(
    () => ({
      onAccept,
      onReject,
      onDismiss,
      onExecute,
      onShowEvidence,
    }),
    [onAccept, onDismiss, onExecute, onReject, onShowEvidence],
  );
  const [pendingAction, setPendingAction] = useState<string>();
  const [actionErrors, setActionErrors] = useState<Record<string, string>>({});

  const runRecommendationAction = async (
    recommendation: RecommendationView,
    action: RecommendationActionName,
  ) => {
    if (pendingAction) return;
    const disabledReason = recommendationActionDisabledReason(
      recommendation,
      action,
      nowUnixMs,
      disabled,
    );
    if (disabledReason) return;

    const actionKey = `${recommendation.recommendation_id}:${action}`;
    setPendingAction(actionKey);
    setActionErrors((current) => {
      const next = { ...current };
      delete next[recommendation.recommendation_id];
      return next;
    });
    try {
      await dispatchRecommendationAction(
        action,
        recommendation.recommendation_id,
        callbacks,
      );
    } catch (error) {
      setActionErrors((current) => ({
        ...current,
        [recommendation.recommendation_id]:
          error instanceof Error ? error.message : String(error),
      }));
    } finally {
      setPendingAction(undefined);
    }
  };

  const changeProactivity = async (
    nextProactivity: RecommendationProactivity,
  ) => {
    if (pendingAction || disabled || nextProactivity === proactivity) return;
    setPendingAction("recommendations:proactivity");
    setActionErrors((current) => {
      const next = { ...current };
      delete next.proactivity;
      return next;
    });
    try {
      await onProactivityChange(nextProactivity);
    } catch (error) {
      setActionErrors((current) => ({
        ...current,
        proactivity: error instanceof Error ? error.message : String(error),
      }));
    } finally {
      setPendingAction(undefined);
    }
  };

  return (
    <section
      className="drawer-section recommendation-section"
      aria-label="Recommendations"
    >
      <header className="drawer-section-heading">
        <span>Recommendations</span>
        <label className="recommendation-proactivity">
          <span>Proactivity</span>
          <select
            aria-label="Recommendation proactivity"
            value={proactivity}
            disabled={disabled || Boolean(pendingAction)}
            onChange={(event) => {
              void changeProactivity(
                event.currentTarget.value as RecommendationProactivity,
              );
            }}
          >
            {proactivityOptions.map((option) => (
              <option value={option} key={option}>
                {wireLabel(option)}
              </option>
            ))}
          </select>
        </label>
      </header>

      {actionErrors.proactivity && (
        <p className="drawer-error" role="alert">
          {actionErrors.proactivity}
        </p>
      )}

      {ranked.length === 0 ? (
        <p className="conversation-empty" role="status">
          {recommendationEmptyState(evaluation)}
        </p>
      ) : (
        <>
          {evaluation.status === "evaluation_failed" && (
            <p className="drawer-error" role="status">
              Latest recommendation evaluation failed. Existing recommendations
              are shown unchanged.
            </p>
          )}
          {evaluation.status === "insufficient_data" && (
            <p className="conversation-empty" role="status">
              Latest evaluation had insufficient verified data. Existing
              recommendations are shown unchanged.
            </p>
          )}

          <div className="goal-list recommendation-list">
            {ranked.map((recommendation, index) => {
              const strongestEvidence = strongestRecommendationEvidence(
                recommendation.evidence,
              );
              const expired = isRecommendationExpired(
                recommendation,
                nowUnixMs,
              );
              const rank =
                Number.isFinite(recommendation.rank) &&
                recommendation.rank > 0
                  ? recommendation.rank
                  : index + 1;
              const visibleActions = actionOrder.filter((action) =>
                recommendation.allowed_actions.includes(action),
              );

              return (
                <details
                  className={`goal-card recommendation-card ${recommendation.status}`}
                  data-expired={expired || undefined}
                  key={recommendation.recommendation_id}
                >
                  <summary className="recommendation-summary">
                    <span className="recommendation-rank">#{rank}</span>
                    <span>
                      <strong>{recommendation.title}</strong>
                      <small>
                        {wireLabel(recommendation.category)}
                        {" · "}
                        {wireLabel(recommendation.urgency)} urgency
                        {" · "}
                        {wireLabel(recommendation.confidence)} confidence
                      </small>
                    </span>
                    <span className={`evidence-status ${recommendation.status}`}>
                      {expired ? "expired" : wireLabel(recommendation.status)}
                    </span>
                  </summary>

                  <div className="recommendation-body">
                    <p>{recommendation.summary}</p>
                    <dl className="recommendation-details">
                      <div>
                        <dt>Rationale</dt>
                        <dd>{recommendation.rationale}</dd>
                      </div>
                      <div>
                        <dt>Expected benefit</dt>
                        <dd>{recommendation.expected_benefit}</dd>
                      </div>
                      <div>
                        <dt>Risk</dt>
                        <dd>{recommendation.risk}</dd>
                      </div>
                      <div>
                        <dt>Approval</dt>
                        <dd>
                          {recommendationApprovalLabel(
                            recommendation.approval_requirement,
                          )}
                        </dd>
                      </div>
                    </dl>

                    <div className="goal-detail-group recommendation-evidence">
                      <small>Strongest evidence</small>
                      {strongestEvidence ? (
                        <p>
                          <strong>{strongestEvidence.source}</strong>
                          <span>{strongestEvidence.summary}</span>
                          <small>
                            {wireLabel(strongestEvidence.basis)}
                            {" · "}
                            {recommendation.evidence.length} evidence{" "}
                            {recommendation.evidence.length === 1
                              ? "record"
                              : "records"}
                          </small>
                        </p>
                      ) : (
                        <p>No supporting evidence was recorded.</p>
                      )}
                    </div>

                    {(expired || recommendation.disabled_reason) && (
                      <p className="goal-blocker" role="status">
                        <strong>
                          {expired ? "Recommendation expired" : "Unavailable"}
                        </strong>
                        <span>
                          {expired
                            ? "This recommendation can no longer be acted on."
                            : recommendation.disabled_reason}
                        </span>
                      </p>
                    )}

                    {actionErrors[recommendation.recommendation_id] && (
                      <p className="drawer-error" role="alert">
                        {actionErrors[recommendation.recommendation_id]}
                      </p>
                    )}

                    {visibleActions.length > 0 && (
                      <div
                        className="goal-actions recommendation-actions"
                        aria-label={`Actions for ${recommendation.title}`}
                      >
                        {visibleActions.map((action) => {
                          const actionKey = `${recommendation.recommendation_id}:${action}`;
                          const disabledReason =
                            recommendationActionDisabledReason(
                              recommendation,
                              action,
                              nowUnixMs,
                              disabled,
                            );
                          return (
                            <button
                              type="button"
                              className={actionClassName(action)}
                              disabled={
                                Boolean(pendingAction) ||
                                disabledReason !== undefined
                              }
                              title={disabledReason}
                              onClick={() => {
                                void runRecommendationAction(
                                  recommendation,
                                  action,
                                );
                              }}
                              key={action}
                            >
                              {pendingAction === actionKey
                                ? pendingActionLabels[action]
                                : actionLabel(action)}
                            </button>
                          );
                        })}
                      </div>
                    )}
                  </div>
                </details>
              );
            })}
          </div>
        </>
      )}
    </section>
  );
}
