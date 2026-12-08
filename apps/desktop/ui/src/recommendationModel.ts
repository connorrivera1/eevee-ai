export type RecommendationProactivity =
  | "reactive"
  | "balanced"
  | "proactive"
  | "chief_of_staff";

export type RecommendationEvaluationStatus =
  | "recommendations_available"
  | "no_meaningful_recommendation"
  | "insufficient_data"
  | "evaluation_failed";

export type RecommendationConfidence = "low" | "medium" | "high";

export type RecommendationUrgency = "none" | "low" | "medium" | "high";

export type RecommendationStatus =
  | "candidate"
  | "active"
  | "accepted"
  | "rejected"
  | "dismissed"
  | "executing"
  | "action_blocked"
  | "completed"
  | "ignored"
  | "expired"
  | "superseded";

export type RecommendationApprovalRequirement =
  | "not_required"
  | "required"
  | "pending"
  | "approved"
  | "denied"
  | "expired";

export type RecommendationEvidenceBasis =
  | "direct"
  | "inferred"
  | "unverified";

export type RecommendationActionName =
  | "accept"
  | "reject"
  | "dismiss"
  | "execute"
  | "show_evidence";

export interface RecommendationEvidenceView {
  evidence_id: string;
  source: string;
  summary: string;
  basis: RecommendationEvidenceBasis;
  observed_at_unix_ms: number;
}

export interface RecommendationView {
  recommendation_id: string;
  rank: number;
  title: string;
  summary: string;
  rationale: string;
  confidence: RecommendationConfidence;
  urgency: RecommendationUrgency;
  category: string;
  expected_benefit: string;
  risk: string;
  status: RecommendationStatus;
  approval_requirement: RecommendationApprovalRequirement;
  evidence: RecommendationEvidenceView[];
  allowed_actions: RecommendationActionName[];
  created_at_unix_ms: number;
  expires_at_unix_ms?: number;
  disabled_reason?: string;
}

export interface RecommendationEvaluationView {
  status: RecommendationEvaluationStatus;
  evaluated_at_unix_ms?: number;
}

export interface RecommendationCallbacks {
  onAccept: (recommendationId: string) => void | Promise<void>;
  onReject: (recommendationId: string) => void | Promise<void>;
  onDismiss: (recommendationId: string) => void | Promise<void>;
  onExecute: (recommendationId: string) => void | Promise<void>;
  onShowEvidence: (recommendationId: string) => void | Promise<void>;
}

export const DEFAULT_RECOMMENDATION_PROACTIVITY: RecommendationProactivity =
  "chief_of_staff";

export function isRecommendationRefreshRevisionConflict(error: unknown) {
  const message = error instanceof Error ? error.message : String(error);
  return (
    message.includes("Recommendation state changed") ||
    message.includes("expected snapshot revision")
  );
}

const urgencyPriority: Record<RecommendationUrgency, number> = {
  high: 4,
  medium: 3,
  low: 2,
  none: 1,
};

const confidencePriority: Record<RecommendationConfidence, number> = {
  high: 3,
  medium: 2,
  low: 1,
};

const evidencePriority: Record<RecommendationEvidenceBasis, number> = {
  direct: 3,
  inferred: 2,
  unverified: 1,
};

function validRank(rank: number): number {
  return Number.isFinite(rank) && rank > 0
    ? rank
    : Number.MAX_SAFE_INTEGER;
}

export function rankedRecommendations(
  recommendations: readonly RecommendationView[],
): RecommendationView[] {
  return [...recommendations].sort(
    (left, right) =>
      validRank(left.rank) - validRank(right.rank) ||
      urgencyPriority[right.urgency] - urgencyPriority[left.urgency] ||
      confidencePriority[right.confidence] -
        confidencePriority[left.confidence] ||
      right.created_at_unix_ms - left.created_at_unix_ms ||
      left.recommendation_id.localeCompare(right.recommendation_id),
  );
}

export function strongestRecommendationEvidence(
  evidence: readonly RecommendationEvidenceView[],
): RecommendationEvidenceView | undefined {
  return [...evidence].sort(
    (left, right) =>
      evidencePriority[right.basis] - evidencePriority[left.basis] ||
      right.observed_at_unix_ms - left.observed_at_unix_ms ||
      left.evidence_id.localeCompare(right.evidence_id),
  )[0];
}

export function isRecommendationExpired(
  recommendation: RecommendationView,
  nowUnixMs: number,
): boolean {
  return (
    recommendation.status === "expired" ||
    (recommendation.expires_at_unix_ms !== undefined &&
      recommendation.expires_at_unix_ms <= nowUnixMs)
  );
}

export function recommendationActionDisabledReason(
  recommendation: RecommendationView,
  action: RecommendationActionName,
  nowUnixMs: number,
  sectionDisabled: boolean,
): string | undefined {
  if (!recommendation.allowed_actions.includes(action)) {
    return "This action is not currently authorized.";
  }
  if (sectionDisabled) {
    return "Recommendation controls are temporarily unavailable.";
  }
  if (isRecommendationExpired(recommendation, nowUnixMs)) {
    return "This recommendation has expired.";
  }
  if (recommendation.disabled_reason) {
    return recommendation.disabled_reason;
  }
  if (action === "show_evidence" && recommendation.evidence.length === 0) {
    return "No supporting evidence is available.";
  }
  return undefined;
}

export function recommendationApprovalLabel(
  requirement: RecommendationApprovalRequirement,
): string {
  switch (requirement) {
    case "not_required":
      return "No approval required";
    case "required":
      return "Approval required";
    case "pending":
      return "Approval pending";
    case "approved":
      return "Approved";
    case "denied":
      return "Approval denied";
    case "expired":
      return "Approval expired";
  }
}

export function recommendationEmptyState(
  evaluation: RecommendationEvaluationView,
): string {
  switch (evaluation.status) {
    case "recommendations_available":
    case "no_meaningful_recommendation":
      return "No meaningful recommendation at this time.";
    case "insufficient_data":
      return "Insufficient verified data to make a recommendation.";
    case "evaluation_failed":
      return "Recommendation evaluation failed. No recommendation was invented.";
  }
}

export function wireLabel(value: string): string {
  return value
    .split("_")
    .filter(Boolean)
    .map((part) => part[0]?.toUpperCase() + part.slice(1))
    .join(" ");
}

export async function dispatchRecommendationAction(
  action: RecommendationActionName,
  recommendationId: string,
  callbacks: RecommendationCallbacks,
): Promise<void> {
  switch (action) {
    case "accept":
      await callbacks.onAccept(recommendationId);
      break;
    case "reject":
      await callbacks.onReject(recommendationId);
      break;
    case "dismiss":
      await callbacks.onDismiss(recommendationId);
      break;
    case "execute":
      await callbacks.onExecute(recommendationId);
      break;
    case "show_evidence":
      await callbacks.onShowEvidence(recommendationId);
      break;
  }
}
