import { describe, expect, it } from "vitest";
import {
  ASCEND_MS,
  DESCEND_MS,
  ROTATE_MIN_MS,
  ROTATE_MAX_MS,
  GLOBE_FLAT_MIN_ZOOM,
  GLOBE_SPHERE_MAX_ZOOM,
  GLOBE_ZOOM,
  SPIN_ZOOM,
  PIN_ZOOM,
  TRAVERSE_MAX_MS,
  TRAVERSE_MIN_MS,
  ARRIVE_ZOOM,
  arrivalRemarkPrompt,
  buildAppleMapsUrl,
  buildGeocodeUrl,
  buildOverpassQuery,
  describePins,
  describePlace,
  describeStatus,
  geocodedPrecision,
  globeProjectionSpec,
  isTraverse,
  parseGeocodeResponse,
  parseOverpassResponse,
  detectMapExitIntent,
  detectMapIntent,
  pinBounds,
  pinFromPlace,
  pinNarrationPrompt,
  planCameraFlight,
  planPinFraming,
  rotateDuration,
  separationKm,
  shortestLongitudeDelta,
  stepAtElapsed,
  totalFlightMs,
  traverseDuration,
  DRIFT_ZOOM_DELTA,
  planArrivalDrift,
  starField,
  starOpacityForZoom,
  stripUnrecognisedCountryQualifier,
  type GeoPlace,
} from "./mapSceneModel";

const LONDON: GeoPlace = {
  id: "2643743",
  name: "London",
  admin1: "England",
  country: "United Kingdom",
  latitude: 51.5072,
  longitude: -0.1276,
  timezone: "Europe/London",
  population: 8961989,
};

describe("buildGeocodeUrl", () => {
  it("encodes the query", () => {
    expect(buildGeocodeUrl("New York")).toContain("name=New%20York");
  });

  it("trims surrounding whitespace", () => {
    expect(buildGeocodeUrl("  Paris  ")).toContain("name=Paris&");
  });

  it("carries the requested result count", () => {
    expect(buildGeocodeUrl("Rome", 3)).toContain("count=3");
  });

  it("drops a trailing ', UK' the live geocoder returns zero results for", () => {
    expect(buildGeocodeUrl("London, UK")).toContain("name=London&");
  });

  it("drops a trailing ', USA' the live geocoder returns zero results for", () => {
    expect(buildGeocodeUrl("London, USA")).toContain("name=London&");
  });

  it("is case-insensitive about the unrecognised qualifier", () => {
    expect(buildGeocodeUrl("Paris, uk")).toContain("name=Paris&");
  });

  it("leaves a full country name alone, since the live geocoder resolves it", () => {
    expect(buildGeocodeUrl("London, United Kingdom")).toContain(
      "name=London%2C%20United%20Kingdom",
    );
  });

  it("leaves the ISO country code alone, since the live geocoder resolves it", () => {
    expect(buildGeocodeUrl("Springfield, US")).toContain("name=Springfield%2C%20US");
  });
});

describe("stripUnrecognisedCountryQualifier", () => {
  it("strips ', UK'", () => {
    expect(stripUnrecognisedCountryQualifier("London, UK")).toBe("London");
  });

  it("strips ', USA'", () => {
    expect(stripUnrecognisedCountryQualifier("London, USA")).toBe("London");
  });

  it("leaves a query with no qualifier untouched", () => {
    expect(stripUnrecognisedCountryQualifier("London")).toBe("London");
  });

  it("leaves a recognised qualifier untouched", () => {
    expect(stripUnrecognisedCountryQualifier("London, England")).toBe("London, England");
  });
});

describe("parseGeocodeResponse", () => {
  it("returns nothing for a malformed payload", () => {
    expect(parseGeocodeResponse(null)).toHaveLength(0);
    expect(parseGeocodeResponse({})).toHaveLength(0);
    expect(parseGeocodeResponse({ results: "nope" })).toHaveLength(0);
  });

  it("maps a well-formed result", () => {
    const places = parseGeocodeResponse({
      results: [
        {
          id: 2643743, name: "London", admin1: "England",
          country: "United Kingdom", latitude: 51.5072, longitude: -0.1276,
          timezone: "Europe/London", population: 8961989,
        },
      ],
    });
    expect(places).toHaveLength(1);
    expect(places[0].name).toBe("London");
    expect(places[0].latitude).toBeCloseTo(51.5072, 3);
  });

  it("drops results with no usable coordinates rather than defaulting to 0,0", () => {
    const places = parseGeocodeResponse({
      results: [
        { name: "Nowhere" },
        { name: "Bad", latitude: "51", longitude: -0.1 },
        { name: "OffGlobe", latitude: 130, longitude: 0 },
      ],
    });
    expect(places).toHaveLength(0);
  });

  it("drops unnamed results", () => {
    expect(
      parseGeocodeResponse({ results: [{ latitude: 1, longitude: 2, name: "  " }] }),
    ).toHaveLength(0);
  });

  it("tolerates missing optional fields", () => {
    const places = parseGeocodeResponse({
      results: [{ name: "Somewhere", latitude: 10, longitude: 20 }],
    });
    expect(places[0].admin1).toBeNull();
    expect(places[0].country).toBeNull();
    expect(places[0].population).toBeNull();
  });
});

