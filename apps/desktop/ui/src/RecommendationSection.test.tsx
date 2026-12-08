import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import { RecommendationSection } from "./RecommendationSection";
import type {
  RecommendationCallbacks,
  RecommendationEvaluationStatus,
  RecommendationView,
} from "./RecommendationSection";
import {
  dispatchRecommendationAction,
  recommendationActionDisabledReason,
} from "./recommendationModel";

const NOW_UNIX_MS = 10_000;

function recommendation(
  overrides: Partial<RecommendationView> = {},
): RecommendationView {
  return {
    recommendation_id: "recommendation-1",
    rank: 1,
    title: "Verify the failed build",
    summary: "Re-run the relevant target before making another source change.",
    rationale: "The latest direct build evidence is a failure.",
    confidence: "high",
    urgency: "high",
    category: "app_health",
    expected_benefit: "Separates an active build failure from stale diagnostics.",
    risk: "Consumes local build time without changing source.",
    status: "active",
    approval_requirement: "not_required",
    evidence: [
      {
        evidence_id: "evidence-direct",
        source: "Xcode build log",
        summary: "The selected target exited with status 65.",
        basis: "direct",
        observed_at_unix_ms: 9_000,
      },
    ],
    allowed_actions: [
      "accept",
      "reject",
      "dismiss",
      "execute",
      "show_evidence",
    ],
    created_at_unix_ms: 8_000,
    expires_at_unix_ms: 20_000,
    ...overrides,
  };
}

function callbacks(): RecommendationCallbacks {
  return {
    onAccept: vi.fn(),
    onReject: vi.fn(),
    onDismiss: vi.fn(),
    onExecute: vi.fn(),
    onShowEvidence: vi.fn(),
  };
}

function renderSection({
  recommendations = [recommendation()],
  evaluationStatus = "recommendations_available",
  disabled = false,
}: {
  recommendations?: RecommendationView[];
  evaluationStatus?: RecommendationEvaluationStatus;
  disabled?: boolean;
} = {}): string {
  return renderToStaticMarkup(
    <RecommendationSection
      recommendations={recommendations}
      evaluation={{ status: evaluationStatus }}
      nowUnixMs={NOW_UNIX_MS}
      disabled={disabled}
      onProactivityChange={vi.fn()}
      {...callbacks()}
    />,
  );
}

describe("RecommendationSection", () => {
  it("renders ranked, evidence-backed recommendations inside the intel drawer surface", () => {
    const lowerRanked = recommendation({
      recommendation_id: "recommendation-2",
      rank: 2,
      title: "Review deployment health",
      confidence: "medium",
      urgency: "high",
      category: "reliability",
      approval_requirement: "required",
      evidence: [
        {
          evidence_id: "evidence-inferred-newer",
          source: "Deployment summary",
          summary: "Recent latency correlates with the latest deployment.",
          basis: "inferred",
          observed_at_unix_ms: 9_900,
        },
        {
          evidence_id: "evidence-direct-older",
          source: "Production health check",
          summary: "The health endpoint returned an error.",
          basis: "direct",
          observed_at_unix_ms: 9_100,
        },
      ],
    });
    const higherRanked = recommendation({
      recommendation_id: "recommendation-1",
      rank: 1,
      title: "Verify the failed build",
    });

    const html = renderSection({
      recommendations: [lowerRanked, higherRanked],
    });

    expect(html).toContain(
      'class="drawer-section recommendation-section"',
    );
    expect(html.indexOf("Verify the failed build")).toBeLessThan(
      html.indexOf("Review deployment health"),
    );
    expect(html).toContain("#1");
    expect(html).toContain("Reliability · High urgency · Medium confidence");
    expect(html).toContain("Production health check");
    expect(html).toContain("The health endpoint returned an error.");
    expect(html).toContain("Direct · 2 evidence records");
    expect(html).toContain("Expected benefit");
    expect(html).toContain("Risk");
    expect(html).toContain("Approval required");
    expect(html).toContain("Accept");
    expect(html).toContain("Reject");
    expect(html).toContain("Dismiss");
    expect(html).toContain("Execute");
    expect(html).toContain("Show Evidence");
  });

  it("defaults proactivity to chief of staff", () => {
    const html = renderSection();

    expect(html).toContain('aria-label="Recommendation proactivity"');
    expect(html).toContain(
      '<option value="chief_of_staff" selected="">Chief Of Staff</option>',
    );
  });

  it.each([
    ["accept", "onAccept"],
    ["reject", "onReject"],
    ["dismiss", "onDismiss"],
    ["execute", "onExecute"],
    ["show_evidence", "onShowEvidence"],
  ] as const)("routes %s only to its matching callback", async (action, callback) => {
    const handlers = callbacks();

    await dispatchRecommendationAction(
      action,
      "recommendation-exact",
      handlers,
    );

    expect(handlers[callback]).toHaveBeenCalledOnce();
    expect(handlers[callback]).toHaveBeenCalledWith("recommendation-exact");
    for (const [name, handler] of Object.entries(handlers)) {
      if (name !== callback) expect(handler).not.toHaveBeenCalled();
    }
  });

  it("fails closed for expired and explicitly disabled recommendations", () => {
    const expired = recommendation({
      expires_at_unix_ms: NOW_UNIX_MS,
    });
    const disabled = recommendation({
      recommendation_id: "recommendation-disabled",
      rank: 2,
      title: "Wait for a current credential",
      disabled_reason: "The required credential is unavailable.",
    });

    const html = renderSection({ recommendations: [expired, disabled] });

    expect(html).toContain('data-expired="true"');
    expect(html).toContain("Recommendation expired");
    expect(html).toContain("This recommendation can no longer be acted on.");
    expect(html).toContain("The required credential is unavailable.");
    expect(html).toContain('title="This recommendation has expired."');
    expect(html).toContain(
      'title="The required credential is unavailable."',
    );
  });

  it("does not enable show-evidence when no evidence was recorded", () => {
    const withoutEvidence = recommendation({
      evidence: [],
      allowed_actions: ["show_evidence"],
    });

    expect(
      recommendationActionDisabledReason(
        withoutEvidence,
        "show_evidence",
        NOW_UNIX_MS,
        false,
      ),
    ).toBe("No supporting evidence is available.");
    expect(renderSection({ recommendations: [withoutEvidence] })).toContain(
      'title="No supporting evidence is available."',
    );
  });

  it.each([
    [
      "no_meaningful_recommendation",
      "No meaningful recommendation at this time.",
    ],
    [
      "insufficient_data",
      "Insufficient verified data to make a recommendation.",
    ],
    [
      "evaluation_failed",
      "Recommendation evaluation failed. No recommendation was invented.",
    ],
  ] as const)("renders the honest %s empty state", (status, message) => {
    const html = renderSection({
      recommendations: [],
      evaluationStatus: status,
    });

    expect(html).toContain(message);
    expect(html).toContain('role="status"');
  });

  it("disables recommendation and proactivity controls when the section is unavailable", () => {
    const html = renderSection({ disabled: true });

    expect(html).toContain(
      'title="Recommendation controls are temporarily unavailable."',
    );
    expect(html.match(/disabled=""/g)?.length).toBe(6);
  });
});
