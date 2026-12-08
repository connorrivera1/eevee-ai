import { describe, expect, it } from "vitest";
import {
  MAX_SEGMENTS,
  START_ANGLE_DEG,
  buildRadialMenu,
  humanizeToolName,
  normalizeDeg,
  polarToCartesian,
  segmentAtAngle,
  segmentPath,
} from "./radialMenuModel";
import type { ToolProjectionView } from "./types";

function tool(partial: Partial<ToolProjectionView>): ToolProjectionView {
  return {
    tool_id: "t",
    name: "do_thing",
    server: "runtime",
    permission_scope: "local",
    risk: "low",
    approval_requirement: "never",
    available: true,
    availability: "available",
    ...partial,
  } as ToolProjectionView;
}

describe("humanizeToolName", () => {
  it("turns a snake_case name into a label", () => {
    expect(humanizeToolName("open_application")).toBe("Open application");
  });

  it("handles dotted runtime ids", () => {
    expect(humanizeToolName("eevee.runtime.inspect")).toBe("Eevee runtime inspect");
  });

  it("never returns an empty label", () => {
    expect(humanizeToolName("")).toBe("Untitled");
  });
});

describe("buildRadialMenu", () => {
  it("states the absence honestly when no tools are registered", () => {
    const menu = buildRadialMenu([]);
    expect(menu.segments).toHaveLength(0);
    expect(menu.empty_reason).toContain("No tools");
  });

  it("divides the dial evenly and starts at the top", () => {
    const menu = buildRadialMenu([
      tool({ tool_id: "a", name: "a" }),
      tool({ tool_id: "b", name: "b" }),
      tool({ tool_id: "c", name: "c" }),
      tool({ tool_id: "d", name: "d" }),
    ]);
    expect(menu.segments).toHaveLength(4);
    expect(menu.segments[0].start_deg).toBe(START_ANGLE_DEG);
    expect(menu.segments[0].end_deg - menu.segments[0].start_deg).toBeCloseTo(90);
    expect(menu.segments[3].end_deg).toBeCloseTo(START_ANGLE_DEG + 360);
  });

  it("shows unavailable tools disabled with the runtime's own reason", () => {
    const menu = buildRadialMenu([
      tool({
        tool_id: "x",
        name: "publish_post",
        available: false,
        availability: "unavailable",
        unavailable_reason: "legacy transport not migrated",
      }),
    ]);
    expect(menu.segments[0].enabled).toBe(false);
    expect(menu.segments[0].disabled_reason).toBe("legacy transport not migrated");
  });

  it("supplies a reason even when the runtime omitted one", () => {
    const menu = buildRadialMenu([
      tool({ available: false, availability: "degraded", unavailable_reason: null }),
    ]);
    expect(menu.segments[0].disabled_reason).toContain("degraded");
  });

  it("puts available tools before unavailable ones", () => {
    const menu = buildRadialMenu([
      tool({ tool_id: "off", name: "aaa", available: false, availability: "unavailable" }),
      tool({ tool_id: "on", name: "zzz", available: true }),
    ]);
    expect(menu.segments[0].id).toBe("on");
    expect(menu.segments[1].id).toBe("off");
  });

  it("flags approval-gated tools without implying consent", () => {
    const menu = buildRadialMenu([
      tool({ approval_requirement: "always" }),
    ]);
    expect(menu.segments[0].requires_approval).toBe(true);
    expect(menu.segments[0].enabled).toBe(true);
  });

  it("collapses overflow into one segment and reports the hidden count", () => {
    const many = Array.from({ length: 12 }, (_, i) =>
      tool({ tool_id: `t${i}`, name: `tool_${i}` }),
    );
    const menu = buildRadialMenu(many, MAX_SEGMENTS);
    expect(menu.segments).toHaveLength(MAX_SEGMENTS);
    const last = menu.segments[MAX_SEGMENTS - 1];
    expect(last.overflow).toBe(true);
    expect(menu.hidden_count).toBe(12 - (MAX_SEGMENTS - 1));
    expect(last.label).toBe(`+${menu.hidden_count} more`);
  });

  it("does not create an overflow segment when everything fits", () => {
    const menu = buildRadialMenu([tool({ tool_id: "a" }), tool({ tool_id: "b" })]);
    expect(menu.hidden_count).toBe(0);
    expect(menu.segments.some((s) => s.overflow)).toBe(false);
  });
});

describe("geometry", () => {
  it("normalizes negative angles", () => {
    expect(normalizeDeg(-90)).toBe(270);
    expect(normalizeDeg(450)).toBe(90);
  });

  it("places 0 degrees to the right of centre", () => {
    const p = polarToCartesian(100, 100, 50, 0);
    expect(p.x).toBeCloseTo(150);
    expect(p.y).toBeCloseTo(100);
  });

  it("places -90 degrees above centre", () => {
    const p = polarToCartesian(100, 100, 50, -90);
    expect(p.x).toBeCloseTo(100);
    expect(p.y).toBeCloseTo(50);
  });

  it("emits a closed annulus path", () => {
    const menu = buildRadialMenu([tool({ tool_id: "a" }), tool({ tool_id: "b" })]);
    const d = segmentPath(menu.segments[0], 100, 100, 40, 80);
    expect(d.startsWith("M ")).toBe(true);
    expect(d.endsWith("Z")).toBe(true);
    expect(d).toContain("A 80 80");
    expect(d).toContain("A 40 40");
  });
});

describe("segmentAtAngle", () => {
  // Names are chosen so alphabetical ordering (the model's stable sort) puts
  // them in dial order: a = top, b = right, c = bottom, d = left.
  const menu = buildRadialMenu([
    tool({ tool_id: "top", name: "a_top" }),
    tool({ tool_id: "right", name: "b_right" }),
    tool({ tool_id: "bottom", name: "c_bottom" }),
    tool({ tool_id: "left", name: "d_left" }),
  ]);

  it("orders segments clockwise from the top", () => {
    expect(menu.segments.map((s) => s.id)).toEqual(["top", "right", "bottom", "left"]);
  });

  it("hits the segment straight up", () => {
    expect(segmentAtAngle(menu.segments, -80)?.id).toBe("top");
  });

  it("hits the segment to the right", () => {
    expect(segmentAtAngle(menu.segments, 10)?.id).toBe("right");
  });

  it("hits the segment below centre", () => {
    expect(segmentAtAngle(menu.segments, 120)?.id).toBe("bottom");
  });

  it("resolves the same for an equivalent wrapped angle", () => {
    expect(segmentAtAngle(menu.segments, 280)?.id).toBe(
      segmentAtAngle(menu.segments, -80)?.id,
    );
  });

  it("returns null when there are no segments", () => {
    expect(segmentAtAngle([], 0)).toBeNull();
  });
});
