import { useMemo } from "react";
import "./sentinelFace.css";
import type { MissionControlSnapshot, EeveeVisualState } from "./types";
import { resolvePresence } from "./presenceModel";
import EeveeRing from "./EeveeRing";
import SleepSphere from "./SleepSphere";
import { formatHudClock } from "./jarvisHudModel";
import {
  buildHubClusters,
  formatSentinelDate,
  sentinelMode,
} from "./sentinelModel";
import type { AmbientHudSnapshot } from "./ambientHud";

interface SentinelFaceProps {
  snapshot: MissionControlSnapshot | null;
  state: EeveeVisualState;
  connected: boolean;
  recording: boolean;
  nowMs: number;
  /**
   * Which face to show — the caller owns the transition. "sleep" is ONLY a
   * sleep screen; "awake" is the ring Eevee goes straight to when
   * woken (voice or click) and stays on until dismissed.
   */
  face: "sleep" | "awake";
  /** Ambient provider data for the corner status tags. */
  ambient?: AmbientHudSnapshot | null;
  /**
   * Whether the four corner instrument plates are up.
   *
   * Off by default and summoned with `c` (owner, 2026-08-04: "those visuals
   * in the corner only show up when I want it to"). The resting hub is the
   * orb on black; the readouts are something he calls for, not something the
   * screen carries whether or not he asked.
   */
  instruments?: boolean;
  /** Manual wake backup: clicking the sleep face calls this. */
  onWake?: () => void;
  /** Whether the microphone is off. */
  muted?: boolean;
  /**
   * Clicking the orb turns the microphone off, or back on.
   *
   * Wired on the awake face only. On the sleep face the whole surface is
   * already a wake button, and a ring that muted her there would put "start
   * listening" and "stop listening" on overlapping hit areas.
   */
  onToggleMute?: () => void;
  /** Plays the exit animation while the next view takes the screen. */
  leaving?: boolean;
  /** Plays the entrance animation as this face takes the screen. */
  entering?: boolean;
  /**
   * Standalone previews own their ring. App passes false because the shell
   * keeps one persistent ring mounted across every ambient surface.
   */
  showOrb?: boolean;
}

/**
 * The sentinel is two faces carrying the one Eevee ring (owner direction,
 * 2026-07-27: every orb identical — a thin luminous circle with two turning
 * arc segments and the wordmark inside):
 *
 * The chrome USED to be the same on both (owner direction, 2026-07-27) — the
 * field marks, the grid, the notch bracket, the corner frame, the bracketed
 * status tags and the dock all rode the sleep screen. That is superseded by
 * the zoomed sleep frame of 2026-08-05 ("EXACTLY like this, no exceptions"),
 * which is measurably bare: outside the sphere and the clock line, every
 * region of that screen — all four corners, the whole field above it — sits
 * within a few levels of the surrounding navy. Sleep now carries the sphere,
 * the wordmark, the clock, the date and the faint field marks that ARE
 * visible around the sphere there. Nothing else.
 *
 * The awake face keeps all of it: the frame, the tags and the notch are the
 * instrumentation, and the 2026-07-27 reasoning — that a HUD which sheds its
 * chrome reads as a lesser product — still holds for the face he is actually
 * working on.
 *
 * - **sleep** — additive: a large clock and date layered over that shared
 *   chrome. She is woken by voice, or by clicking anywhere.
 * - **awake** — the ring at full light, plus the streaming reply line; the
 *   cortex tab carries the deep instrumentation.
 */
