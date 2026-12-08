/**
 * The surfaces that show Eevee driving an app, in her own blue.
 *
 * Two windows, two components. The HUD is full-screen, click-through, and
 * draws the blue edge hue and her gliding cursor over whatever app she is
 * driving. The pill floats at the top and is the one thing here that takes a
 * click: it hands the wheel back.
 *
 * Both are deliberately tiny and dependency-free — they run in their own
 * lightweight webview windows and must not drag the whole App in with them.
 * They speak to Rust only through the global `window.__TAURI__`, the way the
 * rest of this UI does.
 */

import { useEffect, useRef, useState } from "react";
import "./driveOverlay.css";

type OverlayEvent = {
  phase: "attached" | "acting" | "looked" | "released";
  kind?: "click" | "type" | "scroll" | "drag";
  application?: string;
  cursor?: { x: number; y: number };
};

type TauriGlobal = {
  event?: {
    listen: (
      name: string,
      handler: (event: { payload: OverlayEvent }) => void,
    ) => Promise<() => void>;
  };
  core?: { invoke: (command: string, args?: unknown) => Promise<unknown> };
};

const tauri = (): TauriGlobal | undefined =>
  (window as unknown as { __TAURI__?: TauriGlobal }).__TAURI__;

const DRIVE_EVENT = "eevee://drive-overlay";

/** Subscribe to the executor's overlay events for the lifetime of a component. */
function useOverlayEvents(handler: (event: OverlayEvent) => void) {
  const handlerRef = useRef(handler);
  useEffect(() => {
    handlerRef.current = handler;
  });
  useEffect(() => {
    let unlisten: (() => void) | undefined;
    let cancelled = false;
    void tauri()
      ?.event?.listen(DRIVE_EVENT, (event) => handlerRef.current(event.payload))
      .then((stop) => {
        if (cancelled) {
          stop();
        } else {
          unlisten = stop;
        }
      });
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, []);
}

/**
 * The full-screen hue and the drawn cursor.
 *
 * The cursor coordinates arrive as global screen points, and this window is
 * pinned to the display's top-left at its point size — so a point she names is
 * a CSS pixel here, and the drawn cursor lands exactly where the real event
 * did. The glide is a CSS transition; actions are paced far enough apart that
 * it always settles before the next one.
 */
export function DriveHud() {
  const [cursor, setCursor] = useState<{ x: number; y: number } | null>(null);
  // A monotonically rising key restarts the ripple animation on every action.
  const [pulse, setPulse] = useState<{ id: number; kind: string } | null>(null);
  const pulseId = useRef(0);

  useOverlayEvents((event) => {
    switch (event.phase) {
      case "acting":
        if (event.cursor) setCursor(event.cursor);
        pulseId.current += 1;
        setPulse({ id: pulseId.current, kind: event.kind ?? "click" });
        break;
      case "released":
        setCursor(null);
        setPulse(null);
        break;
      default:
        break;
    }
  });

  return (
    <div className="drive-hud" aria-hidden="true">
      <div className="drive-hue" />
      {cursor && (
        <div
          className="drive-cursor"
          style={{ transform: `translate(${cursor.x}px, ${cursor.y}px)` }}
        >
          {pulse && (
            <span
              key={pulse.id}
              className={`drive-ripple drive-ripple--${pulse.kind}`}
            />
          )}
          {/* Glass, not paint: the arrow is mostly the screen behind it, held
              together by a black rim and a glow. A solid shape read as a
              sticker sitting on the desktop. */}
          <span className="drive-cursor-bob">
            <svg
              className="drive-cursor-arrow"
              width="30"
              height="30"
              viewBox="0 0 28 28"
              fill="none"
            >
              <defs>
                <linearGradient id="eeveeCursorGlass" x1="0" y1="0" x2="0" y2="1">
                  <stop offset="0%" stopColor="rgb(var(--drive-hot))" stopOpacity="0.55" />
                  <stop offset="100%" stopColor="rgb(var(--drive-blue))" stopOpacity="0.28" />
                </linearGradient>
              </defs>
              <path
                d="M5 3 L5 21 L10 16 L13.5 23 L16.5 21.5 L13 15 L20 15 Z"
                fill="url(#eeveeCursorGlass)"
                stroke="rgb(var(--drive-hot))"
                strokeOpacity="0.95"
                strokeWidth="1.1"
                strokeLinejoin="round"
              />
            </svg>
          </span>
        </div>
      )}
    </div>
  );
}

/**
 * "Eevee is using your computer", and the click that stops her.
 *
 * The whole pill is the button. One click marshals to `drive_emergency_stop`,
 * which tears the session down and lowers these windows — the take-back the
 * owner asked for.
 */
/** How long the pill announces itself before bowing out. */
const PILL_VISIBLE_MS = 3_000;

export function DrivePill() {
  const [application, setApplication] = useState<string | undefined>();
  const [shown, setShown] = useState(true);

  /*
   * The pill is an ANNOUNCEMENT; the hue is the state.
   *
   * It used to sit there for the whole session, which is the wrong division of
   * labour: once the owner knows she has started, a capsule parked in the
   * middle of his screen is just something in the way. It says its piece,
   * fades, and the blue wash carries "still working" for as long as that is
   * true. Any new attach shows it again, because that is a new thing to say.
   */
  useEffect(() => {
    if (!shown) return;
    const timer = window.setTimeout(() => setShown(false), PILL_VISIBLE_MS);
    return () => window.clearTimeout(timer);
  }, [shown, application]);

  useOverlayEvents((event) => {
    if (event.phase === "attached") {
      setApplication(event.application);
      setShown(true);
    }
  });

  if (!shown) return null;

  const stop = () => {
    void tauri()?.core?.invoke("drive_emergency_stop").catch(() => undefined);
  };

  return (
    <button type="button" className="drive-pill" onClick={stop}>
      <span className="drive-pill-orb" />
      <span className="drive-pill-label">
        Eevee is using your computer
        {application ? <em> · {application}</em> : null}
      </span>
      <span className="drive-pill-stop">Stop</span>
    </button>
  );
}
