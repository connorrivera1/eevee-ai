import { useMemo } from "react";
import {
  ambientNarration,
  isVerifiedSuccess,
  narrationKindLabel,
  needsOwner,
} from "./narrationModel";
import type { NarrationView } from "./types";

export interface NarrationFeedProps {
  narration: readonly NarrationView[];
  nowMs: number;
}

/**
 * The ambient narration feed. It sits in the always-visible shell rather than
 * the Intel drawer so Eevee narrates work as it happens instead of only
 * reporting a result afterwards.
 *
 * Every line comes from the runtime's durable goal projection. Nothing here
 * infers progress, and a completion is styled as success only when the runtime
 * says verified evidence backs it.
 */
export function NarrationFeed({ narration, nowMs }: NarrationFeedProps) {
  const feed = useMemo(
    () => ambientNarration(narration, nowMs),
    [narration, nowMs],
  );

  if (feed.lines.length === 0) {
    return null;
  }

  return (
    <section
      className="narration-feed"
      aria-label="What Eevee is doing"
      aria-live="polite"
    >
      <ol>
        {feed.lines.map((entry) => (
          <li
            key={entry.narration_id}
            className={[
              "narration-line",
              entry.kind,
              entry.active ? "is-active" : "is-settled",
              needsOwner(entry) ? "needs-owner" : "",
              isVerifiedSuccess(entry) ? "is-verified" : "",
            ]
              .filter(Boolean)
              .join(" ")}
          >
            <span className="narration-kind">
              {narrationKindLabel(entry.kind)}
            </span>
            <span className="narration-text">{entry.line}</span>
            {entry.kind === "completed" && !entry.evidence_backed && (
              <span className="narration-unverified" title="No verified evidence">
                unverified
              </span>
            )}
          </li>
        ))}
      </ol>
    </section>
  );
}