describe("describePlace", () => {
  it("joins the parts it has", () => {
    expect(describePlace(LONDON)).toBe("London, England, United Kingdom");
  });

  it("omits parts the source lacked", () => {
    expect(describePlace({ ...LONDON, admin1: null, country: null })).toBe("London");
  });
});

describe("buildOverpassQuery", () => {
  it("includes the requested categories around the point", () => {
    const q = buildOverpassQuery(51.5, -0.12, 800, ["restaurant", "cafe"]);
    expect(q).toContain("amenity=restaurant");
    expect(q).toContain("amenity=cafe");
    expect(q).toContain("around:800,51.5,-0.12");
  });

  it("defaults to eating and drinking venues", () => {
    const q = buildOverpassQuery(1, 2);
    expect(q).toContain("amenity=restaurant");
    expect(q).toContain("amenity=bar");
  });
});

describe("parseOverpassResponse", () => {
  it("returns nothing for a malformed payload", () => {
    expect(parseOverpassResponse(undefined)).toHaveLength(0);
    expect(parseOverpassResponse({ elements: {} })).toHaveLength(0);
  });

  it("categorises venues", () => {
    const pois = parseOverpassResponse({
      elements: [
        { id: 1, lat: 51.5, lon: -0.12, tags: { name: "Dishoom", amenity: "restaurant" } },
        { id: 2, lat: 51.5, lon: -0.13, tags: { name: "Monmouth", amenity: "cafe" } },
        { id: 3, lat: 51.5, lon: -0.14, tags: { name: "The Ship", amenity: "pub" } },
        { id: 4, lat: 51.5, lon: -0.15, tags: { name: "Kings Cross", railway: "station" } },
      ],
    });
    expect(pois.map((p) => p.category)).toEqual([
      "restaurant", "cafe", "bar", "transport",
    ]);
  });

  it("drops unnamed nodes because an unlabelled pin says nothing", () => {
    const pois = parseOverpassResponse({
      elements: [{ id: 1, lat: 1, lon: 2, tags: { amenity: "restaurant" } }],
    });
    expect(pois).toHaveLength(0);
  });

  it("de-duplicates the same venue at the same point", () => {
    const el = { id: 1, lat: 51.5, lon: -0.12, tags: { name: "Dup", amenity: "cafe" } };
    expect(parseOverpassResponse({ elements: [el, { ...el, id: 2 }] })).toHaveLength(1);
  });

  it("falls back to 'other' for an unrecognised tag set", () => {
    const pois = parseOverpassResponse({
      elements: [{ id: 9, lat: 1, lon: 2, tags: { name: "Thing", shop: "books" } }],
    });
    expect(pois[0].category).toBe("other");
  });
});

describe("shortestLongitudeDelta", () => {
  it("takes the short way east", () => {
    expect(shortestLongitudeDelta(170, -170)).toBe(20);
  });

  it("takes the short way west", () => {
    expect(shortestLongitudeDelta(-170, 170)).toBe(-20);
  });

  it("is zero for the same meridian", () => {
    expect(shortestLongitudeDelta(45, 45)).toBe(0);
  });

  it("stays within (-180, 180]", () => {
    for (const [a, b] of [[0, 179], [0, -179], [-90, 90], [90, -90]]) {
      const d = shortestLongitudeDelta(a, b);
      expect(d).toBeGreaterThan(-181);
      expect(d).toBeLessThanOrEqual(180);
    }
  });
});

const PARIS: GeoPlace = { ...LONDON, name: "Paris", admin1: null,
  country: "France", latitude: 48.8566, longitude: 2.3522 };
const SYDNEY: GeoPlace = { ...LONDON, name: "Sydney", admin1: null,
  country: "Australia", latitude: -33.8688, longitude: 151.2093 };
const BOSTON: GeoPlace = { ...LONDON, name: "Boston", admin1: "Massachusetts",
  country: "United States", latitude: 42.3601, longitude: -71.0589 };
const NEW_YORK: GeoPlace = { ...LONDON, name: "New York", admin1: "New York",
  country: "United States", latitude: 40.7128, longitude: -74.006 };
const TOKYO: GeoPlace = { ...LONDON, name: "Tokyo", admin1: null,
  country: "Japan", latitude: 35.6762, longitude: 139.6503 };

