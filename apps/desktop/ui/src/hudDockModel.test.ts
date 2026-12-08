import { describe, expect, it } from "vitest";
import {
  authorizeMiniWidgetDemand,
  buildDock,
  claimMiniWidgetCommit,
  createMiniWidgetDemandGate,
  createMiniWidgetPreviewToken,
  dockSurfaceFor,
  dockAttentionTotal,
  invalidateMiniWidgetWall,
  miniWidgetCommitIsCurrent,
  requestedMiniWidgetKinds,
  retargetMiniWidgetCommit,
  stepDock,
  type DockAvailability,
} from "./hudDockModel";

const NONE: DockAvailability = {
  today: false,
  calendar: false,
  chat: false,
  camera: false,
  broadcast: false,
  map: false,
  away_brief: false,
  crew: false,
  ops: false,
  memory: false,
  settings: false,
  dial: false,
  audio: false,
};

const ALL: DockAvailability = {
  today: true,
  calendar: true,
  chat: true,
  camera: true,
  broadcast: true,
  map: true,
  away_brief: true,
  crew: true,
  ops: true,
  memory: true,
  settings: true,
  dial: true,
  audio: true,
};

describe("buildDock", () => {
  it("exposes the five-slot navigation Reel dock in a fixed order", () => {
    for (const availability of [NONE, ALL]) {
      expect(
        buildDock({ availability, active: "clock" }).map((item) => item.id),
      ).toEqual(["clock", "chat", "camera", "map", "audio"]);
    }
  });

  it("omits map from both pointer and keyboard order on the widget Reel", () => {
    const dock = buildDock({
      availability: ALL,
      active: "chat",
      variant: "widget",
    });
    expect(dock.map((item) => item.id)).toEqual([
      "clock",
      "chat",
      "camera",
      "audio",
    ]);
    expect(stepDock(dock, "camera", 1)).toBe("audio");
    expect(stepDock(dock, "audio", 1)).toBe("clock");
  });

  it("exposes every full-screen product destination in stable tab order", () => {
    const dock = buildDock({
      availability: NONE,
      active: "clock",
      variant: "tabs",
    });
    expect(dock.map((item) => item.id)).toEqual([
      "clock",
      "today",
      "calendar",
      "chat",
      "map",
      "audio",
      "broadcast",
      "cortex",
      "crew",
      "ops",
      "memory",
      "architecture",
      "workspaces",
      "settings",
    ]);
    expect(dock.map((item) => item.label)).toEqual([
      "Core / Home",
      "Today",
      "Calendar",
      "Chat",
      "Map",
      "Music",
      "News / Media",
      "Cortex",
      "Crew",
      "Ops",
      "Memory",
      "Architecture",
      "Workspaces",
      "Controls",
    ]);
  });

  it("adds contextual utilities only when they have something to open", () => {
    expect(
      buildDock({ availability: NONE, active: "clock", variant: "tabs" })
        .map((item) => item.id),
    ).not.toContain("away_brief");
    expect(
      buildDock({ availability: NONE, active: "clock", variant: "tabs" })
        .map((item) => item.id),
    ).not.toContain("dial");

    const available = buildDock({
      availability: { ...NONE, away_brief: true, dial: true },
      active: "clock",
      variant: "tabs",
    });
    expect(available.slice(-2).map((item) => item.id)).toEqual([
      "away_brief",
      "dial",
    ]);
  });

  it("walks the complete full-screen tab set without invoking widget order", () => {
    const dock = buildDock({
      availability: ALL,
      active: "clock",
      variant: "tabs",
    });
    // The day surfaces sit directly after home (owner direction, 2026-08-08),
    // so walking right from the clock reaches Today first, then Calendar.
    expect(stepDock(dock, "clock", 1)).toBe("today");
    expect(stepDock(dock, "today", 1)).toBe("calendar");
    expect(stepDock(dock, "calendar", 1)).toBe("chat");
    expect(stepDock(dock, "chat", 1)).toBe("map");
    expect(stepDock(dock, "crew", -1)).toBe("cortex");
    expect(stepDock(dock, "ops", 1)).toBe("memory");
    expect(stepDock(dock, "settings", -1)).toBe("workspaces");
  });

  it("maps each visible launcher to its matching glyph", () => {
    expect(
      buildDock({ availability: ALL, active: "clock" }).map(({ id, icon }) => [
        id,
        icon,
      ]),
    ).toEqual([
      ["clock", "clock"],
      ["chat", "chat"],
      ["camera", "camera"],
      ["map", "map"],
      ["audio", "audio"],
    ]);
  });

  it("keeps the resting surface reachable when every optional source is unavailable", () => {
    const dock = buildDock({ availability: NONE, active: "clock" });
    expect(dock.filter((item) => item.enabled).map((item) => item.id)).toEqual([
      "clock",
    ]);
    expect(dock.find((item) => item.id === "clock")?.active).toBe(true);
  });

  it("disables unavailable launchers instead of hiding them", () => {
    const dock = buildDock({ availability: NONE, active: "clock" });
    for (const id of ["chat", "camera", "map", "audio"] as const) {
      expect(dock.find((item) => item.id === id)).toMatchObject({
        enabled: false,
        disabled_reason: "Not available right now.",
      });
    }
  });

  it("quotes a caller-supplied reason for a visible unavailable launcher", () => {
    const dock = buildDock({
      availability: NONE,
      active: "clock",
      reasons: { camera: "Camera permission has not been granted." },
    });
    expect(dock.find((item) => item.id === "camera")?.disabled_reason).toBe(
      "Camera permission has not been granted.",
    );
  });

  it("never marks a disabled launcher active", () => {
    const dock = buildDock({ availability: NONE, active: "map" });
    expect(dock.find((item) => item.id === "map")?.active).toBe(false);
    expect(dock.filter((item) => item.active)).toHaveLength(0);
  });

  it("marks exactly one visible launcher active when it is available", () => {
    const dock = buildDock({ availability: ALL, active: "camera" });
    expect(dock.filter((item) => item.active).map((item) => item.id)).toEqual([
      "camera",
    ]);
  });

  it("carries attention badges for visible launchers", () => {
    const dock = buildDock({
      availability: ALL,
      active: "clock",
      attention: { chat: 3 },
    });
    expect(dock.find((item) => item.id === "chat")?.badge).toBe(3);
    expect(dock.find((item) => item.id === "camera")?.badge).toBe(0);
  });

  it("clamps a negative badge to zero", () => {
    const dock = buildDock({
      availability: ALL,
      active: "clock",
      attention: { audio: -4 },
    });
    expect(dock.find((item) => item.id === "audio")?.badge).toBe(0);
  });
});

