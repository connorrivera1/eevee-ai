import type { CSSProperties } from "react";
import HudVideo from "./HudVideo";
import MiniMap from "./MiniMap";
import { slotFor, type HudWidget } from "./hudWidgets";
import "./hudWidgets.css";

/**
 * The floating panel wall.
 *
 * Mounted once, outside the `ambientView` switch, because the owner asked for
 * these to be reachable from anywhere in the UI — the sentinel, the hub, the
 * news HUD, the map and the cortex all keep their own composition and these
 * float above all of them.
 *
 * Placement is slot-based (`hudWidgets.ts`) rather than free: panels that
 * overlap each other, the ring or the dock read as a bug rather than a HUD.
 */
export default function HudWidgetLayer({
  widgets,
  onClose,
  onCloseAll,
}: {
  widgets: readonly HudWidget[];
  onClose: (id: string) => void;
  onCloseAll: () => void;
}) {
  if (widgets.length === 0) return null;

  return (
    <div className="hud-widget-layer" aria-label="Pinned panels">
      {widgets.map((widget, index) => {
        const slot = slotFor(index);
        const origin = widget.origin;
        // Which kinds get the inset card. The reference frames the picture and
        // leaves the prose bare: in dash_chart.jpg the chart sits inset on its
        // own near-black ground behind its own hairline, while the transcript
        // below it runs directly on the panel's glass.
        const isMedia = widget.kind === "video"
          || widget.kind === "image"
          || widget.kind === "map";
        // The tab's qualifiers, in the reference's own grammar:
        // `TODAY_HEADLINES // WORLD // BRIEF` (dash_headlines.jpg). The
        // subtitle is one of them now — it used to have a footer strip of its
        // own, which no reference frame has. Deduplicated because most of the
        // callers in App.tsx set `subtitle` to the source verbatim, and a tab
        // reading `// FIXTURE WIRE // FIXTURE WIRE` is the same repetition the
        // footer was, just moved up the panel.
        const qualifiers = [widget.source, widget.subtitle]
          .filter((part): part is string =>
            part !== undefined && part.trim() !== "")
          .filter((part, at, all) =>
            all.findIndex((other) =>
              other.toLowerCase() === part.toLowerCase()) === at
            && part.toLowerCase() !== widget.title.toLowerCase());
        return (
          <section
            key={widget.id}
            className={
              `hud-widget kind-${widget.kind}`
              + (origin !== undefined ? " from-map" : "")
            }
            style={{
              left: `${slot.left}%`,
              top: `${slot.top}%`,
              width: `${slot.width}%`,
              height: `${slot.height}%`,
              // Staggered so a wall of six assembles rather than snapping in
              // all at once, which reads as a page load.
              animationDelay: `${Math.min(index, 7) * 70}ms`,
              // The launch point, expressed as the distance from the slot's
              // own centre to the place on the map the story is about. The
              // slot's centre is given in viewport units because the layer is
              // fixed to the viewport, which lets CSS do the subtraction and
              // keeps the whole entrance on the compositor — one transform,
              // no layout, no per-frame JavaScript.
              ...(origin === undefined
                ? {}
                : ({
                    "--hud-widget-dx":
                      `calc(${origin.x}px - ${slot.left + slot.width / 2}vw)`,
                    "--hud-widget-dy":
                      `calc(${origin.y}px - ${slot.top + slot.height / 2}vh)`,
                  } as CSSProperties)),
            }}
            aria-label={widget.title}
          >
            <header
              className="hud-widget-head"
              // The tab is capped at the panel's width and its segments
              // ellipsis, so the long ones — a clip's `On: <headline>` — are
              // readable on hover rather than lost.
              title={[widget.title, ...qualifiers].join(" // ")}
            >
              {widget.kind === "video" && widget.live === true && (
                // A rolling channel and a two-minute clip are the same
                // rectangle otherwise, and the difference is exactly what the
                // owner needs to know before he decides to watch it.
                <span className="hud-widget-live">LIVE</span>
              )}
              <span className="hud-widget-title">{widget.title}</span>
              {qualifiers.map((qualifier) => (
                <span key={qualifier} className="hud-widget-source">
                  // {qualifier}
                </span>
              ))}
              <button
                type="button"
                className="hud-widget-close"
                onClick={() => onClose(widget.id)}
                aria-label={`Close ${widget.title}`}
              >
                ×
              </button>
            </header>

            <div className="hud-widget-body">
              {isMedia && (
                // The inset card. The panel is a frame holding a screen, not a
                // screen with a border: the picture sits a few pixels in, on
                // its own opaque ground, with the panel's glass showing in the
                // gap between the two hairlines.
                <div className="hud-widget-card">
                  {widget.kind === "video" && widget.streamUrl !== "" && (
                    <HudVideo
                      src={widget.streamUrl}
                      loop={widget.live !== true}
                      className="hud-widget-video"
                      onError={() => onClose(widget.id)}
                    />
                  )}
                  {widget.kind === "map" && (
                    <MiniMap
                      latitude={widget.latitude}
                      longitude={widget.longitude}
                      zoom={widget.zoom}
                    />
                  )}
                  {widget.kind === "image" && (
                    // A newsroom's own artwork, which sometimes 404s or is
                    // behind a hotlink block. A broken image is a grey box that
                    // reads as a bug, so the panel closes itself rather than
                    // sit there — the same contract the video panel has.
                    <img
                      className="hud-widget-image"
                      src={widget.imageUrl}
                      alt={widget.title}
                      loading="lazy"
                      onError={() => onClose(widget.id)}
                    />
                  )}
                </div>
              )}
              {widget.kind === "article" && (
                <div className="hud-widget-article">
                  <p className="hud-widget-article-body">{widget.body}</p>
                </div>
              )}
              {widget.kind === "note" && (
                <div className="hud-widget-note">
                  {widget.lines.map((line, lineIndex) => (
                    <p key={lineIndex}>{line}</p>
                  ))}
                </div>
              )}
            </div>

            {/*
              No footer.

              A `.hud-widget-chyron` strip used to run across the panel floor
              carrying the subtitle, on the theory that it was the reel's lower
              third. It is not: the lower third in dash_A.jpg is Sky News's own
              chyron, burned into the broadcast, not chrome this HUD draws. No
              reference frame puts a bar on a panel's floor — dash_chart.jpg and
              dash_headlines.jpg both run the glass clear to the bottom edge
              below the last line of content, and the source lives in the tab.
              The subtitle went up there with it as a second `//` qualifier.
            */}
          </section>
        );
      })}

      <button
        type="button"
        className="hud-widget-clear"
        onClick={onCloseAll}
      >
        [ clear {widgets.length} ]
      </button>
    </div>
  );
}
