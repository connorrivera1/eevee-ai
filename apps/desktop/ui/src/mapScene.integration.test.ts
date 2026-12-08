// End-to-end exercise of the map path with the network and the map engine
// stubbed.
//
// The unit tests cover each piece; this one proves they compose — that a
// spoken sentence ends with the camera actually sitting over the right
// regional hold, and that venues arrive labelled. It is the closest thing to
// "watching it work" that runs without a GPU, a network, or a browser.

import { describe, expect, it } from "vitest";
import {
  OVERPASS_URL,
  buildGeocodeUrl,
  buildOverpassQuery,
  detectMapIntent,
  parseGeocodeResponse,
  parseOverpassResponse,
  planCameraFlight,
  storyFlightTarget,
  MAX_STORY_ARRIVE_ZOOM,
  totalFlightMs,
  describeStatus,
  ARRIVE_ZOOM,
  SPIN_ZOOM,
  TRAVERSE_MAX_MS,
  type GeoPlace,
  type MapPoi,
  type MapStatus,
} from "./mapSceneModel";
import { parseNewsScope, placeIsInScope } from "./newsScope";
import { topStoriesFromItems } from "./jarvisHudModel";
import { isConfidentMatch, locationCandidates, zoomForPlace } from "./storyLocation";

/** Trimmed but structurally faithful Open-Meteo payload. */
const GEOCODE_PAYLOAD = {
  results: [
    {
      id: 2643743,
      name: "London",
      admin1: "England",
      country: "United Kingdom",
      latitude: 51.50853,
      longitude: -0.12574,
      timezone: "Europe/London",
      population: 8961989,
    },
    {
      id: 6058560,
      name: "London",
      admin1: "Ontario",
      country: "Canada",
      latitude: 42.98339,
      longitude: -81.23304,
      timezone: "America/Toronto",
      population: 346765,
    },
  ],
};

/** Trimmed but structurally faithful Overpass payload. */
const OVERPASS_PAYLOAD = {
  elements: [
    { id: 1, lat: 51.5124, lon: -0.1256, tags: { name: "Dishoom", amenity: "restaurant" } },
    { id: 2, lat: 51.5145, lon: -0.1289, tags: { name: "Monmouth Coffee", amenity: "cafe" } },
    { id: 3, lat: 51.5112, lon: -0.1241, tags: { name: "The Lamb & Flag", amenity: "pub" } },
    // No name: must be dropped rather than drawn as a blank pin.
    { id: 4, lat: 51.5100, lon: -0.1200, tags: { amenity: "restaurant" } },
  ],
};

interface Recorded {
  center: [number, number];
  zoom: number;
  pitch: number;
  duration: number;
}

/** Stands in for MapLibre, recording what the camera was told to do. */
function fakeMap() {
  const moves: Recorded[] = [];
  return {
    moves,
    easeTo(o: Record<string, unknown>) {
      moves.push({
        center: o.center as [number, number],
        zoom: o.zoom as number,
        pitch: o.pitch as number,
        duration: o.duration as number,
      });
    },
  };
}

/**
 * Replays exactly what `useMapScene` does, against a stubbed transport. Kept
 * in step with the hook deliberately: if the hook's sequence changes, this
 * should change with it.
 *
 * One deliberate difference: the hook's `departFor` resolves at "flying" and
 * lets the venue lookup settle behind it (the ack must not wait on Overpass —
 * see `useMapScene.test.ts`), while this replay awaits the venues so it can
 * assert the eventual arrival state.
 */
async function runMapRequest(
  utterance: string,
  transport: (url: string, init?: { method?: string; body?: string }) => Promise<{
    ok: boolean;
    status: number;
    json: () => Promise<unknown>;
  }>,
): Promise<{
  status: MapStatus;
  place: GeoPlace | null;
  pois: MapPoi[];
  requested: string[];
}> {
  const requested: string[] = [];
  const query = detectMapIntent(utterance);
  if (query === null) {
    return { status: { state: "idle" }, place: null, pois: [], requested };
  }

  const geoUrl = buildGeocodeUrl(query, 5);
  requested.push(geoUrl);
  let place: GeoPlace | null = null;
  try {
    const res = await transport(geoUrl);
    if (!res.ok) throw new Error(`geocoder returned ${res.status}`);
    place = parseGeocodeResponse(await res.json())[0] ?? null;
  } catch (e) {
    return {
      status: { state: "failed", reason: String((e as Error).message) },
      place: null,
      pois: [],
      requested,
    };
  }
  if (place === null) {
    return { status: { state: "not_found", query }, place: null, pois: [], requested };
  }

  let pois: MapPoi[] = [];
  let lookupOk = false;
  try {
    requested.push(OVERPASS_URL);
    const res = await transport(OVERPASS_URL, {
      method: "POST",
      body: buildOverpassQuery(place.latitude, place.longitude),
    });
    if (res.ok) {
      pois = parseOverpassResponse(await res.json());
      lookupOk = true;
    }
  } catch {
    pois = [];
  }

  return {
    status: {
      state: "arrived",
      place,
      poi_count: pois.length,
      poi_lookup_ok: lookupOk,
    },
    place,
    pois,
    requested,
  };
}