describe("dockAttentionTotal", () => {
  it("sums badges on the five visible launchers only", () => {
    const dock = buildDock({
      availability: ALL,
      active: "clock",
      attention: { chat: 2, audio: 1, crew: 99 },
    });
    expect(dockAttentionTotal(dock)).toBe(3);
  });

  it("is zero when nothing needs the owner", () => {
    expect(
      dockAttentionTotal(buildDock({ availability: ALL, active: "clock" })),
    ).toBe(0);
  });
});

describe("dockSurfaceFor", () => {
  it("maps every feature tab to its own full-screen destination", () => {
    expect([
      "clock",
      "chat",
      "camera",
      "map",
      "audio",
      "broadcast",
      "cortex",
      "crew",
    ].map((id) => dockSurfaceFor(id as never))).toEqual([
      "hub",
      "chat",
      "camera",
      "map",
      "audio",
      "news",
      "cortex",
      "crew",
    ]);
  });

  it("keeps overlays out of the full-screen tab contract", () => {
    expect(dockSurfaceFor("away_brief")).toBeNull();
    expect(dockSurfaceFor("dial")).toBeNull();
  });
});

describe("mini-widget commit isolation", () => {
  it("keeps miniature authorization request-specific", () => {
    expect(requestedMiniWidgetKinds("what time is it?")).toEqual([]);
    expect(requestedMiniWidgetKinds("open Chat")).toEqual([]);
    expect(requestedMiniWidgetKinds("open the chat widget and Spotify widget")).toEqual([
      "chat",
      "music",
    ]);
    expect(requestedMiniWidgetKinds("show me visual coverage")).toEqual(["coverage"]);
    expect(requestedMiniWidgetKinds("do not show the music widget")).toEqual([]);
  });

  it("requires a fresh one-shot coverage grant", () => {
    const gate = createMiniWidgetDemandGate();
    expect(claimMiniWidgetCommit(gate, 1_000, "hub")).toBeNull();

    authorizeMiniWidgetDemand(gate, 2_000, ["coverage"]);
    const token = claimMiniWidgetCommit(gate, 2_001, "hub");
    expect(token).not.toBeNull();
    // A bridge retry from the same owner turn cannot claim or remount it.
    expect(claimMiniWidgetCommit(gate, 2_002, "hub")).toBeNull();
  });

  it("rejects stale commits after a newer command, close, tab switch, or timeout", () => {
    const gate = createMiniWidgetDemandGate();
    authorizeMiniWidgetDemand(gate, 10_000, ["coverage"]);
    const first = claimMiniWidgetCommit(gate, 10_001, "map");
    expect(first).not.toBeNull();
    expect(miniWidgetCommitIsCurrent(gate, first!, 10_002, "map")).toBe(true);
    expect(miniWidgetCommitIsCurrent(gate, first!, 10_002, "crew")).toBe(false);

    authorizeMiniWidgetDemand(gate, 11_000, ["coverage"]);
    expect(miniWidgetCommitIsCurrent(gate, first!, 11_001, "map")).toBe(false);

    const second = claimMiniWidgetCommit(gate, 11_001, "map");
    expect(second).not.toBeNull();
    invalidateMiniWidgetWall(gate);
    expect(miniWidgetCommitIsCurrent(gate, second!, 11_002, "map")).toBe(false);

    authorizeMiniWidgetDemand(gate, 12_000, ["coverage"]);
    const timedOut = claimMiniWidgetCommit(gate, 12_001, "map");
    expect(timedOut).not.toBeNull();
    expect(miniWidgetCommitIsCurrent(gate, timedOut!, 41_002, "map")).toBe(false);
  });

  it("allows an intentional retarget and an explicit DEV preview only on its view", () => {
    const gate = createMiniWidgetDemandGate();
    authorizeMiniWidgetDemand(gate, 20_000, ["coverage"]);
    const claimed = claimMiniWidgetCommit(gate, 20_001, "hub");
    expect(claimed).not.toBeNull();
    const mapToken = retargetMiniWidgetCommit(claimed!, "map");
    expect(miniWidgetCommitIsCurrent(gate, mapToken, 20_002, "map")).toBe(true);
    expect(miniWidgetCommitIsCurrent(gate, mapToken, 20_002, "hub")).toBe(false);

    const preview = createMiniWidgetPreviewToken("news");
    expect(miniWidgetCommitIsCurrent(gate, preview, Number.MAX_SAFE_INTEGER, "news")).toBe(true);
    expect(miniWidgetCommitIsCurrent(gate, preview, Number.MAX_SAFE_INTEGER, "map")).toBe(false);
  });
});

