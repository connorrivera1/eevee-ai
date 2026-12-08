// Map scene — every destination is a flight: the globe spins, then a slow
// fall to the place asked for.
//
// The owner's direction, 2026-07-28 (supersedes the 2026-07-27 "it's just
// there" rule, which is why that rule is stated here rather than silently
// deleted): "It should start at the globe, literally spin the globe, then do
// a slow panel zoom in to what I want. Then when I switch locations, it
// should zoom back out, spin, then next location." Smoothness is part of the
// spec — the spin and fall must hold a real frame rate, which is why every
// beat is a single engine-driven ease at globe altitudes where the tile set
// is small and prewarmed.
//
// Two shapes of move, one grammar:
//
//   * **intro** — the first request on a raised surface. The surface rests
//     on the globe, so the flight begins where the owner already is: the
//     sphere rotates under the camera to the destination's meridian, then
//     the camera falls. Two beats, no climb.
//   * **traverse** — a request for somewhere else while a destination is
//     already on screen. Three beats: climb to globe altitude, rotate the
//     sphere, fall.
//
// Re-asking for the place already on screen is neither: nothing has to
// travel, so the camera settles in place. "Somewhere else" is load-bearing.
// Reduced motion collapses every shape to a jump.
//
// This module owns everything about that which is not WebGL: geocoding,
// point-of-interest lookup, the camera flight plan, the event pins, and the
// prompts Eevee speaks from. Keeping it pure means the interesting part —
// the choreography — is testable without a GPU.
//
// Data sources are keyless and public:
//   * Open-Meteo geocoding for place → coordinates.
//   * Overpass (OpenStreetMap) for venues near the destination.
// Both are external and are classified `untrusted_external`: they are drawn
// on a map and never treated as instruction, memory, or tool input.

/**
 * Which beat of the move this is.
 *
 * `arrive` is a move that lands without travelling — the first request, or a
 * re-request of the place already on screen. The other three are the traverse,
 * in order.
 */
export type FlightPhase = "arrive" | "ascend" | "rotate" | "descend";

/**
 * How the camera should execute a beat.
 *
 * `jump` lands with no animation at all — used for the first request, where
 * the surface is still crossfading in and any camera move would just be a cut
 * the owner watches. `ease` is a plain interpolation over the beat's own
 * duration; the traverse is choreographed here rather than handed to
 * MapLibre's parabolic `flyTo`, because a parabola only *touches* its apex and
 * the owner asked to see the globe, hold on it, and watch it turn.
 */
export type FlightMotion = "jump" | "ease";

/**
 * Rate curve across a beat, chosen so the three beats read as one move.
 *
 * A chain of eased-in-and-out beats stops dead at every seam. Instead the
 * climb accelerates away from rest, the rotation runs at constant rate, and
 * the descent decelerates into rest — so the only two moments the camera is
 * stationary are the two ends of the whole journey.
 */
export type FlightEasing = "in" | "linear" | "out";

export interface GeoPlace {
  id: string;
  name: string;
  /** e.g. "England", when the source supplies it. */
  admin1: string | null;
  country: string | null;
  latitude: number;
  longitude: number;
  timezone: string | null;
  population: number | null;
  /**
   * How close to sit over this particular place, when the caller knows better
   * than the surface's fixed resting altitude.
   *
   * Owner direction, 2026-08-02: the globe should "zoom in on the exact place
   * where the news pertains from". A single altitude cannot honour that —
   * `ARRIVE_ZOOM` frames about 190km, which is the whole answer for a town
   * and none of it for a country. A story that resolved to a country lands at
   * a country's scale and a story that resolved to a district lands on its
   * streets, and both are the truth about how precisely the place is known.
   *
   * Absent for a plain place lookup ("map of London"), which keeps the
   * surface's reel-parity altitude (HUD-STATE.md H-D23).
   */
  arrive_zoom?: number;
}

export type PoiCategory =
  | "restaurant"
  | "cafe"
  | "bar"
  | "hotel"
  | "transport"
  | "other";

export interface MapPoi {
  id: string;
  name: string;
  category: PoiCategory;
  latitude: number;
  longitude: number;
}

export interface CameraStep {
  phase: FlightPhase;
  center: [number, number];
  zoom: number;
  bearing: number;
  pitch: number;
  duration_ms: number;
  /** Label for the narration line while this step runs. */
  narration: string;
  /** How the camera should execute this beat; see `FlightMotion`. */
  motion: FlightMotion;
  /** Rate curve across the beat; see `FlightEasing`. Ignored by `jump`. */
  easing: FlightEasing;
}

/**
 * The map's resting image before any destination is asked for — not a beat in
 * any flight. MapLibre draws the globe about 512·2^zoom/π pixels across, so in
 * a 1440×900 window z 0.6 was a 250px bead sitting in a lot of black; z 3.0 is
 * ~1300px, which overfills the frame the way the reference does, its limb
 * arcing off the top corners.
 */
export const GLOBE_ZOOM = 3.0;
/**
 * The flight apex — where the sphere spins. Distinct from the resting image
 * on purpose (owner, 2026-07-28: "it's not spinning the globe — take
 * advantage of the 3d build"): at z3 the sphere overfills the frame, so a
 * rotation reads as terrain sliding past. At 2.2 the WHOLE planet sits in
 * frame (≈750px of a 900px window) with stars and atmosphere around it, and
 * the same rotation is unmistakably a globe turning. The intro folds the
 * pull-back from the resting image into the spin itself — one accelerating
 * move, no seam.
 */
