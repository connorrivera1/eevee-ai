import { useCallback, useEffect, useRef, useState } from "react";
import { aimWarmMap } from "./mapEngine";
import {
  ARRIVE_ZOOM,
  OVERPASS_MIRRORS,
  buildGeocodeUrl,
  buildOverpassQuery,
  parseGeocodeResponse,
  parseOverpassResponse,
  type GeoPlace,
  type MapPoi,
  type MapStatus,
} from "./mapSceneModel";

/**
 * Drives the map scene: turns a spoken or typed place into coordinates, then
 * fetches nearby venues.
 *
 * All parsing and planning lives in `mapSceneModel.ts`; this hook is only the
 * network edge and the state machine around it. Both endpoints are keyless
 * public services and carry no owner data — the request is a place name and
 * a radius, nothing more.
 *
 * Failures are surfaced, never swallowed: a miss becomes `not_found` and an
 * error becomes `failed` with the reason, so the HUD can say what happened
 * instead of showing an empty map.
 */
/**
 * Geocodes already answered, for the life of the process.
 *
 * Module scope rather than a ref so every consumer of this hook shares one
 * cache — the surface, the pinned map panels and the briefing all look up the
 * same handful of places, and a rundown geocodes constantly: every story
 * proposes up to four candidate places and each one is a round trip. Inside a
 * single briefing the same phrases recur relentlessly, because the same
 * capital city turns up in three of five headlines.
 *
 * Failures are cached too. A phrase that is not a place will not become one on
 * the third attempt, and re-asking is the slowest way to learn nothing.
 */
const geocodeCache = new Map<string, GeoPlace | null>();

/**
 * How long the geocoder gets before the lookup is called off.
 *
 * The executor waiting for the map's acknowledgement gives up at twelve
 * seconds, so a geocode still in flight past that deadline can only produce
 * the wrong sentence: "the window did not confirm" about a map that was never
 * going to move. Failing here first, with a reason, lets the ack say what
 * actually happened — and leaves the executor's single retry its own budget
 * against a geocoder that was merely slow.
 */
export const GEOCODE_TIMEOUT_MS = 8000;

async function geocodeOnce(query: string): Promise<GeoPlace | null> {
  const key = query.trim().toLowerCase();
  if (key === "") return null;
  const cached = geocodeCache.get(key);
  if (cached !== undefined) return cached;
  const abort = new AbortController();
  const timer = setTimeout(() => abort.abort(), GEOCODE_TIMEOUT_MS);
  let res: Response;
  try {
    res = await fetch(buildGeocodeUrl(query.trim(), 5), { signal: abort.signal });
  } catch (e) {
    // An abort of our own making, renamed: "signal is aborted without reason"
    // is not a sentence Eevee can usefully say to the owner.
    if (abort.signal.aborted) {
      throw new Error(`the geocoder did not answer within ${GEOCODE_TIMEOUT_MS / 1000} seconds`);
    }
    throw e;
  } finally {
    clearTimeout(timer);
  }
  if (!res.ok) throw new Error(`geocoder returned ${res.status}`);
  const found = parseGeocodeResponse(await res.json())[0] ?? null;
  geocodeCache.set(key, found);
  return found;
}

/** Test seam: a suite starts from an empty cache. */
export function __resetGeocodeCacheForTests(): void {
  geocodeCache.clear();
}

export function useMapScene() {
  const [status, setStatus] = useState<MapStatus>({ state: "idle" });
  const [place, setPlace] = useState<GeoPlace | null>(null);
  const [pois, setPois] = useState<MapPoi[]>([]);
  // Guards against an older, slower lookup overwriting a newer one.
  const requestRef = useRef(0);

  /**
   * Point the still-hidden warm map at a place, and nothing else.
   *
   * Pre-warming the engine alone was measured at ~630ms to first paint for a
   * city it had never shown, because engine boot was never the dominant cost
   * — the destination's own tiles are. Aiming while a *different* round trip
   * is in flight (a news fetch, say) means those tiles arrive during it rather
   * than after, and the raise costs ~20ms. `aimWarmMap` no-ops once a scene
   * has adopted the map, so this can never fight a live camera.
   *
   * Deliberately silent: it changes no status and reports no failure. It is a
   * bet on where the camera is about to go, and a lost bet costs nothing.
   */
  const aim = useCallback(async (query: string): Promise<void> => {
    try {
      const found = await geocodeOnce(query);
      if (found === null) return;
      aimWarmMap([found.longitude, found.latitude], ARRIVE_ZOOM);
    } catch {
      /* a warm-up that fails is just a cold start */
    }
  }, []);

  /**
   * Fly to a place whose coordinates are already known.
   *
   * The briefing has them: every map panel in a story's coverage is the output
   * of `locationCandidates` proposing and the geocoder confirming, so flying
   * by *name* from there meant a second lookup — a round trip on the critical
   * path of the camera move, and a second opinion that could disagree with the
   * panel sitting on screen beside it.
   */
  const flyTo = useCallback(async (found: GeoPlace): Promise<GeoPlace> => {
    const ticket = ++requestRef.current;
    setPois([]);
    aimWarmMap(
      [found.longitude, found.latitude],
      found.arrive_zoom ?? ARRIVE_ZOOM,
    );
    setPlace(found);
    setStatus({ state: "flying", place: found });
    void loadVenues(found, ticket, requestRef, setPois, setStatus);
    return found;
  }, []);

  const goTo = useCallback(
    (query: string): Promise<GeoPlace | null> =>
      departFor(query, requestRef, setPlace, setPois, setStatus),
    [],
  );

  const clear = useCallback(() => {
    requestRef.current += 1;
    setPlace(null);
    setPois([]);
    setStatus({ state: "idle" });
  }, []);

  useEffect(() => {
    // Nothing to tear down beyond invalidating in-flight lookups.
    return () => {
      requestRef.current += 1;
    };
  }, []);

  return { status, place, pois, goTo, flyTo, aim, clear };
}

