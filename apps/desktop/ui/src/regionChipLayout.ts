// NOT WIRED. Nothing imports this module outside its own test.
//
// The cortex region chips it lays out are not rendered by the current HUD.
// Kept because the two-step placement it works out — hang outward from the
// mass, then separate vertically — is the answer to a real problem and would
// have to be re-derived; noted because a tested layout function reads like a
// layout that happens.

import type { CortexRegionProjection } from "./cortexScene";

/**
 * Places the twelve region chips around the cortex.
 *
 * Projected anchors bunch up whenever the camera turns, so a chip's screen
 * position is resolved in two steps: hang it outward from the mass on the side
 * it already sits, then separate the column vertically. A reading you cannot
 * read is not a reading.
 */

export const CHIP_WIDTH = 176;
export const CHIP_HEIGHT = 30;
const EDGE_MARGIN = 14;
const CHIP_GAP = 5;
const TOP_LIMIT = 62;
/** Room kept clear at the bottom for the command dock, alerts and ticker. */
const BOTTOM_LIMIT = 196;
/** The readout block in the top-left corner, which chips must not cover. */
const READOUT_WIDTH = 196;
const READOUT_HEIGHT = 182;
/** Room kept clear on the right for the roster, at widths that show it. */
const ROSTER_GUTTER = 266;
const ROSTER_BREAKPOINT = 1180;

export interface ChipPlacement {
  id: string;
  left: number;
  top: number;
  opacity: number;
  side: "left" | "right";
}

export interface ChipViewport {
  width: number;
  height: number;
}

function clamp(value: number, low: number, high: number): number {
  return Math.min(Math.max(value, low), Math.max(low, high));
}

/** Separates one column of chips so none of them overlap. */
function separateColumn(column: ChipPlacement[], top: number, bottom: number) {
  column.sort((left, right) => left.top - right.top);
  let cursor = top;
  for (const chip of column) {
    chip.top = Math.max(chip.top, cursor);
    cursor = chip.top + CHIP_HEIGHT + CHIP_GAP;
  }
  // The forward sweep can push the tail past the bottom; walk back to recover.
  let limit = bottom - CHIP_HEIGHT;
  for (let index = column.length - 1; index >= 0; index -= 1) {
    column[index].top = Math.min(column[index].top, limit);
    limit = column[index].top - CHIP_HEIGHT - CHIP_GAP;
  }
  for (const chip of column) chip.top = Math.max(chip.top, top);
}

export function layoutRegionChips(
  projections: readonly CortexRegionProjection[],
  viewport: ChipViewport,
): ChipPlacement[] {
  if (projections.length === 0) return [];
  const rosterVisible = viewport.width > ROSTER_BREAKPOINT;
  const leftLimit = EDGE_MARGIN;
  const rightLimit =
    viewport.width - EDGE_MARGIN - (rosterVisible ? ROSTER_GUTTER : 0);
  const bottom = Math.max(TOP_LIMIT + CHIP_HEIGHT, viewport.height - BOTTOM_LIMIT);
  const midline = viewport.width * 0.5;

  const placements: ChipPlacement[] = projections.map((projection) => {
    // Hang the chip away from the centre of mass, not across it.
    const side: "left" | "right" = projection.x < midline ? "left" : "right";
    const desiredLeft =
      side === "left"
        ? projection.x - CHIP_WIDTH - EDGE_MARGIN
        : projection.x + EDGE_MARGIN;
    const left = clamp(
      desiredLeft,
      leftLimit,
      Math.max(leftLimit, rightLimit - CHIP_WIDTH),
    );
    // The live readout owns the top-left corner; chips start below it there.
    const columnTop = left < READOUT_WIDTH ? READOUT_HEIGHT : TOP_LIMIT;
    return {
      id: projection.id,
      left,
      top: clamp(projection.y - CHIP_HEIGHT / 2, columnTop, bottom - CHIP_HEIGHT),
      opacity: 0.3 + clamp(projection.facing, 0, 1) * 0.7,
      side,
    };
  });

  const leftColumn = placements.filter((chip) => chip.side === "left");
  separateColumn(
    leftColumn,
    leftColumn.some((chip) => chip.left < READOUT_WIDTH)
      ? READOUT_HEIGHT
      : TOP_LIMIT,
    bottom,
  );
  separateColumn(
    placements.filter((chip) => chip.side === "right"),
    TOP_LIMIT,
    bottom,
  );

  return placements;
}
