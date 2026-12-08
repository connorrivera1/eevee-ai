import type { PresentationPlan } from "./presentationTypes";

export type SceneLifecycle =
  | "queued"
  | "entering"
  | "active"
  | "backgrounded"
  | "focused"
  | "exiting"
  | "removed"
  | "dismissed"
  | "failed";

export type PresentationRunState =
  | "ready"
  | "presenting"
  | "exiting"
  | "settled"
  | "failed"
  | "dismissed";

export type PresentationExitReason = "completed" | "interrupted";

export interface PresentationControllerState {
  planId: string | null;
  runState: PresentationRunState;
  exitReason: PresentationExitReason | null;
  paused: boolean;
  overview: boolean;
  interrupted: boolean;
  dismissed: boolean;
  activeSceneId: string | null;
  pendingSceneId: string | null;
  focusedSceneId: string | null;
  pinnedSceneIds: string[];
  sceneStates: Record<string, SceneLifecycle>;
}

export type PresentationControllerAction =
  | { type: "load_plan"; plan: PresentationPlan }
  | { type: "present_scene"; sceneId: string }
  | { type: "pause" }
  | { type: "resume" }
  | { type: "show_overview" }
  | { type: "focus_scene"; sceneId: string }
  | { type: "toggle_pin"; sceneId: string }
  | { type: "dismiss_scene"; sceneId: string }
  | { type: "complete_run" }
  | { type: "interrupt_run" }
  | { type: "interrupt_speech" }
  | { type: "finish_exit" }
  | { type: "reset_run"; plan: PresentationPlan }
  | { type: "fail_scene"; sceneId: string }
  | { type: "dismiss_run" };

const renderableSceneLifecycles = new Set<SceneLifecycle>([
  "entering",
  "active",
  "backgrounded",
  "focused",
  "exiting",
  "failed",
]);

const dominantSceneLifecycles = new Set<SceneLifecycle>([
  "entering",
  "active",
  "focused",
]);

export function isSceneRenderable(lifecycle: SceneLifecycle): boolean {
  return renderableSceneLifecycles.has(lifecycle);
}

export function isSceneDominant(lifecycle: SceneLifecycle): boolean {
  return dominantSceneLifecycles.has(lifecycle);
}

export function selectRenderableSceneIds(
  state: PresentationControllerState,
): string[] {
  return Object.entries(state.sceneStates)
    .filter(([, lifecycle]) => isSceneRenderable(lifecycle))
    .map(([sceneId]) => sceneId);
}

export function createPresentationControllerState(
  plan?: PresentationPlan,
): PresentationControllerState {
  return {
    planId: plan?.id ?? null,
    runState: "ready",
    exitReason: null,
    paused: false,
    overview: false,
    interrupted: false,
    dismissed: false,
    activeSceneId: null,
    pendingSceneId: null,
    focusedSceneId: null,
    pinnedSceneIds: [],
    sceneStates: Object.fromEntries(
      (plan?.scenes ?? []).map((scene) => [scene.id, "queued" as const]),
    ),
  };
}

function hasScene(
  state: PresentationControllerState,
  sceneId: string,
): boolean {
  return Object.prototype.hasOwnProperty.call(state.sceneStates, sceneId);
}

function canPresentScene(lifecycle: SceneLifecycle): boolean {
  return (
    lifecycle !== "removed" &&
    lifecycle !== "dismissed" &&
    lifecycle !== "failed" &&
    lifecycle !== "exiting"
  );
}

function backgroundDominantScenes(
  sceneStates: Record<string, SceneLifecycle>,
  exceptSceneId: string,
): Record<string, SceneLifecycle> {
  return Object.fromEntries(
    Object.entries(sceneStates).map(([sceneId, lifecycle]) => [
      sceneId,
      sceneId !== exceptSceneId && isSceneDominant(lifecycle)
        ? "backgrounded"
        : lifecycle,
    ]),
  );
}

function presentScene(
  state: PresentationControllerState,
  sceneId: string,
): PresentationControllerState {
  if (
    !hasScene(state, sceneId) ||
    !canPresentScene(state.sceneStates[sceneId]) ||
    state.runState === "exiting" ||
    state.runState === "settled" ||
    state.runState === "dismissed"
  ) {
    return state;
  }
  if (state.paused) {
    return { ...state, pendingSceneId: sceneId };
  }
  const sceneStates = backgroundDominantScenes(
    state.sceneStates,
    sceneId,
  );
  sceneStates[sceneId] =
    state.focusedSceneId === sceneId ? "focused" : "active";
  return {
    ...state,
    runState: "presenting",
    exitReason: null,
    overview: false,
    interrupted: false,
    activeSceneId: sceneId,
    pendingSceneId: null,
    focusedSceneId:
      state.focusedSceneId === sceneId ? sceneId : null,
    sceneStates,
  };
}

function beginExit(
  state: PresentationControllerState,
  reason: PresentationExitReason,
): PresentationControllerState {
  if (
    state.runState === "exiting" ||
    state.runState === "settled" ||
    state.runState === "dismissed"
  ) {
    return state;
  }
  const sceneStates = Object.fromEntries(
    Object.entries(state.sceneStates).map(([sceneId, lifecycle]) => {
      if (isSceneRenderable(lifecycle)) {
        return [sceneId, "exiting" as const];
      }
      if (lifecycle === "queued") {
        return [sceneId, "removed" as const];
      }
      return [sceneId, lifecycle];
    }),
  );
  return {
    ...state,
    runState: "exiting",
    exitReason: reason,
    paused: true,
    overview: false,
    interrupted: reason === "interrupted",
    activeSceneId: null,
    pendingSceneId: null,
    focusedSceneId: null,
    pinnedSceneIds: [],
    sceneStates,
  };
}