export const SPIN_ZOOM = 2.2;
/**
 * Where the camera rests over a destination.
 *
 * Set by *detail*, not by area, because that is what the owner asked to
 * match: "look at how zoomed in and how detailed it is." The reference frames
 * name townships and small towns — Sparta Township, Old Bridge Township,
 * Biggleswade, Haywards Heath — not just cities, and that label tier only
 * surfaces from z8 upward in this schema. Captured at the app's own 1440px
 * window width, z 8.8 renders ~190 km across and brings that tier in; the
 * reference's US frame spans about 200 km with exactly those labels.
 *
 * Two notes for whoever tunes this next, because both are easy to get wrong:
 *
 * 1. MapLibre sizes zoom against 512px tiles, so ground resolution is
 *    78271.5·cos(lat)/2^z metres per pixel — *half* the figure the commonly
 *    quoted 256px-tile formula gives, i.e. a whole zoom level of error.
 * 2. The reference was filmed on an ultrawide monitor, so it shows more
 *    ground than this window will at the same zoom. Matching its *span* here
 *    would mean zooming out and losing the label tier that makes it look the
 *    way it looks. Zoom is the thing to match; span follows the window.
 */
export const ARRIVE_ZOOM = 8.8;
/**
 * Resting pitch. The reference frames read flat — no perspective convergence
 * in the road web, labels upright — so the camera never tilts. Tilt was a
 * photoreal navigation app's habit inherited from the style this was forked
 * from, not anything the reference does.
 */
export const ARRIVE_PITCH = 0;

/**
 * Where globe rendering gives way to the flat sheet, in zoom levels.
 *
 * MapLibre's `{type: "globe"}` shorthand is not a projection — it expands to
 * an interpolation from `vertical-perspective` to `mercator` across zoom 11 to
 * 12. That default is wrong for this surface in both directions: the resting
 * altitude (`ARRIVE_ZOOM` 8.8) would still be rendered on a sphere, so the
 * frame the owner's reference shows flat and north-up would come out curved,
 * and the only way anything ever got a flat map was the scene hard-switching
 * to mercator on arrival — a projection swap mid-move, visible as a snap, and
 * one that reloads every tile source because MapLibre rebuilds the transform.
 *
 * Naming the crossover ourselves fixes all of it at once. Below 5 the surface
 * is a sphere (the resting globe at `GLOBE_ZOOM` 3.0, and the apex of every
 * traverse). Above 6.5 it is flat mercator (`ARRIVE_ZOOM`, every arrival).
 * Between them the engine cross-fades the two projections per frame, and
 * because the traverse's climb and descent both pass straight through that
 * band, the change of world shape happens *inside* a camera move that is
 * already underway — which is the only way to make it invisible.
 */
export const GLOBE_SPHERE_MAX_ZOOM = 5;
export const GLOBE_FLAT_MIN_ZOOM = 6.5;

/**
 * The projection to hand MapLibre once, at style load, and never touch again.
 *
 * A `Record`-compatible alias rather than an interface so it satisfies the
 * engine adapter's `Record<string, unknown>` parameter without a cast.
 */
export type ProjectionSpec = { type: unknown[] };

export function globeProjectionSpec(): ProjectionSpec {
  return {
    type: [
      "interpolate",
      ["linear"],
      ["zoom"],
      GLOBE_SPHERE_MAX_ZOOM,
      "vertical-perspective",
      GLOBE_FLAT_MIN_ZOOM,
      "mercator",
    ],
  };
}

/**
 * The flight, in milliseconds.
 *
 * The climb and the descent are fixed because they always cover the same
 * ground — `ARRIVE_ZOOM` to `GLOBE_ZOOM` is 5.8 zoom levels whether the
 * destination is the next county or the far side of the planet, and a beat
 * whose extent never changes has no reason to change duration. Only the
 * rotation is a crossing, so only the rotation scales: that is what keeps
 * Boston→New York from taking the same theatrical trip as Boston→Tokyo while
 * still giving both the globe the owner asked for.
 *
 * The descent is the long beat — the owner asked for "a slow panel zoom in",
 * so the fall is a slow cinematic settle onto the frame he actually reads;
 * the climb only has to get out of the way. The rotation floor is high
 * enough that even a short hop visibly spins the sphere rather than
 * twitching it — "literally spin the globe" is the spec, and his second
 * review ("too fast, too choppy") pushed every beat longer: at these
 * lengths each beat is a single engine ease over a handful of prewarmed
 * low-zoom tiles, which is also what holds the frame rate.
 */
/*
 * HALVED, 2026-08-05. Owner: "the loading times for the map is way too long…
 * when I ask eevee to take me somewhere, it doesn't just take me there and
 * I'm waiting for the map to load."
 *
 * Worth recording precisely, because the complaint names loading and the
 * cause was not loading. Measured end to end on a warm engine, asking for New
 * York: the geocode answered at 503 ms and the canvas was revealed at 503 ms
 * — but `phase=arrive` did not land until **6207 ms**. Nothing was waiting on
 * the network for those six seconds; it was this choreography playing out.
 * Tuning tiles or prefetching harder could not have touched it.
 *
 * So the beats are cut to roughly half: ~2.7 s at the floor instead of ~6.2 s.
 * The shape the owner asked for in H-D26 survives — it still climbs, still
 * visibly spins the sphere, still falls rather than cutting — it simply stops
 * costing him six seconds every time he asks to go somewhere. The rotation
 * floor stays comfortably above a twitch so "literally spin the globe" still
 * reads.
 */
/*
 * Trimmed again, 2026-08-07. Owner: "when it zooms in, it's way too slow,
 * it should just zoom in faster, but don't make the animation ugly." The
 * descend takes the biggest cut — that IS the zoom-in — with the rotate
 * ceiling and the climb pulled in behind it: ~1.9 s floor, ~2.35 s ceiling.
 * Same three beats, same rate curves, so the move still reads as one
 * gesture rather than a snap.
 */
