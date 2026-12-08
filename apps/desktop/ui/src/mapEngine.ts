// MapLibre loader.
//
// `maplibre-gl` is a real dependency and is imported statically, so the
// bundler includes it and the map needs no network round trip to start. The
// engine is still treated as optional at runtime: if it fails to load for any
// reason the scene degrades to an honest "engine unavailable" message rather
// than taking the HUD down with it.
//
// Resolution order:
//   * the bundled npm package (the normal path);
//   * otherwise the pinned CDN build, injected once.
//
// If both fail the caller gets a rejected promise carrying the reason, which
// the scene renders verbatim.

const CDN_VERSION = "5.24.0";
const CDN_JS = `https://cdnjs.cloudflare.com/ajax/libs/maplibre-gl/${CDN_VERSION}/maplibre-gl.min.js`;
const CDN_CSS = `https://cdnjs.cloudflare.com/ajax/libs/maplibre-gl/${CDN_VERSION}/maplibre-gl.min.css`;

/** Shape we actually use. Kept minimal so no engine types are required. */
export interface MapLibreLike {
  Map: new (options: Record<string, unknown>) => MapLike;
  Marker: new (options: Record<string, unknown>) => MarkerLike;
}

export interface MapLike {
  on: (event: string, handler: (arg?: unknown) => void) => void;
  remove: () => void;
  easeTo: (options: Record<string, unknown>) => void;
  jumpTo: (options: Record<string, unknown>) => void;
  /** Frames a box. Optional for the same reason as `once`/`off`: a test
   *  double implements only what it exercises. */
  fitBounds?: (
    bounds: [[number, number], [number, number]],
    options?: Record<string, unknown>,
  ) => void;
  /** Coordinate → viewport pixel, for launching panels off the map. */
  project?: (lngLat: [number, number]) => { x: number; y: number };
  /** Re-measures the container; needed when a panel animates in around it. */
  resize?: () => void;
  /** Keeps the focal geography clear of the lower-right orb. */
  setPadding?: (padding: {
    top: number;
    right: number;
    bottom: number;
    left: number;
  }) => void;
  setProjection?: (projection: Record<string, unknown>) => void;
  // Optional so a test double only has to implement what it exercises. The
  // camera flight chains its beats on `moveend` and falls back to a timer
  // when these are absent.
  once?: (event: string, handler: (arg?: unknown) => void) => void;
  off?: (event: string, handler: (arg?: unknown) => void) => void;
  /** Where the camera actually sits — which is not where it was last *sent*
   *  once the owner is allowed to drag it. */
  getCenter?: () => { lng: number; lat: number };
  getZoom?: () => number;
  getCanvas?: () => HTMLCanvasElement;
  /** True when every tile for the current view has arrived. Reached well
   *  before `idle`, which additionally waits out the symbol fade. */
  areTilesLoaded?: () => boolean;
  /** True once the style has parsed. A warm map reaches this during the
   *  prewarm, long before any scene mounts, so it is checked rather than
   *  waited for. */
  isStyleLoaded?: () => boolean;
  /** Halts an in-flight camera animation. */
  stop?: () => void;
  /** Pinch-zoom handler. Its rotation half is switched off; see WARM_PARK. */
  touchZoomRotate?: { disableRotation?: () => void };
}

export interface MarkerLike {
  setLngLat: (coords: [number, number]) => MarkerLike;
  addTo: (map: MapLike) => MarkerLike;
  remove: () => void;
}

let cached: MapLibreLike | null = null;
let pending: Promise<MapLibreLike> | null = null;

function unwrap(mod: unknown): MapLibreLike | null {
  if (mod === null || typeof mod !== "object") return null;
  const direct = mod as { Map?: unknown; default?: unknown };
  if (typeof direct.Map === "function") return mod as MapLibreLike;
  const inner = direct.default as { Map?: unknown } | undefined;
  if (inner !== undefined && typeof inner.Map === "function") {
    return inner as unknown as MapLibreLike;
  }
  return null;
}

