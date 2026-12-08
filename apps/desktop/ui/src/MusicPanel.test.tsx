import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import MusicPanel from "./MusicPanel";
import { buildDock } from "./hudDockModel";

/*
 * The dock arm is the thing these guard. The engine underneath
 * (`eevee_runtime::media`) has its own tests; what had never been tested — and
 * so, by this codebase's own rule, did not exist — was anything that let the
 * owner reach it. He reported both halves of that: "I can't click on the map
 * icon or the music icon."
 */

const renderPanel = (invoke: (action: string) => Promise<unknown>): string =>
  renderToStaticMarkup(
    createElement(MusicPanel, {
      invoke: invoke as never,
    }),
  );

describe("MusicPanel", () => {
  it("renders its transport without a Tauri bridge instead of crashing the view", () => {
    const markup = renderPanel(async () => ({ refused: true, code: "no_bridge", message: "x" }));
    expect(markup).toContain("AUDIO // TRANSPORT");
    expect(markup).toContain("Playback");
  });

  it("shows an em dash rather than a fabricated track before the player answers", () => {
    const markup = renderPanel(async () => ({}));
    // Server render is the pre-answer frame: no track is known yet, and the
    // panel must not fill that space with a guess.
    expect(markup).toContain("—");
    expect(markup).toContain("Nothing has been asked of the music yet.");
  });
});

describe("the dock offers what it can actually open", () => {
  it("exposes the exact five Reel launchers, including real chat and camera routes", () => {
    const items = buildDock({
      availability: {
        today: false,
        calendar: false,
        chat: true,
        camera: true,
        broadcast: false,
        map: true,
        away_brief: false,
        crew: false,
        ops: false,
        memory: false,
        settings: false,
        dial: false,
        audio: true,
      },
      active: "clock",
    });
    expect(items.map((item) => item.id)).toEqual([
      "clock",
      "chat",
      "camera",
      "map",
      "audio",
    ]);
    expect(items.find((item) => item.id === "chat")?.enabled).toBe(true);
    expect(items.find((item) => item.id === "camera")?.enabled).toBe(true);
  });

  it("offers the map, whose resting state is the globe", () => {
    // This was `map: mapPlace !== null`, which left the icon permanently dead
    // because the only thing that could set `mapPlace` was a route that does
    // not go through the dock.
    const items = buildDock({
      availability: {
        today: false,
        calendar: false,
        chat: true,
        camera: true,
        broadcast: false,
        map: true,
        away_brief: false,
        crew: false,
        ops: false,
        memory: false,
        settings: false,
        dial: false,
        audio: true,
      },
      active: "clock",
    });
    const map = items.find((item) => item.id === "map");
    expect(map?.enabled).toBe(true);
    expect(map?.disabled_reason).toBeNull();
  });

  it("offers audio now that there is a widget behind it", () => {
    const items = buildDock({
      availability: {
        today: false,
        calendar: false,
        chat: true,
        camera: true,
        broadcast: false,
        map: true,
        away_brief: false,
        crew: false,
        ops: false,
        memory: false,
        settings: false,
        dial: false,
        audio: true,
      },
      active: "clock",
    });
    const audio = items.find((item) => item.id === "audio");
    expect(audio?.enabled).toBe(true);
  });

  it("keeps a visible launcher disabled when its route is unavailable", () => {
    const items = buildDock({
      availability: {
        today: false,
        calendar: false,
        chat: true,
        camera: false,
        broadcast: false,
        map: true,
        away_brief: false,
        crew: false,
        ops: false,
        memory: false,
        settings: false,
        dial: false,
        audio: true,
      },
      active: "clock",
      reasons: { camera: "Camera permission has not been granted." },
    });
    const camera = items.find((item) => item.id === "camera");
    expect(camera?.enabled).toBe(false);
    expect(camera?.disabled_reason).toBe(
      "Camera permission has not been granted.",
    );
  });
});
