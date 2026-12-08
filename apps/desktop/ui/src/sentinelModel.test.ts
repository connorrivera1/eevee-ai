import { describe, expect, it } from "vitest";
import {
  buildHubClusters,
  formatSentinelDate,
  sentinelFieldMarks,
  sentinelMode,
  sentinelParticles,
  sentinelSketchRing,
} from "./sentinelModel";
import type { PresenceReading } from "./presenceModel";

function reading(overrides: Partial<PresenceReading>): PresenceReading {
  return {
    semantic: "idle",
    label: "STANDING BY",
    detail: "All quiet",
    health: "healthy",
    attention: 0,
    ...overrides,
  };
}

describe("sentinelParticles", () => {
  it("is deterministic so the constellation never flickers between renders", () => {
    expect(sentinelParticles()).toEqual(sentinelParticles());
  });

  it("scatters the star-field inside the disc, never outside the ring", () => {
    const particles = sentinelParticles();
    expect(particles).toHaveLength(56);
    for (const particle of particles) {
      const distance = Math.hypot(particle.x - 50, particle.y - 50);
      expect(distance).toBeLessThanOrEqual(35);
      expect(particle.delay).toBeGreaterThanOrEqual(0);
      expect(particle.delay).toBeLessThan(4);
    }
  });

  it("keeps the last quarter of dots in a band hugging the ring", () => {
    const particles = sentinelParticles();
    for (const particle of particles.slice(Math.floor(56 * 0.75))) {
      const distance = Math.hypot(particle.x - 50, particle.y - 50);
      expect(distance).toBeGreaterThanOrEqual(29.5);
    }
  });
});

describe("sentinelSketchRing", () => {
  it("is deterministic so the sketch never redraws between renders", () => {
    expect(sentinelSketchRing()).toEqual(sentinelSketchRing());
  });

  it("draws three closed loops that wobble around the ring radius", () => {
    const paths = sentinelSketchRing();
    expect(paths).toHaveLength(3);
    for (const path of paths) {
      expect(path.startsWith("M")).toBe(true);
      expect(path.endsWith("Z")).toBe(true);
      // Every vertex stays near the r=36 ring — a sketched circle, not noise.
      const pairs = path
        .slice(1, -1)
        .split("L")
        .map((pair) => pair.split(" ").map(Number));
      for (const [x, y] of pairs) {
        const distance = Math.hypot(x - 50, y - 50);
        expect(Math.abs(distance - 36)).toBeLessThanOrEqual(3);
      }
    }
  });
});

describe("sentinelFieldMarks", () => {
  it("is deterministic and sparse: ticks, plusses and dots around the ring", () => {
    expect(sentinelFieldMarks()).toEqual(sentinelFieldMarks());
    const marks = sentinelFieldMarks();
    expect(marks.filter((mark) => mark.kind === "tick")).toHaveLength(8);
    expect(marks.filter((mark) => mark.kind === "plus")).toHaveLength(5);
    expect(marks.filter((mark) => mark.kind === "dot")).toHaveLength(9);
    for (const mark of marks) {
      // Everything sits outside the ring — the ring interior stays clean.
      expect(Math.hypot(mark.x - 50, mark.y - 50)).toBeGreaterThan(40);
    }
  });
});

describe("formatSentinelDate", () => {
  it("renders the reel's day-first caption line under the clock", () => {
    // 2026-07-27 is a MONDAY — `quietHours.test.ts` says so too, and getDay()
    // returns 1 for it. This fixture used to be labelled an Eevee, which is
    // exactly the error that was in the lookup table, so the two agreed and the
    // bug shipped.
    const line = formatSentinelDate(new Date(2026, 6, 27, 1, 10).getTime());
    expect(line).toBe("MONDAY 27 JULY");
  });
});

describe("sentinelMode", () => {
  it("stays monochrome-idle at rest", () => {
    expect(sentinelMode(reading({}))).toBe("idle");
  });

  it("turns luminous for every present state", () => {
    for (const semantic of [
      "listening",
      "thinking",
      "speaking",
      "executing",
    ] as const) {
      expect(sentinelMode(reading({ semantic }))).toBe("active");
    }
  });

  it("shows attention rather than sleeping through a blocked state", () => {
    for (const semantic of [
      "waiting_for_approval",
      "blocked",
      "error",
    ] as const) {
      expect(sentinelMode(reading({ semantic }))).toBe("attention");
    }
  });

  it("reports offline instead of guessing when the bridge is down", () => {
    expect(
      sentinelMode(reading({ health: "offline", semantic: "idle" })),
    ).toBe("offline");
  });
});

