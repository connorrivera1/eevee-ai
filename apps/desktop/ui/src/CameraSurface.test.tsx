import { createRef } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import type { AmbientHudSnapshot } from "./ambientHud";
import CameraSurface from "./CameraSurface";

const ambientFixture: AmbientHudSnapshot = {
  revision: 1,
  generated_at_unix_ms: 1_753_500_000_000,
  trust: "untrusted_external",
  market: {
    status: { state: "live" },
    instruments: [
      {
        instrument_id: "sp500",
        label: "S&P 500",
        source: "Fixture wire",
        currency: "USD",
        price: 6123.5,
        previous_close: 6100,
        change_percent: 1.24,
        series: [6100, 6123.5],
        series_start_unix_ms: 1_753_499_000_000,
        series_end_unix_ms: 1_753_500_000_000,
        fetched_at_unix_ms: 1_753_500_000_000,
      },
    ],
  },
  news: {
    status: { state: "live" },
    items: [
      {
        story_id: "fixture-story",
        title: "Grid storage pilot clears review",
        summary: "Fixture summary",
        source: "Fixture Newswire",
        published_at_unix_ms: 1_753_499_000_000,
        fetched_at_unix_ms: 1_753_500_000_000,
      },
    ],
  },
  media: {
    stream_url: "https://fixture.invalid/live.m3u8",
    stream_label: "Fixture feed",
    source: "Fixture broadcast",
  },
};

function renderCamera(
  props: Partial<Parameters<typeof CameraSurface>[0]> = {},
): string {
  return renderToStaticMarkup(
    <CameraSurface
      active
      mode="desk"
      state="on"
      videoRef={createRef<HTMLVideoElement>()}
      overlayRef={createRef<HTMLCanvasElement>()}
      error={null}
      ambient={ambientFixture}
      onRetry={() => undefined}
      {...props}
    />,
  );
}

describe("CameraSurface", () => {
  it("keeps the desk camera full-bleed without gesture-only overlays", () => {
    const markup = renderCamera();

    expect(markup).toContain('aria-label="Desk camera"');
    expect(markup).toContain("mode-desk is-active");
    expect(markup).toContain("camera-surface-video");
    expect(markup).toMatch(/<video[^>]*\bmuted=""/i);
    expect(markup).toMatch(/<video[^>]*\bplaysinline=""/i);
    expect(markup).not.toContain("camera-surface-overlay");
    expect(markup).not.toContain("camera-market-status");
    expect(markup).not.toContain("camera-data-video");
    expect(markup).not.toContain("camera-chart");
    expect(markup).not.toContain("camera-headlines");
  });

  it("adds only the measured status, video, headlines, and chart panels in gesture mode", () => {
    const markup = renderCamera({ mode: "gesture" });

    expect(markup).toContain('aria-label="Gesture camera"');
    expect(markup).toContain("camera-surface-overlay");
    expect(markup).toContain('aria-label="Market data status"');
    expect(markup).toContain("Market data available");
    expect(markup).toContain('aria-label="Live data video"');
    expect(markup).toContain("camera-data-video-media");
    expect(markup).toContain("https://fixture.invalid/live.m3u8");
    expect(markup).toContain("S&amp;P 500");
    expect(markup).toContain('aria-label="Today headlines"');
    expect(markup).toContain("Grid storage pilot clears review");
    expect(markup).toContain('aria-label="Market chart"');
    expect(markup).toContain("camera-chart-line");
    expect(markup).toContain("<polyline");
    expect(markup).not.toContain("camera-reticle");
    expect(markup).not.toContain("camera-surface-connected");
    expect(markup).not.toContain('aria-label="Market ticker"');
  });

  it("keeps the measured status and chart plates truthful when market data is missing", () => {
    const markup = renderCamera({
      mode: "gesture",
      ambient: {
        ...ambientFixture,
        market: {
          status: { state: "offline", reason: "fixture offline" },
          instruments: [],
        },
      },
    });

    expect(markup).toContain('aria-label="Market data status"');
    expect(markup).toContain("Market data unavailable.");
    expect(markup).toContain('aria-label="Market chart"');
    expect(markup).not.toContain("camera-chart-line");
  });

  it("exposes a truthful camera error and a retry action", () => {
    const markup = renderCamera({
      state: "error",
      error: "Camera permission was denied.",
    });

    expect(markup).toContain('role="alert"');
    expect(markup).toContain("CAMERA // UNAVAILABLE");
    expect(markup).toContain("Camera permission was denied.");
    expect(markup).toContain("[ retry ]");
    expect(markup).not.toContain("[ &gt; exit ]");
  });

  it("marks the measured desk-camera conceal phase without keeping the feed active", () => {
    const markup = renderCamera({ active: false, concealing: true });

    expect(markup).toContain("mode-desk is-concealing");
    expect(markup).not.toContain("is-active");
    expect(markup).toContain('aria-hidden="true"');
  });

  it("does not offer retry while a permission request is still pending", () => {
    const markup = renderCamera({ state: "starting" });

    expect(markup).toContain('role="status"');
    expect(markup).toContain("CAMERA // STARTING");
    expect(markup).toContain("Waiting for local camera permission…");
    expect(markup).not.toContain("[ retry ]");
  });

  it("shows a flag rather than his face when gestures drive another surface", () => {
    // The owner, 2026-08-07, after using the corner preview this replaced:
    // "I don't actually want to see myself, I just want to see a little nudge
    // saying 'Camera ON' when activated so then I can use the gestures."
    const markup = renderCamera({ mode: "gesture", pictureInPicture: true });

    expect(markup).toContain("camera-gesture-flag");
    expect(markup).toContain("CAMERA ON");
    // The camera view's own furniture has no business over the cortex.
    expect(markup).not.toContain("camera-market-status");
    expect(markup).not.toContain("camera-headlines");
    expect(markup).not.toContain("camera-chart");
    // But the video element STAYS. `HandTracker` reads frames off this exact
    // element, so removing it — or hiding it in a way that lets the engine
    // stop decoding — is indistinguishable from the tracker being broken.
    // It is shrunk to a transparent pixel in CSS instead.
    expect(markup).toContain("camera-surface-video");
    expect(markup).toContain("camera-surface-overlay");
  });

  it("keeps the full gesture surface when the camera IS the view", () => {
    const markup = renderCamera({ mode: "gesture", pictureInPicture: false });

    expect(markup).not.toContain("camera-gesture-flag");
    expect(markup).toContain("camera-headlines");
  });
});
