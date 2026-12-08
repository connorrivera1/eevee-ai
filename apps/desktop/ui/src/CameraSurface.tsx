import { useEffect, useRef, type RefObject } from "react";
import type { AmbientHudSnapshot } from "./ambientHud";
import HudVideo from "./HudVideo";
import "./cameraSurface.css";

export type CameraMode = "desk" | "gesture";
export type CameraSurfaceState = "off" | "starting" | "on" | "error";

interface CameraSurfaceProps {
  active: boolean;
  mode: CameraMode;
  state: CameraSurfaceState;
  videoRef: RefObject<HTMLVideoElement | null>;
  overlayRef: RefObject<HTMLCanvasElement | null>;
  error: string | null;
  ambient: AmbientHudSnapshot | null;
  entering?: boolean;
  concealing?: boolean;
  /**
   * Gesture tracking is running over another surface, so this is a corner
   * feed rather than the screen.
   *
   * Without it, turning the cortex with your hand meant covering the cortex
   * with your hand: `.camera-surface` is a full-bleed pane over an opaque
   * background, which is correct when the camera IS the view and absurd when
   * it is the controller. The data panels come down with it — they are the
   * camera view's furniture, and they have no business over someone else's.
   */
  pictureInPicture?: boolean;
  onRetry: () => void;
}

function CameraMarketStatus({ ambient }: { ambient: AmbientHudSnapshot | null }) {
  const instruments = ambient?.market.instruments ?? [];
  return (
    <section className="camera-market-status" aria-label="Market data status">
      {instruments.length > 0 ? "Market data available" : "Market data unavailable."}
    </section>
  );
}

function CameraDataVideo({ ambient }: { ambient: AmbientHudSnapshot | null }) {
  const media = ambient?.media ?? null;
  return (
    <section className="camera-data-video" aria-label="Live data video">
      {media === null ? (
        <p>Media stream unavailable.</p>
      ) : (
        <HudVideo
          src={media.stream_url}
          className="camera-data-video-media"
        />
      )}
    </section>
  );
}

function cameraChartPoints(values: number[], width: number, height: number): string {
  if (values.length === 0) return "";
  const low = Math.min(...values);
  const high = Math.max(...values);
  const range = high - low || 1;
  const step = values.length > 1 ? width / (values.length - 1) : 0;
  return values
    .map((value, index) => {
      const x = values.length > 1 ? index * step : width / 2;
      const y = high === low ? height / 2 : height - ((value - low) / range) * height;
      return `${x.toFixed(2)},${y.toFixed(2)}`;
    })
    .join(" ");
}

function CameraChart({ ambient }: { ambient: AmbientHudSnapshot | null }) {
  const instrument = ambient?.market.instruments.find((item) => item.series.length > 0) ?? null;
  const width = 100;
  const height = 46;
  const points = instrument === null
    ? ""
    : cameraChartPoints(instrument.series, width, height);
  const fillPoints = points === "" ? "" : `0,${height} ${points} ${width},${height}`;

  return (
    <section className="camera-chart" aria-label="Market chart">
      {instrument === null ? (
        <p>Market data unavailable.</p>
      ) : (
        <>
          <header>
            <span>{instrument.label}</span>
            <strong className={instrument.change_percent < 0 ? "is-down" : "is-up"}>
              {instrument.change_percent >= 0 ? "+" : ""}{instrument.change_percent.toFixed(2)}%
            </strong>
          </header>
          <svg
            viewBox={`0 0 ${width} ${height}`}
            preserveAspectRatio="none"
            role="img"
            aria-label={`${instrument.label} market series`}
          >
            <polygon points={fillPoints} className="camera-chart-fill" />
            <polyline points={points} className="camera-chart-line" vectorEffect="non-scaling-stroke" />
          </svg>
        </>
      )}
    </section>
  );
}

