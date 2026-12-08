import { useEffect, useState } from "react";
import {
  CORTEX_REGIONS,
  type CortexRegionSample,
} from "./cortexRegions";

const TICKER_CHARACTER_MS = 26;

export interface CortexHudProps {
  samples: readonly CortexRegionSample[];
  /** The most recent thing said, printed one character at a time. */
  transcript: string;
  /** Whose line the transcript is — changes the caret. */
  transcriptSpeaker: "you" | "eevee" | null;
  /** True while the transcript is Eevee's reply still being written. */
  transcriptLive: boolean;
}

function prefersReducedMotion(): boolean {
  return (
    typeof window !== "undefined"
    && window.matchMedia?.("(prefers-reduced-motion: reduce)").matches === true
  );
}

/** Prints text one character at a time, restarting whenever the line changes. */
function useTypedLine(line: string): string {
  const [typed, setTyped] = useState({ line, count: line.length });
  // Resetting during render is the supported way to derive state from a prop
  // change; an effect would show the previous line for one painted frame.
  if (typed.line !== line) {
    setTyped({ line, count: prefersReducedMotion() ? line.length : 0 });
  }
  useEffect(() => {
    if (!line || prefersReducedMotion()) return;
    let count = 0;
    const timer = window.setInterval(() => {
      count += 1;
      setTyped({ line, count });
      if (count >= line.length) window.clearInterval(timer);
    }, TICKER_CHARACTER_MS);
    return () => window.clearInterval(timer);
  }, [line]);
  return line.slice(0, typed.line === line ? typed.count : 0);
}

function TypedTranscript({
  line,
  speaker,
  live,
}: {
  line: string;
  speaker: "you" | "eevee" | null;
  /** True while Eevee is still writing: print tokens as they land. */
  live: boolean;
}) {
  const typed = useTypedLine(live ? "" : line);
  if (!line) return null;
  return (
    <p
      className={`cortex-ticker${live ? " is-live" : ""}`}
      aria-live={live ? "off" : "polite"}
    >
      <span aria-hidden="true">
        {speaker === "you" ? "you ›" : "eevee ›"}
      </span>
      {live ? line : typed}
      <i className="ticker-caret" aria-hidden="true" />
    </p>
  );
}

function CortexRoster({ samples }: { samples: readonly CortexRegionSample[] }) {
  return (
    <aside className="cortex-roster" aria-label="Cortex region readings">
      <header>
        <span>REGION</span>
        <span>NEURONS</span>
        <span>CONN</span>
      </header>
      <ol>
        {CORTEX_REGIONS.map((region) => {
          const sample = samples.find((entry) => entry.id === region.id);
          if (!sample) return null;
          return (
            <li
              key={region.id}
              className={sample.attention ? "needs-attention" : undefined}
              /*
               * BOTH poles, and the stylesheet picks. The row used to carry
               * `--region: region.color` alone — the ink value — which was
               * correct on paper and invisible during the night watch, when
               * the roster panel is black and the ink is near-black. The
               * monochrome pass made that unmissable rather than causing it:
               * with the hue gone there is no residual chroma to catch the
               * eye, so a row that was merely dim went to nothing.
               *
               * It has to be done here rather than in CSS because an inline
               * custom property cannot be overridden by a stylesheet — so
               * the element publishes both values and `styles.css` chooses
               * which one `--region` resolves to per theme.
               */
              style={
                {
                  "--region-ink": region.color,
                  "--region-lit": `#${region.hex.toString(16).padStart(6, "0")}`,
                } as React.CSSProperties
              }
            >
              <span className="roster-name">{region.short}</span>
              <span className="roster-value">{sample.neurons}</span>
              <span className="roster-value">{sample.connections}</span>
              <i
                className="roster-load"
                style={{ transform: `scaleX(${Math.max(0.04, sample.load)})` }}
              />
            </li>
          );
        })}
      </ol>
    </aside>
  );
}

/**
 * The cortex view is the mass itself (owner direction, 2026-07-27: "I just
 * want to see the cortex and the stuff to the right — all these visuals in
 * the front got to go"): only the region roster on the right and the
 * conversation ticker at the foot ride over the scene. The counters, region
 * chips, status tags, and the broadcast chapter stage are gone; goals and
 * system state live in the intel drawer.
 */
export function CortexHud({
  samples,
  transcript,
  transcriptSpeaker,
  transcriptLive,
}: CortexHudProps) {
  return (
    <div className="cortex-hud">
      <CortexRoster samples={samples} />
      <TypedTranscript
        line={transcript}
        speaker={transcriptSpeaker}
        live={transcriptLive}
      />
    </div>
  );
}
