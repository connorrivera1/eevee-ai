import { useMemo } from "react";
import {
  confirmedEvidenceCount,
  toolActivityStartedLabel,
  toolActivityStatusLabel,
  toolActivityTimeLabel,
  visibleToolActivity,
} from "./toolActivityModel";
import type { ToolActivityView } from "./types";

export interface ToolActivitySectionProps {
  activity: readonly ToolActivityView[];
}

export function ToolActivitySection({
  activity,
}: ToolActivitySectionProps) {
  const display = useMemo(() => visibleToolActivity(activity), [activity]);
  const activeCount = activity.filter(
    (entry) => entry.status === "running" || entry.status === "verifying",
  ).length;

  return (
    <section
      className="drawer-section tool-activity-section"
      aria-label="Tool activity"
    >
      <header className="drawer-section-heading">
        <span>Tool activity</span>
        <small>
          {activeCount} active
          {display.hiddenCount > 0 ? ` · ${display.hiddenCount} older` : ""}
        </small>
      </header>

      {display.activity.length === 0 ? (
        <p className="conversation-empty">No registered tool activity.</p>
      ) : (
        <ol className="tool-activity-list">
          {display.activity.map((entry) => {
            const confirmed = confirmedEvidenceCount(entry.evidence);
            return (
              <li
                className={`tool-activity-entry ${entry.status}`}
                key={entry.invocation_id}
              >
                <header>
                  <span>
                    <small>{toolActivityStatusLabel(entry.status)}</small>
                    <strong>{entry.tool_name}</strong>
                  </span>
                  <code>v{entry.tool_version}</code>
                </header>
                <dl>
                  <div>
                    <dt>Goal</dt>
                    <dd>{entry.goal_id}</dd>
                  </div>
                  <div>
                    <dt>Step</dt>
                    <dd>{entry.step_id}</dd>
                  </div>
                  <div>
                    <dt>Timing</dt>
                    <dd>
                      <time
                        dateTime={new Date(entry.started_at_unix_ms).toISOString()}
                      >
                        {toolActivityStartedLabel(entry.started_at_unix_ms)}
                      </time>
                      {" · "}
                      {toolActivityTimeLabel(entry)}
                    </dd>
                  </div>
                </dl>
                <div className="tool-activity-evidence">
                  <span>
                    Evidence {confirmed}/{entry.evidence_count} confirmed
                  </span>
                  {entry.evidence.length > 0 && (
                    <ul aria-label={`Evidence for ${entry.invocation_id}`}>
                      {entry.evidence.map((evidence) => (
                        <li key={evidence.evidence_id}>
                          <span className={`evidence-status ${evidence.verdict}`}>
                            {evidence.verdict}
                          </span>
                          <code>{evidence.evidence_id}</code>
                        </li>
                      ))}
                    </ul>
                  )}
                </div>
              </li>
            );
          })}
        </ol>
      )}
    </section>
  );
}
