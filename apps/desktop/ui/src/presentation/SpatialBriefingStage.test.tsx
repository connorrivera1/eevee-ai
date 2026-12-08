import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import { SpatialBriefingStage } from "./SpatialBriefingStage";
import { buildProjectStatusPresentationPlan } from "./presentationPlanner";
import { SpatialScene, type SpatialPresentationScene } from "./SpatialScene";
import { projectStatusBriefingFixture } from "./presentationTestFixture";

function fixture() {
  const plan = buildProjectStatusPresentationPlan(
    projectStatusBriefingFixture(),
  );
  return {
    plan,
    claimsById: new Map(plan.claims.map((claim) => [claim.id, claim])),
    evidenceById: new Map(
      plan.evidence.map((evidence) => [evidence.id, evidence]),
    ),
  };
}

function spatialScene(
  scene: SpatialPresentationScene,
  dominant: boolean,
  receipt: Parameters<typeof SpatialScene>[0]["supportingViewReceipt"] = null,
) {
  const { plan, claimsById, evidenceById } = fixture();
  return renderToStaticMarkup(
    <SpatialScene
      scene={scene}
      lifecycle={dominant ? "active" : "backgrounded"}
      dominant={dominant}
      claimsById={claimsById}
      evidenceById={evidenceById}
      supportingView={plan.supportingViews.find(
        (request) => request.sceneId === scene.id,
      )}
      supportingViewReceipt={receipt}
      onActivate={vi.fn()}
      onOpenSupportingView={vi.fn()}
    />,
  );
}

describe("spatial project briefing", () => {
  it("keeps every queued scene absent from the default canvas", () => {
    const { plan } = fixture();
    const html = renderToStaticMarkup(
      <SpatialBriefingStage
        plan={plan}
        supportingViewPreferred={false}
        onInterruptSpeech={vi.fn()}
        onOpenSupportingView={vi.fn()}
      />,
    );

    expect(html).toContain("spatial-briefing-stage");
    expect(html).toContain("Project briefing ready.");
    expect(html).not.toContain("spatial-scene is-");
    expect(html).not.toContain("Project evidence graph");
    expect(html).not.toContain("Pause visuals");
    expect(html).not.toContain("Overview");
    expect(html).not.toContain("Dismiss briefing");
    expect(html).not.toContain("Interrupt speech");
  });

  it("expands one health scene with a summary before observed details", () => {
    const { plan } = fixture();
    const scene = plan.scenes.find(
      (candidate): candidate is SpatialPresentationScene =>
        candidate.type === "process_health",
    );
    expect(scene).toBeDefined();
    const html = spatialScene(scene!, true);

    expect(html).toContain("is-dominant");
    expect(html).toContain("2 observed signals");
    expect(html).toContain("The canonical Eevee repository is available.");
    expect(html).toContain("Verified");
    expect(html).not.toContain("Focus");
    expect(html).not.toContain("Dismiss scene");
  });

  it("collapses a backgrounded scene to a compact, focusable node", () => {
    const { plan } = fixture();
    const scene = plan.scenes.find(
      (candidate): candidate is SpatialPresentationScene =>
        candidate.type === "goal_progress",
    );
    expect(scene).toBeDefined();
    const html = spatialScene(scene!, false);

    expect(html).toContain('class="spatial-scene spatial-scene--goal_progress');
    expect(html).toContain("is-compact");
    expect(html).toContain("1/2 passed");
    expect(html).toContain('aria-label="Focus Build status');
    expect(html).not.toContain("Build stages");
    expect(html).not.toContain("No result reported");
  });

  it("preserves the evidence action and labels approval honestly", () => {
    const { plan } = fixture();
    const scene = plan.scenes.find(
      (candidate): candidate is SpatialPresentationScene =>
        candidate.type === "evidence_card",
    );
    expect(scene).toBeDefined();
    const html = spatialScene(scene!, true, {
      schemaVersion: "eevee.project_health_resource_reveal/v1",
      resourceId: "eevee_project_health_report",
      status: "awaiting_approval",
      application: "Finder",
      finderRequestAccepted: false,
      exactSelectionVerified: false,
      resourceSha256: null,
      detail: "Owner approval is required before opening Finder.",
    });

    expect(html).toContain("Open Eevee Project Health Report");
    expect(html).toContain(
      "Waiting for your approval; Finder has not opened.",
    );
    expect(html).not.toContain("exact report selection verified.");
    expect(html).toContain("Project health report is present and current.");
    expect(html).not.toContain("dangerouslySetInnerHTML");
  });
});
