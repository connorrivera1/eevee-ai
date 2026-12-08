import { describe, expect, it } from "vitest";
import { chartGeometry, parseComposedSurface, spanColumns } from "./composedSurface";

describe("a view she composed herself", () => {
  it("reads a surface nobody wrote a component for", () => {
    // The point of the whole engine. Before this, the complete set of things
    // Eevee could put on screen was five widget kinds and six scenes, each with
    // a hand-written React branch — she could not put a NUMBER on the screen.
    // Here she assembles a headline figure, a breakdown and a shape, and none
    // of those three panels was anticipated as a combination by anyone.
    const surface = parseComposedSurface({
      title: "Yesterday's deploys",
      subtitle: "as of nine",
      widgets: [
        { widget: "stat", span: "full", label: "Failed", value: "3", trend: "up", delta: "+2" },
        { widget: "table", columns: ["Service", "Failures"], rows: [["api", "2"]] },
        { widget: "chart", kind: "bar", series: [{ label: "f", points: [1, 0, 2] }] },
      ],
    });
    expect(surface?.widgets).toHaveLength(3);
    expect(surface?.widgets[0].span).toBe("full");
  });

  it("drops one unreadable panel rather than the whole view", () => {
    // A single malformed widget costing him the entire surface is a worse
    // answer than a surface with a gap in it.
    const surface = parseComposedSurface({
      title: "Mostly fine",
      widgets: [
        { widget: "text", body: "This one is fine." },
        { widget: "stat", label: "missing its value" },
        { widget: "text", body: "So is this one." },
      ],
    });
    expect(surface?.widgets).toHaveLength(2);
  });

  it("refuses a surface where nothing at all could be drawn", () => {
    // Raising an empty frame and reporting it shown is exactly the lie the
    // acknowledgement round trip exists to prevent.
    expect(
      parseComposedSurface({ title: "Nothing", widgets: [{ widget: "sankey" }] }),
    ).toBeNull();
    expect(parseComposedSurface({ title: "", widgets: [] })).toBeNull();
    expect(parseComposedSurface(null)).toBeNull();
  });

  it("refuses a ragged table, because a grid with holes reads as broken", () => {
    expect(
      parseComposedSurface({
        title: "x",
        widgets: [{ widget: "table", columns: ["a", "b"], rows: [["one"]] }],
      }),
    ).toBeNull();
  });

  it("refuses a progress value that is not a fraction", () => {
    for (const value of [-0.1, 1.5, Number.NaN, "half"]) {
      expect(
        parseComposedSurface({
          title: "x",
          widgets: [{ widget: "progress", label: "build", value }],
        }),
      ).toBeNull();
    }
  });

  it("refuses a chart point that would make every scale NaN", () => {
    // One non-finite point turns the whole axis to NaN and the chart renders as
    // an empty box — which would then be reported as shown.
    expect(
      parseComposedSurface({
        title: "x",
        widgets: [{ widget: "chart", series: [{ label: "s", points: [1, Number.NaN] }] }],
      }),
    ).toBeNull();
  });

  it("defaults a widget to half width and an unknown span to the same", () => {
    const surface = parseComposedSurface({
      title: "x",
      widgets: [
        { widget: "text", body: "no span" },
        { widget: "text", span: "enormous", body: "nonsense span" },
      ],
    });
    expect(surface?.widgets.map((widget) => widget.span)).toEqual(["half", "half"]);
  });

  it("treats an empty note as absent rather than a blank line", () => {
    const surface = parseComposedSurface({
      title: "x",
      widgets: [{ widget: "list", items: [{ text: "one", note: "   " }] }],
    });
    const widget = surface?.widgets[0];
    expect(widget?.widget).toBe("list");
    if (widget?.widget === "list") expect(widget.items[0].note).toBeNull();
  });
});

describe("the grid", () => {
  it("spans out of four, so she controls the layout", () => {
    expect(spanColumns("quarter")).toBe(1);
    expect(spanColumns("half")).toBe(2);
    expect(spanColumns("three_quarters")).toBe(3);
    expect(spanColumns("full")).toBe(4);
  });
});

describe("chart geometry", () => {
  it("draws a flat series through the middle instead of nowhere", () => {
    // The bug this pins: a flat series has zero range, every point divides by
    // it, and the whole polyline comes out `NaN,NaN` — an invisible chart
    // presented as data. It should look like what it is: a straight line.
    const [entry] = chartGeometry([{ label: "flat", points: [5, 5, 5] }], 100, 40);
    expect(entry.points).not.toContain("NaN");
    const ys = entry.points.split(" ").map((pair) => Number(pair.split(",")[1]));
    expect(new Set(ys).size).toBe(1);
    expect(ys[0]).toBeCloseTo(20, 1);
  });

  it("puts the low point at the bottom and the high at the top", () => {
    // SVG y grows downward, so the largest value must have the SMALLEST y.
    const [entry] = chartGeometry([{ label: "s", points: [0, 10] }], 100, 40);
    const [first, second] = entry.points.split(" ").map((pair) => Number(pair.split(",")[1]));
    expect(first).toBeCloseTo(40, 1);
    expect(second).toBeCloseTo(0, 1);
  });

  it("gives a single-point series a bar with real height", () => {
    // Zero-height bars are invisible, and a chart of one measurement is a
    // perfectly ordinary thing for her to build.
    const [entry] = chartGeometry([{ label: "s", points: [3] }], 100, 40);
    expect(entry.bars).toHaveLength(1);
    expect(entry.bars[0].h).toBeGreaterThan(0);
    expect(entry.bars[0].w).toBeGreaterThan(0);
  });
});

describe("a chart series, however she shapes it", () => {
  it("reads label/value pairs and takes their labels for the axis", () => {
    // Her first real chart sent `{name, data: [{label: "Mon", value: 4}]}`
    // rather than `{label, points: [4]}` — a shape that carries MORE than the
    // spec asked for, since each point arrives paired with the day it belongs
    // to. Refusing it would have thrown away a correct two-series chart over a
    // field name.
    const surface = parseComposedSurface({
      title: "Deploys",
      widgets: [{
        type: "chart",
        span: "full",
        series: [
          { name: "Deploys", data: [{ label: "Mon", value: 4 }, { label: "Tue", value: 6 }] },
          { name: "Failed", data: [{ label: "Mon", value: 1 }, { label: "Tue", value: 0 }] },
        ],
      }],
    });
    const widget = surface?.widgets[0];
    expect(widget?.widget).toBe("chart");
    if (widget?.widget !== "chart") return;
    expect(widget.series.map((entry) => entry.label)).toEqual(["Deploys", "Failed"]);
    expect(widget.series[0].points).toEqual([4, 6]);
    // The axis came from the pairs, so the two cannot fall out of step.
    expect(widget.labels).toEqual(["Mon", "Tue"]);
  });

  it("still reads the flat form", () => {
    const surface = parseComposedSurface({
      title: "Flat",
      widgets: [{ widget: "chart", labels: ["a"], series: [{ label: "s", points: [1, 2] }] }],
    });
    const widget = surface?.widgets[0];
    if (widget?.widget !== "chart") throw new Error("a chart");
    expect(widget.series[0].points).toEqual([1, 2]);
    expect(widget.labels).toEqual(["a"]);
  });
});
