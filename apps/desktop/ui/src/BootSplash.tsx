import { useEffect, useState } from "react";
import CrewCore from "./CrewCore";
import "./bootSplash.css";

/**
 * THE BOOT SPLASH (owner, 2026-08-07 00:41, pointing at Meridian's own
 * startup screen): the plexus ball — not the orb — as the mark, then
 * E.E.V.E.E arriving one letter at a time, then "Made by Connor", then
 * the UI. Plays once per launch of the desktop app; reduced motion sees
 * the finished frame briefly rather than the choreography.
 *
 * Same construction as Meridian's Splash: a module-level flag (not
 * sessionStorage — a new process is a new boot, a re-render is not), a
 * hold timer, a fade timer, and per-letter spans the stylesheet staggers.
 */

const HOLD_MS = 3000;
const FADE_MS = 640;

let bootPlayed = false;

const LETTERS = ["E", ".", "E", ".", "V", ".", "E", ".", "E"];

export default function BootSplash() {
  const [done, setDone] = useState(bootPlayed);
  const [leaving, setLeaving] = useState(false);

  useEffect(() => {
    if (bootPlayed) return;
    const reduced = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
    const hold = reduced ? 700 : HOLD_MS;
    const toFade = window.setTimeout(() => setLeaving(true), hold);
    const toEnd = window.setTimeout(() => {
      bootPlayed = true;
      setDone(true);
    }, hold + FADE_MS);
    return () => {
      window.clearTimeout(toFade);
      window.clearTimeout(toEnd);
    };
  }, []);

  if (done) return null;

  return (
    <div
      className={`boot-splash${leaving ? " is-leaving" : ""}`}
      role="status"
      aria-label="E.E.V.E.E is starting"
    >
      <div className="boot-splash-ball" aria-hidden="true">
        <CrewCore />
      </div>
      <p className="boot-splash-word" aria-hidden="true">
        {LETTERS.map((letter, index) => (
          <span key={index} style={{ animationDelay: `${0.55 + index * 0.14}s` }}>
            {letter}
          </span>
        ))}
      </p>
      <p className="boot-splash-byline">Made by Connor</p>
    </div>
  );
}
