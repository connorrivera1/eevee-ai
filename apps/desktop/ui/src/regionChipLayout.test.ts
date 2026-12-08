import { describe, expect, it } from "vitest";
import {
  CHIP_HEIGHT,
  CHIP_WIDTH,
  layoutRegionChips,
} from "./regionChipLayout";
import type { CortexRegionProjection } from "./cortexScene";

const VIEWPORT = { width: 1440, height: 900 };

function projection(
  id: string,
  x: number,
  y: number,
  facing = 1,
  depth = 5,
): CortexRegionProjection {
  return { id, x, y, facing, depth };
}

function overlaps(
  left: { left: number; top: number },
  right: { left: number; top: number },
): boolean {
  const horizontal =
    left.left < right.left + CHIP_WIDTH && right.left < left.left + CHIP_WIDTH;
  const vertical =
    left.top < right.top + CHIP_HEIGHT && right.top < left.top + CHIP_HEIGHT;
  return horizontal && vertical;
}

describe("layoutRegionChips", () => {
  it("returns nothing before the scene has projected anything", () => {
    expect(layoutRegionChips([], VIEWPORT)).toEqual([]);
  });

  it("hangs chips away from the centre of mass", () => {
    const [leftChip, rightChip] = layoutRegionChips(
      [projection("a", 400, 400), projection("b", 860, 400)],
      VIEWPORT,
    );

    expect(leftChip.side).toBe("left");
    expect(leftChip.left + CHIP_WIDTH).toBeLessThan(400);
    expect(rightChip.side).toBe("right");
    expect(rightChip.left).toBeGreaterThan(860);
  });

  it("separates a stack of coincident anchors so every label stays readable", () => {
    const placements = layoutRegionChips(
      Array.from({ length: 6 }, (_, index) =>
        projection(`r${index}`, 300, 450),
      ),
      VIEWPORT,
    );

    for (let a = 0; a < placements.length; a += 1) {
      for (let b = a + 1; b < placements.length; b += 1) {
        expect(overlaps(placements[a], placements[b]), `${a}/${b}`).toBe(false);
      }
    }
  });

  it("keeps every chip inside the frame, clear of the roster gutter", () => {
    const placements = layoutRegionChips(
      [
        projection("far-left", -600, 40),
        projection("far-right", 3000, 4000),
        projection("centre", 720, 450),
      ],
      VIEWPORT,
    );

    for (const chip of placements) {
      expect(chip.left, chip.id).toBeGreaterThanOrEqual(0);
      expect(chip.left + CHIP_WIDTH, chip.id).toBeLessThanOrEqual(
        VIEWPORT.width - 266,
      );
      expect(chip.top, chip.id).toBeGreaterThanOrEqual(0);
      expect(chip.top + CHIP_HEIGHT, chip.id).toBeLessThanOrEqual(VIEWPORT.height);
    }
  });

  it("uses the full width once the roster is hidden", () => {
    const narrow = { width: 900, height: 700 };
    const [chip] = layoutRegionChips([projection("a", 3000, 350)], narrow);

    expect(chip.left + CHIP_WIDTH).toBeLessThanOrEqual(narrow.width);
    expect(chip.left + CHIP_WIDTH).toBeGreaterThan(narrow.width - 266);
  });

  it("keeps chips out of the top-left readout block", () => {
    const placements = layoutRegionChips(
      [projection("a", 120, 40), projection("b", 140, 70)],
      VIEWPORT,
    );

    for (const chip of placements) {
      expect(chip.top, chip.id).toBeGreaterThanOrEqual(182);
    }
  });

  it("fades a chip whose region is buried behind the mass", () => {
    const [front, back] = layoutRegionChips(
      [projection("front", 600, 300, 1), projection("back", 900, 500, 0.15)],
      VIEWPORT,
    );

    expect(front.opacity).toBeGreaterThan(back.opacity);
    expect(back.opacity).toBeGreaterThan(0);
  });
});
