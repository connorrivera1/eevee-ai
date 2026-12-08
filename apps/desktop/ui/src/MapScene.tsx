import { useEffect, useRef, useState } from "react";
import {
  acquireWarmMap,
  loadMapLibre,
  releaseWarmMap,
  type MapLike,
  type MarkerLike,
  type WarmMap,
} from "./mapEngine";
import EeveeRing from "./EeveeRing";
import {
  PIN_PRECISION_LABEL,
  describePins,
  describePlace,
  describeStatus,
  globeProjectionSpec,
  planArrivalDrift,
  planCameraFlight,
  planPinFraming,
  separationKm,
  starField,
  starOpacityForZoom,
  type CameraStep,
  type FlightEasing,
  type GeoPlace,
  type MapArrival,
  type MapPin,
  type MapPoi,
  type MapStatus,
} from "./mapSceneModel";
import { registerMapProjector } from "./mapProjection";
import { warmSpec } from "./mapWarmup";
import { isNightWatch } from "./quietHours";
import "./mapScene.css";

interface MapSceneProps {
  place: GeoPlace | null;
  pois: MapPoi[];
  /** Located events for "where did this happen"; see `mapSceneModel`. */
  pins?: MapPin[];
  status: MapStatus;
  /** Set false to land immediately — used by reduced-motion callers. */
  animate?: boolean;
  /**
   * Fired when the camera settles, with what it just did. The surface is the
   * only thing that knows whether a request travelled or simply landed, and
   * that is precisely the distinction the spoken confirmation turns on.
   */
  onArrive?: (arrival: MapArrival) => void;
  /** Renders the "Back to hub" control when provided. */
  onExit?: () => void;
  /**
   * True when the native Apple MapKit pane is the map surface (the desktop
   * app). The web engine never boots in this mode — the scene is a dark
   * backdrop with Eevee's chrome around the native pane, so nothing stale
   * flashes before Apple's map appears.
   */
  nativeFramed?: boolean;
  /** Whether the microphone is off. */
  muted?: boolean;
  /** Clicking the orb turns the microphone off, or back on. */
  onToggleMute?: () => void;
  /** App owns one persistent shell ring; standalone renders keep this true. */
  showOrb?: boolean;
}

/**
 * Rate curves for the traverse beats; see `FlightEasing` for why they are not
 * all ease-in-out. Quadratic rather than cubic on purpose — the seam between
 * two beats is where a mismatch shows, and quadratic leaves the boundary at
 * twice the mean rate against cubic's three times, which is close enough to
 * the linear rotation's own rate to read as continuous.
 */
const EASING: Record<FlightEasing, (t: number) => number> = {
  in: (t) => t * t,
  linear: (t) => t,
  out: (t) => t * (2 - t),
};

const CATEGORY_LABEL: Record<MapPoi["category"], string> = {
  restaurant: "Restaurant",
  cafe: "Café",
  bar: "Bar",
  hotel: "Hotel",
  transport: "Transport",
  other: "Place",
};

/** Stable identity, so the default prop does not re-run the marker effect. */
const EMPTY_PINS: MapPin[] = [];

/** The sky, computed once per module — deterministic, so once ever. */
const STARS = starField();

/**
 * The slow push-in after a landing. Fire-and-forget on purpose: MapLibre
 * halts it the instant a gesture or the next scripted move takes the camera,
 * which is exactly the hand-off the surface wants.
 */
function startArrivalDrift(map: MapLike): void {
  const zoom = map.getZoom?.();
  if (zoom === undefined) return;
  const drift = planArrivalDrift(zoom);
  map.easeTo({
    zoom: drift.zoom,
    duration: drift.duration_ms,
    easing: (t: number) => t,
  });
}

/**
 * The map surface: a resting globe until a destination is asked for, then the
 * destination — directly, on the first request, and across one arc on every
 * one after it. See `mapSceneModel`'s header for why it is not a globe flight.
 *
 * MapLibre is loaded with a dynamic import so a missing or broken map engine
 * degrades to an honest message instead of taking the HUD down with it.
 */