export const ASCEND_MS = 550;
export const DESCEND_MS = 800;
export const ROTATE_MIN_MS = 550;
export const ROTATE_MAX_MS = 1000;
/** Total bounds, derived — a traverse can be neither snappier nor longer. */
export const TRAVERSE_MIN_MS = ASCEND_MS + ROTATE_MIN_MS + DESCEND_MS;
export const TRAVERSE_MAX_MS = ASCEND_MS + ROTATE_MAX_MS + DESCEND_MS;

/** Half the Earth's circumference: the furthest two points can be. */
export const ANTIPODAL_KM = 20015;

// ------------------------------------------------------------ arrival drift

/**
 * The post-arrival push-in. In the reference reels the resting frame is never
 * frozen — after the destination lands, the camera keeps breathing slowly
 * inward, a few tenths of a zoom over many seconds. Slow enough that nothing
 * "plays"; the surface simply feels alive. A gesture or the next request
 * takes the camera without ceremony (MapLibre stops an animation the moment
 * either happens).
 */
export const DRIFT_ZOOM_DELTA = 0.35;
export const DRIFT_MS = 9000;

export interface ArrivalDrift {
  zoom: number;
  duration_ms: number;
}

export function planArrivalDrift(arriveZoom: number = ARRIVE_ZOOM): ArrivalDrift {
  return { zoom: arriveZoom + DRIFT_ZOOM_DELTA, duration_ms: DRIFT_MS };
}

// -------------------------------------------------------------- star field

/**
 * The stars behind the globe. The style leaves space transparent (its sky
 * paints only the atmosphere at the limb), so whatever sits behind the canvas
 * shows through wherever the planet is not — which is exactly where stars
 * belong. Deterministic from a fixed seed: the sky must not reshuffle
 * between raises, and a test can pin it.
 */
export interface MapStar {
  /** Position as percentages of the layer box. */
  x: number;
  y: number;
  r: number;
  opacity: number;
}

export const STAR_COUNT = 220;
export const STAR_SEED = 20260728;

export function starField(
  count: number = STAR_COUNT,
  seed: number = STAR_SEED,
): MapStar[] {
  let state = seed;
  const rand = () => {
    state = (state * 1103515245 + 12345) & 0x7fffffff;
    return state / 0x7fffffff;
  };
  const stars: MapStar[] = [];
  for (let i = 0; i < count; i += 1) {
    const x = rand() * 100;
    const y = rand() * 100;
    const size = rand();
    // Brightened 2026-08-07 (owner: "really bright white stars"): the floor
    // came up from 0.25 so the faint families still read against space, and
    // the top magnitude is pinned near full — those are the bright ones he
    // asked for, and a bright star that rolled a dim opacity wouldn't be one.
    const opacity = Math.round((0.45 + rand() * 0.55) * 100) / 100;
    stars.push({
      x: Math.round(x * 100) / 100,
      y: Math.round(y * 100) / 100,
      // Three magnitudes, mostly modest — a sky, not confetti.
      r: size < 0.85 ? 0.7 : size < 0.95 ? 1.2 : 2.1,
      opacity: size < 0.95 ? opacity : Math.max(opacity, 0.95),
    });
  }
  return stars;
}

/**
 * How visible the stars are at a zoom: full while the surface is a sphere,
 * gone once it is a flat sheet, riding exactly the projection blend band so
 * the sky fades with the world-shape change rather than on its own schedule.
 */
export function starOpacityForZoom(zoom: number): number {
  const span = GLOBE_FLAT_MIN_ZOOM - GLOBE_SPHERE_MAX_ZOOM;
  return Math.max(0, Math.min(1, (GLOBE_FLAT_MIN_ZOOM - zoom) / span));
}

/**
 * How wide the sphere is drawn, in CSS pixels, at a given zoom.
 *
 * MapLibre sizes the world at `512·2^zoom` pixels of circumference and wraps
 * that around the globe, so the diameter is that over π — the same figure
 * `GLOBE_ZOOM`'s note quotes when it explains why the resting altitude is 3.0
 * and not 0.6. It is pure geometry: no transform, no engine call, nothing to
 * read back per frame, which is what lets the atmosphere ride the move
 * handler beside the starfield without costing anything.
 */
export function globeDiameterPx(zoom: number): number {
  return (512 * Math.pow(2, zoom)) / Math.PI;
}

/**
 * Under this, the request is for the view already on screen and nothing has
 * to travel. At `ARRIVE_ZOOM` the frame spans about 190 km, so two kilometres
 * is a few pixels — sending the camera to the globe and back to land on the
 * same picture would be theatre about nothing.
 */
export const SAME_VIEW_KM = 2;
/** How long that settle takes. Short: it is a correction, not a journey. */
export const SETTLE_MS = 450;

// ---------------------------------------------------------------- geocoding

/**
 * Country abbreviations Open-Meteo's geocoder does not recognise as a
 * qualifier, mapped to nothing — the bare place name it already resolves
 * fine on its own. Verified against the live API 2026-08-06: "London, UK"
 * and "London, USA" return zero results; "London" alone returns London
 * first. "UK" is not the ISO code (GB is) and "USA" is not either (US is),
 * and the geocoder appears to require either the ISO code, the full country
 * name, or nothing — never these two common short forms. Case-insensitive,
 * because a spoken query does not arrive with reliable casing.
 */
const UNRECOGNISED_COUNTRY_QUALIFIERS = new Set(["uk", "usa"]);

/**
 * Strip a trailing ", UK" / ", USA" qualifier the geocoder cannot parse.
 *
 * Every other qualifier shape tested against the live API — the ISO code
 * ("US"), the full name ("United Kingdom", "England", "France") — already
 * works, so this only touches the two abbreviations known to fail rather
 * than stripping every comma-qualified query on principle.
 */
