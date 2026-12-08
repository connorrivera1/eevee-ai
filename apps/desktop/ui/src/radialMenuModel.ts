// Radial command menu — the segmented dial from the reel's laptop shot.
//
// Geometry plus gating for a circular tool menu. It is built from the
// runtime's own tool projection, so the menu can never offer a capability the
// executor does not actually have.
//
// Honesty and safety rules:
//   * Unavailable tools are still drawn, but disabled and carrying the
//     runtime's own reason. Hiding them would misrepresent what Eevee
//     can do; enabling them would misrepresent what it can do *right now*.
//   * A segment never implies consent. `requires_approval` is surfaced so the
//     UI can mark it; selecting it still routes through the canonical
//     approval flow in persistent-goal-execution.md.

import type { ToolProjectionView } from "./types";

/** Segments beyond this collapse into a single overflow segment. */
export const MAX_SEGMENTS = 8;

/** Dial starts at 12 o'clock and runs clockwise. */
export const START_ANGLE_DEG = -90;

export interface RadialSegment {
  id: string;
  label: string;
  /** Capability server, used as the grouping caption. */
  category: string;
  start_deg: number;
  end_deg: number;
  mid_deg: number;
  enabled: boolean;
  requires_approval: boolean;
  /** Present only when disabled; quoted from the runtime. */
  disabled_reason: string | null;
  /** True for the synthetic overflow segment. */
  overflow: boolean;
}

export interface RadialMenu {
  segments: RadialSegment[];
  /** Count of real tools not shown because of the segment cap. */
  hidden_count: number;
  /** Honest empty-state message when there is nothing to offer. */
  empty_reason: string | null;
}

export interface Point {
  x: number;
  y: number;
}

/** Human label from a snake_case tool name. */
export function humanizeToolName(name: string): string {
  const cleaned = name.replace(/[._]+/g, " ").trim();
  if (cleaned === "") return "Untitled";
  return cleaned.charAt(0).toUpperCase() + cleaned.slice(1);
}

/**
 * Order is stable and meaningful: available tools first (so the reachable
 * half of the dial is the useful half), then by category, then by label.
 */
function orderTools(tools: ToolProjectionView[]): ToolProjectionView[] {
  return [...tools].sort((a, b) => {
    if (a.available !== b.available) return a.available ? -1 : 1;
    if (a.server !== b.server) return a.server < b.server ? -1 : 1;
    return a.name < b.name ? -1 : a.name > b.name ? 1 : 0;
  });
}

export function buildRadialMenu(
  tools: ToolProjectionView[],
  maxSegments: number = MAX_SEGMENTS,
): RadialMenu {
  if (tools.length === 0) {
    return {
      segments: [],
      hidden_count: 0,
      empty_reason: "No tools are registered with the runtime.",
    };
  }

  const ordered = orderTools(tools);
  const overflowing = ordered.length > maxSegments;
  // One slot is spent on the overflow segment when we cannot fit them all.
  const shownCount = overflowing ? maxSegments - 1 : ordered.length;
  const shown = ordered.slice(0, shownCount);
  const hidden = ordered.length - shown.length;
  const total = shown.length + (overflowing ? 1 : 0);
  const step = 360 / total;

  const segments: RadialSegment[] = shown.map((tool, i) => {
    const start = START_ANGLE_DEG + i * step;
    return {
      id: tool.tool_id,
      label: humanizeToolName(tool.name),
      category: tool.server,
      start_deg: start,
      end_deg: start + step,
      mid_deg: start + step / 2,
      enabled: tool.available,
      requires_approval: tool.approval_requirement !== "never",
      disabled_reason: tool.available
        ? null
        : (tool.unavailable_reason ?? `Unavailable to the executor (${tool.availability}).`),
      overflow: false,
    };
  });

  if (overflowing) {
    const start = START_ANGLE_DEG + shown.length * step;
    segments.push({
      id: "__overflow__",
      label: `+${hidden} more`,
      category: "All tools",
      start_deg: start,
      end_deg: start + step,
      mid_deg: start + step / 2,
      enabled: true,
      requires_approval: false,
      disabled_reason: null,
      overflow: true,
    });
  }

  return { segments, hidden_count: hidden, empty_reason: null };
}

/** Normalize any angle into [0, 360). */
export function normalizeDeg(deg: number): number {
  return ((deg % 360) + 360) % 360;
}

/** Polar → cartesian for SVG, with 0° pointing right and y growing downward. */
export function polarToCartesian(
  cx: number,
  cy: number,
  radius: number,
  deg: number,
): Point {
  const rad = (deg * Math.PI) / 180;
  return { x: cx + radius * Math.cos(rad), y: cy + radius * Math.sin(rad) };
}

/** SVG path for one annulus segment — the wedge shape of a dial slice. */
export function segmentPath(
  segment: RadialSegment,
  cx: number,
  cy: number,
  inner: number,
  outer: number,
  padDeg = 1.2,
): string {
  const a0 = segment.start_deg + padDeg;
  const a1 = segment.end_deg - padDeg;
  const largeArc = a1 - a0 > 180 ? 1 : 0;
  const o0 = polarToCartesian(cx, cy, outer, a0);
  const o1 = polarToCartesian(cx, cy, outer, a1);
  const i1 = polarToCartesian(cx, cy, inner, a1);
  const i0 = polarToCartesian(cx, cy, inner, a0);
  return [
    `M ${o0.x.toFixed(2)} ${o0.y.toFixed(2)}`,
    `A ${outer} ${outer} 0 ${largeArc} 1 ${o1.x.toFixed(2)} ${o1.y.toFixed(2)}`,
    `L ${i1.x.toFixed(2)} ${i1.y.toFixed(2)}`,
    `A ${inner} ${inner} 0 ${largeArc} 0 ${i0.x.toFixed(2)} ${i0.y.toFixed(2)}`,
    "Z",
  ].join(" ");
}

/**
 * Hit-test an angle against the dial. Used by both pointer and the existing
 * hand tracker, so gesture and mouse resolve identically.
 */
export function segmentAtAngle(
  segments: RadialSegment[],
  deg: number,
): RadialSegment | null {
  const target = normalizeDeg(deg);
  for (const s of segments) {
    const start = normalizeDeg(s.start_deg);
    const end = start + (s.end_deg - s.start_deg);
    const t = target < start ? target + 360 : target;
    if (t >= start && t < end) return s;
  }
  return null;
}
