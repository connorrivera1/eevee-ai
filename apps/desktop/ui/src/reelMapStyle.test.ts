// Invariants of the generated basemap styles.
//
// These are not tests of `makeReelMapStyle.py` — they are tests of the two
// rules the owner has restated most often, pinned to the committed JSON so
// that regenerating the style with a different intent fails loudly:
//
//   * the surface is FLAT VECTOR — no building extrusions, at any altitude;
//   * it is Apple-Maps-adjacent — street names are reachable, route shields
//     and township labels are present, and the place-label ladder hands over
//     cleanly around the altitude the camera actually rests at.
//
// The second rule reverses an earlier direction that stripped label density
// and capped the reach, so it is worth a test rather than a comment: the two
// specs read as contradictions to anyone who finds only one of them.

import { describe, expect, it } from "vitest";
import reelMapStyle from "./assets/reelMap.style.json";
import reelDarkStyle from "./assets/reelDark.style.json";
// The day grade shares reelMap's layer list by construction
// (scripts/makeReelDayStyle.py regrades colours only), so it rides the same
// structural invariants — if that script ever grows opinions about layers,
// these loops catch it.
import reelDayStyle from "./assets/reelDay.style.json";
import { ARRIVE_ZOOM } from "./mapSceneModel";

interface StyleLayer {
  id: string;
  type: string;
  filter?: unknown;
  minzoom?: number;
  maxzoom?: number;
  paint?: Record<string, unknown>;
}

const layers = reelMapStyle.layers as StyleLayer[];
const byId = new Map(layers.map((l) => [l.id, l]));
/** The zoom a street name has to be reachable at to count as reachable. */
const STREET_NAME_ZOOM = 15;

describe("reel basemap, flat vector", () => {
  it("extrudes nothing, in either style", () => {
    for (const style of [reelMapStyle, reelDarkStyle, reelDayStyle]) {
      const extruded = (style.layers as StyleLayer[])
        .filter((l) => l.type === "fill-extrusion")
        .map((l) => l.id);
      expect(extruded).toEqual([]);
    }
  });

  it("draws buildings as flat street-zoom fills, never volumes", () => {
    // Owner direction 2026-07-28 (Apple-grade street detail) reversed the
    // earlier no-footprints rule: buildings exist again, but only as flat
    // fills, and only at street zoom — the regional frames stay clean.
    const buildings = layers.filter((l) => /^building/.test(l.id));
    expect(buildings.map((l) => l.id)).toEqual(["building_flat"]);
    expect(buildings[0].type).toBe("fill");
    expect(buildings[0].minzoom ?? 0).toBeGreaterThanOrEqual(14);
  });
});

describe("reel basemap, the globe is Earth", () => {
  // Owner direction 2026-07-28: "it should literally look like Earth."
  it("skins the planet with Blue Marble, fading out on descent", () => {
    for (const style of [reelMapStyle, reelDarkStyle, reelDayStyle]) {
      const marble = (style.layers as StyleLayer[]).find(
        (l) => l.id === "blue_marble",
      );
      expect(marble).toBeDefined();
      expect(marble?.type).toBe("raster");
      // The fade must be gone before street zoom: the photograph belongs to
      // the globe, the violet web to the streets.
      const opacity = marble?.paint?.["raster-opacity"] as unknown[];
      expect(JSON.stringify(opacity)).toContain("9.5,0");
    }
  });

  it("declares a sky with transparent space and a fading atmosphere", () => {
    for (const style of [reelMapStyle, reelDarkStyle, reelDayStyle]) {
      const sky = (style as { sky?: Record<string, unknown> }).sky;
      expect(sky).toBeDefined();
      // Transparent space is what lets the scene's starfield show through.
      expect(String(sky?.["sky-color"])).toContain(", 0)");
      expect(JSON.stringify(sky?.["atmosphere-blend"])).toContain("6.5,0");
    }
  });

  it("keeps the sphere clean of labels at globe altitude", () => {
    // The resting globe and every traverse apex sit at z3; the reference is
    // Earth from space, not a labelled atlas.
    for (const id of [
      "label_country_1",
      "label_country_2",
      "label_country_3",
      "label_city",
      "label_city_capital",
      "water_name_point_label",
      "water_name_line_label",
    ]) {
      const layer = byId.get(id);
      expect(layer, id).toBeDefined();
      expect(layer?.minzoom ?? 0, id).toBeGreaterThanOrEqual(4);
    }
  });
});