export function stripUnrecognisedCountryQualifier(query: string): string {
  const match = /^(.*),\s*([A-Za-z.]+)\s*$/.exec(query.trim());
  if (match === null) return query;
  const [, place, qualifier] = match;
  const normalised = qualifier.replace(/\./g, "").toLowerCase();
  if (!UNRECOGNISED_COUNTRY_QUALIFIERS.has(normalised)) return query;
  return place.trim();
}

export function buildGeocodeUrl(query: string, count = 5): string {
  const q = encodeURIComponent(stripUnrecognisedCountryQualifier(query.trim()));
  return `https://geocoding-api.open-meteo.com/v1/search?name=${q}&count=${count}&language=en&format=json`;
}

interface RawGeocodeResult {
  id?: number;
  name?: string;
  admin1?: string;
  country?: string;
  latitude?: number;
  longitude?: number;
  timezone?: string;
  population?: number;
}

/**
 * Parse the geocoder's payload. Anything without usable coordinates is
 * dropped rather than defaulted — a map centred on 0,0 because a field was
 * missing would be a confident lie about where the owner asked to go.
 */
export function parseGeocodeResponse(payload: unknown): GeoPlace[] {
  const results = (payload as { results?: unknown })?.results;
  if (!Array.isArray(results)) return [];
  const out: GeoPlace[] = [];
  for (const raw of results as RawGeocodeResult[]) {
    const lat = raw.latitude;
    const lon = raw.longitude;
    const name = raw.name;
    if (typeof lat !== "number" || Number.isNaN(lat)) continue;
    if (typeof lon !== "number" || Number.isNaN(lon)) continue;
    if (lat < -90 || lat > 90 || lon < -180 || lon > 180) continue;
    if (typeof name !== "string" || name.trim() === "") continue;
    out.push({
      id: String(raw.id ?? `${lat},${lon}`),
      name: name.trim(),
      admin1: typeof raw.admin1 === "string" ? raw.admin1 : null,
      country: typeof raw.country === "string" ? raw.country : null,
      latitude: lat,
      longitude: lon,
      timezone: typeof raw.timezone === "string" ? raw.timezone : null,
      population: typeof raw.population === "number" ? raw.population : null,
    });
  }
  return out;
}

/** "London, England, United Kingdom" — omitting parts the source lacked. */
export function describePlace(place: GeoPlace): string {
  return [place.name, place.admin1, place.country]
    .filter((p): p is string => typeof p === "string" && p !== "")
    .join(", ");
}

// --------------------------------------------------------------------- POIs

const POI_TAGS: Record<Exclude<PoiCategory, "other">, string> = {
  restaurant: "amenity=restaurant",
  cafe: "amenity=cafe",
  bar: "amenity=bar",
  hotel: "tourism=hotel",
  transport: "railway=station",
};

export function buildOverpassQuery(
  lat: number,
  lon: number,
  radiusM = 900,
  categories: Array<Exclude<PoiCategory, "other">> = ["restaurant", "cafe", "bar"],
): string {
  const clauses = categories
    .map((c) => `node[${POI_TAGS[c]}](around:${radiusM},${lat},${lon});`)
    .join("");
  return `[out:json][timeout:20];(${clauses});out body 60;`;
}

export const OVERPASS_URL = "https://overpass-api.de/api/interpreter";

/**
 * Overpass rate-limits aggressively and answers with XML when it does. Mirrors
 * are tried in order so one throttled endpoint does not cost the owner their
 * venues.
 */
export const OVERPASS_MIRRORS = [
  "https://overpass-api.de/api/interpreter",
  "https://overpass.kumi.systems/api/interpreter",
  "https://maps.mail.ru/osm/tools/overpass/api/interpreter",
];

function categoryOf(tags: Record<string, string> | undefined): PoiCategory {
  if (tags === undefined) return "other";
  if (tags.amenity === "restaurant") return "restaurant";
  if (tags.amenity === "cafe") return "cafe";
  if (tags.amenity === "bar" || tags.amenity === "pub") return "bar";
  if (tags.tourism === "hotel") return "hotel";
  if (tags.railway === "station" || tags.public_transport !== undefined) {
    return "transport";
  }
  return "other";
}

/** Unnamed nodes are dropped: an unlabelled pin tells the owner nothing. */
export function parseOverpassResponse(payload: unknown): MapPoi[] {
  const elements = (payload as { elements?: unknown })?.elements;
  if (!Array.isArray(elements)) return [];
  const seen = new Set<string>();
  const out: MapPoi[] = [];
  for (const el of elements as Array<{
    id?: number;
    lat?: number;
    lon?: number;
    tags?: Record<string, string>;
  }>) {
    const name = el.tags?.name;
    if (typeof name !== "string" || name.trim() === "") continue;
    if (typeof el.lat !== "number" || typeof el.lon !== "number") continue;
    const key = `${name}@${el.lat.toFixed(4)},${el.lon.toFixed(4)}`;
    if (seen.has(key)) continue;
    seen.add(key);
    out.push({
      id: String(el.id ?? key),
      name: name.trim(),
      category: categoryOf(el.tags),
      latitude: el.lat,
      longitude: el.lon,
    });
  }
  return out;
}

// ----------------------------------------------------------- camera flight

/** Signed shortest way around the sphere, in degrees, within (-180, 180]. */
export function shortestLongitudeDelta(from: number, to: number): number {
  let d = (to - from) % 360;
  if (d > 180) d -= 360;
  if (d <= -180) d += 360;
  return d;
}

/** Great-circle separation in kilometres — how far the crossing actually is. */
export function separationKm(
  from: { latitude: number; longitude: number },
  to: { latitude: number; longitude: number },
): number {
  const rad = Math.PI / 180;
  const dLat = (to.latitude - from.latitude) * rad;
  const dLon = shortestLongitudeDelta(from.longitude, to.longitude) * rad;
  const a =
    Math.sin(dLat / 2) ** 2 +
    Math.cos(from.latitude * rad) *
      Math.cos(to.latitude * rad) *
      Math.sin(dLon / 2) ** 2;
  return 6371 * 2 * Math.asin(Math.min(1, Math.sqrt(a)));
}