describe("planCameraFlight", () => {
  // "When I ask to show me a map of London, it's just there and ready to go."
  // Owner direction 2026-07-28: "It should start at the globe, literally
  // spin the globe, then do a slow panel zoom in to what I want."
  it("plays the intro on the first request: the resting sphere spins, then falls", () => {
    const steps = planCameraFlight(LONDON, {
      resting: { latitude: 20, longitude: -40 },
    });
    expect(steps.map((s) => s.phase)).toEqual(["rotate", "descend"]);
    // The spin pulls back to the FULL sphere and turns it — "literally spin
    // the globe" — not a slide across an overfilled close-up.
    expect(steps[0].zoom).toBe(SPIN_ZOOM);
    expect(steps[0].motion).toBe("ease");
    // Accelerates out of stillness: nothing was moving before it.
    expect(steps[0].easing).toBe("in");
    expect(steps[1].zoom).toBe(ARRIVE_ZOOM);
    expect(steps[1].center[0]).toBeCloseTo(LONDON.longitude, 4);
    expect(steps[1].center[1]).toBeCloseTo(LONDON.latitude, 4);
  });

  it("makes the fall a settle, not a cut", () => {
    const steps = planCameraFlight(LONDON, {
      resting: { latitude: 20, longitude: -40 },
    });
    const fall = steps[steps.length - 1];
    // The floor came down from 2000 on 2026-08-05 (six seconds per request)
    // and again on 2026-08-07 ("way too slow, it should just zoom in
    // faster"). What this test is actually protecting is that the last beat
    // is a decelerating FALL and not a jump cut, so it still has to be long
    // enough to read as motion — a quarter of a second would not.
    expect(fall.duration_ms).toBeGreaterThanOrEqual(600);
    expect(fall.easing).toBe("out");
  });

  it("jumps straight to the destination only when there is no globe to spin", () => {
    // The reduced-motion shape, and the honest fallback for a caller that
    // cannot ask the camera where it is.
    const steps = planCameraFlight(LONDON);
    expect(steps).toHaveLength(1);
    expect(steps[0].phase).toBe("arrive");
    expect(steps[0].motion).toBe("jump");
    expect(steps[0].duration_ms).toBe(0);
    expect(steps[0].center[0]).toBeCloseTo(LONDON.longitude, 4);
    expect(steps[0].center[1]).toBeCloseTo(LONDON.latitude, 4);
    expect(isTraverse(steps)).toBe(false);
  });

  it("takes the three-beat trip when the map is already somewhere else", () => {
    const steps = planCameraFlight(PARIS, { from: LONDON });
    expect(steps.map((s) => s.phase)).toEqual(["ascend", "rotate", "descend"]);
    expect(steps.every((s) => s.motion === "ease")).toBe(true);
    expect(isTraverse(steps)).toBe(true);
  });

  // The reference image is Earth from space with a graticule over it. A wide
  // regional shot is not that, and this is the assertion that says so.
  it("climbs to the full sphere, not a wide regional shot", () => {
    const steps = planCameraFlight(SYDNEY, { from: LONDON });
    expect(steps[0].zoom).toBe(SPIN_ZOOM);
    expect(steps[1].zoom).toBe(SPIN_ZOOM);
    // The whole planet must fit the frame (≲800px at 1440×900), and must be
    // rendered AS a sphere; see `globeProjectionSpec`.
    expect(SPIN_ZOOM).toBeLessThan(GLOBE_ZOOM);
    expect(SPIN_ZOOM).toBeLessThan(GLOBE_SPHERE_MAX_ZOOM);
  });

  it("climbs over where it started and only then crosses", () => {
    const [ascend, rotate] = planCameraFlight(SYDNEY, { from: LONDON });
    // The pull-out holds the origin, so the second beat reads as the planet
    // turning underneath rather than the camera sliding across it.
    expect(ascend.center[0]).toBeCloseTo(LONDON.longitude, 4);
    expect(ascend.center[1]).toBeCloseTo(LONDON.latitude, 4);
    expect(rotate.center[0]).toBeCloseTo(SYDNEY.longitude, 4);
    expect(rotate.center[1]).toBeCloseTo(SYDNEY.latitude, 4);
  });

  it("runs the beats without stopping between them", () => {
    const steps = planCameraFlight(SYDNEY, { from: LONDON });
    // Accelerate away from rest, hold rate across, decelerate into rest —
    // so the camera is stationary at the two ends of the trip and nowhere
    // in between.
    expect(steps.map((s) => s.easing)).toEqual(["in", "linear", "out"]);
  });

  it("rests at the altitude the reference frames read at", () => {
    expect(planCameraFlight(LONDON).at(-1)?.zoom).toBe(ARRIVE_ZOOM);
    expect(planCameraFlight(PARIS, { from: LONDON }).at(-1)?.zoom)
      .toBe(ARRIVE_ZOOM);
  });

  it("ends every plan on the destination", () => {
    for (const steps of [
      planCameraFlight(PARIS),
      planCameraFlight(PARIS, { from: LONDON }),
      planCameraFlight(PARIS, { from: PARIS }),
    ]) {
      expect(steps.at(-1)?.center[0]).toBeCloseTo(PARIS.longitude, 4);
      expect(steps.at(-1)?.center[1]).toBeCloseTo(PARIS.latitude, 4);
    }
  });

  // The defect this guards: the move used to end at zoom 15.2 with a 50°
  // pitch over a building-extrusion layer, which rendered as a photoreal
  // street-level 3D scene instead of the owner's reference frames.
  it("never descends to street level, where buildings and POI icons live", () => {
    // Liberty's building fills start at z13 and its amenity POI ladder at
    // z15; resting below both keeps the frame free of them even if those
    // layers ever return to the style.
    expect(planCameraFlight(LONDON).at(-1)?.zoom).toBeLessThan(13);
  });

  // ...but it does have to be close enough to name townships and small
  // towns, which is the detail level the owner pointed at in the frames.
  it("rests close enough for the small-town label tier to render", () => {
    expect(planCameraFlight(LONDON).at(-1)?.zoom).toBeGreaterThanOrEqual(8);
  });

  it("stays flat and north-up through every beat", () => {
    for (const step of planCameraFlight(SYDNEY, { from: LONDON })) {
      expect(step.pitch).toBe(0);
      expect(step.bearing).toBe(0);
    }
  });

  // "Only when I ask it to show me somewhere else" — the same place is not
  // somewhere else, and must not buy a trip to the globe and back.
  it("settles in place when the request is the view already on screen", () => {
    const steps = planCameraFlight(LONDON, { from: LONDON });
    expect(steps).toHaveLength(1);
    expect(steps[0].phase).toBe("arrive");
    expect(steps[0].motion).toBe("ease");
    expect(isTraverse(steps)).toBe(false);
    expect(steps[0].zoom).toBe(ARRIVE_ZOOM);
  });

  it("still travels for a genuinely different nearby place", () => {
    // ~5 km up the Thames: different view, so it earns the trip.
    const westminster = { ...LONDON, name: "Kew", longitude: -0.1276 - 0.07 };
    expect(isTraverse(planCameraFlight(westminster, { from: LONDON })))
      .toBe(true);
  });

  // The owner's own example of the thing to avoid. The 2026-07-28 cinematic
  // pass lengthened the fixed climb and fall, so the *ratio* between trips
  // shrank by design — what must survive is that the crossing itself still
  // visibly scales with the distance: a planetary hop spins for at least a
  // second longer than a hop to the next city.
  it("does not give Boston→New York the Boston→Tokyo trip", () => {
    const near = totalFlightMs(planCameraFlight(NEW_YORK, { from: BOSTON }));
    const far = totalFlightMs(planCameraFlight(TOKYO, { from: BOSTON }));
    // Only the ROTATION scales with distance, so the gap this can ever show
    // is bounded by the rotate band (ROTATE_MAX_MS - ROTATE_MIN_MS = 450ms
    // since the 2026-08-07 "zoom in faster" trim, down from 800) — and Tokyo
    // is a half-planet away, not antipodal, so these two trips use a bit
    // over half of it. The property under test is unchanged — a crossing of
    // the planet visibly outlasts a hop up the coast — so the margin tracks
    // the band rather than staying at a figure it can no longer produce.
    expect(far).toBeGreaterThan(near + 250);
  });

  it("crosses further in more time, within bounds", () => {
    const near = totalFlightMs(planCameraFlight(PARIS, { from: LONDON }));
    const far = totalFlightMs(planCameraFlight(SYDNEY, { from: LONDON }));
    expect(far).toBeGreaterThan(near);
    expect(near).toBeGreaterThanOrEqual(TRAVERSE_MIN_MS);
    expect(far).toBeLessThanOrEqual(TRAVERSE_MAX_MS);
  });

  // Only the crossing is a journey; the climb and the descent always cover
  // the same 5.8 zoom levels whatever the destination.
  it("scales the rotation and nothing else", () => {
    const near = planCameraFlight(NEW_YORK, { from: BOSTON });
    const far = planCameraFlight(TOKYO, { from: BOSTON });
    expect(near[0].duration_ms).toBe(ASCEND_MS);
    expect(far[0].duration_ms).toBe(ASCEND_MS);
    expect(near[2].duration_ms).toBe(DESCEND_MS);
    expect(far[2].duration_ms).toBe(DESCEND_MS);
    expect(far[1].duration_ms).toBeGreaterThan(near[1].duration_ms);
  });

  it("honours a custom arrival zoom", () => {
    expect(planCameraFlight(LONDON, { arriveZoom: 11 })[0].zoom).toBe(11);
    expect(planCameraFlight(PARIS, { from: LONDON, arriveZoom: 11 }).at(-1)
      ?.zoom).toBe(11);
  });

  it("narrates every beat", () => {
    for (const step of planCameraFlight(PARIS, { from: LONDON })) {
      expect(step.narration.length).toBeGreaterThan(0);
    }
    expect(planCameraFlight(PARIS, { from: LONDON }).at(-1)?.narration)
      .toContain("Paris");
  });
});

