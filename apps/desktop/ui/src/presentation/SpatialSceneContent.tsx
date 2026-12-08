import { useCallback } from "react";
import type { ProjectHealthResourceRevealReceipt } from "./presentationPlanner";
import { RouteMapScene } from "./RouteMapScene";
import type {
  EvidenceCardScene,
  GoalProgressScene,
  PresentationClaim,
  PresentationEvidence,
  PresentationScene,
  ProcessHealthScene,
  SupportingViewRequest,
  TimelineScene,
} from "./presentationTypes";

function plural(count: number, singular: string, pluralForm = `${singular}s`) {
  return count === 1 ? singular : pluralForm;
}

function verificationLabel(value: PresentationClaim["verification"]): string {
  return value === "confirmed"
    ? "Verified"
    : value === "rejected"
      ? "Rejected"
      : "Unverified";
}

function supportingViewStatus(
  receipt: ProjectHealthResourceRevealReceipt,
): string {
  switch (receipt.status) {
    case "awaiting_approval":
      return "Waiting for your approval; Finder has not opened.";
    case "opened_verified":
      return "Finder opened; exact report selection verified.";
    case "opened_unverified":
      return "Finder opened; exact report selection remains unverified.";
    case "failed":
      return "Finder could not open the report.";
  }
}

function HealthContent({
  scene,
  claimsById,
}: {
  scene: ProcessHealthScene;
  claimsById: ReadonlyMap<string, PresentationClaim>;
}) {
  const healthyCount = scene.data.metrics.filter(
    (metric) => metric.health === "healthy",
  ).length;
  const unhealthyCount = scene.data.metrics.filter(
    (metric) => metric.health === "unhealthy",
  ).length;
  const unknownCount =
    scene.data.metrics.length - healthyCount - unhealthyCount;
  const headline =
    unhealthyCount > 0
      ? `${unhealthyCount} observed ${plural(
          unhealthyCount,
          "signal",
        )} require attention.`
      : unknownCount > 0
        ? `${healthyCount} of ${scene.data.metrics.length} observed ${plural(
            scene.data.metrics.length,
            "signal",
          )} are healthy.`
        : `${healthyCount} observed ${plural(
            healthyCount,
            "signal",
          )} are healthy.`;

  return (
    <div className="spatial-scene-content spatial-health">
      <p className="spatial-scene-lede">{headline}</p>
      <ul className="spatial-signal-list" aria-label="Observed project health">
        {scene.data.metrics.slice(0, 3).map((metric) => {
          const claim = claimsById.get(metric.claimId);
          return (
            <li className={`is-${metric.health}`} key={metric.id}>
              <span className="spatial-signal-dot" aria-hidden="true" />
              <span className="spatial-signal-copy">
                <strong>{metric.label}</strong>
                <span>{metric.value}</span>
              </span>
              <span
                className={`spatial-verification is-${
                  claim?.verification ?? "unverified"
                }`}
              >
                {verificationLabel(claim?.verification ?? "unverified")}
              </span>
            </li>
          );
        })}
      </ul>
      {scene.data.metrics.length > 3 && (
        <p className="spatial-scene-meta">
          {scene.data.metrics.length - 3} additional observed{" "}
          {plural(scene.data.metrics.length - 3, "signal")}
        </p>
      )}
    </div>
  );
}