function CameraHeadlines({ ambient }: { ambient: AmbientHudSnapshot | null }) {
  const stories = ambient?.news.items.slice(0, 3) ?? [];
  // cam_A.jpg chips the final `//` segment (the aggregator). Ours prints a
  // chip only when the rows genuinely share one wire — same rule as the
  // dash panel. "BRAVE" is the reel's provider, never ours.
  const chipSource =
    stories.length > 0 &&
    new Set(stories.map((story) => story.source)).size === 1
      ? stories[0].source.toUpperCase()
      : null;
  const status = ambient?.news.status ?? null;
  return (
    <section className="camera-headlines" aria-label="Today headlines">
      <header>
        TODAY_HEADLINES // WORLD
        {chipSource !== null && (
          <>
            {" // "}
            <em className="camera-headlines-chip">{chipSource}</em>
          </>
        )}
      </header>
      {stories.length === 0 ? (
        // The reel shows its own fetch failure here, verbatim. Ours states
        // OUR absence: the copy previously hardcoded the reel's "Failed to
        // fetch Brave headlines: HTTP Error 402" — a failure that never
        // happened on this machine, which the honest-absence rule forbids.
        <p>
          {status === null
            ? "headline feed unavailable"
            : status.state === "offline"
              ? `headline wire offline: ${status.reason}`
              : status.state === "stale"
                ? `headline wire stale: ${status.reason}`
                : "no headlines reported"}
        </p>
      ) : stories.map((story, index) => (
        <article key={story.story_id}>
          <span>{String(index + 1).padStart(2, "0")}</span>
          <strong>{story.title}</strong>
          <small>{story.source}</small>
        </article>
      ))}
    </section>
  );
}

export default function CameraSurface({
  active,
  mode,
  state,
  videoRef,
  overlayRef,
  error,
  ambient,
  entering = false,
  concealing = false,
  pictureInPicture = false,
  onRetry,
}: CameraSurfaceProps) {
  const stageRef = useRef<HTMLElement | null>(null);

  useEffect(() => {
    if (mode !== "gesture" || !active) return undefined;
    const canvas = overlayRef.current;
    const stage = stageRef.current;
    if (!canvas || !stage) return undefined;
    const resize = () => {
      const bounds = stage.getBoundingClientRect();
      const ratio = Math.min(window.devicePixelRatio || 1, 2);
      canvas.width = Math.max(1, Math.round(bounds.width * ratio));
      canvas.height = Math.max(1, Math.round(bounds.height * ratio));
    };
    resize();
    const observer = new ResizeObserver(resize);
    observer.observe(stage);
    return () => observer.disconnect();
  }, [active, mode, overlayRef]);

  return (
    <section
      ref={stageRef}
      className={`camera-surface mode-${mode}${active ? " is-active" : ""}${entering ? " is-entering" : ""}${concealing ? " is-concealing" : ""}${pictureInPicture ? " is-pip" : ""}`}
      aria-label={mode === "desk" ? "Desk camera" : "Gesture camera"}
      aria-hidden={active ? undefined : true}
    >
      <video ref={videoRef} muted playsInline className="camera-surface-video" />
      {mode === "gesture" && (
        <canvas ref={overlayRef} className="camera-surface-overlay" aria-hidden="true" />
      )}
      <div className="camera-surface-grade" aria-hidden="true" />
      <div className="camera-surface-grid" aria-hidden="true" />
      {mode === "gesture" && active && !pictureInPicture && (
        <>
          <CameraMarketStatus ambient={ambient} />
          <CameraDataVideo ambient={ambient} />
          <CameraHeadlines ambient={ambient} />
          <CameraChart ambient={ambient} />
        </>
      )}

      {/*
        * All he wanted to know is that it is listening to his hand.
        *
        * The first version put the feed on screen in the corner, on the
        * reasoning that hand tracking you cannot see is impossible to aim.
        * He disagreed, having used it: "I don't actually want to see myself,
        * I just want to see a little nudge saying 'Camera ON'". So the video
        * and the landmark canvas stay in the DOM and keep running — the
        * tracker reads frames off that element, and hiding it with `display:
        * none` would stop the decode it depends on — and this is the only
        * part he sees.
        */}
      {pictureInPicture && (
        <p className="camera-gesture-flag" role="status">
          <i aria-hidden="true" />
          CAMERA ON
        </p>
      )}

      {active && state !== "on" && (
        <div className="camera-surface-state" role={state === "error" ? "alert" : "status"}>
          <strong>{state === "starting" ? "CAMERA // STARTING" : state === "error" ? "CAMERA // UNAVAILABLE" : "CAMERA // OFF"}</strong>
          <p>{error ?? (state === "starting" ? "Waiting for local camera permission…" : "The local camera is not running.")}</p>
          {state !== "starting" && <button type="button" onClick={onRetry}>[ retry ]</button>}
        </div>
      )}
    </section>
  );
}