describe("rotateDuration", () => {
  it("is bounded whatever it is handed", () => {
    for (const km of [0, 1, 300, 12000, 20015, 999999]) {
      const ms = rotateDuration(km);
      expect(ms).toBeGreaterThanOrEqual(ROTATE_MIN_MS);
      expect(ms).toBeLessThanOrEqual(ROTATE_MAX_MS);
    }
  });

  it("rises with distance", () => {
    expect(rotateDuration(10000)).toBeGreaterThan(rotateDuration(300));
  });

  it("composes into the whole trip", () => {
    expect(traverseDuration(4000))
      .toBe(ASCEND_MS + rotateDuration(4000) + DESCEND_MS);
  });
});

describe("globeProjectionSpec", () => {
  // The engine's own `{type: "globe"}` shorthand crosses over at zoom 11–12,
  // which would render the resting altitude on a sphere. The whole reason
  // this is spelled out is to put the crossover between the globe apex and
  // the arrival, so the change of world shape happens inside a move that is
  // already running.
  it("puts the crossover between the globe apex and the resting altitude", () => {
    expect(GLOBE_ZOOM).toBeLessThan(GLOBE_SPHERE_MAX_ZOOM);
    expect(GLOBE_SPHERE_MAX_ZOOM).toBeLessThan(GLOBE_FLAT_MIN_ZOOM);
    expect(GLOBE_FLAT_MIN_ZOOM).toBeLessThan(ARRIVE_ZOOM);
  });

  it("is a zoom interpolation the engine can read", () => {
    expect(globeProjectionSpec().type).toEqual([
      "interpolate", ["linear"], ["zoom"],
      GLOBE_SPHERE_MAX_ZOOM, "vertical-perspective",
      GLOBE_FLAT_MIN_ZOOM, "mercator",
    ]);
  });
});

