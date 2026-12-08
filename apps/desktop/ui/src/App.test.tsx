import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import App from "./App";
import {
  authorizeMiniWidgetDemand,
  claimMiniWidgetCommit,
  consumeMiniWidgetDemand,
  createMiniWidgetDemandGate,
  invalidateMiniWidgetWall,
  miniWidgetCommitIsCurrent,
  requestedMiniWidgetKinds,
} from "./hudDockModel";
import { isRecommendationRefreshRevisionConflict } from "./recommendationModel";

describe("App initial presentation", () => {
  it("boots to the minimal awake Reel face", () => {
    const markup = renderToStaticMarkup(createElement(App));

    expect(markup).toContain('class="eevee-shell"');
    expect(markup).toContain("sentinel-face face-awake mode-offline");
    expect(markup).toContain(">EEVEE</span>");
    expect(markup).toContain("eevee-ring-circle");
    expect(markup).toContain("sentinel-grid");
    expect(markup).toContain("persistent-frame-notch");
    expect(markup).toContain("frame-ticks");
    expect(markup).toContain("hud-dock");
    // Fourteen persistent full-screen features: the original seven, the day
    // surfaces, the three control rooms, and the registered Architecture and
    // capability-workspace surfaces.
    // Camera stays voice-raised rather than occupying a tab (2026-08-06).
    expect((markup.match(/class="hud-dock-item/g) ?? []).length).toBe(14);
    expect(markup).toContain('aria-label="Eevee feature tabs"');
    for (const label of [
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
    ]) {
      expect(markup).toContain(`aria-label="${label}"`);
    }
    expect(markup).not.toContain('aria-label="Camera"');
    expect(markup).not.toContain("sentinel-clock");
    expect(markup).not.toContain("sleep-sphere-canvas");
    expect(markup).not.toContain("NO RUNTIME CONNECTION");
    expect(markup).not.toContain("status-alert");
    expect(markup).not.toContain("frame-side-ticks");
    expect(markup).not.toContain("persistent-frame-corners");
    expect(markup).not.toContain("jarvis-hud");
    expect(markup).not.toContain('class="cortex-root"');
    expect(markup).not.toContain('class="cortex-hud"');
    expect(markup).not.toContain("hud-transcript");
    expect(markup).not.toContain('id="eevee-intel-drawer"');
    expect(markup).not.toContain("Briefing view");
    expect(markup).not.toContain('class="top-chrome"');
    expect(markup).not.toContain('class="briefing-surface"');
    expect(markup).not.toContain('class="send-button"');
    expect(markup).not.toContain("Project briefing</button>");
    expect(markup).not.toContain('class="chat-surface');
    expect(markup).not.toContain('class="crew-surface');
    expect(markup).not.toContain('aria-label="Pinned panels"');
    expect(markup).not.toContain('aria-label="Chat widget"');
    expect(markup).not.toContain('aria-label="Spotify widget"');
  });

  it("keeps the desk camera out of manual controls while preserving the presentation route", async () => {
    const source = await import("./App?raw").then(
      (module) => module.default as string,
    );

    // The DESK camera is raised by Eevee's show_camera presentation action. It
    // is not a permanent tab or a System-drawer control.
    expect(source).not.toContain("onClick={toggleGestures}");
    expect(source).not.toContain("Turn gesture controls on");
    expect(source).not.toContain("Turn gesture controls off");

    expect(source).toContain('showCamera: (mode: "desk" | "gesture") =>');
    expect(source).toContain("surfaceActionsRef.current.camera(mode)");
    expect(source).toContain("camera: (mode: CameraMode) => startCamera(mode)");
  });

  it("gives G back to hand tracking, over whatever surface he is on", async () => {
    // This assertion used to be its own inverse — `not.toContain('case "g":')`
    // — on the reasoning that the camera is a surface Eevee raises rather than
    // a keyboard control. That is true of the desk camera and wrong about
    // gesture mode, which is an input device: he pinches to turn the cortex,
    // and the cortex is what he is looking at while he does it. The owner,
    // 2026-08-07: "I really want it back because it was very fun to play with."
    //
    // Three things had to come back together, so all three are pinned. Any one
    // of them missing leaves a shortcut that appears to do nothing.
    const source = await import("./App?raw").then(
      (module) => module.default as string,
    );

    // 1. The key itself, wired to gesture mode rather than the desk camera.
    expect(source).toContain('case "g":');
    expect(source).toContain('case "G":');
    expect(source).toContain('void startCamera("gesture")');

    // 2. The overlay canvas must mount off the camera VIEW, or `startCamera`
    //    throws "Gesture overlay is unavailable" before the tracker starts.
    expect(source).toContain('const cameraSurfaceActive = cameraMode === "gesture"');

    // 3. Leaving (or never being on) the camera view must not tear the tracker
    //    down under him.
    expect(source).toContain('cameraModeRef.current !== "gesture"');

    // And the pinch still has to reach the scene it is meant to turn.
    expect(source).toContain("onRotate: (theta, phi) => scene.current?.rotateBy(theta, phi)");
    expect(source).toContain("onZoom: (factor) => scene.current?.zoomBy(factor)");
  });

  it("retries startup recommendation refresh only for a changed snapshot revision", () => {
    expect(
      isRecommendationRefreshRevisionConflict(
        new Error(
          "Recommendation state changed: expected snapshot revision 3, current revision is 4",
        ),
      ),
    ).toBe(true);
    expect(
      isRecommendationRefreshRevisionConflict(
        new Error("Project-health recommendation evaluation did not complete"),
      ),
    ).toBe(false);
  });
});

describe("mini-widget owner-demand gate", () => {
  it("rejects launch and reconnect opens without a fresh owner request", () => {
    const gate = createMiniWidgetDemandGate();
    expect(consumeMiniWidgetDemand(gate, "chat", true, 1_000)).toBe(false);
    // A replay after reconnect sees the same clean, ungranted gate.
    expect(consumeMiniWidgetDemand(gate, "chat", true, 2_000)).toBe(false);
    expect(consumeMiniWidgetDemand(gate, "music", true, 2_000)).toBe(false);
    expect(consumeMiniWidgetDemand(gate, "coverage", true, 2_000)).toBe(false);
  });

  it("permits only explicitly requested mini-widgets once", () => {
    const gate = createMiniWidgetDemandGate();
    authorizeMiniWidgetDemand(gate, 10_000, ["chat", "music"]);

    expect(consumeMiniWidgetDemand(gate, "chat", true, 10_001)).toBe(true);
    expect(consumeMiniWidgetDemand(gate, "chat", true, 10_002)).toBe(false);
    expect(consumeMiniWidgetDemand(gate, "music", true, 10_003)).toBe(true);
    expect(consumeMiniWidgetDemand(gate, "music", true, 10_004)).toBe(false);
    expect(consumeMiniWidgetDemand(gate, "coverage", true, 10_005)).toBe(false);
  });

  it("derives mini-widget grants from the owner's exact request", () => {
    expect(requestedMiniWidgetKinds("what time is it?")).toEqual([]);
    expect(
      requestedMiniWidgetKinds("open the chat widget and also the Spotify widget"),
    ).toEqual(["chat", "music"]);
    expect(requestedMiniWidgetKinds("show me visual coverage of the storm")).toEqual([
      "coverage",
    ]);
    expect(requestedMiniWidgetKinds("open Chat")).toEqual([]);
    expect(requestedMiniWidgetKinds("open the chat widget and close the music widget")).toEqual([
      "chat",
    ]);
    expect(requestedMiniWidgetKinds("please don't open the chat widget")).toEqual([]);
  });

  it("always permits closing, even without or after an expired grant", () => {
    const gate = createMiniWidgetDemandGate();
    expect(consumeMiniWidgetDemand(gate, "chat", false, 1)).toBe(true);
    authorizeMiniWidgetDemand(gate, 1_000, ["music"]);
    expect(consumeMiniWidgetDemand(gate, "music", true, 100_001)).toBe(false);
    expect(consumeMiniWidgetDemand(gate, "music", false, 100_001)).toBe(true);
    expect(consumeMiniWidgetDemand(gate, "coverage", false, 100_001)).toBe(true);
  });

  it("gives open_article or show_more_coverage one commit, never a retry", () => {
    const gate = createMiniWidgetDemandGate();
    authorizeMiniWidgetDemand(gate, 1_000, ["coverage"]);
    const firstRequest = claimMiniWidgetCommit(gate, 1_001, "news");
    expect(firstRequest).not.toBeNull();
    // The native bridge can replay either action after its timeout. The same
    // owner turn has already spent its coverage grant, so it cannot remount.
    expect(claimMiniWidgetCommit(gate, 1_002, "news")).toBeNull();
  });

  it("makes an in-flight wall stale as soon as a full-screen tab is selected", () => {
    const gate = createMiniWidgetDemandGate();
    authorizeMiniWidgetDemand(gate, 2_000, ["coverage"]);
    const pending = claimMiniWidgetCommit(gate, 2_001, "map");
    expect(pending).not.toBeNull();

    invalidateMiniWidgetWall(gate);
    expect(miniWidgetCommitIsCurrent(gate, pending!, 2_002, "map")).toBe(false);
    expect(claimMiniWidgetCommit(gate, 2_003, "crew")).toBeNull();
  });
});