function okJson(payload: unknown) {
  return Promise.resolve({ ok: true, status: 200, json: () => Promise.resolve(payload) });
}

const happyTransport = (url: string) =>
  url.startsWith(OVERPASS_URL) ? okJson(OVERPASS_PAYLOAD) : okJson(GEOCODE_PAYLOAD);

describe("map request, end to end", () => {
  it('turns "pull up a map of London" into a located place', async () => {
    const out = await runMapRequest("pull up a map of London", happyTransport);
    expect(out.status.state).toBe("arrived");
    expect(out.place?.name).toBe("London");
    expect(out.place?.country).toBe("United Kingdom");
    expect(out.place?.latitude).toBeCloseTo(51.5085, 3);
  });

  it("asks the geocoder for the place the owner actually named", async () => {
    const out = await runMapRequest("show me the map of Tokyo", happyTransport);
    expect(out.requested[0]).toContain("name=Tokyo");
  });

  it("takes the first geocoder result, not an arbitrary one", async () => {
    const out = await runMapRequest("map of London", happyTransport);
    // London, England — not London, Ontario.
    expect(out.place?.admin1).toBe("England");
  });

  it("returns named venues and drops the unnamed node", async () => {
    const out = await runMapRequest("map of London", happyTransport);
    expect(out.pois).toHaveLength(3);
    expect(out.pois.map((p) => p.name)).toEqual([
      "Dishoom", "Monmouth Coffee", "The Lamb & Flag",
    ]);
    expect(out.pois.map((p) => p.category)).toEqual(["restaurant", "cafe", "bar"]);
  });

  it("lands the first request directly on the target, no flight", async () => {
    const out = await runMapRequest("map of London", happyTransport);
    const map = fakeMap();
    const steps = planCameraFlight(out.place as GeoPlace);
    for (const step of steps) {
      map.easeTo({
        center: step.center, zoom: step.zoom,
        pitch: step.pitch, duration: step.duration_ms,
      });
    }
    // The owner's correction: the place is simply there. One move, no globe,
    // no spin, no descent to sit through.
    expect(map.moves).toHaveLength(1);
    expect(map.moves[0].zoom).toBe(ARRIVE_ZOOM);
    expect(map.moves[0].pitch).toBe(0);
    expect(map.moves[0].duration).toBe(0);
    expect(map.moves[0].center[0]).toBeCloseTo(-0.12574, 4);
    expect(map.moves[0].center[1]).toBeCloseTo(51.50853, 4);
    expect(totalFlightMs(steps)).toBe(0);
  });

  it("crosses to a second destination by way of the globe", async () => {
    const out = await runMapRequest("map of London", happyTransport);
    const first = out.place as GeoPlace;
    const map = fakeMap();
    const steps = planCameraFlight(
      { ...first, name: "Paris", latitude: 48.8566, longitude: 2.3522 },
      { from: first },
    );
    for (const step of steps) {
      map.easeTo({
        center: step.center, zoom: step.zoom,
        pitch: step.pitch, duration: step.duration_ms,
      });
    }
    // Out to the full sphere over where it started, across, and down on
    // Paris. The apex is SPIN_ZOOM — the whole planet in frame — since the
    // owner's 2026-07-28 "literally spin the globe" direction.
    expect(map.moves).toHaveLength(3);
    expect(map.moves[0].zoom).toBe(SPIN_ZOOM);
    expect(map.moves[0].center[0]).toBeCloseTo(-0.12574, 4);
    expect(map.moves[1].zoom).toBe(SPIN_ZOOM);
    expect(map.moves[1].center[0]).toBeCloseTo(2.3522, 4);
    expect(map.moves[2].zoom).toBe(ARRIVE_ZOOM);
    expect(map.moves.every((m) => m.pitch === 0)).toBe(true);
    // Still three real beats rather than a cut, but shorter every review:
    // the owner rejected "too fast" twice in July, rejected six seconds on
    // 2026-08-05 ("way too long… I'm waiting for the map to load"), and cut
    // it again on 2026-08-07 ("way too slow, it should just zoom in faster,
    // but don't make the animation ugly"). Both bounds are asserted so
    // neither complaint can be re-introduced silently.
    expect(totalFlightMs(steps)).toBeGreaterThan(1500);
    expect(totalFlightMs(steps)).toBeLessThan(2600);
    expect(totalFlightMs(steps)).toBeLessThanOrEqual(TRAVERSE_MAX_MS);
  });

  it("reports a miss honestly instead of flying somewhere", async () => {
    const out = await runMapRequest("map of Atlantis", () => okJson({ results: [] }));
    expect(out.status.state).toBe("not_found");
    expect(out.place).toBeNull();
    expect(describeStatus(out.status)).toContain("Atlantis");
  });

  it("surfaces a geocoder failure instead of an empty map", async () => {
    const out = await runMapRequest("map of London", () =>
      Promise.resolve({ ok: false, status: 503, json: () => Promise.resolve({}) }),
    );
    expect(out.status.state).toBe("failed");
    expect(describeStatus(out.status)).toContain("503");
  });

  it("still arrives when the venue lookup fails", async () => {
    const out = await runMapRequest("map of London", (url) =>
      url.startsWith(OVERPASS_URL)
        ? Promise.reject(new Error("overpass down"))
        : okJson(GEOCODE_PAYLOAD),
    );
    expect(out.status.state).toBe("arrived");
    expect(out.place?.name).toBe("London");
    expect(out.pois).toHaveLength(0);
    // The lookup failed, so it must not claim there are no venues.
    expect(describeStatus(out.status)).toContain("Venue lookup unavailable");
  });

  it("does not touch the network for a non-map utterance", async () => {
    const out = await runMapRequest("what's the news", () => {
      throw new Error("should not have been called");
    });
    expect(out.status.state).toBe("idle");
    expect(out.requested).toHaveLength(0);
  });
});

