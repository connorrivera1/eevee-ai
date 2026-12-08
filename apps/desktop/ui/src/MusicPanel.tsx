import { useCallback, useEffect, useRef, useState } from "react";
import EeveeRing from "./EeveeRing";
import {
  NOTHING_YET,
  describeTransport,
  readMediaResponse,
  transportEnabled,
  type MusicAction,
  type MusicReading,
} from "./musicModel";
import "./musicPanel.css";

/*
 * The audio widget — the dock's music tab.
 *
 * Composed in the same language as every other surface: the full-bleed ground
 * mesh, the notch bracket, bracketed corner tags, and the one Eevee ring. It
 * is not a media player; it is a transport for the player the owner already
 * has open, which is the only thing the engine behind it will do.
 *
 * Honest absence, as everywhere: when nothing is open it says so in the
 * runtime's own words and disables the controls that could not help.
 */

interface MusicPanelProps {
  entering?: boolean;
  leaving?: boolean;
  muted?: boolean;
  onToggleMute?: () => void;
  /** App owns one persistent shell ring; standalone renders keep this true. */
  showOrb?: boolean;
  /**
   * The way back. Owner report: "Once I click the music screen, I can't get
   * out of it." This surface must never depend on the dock for its own exit —
   * the dock is chrome that other rules can hide, and when it goes the owner
   * is trapped in a full-bleed panel. The map carries its own `[ > exit ]`
   * for the same reason; so does this, plus Escape.
   */
  onExit?: () => void;
  /**
   * Injected so this renders — and is testable — outside the Tauri shell.
   * Returns whatever the command answered; parsing is the model's job.
   */
  invoke?: (action: MusicAction) => Promise<unknown>;
}

const bridgeInvoke = async (action: MusicAction): Promise<unknown> => {
  const bridge = window.__TAURI__;
  if (!bridge) {
    // Not a thrown error: outside the shell there is genuinely no player to
    // reach, and that is a fact to render rather than a crash.
    return { refused: true, code: "no_bridge", message: "The music is only reachable from the Eevee app." };
  }
  return bridge.core.invoke("media_control_request", { action });
};

export default function MusicPanel({
  entering = false,
  leaving = false,
  muted = false,
  onToggleMute,
  showOrb = true,
  onExit,
  invoke = bridgeInvoke,
}: MusicPanelProps) {
  const [reading, setReading] = useState<MusicReading>(NOTHING_YET);
  const [busy, setBusy] = useState(false);
  // Survives unmount mid-request, so a late answer cannot set state on a
  // surface the owner has already left.
  const alive = useRef(true);
  useEffect(() => {
    alive.current = true;
    return () => {
      alive.current = false;
    };
  }, []);

  const send = useCallback(
    async (action: MusicAction) => {
      setBusy(true);
      try {
        const answer = await invoke(action);
        if (alive.current) setReading(readMediaResponse(answer));
      } finally {
        if (alive.current) setBusy(false);
      }
    },
    [invoke],
  );

  // Ask once on arrival. `now_playing` sends no command to the player — it
  // only reads — so raising the tab never changes what the music is doing.
  useEffect(() => {
    void send("now_playing");
  }, [send]);

  // Escape leaves. Bound on the window rather than the section so it works
  // without the surface having taken focus first — the owner arrives here by
  // clicking a dock icon, which leaves focus on the icon.
  useEffect(() => {
    if (!onExit) return undefined;
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") onExit();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onExit]);

  const live = transportEnabled(reading, busy);
  const caption = describeTransport(reading);

  return (
    <section
      className={`music-panel${entering ? " is-entering" : ""}${leaving ? " is-leaving" : ""}`}
      aria-label="Eevee audio"
    >
      <div className="music-grid" aria-hidden="true" />
      {/* No surface-local notch: the shell's persistent-frame-notch already
          rides this view, and the pair rendered as a doubled bracket. */}

      <div className="music-stage">
        <p className="music-eyebrow">AUDIO // TRANSPORT</p>

        <p className="music-track" aria-live="polite">
          {reading.track ?? "—"}
        </p>
        <p className="music-caption">{caption}</p>

        <div className="music-transport" role="group" aria-label="Playback">
          <button
            type="button"
            className="music-key"
            disabled={!live}
            onClick={() => void send("previous")}
            aria-label="Previous track"
          >
            <svg viewBox="0 0 24 24" aria-hidden="true">
              <path d="M18 5 8 12l10 7z" />
              <path d="M7 5v14" />
            </svg>
          </button>
          <button
            type="button"
            className="music-key is-primary"
            disabled={!live}
            onClick={() => void send("playpause")}
            aria-label={reading.playing ? "Pause" : "Play"}
          >
            {reading.playing ? (
              <svg viewBox="0 0 24 24" aria-hidden="true">
                <path d="M9 5v14M15 5v14" />
              </svg>
            ) : (
              <svg viewBox="0 0 24 24" aria-hidden="true">
                <path d="M8 5l11 7-11 7z" />
              </svg>
            )}
          </button>
          <button
            type="button"
            className="music-key"
            disabled={!live}
            onClick={() => void send("next")}
            aria-label="Next track"
          >
            <svg viewBox="0 0 24 24" aria-hidden="true">
              <path d="M6 5l10 7-10 7z" />
              <path d="M17 5v14" />
            </svg>
          </button>
        </div>

        <button
          type="button"
          className="music-recheck"
          disabled={busy}
          onClick={() => void send("now_playing")}
        >
          {busy ? "[ asking… ]" : "[ re-read ]"}
        </button>
      </div>

      {showOrb && (
        <div className="music-orb">
          <EeveeRing muted={muted} onToggleMute={onToggleMute} />
        </div>
      )}

      <div className="music-tags">
        {onExit && (
          <button type="button" className="music-exit" onClick={onExit}>
            [ &gt; exit ]
          </button>
        )}
        <span>[ audio ]</span>
        <span>[ {reading.player ?? "no player"} ]</span>
        <span>[ {reading.playing ? "playing" : "silent"} ]</span>
      </div>
    </section>
  );
}
