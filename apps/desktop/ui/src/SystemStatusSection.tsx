import { useMemo } from "react";
import {
  SUBSYSTEM_STATE_LABELS,
  orderedSubsystems,
  subsystemReason,
  systemStatusHeadline,
} from "./systemStatusModel";
import type { SystemStatusView } from "./types";

export interface SystemStatusSectionProps {
  status: SystemStatusView | undefined;
}

/**
 * Mission Control's System Status panel.
 *
 * Every subsystem the specification names is listed, including the ones with
 * no implementation behind them. The specification requires a panel to say so
 * clearly rather than hide the absence, so a missing subsystem shows as
 * "Not integrated" with its reason instead of being quietly omitted.
 */
export function SystemStatusSection({ status }: SystemStatusSectionProps) {
  const subsystems = useMemo(
    () => orderedSubsystems(status?.subsystems ?? []),
    [status],
  );

  return (
    <section
      className="drawer-section system-status-section"
      aria-label="System status"
    >
      <header className="drawer-section-heading">
        <span>System status</span>
        <small>{status ? systemStatusHeadline(status) : "Unavailable"}</small>
      </header>

      {subsystems.length === 0 ? (
        <p className="conversation-empty">
          The runtime has not published a system status projection.
        </p>
      ) : (
        <ul className="subsystem-list">
          {subsystems.map((subsystem) => {
            const reason = subsystemReason(subsystem.availability);
            return (
              <li
                className={`subsystem-entry is-${subsystem.availability.state}`}
                key={subsystem.id}
              >
                <span className="subsystem-dot" aria-hidden="true" />
                <span className="subsystem-copy">
                  <strong>{subsystem.name}</strong>
                  {reason !== null && <small>{reason}</small>}
                </span>
                <span className="subsystem-state">
                  {SUBSYSTEM_STATE_LABELS[subsystem.availability.state]}
                </span>
              </li>
            );
          })}
        </ul>
      )}
    </section>
  );
}