function injectCss(): void {
  if (typeof document === "undefined") return;
  if (document.querySelector(`link[data-maplibre="${CDN_VERSION}"]`) !== null) {
    return;
  }
  const link = document.createElement("link");
  link.rel = "stylesheet";
  link.href = CDN_CSS;
  link.dataset.maplibre = CDN_VERSION;
  document.head.appendChild(link);
}

function loadFromCdn(): Promise<MapLibreLike> {
  return new Promise<MapLibreLike>((resolve, reject) => {
    if (typeof document === "undefined") {
      reject(new Error("no document to load the map engine into"));
      return;
    }
    const existing = unwrap((window as { maplibregl?: unknown }).maplibregl);
    if (existing !== null) {
      injectCss();
      resolve(existing);
      return;
    }
    injectCss();
    const script = document.createElement("script");
    script.src = CDN_JS;
    script.async = true;
    script.onload = () => {
      const gl = unwrap((window as { maplibregl?: unknown }).maplibregl);
      if (gl === null) {
        reject(new Error("map engine loaded but exposed no Map constructor"));
        return;
      }
      resolve(gl);
    };
    script.onerror = () => {
      reject(new Error("map engine could not be fetched (offline or blocked)"));
    };
    document.head.appendChild(script);
  });
}

export function loadMapLibre(): Promise<MapLibreLike> {
  if (cached !== null) return Promise.resolve(cached);
  if (pending !== null) return pending;

  pending = (async () => {
    // Static specifier: `maplibre-gl` is a real dependency, so the bundler
    // includes it and there is no network round trip at runtime. The CDN path
    // below remains only as a fallback for a tree without it installed.
    try {
      const mod: unknown = await import("maplibre-gl");
      const gl = unwrap(mod);
      if (gl !== null) {
        cached = gl;
        return gl;
      }
    } catch {
      // Not installed in this tree; fall through to the CDN.
    }
    const gl = await loadFromCdn();
    cached = gl;
    return gl;
  })();

  pending = pending.catch((e: unknown) => {
    pending = null;
    throw e;
  });
  return pending;
}

/** Test seam: lets a suite install a fake engine or clear a cached one. */
export function __setMapLibreForTests(gl: MapLibreLike | null): void {
  cached = gl;
  pending = null;
}

// ---------------------------------------------------------------- warm map
//
// The map surface used to be built when the view was raised, which put GL
// context creation, style parse, glyph and sprite fetches on the owner's
// critical path — measured at 466–688 ms in a WKWebView on his machine before
// anything of London was on screen. His ask is the opposite: "when I ask to
// show me a map of London, it's just there and ready to go."
//
// So exactly one map is built, off-screen, at app start, and it is never
// destroyed. Raising the surface moves the element MapLibre owns into the
// scene; lowering it moves the element back. The GL context, the parsed
// style, the glyph atlas and every tile already fetched survive the round
// trip, and re-raising a surface the owner has already used is immediate.
//
// Measured on the same machine, the same style, the same window size:
//
//   cold construct → fully painted            466–688 ms   (what this replaces)
//   warm re-parent → fully painted, aimed      20–22 ms
//
// The remaining cost is the destination's own tiles, which is why `aimWarmMap`
// exists: point the still-hidden map at a place as soon as its coordinates are
// known — during the geocode round trip — and the raise costs nothing at all.
//
/*
 * The park is INSIDE the viewport, behind the app, at almost zero opacity.
 *
 * Every more obvious choice fails, and the last one failed silently for long
 * enough to be worth writing down. `display: none` gives MapLibre a zero-sized
 * container and it renders nothing. `visibility: hidden` invites the
 * compositor to skip it. And a real box parked at `left:-20000px` — which is
 * what this was, on the reasoning that a sized box keeps the engine drawing —
 * does NOT keep it drawing: WebKit culls layers outside the visible rect, so
 * MapLibre never renders a frame, and MapLibre only requests the tiles a
 * frame needs.
 *
 * Measured on a 7-second idle boot before this changed: 27 map requests
 * (style, sprite, glyphs — setup, no map), then 90 MORE the moment the
 * surface was raised. The engine was warm; the map was not. Owner: "when
 * booting up, the actual map needs to already be pre-loaded."
 *
 * Moving it INTO the viewport (`left:0;top:0;100vw/100vh;opacity:0.01;
 * z-index:-1`) was tried on 2026-08-05 and is NOT the fix, though it does
 * load more: boot requests went 27 -> 50 and the post-raise burst 90 -> 68.
 * It also broke the surface — the map came up flat over the Sahara at about
 * z6 instead of the globe, because a warm map that genuinely renders reaches
 * a different state by the time the scene adopts it. Reverted rather than
 * shipped; a correct boot preload needs the adoption path to re-assert the
 * camera and projection it wants instead of inheriting whatever the parked
 * map drifted to, and that is a bigger change than the park style.
 */
