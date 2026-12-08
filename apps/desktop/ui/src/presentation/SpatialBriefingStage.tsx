import { useEffect, useMemo } from "react";
import type { ProjectHealthResourceRevealReceipt } from "./presentationPlanner";
import {
  isSceneDominant,
  selectRenderableSceneIds,
  type PresentationControllerState,
} from "./presentationController";
import { SpatialScene, type SpatialPresentationScene } from "./SpatialScene";
import type {
  PresentationPlan,
  PresentationScene,
  SupportingViewRequest,
} from "./presentationTypes";
import { usePresentationController } from "./usePresentationController";
import "./SpatialBriefingStage.css";

const spatialSceneTypes = new Set<PresentationScene["type"]>([
  "process_health",
  "goal_progress",
  "evidence_card",
  "timeline",
  "route_map",
]);

const sceneConnectionPaths: Record<SpatialPresentationScene["type"], string> = {
  process_health: "M 500 305 C 575 260, 625 210, 730 174",
  goal_progress: "M 500 305 C 425 320, 362 345, 270 370",
  evidence_card: "M 500 305 C 585 340, 635 410, 735 448",
  timeline: "M 500 305 C 430 245, 372 196, 268 162",
  route_map: "M 500 305 C 522 332, 516 350, 500 372",
};

function isSpatialScene(
  scene: PresentationScene,
): scene is SpatialPresentationScene {
  return spatialSceneTypes.has(scene.type);
}

function liveStatus(
  state: PresentationControllerState,
  activeTitle?: string,
): string {
  if (state.runState === "exiting") {
    return state.exitReason === "interrupted"
      ? "Briefing interrupted. Scenes are collapsing."
      : "Briefing complete. Scenes are collapsing.";
  }
  if (state.runState === "settled") {
    return state.exitReason === "interrupted"
      ? "Briefing interrupted."
      : "Briefing complete.";
  }
  if (state.paused) {
    return "Briefing visuals paused.";
  }
  return activeTitle === undefined
    ? "Project briefing ready."
    : `Presenting ${activeTitle}.`;
}

export interface SpatialBriefingStageProps {
  plan: PresentationPlan;
  narrationSceneId?: string;
  narrationInterrupted?: boolean;
  completed?: boolean;
  paused?: boolean;
  supportingViewPreferred: boolean;
  supportingViewReceipt?: ProjectHealthResourceRevealReceipt | null;
  onInterruptSpeech: () => void;
  onOpenSupportingView: (request: SupportingViewRequest) => void;
  onLifecycleChange?: (state: PresentationControllerState) => void;
  onDismiss?: () => void;
  onPauseChange?: (paused: boolean) => void;
  onSupportingViewPreferenceChange?: (enabled: boolean) => void;
  onStopGoal?: (goalId: string, expectedRevision: number) => void;
}