describe("stepDock", () => {
  it("moves in Reel order while skipping disabled launchers", () => {
    const dock = buildDock({
      availability: { ...NONE, chat: true, map: true },
      active: "clock",
    });
    expect(stepDock(dock, "clock", 1)).toBe("chat");
    expect(stepDock(dock, "chat", 1)).toBe("map");
    expect(stepDock(dock, "map", 1)).toBe("clock");
  });

  it("wraps backwards through usable launchers only", () => {
    const dock = buildDock({
      availability: { ...NONE, camera: true, audio: true },
      active: "clock",
    });
    expect(stepDock(dock, "clock", -1)).toBe("audio");
    expect(stepDock(dock, "audio", -1)).toBe("camera");
  });

  it("stays on clock when no optional launcher is usable", () => {
    const dock = buildDock({ availability: NONE, active: "clock" });
    expect(stepDock(dock, "clock", 1)).toBe("clock");
    expect(stepDock(dock, "clock", -1)).toBe("clock");
  });

  it("recovers in the requested direction when the current launcher is unavailable", () => {
    const dock = buildDock({
      availability: { ...NONE, map: true },
      active: "clock",
    });
    expect(stepDock(dock, "audio", 1)).toBe("map");
    expect(stepDock(dock, "audio", -1)).toBe("map");
  });
});