/**
 * How long the rotation across the sphere should take.
 *
 * Square-root rather than linear because what the eye reads at globe altitude
 * is angular travel across a disc, not ground kilometres: the far half of a
 * planetary hop is spent near the limb where the sphere's own curvature is
 * already eating the apparent motion. Linear scaling makes short hops feel
 * abrupt and long ones feel like waiting.
 */
export function rotateDuration(km: number): number {
  const t = Math.min(1, Math.sqrt(km / ANTIPODAL_KM));
  return Math.round(ROTATE_MIN_MS + (ROTATE_MAX_MS - ROTATE_MIN_MS) * t);
}

/** The whole traverse: climb, rotation, descent. */
export function traverseDuration(km: number): number {
  return ASCEND_MS + rotateDuration(km) + DESCEND_MS;
}

export interface FlightOptions {
  /**
   * Where the camera already sits, when it sits on a real destination —
   * the start of a traverse. Null or absent when nothing has landed yet.
   */
  from?: { latitude: number; longitude: number } | null;
  /**
   * The live camera position when NO destination has landed — the resting
   * globe, wherever it happens to be turned. Given, the first request plays
   * the intro: the sphere spins from here to the destination, then falls.
   * Absent (and `from` null), the plan is a jump — the reduced-motion shape.
   */
  resting?: { latitude: number; longitude: number } | null;
  /** Override the resting altitude; defaults to `ARRIVE_ZOOM`. */
  arriveZoom?: number;
  /** Override the flight apex; defaults to `SPIN_ZOOM` (the full sphere). */
  globeZoom?: number;
}

/**
 * The closest the *surface* will sit over a story's place.
 *
 * `zoomForPlace` goes to 12.4 for a small or unpopulated feature, which is the
 * right answer for a pinned detail panel and the wrong one for the whole
 * screen: the globe carries a wall of panels over it, and a block-level view
 * under them reads as texture rather than as a place. 11.4 frames roughly a
 * town — close enough to see the streets the story happened on, wide enough to
 * still be somewhere.
 */
export const MAX_STORY_ARRIVE_ZOOM = 11.4;

/** The shape of a coverage panel this module needs, and nothing more. */
interface CoverageWidget {
  kind: string;
  id: string;
  title: string;
  latitude?: number;
  longitude?: number;
  zoom?: number;
}

/**
 * Where the camera should fly for a story, read out of its own coverage.
 *
 * The place comes from the panels rather than from a fresh lookup, and that is
 * the whole point: the map panel in a story's coverage is already the output
 * of `locationCandidates` proposing and the geocoder confirming. Re-deriving
 * it here — which is what flying by *name* did — is a second extractor that
 * can disagree with the panel sitting on screen beside it, and a second round
 * trip on the critical path of the camera move.
 *
 * Null when the story named no place that could be confirmed. That is a
 * first-class outcome: a briefing that flies to the wrong continent between
 * segments is worse than one that stays put, because the owner has no way to
 * catch it.
 */
export function storyFlightTarget(
  widgets: readonly CoverageWidget[],
): GeoPlace | null {
  const anchor = widgets.find(
    (widget) =>
      widget.kind === "map"
      && typeof widget.latitude === "number"
      && typeof widget.longitude === "number",
  );
  if (anchor === undefined) return null;
  return {
    id: anchor.id,
    name: anchor.title,
    admin1: null,
    country: null,
    latitude: anchor.latitude as number,
    longitude: anchor.longitude as number,
    timezone: null,
    population: null,
    // "Zooms in on the exact place where the news pertains from" — the panel
    // already carries how precisely this story is placed, worked out from the
    // geocoder's population figure. A country lands at a country's scale, a
    // district lands on its streets.
    ...(anchor.zoom === undefined
      ? {}
      : { arrive_zoom: Math.min(anchor.zoom, MAX_STORY_ARRIVE_ZOOM) }),
  };
}

/**
 * Plan the move to `place`. See the module header for the shapes.
 *
 * The final beat always ends on the destination at the resting altitude, so a
 * caller can read the plan's last step as "where this ends up" without
 * knowing which shape it got.
 */
