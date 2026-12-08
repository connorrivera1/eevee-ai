import { describe, expect, it } from "vitest";
import {
  SCENE_DWELL_MS,
  advanceScene,
  reconcileCurrent,
  resolveScenes,
  sceneDots,
  sceneIndex,
  shouldAutoAdvance,
} from "./hudScenes";

const NONE = { broadcast: false, map: false, away_brief: false, attention: false };

describe("resolveScenes", () => {
  it("always keeps a resting scene so the HUD is never empty", () => {
    const scenes = resolveScenes(NONE);
    expect(scenes).toHaveLength(1);
    expect(scenes[0].id).toBe("clock");
  });

  it("omits scenes that have no content rather than showing a dead dot", () => {
    const scenes = resolveScenes({ ...NONE, broadcast: true });
    expect(scenes.map((s) => s.id)).toEqual(["broadcast", "clock"]);
  });

  it("puts the return brief first when one is pending", () => {
    const scenes = resolveScenes({
      broadcast: true,
      map: true,
      away_brief: true,
      attention: true,
    });
    expect(scenes[0].id).toBe("away_brief");
    expect(scenes[0].needs_owner).toBe(true);
    expect(scenes.map((s) => s.id)).toEqual(["away_brief", "broadcast", "map", "clock"]);
  });
});

describe("sceneIndex", () => {
  it("falls back to the first scene when the current one is gone", () => {
    expect(sceneIndex(resolveScenes(NONE), "map")).toBe(0);
  });
});

describe("advanceScene", () => {
  it("is a no-op when only one scene exists", () => {
    expect(advanceScene(resolveScenes(NONE), "clock", 1)).toBe("clock");
  });

  it("wraps forwards", () => {
    const scenes = resolveScenes({ ...NONE, broadcast: true, map: true });
    expect(advanceScene(scenes, "broadcast", 1)).toBe("map");
    expect(advanceScene(scenes, "clock", 1)).toBe("broadcast");
  });

  it("wraps backwards", () => {
    const scenes = resolveScenes({ ...NONE, broadcast: true, map: true });
    expect(advanceScene(scenes, "broadcast", -1)).toBe("clock");
  });

  it("degrades safely on an empty list", () => {
    expect(advanceScene([], "map", 1)).toBe("clock");
  });
});

describe("shouldAutoAdvance", () => {
  const twoScenes = resolveScenes({ ...NONE, broadcast: true });

  it("never advances with a single scene", () => {
    expect(shouldAutoAdvance(SCENE_DWELL_MS + 1, 0, resolveScenes(NONE))).toBe(false);
  });

  it("waits out the dwell window", () => {
    expect(shouldAutoAdvance(SCENE_DWELL_MS - 1, 0, twoScenes)).toBe(false);
    expect(shouldAutoAdvance(SCENE_DWELL_MS, 0, twoScenes)).toBe(true);
  });

  it("refuses to page away from anything needing the owner", () => {
    const attention = resolveScenes({
      ...NONE,
      broadcast: true,
      away_brief: true,
      attention: true,
    });
    expect(shouldAutoAdvance(SCENE_DWELL_MS * 10, 0, attention)).toBe(false);
  });
});

describe("sceneDots", () => {
  it("shows no dots when there is nothing to page between", () => {
    expect(sceneDots(resolveScenes(NONE), "clock")).toHaveLength(0);
  });

  it("marks exactly one dot active", () => {
    const scenes = resolveScenes({ ...NONE, broadcast: true, map: true });
    const dots = sceneDots(scenes, "map");
    expect(dots).toHaveLength(3);
    expect(dots.filter((d) => d.active)).toHaveLength(1);
    expect(dots.find((d) => d.active)?.id).toBe("map");
  });

  it("carries the attention flag through to the dot", () => {
    const scenes = resolveScenes({
      ...NONE,
      broadcast: true,
      away_brief: true,
      attention: true,
    });
    const dots = sceneDots(scenes, "broadcast");
    expect(dots.find((d) => d.id === "away_brief")?.needs_owner).toBe(true);
  });
});

describe("reconcileCurrent", () => {
  it("keeps a still-valid scene", () => {
    const scenes = resolveScenes({ ...NONE, broadcast: true });
    expect(reconcileCurrent(scenes, "broadcast")).toBe("broadcast");
  });

  it("falls back when the current scene's data disappeared", () => {
    expect(reconcileCurrent(resolveScenes(NONE), "broadcast")).toBe("clock");
  });
});
