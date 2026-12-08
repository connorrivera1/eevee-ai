import { useEffect, useRef } from "react";
import { loadMapLibre, type MapLike } from "./mapEngine";
import reelMapStyle from "./assets/reelDay.style.json";
import { ARRIVE_ZOOM } from "./mapSceneModel";

/**
 * A small, still map for a widget panel.
 *
 * Deliberately not `MapScene`: that surface owns a camera flight, a place
 * card, status readouts and a docked ring, none of which belong inside a
 * 300px panel. What it *does* share is the thing that matters — the same
 * day-grade cartography (`reelDay.style.json`) at the same resting altitude
 * — so a mini map is recognisably the same map the full surface lands on,
 * and it sits on the paper hub in daylight rather than as a dark hole.
 *
 * No flight and no interaction: a widget is a readout, and a camera animation
 * inside one competes with whatever the owner is actually looking at.
 */
export default function MiniMap({
  latitude,
  longitude,
  zoom = ARRIVE_ZOOM,
}: {
  latitude: number;
  longitude: number;
  zoom?: number;
}) {
  const containerRef = useRef<HTMLDivElement | null>(null);
  const mapRef = useRef<MapLike | null>(null);

  useEffect(() => {
    let disposed = false;
    let created: MapLike | null = null;
    let observer: ResizeObserver | null = null;

    async function boot() {
      const el = containerRef.current;
      if (el === null) return;
      let gl;
      try {
        gl = await loadMapLibre();
      } catch {
        // The panel simply stays dark. A mini map is supporting context; it
        // is not worth an error state of its own inside a 300px box.
        return;
      }
      if (disposed) return;
      try {
        const map = new gl.Map({
          container: el,
          style: JSON.parse(JSON.stringify(reelMapStyle)) as Record<string, unknown>,
          center: [longitude, latitude],
          zoom,
          attributionControl: false,
          interactive: false,
        });
        created = map;
        mapRef.current = map;

        // A widget animates in, so its container can still be laying out when
        // the engine reads its size. MapLibre measures once at construction
        // and a zero-sized canvas then renders nothing at all — the panel
        // came up blank with no error, which reads as a broken map rather
        // than a mistimed one. Watching the box and resizing is the fix, and
        // it also covers the window being resized under a pinned panel.
        if (typeof ResizeObserver === "function") {
          observer = new ResizeObserver(() => {
            try {
              map.resize?.();
            } catch {
              /* the engine is going away */
            }
          });
          observer.observe(el);
        }
      } catch {
        /* same reasoning as above */
      }
    }

    void boot();
    return () => {
      disposed = true;
      observer?.disconnect();
      observer = null;
      created?.remove();
      mapRef.current = null;
    };
    // Rebuilt on a new location rather than flown: each widget is one place.
  }, [latitude, longitude, zoom]);

  return <div className="hud-widget-map" ref={containerRef} aria-hidden="true" />;
}
