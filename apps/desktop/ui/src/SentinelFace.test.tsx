import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import SentinelFace from "./SentinelFace";
import type { MissionControlSnapshot, EeveeVisualState } from "./types";

function snapshotWith(
  overrides: Record<string, unknown>,
): MissionControlSnapshot {
  return {
    runtime_status: "ready",
    kernel_status: "ready",
    event_system_status: "ready",
    pending_approvals: [],
    narration: [],
    ...overrides,
  } as unknown as MissionControlSnapshot;
}

function render(props: {
  snapshot?: MissionControlSnapshot | null;
  state?: EeveeVisualState;
  connected?: boolean;
  recording?: boolean;
  face?: "sleep" | "awake";
  onWake?: () => void;
  showOrb?: boolean;
}): string {
  return renderToStaticMarkup(
    createElement(SentinelFace, {
      snapshot: props.snapshot ?? null,
      state: props.state ?? "idle",
      connected: props.connected ?? false,
      recording: props.recording ?? false,
      nowMs: new Date(2026, 6, 27, 1, 10).getTime(),
      face: props.face ?? "sleep",
      onWake: props.onWake,
      showOrb: props.showOrb,
    }),
  );
}

describe("SentinelFace sleep screen", () => {
  it("renders only the point sphere, clock, date, and page indicator", () => {
    const markup = render({ snapshot: snapshotWith({}), connected: true });

    expect(markup).toContain("face-sleep");
    expect(markup).toContain("mode-idle");
    expect(markup).toContain(">EEVEE</span>");
    expect(markup).not.toContain(">Eevee</span>");
    expect(markup).toContain(">01<");
    expect(markup).toContain(">10</p>");
    expect(markup).toContain("MONDAY 27 JULY");
    expect(markup).toContain("sleep-sphere-canvas");
    expect(markup).toContain("sentinel-page-indicator");
    expect(markup).not.toContain("eevee-ring-circle");
    expect(markup).not.toContain("sentinel-grid");
    expect(markup).not.toContain("sentinel-notch");
    expect(markup).not.toContain("sentinel-fieldtick");
    expect(markup).not.toContain("sentinel-constellation");
    expect(markup).not.toContain("sentinel-tags");
    expect(markup).not.toContain("sentinel-frame");
    expect(markup).not.toContain("NO RUNTIME CONNECTION");
  });

  it("keeps the sleep mark local when the App owns the awake ring", () => {
    const markup = render({
      snapshot: snapshotWith({}),
      connected: true,
      showOrb: false,
    });

    expect(markup).toContain("sentinel-sleep-orb");
    expect(markup).toContain("sleep-sphere-canvas");
    expect(markup).not.toContain("eevee-ring-circle");
    expect(markup).toContain("sentinel-clock");
  });

  it("does not expose runtime tags on either minimal face", () => {
    const live = render({
      snapshot: snapshotWith({ snapshot_revision: 412 }),
      connected: true,
      face: "awake",
    });
    expect(live).not.toContain("sentinel-tags");
    expect(live).not.toContain("[ mic:off ]");
    expect(live).not.toContain("[ rev 412 ]");

    const dark = render({ snapshot: null, connected: false, face: "awake" });
    expect(dark).not.toContain("[ link:down ]");
    expect(dark).not.toContain("[ rev \u2014 ]");
  });

  it("renders the whole face as a wake button when a handler exists", () => {
    const markup = render({
      snapshot: snapshotWith({}),
      connected: true,
      onWake: () => undefined,
    });

    expect(markup).toContain('class="sentinel-wake"');
    expect(markup).toContain('aria-label="Wake Eevee"');
  });

  it("keeps bridge failure out of the visual canvas", () => {
    const markup = render({ snapshot: null, connected: false });

    expect(markup).toContain("mode-offline");
    expect(markup).not.toContain("NO RUNTIME CONNECTION");
    expect(markup).toContain("Eevee is asleep.");
  });
});

describe("SentinelFace awake face", () => {
  it("shows only the luminous ring, grid, and notch while listening", () => {
    const markup = render({
      snapshot: snapshotWith({}),
      connected: true,
      recording: true,
      face: "awake",
    });

    expect(markup).toContain("face-awake");
    expect(markup).toContain("mode-active");
    expect(markup).toContain("sentinel-grid");
    expect(markup).toContain("sentinel-notch");
    expect(markup).toContain("eevee-ring-circle");
    expect(markup).not.toContain("sentinel-tags");
    expect(markup).not.toContain("[ listening ]");
    expect(markup).not.toContain("[ mic:live ]");
    expect(markup).toContain("Eevee status: LISTENING");
    expect(markup).not.toContain("sentinel-clock");
    expect(markup).not.toContain("sleep-sphere-canvas");
    expect(markup).not.toContain("sentinel-wake");
  });

  it("keeps approval state in semantics without adding an orb badge", () => {
    const markup = render({
      snapshot: snapshotWith({ pending_approvals: [{ id: "approval-1" }] }),
      state: "awaiting_approval",
      connected: true,
      face: "awake",
    });

    expect(markup).toContain("mode-attention");
    expect(markup).not.toContain("sentinel-attention");
    expect(markup).not.toContain("[ needs you ]");
  });
});