// ── the news ask, from sentence to camera ────────────────────────────────
//
// Owner direction, 2026-08-02: "When it shows me news on the globe, it should
// show up like this: it finds the news, spins the globe, zooms in on the exact
// place where the news pertains from, and shows me the news widgets."
//
// Every piece of that has its own unit test. This proves they compose — that
// the sentence he says ends with the camera over the right ground, at the
// right altitude, having spun the globe on the way. The network is stubbed
// with real payload shapes; nothing else is.

describe("a scoped news ask, end to end", () => {
  /** What `find_scoped_news` returns for "what's happening in the US". */
  const US_FEED = [
    {
      title: "In-N-Out shooting in Twin Falls, Idaho, leaves several dead",
      summary: "Officials said several people were killed on Sunday morning.",
      source: "CBS News",
      published_at_unix_ms: 1,
      fetched_at_unix_ms: 2,
      image_url: "https://example.invalid/twin-falls.jpg",
      article_url: "https://example.invalid/story",
      story_id: "cbs-1",
    },
  ];

  /** Open-Meteo's answer for the place the headline names. */
  const TWIN_FALLS = {
    name: "Twin Falls",
    admin1: "Idaho",
    country: "United States",
    country_code: "US",
    latitude: 42.5558,
    longitude: -114.4701,
    population: 51_807,
  };

  /** ...and for a place a *different* story merely mentions. */
  const ATHENS = {
    name: "Athens",
    admin1: "Attica",
    country: "Greece",
    country_code: "GR",
    latitude: 37.9838,
    longitude: 23.7275,
    population: 664_046,
  };

  it("finds the place, spins the globe, and lands on the town", () => {
    const scope = parseNewsScope("what's happening in the united states");
    expect(scope.region).toBe("United States");
    expect(scope.region_code).toBe("US");

    const stories = topStoriesFromItems(US_FEED);
    expect(stories).toHaveLength(1);

    // The headline proposes; the geocoder confirms; the scope vets.
    const candidates = locationCandidates(stories[0].title, stories[0].summary);
    expect(candidates.map((c) => c.phrase)).toContain("Twin Falls");
    expect(isConfidentMatch("Twin Falls", TWIN_FALLS.name)).toBe(true);
    expect(placeIsInScope(TWIN_FALLS, scope)).toBe(true);

    // The panel the coverage produces, carrying the story's own scale.
    const coverage = [{
      kind: "map",
      id: "map-twin-falls",
      title: TWIN_FALLS.name,
      latitude: TWIN_FALLS.latitude,
      longitude: TWIN_FALLS.longitude,
      zoom: zoomForPlace(TWIN_FALLS),
    }];

    const target = storyFlightTarget(coverage);
    expect(target).not.toBeNull();
    expect(target?.latitude).toBeCloseTo(TWIN_FALLS.latitude, 4);
    expect(target?.longitude).toBeCloseTo(TWIN_FALLS.longitude, 4);

    // The flight itself, from the resting globe.
    const steps = planCameraFlight(target as GeoPlace, {
      resting: { latitude: 20, longitude: 0 },
    });
    // Spins the globe...
    expect(steps.map((s) => s.phase)).toEqual(["rotate", "descend"]);
    expect(steps[0].zoom).toBe(SPIN_ZOOM);
    // ...then falls onto the exact place, at a town's scale rather than the
    // surface's fixed regional altitude.
    const fall = steps[steps.length - 1];
    expect(fall.center[0]).toBeCloseTo(TWIN_FALLS.longitude, 4);
    expect(fall.center[1]).toBeCloseTo(TWIN_FALLS.latitude, 4);
    // A town of fifty thousand: `zoomForPlace` says 11.6, which the surface
    // clamps to 11.4 because it is carrying a wall of panels over it. Either
    // way it is far closer than the fixed regional altitude the camera used to
    // land at for every story regardless of what kind of place it was.
    expect(fall.zoom).toBe(MAX_STORY_ARRIVE_ZOOM);
    expect(zoomForPlace(TWIN_FALLS)).toBeGreaterThan(MAX_STORY_ARRIVE_ZOOM);
    expect(fall.zoom).toBeGreaterThan(ARRIVE_ZOOM);
    expect(totalFlightMs(steps)).toBeLessThanOrEqual(TRAVERSE_MAX_MS);
  });

  it("refuses to fly out of the region he asked about", () => {
    // The complaint, at the layer that moves the camera: a story surfaced
    // under "the United States" that mentions Athens must not take the globe
    // to Greece. The candidate resolves perfectly well — it is simply not an
    // answer to the question he asked.
    const scope = parseNewsScope("what's happening in the united states");
    expect(isConfidentMatch("Athens", ATHENS.name)).toBe(true);
    expect(placeIsInScope(ATHENS, scope)).toBe(false);

    // With nothing in-region confirmed there is no map panel, and with no map
    // panel there is no flight. The camera stays where it is.
    expect(storyFlightTarget([{ kind: "article", id: "a", title: "x" }])).toBeNull();
  });

  it("lands a country-scale story at a country's scale", () => {
    // The fallback when a story names nowhere inside the region: the region
    // itself is a true answer to "where", and it is framed as one.
    const usa = { name: "United States", country_code: "US", population: 336_997_624 };
    const target = storyFlightTarget([{
      kind: "map", id: "m", title: usa.name,
      latitude: 39.76, longitude: -98.5, zoom: zoomForPlace(usa),
    }]);
    const steps = planCameraFlight(target as GeoPlace, {
      resting: { latitude: 20, longitude: 0 },
    });
    expect(steps[steps.length - 1].zoom).toBe(4.4);
  });

  it("never lets the surface fall closer than a town, however small the place", () => {
    // `zoomForPlace` goes to 12.4 for an unpopulated feature — right for a
    // pinned panel, wrong for a full screen carrying a wall of panels.
    const hamlet = { name: "Somewhere", population: 400 };
    const target = storyFlightTarget([{
      kind: "map", id: "m", title: hamlet.name,
      latitude: 51.5, longitude: -0.12, zoom: zoomForPlace(hamlet),
    }]);
    expect(zoomForPlace(hamlet)).toBeGreaterThan(MAX_STORY_ARRIVE_ZOOM);
    expect(target?.arrive_zoom).toBe(MAX_STORY_ARRIVE_ZOOM);
  });
});
