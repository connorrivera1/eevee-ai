import { describe, expect, it } from "vitest";
import {
  createPresentationControllerState,
  isSceneDominant,
  isSceneRenderable,
  presentationControllerReducer,
  selectRenderableSceneIds,
  type PresentationControllerState,
} from "./presentationController";
import { buildProjectStatusPresentationPlan } from "./presentationPlanner";
import { projectStatusBriefingFixture } from "./presentationTestFixture";

function expectAtMostOneDominant(
  state: PresentationControllerState,
): void {
  expect(
    Object.values(state.sceneStates).filter(isSceneDominant),
  ).toHaveLength(state.activeSceneId === null ? 0 : 1);
}

describe("presentation lifecycle controller", () => {
  it("keeps queued scenes hidden and one narrated scene dominant", () => {
    const plan = buildProjectStatusPresentationPlan(
      projectStatusBriefingFixture(),
    );
    let state = createPresentationControllerState(plan);

    expect(new Set(Object.values(state.sceneStates))).toEqual(
      new Set(["queued"]),
    );
    expect(selectRenderableSceneIds(state)).toEqual([]);
    expect(isSceneRenderable("queued")).toBe(false);

    state = presentationControllerReducer(state, {
      type: "present_scene",
      sceneId: "scene:process-health",
    });
    expect(state.runState).toBe("presenting");
    expect(state.activeSceneId).toBe("scene:process-health");
    expect(state.sceneStates["scene:process-health"]).toBe("active");
    expect(selectRenderableSceneIds(state)).toEqual([
      "scene:process-health",
    ]);
    expectAtMostOneDominant(state);

    state = presentationControllerReducer(state, {
      type: "present_scene",
      sceneId: "scene:goal-progress",
    });
    expect(state.activeSceneId).toBe("scene:goal-progress");
    expect(state.sceneStates["scene:process-health"]).toBe(
      "backgrounded",
    );
    expect(state.sceneStates["scene:goal-progress"]).toBe("active");
    expect(state.sceneStates["scene:evidence"]).toBe("queued");
    expectAtMostOneDominant(state);

    state = presentationControllerReducer(state, {
      type: "focus_scene",
      sceneId: "scene:evidence",
    });
    expect(state.activeSceneId).toBe("scene:evidence");
    expect(state.focusedSceneId).toBe("scene:evidence");
    expect(state.sceneStates["scene:goal-progress"]).toBe(
      "backgrounded",
    );
    expect(state.sceneStates["scene:evidence"]).toBe("focused");
    expectAtMostOneDominant(state);

    state = presentationControllerReducer(state, {
      type: "show_overview",
    });
    expect(state.focusedSceneId).toBeNull();
    expect(state.activeSceneId).toBe("scene:evidence");
    expect(state.sceneStates["scene:evidence"]).toBe("active");
    expectAtMostOneDominant(state);
  });

  it("queues narration while paused and backgrounds the prior scene on resume", () => {
    const plan = buildProjectStatusPresentationPlan(
      projectStatusBriefingFixture(),
    );
    let state = createPresentationControllerState(plan);
    state = presentationControllerReducer(state, {
      type: "present_scene",
      sceneId: "scene:process-health",
    });
    state = presentationControllerReducer(state, { type: "pause" });
    state = presentationControllerReducer(state, {
      type: "present_scene",
      sceneId: "scene:goal-progress",
    });

    expect(state.activeSceneId).toBe("scene:process-health");
    expect(state.pendingSceneId).toBe("scene:goal-progress");

    state = presentationControllerReducer(state, { type: "resume" });

    expect(state.activeSceneId).toBe("scene:goal-progress");
    expect(state.pendingSceneId).toBeNull();
    expect(state.sceneStates["scene:process-health"]).toBe(
      "backgrounded",
    );
    expectAtMostOneDominant(state);
  });

  it("exits visible scenes on completion, removes queued scenes, then settles cleanly", () => {
    const plan = buildProjectStatusPresentationPlan(
      projectStatusBriefingFixture(),
    );
    let state = createPresentationControllerState(plan);
    state = presentationControllerReducer(state, {
      type: "present_scene",
      sceneId: "scene:process-health",
    });
    state = presentationControllerReducer(state, {
      type: "present_scene",
      sceneId: "scene:goal-progress",
    });
    state = presentationControllerReducer(state, { type: "complete_run" });

    expect(state.runState).toBe("exiting");
    expect(state.exitReason).toBe("completed");
    expect(state.interrupted).toBe(false);
    expect(state.activeSceneId).toBeNull();
    expect(state.sceneStates["scene:process-health"]).toBe("exiting");
    expect(state.sceneStates["scene:goal-progress"]).toBe("exiting");
    expect(state.sceneStates["scene:evidence"]).toBe("removed");
    expect(selectRenderableSceneIds(state)).toEqual([
      "scene:process-health",
      "scene:goal-progress",
    ]);

    state = presentationControllerReducer(state, { type: "finish_exit" });

    expect(state.runState).toBe("settled");
    expect(new Set(Object.values(state.sceneStates))).toEqual(
      new Set(["removed"]),
    );
    expect(selectRenderableSceneIds(state)).toEqual([]);

    state = presentationControllerReducer(state, {
      type: "reset_run",
      plan,
    });
    expect(state.runState).toBe("ready");
    expect(state.exitReason).toBeNull();
    expect(new Set(Object.values(state.sceneStates))).toEqual(
      new Set(["queued"]),
    );
  });

  it("treats interruption as terminal and keeps its exit reason", () => {
    const plan = buildProjectStatusPresentationPlan(
      projectStatusBriefingFixture(),
    );
    let state = createPresentationControllerState(plan);
    state = presentationControllerReducer(state, {
      type: "present_scene",
      sceneId: "scene:process-health",
    });
    state = presentationControllerReducer(state, {
      type: "interrupt_run",
    });

    expect(state.runState).toBe("exiting");
    expect(state.exitReason).toBe("interrupted");
    expect(state.interrupted).toBe(true);
    expect(state.activeSceneId).toBeNull();
    expect(state.sceneStates["scene:process-health"]).toBe("exiting");
    expect(state.sceneStates["scene:goal-progress"]).toBe("removed");

    const lateCompletion = presentationControllerReducer(state, {
      type: "complete_run",
    });
    expect(lateCompletion).toBe(state);
    expect(lateCompletion.exitReason).toBe("interrupted");
  });

  it("dismisses scenes and runs without leaving renderable state", () => {
    const plan = buildProjectStatusPresentationPlan(
      projectStatusBriefingFixture(),
    );
    let state = createPresentationControllerState(plan);
    state = presentationControllerReducer(state, {
      type: "present_scene",
      sceneId: "scene:evidence",
    });
    state = presentationControllerReducer(state, {
      type: "toggle_pin",
      sceneId: "scene:evidence",
    });
    state = presentationControllerReducer(state, {
      type: "dismiss_scene",
      sceneId: "scene:evidence",
    });

    expect(state.sceneStates["scene:evidence"]).toBe("dismissed");
    expect(state.pinnedSceneIds).not.toContain("scene:evidence");

    state = presentationControllerReducer(state, { type: "dismiss_run" });
    expect(state.runState).toBe("dismissed");
    expect(state.dismissed).toBe(true);
    expect(new Set(Object.values(state.sceneStates))).toEqual(
      new Set(["dismissed"]),
    );
    expect(selectRenderableSceneIds(state)).toEqual([]);
  });
});
