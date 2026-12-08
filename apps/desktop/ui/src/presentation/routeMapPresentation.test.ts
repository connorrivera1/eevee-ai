import { describe, expect, it } from "vitest";
import {
  MAX_ROUTE_MAP_PLACES,
  buildRouteMapPresentationPlan,
  detectTravelIntent,
} from "./routeMapPresentation";
import {
  APPROVED_SCENE_TYPES,
  parsePresentationPlan,
  type PresentationPlan,
} from "./presentationTypes";
import type { GeocodeResponse, GeocodedPlace } from "../ambientHud";

function place(overrides: Partial<GeocodedPlace> = {}): GeocodedPlace {
  return {
    name: "Rose Hill",
    admin1: "Tennessee",
    country: "United States",
    country_code: "US",
    latitude: 36.46,
    longitude: -83.06,
    timezone: "America/New_York",
    population: 533,
    ...overrides,
  };
}

function geocode(places: GeocodedPlace[]): GeocodeResponse {
  return {
    query: "rosehill tennessee",
    source: "open-meteo-geocoding",
    fetched_at_unix_ms: 1_753_500_000_000,
    places,
  };
}

/** The wire shape of a built plan: kindLabel is local-only, like schedule. */
function wireShape(plan: PresentationPlan): Record<string, unknown> {
  const clone = structuredClone(plan) as unknown as Record<string, unknown>;
  delete clone.kindLabel;
  return clone;
}

describe("detectTravelIntent", () => {
  it("recognises the owner's travel-shaped requests", () => {
    const cases: Array<[string, string]> = [
      ["book me a flight to rosehill tennessee", "rosehill tennessee"],
      ["Book me a flight to Paris.", "Paris"],
      ["find me a flight to Denver", "Denver"],
      ["get me a flight to Oslo", "Oslo"],
      ["fly to Tokyo", "Tokyo"],
      ["flying to Reykjavik", "Reykjavik"],
      ["flight to Lisbon", "Lisbon"],
      ["flights to Denver?", "Denver"],
      ["travel to Kyoto", "Kyoto"],
      ["trip to Memphis", "Memphis"],
      ["route to Knoxville", "Knoxville"],
      ["drive to Nashville", "Nashville"],
      ["directions to Asheville", "Asheville"],
      ["show me a map of Iceland", "Iceland"],
      ["pull up the map of Norway", "Norway"],
      ["show map of Peru", "Peru"],
      ["  Fly   to   New   Zealand  ", "New Zealand"],
    ];
    for (const [input, destination] of cases) {
      expect(detectTravelIntent(input)).toEqual({ destination });
    }
  });

  it("does not let arbitrary text steer the presentation surface", () => {
    for (const input of [
      "how do I get better at chess",
      "what tools do you have",
      "I want to travel to Paris someday",
      "book me a flight to",
      "flight to   ",
      "fly to 12345",
      "travel to X",
      `trip to ${"a".repeat(81)}`,
      "what's scheduled",
      "",
    ]) {
      expect(detectTravelIntent(input)).toBeNull();
    }
  });
});