/**
 * Geocode a place and start the camera towards it. Resolves the moment the
 * destination is confirmed — the venue lookup settles behind it.
 *
 * The resolution point is a contract, not a convenience, which is why this is
 * lifted to module scope where a test can hold it to. `show_surface`'s
 * acknowledgement rides this promise: the presentation bridge gives the window
 * twelve seconds to confirm a map, and `loadVenues` alone can spend eighteen
 * when Overpass throttles — six seconds per mirror, three mirrors. Awaiting it
 * here meant a map that was already up and flying was reported as "The window
 * did not confirm that surface in time", on the first ask and again on the
 * retry (repair-5fe017900ab941c48893617f7685399d, show_map Tokyo, live).
 * Venues are a bonus, never a precondition; a promise that waits for a bonus
 * turns the bonus into a precondition for whoever is awaiting it.
 */
export async function departFor(
  query: string,
  requestRef: { current: number },
  setPlace: (place: GeoPlace | null) => void,
  setPois: (pois: MapPoi[]) => void,
  setStatus: (status: MapStatus) => void,
): Promise<GeoPlace | null> {
  const trimmed = query.trim();
  if (trimmed === "") return null;
  const ticket = ++requestRef.current;
  setStatus({ state: "locating", query: trimmed });
  setPois([]);

  let found: GeoPlace | null = null;
  try {
    found = await geocodeOnce(trimmed);
  } catch (e) {
    if (requestRef.current === ticket) {
      setStatus({ state: "failed", reason: String((e as Error).message ?? e) });
    }
    return null;
  }
  if (requestRef.current !== ticket) return null;

  if (found === null) {
    setStatus({ state: "not_found", query: trimmed });
    setPlace(null);
    return null;
  }

  aimWarmMap([found.longitude, found.latitude], ARRIVE_ZOOM);

  setPlace(found);
  setStatus({ state: "flying", place: found });

  void loadVenues(found, ticket, requestRef, setPois, setStatus);
  return found;
}

/**
 * Venues near the destination.
 *
 * A bonus, never a precondition: the flight completes either way. Mirrors are
 * tried in turn because Overpass throttles hard, and a throttle must be
 * reported as "could not look", never as "found nothing".
 *
 * Lifted out of `goTo` when `flyTo` was added, so the geocoded path and the
 * already-known path cannot drift into two different arrival states.
 */
async function loadVenues(
  found: GeoPlace,
  ticket: number,
  requestRef: { current: number },
  setPois: (pois: MapPoi[]) => void,
  setStatus: (status: MapStatus) => void,
): Promise<void> {
  const body = buildOverpassQuery(found.latitude, found.longitude);
  let venues: MapPoi[] = [];
  let lookupOk = false;
  for (const mirror of OVERPASS_MIRRORS) {
    try {
      // Overpass can hang for minutes when throttled; a hung lookup held the
      // whole status line at "Travelling…" on screen. Bound it.
      const abort = new AbortController();
      const timer = window.setTimeout(() => abort.abort(), 6000);
      const res = await fetch(mirror, {
        method: "POST",
        body,
        signal: abort.signal,
      }).finally(() => window.clearTimeout(timer));
      if (!res.ok) continue;
      // A throttled Overpass answers XML with a 200, so the parse is the real
      // test of whether we got data.
      const payload: unknown = await res.json();
      venues = parseOverpassResponse(payload);
      lookupOk = true;
      break;
    } catch {
      // Try the next mirror.
    }
  }
  if (requestRef.current !== ticket) return;

  setPois(venues);
  setStatus({
    state: "arrived",
    place: found,
    poi_count: venues.length,
    poi_lookup_ok: lookupOk,
  });
}