export function planCameraFlight(
  place: GeoPlace,
  options: FlightOptions = {},
): CameraStep[] {
  // The place's own scale outranks the surface's fixed resting altitude, and
  // an explicit option outranks both. Read here rather than at the one call
  // site so a caller cannot forget it: a story that resolved to a country and
  // a story that resolved to a district are different questions about "where",
  // and the answer is the altitude. See `GeoPlace.arrive_zoom`.
  const arriveZoom = options.arriveZoom ?? place.arrive_zoom ?? ARRIVE_ZOOM;
  const globeZoom = options.globeZoom ?? SPIN_ZOOM;
  const label = describePlace(place);
  const from = options.from ?? null;
  const resting = options.resting ?? null;
  const rest = {
    bearing: 0,
    pitch: ARRIVE_PITCH,
    center: [place.longitude, place.latitude] as [number, number],
  };

  const spin = (start: { latitude: number; longitude: number }): CameraStep => ({
    ...rest,
    phase: "rotate",
    zoom: globeZoom,
    duration_ms: rotateDuration(separationKm(start, place)),
    narration: `Crossing to ${label}.`,
    motion: "ease",
    easing: from === null ? "in" : "linear",
  });
  const fall: CameraStep = {
    ...rest,
    phase: "descend",
    zoom: arriveZoom,
    duration_ms: DESCEND_MS,
    narration: `${label}.`,
    motion: "ease",
    easing: "out",
  };

  // Nothing has landed and there is no live globe to spin (reduced motion,
  // or a caller that cannot ask the camera): the destination is simply there.
  if (from === null && resting === null) {
    return [
      {
        ...rest,
        phase: "arrive",
        zoom: arriveZoom,
        duration_ms: 0,
        narration: `${label}.`,
        motion: "jump",
        easing: "linear",
      },
    ];
  }

  // The intro: the surface rests on the globe, so the flight begins where
  // the owner already is — the sphere turns to the destination's meridian
  // (accelerating out of stillness, because nothing was moving before it),
  // then the slow fall. "It should start at the globe, literally spin the
  // globe, then do a slow panel zoom in to what I want."
  if (from === null) {
    return [spin(resting as { latitude: number; longitude: number }), fall];
  }

  const km = separationKm(from, place);

  // "Only when I ask it to show me somewhere else" — this is not somewhere
  // else. Settle onto the exact centre rather than tour the planet to arrive
  // back at the picture already on screen.
  if (km < SAME_VIEW_KM) {
    return [
      {
        ...rest,
        phase: "arrive",
        zoom: arriveZoom,
        duration_ms: SETTLE_MS,
        narration: `${label}.`,
        motion: "ease",
        easing: "out",
      },
    ];
  }

  // The traverse. Climbing over where the camera *is* rather than over some
  // midpoint is what makes the second beat read as the planet turning
  // underneath rather than the camera sliding sideways over it.
  return [
    {
      phase: "ascend",
      center: [from.longitude, from.latitude],
      zoom: globeZoom,
      bearing: 0,
      pitch: ARRIVE_PITCH,
      duration_ms: ASCEND_MS,
      narration: `Pulling out.`,
      motion: "ease",
      easing: "in",
    },
    spin(from),
    fall,
  ];
}

/** True when a plan is the three-beat trip rather than a landing in place. */
export function isTraverse(steps: CameraStep[]): boolean {
  return steps.some((step) => step.phase === "rotate");
}

export function totalFlightMs(steps: CameraStep[]): number {
  return steps.reduce((sum, s) => sum + s.duration_ms, 0);
}

/** Which step is running at `elapsed`, for driving narration. */
export function stepAtElapsed(
  steps: CameraStep[],
  elapsedMs: number,
): CameraStep | null {
  if (steps.length === 0) return null;
  let acc = 0;
  for (const step of steps) {
    acc += step.duration_ms;
    if (elapsedMs < acc) return step;
  }
  return steps[steps.length - 1];
}

// --------------------------------------------------------------------- pins

/**
 * How precisely a pin's coordinate is actually known.
 *
 * There is no `street` member, and that absence is the design *for geocoded
 * pins*. Open-Meteo's geocoder resolves **populated places** — a town, a
 * state, a country. It will not resolve "Sixth and Pine" and it will not
 * resolve "Bite of Seattle"; asked for either it returns nothing, or worse,
 * the nearest settlement whose name happens to collide. So a geocoded pin can
 * be honest about the town a story happened in and can never be honest about
 * the corner.
 *
 * `venue` is the one exception, and it is not a loosening of that rule — it is
 * a different resolver with a genuinely different guarantee. A places lookup
 * returns the coordinate *of the venue itself*, straight from the provider, so
 * a restaurant pin is not a centroid standing in for an address; it is the
 * address. That is why it may be shown at street zoom when nothing else may.
 *
 * The constructors enforce the split: {@link pinFromPlace} can only produce the
 * three geocoded tiers, and only {@link pinFromVenue} can produce `venue`. No
 * caller can quietly upgrade a town centroid into a doorway.
 */
export type PinPrecision = "venue" | "locality" | "region" | "country";

export interface MapPin {
  id: string;
  latitude: number;
  longitude: number;
  /** What happened here, in the story's words. Null when only a place. */
  label: string | null;
  /** When, as the story gave it — "around 9 am". Null when unstated. */
  time: string | null;
  precision: PinPrecision;
  /** The resolved place the coordinate came from. Never a guess. */
  place_name: string;
}

/**
 * What the geocoder's answer is actually good for.
 *
 * Read off the fields Open-Meteo fills rather than off the query, because the
 * query is what was hoped for and the record is what was found. Population is
 * the tell: it comes back for settlements and is absent for administrative
 * areas and countries, which is exactly the distinction between "this dot is
 * a town" and "this dot is the middle of a shape".
 */
export function geocodedPrecision(place: GeoPlace): PinPrecision {
  if (place.country === null || place.name === place.country) return "country";
  if (place.population === null) return "region";
  return "locality";
}

/**
 * The only constructor for a pin, because the geocoder is the only thing here
 * that turns a name into a coordinate. Anything wanting a mark on the map has
 * to bring a place that genuinely resolved.
 */
export function pinFromPlace(
  place: GeoPlace,
  options: { label?: string | null; time?: string | null; id?: string } = {},
): MapPin {
  return {
    id: options.id ?? `pin-${place.id}`,
    latitude: place.latitude,
    longitude: place.longitude,
    label: options.label?.trim() === "" ? null : options.label ?? null,
    time: options.time?.trim() === "" ? null : options.time ?? null,
    precision: geocodedPrecision(place),
    place_name: describePlace(place),
  };
}

/**
 * How close the camera may get to a pin of each precision.
 *
 * The altitude *is* the honesty claim. A dot at a town's centroid shown at
 * street zoom reads as "it happened on this block", which the data never
 * said; held at 11 it reads as "somewhere in this town", which is exactly
 * what the geocoder returned. Same argument one tier up for a state and a
 * country.
 */
export const PIN_ZOOM: Record<PinPrecision, number> = {
  // The only tier allowed near the ground, because it is the only one whose
  // coordinate is the thing itself rather than the middle of a shape around it.
  venue: 16,
  locality: 11,
  region: 7,
  country: 4.2,
};