describe("buildRouteMapPresentationPlan", () => {
  it("registers route_map as an approved scene type", () => {
    expect(APPROVED_SCENE_TYPES).toContain("route_map");
  });

  it("returns null rather than presenting an empty map", () => {
    expect(
      buildRouteMapPresentationPlan("rosehill tennessee", geocode([]), 1_000),
    ).toBeNull();
  });

  it("binds every place to a claim and every claim to geocode evidence", () => {
    const plan = buildRouteMapPresentationPlan(
      "rosehill tennessee",
      geocode([
        place(),
        place({ name: "Rose Hill", admin1: "Virginia", latitude: 36.67, longitude: -83.11 }),
      ]),
      1_000,
    );

    expect(plan).not.toBeNull();
    const scene = plan?.scenes[0];
    if (scene?.type !== "route_map") throw new Error("expected a route_map scene");
    expect(scene.data.places).toHaveLength(2);
    for (const entry of scene.data.places) {
      const claim = plan?.claims.find((item) => item.id === entry.claimId);
      expect(claim).toBeDefined();
      expect(claim?.verification).toBe("confirmed");
      const evidence = plan?.evidence.find(
        (item) => item.id === claim?.evidenceIds[0],
      );
      expect(evidence).toBeDefined();
      expect(evidence?.kind).toBe("geocode");
      expect(evidence?.basis).toBe("direct");
    }
    expect(plan?.kindLabel).toBe("Route map");
  });

  it("marks exactly the first place as focus", () => {
    const plan = buildRouteMapPresentationPlan(
      "rosehill tennessee",
      geocode([place(), place({ name: "Rosehill", admin1: "Queensland" })]),
      1_000,
    );

    const scene = plan?.scenes[0];
    if (scene?.type !== "route_map") throw new Error("expected a route_map scene");
    expect(scene.data.places.map((entry) => entry.focus)).toEqual([true, false]);
  });

  it("says plainly when the geocoder reported no region", () => {
    const plan = buildRouteMapPresentationPlan(
      "somewhere",
      geocode([place({ admin1: undefined, country: undefined })]),
      1_000,
    );

    const scene = plan?.scenes[0];
    if (scene?.type !== "route_map") throw new Error("expected a route_map scene");
    expect(scene.data.places[0].region).toBe("region unreported");
  });

  it("bounds how many places a route map draws", () => {
    const many = Array.from({ length: MAX_ROUTE_MAP_PLACES + 3 }, (_, index) =>
      place({ name: `Match ${index}`, latitude: 10 + index }),
    );

    const plan = buildRouteMapPresentationPlan("match", geocode(many), 1_000);

    const scene = plan?.scenes[0];
    if (scene?.type !== "route_map") throw new Error("expected a route_map scene");
    expect(scene.data.places).toHaveLength(MAX_ROUTE_MAP_PLACES);
  });

  it("passes the real wire validator", () => {
    const plan = buildRouteMapPresentationPlan(
      "rosehill tennessee",
      geocode([place()]),
      1_000,
    );

    expect(plan).not.toBeNull();
    if (plan === null) throw new Error("expected a plan");
    expect(() => parsePresentationPlan(wireShape(plan))).not.toThrow();
  });

  it("fails closed when the geocoder reports impossible coordinates", () => {
    expect(
      buildRouteMapPresentationPlan(
        "nowhere",
        geocode([place({ latitude: 999 })]),
        1_000,
      ),
    ).toBeNull();
  });
});

describe("route_map wire parsing", () => {
  function validWirePlan(): Record<string, unknown> {
    const plan = buildRouteMapPresentationPlan(
      "rosehill tennessee",
      geocode([place(), place({ name: "Rosehill", admin1: "Queensland" })]),
      1_000,
    );
    if (plan === null) throw new Error("expected a plan");
    return wireShape(plan);
  }

  it("rejects a place with an unknown field", () => {
    const plan = validWirePlan() as {
      scenes: Array<{ data: { places: Array<Record<string, unknown>> } }>;
    };
    plan.scenes[0].data.places[0].altitude = 300;
    expect(() => parsePresentationPlan(plan)).toThrow("unknown field");
  });

  it("rejects out-of-range coordinates", () => {
    const plan = validWirePlan() as {
      scenes: Array<{ data: { places: Array<{ latitude: number }> } }>;
    };
    plan.scenes[0].data.places[0].latitude = -90.5;
    expect(() => parsePresentationPlan(plan)).toThrow(
      "expected a number between -90 and 90",
    );
  });

  it("rejects a map with no focus place", () => {
    const plan = validWirePlan() as {
      scenes: Array<{ data: { places: Array<{ focus: boolean }> } }>;
    };
    for (const entry of plan.scenes[0].data.places) {
      entry.focus = false;
    }
    expect(() => parsePresentationPlan(plan)).toThrow(
      "exactly one focus place",
    );
  });

  it("rejects a map with more than one focus place", () => {
    const plan = validWirePlan() as {
      scenes: Array<{ data: { places: Array<{ focus: boolean }> } }>;
    };
    for (const entry of plan.scenes[0].data.places) {
      entry.focus = true;
    }
    expect(() => parsePresentationPlan(plan)).toThrow(
      "exactly one focus place",
    );
  });

  it("rejects an empty or oversized place list", () => {
    const empty = validWirePlan() as {
      scenes: Array<{ data: { places: unknown[] } }>;
    };
    empty.scenes[0].data.places = [];
    expect(() => parsePresentationPlan(empty)).toThrow("expected 1-5 entries");
  });
});