export default function MapScene({
  place,
  pois,
  pins = EMPTY_PINS,
  status,
  animate = true,
  onArrive,
  onExit,
  nativeFramed = false,
  muted,
  onToggleMute,
  showOrb = true,
}: MapSceneProps) {
  const containerRef = useRef<HTMLDivElement | null>(null);
  // The starfield fades with the projection blend, driven straight from the
  // engine's move events — a ref write, never React state, because it changes
  // every frame of a traverse.
  const starsRef = useRef<HTMLDivElement | null>(null);
  // The scene root, for `data-sky`: the same blend band decides whether the
  // chrome sits over black space (white ink) or the day-time street map
  // (paper ink). An attribute write on the engine's move tick, like the sky.
  const sceneRef = useRef<HTMLDivElement | null>(null);
  /** Eevee's limb glow, sized and faded on the same tick as the stars. */
  // `unknown` deliberately: the module is optional, so nothing here may depend
  // on its types being present at build time.
  const mapRef = useRef<MapLike | null>(null);
  const markersRef = useRef<MarkerLike[]>([]);
  const pinMarkersRef = useRef<MarkerLike[]>([]);
  const flightRef = useRef<number | null>(null);
  // Abandons an in-progress traverse. The flight chain advances on `moveend`,
  // so anything else that moves the camera would end the current beat and be
  // immediately overridden by the next one; whoever takes the camera has to
  // call this first.
  const abandonFlightRef = useRef<(() => void) | null>(null);
  // Read inside the flight runner, which outlives the render that started it.
  // Held in a ref rather than depended on, so a parent re-render that hands
  // down a fresh closure cannot restart a move already in progress.
  const arriveRef = useRef(onArrive);
  useEffect(() => {
    arriveRef.current = onArrive;
  }, [onArrive]);
  // The last destination the camera actually landed on. Null means the map is
  // still on its resting globe, which is what makes the first request a
  // direct arrival and every one after it a crossing.
  const lastPlaceRef = useRef<GeoPlace | null>(null);
  // True once the owner has moved the camera himself since the last scripted
  // arrival. MapLibre already stops an in-flight animation the moment a
  // gesture starts, so this is not about interrupting the flight — it is about
  // the *next* flight knowing where it is actually setting off from.
  const userMovedRef = useRef(false);
  const [engineError, setEngineError] = useState<string | null>(null);
  const [ready, setReady] = useState(false);
  // 0 = Apple-dark vector, 1 = raster fallback. A ref because the fallback
  // decision happens inside the boot effect's own timers.
  const styleIndexRef = useRef(0);
  const [styleIndex, setStyleIndex] = useState(0);
  // True only when the Apple-dark style genuinely failed and plain tiles
  // are showing — surfaced in the readout, never silent.
  const [degraded, setDegraded] = useState(false);
  // True while a direct arrival is waiting for its first tiles; see the
  // camera effect for why the canvas is held back rather than shown empty.
  const [settling, setSettling] = useState(false);
  const [phase, setPhase] = useState<CameraStep["phase"] | null>(null);

  // --- native sky ----------------------------------------------------------
  // In native mode the Apple pane owns the camera and MapLibre never boots,
  // so `syncSky` below never runs. This poll is its stand-in: read the
  // camera's altitude a few times a second, fade the stars in across the
  // approach to space, and flip `data-sky` + the pane's grade when the
  // camera crosses the space/ground band — dark reel violet above, cream
  // day-time below (owner, 2026-08-07). Hysteresis on the flip so hovering
  // near the band cannot strobe the appearance.
  useEffect(() => {
    if (!nativeFramed) return;
    const tauri = window.__TAURI__;
    if (tauri === undefined) return;
    let disposed = false;
    let mode: "space" | "ground" = "space";
    const GROUND_BELOW_M = 2_000_000;
    const SPACE_ABOVE_M = 3_000_000;
    const STARS_FROM_M = 4_000_000;
    const STARS_FULL_M = 8_000_000;
    const tick = async () => {
      let altitude: number | null;
      try {
        altitude = await tauri.core.invoke<number | null>("native_map_altitude");
      } catch {
        return; // pane not up yet; the next tick asks again
      }
      if (disposed || altitude === null || typeof altitude !== "number") return;
      if (starsRef.current !== null) {
        const sphere = Math.max(
          0,
          Math.min(1, (altitude - STARS_FROM_M) / (STARS_FULL_M - STARS_FROM_M)),
        );
        starsRef.current.style.opacity = String(sphere);
      }
      // The night watch holds the pane on its dark sky at every altitude —
      // a cream street map at 3am is exactly the white the owner asked out
      // of the room.
      const next = isNightWatch(new Date())
        ? "space"
        : mode === "space"
          ? altitude < GROUND_BELOW_M
            ? "ground"
            : "space"
          : altitude > SPACE_ABOVE_M
            ? "space"
            : "ground";
      if (next !== mode) {
        mode = next;
        sceneRef.current?.setAttribute("data-sky", next);
        void tauri.core
          .invoke("native_map_sky", { dark: next === "space" })
          .catch(() => {});
      }
    };
    void tick();
    const id = window.setInterval(() => void tick(), 400);
    return () => {
      disposed = true;
      window.clearInterval(id);
    };
  }, [nativeFramed]);

  // --- engine boot ---------------------------------------------------------
  useEffect(() => {
    let disposed = false;
    let held: WarmMap | null = null;
    let observer: ResizeObserver | null = null;
    // The map outlives this effect, so every listener hung on it has to come
    // back off. Left attached they accumulate one full set per raise, and by
    // the tenth trip to the map every engine event is running ten copies of
    // the same handler against nine dead scenes.
    const bound: Array<[string, (arg?: unknown) => void]> = [];
    const listen = (
      map: MapLike,
      event: string,
      handler: (arg?: unknown) => void,
    ) => {
      map.on(event, handler);
      bound.push([event, handler]);
    };

    // Native mode: the Apple pane is the map. Booting a second engine under
    // it wastes tiles and paints exactly the stale-looking frame the owner
    // told us to kill.
    if (nativeFramed) return;

    async function boot() {
      const el = containerRef.current;
      if (el === null) return;
      try {
        await loadMapLibre();
      } catch (e) {
        if (!disposed) setEngineError(String((e as Error).message ?? e));
        return;
      }
      if (disposed) return;
      try {
        // The engine was built off-screen at app start; raising the surface
        // only moves it here. See `mapEngine`'s warm-map header for the
        // measurements this is worth.
        const warm = await acquireWarmMap(warmSpec(styleIndexRef.current));
        if (disposed || warm === null) {
          // Unmounted while the engine was still resolving: hand the map back
          // here, because the cleanup that ran already saw no holder and would
          // otherwise leave it marked adopted forever.
          if (warm !== null) releaseWarmMap(warm);
          else setEngineError("no WebGL context available for the map");
          return;
        }
        held = warm;
        const map = warm.map;
        el.appendChild(warm.element);
        mapRef.current = map;

        // The Reel keeps the planet/geography left of the lower-right orb.
        // MapLibre padding moves the actual camera centre (and therefore its
        // hit-testing/projection) instead of faking the composition with a
        // translated canvas. Twenty percent puts the globe at x≈.40 while
        // preserving a full-bleed interactive surface.
        const frameForOrb = () => {
          map.setPadding?.({
            top: 0,
            right: Math.round(el.clientWidth * 0.2),
            bottom: 0,
            left: 0,
          });
        };
        frameForOrb();

        // MapLibre measures its container once, and this one is inside a view
        // that crossfades in — so the first measurement can be of a box that
        // has not finished laying out. Watching the box covers that and the
        // window being resized under a raised map.
        if (typeof ResizeObserver === "function") {
          observer = new ResizeObserver(() => {
            try {
              map.resize?.();
              frameForOrb();
            } catch {
              /* the engine is going away */
            }
          });
          observer.observe(el);
        }
        map.resize?.();

        // Any gesture the owner makes carries the DOM event that caused it;
        // a scripted flight does not. That is the whole distinction the
        // camera effect needs to tell "he dragged somewhere" apart from
        // "we flew somewhere".
        const noteUserMove = (e?: unknown) => {
          const native = (e as { originalEvent?: unknown } | undefined)
            ?.originalEvent;
          if (native !== undefined) userMovedRef.current = true;
        };
        listen(map, "dragstart", noteUserMove);
        listen(map, "zoomstart", noteUserMove);

        // The sky follows the camera, not React: opacity is written straight
        // onto the layer on every engine move so the stars fade through the
        // projection blend band in lockstep with the world going flat.
        //
        // There used to be a second rider here: `.map-atmosphere`, a CSS ring
        // standing in for an engine halo, sized each frame from
        // `globeDiameterPx(zoom)`. It is gone, and the reason is worth
        // keeping. Its radius came from zoom ALONE, while the sphere
        // MapLibre actually draws depends on the viewport too — so the two
        // agreed at whatever window size it was tuned at and drifted apart
        // everywhere else, drawing a hard bright circle sitting inside the
        // planet. Owner report: "Globe looks weird with this on it. I
        // wouldn't mind it if it actually fit around the globe, but it
        // doesn't." A decoration that has to be kept in sync with a shader's
        // geometry by re-deriving it will drift again; the engine's own limb
        // fits by construction, and the reference frames show a soft limb
        // rather than a drawn ring anyway.
        const syncSky = () => {
          const zoom = map.getZoom?.();
          if (zoom === undefined) return;
          const sphere = starOpacityForZoom(zoom);
          if (starsRef.current !== null) {
            starsRef.current.style.opacity = String(sphere);
          }
          // The chrome follows the same band: space is dark content (white
          // ink), the day-time street map is paper (the dark-content scope in
          // styles.css stops matching at ground). Flipped late in the blend so
          // the ink changes while the descent is still moving, not at rest.
          // Under the night watch the day never breaks — the sky stays
          // "space" so the surface reads black like the rest of the room.
          if (sceneRef.current !== null) {
            sceneRef.current.setAttribute(
              "data-sky",
              sphere > 0.4 || isNightWatch(new Date()) ? "space" : "ground",
            );
          }
        };
        listen(map, "move", syncSky);
        syncSky();

        const announceReady = () => {
          if (disposed) return;
          // Set once, here, and never again. Two reasons it has to be exactly
          // once and exactly here:
          //
          //   * *Here*, because `setProjection` against a map whose style has
          //     not parsed is silently dropped, which used to leave the
          //     opening beat flat whenever no destination was pending.
          //   * *Once*, because MapLibre rebuilds the transform and reloads
          //     every tile source on each call. The scene used to switch to
          //     mercator on every arrival, so every place request paid a full
          //     source reload — and the switch itself landed mid-move as a
          //     visible snap. The zoom-interpolated spec makes the same
          //     change of world shape a per-frame cross-fade the camera
          //     passes through on its own way down; see the model's
          //     `GLOBE_SPHERE_MAX_ZOOM`.
          //
          // Guarded: older engines lack the call and should still render a
          // usable, if permanently flat, map.
          try {
            map.setProjection?.(globeProjectionSpec());
          } catch {
            /* flat projection is an acceptable degradation */
          }
          // The panel wall launches its entrances from the point on screen the
          // story is about, which needs the live camera. Registered only once
          // the engine is up, and cleared in the teardown below — a projector
          // closed over a disposed map answers with numbers that mean nothing.
          registerMapProjector((coordinate) => {
            const point = map.project?.([
              coordinate.longitude,
              coordinate.latitude,
            ]);
            return point === undefined ? null : { x: point.x, y: point.y };
          });
          setReady(true);
        };
        // A warm map has almost always parsed its style long before the
        // surface is raised, and these events fire once — waiting for one
        // unconditionally left the scene permanently not-ready, sitting on the
        // resting globe with the destination's name already in the place card.
        if (warm.isReady()) announceReady();
        else listen(map, "styledata", announceReady);

        listen(map, "error", () => {
          /* tile errors are transient and already visible on the surface */
        });
        // Vector fallback, corrected twice: `loaded()` is false during
        // camera animation, and `isStyleLoaded()` ALSO waits for every tile
        // to settle — false indefinitely on a throttled surface, which
        // swapped a perfectly good style for raster tiles. The signal that
        // actually means "the style works" is the first `styledata` (the
        // style parsed and applied); real resource failures announce
        // themselves through error events, which are counted. Each failure
        // steps one rung down the ladder rather than straight to raster.
        if (styleIndexRef.current < 2) {
          // Seeded, not assumed false: on a warm map the style parsed during
          // the prewarm, so a scene subscribing now would never see the
          // event and would step down the ladder on a style that works.
          let styleParsed = warm.isReady();
          let fatalResources = 0;
          listen(map, "styledata", () => {
            styleParsed = true;
          });
          listen(map, "error", (e?: unknown) => {
            const rt = (e as { error?: { message?: string } } | undefined)
              ?.error?.message ?? "";
            if (/style|source|sprite|glyph/i.test(rt)) fatalResources += 1;
          });
          window.setTimeout(() => {
            if (disposed) return;
            if (!styleParsed || fatalResources > 3) {
              const next = styleIndexRef.current + 1;
              styleIndexRef.current = next;
              setStyleIndex(next);
              setDegraded(true);
            }
          }, 12000);
        }
      } catch (e) {
        if (!disposed) setEngineError(`map engine failed to start (${String(e)})`);
      }
    }

    void boot();
    return () => {
      disposed = true;
      if (flightRef.current !== null) window.clearTimeout(flightRef.current);
      observer?.disconnect();
      registerMapProjector(null);
      // The map outlives the scene now, so anything hung off it has to be
      // taken down by hand — markers most of all, which would otherwise
      // accumulate a fresh set of pins on every raise.
      for (const marker of markersRef.current) marker.remove();
      markersRef.current = [];
      for (const marker of pinMarkersRef.current) marker.remove();
      pinMarkersRef.current = [];
      const map = mapRef.current;
      if (map !== null) {
        for (const [event, handler] of bound) map.off?.(event, handler);
      }
      bound.length = 0;
      if (held !== null) releaseWarmMap(held);
      mapRef.current = null;
      lastPlaceRef.current = null;
      userMovedRef.current = false;
      setReady(false);
    };
    // styleIndex is the rebuild trigger for the raster fallback.
  }, [styleIndex, nativeFramed]);

  // --- camera move ---------------------------------------------------------
  useEffect(() => {
    const map = mapRef.current;
    if (map === null || !ready || place === null) return;

    // Two separate questions, which used to share one answer:
    //
    //   *Which move is this?* — decided only by whether a destination has
    //   ever landed on this surface. The first plays the intro (the resting
    //   sphere spins, then falls); every later one is the full traverse.
    //
    //   *Where is it travelling from?* — the camera's live position, once the
    //   owner has moved it himself. Using the last requested place would make
    //   the arc's distance, and so its duration and how far it pulls back, a
    //   claim about a view he is no longer looking at. For the intro the
    //   live position IS the start: the globe spins from wherever it happens
    //   to be turned, which is also what makes the spin genuinely his.
    const landed = lastPlaceRef.current;
    const here = map.getCenter?.();
    const from = !animate || landed === null
      ? null
      : userMovedRef.current && here !== undefined
        ? { latitude: here.lat, longitude: here.lng }
        : landed;
    const resting = animate && landed === null && here !== undefined
      ? { latitude: here.lat, longitude: here.lng }
      : null;
    // The arrival altitude is the place's own when it carries one — the
    // planner reads it, so nothing has to be threaded through here.
    const steps = planCameraFlight(place, { from, resting });
    const step = steps[0];
    const finalStep = steps[steps.length - 1];
    lastPlaceRef.current = place;
    // The scripted move supersedes wherever he had dragged to.
    userMovedRef.current = false;

    // Reported once the camera is where the plan said it would be. `from` is
    // the geocoded place rather than a live centre even when he had dragged,
    // because "you came from London" is the fact worth saying and the pixel he
    // happened to be looking at is not.
    const announceArrival = () => {
      arriveRef.current?.({
        place,
        from: landed,
        phase: finalStep.phase,
        separation_km: from === null ? 0 : separationKm(from, place),
      });
    };

    const camera = {
      center: step.center,
      zoom: step.zoom,
      bearing: step.bearing,
      pitch: step.pitch,
    };

    if (step.motion === "jump") {
      // Updating the map is an external-system write and belongs here; the
      // React state update is deferred so the effect cannot cascade renders.
      map.jumpTo(camera);
      const settle = window.setTimeout(() => setPhase("arrive"), 0);

      // A jump has no intermediate zooms, so there are no parent tiles at the
      // destination's own scale while the real ones arrive — the canvas would
      // assemble in front of the owner and then pop. Hold it back until the
      // engine has what it needs, then fade it in over the chrome, which is
      // already on screen.
      //
      // The signal is `areTilesLoaded`, not `idle`. `idle` additionally waits
      // out MapLibre's 300 ms symbol fade, which is a real 300 ms of the owner
      // looking at chrome after the map is complete — measured on a warm map
      // already sitting on the destination, where every tile was present and
      // `idle` still took 299–301 ms. Checked on `render` rather than
      // immediately, because tile coverage is recomputed as part of a frame
      // and is briefly, wrongly, "all loaded" before the jump is accounted
      // for.
      let revealed = false;
      const reveal = () => {
        if (revealed) return;
        revealed = true;
        window.clearTimeout(cap);
        map.off?.("render", onRender);
        map.off?.("idle", reveal);
        setSettling(false);
      };
      const onRender = () => {
        if (map.areTilesLoaded?.() !== false) reveal();
      };
      // Never hold indefinitely: a slow or partial tile fetch should show the
      // map it does have rather than leave the owner staring at chrome. A
      // warm map always has *something* real to scale up, so this is now a
      // short backstop rather than the several seconds a cold engine needed.
      const cap = window.setTimeout(reveal, 700);
      const begin = window.setTimeout(() => {
        if (!revealed) setSettling(true);
      }, 0);
      map.once?.("idle", reveal);
      // Armed a frame late, for the reason in the comment above.
      const arm = window.setTimeout(() => {
        if (!revealed) map.on("render", onRender);
      }, 0);
      // The place is already there, so the arrival has already happened; the
      // reveal is only the canvas catching up with the camera.
      const spoken = window.setTimeout(announceArrival, 0);
      // The reference frame is never frozen: once the jump has landed, the
      // camera starts its long breath inward. Under the reveal fade the
      // motion is already underway when the canvas appears, which is
      // exactly how the reel reads.
      const drift = window.setTimeout(() => {
        if (animate) startArrivalDrift(map);
      }, 60);

      return () => {
        window.clearTimeout(drift);
        revealed = true;
        window.clearTimeout(settle);
        window.clearTimeout(begin);
        window.clearTimeout(cap);
        window.clearTimeout(arm);
        window.clearTimeout(spoken);
        map.off?.("render", onRender);
        map.off?.("idle", reveal);
        // Release the opacity gate on the way out, and note why this is not
        // merely tidy: `revealed = true` above makes `reveal()` a no-op
        // forever, and clearing `cap` removes the only thing that would have
        // called it. `settling` has no other writer outside this branch, so a
        // second place request arriving inside the 700ms window would run this
        // cleanup with the flag still set and then take the traverse path or
        // the null-place early return — neither of which touches it. The gate
        // is `opacity: 0`, so the result is not a dimmed map but an invisible
        // one, latched for the rest of the session behind live chrome.
        setSettling(false);
      };
    }

    // The traverse, beat by beat. Each beat is a plain `easeTo` with its own
    // rate curve, chained on `moveend` — a single parabolic `flyTo` only
    // *touches* its apex, and the owner asked to reach the globe and watch it
    // turn, which needs the middle beat to hold altitude for a while.
    //
    // Chained on the engine's own end-of-animation event rather than on
    // timers: a timer that fires a frame early restarts the camera from
    // wherever the last beat had got to, which shows up as a stutter exactly
    // at the seam the easing exists to hide.
    let cancelled = false;
    let index = 0;
    let unhook: (() => void) | null = null;
    const abandon = () => {
      cancelled = true;
      unhook?.();
      unhook = null;
      if (flightRef.current !== null) {
        window.clearTimeout(flightRef.current);
        flightRef.current = null;
      }
    };
    abandonFlightRef.current = abandon;
    const runStep = () => {
      if (cancelled) return;
      const current = steps[index];
      setPhase(current.phase);
      map.easeTo({
        center: current.center,
        zoom: current.zoom,
        bearing: current.bearing,
        pitch: current.pitch,
        duration: current.duration_ms,
        easing: EASING[current.easing],
        // Survives the engine's own reduced-motion check: the caller already
        // decided that question by passing `animate`, and a half-run flight
        // is worse than either answer.
        essential: true,
      });
      let advanced = false;
      const advance = () => {
        if (advanced || cancelled) return;
        advanced = true;
        unhook?.();
        unhook = null;
        if (flightRef.current !== null) {
          window.clearTimeout(flightRef.current);
          flightRef.current = null;
        }
        // A gesture during the trip stops the engine's animation, which ends
        // the beat and would otherwise be read here as "that beat finished" —
        // hauling the camera off to the next one out from under his hand. He
        // interrupted the journey; the journey is over.
        if (userMovedRef.current) {
          setPhase("arrive");
          return;
        }
        index += 1;
        if (index < steps.length) {
          runStep();
          return;
        }
        // "arrive" rather than the last beat's own name: the readout says
        // where the camera is, and it is no longer descending.
        setPhase("arrive");
        announceArrival();
        // The descent hands straight into the resting push-in — the camera
        // decelerates to a stop and immediately starts breathing inward, so
        // the end of the journey and the living rest are one movement.
        startArrivalDrift(map);
      };
      map.once?.("moveend", advance);
      unhook = () => map.off?.("moveend", advance);
      // A floor, in case `moveend` never arrives — an interrupted ease, a lost
      // GL context, or a test double that does not emit it. Without it the
      // chain would stop halfway and leave the camera at globe altitude.
      flightRef.current = window.setTimeout(advance, current.duration_ms + 400);
    };
    // Deferred for the same reason as the direct path: the map write is the
    // external-system update this effect exists for, and the React state is
    // only the readout following it.
    const begin = window.setTimeout(runStep, 0);

    return () => {
      window.clearTimeout(begin);
      abandon();
      if (abandonFlightRef.current === abandon) abandonFlightRef.current = null;
    };
  }, [place, ready, animate]);

  // --- event pins ----------------------------------------------------------
  //
  // Separate from the venue markers on purpose: venues are ambient furniture
  // around a destination, and these are the answer to "where did this
  // happen". They also move the camera, which venues never do.
  useEffect(() => {
    let cancelled = false;
    async function sync() {
      const map = mapRef.current;
      if (map === null || !ready) return;
      let gl;
      try {
        gl = await loadMapLibre();
      } catch {
        return;
      }
      if (cancelled) return;

      for (const m of pinMarkersRef.current) m.remove();
      pinMarkersRef.current = [];

      pins.forEach((pin, order) => {
        const el = document.createElement("div");
        el.className = `map-pin precision-${pin.precision}`;
        const mark = document.createElement("span");
        mark.className = "map-pin-mark";
        // The ring is the precision claim made visible: the coordinate is a
        // town's centroid, so the mark covers an area rather than pointing at
        // a spot the geocoder never resolved.
        mark.textContent = String(order + 1);
        const caption = document.createElement("span");
        caption.className = "map-pin-caption";
        const title = document.createElement("span");
        title.className = "map-pin-title";
        title.textContent = pin.label ?? pin.place_name;
        caption.append(title);
        if (pin.time !== null) {
          const when = document.createElement("span");
          when.className = "map-pin-time";
          when.textContent = pin.time;
          caption.append(when);
        }
        el.append(mark, caption);
        el.setAttribute(
          "aria-label",
          `${order + 1}. ${pin.label ?? pin.place_name} — ${pin.place_name},`
            + ` ${PIN_PRECISION_LABEL[pin.precision]}`
            + (pin.time === null ? "" : `, ${pin.time}`),
        );
        const marker = new gl.Marker({ element: el, anchor: "left" });
        marker.setLngLat([pin.longitude, pin.latitude]).addTo(map);
        pinMarkersRef.current.push(marker);
      });

      // Frame them all. `planPinFraming` answers null for an empty set, and
      // that is the whole honesty rule in one branch: a story that resolved
      // nowhere leaves the camera exactly where it was rather than moving to
      // a default that would read as an answer.
      const framing = planPinFraming(pins);
      if (framing === null) return;
      // Marks are a more specific answer than the place they were found in, so
      // they take the camera off a traverse still in flight rather than
      // queueing behind it. Abandoning first is not optional: the flight
      // advances on `moveend`, and the move below would fire exactly that.
      abandonFlightRef.current?.();
      abandonFlightRef.current = null;
      const duration = animate ? framing.duration_ms : 0;
      if (framing.kind === "fit" && framing.bounds !== null) {
        map.fitBounds?.(framing.bounds, {
          padding: framing.padding,
          maxZoom: framing.max_zoom,
          duration,
          essential: true,
        });
        return;
      }
      map.easeTo({
        center: framing.center,
        zoom: framing.zoom,
        bearing: 0,
        pitch: 0,
        duration,
        essential: true,
      });
    }

    void sync();
    return () => {
      cancelled = true;
    };
  }, [pins, ready, animate]);

  // --- venue markers -------------------------------------------------------
  useEffect(() => {
    let cancelled = false;
    async function sync() {
      const map = mapRef.current;
      if (map === null || !ready) return;
      let gl;
      try {
        gl = await loadMapLibre();
      } catch {
        return;
      }
      if (cancelled) return;

      for (const m of markersRef.current) m.remove();
      markersRef.current = [];

      for (const poi of pois) {
        const el = document.createElement("div");
        el.className = `map-poi cat-${poi.category}`;
        const dot = document.createElement("span");
        dot.className = "map-poi-dot";
        const label = document.createElement("span");
        label.className = "map-poi-label";
        label.textContent = poi.name;
        el.append(dot, label);
        // Not `title`: the pins are pointer-transparent so the map underneath
        // stays draggable, which means a hover tooltip would never open.
        el.setAttribute("aria-label", `${poi.name} — ${CATEGORY_LABEL[poi.category]}`);
        const marker = new gl.Marker({ element: el, anchor: "left" });
        marker.setLngLat([poi.longitude, poi.latitude]).addTo(map);
        markersRef.current.push(marker);
      }
    }

    void sync();
    return () => {
      cancelled = true;
    };
  }, [pois, ready]);

  const line = engineError !== null
    ? `Map unavailable — ${engineError}`
    : degraded
      ? `${describeStatus(status)} · STYLE DEGRADED — ${
          styleIndex >= 2 ? "plain tiles" : "fallback cartography"
        }`
      : describeStatus(status);

  return (
    <div
      className={`map-scene${nativeFramed ? " is-native-framed" : ""}`}
      data-sky="space"
      ref={sceneRef}
      aria-label="Map"
    >
      {/* Space. Behind the canvas; the style leaves everything that is not
          the planet transparent, so the sky shows through exactly there. */}
      <div className="map-stars" ref={starsRef} aria-hidden="true">
        <svg width="100%" height="100%">
          {STARS.map((star, i) => (
            <circle
              key={i}
              // The top magnitude gets a soft bloom (owner: "really bright
              // white stars") — a dozen circles carry a filter, not all 220.
              className={star.r >= 2 ? "is-bright" : undefined}
              cx={`${star.x}%`}
              cy={`${star.y}%`}
              r={star.r}
              fill="#ffffff"
              opacity={star.opacity}
            />
          ))}
        </svg>
      </div>
      <div
        className={`map-canvas${settling ? " is-settling" : ""}`}
        ref={containerRef}
      />
      {engineError !== null && (
        <div className="map-engine-error" role="status">
          <p className="map-engine-error-title">MAP ENGINE UNAVAILABLE</p>
          <p className="map-engine-error-detail">{engineError}</p>
        </div>
      )}
      <div className="map-grid" aria-hidden="true" />
      <div className="map-scrim" aria-hidden="true" />
      <div className="map-graticule" aria-hidden="true" />
      {/* No surface-local notch: the shell's persistent-frame-notch rides
          this view too, and two brackets at two widths read as a doubled
          frame (caught on the audio surface, same construction). */}
      {/* Not `aria-hidden` any more when the ring is the microphone switch:
          hiding the only mic control on this surface from assistive tech would
          make it unreachable exactly where he cannot see it. */}
      {showOrb && (
        <div className="map-orb" aria-hidden={onToggleMute ? undefined : true}>
          <EeveeRing muted={muted} onToggleMute={onToggleMute} />
        </div>
      )}
      {/* Bottom-left corner tags, the reel's tiny bracketed flags. */}
      <div className="map-readout" role="status" aria-live="polite">
        {onExit !== undefined && (
          <button type="button" className="map-exit" onClick={onExit}>
            [ &gt; exit ]
          </button>
        )}
        <span className={`map-phase phase-${phase ?? "idle"}`}>
          [ {phase === null ? "standby" : phase} ]
        </span>
        <span className="map-line">{line}</span>
      </div>
      {place !== null && (
        <div className="map-place-card">
          <p className="map-place-name">{place.name}</p>
          <p className="map-place-detail">{describePlace(place)}</p>
          <p className="map-place-coords">
            {place.latitude.toFixed(4)}, {place.longitude.toFixed(4)}
            {place.timezone !== null ? ` · ${place.timezone}` : ""}
          </p>
          <p className="map-place-source">
            OpenStreetMap · external, display only
          </p>
        </div>
      )}
      {pins.length > 0 && (
        // Stated, not implied: the marks are only as good as a place-name
        // lookup, and the owner should be able to read that off the screen
        // rather than infer it from how close the camera got.
        <div className="map-pin-count">{describePins(pins)}</div>
      )}
      {pois.length > 0 && (
        <div className="map-poi-count">
          {pois.length} place{pois.length === 1 ? "" : "s"} nearby
        </div>
      )}
    </div>
  );
}