export function SpatialBriefingStage({
  plan,
  narrationSceneId,
  narrationInterrupted = false,
  completed = false,
  paused,
  supportingViewReceipt = null,
  onOpenSupportingView,
  onLifecycleChange,
  onStopGoal,
}: SpatialBriefingStageProps) {
  const { state, pause, resume, focusScene, finishExit } =
    usePresentationController(
      plan,
      narrationSceneId,
      narrationInterrupted,
      completed,
    );
  const claimsById = useMemo(
    () => new Map(plan.claims.map((claim) => [claim.id, claim])),
    [plan.claims],
  );
  const evidenceById = useMemo(
    () => new Map(plan.evidence.map((evidence) => [evidence.id, evidence])),
    [plan.evidence],
  );
  const supportingViewBySceneId = useMemo(
    () =>
      new Map(plan.supportingViews.map((request) => [request.sceneId, request])),
    [plan.supportingViews],
  );
  const renderableSceneIds = useMemo(
    () => new Set(selectRenderableSceneIds(state)),
    [state],
  );
  const scenes = plan.scenes.filter(
    (scene): scene is SpatialPresentationScene =>
      isSpatialScene(scene) && renderableSceneIds.has(scene.id),
  );
  const requestedDominantSceneId =
    state.focusedSceneId ?? state.activeSceneId;
  const dominantSceneId =
    scenes.find((scene) => scene.id === requestedDominantSceneId)?.id ??
    scenes.find((scene) =>
      isSceneDominant(state.sceneStates[scene.id] ?? "queued"),
    )?.id ??
    (state.runState === "presenting" ? scenes.at(-1)?.id : undefined);
  const dominantTitle = scenes.find(
    (scene) => scene.id === dominantSceneId,
  )?.title;

  useEffect(() => {
    onLifecycleChange?.(state);
  }, [onLifecycleChange, state]);

  useEffect(() => {
    if (paused === undefined) {
      return;
    }
    if (paused) {
      pause();
    } else {
      resume();
    }
  }, [pause, paused, resume]);

  useEffect(() => {
    if (state.runState !== "exiting") {
      return;
    }
    const reducedMotion =
      typeof window !== "undefined" &&
      window.matchMedia("(prefers-reduced-motion: reduce)").matches;
    const exitTimer = window.setTimeout(
      finishExit,
      reducedMotion ? 100 : 680,
    );
    return () => window.clearTimeout(exitTimer);
  }, [finishExit, state.runState]);

  const stageClassName = [
    "spatial-briefing-stage",
    `is-${state.runState}`,
    state.paused ? "is-paused" : "",
    scenes.length === 0 ? "is-empty" : "has-scenes",
  ]
    .filter(Boolean)
    .join(" ");

  return (
    <section
      className={stageClassName}
      aria-label={`${plan.scopeLabel} ${(
        plan.kindLabel ?? "project briefing"
      ).toLowerCase()}`}
    >
      <p className="spatial-sr-only" role="status" aria-live="polite">
        {liveStatus(state, dominantTitle)}
      </p>

      {scenes.length > 0 && (
        <>
          <header className="spatial-briefing-title">
            <span>{plan.kindLabel ?? "Project briefing"}</span>
            <h2>{plan.title}</h2>
            <time dateTime={plan.generatedAt}>{plan.generatedAt}</time>
          </header>

          <svg
            className="spatial-connection-field"
            viewBox="0 0 1000 620"
            preserveAspectRatio="none"
            aria-hidden="true"
          >
            {scenes.map((scene) => {
              const lifecycle = state.sceneStates[scene.id] ?? "queued";
              return (
                <g
                  className={[
                    "spatial-connection",
                    scene.id === dominantSceneId ? "is-dominant" : "is-muted",
                    `is-${lifecycle}`,
                  ].join(" ")}
                  key={scene.id}
                >
                  <path d={sceneConnectionPaths[scene.type]} />
                  <circle r="2.2">
                    <animateMotion
                      dur={scene.id === dominantSceneId ? "2.8s" : "5.2s"}
                      repeatCount="indefinite"
                      path={sceneConnectionPaths[scene.type]}
                    />
                  </circle>
                </g>
              );
            })}
          </svg>

          <div className="spatial-core-anchor" aria-hidden="true">
            <span />
          </div>

          {scenes.map((scene) => {
            const lifecycle = state.sceneStates[scene.id] ?? "queued";
            const dominant = scene.id === dominantSceneId;
            return (
              <SpatialScene
                key={scene.id}
                scene={scene}
                lifecycle={
                  dominant
                    ? isSceneDominant(lifecycle)
                      ? lifecycle
                      : "active"
                    : isSceneDominant(lifecycle)
                      ? "backgrounded"
                      : lifecycle
                }
                dominant={dominant}
                claimsById={claimsById}
                evidenceById={evidenceById}
                supportingView={supportingViewBySceneId.get(scene.id)}
                supportingViewReceipt={supportingViewReceipt}
                onActivate={focusScene}
                onOpenSupportingView={onOpenSupportingView}
                onStopGoal={onStopGoal}
              />
            );
          })}
        </>
      )}
    </section>
  );
}