describe("pins", () => {
  const SEATTLE: GeoPlace = { ...LONDON, id: "5809844", name: "Seattle",
    admin1: "Washington", country: "United States", latitude: 47.6062,
    longitude: -122.3321, population: 737015 };
  const WASHINGTON_STATE: GeoPlace = { ...SEATTLE, id: "5815135",
    name: "Washington", admin1: "Washington", population: null };
  const JAPAN: GeoPlace = { ...LONDON, id: "1861060", name: "Japan",
    admin1: null, country: "Japan", latitude: 35.68, longitude: 139.75,
    population: null };

  it("reads precision off what the geocoder actually returned", () => {
    expect(geocodedPrecision(SEATTLE)).toBe("locality");
    expect(geocodedPrecision(WASHINGTON_STATE)).toBe("region");
    expect(geocodedPrecision(JAPAN)).toBe("country");
  });

  it("carries the label and time the story gave, and null when it gave none", () => {
    const pin = pinFromPlace(SEATTLE, { label: "First reports", time: "9 am" });
    expect(pin.label).toBe("First reports");
    expect(pin.time).toBe("9 am");
    expect(pin.place_name).toBe("Seattle, Washington, United States");
    const bare = pinFromPlace(SEATTLE);
    expect(bare.label).toBeNull();
    expect(bare.time).toBeNull();
  });

  it("treats a blank label or time as absent rather than as an empty caption", () => {
    const pin = pinFromPlace(SEATTLE, { label: "   ", time: "" });
    expect(pin.label).toBeNull();
    expect(pin.time).toBeNull();
  });

  // The honesty rule, stated as a fact about the type: the *geocoder* cannot
  // resolve a street, so no pin built from it may be shown as though it had.
  //
  // `venue` is exempt and is the only exemption, because it does not come from
  // the geocoder — a places lookup returns the venue's own coordinate, so that
  // pin is the address rather than a centroid standing in for one. The test
  // names the exemption explicitly so that adding a second one is a decision
  // somebody makes here, in the open, rather than a constant nudged upward.
  it("never claims better than the lookup can deliver", () => {
    const geocoded = ["locality", "region", "country"] as const;
    for (const tier of geocoded) expect(PIN_ZOOM[tier]).toBeLessThanOrEqual(11);
    expect(PIN_ZOOM.locality).toBeGreaterThan(PIN_ZOOM.region);
    expect(PIN_ZOOM.region).toBeGreaterThan(PIN_ZOOM.country);

    // Exactly one tier may sit closer than the geocoder's ceiling.
    const closer = Object.entries(PIN_ZOOM).filter(([, zoom]) => zoom > 11);
    expect(closer.map(([tier]) => tier)).toEqual(["venue"]);
  });

  it("only a venue lookup can produce a venue pin", () => {
    // `pinFromPlace` is the geocoder's constructor. Whatever it is handed, it
    // must never mint the one tier that claims a doorway.
    for (const place of [SEATTLE, JAPAN]) {
      expect(pinFromPlace(place).precision).not.toBe("venue");
    }
  });

  it("moves nothing when nothing resolved", () => {
    expect(planPinFraming([])).toBeNull();
    expect(pinBounds([])).toBeNull();
    expect(describePins([])).toContain("No located");
  });

  it("centres on a single mark at its own precision's altitude", () => {
    const framing = planPinFraming([pinFromPlace(SEATTLE)]);
    expect(framing?.kind).toBe("center");
    expect(framing?.zoom).toBe(PIN_ZOOM.locality);
    expect(framing?.center[0]).toBeCloseTo(SEATTLE.longitude, 4);
  });

  it("fits the whole sequence rather than centring on the first", () => {
    const framing = planPinFraming([
      pinFromPlace(SEATTLE, { id: "a", time: "9 am" }),
      pinFromPlace({ ...SEATTLE, id: "b", name: "Tacoma", latitude: 47.2529,
        longitude: -122.4443 }, { id: "b", time: "11 am" }),
    ]);
    expect(framing?.kind).toBe("fit");
    const bounds = framing?.bounds as [[number, number], [number, number]];
    expect(bounds[0][0]).toBeCloseTo(-122.4443, 4);
    expect(bounds[1][0]).toBeCloseTo(-122.3321, 4);
    expect(bounds[0][1]).toBeCloseTo(47.2529, 4);
    expect(bounds[1][1]).toBeCloseTo(47.6062, 4);
  });

  // A set is only as precise as its vaguest member; framing it tighter than
  // that would be the camera making a claim the data did not.
  it("frames a mixed set no tighter than its coarsest mark", () => {
    const framing = planPinFraming([
      pinFromPlace(SEATTLE),
      pinFromPlace(JAPAN),
    ]);
    expect(framing?.max_zoom).toBe(PIN_ZOOM.country);
  });

  it("keeps a sequence across the antimeridian together", () => {
    const west: GeoPlace = { ...JAPAN, id: "w", longitude: 179, latitude: 0 };
    const east: GeoPlace = { ...JAPAN, id: "e", longitude: -179, latitude: 0 };
    const bounds = pinBounds([pinFromPlace(west), pinFromPlace(east)]);
    // Two degrees wide, running past 180 — not 358 degrees the wrong way.
    expect((bounds as number[][])[1][0] - (bounds as number[][])[0][0])
      .toBeCloseTo(2, 6);
  });

  it("says how good the marks are, not just how many", () => {
    expect(describePins([pinFromPlace(SEATTLE)])).toContain("city-level");
    expect(describePins([pinFromPlace(SEATTLE), pinFromPlace(JAPAN)]))
      .toContain("mixed");
  });
});