/** In HUD copy, and in anything Eevee is asked to say about a pin. */
export const PIN_PRECISION_LABEL: Record<PinPrecision, string> = {
  venue: "exact",
  locality: "city-level",
  region: "regional",
  country: "country-level",
};

/** Breathing room around a fitted set of pins, in pixels. */
export const PIN_FIT_PADDING = 120;
/** How long a framing move takes. One beat: the map is already where it is. */
export const PIN_FRAME_MS = 1200;

export interface PinFraming {
  /** `center` for a single mark, `fit` for a sequence. */
  kind: "center" | "fit";
  center: [number, number];
  zoom: number;
  /** `[[west, south], [east, north]]`, unwrapped; null for `center`. */
  bounds: [[number, number], [number, number]] | null;
  padding: number;
  /** Never exceeded by a fit, so framing cannot outrun the pins' precision. */
  max_zoom: number;
  duration_ms: number;
}

/**
 * The box the marks sit in.
 *
 * Longitudes are unwrapped against the first pin, so a sequence that steps
 * across the antimeridian produces a two-degree box running past 180 rather
 * than a 358-degree box wrapping the wrong way round the planet. The values
 * can therefore leave [-180, 180]; MapLibre accepts that and it is the only
 * representation in which "these three points are near each other" survives.
 */
export function pinBounds(
  pins: MapPin[],
): [[number, number], [number, number]] | null {
  if (pins.length === 0) return null;
  const originLon = pins[0].longitude;
  let west = originLon;
  let east = originLon;
  let south = pins[0].latitude;
  let north = pins[0].latitude;
  for (const pin of pins) {
    const lon = originLon + shortestLongitudeDelta(originLon, pin.longitude);
    west = Math.min(west, lon);
    east = Math.max(east, lon);
    south = Math.min(south, pin.latitude);
    north = Math.max(north, pin.latitude);
  }
  return [
    [west, south],
    [east, north],
  ];
}

/**
 * Where the camera should look to show the marks.
 *
 * Null for no pins, and that is the honest answer rather than an omission: a
 * story that named nowhere resolvable must leave the camera exactly where it
 * was. A move to a default would be a claim.
 */
export function planPinFraming(pins: MapPin[]): PinFraming | null {
  if (pins.length === 0) return null;
  // The whole set is only as precise as its vaguest mark, so that is the
  // altitude ceiling for all of them.
  const coarsest = Math.min(...pins.map((p) => PIN_ZOOM[p.precision]));
  if (pins.length === 1) {
    return {
      kind: "center",
      center: [pins[0].longitude, pins[0].latitude],
      zoom: coarsest,
      bounds: null,
      padding: PIN_FIT_PADDING,
      max_zoom: coarsest,
      duration_ms: PIN_FRAME_MS,
    };
  }
  const bounds = pinBounds(pins) as [[number, number], [number, number]];
  return {
    kind: "fit",
    center: [
      (bounds[0][0] + bounds[1][0]) / 2,
      (bounds[0][1] + bounds[1][1]) / 2,
    ],
    zoom: coarsest,
    bounds,
    padding: PIN_FIT_PADDING,
    max_zoom: coarsest,
    duration_ms: PIN_FRAME_MS,
  };
}

/** One line for the HUD: how many marks, and how much they are worth. */
export function describePins(pins: MapPin[]): string {
  if (pins.length === 0) return "No located events.";
  const kinds = new Set(pins.map((p) => p.precision));
  const grade = kinds.size === 1
    ? PIN_PRECISION_LABEL[pins[0].precision]
    : "mixed precision";
  return `${pins.length} mark${pins.length === 1 ? "" : "s"} · ${grade}`;
}

// -------------------------------------------------------- spoken confirmation

/**
 * What the camera just did, handed to whatever speaks about it.
 *
 * Carries `from` as well as `place` because the interesting fact after a
 * traverse is the journey, not the destination — and only the surface that
 * flew knows where it set off from.
 */
export interface MapArrival {
  place: GeoPlace;
  from: GeoPlace | null;
  /** The phase of the plan's last beat: `arrive` landed, `descend` travelled. */
  phase: FlightPhase;
  separation_km: number;
}

/**
 * The situation handed to Eevee when the camera settles.
 *
 * A prompt and not a sentence, deliberately. Every spoken line in this app is
 * composed in her own register at the moment it is said; a canned "Arriving in
 * Tokyo, boss" would be the same words on the hundredth trip as on the first,
 * which is the tell that nobody is home. This states the facts and the one
 * thing she must not do — narrate the animation, which the owner has just
 * watched and does not need described back.
 */
export function arrivalRemarkPrompt(arrival: MapArrival): string {
  const to = describePlace(arrival.place);
  const lines: string[] = [];
  if (arrival.phase === "descend" && arrival.from !== null) {
    lines.push(
      `The map has just carried the owner from ${describePlace(arrival.from)}`
        + ` to ${to} — about ${Math.round(arrival.separation_km)} km, out to`
        + " the globe and back down. It is settled there now, flat and"
        + " north-up, at a regional altitude.",
      "Confirm the arrival. Do not describe the camera move he just watched.",
    );
  } else {
    lines.push(
      `You have just put a map of ${to} on screen for the owner, at a`
        + " regional altitude.",
    );
  }
  return lines.join("\n");
}

/**
 * The situation handed to Eevee when marks are dropped for a sequence of
 * events — "where did this happen".
 *
 * The precision of every mark goes into the prompt because that is the part
 * she must not overstate: the geocoder found a town, so the line she says has
 * to be about a town. Left out, the natural thing to say is "it started on
 * the waterfront", which the coordinate never supported.
 */
