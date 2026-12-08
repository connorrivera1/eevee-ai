/*
 * Map warm-up: the engine is built before anything asks to see it.
 *
 * Lives in its own module rather than in `MapScene.tsx` for a mechanical
 * reason — a file that exports both a component and plain functions loses
 * React Fast Refresh for that component. The split is also honest: none of
 * this is rendering. It is the style ladder, the interaction contract, and
 * the call that gets a WebGL context onto the machine early.
 */
import { prewarmMap, type WarmMapSpec } from "./mapEngine";
// The DAY grade of the reel cartography (owner, 2026-08-07: locations in
// "day-time and like a cream color instead of dark blue"; the globe still
// hangs in dark space with stars). reelMap.style.json remains the night
// source the grade derives from — scripts/makeReelDayStyle.py.
import reelMapStyle from "./assets/reelDay.style.json";
import reelDarkStyle from "./assets/reelDark.style.json";
import { GLOBE_ZOOM } from "./mapSceneModel";

/**
 * Basemap ladder, richest first (owner direction: identical to the reel).
 *
 * 0 — `assets/reelMap.style.json` (`scripts/makeReelMapStyle.py`): OSM
 *     Liberty forked to the reel frames — keyless OpenMapTiles vector tiles
 *     from OpenFreeMap with the full cartography the frames show: dense
 *     labels, route shields (sprite interstates, green/blue pills
 *     elsewhere), green park names, letterspaced state caps, the pale
 *     violet road web with glow on the majors, water as a void.
 * 1 — `assets/reelDark.style.json`: the earlier CARTO fork in the same
 *     palette; honest fallback if OpenFreeMap is unreachable.
 * 2 — plain dark raster tiles; last resort, never sits black.
 */
export const RASTER_FALLBACK = {
  version: 8 as const,
  sources: {
    base: {
      type: "raster" as const,
      tiles: [
        "https://a.basemaps.cartocdn.com/dark_all/{z}/{x}/{y}.png",
        "https://b.basemaps.cartocdn.com/dark_all/{z}/{x}/{y}.png",
      ],
      tileSize: 256,
      attribution: "© OpenStreetMap contributors © CARTO",
    },
  },
  layers: [
    { id: "bg", type: "background" as const, paint: { "background-color": "#040405" } },
    { id: "base", type: "raster" as const, source: "base", paint: { "raster-contrast": 0.05 } },
  ],
};

export function styleFor(index: number): Record<string, unknown> {
  // Cloned so MapLibre's in-place mutations never touch the module assets.
  if (index === 0) {
    return JSON.parse(JSON.stringify(reelMapStyle)) as Record<string, unknown>;
  }
  if (index === 1) {
    return JSON.parse(JSON.stringify(reelDarkStyle)) as Record<string, unknown>;
  }
  return JSON.parse(JSON.stringify(RASTER_FALLBACK)) as Record<string, unknown>;
}

/**
 * What "interactive" means here.
 *
 * The surface booted with `interactive: false`, so the owner could not zoom at
 * all — which is the whole of his "I should see street names if I zoom in
 * enough". The style has rendered street names from z15 the entire time; they
 * were simply unreachable. Turning input on is not a plain flag flip though,
 * because two of MapLibre's default gestures would break the look:
 *
 *   * **Rotate and tilt are removed as input.** Every reference frame is flat,
 *     top-down and north-up — no perspective convergence in the road web,
 *     labels upright. A stray two-finger twist would leave the surface in a
 *     projection the cartography was never graded for, with no control to get
 *     back. Only the *gestures* go: `maxPitch` is left alone so a later camera
 *     plan can still be given a pitch or a bearing deliberately.
 *   * **Keyboard navigation is off.** Arrow keys, `+`/`-` and shift-arrows
 *     belong to the HUD around the map. A full-bleed map that swallows them
 *     would be the map hijacking the app.
 *
 * `maxZoom` 18 is two levels past where street names start, and about as far
 * as z14 tiles overzoom before the geometry turns to mush. `minZoom` 2 keeps
 * the owner from pulling out past the resting globe into a repeating world.
 */
export const MAP_INTERACTION = {
  interactive: true,
  maxZoom: 18,
  minZoom: 2,
  dragRotate: false,
  pitchWithRotate: false,
  touchPitch: false,
  keyboard: false,
  boxZoom: false,
  attributionControl: false,
} as const;

export function warmSpec(styleIndex: number): WarmMapSpec {
  return {
    styleIndex,
    style: () => styleFor(styleIndex),
    options: {
      ...MAP_INTERACTION,
      center: [0, 20],
      zoom: GLOBE_ZOOM,
      // "Almost instant" (owner direction): the default 300ms symbol fade is
      // a third of a second of blank canvas after every tile arrives, and a
      // bigger tile cache means going back to somewhere already visited
      // paints from memory instead of the network.
      fadeDuration: 90,
      maxTileCacheSize: 1024,
    },
  };
}

// Built at app start, not at first raise. `App` imports this module eagerly
// and only mounts the component when the map view is raised, so module scope
// is the earliest hook available and the one that actually keeps the cost off
// the owner's critical path. Everything about it is guarded: no DOM, no
// WebGL, or no engine and this is a no-op.
prewarmMap(warmSpec(0));

/**
 * Build the map engine now, before anyone asks to see it.
 *
 * Module scope above already fires this at app start, which is earlier than
 * any wake. This export exists so waking can fire it AGAIN, and that is not
 * redundant: `prewarmMap` returns immediately when a warm map exists, so the
 * second call costs nothing in the normal case — but it is the only thing
 * that recovers the one case that actually bites, where the boot-time attempt
 * returned nothing because WebGL was not ready yet (a machine still waking,
 * a GPU still being handed to the process). Without this, that failure is
 * permanent for the session and every map request pays a cold engine.
 *
 * Owner direction, 2026-08-05: "once I wake up Eevee, the map is already pre
 * loaded."
 */
export function prewarmMapSurface(): void {
  prewarmMap(warmSpec(0));
}