describe("reel basemap, transit", () => {
  // Owner direction 2026-07-28: stations belong on an Apple-grade map.
  it("marks rail and bus stations at street zooms only", () => {
    for (const id of ["poi_transit_rail", "poi_transit_bus"]) {
      const layer = byId.get(id);
      expect(layer, id).toBeDefined();
      expect(layer?.type, id).toBe("circle");
      expect(layer?.minzoom ?? 0, id).toBeGreaterThanOrEqual(12);
      expect(byId.get(`${id}_label`), `${id}_label`).toBeDefined();
    }
  });
});

describe("reel basemap, deep-zoom density", () => {
  it("renders street names from a zoom the camera can actually reach", () => {
    const minor = byId.get("highway-name-minor");
    expect(minor).toBeDefined();
    expect(minor?.minzoom ?? 0).toBeLessThanOrEqual(STREET_NAME_ZOOM);
  });

  it("keeps route shields and township labels at the resting altitude", () => {
    for (const id of [
      "highway-shield-us-interstate",
      "highway-shield-non-us",
      "label_town",
      "label_other",
    ]) {
      const layer = byId.get(id);
      expect(layer, id).toBeDefined();
      expect(layer?.minzoom ?? 0, id).toBeLessThanOrEqual(ARRIVE_ZOOM);
    }
  });

  it("does not drop the kerbside footway network onto every street", () => {
    // At street zoom this was a dashed band down both sides of every road —
    // the dominant mark in the frame, and something Apple draws nowhere.
    const path = byId.get("road_path_pedestrian");
    expect(JSON.stringify(path?.filter)).toContain("footway");
  });

  it("fills pedestrian areas rather than hatching them from the sprite", () => {
    // The sprite's hatch is drawn for a white basemap and came out as the
    // brightest thing on a near-black one.
    const area = byId.get("road_area_pattern");
    expect(area?.paint).toBeDefined();
    expect(area?.paint?.["fill-pattern"]).toBeUndefined();
    expect(area?.paint?.["fill-color"]).toEqual(expect.any(String));
  });

  it("draws no one-way arrows, which this ground cannot show", () => {
    expect(layers.some((l) => l.id.includes("one_way"))).toBe(false);
  });
});

describe("reel basemap, place-label ladder", () => {
  // The camera comes to rest at ARRIVE_ZOOM. Nothing in the ladder should
  // hand over there: a label tier that dies exactly where the arc lands
  // blinks out in the last moment of the move, which reads as a glitch.
  it("still names the state at the altitude the camera rests at", () => {
    const state = byId.get("label_state");
    expect(state?.minzoom ?? 0).toBeLessThanOrEqual(ARRIVE_ZOOM);
    expect(state?.maxzoom ?? Infinity).toBeGreaterThan(ARRIVE_ZOOM);
  });

  it("has finished with country names before the camera rests", () => {
    for (const id of ["label_country_1", "label_country_2", "label_country_3"]) {
      expect(byId.get(id)?.maxzoom ?? Infinity, id).toBeLessThan(ARRIVE_ZOOM);
    }
  });

  it("hands state names over to city and town names, without a gap", () => {
    const state = byId.get("label_state");
    for (const id of ["label_city", "label_town"]) {
      expect(byId.get(id)?.minzoom ?? 0, id).toBeLessThan(state?.maxzoom ?? 0);
      expect(byId.get(id)?.maxzoom, id).toBeUndefined();
    }
  });
});

describe("reel basemap, what is fetched at globe altitude", () => {
  // The resting globe is `blue_marble` at full opacity — its raster-opacity
  // ramp's first stop is z5, and an `interpolate` clamps below its first
  // stop. Anything drawn *under* it below z5 therefore contributes exactly
  // nothing to any pixel, while still costing a tile fetch: the shaded-relief
  // PNGs measure ~130 KB each, which at the resting globe is most of a
  // megabyte decoded into a texture nobody can see, paid on every cold raise.
  it("does not fetch the shaded relief under the opaque globe", () => {
    const relief = byId.get("natural_earth");
    expect(relief).toBeDefined();
    expect(relief?.minzoom ?? 0).toBeGreaterThanOrEqual(5);
  });

  it("still draws it in the band where the globe is fading out", () => {
    // It was dimmed to 8% deliberately, "so it reads as terrain in the dark".
    // The change above is a fetch optimisation, not a removal of that intent.
    const relief = byId.get("natural_earth");
    expect(relief?.maxzoom ?? Infinity).toBeGreaterThan(5);
    expect(relief?.paint?.["raster-opacity"]).toBe(0.08);
  });
});