describe("pinNarrationPrompt", () => {
  const SEATTLE: GeoPlace = { ...LONDON, id: "5809844", name: "Seattle",
    admin1: "Washington", country: "United States", latitude: 47.6062,
    longitude: -122.3321, population: 737015 };

  it("hands over the marks in order with their times", () => {
    const prompt = pinNarrationPrompt(
      [pinFromPlace(SEATTLE, { label: "First reports", time: "around 9 am" })],
      "the waterfront fire",
    );
    expect(prompt).toContain("First reports");
    expect(prompt).toContain("around 9 am");
    expect(prompt).toContain("the waterfront fire");
  });

  // Without this the natural line to say is "it started on the waterfront",
  // which the coordinate never supported.
  it("forbids the street precision the geocoder cannot deliver", () => {
    const prompt = pinNarrationPrompt([pinFromPlace(SEATTLE)], "anything");
    expect(prompt).toContain("city-level");
    expect(prompt).toMatch(/do not name a street/i);
  });

  it("says so plainly when nothing resolved, instead of guessing", () => {
    const prompt = pinNarrationPrompt([], "Bite of Seattle");
    expect(prompt).toMatch(/do not guess/i);
    expect(prompt).toContain("Bite of Seattle");
  });
});

describe("arrivalRemarkPrompt", () => {
  it("gives Eevee the journey, not a sentence to read out", () => {
    const prompt = arrivalRemarkPrompt({
      place: TOKYO,
      from: BOSTON,
      phase: "descend",
      separation_km: separationKm(BOSTON, TOKYO),
    });
    expect(prompt).toContain("Boston");
    expect(prompt).toContain("Tokyo");
    expect(prompt).toMatch(/\d+ km/);
    // The owner just watched the move; describing it back is filler.
    expect(prompt).toMatch(/do not describe the camera move/i);
  });

  it("states the surface plainly when the place simply appeared", () => {
    const prompt = arrivalRemarkPrompt({
      place: LONDON, from: null, phase: "arrive", separation_km: 0,
    });
    expect(prompt).toContain("London");
    expect(prompt).not.toMatch(/km/);
  });

  // Composed at the moment it is said; a canned line would be the same words
  // on the hundredth trip as on the first.
  it("is a brief, never a quote", () => {
    const prompt = arrivalRemarkPrompt({
      place: TOKYO, from: BOSTON, phase: "descend", separation_km: 10800,
    });
    expect(prompt).not.toMatch(/^["']/);
    expect(prompt).not.toMatch(/\bboss\b/i);
  });
});

describe("separationKm", () => {
  it("is zero for the same point", () => {
    expect(separationKm(LONDON, LONDON)).toBeCloseTo(0, 6);
  });

  it("measures a known short hop", () => {
    // London → Paris is ~344 km.
    const km = separationKm(LONDON, {
      latitude: 48.8566, longitude: 2.3522,
    });
    expect(km).toBeGreaterThan(320);
    expect(km).toBeLessThan(360);
  });

  it("takes the short way around the antimeridian", () => {
    const a = { latitude: 0, longitude: 179 };
    const b = { latitude: 0, longitude: -179 };
    // 2° of longitude at the equator, not 358°.
    expect(separationKm(a, b)).toBeLessThan(250);
  });
});

describe("stepAtElapsed", () => {
  const steps = planCameraFlight(PARIS, { from: LONDON });

  it("returns null with no plan", () => {
    expect(stepAtElapsed([], 0)).toBeNull();
  });

  it("walks the beats in order as the move runs", () => {
    expect(stepAtElapsed(steps, 0)?.phase).toBe("ascend");
    expect(stepAtElapsed(steps, ASCEND_MS + 10)?.phase).toBe("rotate");
    expect(stepAtElapsed(steps, totalFlightMs(steps) - 10)?.phase)
      .toBe("descend");
  });

  it("lands on the final beat once the move is over", () => {
    expect(stepAtElapsed(steps, totalFlightMs(steps) + 5000)?.phase)
      .toBe("descend");
  });

  it("handles a zero-length direct arrival without running off the end", () => {
    const direct = planCameraFlight(LONDON);
    expect(totalFlightMs(direct)).toBe(0);
    expect(stepAtElapsed(direct, 0)?.phase).toBe("arrive");
    expect(stepAtElapsed(direct, 5000)?.phase).toBe("arrive");
  });
});

describe("detectMapExitIntent", () => {
  it("accepts the plain ways of saying done", () => {
    expect(detectMapExitIntent("close the map")).toBe(true);
    expect(detectMapExitIntent("exit map")).toBe(true);
    expect(detectMapExitIntent("I'm done")).toBe(true);
    expect(detectMapExitIntent("done")).toBe(true);
    expect(detectMapExitIntent("back to the hub")).toBe(true);
    expect(detectMapExitIntent("go back")).toBe(true);
    expect(detectMapExitIntent("that's all")).toBe(true);
  });

  it("ignores unrelated chatter", () => {
    expect(detectMapExitIntent("what's the weather")).toBe(false);
    expect(detectMapExitIntent("")).toBe(false);
    expect(detectMapExitIntent("done deal, now show me the news")).toBe(false);
  });

  it("never treats a new map request as an exit", () => {
    expect(detectMapExitIntent("go back to the map of Paris")).toBe(false);
    expect(detectMapExitIntent("map of Tokyo")).toBe(false);
  });
});

describe("buildAppleMapsUrl", () => {
  it("builds an unlabeled globe link with no search query", () => {
    const url = buildAppleMapsUrl(LONDON, 2, false);
    expect(url).toBe("maps://?ll=51.5072,-0.1276&z=2");
    expect(url).not.toContain("q=");
  });

  it("builds a labeled street link that drops a named pin", () => {
    const url = buildAppleMapsUrl(LONDON, 15, true);
    expect(url).toContain("q=London");
    expect(url).toContain("ll=51.5072,-0.1276");
    expect(url).toContain("z=15");
  });

  it("encodes multi-word place names", () => {
    const url = buildAppleMapsUrl({ ...LONDON, name: "New York City" }, 15, true);
    expect(url).toContain("q=New%20York%20City");
  });

  it("clamps zoom into Apple Maps' accepted range", () => {
    expect(buildAppleMapsUrl(LONDON, 0, false)).toContain("z=1");
    expect(buildAppleMapsUrl(LONDON, 40, false)).toContain("z=21");
  });
});

describe("describeStatus", () => {
  it("says plainly when nothing was asked", () => {
    expect(describeStatus({ state: "idle" })).toContain("No location");
  });

  it("reports a miss without inventing a place", () => {
    expect(describeStatus({ state: "not_found", query: "Atlantis" })).toContain(
      '"Atlantis"',
    );
  });

  it("counts venues on arrival", () => {
    expect(
      describeStatus({ state: "arrived", place: LONDON, poi_count: 12, poi_lookup_ok: true }),
    ).toContain("12 places nearby");
  });

  it("says so when there were no venues, rather than staying silent", () => {
    expect(
      describeStatus({ state: "arrived", place: LONDON, poi_count: 0, poi_lookup_ok: true }),
    ).toContain("No venues found");
  });

  it("distinguishes a failed venue lookup from a genuine zero", () => {
    expect(
      describeStatus({
        state: "arrived", place: LONDON, poi_count: 0, poi_lookup_ok: false,
      }),
    ).toContain("Venue lookup unavailable");
  });

  it("surfaces the failure reason", () => {
    expect(describeStatus({ state: "failed", reason: "offline" })).toContain("offline");
  });
});

describe("detectMapIntent", () => {
  it("ignores text that is not a map request", () => {
    expect(detectMapIntent("what's the news")).toBeNull();
    expect(detectMapIntent("")).toBeNull();
    expect(detectMapIntent("play some music")).toBeNull();
  });

  it("reads the common phrasings", () => {
    expect(detectMapIntent("pull up a map of London")).toBe("London");
    expect(detectMapIntent("show me the map of Tokyo")).toBe("Tokyo");
    expect(detectMapIntent("open map of New York City")).toBe("New York City");
    expect(detectMapIntent("map of Paris")).toBe("Paris");
    expect(detectMapIntent("fly to Reykjavik")).toBe("Reykjavik");
    expect(detectMapIntent("take me to Kyoto on the map")).toBe("Kyoto");
    expect(detectMapIntent("where is Rosehill Tennessee")).toBe("Rosehill Tennessee");
  });

  it("strips politeness and punctuation", () => {
    expect(detectMapIntent("pull up a map of Berlin, please.")).toBe("Berlin");
    expect(detectMapIntent("where is Oslo?")).toBe("Oslo");
    expect(detectMapIntent("map of Lisbon thanks")).toBe("Lisbon");
  });

  it("refuses a bare pronoun rather than flying somewhere arbitrary", () => {
    expect(detectMapIntent("where is it")).toBeNull();
    expect(detectMapIntent("where is that?")).toBeNull();
  });

  it("is case insensitive", () => {
    expect(detectMapIntent("MAP OF DUBLIN")).toBe("DUBLIN");
  });
});

describe("planArrivalDrift", () => {
  it("pushes in a few tenths of a zoom, slowly", () => {
    const drift = planArrivalDrift(ARRIVE_ZOOM);
    expect(drift.zoom).toBeCloseTo(ARRIVE_ZOOM + DRIFT_ZOOM_DELTA);
    // Slow enough that nothing "plays" — this is a breath, not a move.
    expect(drift.duration_ms).toBeGreaterThanOrEqual(6000);
  });

  it("drifts from wherever the camera actually is", () => {
    expect(planArrivalDrift(9.15).zoom).toBeCloseTo(9.15 + DRIFT_ZOOM_DELTA);
  });

  it("never drifts past the label tier the altitude was chosen for", () => {
    // A drift that crossed into z10+ would swap the township tier for the
    // suburb tier mid-rest, which reads as the map changing its mind.
    expect(planArrivalDrift(ARRIVE_ZOOM).zoom).toBeLessThan(10);
  });
});

describe("starField", () => {
  it("is deterministic — the sky must not reshuffle between raises", () => {
    expect(starField()).toEqual(starField());
  });

  it("stays inside the layer box", () => {
    for (const star of starField()) {
      expect(star.x).toBeGreaterThanOrEqual(0);
      expect(star.x).toBeLessThanOrEqual(100);
      expect(star.y).toBeGreaterThanOrEqual(0);
      expect(star.y).toBeLessThanOrEqual(100);
      expect(star.opacity).toBeGreaterThan(0);
      expect(star.opacity).toBeLessThanOrEqual(1);
    }
  });

  it("is mostly modest points, not confetti", () => {
    // Brightened on 2026-08-07 ("really bright white stars") — the whole
    // ladder came up, but the SHAPE that keeps it a sky must survive: most
    // stars sit in the smallest magnitude, and only a sparse handful are
    // the bright ones. All-bright is confetti with extra steps.
    const stars = starField();
    const modest = stars.filter((s) => s.r <= 0.7).length;
    expect(modest / stars.length).toBeGreaterThan(0.7);
    const bright = stars.filter((s) => s.r >= 2).length;
    expect(bright).toBeGreaterThan(0);
    expect(bright / stars.length).toBeLessThan(0.1);
    // The bright family really is bright — that was the ask.
    for (const star of stars) {
      if (star.r >= 2) expect(star.opacity).toBeGreaterThanOrEqual(0.95);
    }
  });
});

describe("starOpacityForZoom", () => {
  it("shows the sky in full while the surface is a sphere", () => {
    expect(starOpacityForZoom(GLOBE_ZOOM)).toBe(1);
    expect(starOpacityForZoom(GLOBE_SPHERE_MAX_ZOOM)).toBe(1);
  });

  it("hides it entirely once the world is flat", () => {
    expect(starOpacityForZoom(GLOBE_FLAT_MIN_ZOOM)).toBe(0);
    expect(starOpacityForZoom(ARRIVE_ZOOM)).toBe(0);
  });

  it("fades through the projection blend band", () => {
    const mid = (GLOBE_SPHERE_MAX_ZOOM + GLOBE_FLAT_MIN_ZOOM) / 2;
    const opacity = starOpacityForZoom(mid);
    expect(opacity).toBeGreaterThan(0);
    expect(opacity).toBeLessThan(1);
  });
});

describe("a story's own arrival scale", () => {
  // Owner direction 2026-08-02: the globe should "zoom in on the exact place
  // where the news pertains from". One fixed altitude cannot honour that —
  // ARRIVE_ZOOM frames ~190km, which is the whole answer for a town and none
  // of it for a country — so a story carries how precisely it is placed and
  // the flight plan honours it. See `GeoPlace.arrive_zoom` and `zoomForPlace`.
  it("lands at the scale the story was placed to", () => {
    const district: GeoPlace = { ...LONDON, arrive_zoom: 11.4 };
    const steps = planCameraFlight(district, {
      resting: { latitude: 20, longitude: -40 },
    });
    const fall = steps[steps.length - 1];
    expect(fall.zoom).toBe(11.4);
    // The spin above it is unaffected: the apex is the whole planet either way.
    expect(steps[0].zoom).toBe(SPIN_ZOOM);
  });

  it("keeps the surface's resting altitude for a plain place lookup", () => {
    // "Map of London" is not a story and knows nothing extra about scale, so
    // it keeps the reel-parity altitude (HUD-STATE.md H-D23).
    const steps = planCameraFlight(LONDON, {
      resting: { latitude: 20, longitude: -40 },
    });
    expect(steps[steps.length - 1].zoom).toBe(ARRIVE_ZOOM);
  });

  it("honours the story's scale on a traverse too, not just the intro", () => {
    const country: GeoPlace = { ...LONDON, arrive_zoom: 4.4 };
    const steps = planCameraFlight(country, {
      from: { latitude: -33.87, longitude: 151.21 },
    });
    expect(steps.map((s) => s.phase)).toEqual(["ascend", "rotate", "descend"]);
    expect(steps[2].zoom).toBe(4.4);
  });
});
