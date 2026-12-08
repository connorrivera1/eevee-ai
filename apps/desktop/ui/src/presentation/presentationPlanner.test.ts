import { describe, expect, it } from "vitest";
import {
  buildProjectStatusPresentationPlan,
  isStatusBriefingIntent,
  parseEeveeProjectStatusBriefing,
  parseProjectHealthResourceRevealReceipt,
} from "./presentationPlanner";
import { projectStatusBriefingFixture } from "./presentationTestFixture";

describe("presentation planner", () => {
  it("strictly parses the backend status briefing contract", () => {
    const briefing = parseEeveeProjectStatusBriefing(
      projectStatusBriefingFixture(),
    );

    expect(briefing.schemaVersion).toBe(
      "eevee.project_status_briefing/v1",
    );
    expect(briefing.buildReport.stages[1].summary).toBeNull();
  });

  it("rejects drifted schemas and unknown executable fields", () => {
    const wrongSchema = structuredClone(projectStatusBriefingFixture());
    (wrongSchema as { schema_version: string }).schema_version = "v2";
    expect(() => parseEeveeProjectStatusBriefing(wrongSchema)).toThrow(
      "schema_version",
    );

    const extraField = structuredClone(projectStatusBriefingFixture());
    (
      extraField as {
        build_report: Record<string, unknown>;
      }
    ).build_report.html = "<strong>unsafe</strong>";
    expect(() => parseEeveeProjectStatusBriefing(extraField)).toThrow(
      "unknown field",
    );
  });

  it("derives every scene and narration segment from scoped claims and evidence", () => {
    const plan = buildProjectStatusPresentationPlan(
      projectStatusBriefingFixture(),
    );
    const evidenceIds = new Set(plan.evidence.map((evidence) => evidence.id));
    const claimIds = new Set(plan.claims.map((claim) => claim.id));
    const sceneById = new Map(plan.scenes.map((scene) => [scene.id, scene]));

    expect(plan.scenes.map((scene) => scene.type)).toEqual([
      "process_health",
      "goal_progress",
      "evidence_card",
    ]);
    expect(plan.scenes.map((scene) => scene.id)).toEqual([
      "scene:process-health",
      "scene:goal-progress",
      "scene:evidence",
    ]);
    expect(plan.narration.map((segment) => segment.sceneId)).toEqual([
      "scene:process-health",
      "scene:goal-progress",
      "scene:evidence",
    ]);
    expect(plan.scenes[0].claimIds).not.toContain("claim:build");
    for (const claim of plan.claims) {
      expect(claim.evidenceIds.length).toBeGreaterThan(0);
      expect(claim.evidenceIds.every((id) => evidenceIds.has(id))).toBe(true);
    }
    for (const scene of plan.scenes) {
      expect(scene.claimIds.every((id) => claimIds.has(id))).toBe(true);
    }
    for (const segment of plan.narration) {
      const scene = sceneById.get(segment.sceneId);
      expect(scene).toBeDefined();
      expect(
        segment.claimIds.every((claimId) => scene?.claimIds.includes(claimId)),
      ).toBe(true);
    }

    const artifactEvidence = plan.evidence.filter(
      (evidence) => evidence.artifactAvailable,
    );
    expect(artifactEvidence.map((evidence) => evidence.id)).toEqual([
      "evidence:health-report",
    ]);
    expect(plan.supportingViews[0].evidenceIds).toEqual([
      "evidence:health-report",
    ]);
  });

  it("omits build progress when no real build stages were observed", () => {
    const withoutBuildProgress = structuredClone(
      projectStatusBriefingFixture(),
    ) as {
      build_report: {
        source_status: null;
        stages: unknown[];
      };
    };
    withoutBuildProgress.build_report.source_status = null;
    withoutBuildProgress.build_report.stages = [];

    const plan = buildProjectStatusPresentationPlan(withoutBuildProgress);

    expect(plan.scenes.map((scene) => scene.id)).toEqual([
      "scene:process-health",
      "scene:evidence",
    ]);
    expect(plan.narration.map((segment) => segment.sceneId)).toEqual([
      "scene:process-health",
      "scene:evidence",
    ]);
    expect(plan.scenes[0].claimIds).toContain("claim:build");
    expect(plan.relationships).toEqual([
      expect.objectContaining({
        fromSceneId: "scene:process-health",
        toSceneId: "scene:evidence",
      }),
    ]);
  });

  it("uses an exact, narrow intent allowlist", () => {
    for (const phrase of [
      "status briefing",
      "project briefing",
      "project status briefing",
      "eevee status briefing",
      "give me a status briefing",
      "give me a project briefing",
      "brief me on Eevee status",
      "brief me on project status",
    ]) {
      expect(isStatusBriefingIntent(phrase)).toBe(true);
    }
    expect(isStatusBriefingIntent("what is the status of my delivery")).toBe(
      false,
    );
    expect(isStatusBriefingIntent("brief me on everything")).toBe(false);
  });

  it("strictly parses Finder reveal receipts", () => {
    const receipt = parseProjectHealthResourceRevealReceipt({
      schema_version: "eevee.project_health_resource_reveal/v1",
      resource_id: "eevee_project_health_report",
      status: "opened_verified",
      application: "Finder",
      finder_request_accepted: true,
      exact_selection_verified: true,
      resource_sha256: "report-digest",
      detail: "Finder selected the exact report.",
    });
    expect(receipt.exactSelectionVerified).toBe(true);

    const awaitingApproval = parseProjectHealthResourceRevealReceipt({
      schema_version: "eevee.project_health_resource_reveal/v1",
      resource_id: "eevee_project_health_report",
      status: "awaiting_approval",
      application: "Finder",
      finder_request_accepted: false,
      exact_selection_verified: false,
      resource_sha256: "report-digest",
      detail: "Waiting for owner approval.",
    });
    expect(awaitingApproval.status).toBe("awaiting_approval");
    expect(awaitingApproval.finderRequestAccepted).toBe(false);

    expect(() =>
      parseProjectHealthResourceRevealReceipt({
        schema_version: "eevee.project_health_resource_reveal/v1",
        resource_id: "eevee_project_health_report",
        status: "awaiting_approval",
        application: "Finder",
        finder_request_accepted: true,
        exact_selection_verified: false,
        resource_sha256: "report-digest",
        detail: "Contradictory approval state.",
      }),
    ).toThrow("awaiting_approval");

    expect(() =>
      parseProjectHealthResourceRevealReceipt({
        schema_version: "eevee.project_health_resource_reveal/v1",
        resource_id: "eevee_project_health_report",
        status: "opened_verified",
        application: "Browser",
        finder_request_accepted: true,
        exact_selection_verified: true,
        resource_sha256: "report-digest",
        detail: "Wrong application.",
      }),
    ).toThrow("application");
  });
});
