import { describe, expect, it } from "vitest";
import type { NormalizedLandmark } from "@mediapipe/tasks-vision";
import { HandTracker, classifyGesture } from "./handTracker";

function hand(x: number, pinched: boolean): NormalizedLandmark[] {
  const landmarks = Array.from({ length: 21 }, () => ({ x, y: 0.5, z: 0, visibility: 1 }));
  landmarks[0] = { x, y: 0.8, z: 0, visibility: 1 };
  landmarks[9] = { x, y: 0.4, z: 0, visibility: 1 };
  landmarks[4] = { x: x - 0.03, y: 0.3, z: 0, visibility: 1 };
  landmarks[8] = { x: x + (pinched ? 0.03 : 0.2), y: 0.3, z: 0, visibility: 1 };
  return landmarks;
}

function processor(callbacks: ConstructorParameters<typeof HandTracker>[2]) {
  const tracker = new HandTracker(
    {} as HTMLVideoElement,
    {} as HTMLCanvasElement,
    callbacks,
  );
  return (tracker as unknown as {
    processHands(landmarks: NormalizedLandmark[][], labels: string[]): void;
  }).processHands.bind(tracker);
}

describe("classifyGesture", () => {
  it("turns the orb only for one deliberate pinch", () => {
    expect(classifyGesture(1, 0)).toBe("idle");
    expect(classifyGesture(1, 1)).toBe("spin");
  });

  it("reserves two deliberate pinches for zoom", () => {
    expect(classifyGesture(2, 2)).toBe("zoom");
  });

  it("uses a single deliberate pinch even when a second hand is visible", () => {
    expect(classifyGesture(0, 0)).toBe("idle");
    expect(classifyGesture(2, 0)).toBe("idle");
    expect(classifyGesture(2, 1)).toBe("spin");
  });

  it("does not rotate when one unpinched hand moves", () => {
    const rotations: Array<[number, number]> = [];
    const processHands = processor({
      onRotate: (theta, phi) => rotations.push([theta, phi]),
      onZoom: () => undefined,
      onStatus: () => undefined,
    });

    processHands([hand(0.35, false)], ["Right"]);
    processHands([hand(0.5, false)], ["Right"]);

    expect(rotations).toHaveLength(0);
  });

  it("emits rotation when one pinched hand moves", () => {
    const rotations: Array<[number, number]> = [];
    const processHands = processor({
      onRotate: (theta, phi) => rotations.push([theta, phi]),
      onZoom: () => undefined,
      onStatus: () => undefined,
    });

    processHands([hand(0.35, true)], ["Right"]);
    processHands([hand(0.5, true)], ["Right"]);

    expect(rotations).toHaveLength(1);
    expect(Math.abs(rotations[0][0])).toBeGreaterThan(0.1);
  });

  it("keeps two-hand pinch spread mapped to zoom", () => {
    const zoomFactors: number[] = [];
    const processHands = processor({
      onRotate: () => undefined,
      onZoom: (factor) => zoomFactors.push(factor),
      onStatus: () => undefined,
    });

    processHands([hand(0.35, true), hand(0.65, true)], ["Right", "Left"]);
    processHands([hand(0.25, true), hand(0.75, true)], ["Right", "Left"]);

    expect(zoomFactors).toHaveLength(1);
    expect(zoomFactors[0]).toBeLessThan(1);
  });
});
