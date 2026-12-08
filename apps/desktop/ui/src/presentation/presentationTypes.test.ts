import { describe, expect, it } from "vitest";
import { buildProjectStatusPresentationPlan } from "./presentationPlanner";
import { projectStatusBriefingFixture } from "./presentationTestFixture";
import { parsePresentationPlan } from "./presentationTypes";

describe("presentation plan validation", () => {
  it("rejects unsupported scenes and executable payload fields", () => {
    const plan = buildProjectStatusPresentationPlan(
      projectStatusBriefingFixture(),
    );
    const unsupported = structuredClone(plan);
    (unsupported.scenes[0] as { type: string }).type = "custom_html";
    expect(() => parsePresentationPlan(unsupported)).toThrow(
      "expected one of",
    );

    const executable = structuredClone(plan) as unknown as {
      scenes: Array<{ data: Record<string, unknown> }>;
    };
    executable.scenes[0].data.dangerouslySetInnerHTML = {
      __html: "<script />",
    };
    expect(() => parsePresentationPlan(executable)).toThrow(
      "executable presentation fields are forbidden",
    );
  });

  it("requires complete evidence and scene-scoped narration", () => {
    const plan = buildProjectStatusPresentationPlan(
      projectStatusBriefingFixture(),
    );
    const missingEvidence = structuredClone(plan);
    missingEvidence.claims[0].evidenceIds = ["evidence:missing"];
    expect(() => parsePresentationPlan(missingEvidence)).toThrow(
      "unknown reference",
    );

    const crossSceneNarration = structuredClone(plan);
    const progressNarration = crossSceneNarration.narration.find(
      (segment) => segment.sceneId === "scene:goal-progress",
    );
    expect(progressNarration).toBeDefined();
    if (progressNarration !== undefined) {
      progressNarration.claimIds = ["claim:runtime"];
    }
    expect(() => parsePresentationPlan(crossSceneNarration)).toThrow(
      "unknown reference",
    );
  });

  it("requires a revision for a cancellable goal", () => {
    const plan = buildProjectStatusPresentationPlan(
      projectStatusBriefingFixture(),
    );
    const cancellable = structuredClone(plan);
    const progress = cancellable.scenes.find(
      (scene) => scene.type === "goal_progress",
    );
    expect(progress?.type).toBe("goal_progress");
    if (progress?.type === "goal_progress") {
      progress.data.canCancel = true;
      progress.data.revision = null;
    }
    expect(() => parsePresentationPlan(cancellable)).toThrow(
      "cancellable goal requires a revision",
    );
  });
});
