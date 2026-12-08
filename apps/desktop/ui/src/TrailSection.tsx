import {
  emptyMessage,
  kindLabel,
  outcomeLabel,
  relativeTime,
  repeatLabel,
  trailSummary,
  type Trail,
} from "./trailModel";

/**
 * What Eevee actually did, read straight from the append-only logs.
 *
 * Presentational, like every other drawer section: the reading lives in
 * [`useOwnerTrail`]. That split is what lets this be rendered statically in a
 * test at an exact instant, with an exact trail, including the states that are
 * hard to provoke against a live database — a failed read, an empty log, a
 * nine-deep collapsed run.
 */

export interface TrailSectionProps {
  readonly trail: Trail;
  /** Set when the read itself failed, which is not the same as an empty trail. */
  readonly failure?: string | null;
  readonly routine: boolean;
  readonly onToggleRoutine: () => void;
  /** Passed in so the relative stamps are fixed under test. */
  readonly nowUnixMs: number;
}

export function TrailSection({
  trail,
  failure,
  routine,
  onToggleRoutine,
  nowUnixMs,
}: TrailSectionProps) {
  return (
    <section className="drawer-section trail-section" aria-label="Trail">
      <header className="drawer-section-heading">
        <span>Trail</span>
        <small>{trailSummary(trail)}</small>
      </header>

      <button
        type="button"
        className="trail-toggle"
        aria-pressed={routine}
        onClick={onToggleRoutine}
      >
        {routine ? "hide routine" : "show routine"}
      </button>

      {failure ? (
        // Shown rather than swallowed. A panel that renders an empty list when
        // the read failed says "she did nothing" when the truth is "nobody
        // knows" — and those are different claims.
        <p className="trail-failure">Could not read the trail: {failure}</p>
      ) : trail.entries.length === 0 ? (
        <p className="conversation-empty">{emptyMessage(trail)}</p>
      ) : (
        <ol className="trail-list">
          {trail.entries.map((entry) => {
            const outcome = outcomeLabel(entry.outcome);
            const repeat = repeatLabel(entry);
            return (
              <li
                className={`trail-entry ${entry.outcome} ${entry.significance}`}
                key={entry.id}
              >
                <header>
                  <span>
                    <small>
                      {kindLabel(entry.kind)}
                      {outcome ? ` · ${outcome}` : ""}
                    </small>
                    <strong>{entry.headline}</strong>
                  </span>
                  <time dateTime={new Date(entry.at_unix_ms).toISOString()}>
                    {relativeTime(entry.at_unix_ms, nowUnixMs)}
                  </time>
                </header>
                {entry.detail ? <code>{entry.detail}</code> : null}
                {repeat ? <small className="trail-repeat">{repeat}</small> : null}
              </li>
            );
          })}
        </ol>
      )}
    </section>
  );
}
