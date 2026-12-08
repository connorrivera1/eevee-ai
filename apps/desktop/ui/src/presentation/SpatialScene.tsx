import { useCallback } from "react";
import type { ProjectHealthResourceRevealReceipt } from "./presentationPlanner";
import type { SceneLifecycle } from "./presentationController";
import { SpatialSceneContent } from "./SpatialSceneContent";
import type {
  PresentationClaim,
  PresentationEvidence,
  PresentationScene,
  SupportingViewRequest,
} from "./presentationTypes";

export type SpatialPresentationScene = Exclude<
  PresentationScene,
  { type: "agent_graph" }
>;

function sceneLabel(scene: SpatialPresentationScene): string {
  switch (scene.type) {
    case "process_health":
      return "Project health";
    case "goal_progress":
      return "Build status";
    case "evidence_card":
      return "Evidence";
    case "timeline":
      return "Schedule";
    case "route_map":
      return "Route map";
  }
}

function compactStatus(
  scene: SpatialPresentationScene,
  evidenceById: ReadonlyMap<string, PresentationEvidence>,
): string {
  switch (scene.type) {
    case "process_health": {
      const unhealthy = scene.data.metrics.filter(
        (metric) => metric.health === "unhealthy",
      ).length;
      const healthy = scene.data.metrics.filter(
        (metric) => metric.health === "healthy",
      ).length;
      return unhealthy > 0
        ? `${unhealthy} need attention`
        : `${healthy} healthy`;
    }
    case "goal_progress":
      return `${scene.data.completedSteps}/${scene.data.totalSteps} passed`;
    case "evidence_card": {
      const verified = scene.data.evidenceIds.filter(
        (evidenceId) =>
          evidenceById.get(evidenceId)?.verification === "confirmed",
      ).length;
      return `${verified}/${scene.data.evidenceIds.length} verified`;
    }
    case "timeline": {
      const awaiting = scene.data.entries.filter(
        (entry) => entry.requiresApproval,
      ).length;
      return awaiting > 0
        ? `${awaiting} need you`
        : `${scene.data.entries.length} scheduled`;
    }
    case "route_map": {
      const count = scene.data.places.length;
      return count === 1 ? "1 place located" : `${count} places located`;
    }
  }
}

function sceneVerification(
  scene: SpatialPresentationScene,
  claimsById: ReadonlyMap<string, PresentationClaim>,
): "confirmed" | "unverified" | "rejected" {
  const verifications = scene.claimIds
    .map((claimId) => claimsById.get(claimId)?.verification)
    .filter((value): value is PresentationClaim["verification"] =>
      Boolean(value),
    );
  if (verifications.includes("rejected")) {
    return "rejected";
  }
  return verifications.length > 0 &&
    verifications.every((value) => value === "confirmed")
    ? "confirmed"
    : "unverified";
}

export function SpatialScene({
  scene,
  lifecycle,
  dominant,
  claimsById,
  evidenceById,
  supportingView,
  supportingViewReceipt,
  onActivate,
  onOpenSupportingView,
  onStopGoal,
}: {
  scene: SpatialPresentationScene;
  lifecycle: SceneLifecycle;
  dominant: boolean;
  claimsById: ReadonlyMap<string, PresentationClaim>;
  evidenceById: ReadonlyMap<string, PresentationEvidence>;
  supportingView?: SupportingViewRequest;
  supportingViewReceipt?: ProjectHealthResourceRevealReceipt | null;
  onActivate: (sceneId: string) => void;
  onOpenSupportingView: (request: SupportingViewRequest) => void;
  onStopGoal?: (goalId: string, expectedRevision: number) => void;
}) {
  const handleActivate = useCallback(
    () => onActivate(scene.id),
    [onActivate, scene.id],
  );
  const headingId = `spatial-scene-${scene.id.replace(
    /[^A-Za-z0-9_-]/g,
    "-",
  )}`;
  const verification = sceneVerification(scene, claimsById);
  const className = [
    "spatial-scene",
    `spatial-scene--${scene.type}`,
    `is-${lifecycle}`,
    dominant ? "is-dominant" : "is-compact",
  ].join(" ");

  if (!dominant) {
    return (
      <button
        className={className}
        type="button"
        onClick={handleActivate}
        aria-label={`Focus ${scene.title}: ${compactStatus(
          scene,
          evidenceById,
        )}`}
      >
        <span
          className={`spatial-scene-node-light is-${verification}`}
          aria-hidden="true"
        />
        <span className="spatial-scene-node-copy">
          <span>{sceneLabel(scene)}</span>
          <strong>{compactStatus(scene, evidenceById)}</strong>
        </span>
      </button>
    );
  }

  return (
    <article className={className} aria-labelledby={headingId}>
      <header className="spatial-scene-header">
        <span className="spatial-scene-eyebrow">{sceneLabel(scene)}</span>
        <h3 id={headingId}>{scene.title}</h3>
        <span className={`spatial-verification is-${verification}`}>
          {verification}
        </span>
      </header>
      <SpatialSceneContent
        scene={scene}
        claimsById={claimsById}
        evidenceById={evidenceById}
        supportingView={supportingView}
        supportingViewReceipt={supportingViewReceipt}
        onOpenSupportingView={onOpenSupportingView}
        onStopGoal={onStopGoal}
      />
    </article>
  );
}
