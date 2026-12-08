import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { RouteMapScene } from "./RouteMapScene";
import { SpatialSceneContent } from "./SpatialSceneContent";
import { buildRouteMapPresentationPlan } from "./routeMapPresentation";
import type { GeocodeResponse, GeocodedPlace } from "../ambientHud";
import type {
  PresentationClaim,
  PresentationEvidence,
  RouteMapScene as RouteMapSceneModel,
} from "./presentationTypes";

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

interface Rendered {
  scene: RouteMapSceneModel;
  claimsById: ReadonlyMap<string, PresentationClaim>;
  evidenceById: ReadonlyMap<string, PresentationEvidence>;
}

function fixture(places: GeocodedPlace[]): Rendered {
  const plan = buildRouteMapPresentationPlan(
    "rosehill tennessee",
    geocode(places),
    1_000,
  );
  if (plan === null) throw new Error("expected a plan");
  const scene = plan.scenes[0];
  if (scene.type !== "route_map") throw new Error("expected a route_map scene");
  return {
    scene,
    claimsById: new Map(plan.claims.map((claim) => [claim.id, claim])),
    evidenceById: new Map(plan.evidence.map((item) => [item.id, item])),
  };
}

function render(places: GeocodedPlace[]): string {
  const { scene, claimsById, evidenceById } = fixture(places);
  return renderToStaticMarkup(
    <RouteMapScene
      scene={scene}
      claimsById={claimsById}
      evidenceById={evidenceById}
    />,
  );
}

const threePlaces = [
  place(),
  place({ name: "Rose Hill", admin1: "Virginia", latitude: 36.67, longitude: -83.11 }),
  place({ name: "Rosehill", admin1: "Queensland", country: "Australia", latitude: -27.45, longitude: 152.45 }),
];

describe("route map scene", () => {
  it("labels the focus place with its name, region, and coordinates", () => {
    const markup = render(threePlaces);

    expect(markup).toContain("Rose Hill");
    expect(markup).toContain("Tennessee, United States");
    expect(markup).toContain("36.46° N, 83.06° W");
  });

  it("draws one node per geocoded place", () => {
    const markup = render(threePlaces);

    expect(markup.split("route-map-node").length - 1).toBe(3);
    expect(markup.split("is-focus").length - 1).toBe(1);
  });

  it("draws no land before the basemap has loaded", () => {
    // Static markup never runs effects, so the basemap is never fetched in
    // this node environment; the scene must say so rather than invent land.
    const markup = render(threePlaces);

    expect(markup).not.toContain("route-map-land");
    expect(markup).toContain("No land outline loaded");
  });

  it("connects each non-focus place to the focus node", () => {
    const markup = render(threePlaces);

    expect(markup.split("route-map-link").length - 1).toBe(2);
  });

  it("renders honestly with a single place and no connections", () => {
    const markup = render([place()]);

    expect(markup.split("route-map-node").length - 1).toBe(1);
    expect(markup).not.toContain("route-map-link");
    expect(markup).toContain("Rose Hill, Tennessee, United States.");
  });

  it("starts at the world framing until the zoom effect runs", () => {
    const markup = render(threePlaces);

    expect(markup).toContain("translate(0px, 0px) scale(1)");
  });

  it("names the evidence source it drew from", () => {
    const markup = render([place()]);

    expect(markup).toContain("Geocoded by Open-Meteo Geocoding");
  });

  it("says when no geocode evidence is attached", () => {
    const { scene } = fixture([place()]);
    const markup = renderToStaticMarkup(
      <RouteMapScene
        scene={scene}
        claimsById={new Map()}
        evidenceById={new Map()}
      />,
    );

    expect(markup).toContain("Geocode evidence unavailable");
  });

  it("is wired into the spatial scene switch", () => {
    const { scene, claimsById, evidenceById } = fixture(threePlaces);
    const markup = renderToStaticMarkup(
      <SpatialSceneContent
        scene={scene}
        claimsById={claimsById}
        evidenceById={evidenceById}
        onOpenSupportingView={() => {}}
      />,
    );

    expect(markup).toContain("route-map-svg");
    expect(markup).toContain("plus 2 other matches");
  });
});