describe("buildHubClusters", () => {
  it("states every absence honestly with no sources", () => {
    const clusters = buildHubClusters(null, null, 1_000_000);
    const byId = Object.fromEntries(clusters.map((c) => [c.id, c]));
    expect(clusters.map((c) => c.id)).toEqual([
      "system",
      "signal",
      "work",
      "horizon",
    ]);
    expect(byId.system.lines[0]).toMatchObject({
      value: "NO CONNECTION",
      tone: "attention",
    });
    expect(byId.signal.lines[0]).toMatchObject({ value: "NO FEED" });
    expect(byId.horizon.lines[0]).toMatchObject({ value: "NO DATA" });
  });

  it("reads real runtime and ambient facts into the clusters", () => {
    const snapshot = {
      runtime_status: "ready",
      kernel_status: "ready",
      event_system_status: "ready",
      event_count: 21,
      system_status: {
        subsystems: [
          {
            id: "tool_registry",
            name: "Tool registry",
            kind: "provider",
            availability: { state: "degraded", reason: "6 of 11 unavailable" },
          },
        ],
        healthy_count: 4,
        attention_count: 1,
        not_integrated_count: 3,
        unknown_count: 2,
      },
      goals: [
        {
          goal_id: "g1",
          objective: "Confirm the runtime is ready",
          status: "executing",
        },
      ],
      pending_approvals: [{ id: "a1" }],
      narration: [
        {
          narration_id: "n1",
          line: "I'm checking the runtime's current state.",
          active: true,
          at_unix_ms: 5,
        },
      ],
      scheduling: {
        supervisor: {
          status: "healthy",
          degraded: false,
          enabled_schedules: 2,
          next_wake_at_unix_ms: 1_000_000 + 25 * 60_000,
        },
      },
      tools: [{ available: true }, { available: false }],
    } as unknown as Parameters<typeof buildHubClusters>[0];
    const ambient = {
      generated_at_unix_ms: 1_000_000 - 30_000,
      market: {
        status: { state: "live" },
        instruments: [
          { label: "S&P 500", change_percent: -0.32 },
        ],
      },
      news: {
        status: { state: "live" },
        items: [{ title: "Top story", source: "BBC News" }],
      },
    } as unknown as Parameters<typeof buildHubClusters>[1];

    const byId = Object.fromEntries(
      buildHubClusters(snapshot, ambient, 1_000_000).map((c) => [c.id, c]),
    );
    expect(byId.system.lines[0]).toMatchObject({
      label: "RUNTIME",
      value: "READY",
      tone: "bright",
    });
    expect(byId.system.lines[3]).toMatchObject({
      value: "4 HEALTHY · 1 ATTENTION",
      tone: "attention",
    });
    expect(byId.system.lines[4]).toMatchObject({
      label: "TOOL REGISTRY",
      value: "DEGRADED",
    });
    expect(byId.signal.lines[0]).toMatchObject({
      label: "S&P 500",
      value: "−0.32%",
    });
    expect(byId.signal.lines[1]).toMatchObject({
      label: "BBC NEWS",
      value: "Top story",
    });
    expect(byId.signal.lines[2]).toMatchObject({ value: "30S" });
    expect(byId.work.lines[0]).toMatchObject({ value: "1", tone: "bright" });
    expect(byId.work.lines[1]).toMatchObject({
      value: "Confirm the runtime is ready",
    });
    expect(byId.work.lines[2]).toMatchObject({
      value: "1 WAITING",
      tone: "attention",
    });
    expect(byId.horizon.lines[0]).toMatchObject({
      value: "HEALTHY · 2 SET",
    });
    expect(byId.horizon.lines[1]).toMatchObject({ value: "T-25M" });
    expect(byId.horizon.lines[2]).toMatchObject({ value: "1/2 READY" });
  });
});

describe("formatSentinelDate across a whole week", () => {
  it("names every day the way a calendar does", () => {
    // Sunday 2026-08-02 through Saturday 2026-08-08. One assertion per index,
    // because the bug that shipped was a single wrong entry in a seven-entry
    // table that no test ever indexed past.
    const expected = [
      "SUNDAY 2 AUGUST",
      "MONDAY 3 AUGUST",
      "TUESDAY 4 AUGUST",
      "WEDNESDAY 5 AUGUST",
      "THURSDAY 6 AUGUST",
      "EEVEE 7 AUGUST",
      "SATURDAY 8 AUGUST",
    ];
    for (let offset = 0; offset < expected.length; offset += 1) {
      const day = new Date(2026, 7, 2 + offset, 9, 0);
      expect(day.getDay()).toBe(offset);
      expect(formatSentinelDate(day.getTime())).toBe(expected[offset]);
    }
  });
});