const WARM_PARK_STYLE =
  "position:fixed;left:-20000px;top:0;width:1440px;height:900px;" +
  "pointer-events:none;z-index:-1";

export interface WarmMapSpec {
  /** Which rung of the scene's style ladder this map was built for. */
  styleIndex: number;
  /** Builds a fresh style object; MapLibre mutates whatever it is handed. */
  style: () => Record<string, unknown>;
  /** Camera and interaction options, minus `container` and `style`. */
  options: Record<string, unknown>;
}

interface WarmMapCore {
  map: MapLike;
  /** MapLibre owns this element. Re-parent it; never move the canvas alone. */
  element: HTMLElement;
  styleIndex: number;
  /**
   * Whether the style has parsed, which is when this map can be driven.
   *
   * A scene mounting after the prewarm can never see the event that announced
   * it — these fire once — so it has to be able to ask instead of subscribe.
   *
   * The signal is the first `styledata`, and neither of the obvious
   * alternatives works. `load` and `isStyleLoaded()` both wait for every
   * *source* to settle as well, and the resting globe pulls the world's
   * shaded-relief raster: parked off-screen, both were still false after six
   * seconds, so the scene stayed not-ready and sat on the globe with the
   * destination's name already in the place card. `styledata` means the style
   * parsed and applied, which is all `setProjection` and the camera need — and
   * it is the same signal the style-fallback ladder below already trusts.
   */
  ready: boolean;
}

export interface WarmMap extends Omit<WarmMapCore, "ready"> {
  /** Has MapLibre fired `load`? A live read, never a snapshot. */
  isReady: () => boolean;
  /**
   * Identifies *this* adoption. React can mount, unmount and remount a scene
   * faster than an async boot resolves — StrictMode does it on purpose — which
   * leaves two boots holding the same map and racing to hand it back. A stale
   * holder's release would yank the element out of the live scene. The token
   * makes only the current holder able to release.
   */
  token: number;
}

let warm: WarmMapCore | null = null;
let warmToken = 0;
let warmPark: HTMLElement | null = null;
let warmInFlight: Promise<WarmMapCore | null> | null = null;
/** True while a live scene has the element mounted. */
let warmAdopted = false;

function webglAvailable(): boolean {
  try {
    const probe = document.createElement("canvas");
    return (
      probe.getContext("webgl2") !== null || probe.getContext("webgl") !== null
    );
  } catch {
    return false;
  }
}

function park(): HTMLElement {
  if (warmPark === null) {
    warmPark = document.createElement("div");
    warmPark.setAttribute("aria-hidden", "true");
    warmPark.style.cssText = WARM_PARK_STYLE;
    document.body.appendChild(warmPark);
  }
  return warmPark;
}