function BuildContent({
  scene,
  onStopGoal,
}: {
  scene: GoalProgressScene;
  onStopGoal?: (goalId: string, expectedRevision: number) => void;
}) {
  const canStop =
    scene.data.canCancel &&
    scene.data.revision !== null &&
    onStopGoal !== undefined;
  const handleStop = useCallback(() => {
    if (canStop && scene.data.revision !== null) {
      onStopGoal(scene.data.goalId, scene.data.revision);
    }
  }, [canStop, onStopGoal, scene.data.goalId, scene.data.revision]);

  return (
    <div className="spatial-scene-content spatial-build">
      <div className="spatial-progress-summary">
        <p className="spatial-scene-lede">
          {scene.data.completedSteps} of {scene.data.totalSteps} reported{" "}
          {plural(scene.data.totalSteps, "stage")} passed.
        </p>
        <span>{scene.data.status.replaceAll("_", " ")}</span>
      </div>
      <div
        className="spatial-progress-track"
        role="progressbar"
        aria-label={`${scene.data.objective} progress`}
        aria-valuemin={0}
        aria-valuemax={Math.max(scene.data.totalSteps, 1)}
        aria-valuenow={scene.data.completedSteps}
      >
        <span
          style={{
            width: `${
              scene.data.totalSteps > 0
                ? (scene.data.completedSteps / scene.data.totalSteps) * 100
                : 0
            }%`,
          }}
        />
      </div>
      {scene.data.currentStep !== null && (
        <div className="spatial-current-step">
          <span>Current stage</span>
          <strong>{scene.data.currentStep.replaceAll("_", " ")}</strong>
        </div>
      )}
      <details className="spatial-details">
        <summary>Build stages</summary>
        <ol>
          {scene.data.stages.map((stage) => (
            <li key={stage.id}>
              <span className={`spatial-stage-state is-${stage.status}`} />
              <span>
                <strong>{stage.label.replaceAll("_", " ")}</strong>
                <small>{stage.summary ?? "No result reported"}</small>
              </span>
              <em>{stage.status}</em>
            </li>
          ))}
        </ol>
      </details>
      {canStop && (
        <button
          className="spatial-text-action is-destructive"
          type="button"
          onClick={handleStop}
        >
          Stop goal
        </button>
      )}
    </div>
  );
}

function EvidenceContent({
  scene,
  evidenceById,
  supportingView,
  supportingViewReceipt,
  onOpenSupportingView,
}: {
  scene: EvidenceCardScene;
  evidenceById: ReadonlyMap<string, PresentationEvidence>;
  supportingView?: SupportingViewRequest;
  supportingViewReceipt?: ProjectHealthResourceRevealReceipt | null;
  onOpenSupportingView: (request: SupportingViewRequest) => void;
}) {
  const evidence = scene.data.evidenceIds
    .map((evidenceId) => evidenceById.get(evidenceId))
    .filter((item): item is PresentationEvidence => item !== undefined);
  const primary =
    evidence.find((item) => item.artifactAvailable) ?? evidence.at(0);
  const confirmedCount = evidence.filter(
    (item) => item.verification === "confirmed",
  ).length;
  const handleOpen = useCallback(() => {
    if (supportingView !== undefined) {
      onOpenSupportingView(supportingView);
    }
  }, [onOpenSupportingView, supportingView]);

  return (
    <div className="spatial-scene-content spatial-evidence">
      <p className="spatial-scene-lede">
        {primary?.summary ??
          `${evidence.length} observed ${plural(
            evidence.length,
            "source",
          )} linked to this briefing.`}
      </p>
      <div className="spatial-evidence-summary">
        <span>
          {confirmedCount} of {evidence.length} verified
        </span>
        {primary !== undefined && (
          <span className={`spatial-verification is-${primary.verification}`}>
            {verificationLabel(primary.verification)}
          </span>
        )}
      </div>
      {primary !== undefined && (
        <dl className="spatial-primary-evidence">
          <div>
            <dt>Source</dt>
            <dd>{primary.source.replaceAll("_", " ")}</dd>
          </div>
          <div>
            <dt>Observed</dt>
            <dd>{primary.observedAt}</dd>
          </div>
        </dl>
      )}
      <details className="spatial-details">
        <summary>
          {evidence.length} evidence {plural(evidence.length, "record")}
        </summary>
        <ul>
          {evidence.map((item) => (
            <li key={item.id}>
              <span>
                <strong>{item.label.replaceAll("_", " ")}</strong>
                <small>{item.summary}</small>
              </span>
              <span className={`spatial-verification is-${item.verification}`}>
                {verificationLabel(item.verification)}
              </span>
            </li>
          ))}
        </ul>
      </details>
      {supportingView !== undefined && (
        <div className="spatial-supporting-view">
          <button type="button" onClick={handleOpen}>
            Open {supportingView.displayName}
          </button>
          <span>in {supportingView.application}</span>
          {supportingViewReceipt !== null &&
            supportingViewReceipt !== undefined &&
            supportingViewReceipt.resourceId === supportingView.resourceId && (
              <p
                role="status"
                aria-live="polite"
                aria-label={`${supportingViewStatus(
                  supportingViewReceipt,
                )} ${supportingViewReceipt.detail}`}
              >
                {supportingViewStatus(supportingViewReceipt)}
              </p>
            )}
        </div>
      )}
    </div>
  );
}

