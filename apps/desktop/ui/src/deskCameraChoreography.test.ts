import { describe, expect, it } from "vitest";
import {
  DESK_CAMERA_TIMING,
  deskCameraFeedIsVisible,
  deskCameraOrbPhase,
  deskCameraPhaseOwnsNavigation,
  type DeskCameraPhase,
} from "./deskCameraChoreography";

const PHASES: DeskCameraPhase[] = [
  "idle",
  "preparing",
  "clearing",
  "preRevealGap",
  "revealing",
  "active",
  "concealing",
  "returnGap",
  "reassembling",
];

describe("desk-camera choreography", () => {
  it("keeps the feed out of both blank-grid holds and the orb rebuild", () => {
    expect(PHASES.filter(deskCameraFeedIsVisible)).toEqual(["revealing", "active"]);
  });

  it("never overlaps a visible camera with a visible orb", () => {
    for (const phase of PHASES) {
      if (deskCameraFeedIsVisible(phase)) {
        expect(deskCameraOrbPhase(phase)).toBe("hidden");
      }
    }
    expect(deskCameraOrbPhase("returnGap")).toBe("hidden");
    expect(deskCameraOrbPhase("reassembling")).toBe("reassembling");
  });

  it("locks measured Reel timing and retargetable exit phases", () => {
    expect(DESK_CAMERA_TIMING).toEqual({
      clearing: 420,
      preRevealGap: 500,
      revealing: 760,
      concealing: 420,
      returnGap: 200,
      reassembling: 820,
    });
    expect(PHASES.filter(deskCameraPhaseOwnsNavigation)).toEqual([
      "revealing",
      "active",
      "concealing",
      "returnGap",
    ]);
  });
});