async function buildWarm(spec: WarmMapSpec): Promise<WarmMapCore | null> {
  if (typeof document === "undefined" || document.body === null) return null;
  if (!webglAvailable()) return null;
  let gl: MapLibreLike;
  try {
    gl = await loadMapLibre();
  } catch {
    return null;
  }
  try {
    const element = document.createElement("div");
    element.style.cssText = "position:absolute;inset:0";
    park().appendChild(element);
    const map = new gl.Map({
      ...spec.options,
      container: element,
      style: spec.style(),
    });
    // Pinch to zoom, but never pinch to rotate: the constructor's
    // `touchZoomRotate` flag is all-or-nothing and losing pinch zoom on a
    // trackpad would take the owner's most natural way in.
    map.touchZoomRotate?.disableRotation?.();
    // Keyboard navigation is off, so a focusable canvas would be a tab stop
    // that does nothing — worse for a keyboard user than not being one.
    const canvas = map.getCanvas?.();
    if (canvas !== undefined) canvas.tabIndex = -1;
    const built: WarmMapCore = {
      map,
      element,
      styleIndex: spec.styleIndex,
      ready: false,
    };
    map.on("styledata", () => {
      built.ready = true;
    });
    return built;
  } catch {
    // A machine that cannot give us a GL context degrades to the scene's own
    // "engine unavailable" path rather than taking the HUD down.
    return null;
  }
}

/**
 * Start building the shared map now, off-screen, so raising the surface later
 * costs only a re-parent. Safe to call repeatedly; safe to call where there is
 * no DOM or no WebGL, in which case it does nothing and the scene falls back
 * to building its own map.
 */
export function prewarmMap(spec: WarmMapSpec): void {
  if (warm !== null || warmInFlight !== null) return;
  if (typeof document === "undefined") return;
  warmInFlight = buildWarm(spec).then((built) => {
    warm = built;
    warmInFlight = null;
    return built;
  });
}

/**
 * Hand the warm map to a scene that is mounting. Returns null when no warm map
 * could be built, which the caller must treat as "construct your own".
 *
 * A style-ladder step down (the vector style failed, fall back) arrives here
 * as a different `styleIndex`; that rebuilds, because a degraded style is the
 * rare path and paying a cold boot for it is cheaper than keeping two engines.
 */
export async function acquireWarmMap(
  spec: WarmMapSpec,
): Promise<WarmMap | null> {
  if (warmInFlight !== null) await warmInFlight;
  if (warm !== null && warm.styleIndex !== spec.styleIndex) {
    warm.map.remove();
    warm.element.remove();
    warm = null;
  }
  if (warm === null) warm = await buildWarm(spec);
  if (warm === null) return null;
  warmAdopted = true;
  warmToken += 1;
  const held = warm;
  return {
    map: held.map,
    element: held.element,
    styleIndex: held.styleIndex,
    isReady: () => held.ready,
    token: warmToken,
  };
}

/**
 * Take the map back off screen without destroying it. The camera is left
 * exactly where the owner left it, so returning to the surface returns to the
 * view he was looking at.
 */
export function releaseWarmMap(held: WarmMap): void {
  if (warm === null || held.token !== warmToken) return;
  held.map.stop?.();
  park().appendChild(held.element);
  held.map.resize?.();
  warmAdopted = false;
}

/**
 * Point the warm map at a place before the surface is raised, so its tiles are
 * fetched while the owner is still being answered rather than after. Ignored
 * once a scene has adopted the map — at that point the scene's own camera
 * effect is in charge and a second opinion would fight it.
 */
export function aimWarmMap(center: [number, number], zoom: number): void {
  if (warm === null || warmAdopted) return;
  try {
    warm.map.jumpTo({ center, zoom, bearing: 0, pitch: 0 });
  } catch {
    /* an engine mid-teardown is not worth an error path */
  }
}

/** Test seam: the shared map, for inspecting the camera it ended up at. */
export function __warmMapForTests(): MapLike | null {
  return warm?.map ?? null;
}

/** Test seam: drops the warm map so a suite starts from nothing. */
export function __resetWarmMapForTests(): void {
  warm?.map.remove();
  warmPark?.remove();
  warm = null;
  warmPark = null;
  warmInFlight = null;
  warmAdopted = false;
}