export default function SentinelFace({
  snapshot,
  state,
  connected,
  recording,
  nowMs,
  face,
  ambient,
  onWake,
  leaving,
  entering,
  muted,
  onToggleMute,
  instruments = false,
  showOrb = true,
}: SentinelFaceProps) {
  const reading = resolvePresence({ snapshot, state, connected, recording });
  const mode = sentinelMode(reading);
  // The awake face's corner instrumentation. `buildHubClusters` has always
  // built these — and been tested — but nothing ever rendered them, so the
  // hub was an orb alone on a black field. Every line is read from the
  // snapshot or the ambient provider, and a missing source says so.
  //
  // Sleep does not get them: the resting face is the ring, the wordmark and
  // the clock (HUD-STATE.md H-D5), and four live readouts is the opposite
  // of resting.
  //
  // And only when he has asked for them: `instruments` gates the whole build,
  // so a resting hub does no cluster work at all rather than building four
  // readouts and hiding them in CSS.
  const clusters = useMemo(
    () =>
      face === "awake" && instruments
        ? buildHubClusters(snapshot, ambient ?? null, nowMs)
        : [],
    [face, instruments, snapshot, ambient, nowMs],
  );

  return (
    <section
      className={`sentinel-face face-${face} mode-${mode}${
        leaving === true ? " is-leaving" : ""
      }${entering === true ? " is-entering" : ""}`}
      aria-label="Eevee sentinel"
    >
      {face === "awake" && (
        <>
          <div className="sentinel-grid" aria-hidden="true" />
          <svg
            className="sentinel-notch"
            viewBox="0 0 460 14"
            preserveAspectRatio="none"
            aria-hidden="true"
          >
            <path d="M0 1H150L170 12H290L310 1H460" />
          </svg>
        </>
      )}

      {face === "sleep" && onWake && (
        <button
          type="button"
          className="sentinel-wake"
          onClick={onWake}
          aria-label="Wake Eevee"
        />
      )}

      {face === "sleep" ? (
        <div
          className="sentinel-orb sentinel-sleep-orb"
          role="status"
          aria-live="polite"
          aria-label={`Eevee is asleep. ${reading.detail}`}
        >
          <SleepSphere />
        </div>
      ) : showOrb ? (
        <div
          className="sentinel-orb"
          role="status"
          aria-live="polite"
          aria-label={`Eevee status: ${reading.label}. ${reading.detail}`}
        >
          {/* The Reels use the same mechanical ring on boot and awake. In the
              real app this local fallback is disabled and App owns the one
              persistent instance, so changing surfaces cannot restart it. */}
          <EeveeRing muted={muted} onToggleMute={onToggleMute} />

        {/* No constellation any more. The reel's idle frames carry ONLY the
            ring's own sparse reticle and motes; the tick/plus/dot field read
            as clutter next to them and the owner rejected it on 2026-08-06
            ("all this extra stuff around the orb"). `sentinelFieldMarks`
            stays in the model for the cortex's future use. */}
        </div>
      ) : (
        // The clock is laid out beneath the ring. Keep the measured footprint
        // while the actual ring lives on the shell layer above this surface.
        <div className="sentinel-orb sentinel-orb-spacer" aria-hidden="true" />
      )}

      {/* Sleep is its own bare scene: sphere, clock/date, and page indicator. */}
      {face === "sleep" && (
        <>
          <p className="sentinel-clock">
            {formatHudClock(nowMs).split(":")[0]}
            {/* The colon breathes at rest — the oldest sign of a live clock. */}
            <span className="sentinel-clock-colon">:</span>
            {formatHudClock(nowMs).split(":")[1]}
          </p>
          <p className="sentinel-date">{formatSentinelDate(nowMs)}</p>
          <span className="sentinel-page-indicator" aria-hidden="true">
            <i />
            <i />
            <i />
          </span>
        </>
      )}

      {/* No corner tag cluster on the hub: orb_clock.jpg's bottom-left is
          empty and its right corner is the shell's reel-command-bar. The
          mic/link truth lives on the ring (mute slash) and the console. */}

      {/* The four clusters, one to each corner of the field. Ordered
          system → signal → work → horizon, which is also the order the CSS
          places them in, so the markup reads the way the screen does. */}
      {clusters.length > 0 && (
        <div className="hub-clusters">
          {clusters.map((cluster) => (
            <section
              key={cluster.id}
              className={`hub-cluster hub-cluster-${cluster.id}`}
              aria-label={cluster.title}
            >
              <h2 className="hub-cluster-title">{cluster.title}</h2>
              <dl className="hub-cluster-lines">
                {cluster.lines.map((line, index) => (
                  <div
                    key={`${cluster.id}-${line.label}-${index}`}
                    className={`hub-line tone-${line.tone}`}
                  >
                    <dt>{line.label}</dt>
                    {/*
                      Keyed on the VALUE, so React remounts this node whenever
                      the number changes and the cells re-form.

                      That is the point: every other animation in the app fires
                      on a view transition, so an owner sitting on one surface
                      saw a still picture. A readout that reassembles when — and
                      only when — the thing it reports actually moved is both
                      the Wakandan beat and an honest signal, since nothing
                      animates unless something really changed.
                    */}
                    <dd key={line.value}>{line.value}</dd>
                  </div>
                ))}
              </dl>
            </section>
          ))}
        </div>
      )}

    </section>
  );
}