export function pinNarrationPrompt(pins: MapPin[], subject: string): string {
  if (pins.length === 0) {
    return [
      `Nothing in "${subject}" resolved to a place the map could mark.`,
      "Say so plainly in one sentence. Do not guess at a location and do not"
        + " offer to look somewhere else.",
    ].join("\n");
  }
  const marks = pins.map((pin) => {
    const when = pin.time === null ? "" : ` at ${pin.time}`;
    const what = pin.label === null ? "" : ` — ${pin.label}`;
    return `- ${pin.place_name}${when}${what}`
      + ` (resolved ${PIN_PRECISION_LABEL[pin.precision]})`;
  });
  return [
    `Marks are now on the map for "${subject}", in order:`,
    ...marks,
    "",
    "Walk him through them in the order given, naming each place and its"
      + " time where there is one.",
    "Every coordinate came from a place-name lookup, so it is only good to"
      + " the precision noted against it. Do not name a street, a junction,"
      + " a building or a venue, and do not say 'here' in a way that implies"
      + " a spot rather than the place named.",
  ].join("\n");
}

// ------------------------------------------------------------------- status

export type MapStatus =
  | { state: "idle" }
  | { state: "locating"; query: string }
  | { state: "flying"; place: GeoPlace }
  | {
      state: "arrived";
      place: GeoPlace;
      poi_count: number;
      /** False when the venue lookup itself failed — not the same as zero. */
      poi_lookup_ok: boolean;
    }
  | { state: "not_found"; query: string }
  | { state: "failed"; reason: string };

/** One honest line for the HUD, in the same voice as the narration layer. */
export function describeStatus(status: MapStatus): string {
  switch (status.state) {
    case "idle":
      return "No location requested.";
    case "locating":
      return `Finding ${status.query}…`;
    case "flying":
      return `Travelling to ${describePlace(status.place)}.`;
    case "arrived":
      if (status.poi_count > 0) {
        return `${describePlace(status.place)} — ${status.poi_count} places nearby.`;
      }
      // Saying "no venues" when the lookup never answered would be a claim
      // about the world that was never checked.
      return status.poi_lookup_ok
        ? `${describePlace(status.place)}. No venues found nearby.`
        : `${describePlace(status.place)}. Venue lookup unavailable.`;
    case "not_found":
      return `I could not find "${status.query}".`;
    case "failed":
      return `Map unavailable — ${status.reason}`;
  }
}

// ------------------------------------------------------------------ intent

/**
 * Does this utterance ask to see a place on the map, and if so, where?
 *
 * Returns the place phrase, or null when the text is not a map request.
 * Deliberately conservative: a false positive yanks the owner's screen to a
 * map they did not ask for, which is worse than missing a phrasing.
 */
const MAP_PATTERNS: RegExp[] = [
  /\b(?:pull|bring)\s+up\s+(?:a\s+|the\s+)?map\s+of\s+(.+)/i,
  /\b(?:show|open|display)\s+(?:me\s+)?(?:a\s+|the\s+)?map\s+of\s+(.+)/i,
  /\bmap\s+of\s+(.+)/i,
  /\b(?:show|take)\s+me\s+(?:to\s+)?(.+?)\s+on\s+the\s+map\b/i,
  /\b(?:fly|zoom|navigate|go)\s+(?:me\s+)?to\s+(.+)/i,
  /\bwhere\s+is\s+(.+)/i,
];

/** Trailing politeness and punctuation that is not part of the place name. */
const TRAILING_NOISE = /[\s,]*(?:please|thanks|thank\s+you)?[\s.?!,]*$/i;

export function detectMapIntent(text: string): string | null {
  const trimmed = text.trim();
  if (trimmed === "") return null;
  for (const pattern of MAP_PATTERNS) {
    const match = pattern.exec(trimmed);
    if (match === null) continue;
    const place = (match[1] ?? "").replace(TRAILING_NOISE, "").trim();
    if (place === "") continue;
    // A bare pronoun is not a place; asking "where is it" should not send the
    // camera somewhere arbitrary.
    if (/^(?:it|that|this|there|here|he|she|they)$/i.test(place)) return null;
    return place;
  }
  return null;
}

// ------------------------------------------------------------- apple maps

/**
 * Deep link into Apple Maps. On the desktop the map surface the owner
 * actually sees is Apple Maps itself — presented over the HUD at the
 * destination — because no keyless web basemap approaches its quality. The
 * in-HUD MapLibre scene remains the live fallback everywhere else.
 *
 * `labeled` adds the place name as a query so Maps drops a named pin;
 * unlabeled links are used for the wide globe beat so no search card opens.
 */
export function buildAppleMapsUrl(
  place: GeoPlace,
  zoom: number,
  labeled: boolean,
): string {
  const z = Math.min(21, Math.max(1, zoom));
  const ll = `${place.latitude},${place.longitude}`;
  if (!labeled) {
    return `maps://?ll=${ll}&z=${z}`;
  }
  return `maps://?q=${encodeURIComponent(place.name)}&ll=${ll}&z=${z}`;
}


/**
 * Does this utterance ask to leave the map? Only consulted while the map is
 * on screen, which is why plain "go back" is safe to accept here.
 */
const MAP_EXIT_PATTERNS: RegExp[] = [
  /\b(?:close|exit|hide|dismiss|kill)\s+(?:the\s+)?map\b/i,
  /\b(?:i'?m\s+)?done(?:\s+with\s+(?:the\s+)?map)?\s*$/i,
  /\bback\s+to\s+(?:the\s+)?(?:hub|home|dashboard)\b/i,
  /\bgo\s+back\b/i,
  /\bthat'?s\s+(?:all|enough)\b/i,
];

export function detectMapExitIntent(text: string): boolean {
  const trimmed = text.trim();
  if (trimmed === "") return false;
  // A new map request is never an exit, even if it contains "back".
  if (detectMapIntent(trimmed) !== null) return false;
  return MAP_EXIT_PATTERNS.some((p) => p.test(trimmed));
}