/**
 * Formats in the schedule's own timezone, so the "times shown in X" footnote
 * is true rather than silently rendering in the viewer's local zone. An
 * unrecognised zone falls back to local time and says so via the caller.
 */
function timelineTimeLabel(atUnixMs: number | null, timezone: string): string {
  if (atUnixMs === null) {
    return "Unscheduled";
  }
  const options: Intl.DateTimeFormatOptions = {
    weekday: "short",
    hour: "numeric",
    minute: "2-digit",
  };
  try {
    return new Date(atUnixMs).toLocaleString(undefined, {
      ...options,
      timeZone: timezone,
    });
  } catch {
    return new Date(atUnixMs).toLocaleString(undefined, options);
  }
}

/** True when the runtime's timezone string is one this environment accepts. */
function isSupportedTimezone(timezone: string): boolean {
  try {
    new Intl.DateTimeFormat(undefined, { timeZone: timezone });
    return true;
  } catch {
    return false;
  }
}

function TimelineContent({ scene }: { scene: TimelineScene }) {
  const { entries, timezone } = scene.data;
  const awaiting = entries.filter((entry) => entry.requiresApproval).length;
  const zoneIsKnown = isSupportedTimezone(timezone);

  return (
    <div className="spatial-scene-content spatial-timeline">
      <p className="spatial-scene-lede">
        {entries.length} observed {plural(entries.length, "item")}
        {awaiting > 0
          ? `, ${awaiting} waiting on your approval.`
          : ", none waiting on you."}
      </p>
      <ol className="spatial-timeline-track" aria-label="Scheduled items">
        {entries.map((entry) => (
          <li className={`is-${entry.status}`} key={entry.id}>
            <span className="spatial-timeline-marker" aria-hidden="true" />
            <span className="spatial-timeline-when">
              {entry.atUnixMs === null ? (
                timelineTimeLabel(null, timezone)
              ) : (
                <time dateTime={new Date(entry.atUnixMs).toISOString()}>
                  {timelineTimeLabel(entry.atUnixMs, timezone)}
                </time>
              )}
            </span>
            <span className="spatial-timeline-copy">
              <strong>{entry.label.replaceAll("_", " ")}</strong>
              <small>{entry.consequence}</small>
            </span>
            {entry.requiresApproval && (
              <span className="spatial-timeline-approval">Needs you</span>
            )}
          </li>
        ))}
      </ol>
      <p className="spatial-scene-meta">
        {zoneIsKnown
          ? `Times shown in ${timezone}`
          : `Times shown in local time; ${timezone} is unavailable here`}
      </p>
    </div>
  );
}

export function SpatialSceneContent({
  scene,
  claimsById,
  evidenceById,
  supportingView,
  supportingViewReceipt,
  onOpenSupportingView,
  onStopGoal,
}: {
  scene: PresentationScene;
  claimsById: ReadonlyMap<string, PresentationClaim>;
  evidenceById: ReadonlyMap<string, PresentationEvidence>;
  supportingView?: SupportingViewRequest;
  supportingViewReceipt?: ProjectHealthResourceRevealReceipt | null;
  onOpenSupportingView: (request: SupportingViewRequest) => void;
  onStopGoal?: (goalId: string, expectedRevision: number) => void;
}) {
  switch (scene.type) {
    case "process_health":
      return <HealthContent scene={scene} claimsById={claimsById} />;
    case "goal_progress":
      return <BuildContent scene={scene} onStopGoal={onStopGoal} />;
    case "evidence_card":
      return (
        <EvidenceContent
          scene={scene}
          evidenceById={evidenceById}
          supportingView={supportingView}
          supportingViewReceipt={supportingViewReceipt}
          onOpenSupportingView={onOpenSupportingView}
        />
      );
    case "timeline":
      return <TimelineContent scene={scene} />;
    case "route_map":
      return (
        <RouteMapScene
          scene={scene}
          claimsById={claimsById}
          evidenceById={evidenceById}
        />
      );
    case "agent_graph":
      return null;
  }
}