export function presentationControllerReducer(
  state: PresentationControllerState,
  action: PresentationControllerAction,
): PresentationControllerState {
  switch (action.type) {
    case "load_plan":
      return createPresentationControllerState(action.plan);
    case "reset_run":
      return createPresentationControllerState(action.plan);
    case "present_scene":
      return presentScene(state, action.sceneId);
    case "pause":
      return state.paused ||
        (state.runState !== "ready" && state.runState !== "presenting")
        ? state
        : { ...state, paused: true };
    case "resume": {
      if (
        state.runState !== "ready" &&
        state.runState !== "presenting"
      ) {
        return state;
      }
      const resumed = { ...state, paused: false };
      return state.pendingSceneId === null
        ? resumed
        : presentScene(resumed, state.pendingSceneId);
    }
    case "show_overview": {
      if (state.runState !== "presenting") {
        return state;
      }
      const sceneStates = { ...state.sceneStates };
      if (
        state.focusedSceneId !== null &&
        sceneStates[state.focusedSceneId] === "focused"
      ) {
        sceneStates[state.focusedSceneId] = "active";
      }
      return {
        ...state,
        overview: true,
        activeSceneId: state.focusedSceneId ?? state.activeSceneId,
        focusedSceneId: null,
        sceneStates,
      };
    }
    case "focus_scene": {
      if (
        !hasScene(state, action.sceneId) ||
        !canPresentScene(state.sceneStates[action.sceneId]) ||
        state.runState === "exiting" ||
        state.runState === "settled" ||
        state.runState === "dismissed"
      ) {
        return state;
      }
      const sceneStates = backgroundDominantScenes(
        state.sceneStates,
        action.sceneId,
      );
      sceneStates[action.sceneId] = "focused";
      return {
        ...state,
        runState: "presenting",
        overview: false,
        activeSceneId: action.sceneId,
        focusedSceneId: action.sceneId,
        sceneStates,
      };
    }
    case "toggle_pin": {
      if (
        !hasScene(state, action.sceneId) ||
        !isSceneRenderable(state.sceneStates[action.sceneId]) ||
        state.runState === "exiting"
      ) {
        return state;
      }
      const pinned = state.pinnedSceneIds.includes(action.sceneId);
      return {
        ...state,
        pinnedSceneIds: pinned
          ? state.pinnedSceneIds.filter((sceneId) => sceneId !== action.sceneId)
          : [...state.pinnedSceneIds, action.sceneId],
      };
    }
    case "dismiss_scene": {
      if (
        !hasScene(state, action.sceneId) ||
        state.sceneStates[action.sceneId] === "dismissed" ||
        state.sceneStates[action.sceneId] === "removed"
      ) {
        return state;
      }
      return {
        ...state,
        activeSceneId:
          state.activeSceneId === action.sceneId
            ? null
            : state.activeSceneId,
        pendingSceneId:
          state.pendingSceneId === action.sceneId
            ? null
            : state.pendingSceneId,
        focusedSceneId:
          state.focusedSceneId === action.sceneId
            ? null
            : state.focusedSceneId,
        pinnedSceneIds: state.pinnedSceneIds.filter(
          (sceneId) => sceneId !== action.sceneId,
        ),
        sceneStates: {
          ...state.sceneStates,
          [action.sceneId]: "dismissed",
        },
      };
    }
    case "complete_run":
      return beginExit(state, "completed");
    case "interrupt_run":
    case "interrupt_speech":
      return beginExit(state, "interrupted");
    case "finish_exit": {
      if (state.runState !== "exiting") {
        return state;
      }
      return {
        ...state,
        runState: "settled",
        paused: false,
        activeSceneId: null,
        pendingSceneId: null,
        focusedSceneId: null,
        sceneStates: Object.fromEntries(
          Object.entries(state.sceneStates).map(([sceneId, lifecycle]) => [
            sceneId,
            lifecycle === "dismissed" ? lifecycle : ("removed" as const),
          ]),
        ),
      };
    }
    case "fail_scene":
      if (
        !hasScene(state, action.sceneId) ||
        state.runState === "exiting" ||
        state.runState === "settled" ||
        state.runState === "dismissed"
      ) {
        return state;
      }
      return {
        ...state,
        runState: "failed",
        activeSceneId:
          state.activeSceneId === action.sceneId
            ? null
            : state.activeSceneId,
        focusedSceneId:
          state.focusedSceneId === action.sceneId
            ? null
            : state.focusedSceneId,
        sceneStates: { ...state.sceneStates, [action.sceneId]: "failed" },
      };
    case "dismiss_run":
      return {
        ...state,
        runState: "dismissed",
        exitReason: null,
        dismissed: true,
        paused: true,
        activeSceneId: null,
        pendingSceneId: null,
        focusedSceneId: null,
        pinnedSceneIds: [],
        sceneStates: Object.fromEntries(
          Object.keys(state.sceneStates).map((sceneId) => [
            sceneId,
            "dismissed" as const,
          ]),
        ),
      };
  }
}
