import { describe, expect, it } from "vitest";
import {
  NEWS_HUD_MOTION,
  REEL_WIDGET_MOTION,
  surfaceEnteringRetentionMs,
} from "./reelMotionContract";

describe("Reel motion contract", () => {
  it("opens Spotify before Chat", () => {
    expect(REEL_WIDGET_MOTION.musicEnterDelayMs).toBe(0);
    expect(REEL_WIDGET_MOTION.chatEnterDelayMs).toBe(500);
    expect(REEL_WIDGET_MOTION.chatEnterDelayMs).toBeGreaterThan(
      REEL_WIDGET_MOTION.musicEnterDelayMs,
    );
  });

  it("retains the News entrance through the delayed footage reveal", () => {
    expect(NEWS_HUD_MOTION.videoDelayMs).toBe(1_550);
    expect(surfaceEnteringRetentionMs("assembly", "news")).toBeGreaterThan(
      NEWS_HUD_MOTION.videoDelayMs,
    );
    expect(surfaceEnteringRetentionMs("assembly", "map")).toBe(
      NEWS_HUD_MOTION.assemblyTransitMs,
    );
  });
});
