import { useCallback, useEffect, useReducer } from "react";
import {
  createPresentationControllerState,
  presentationControllerReducer,
  type PresentationControllerState,
} from "./presentationController";
import type { PresentationPlan } from "./presentationTypes";

export interface PresentationController {
  state: PresentationControllerState;
  pause: () => void;
  resume: () => void;
  showOverview: () => void;
  focusScene: (sceneId: string) => void;
  togglePin: (sceneId: string) => void;
  dismissScene: (sceneId: string) => void;
  interruptSpeech: () => void;
  completeRun: () => void;
  finishExit: () => void;
  resetRun: () => void;
  dismissRun: () => void;
}

export function usePresentationController(
  plan: PresentationPlan,
  narrationSceneId?: string,
  narrationInterrupted = false,
  narrationCompleted = false,
): PresentationController {
  const [state, dispatch] = useReducer(
    presentationControllerReducer,
    plan,
    createPresentationControllerState,
  );

  useEffect(() => {
    dispatch({ type: "load_plan", plan });
  }, [plan]);

  useEffect(() => {
    if (narrationSceneId !== undefined) {
      dispatch({ type: "present_scene", sceneId: narrationSceneId });
    }
  }, [narrationSceneId]);

  useEffect(() => {
    if (narrationInterrupted) {
      dispatch({ type: "interrupt_run" });
    }
  }, [narrationInterrupted]);

  useEffect(() => {
    if (narrationCompleted) {
      dispatch({ type: "complete_run" });
    }
  }, [narrationCompleted]);

  const pause = useCallback(() => dispatch({ type: "pause" }), []);
  const resume = useCallback(() => dispatch({ type: "resume" }), []);
  const showOverview = useCallback(
    () => dispatch({ type: "show_overview" }),
    [],
  );
  const focusScene = useCallback(
    (sceneId: string) => dispatch({ type: "focus_scene", sceneId }),
    [],
  );
  const togglePin = useCallback(
    (sceneId: string) => dispatch({ type: "toggle_pin", sceneId }),
    [],
  );
  const dismissScene = useCallback(
    (sceneId: string) => dispatch({ type: "dismiss_scene", sceneId }),
    [],
  );
  const interruptSpeech = useCallback(
    () => dispatch({ type: "interrupt_run" }),
    [],
  );
  const completeRun = useCallback(
    () => dispatch({ type: "complete_run" }),
    [],
  );
  const finishExit = useCallback(
    () => dispatch({ type: "finish_exit" }),
    [],
  );
  const resetRun = useCallback(
    () => dispatch({ type: "reset_run", plan }),
    [plan],
  );
  const dismissRun = useCallback(
    () => dispatch({ type: "dismiss_run" }),
    [],
  );

  return {
    state,
    pause,
    resume,
    showOverview,
    focusScene,
    togglePin,
    dismissScene,
    interruptSpeech,
    completeRun,
    finishExit,
    resetRun,
    dismissRun,
  };
}
