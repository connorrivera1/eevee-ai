import { describe, expect, it } from "vitest";
import {
  emptyMessage,
  kindLabel,
  outcomeLabel,
  relativeTime,
  repeatLabel,
  spanLabel,
  trailSummary,
  type Trail,
  type TrailEntry,
} from "./trailModel";

const MINUTE = 60_000;
const HOUR = 60 * MINUTE;
const DAY = 24 * HOUR;

function entry(overrides: Partial<TrailEntry> = {}): TrailEntry {
  return {
    id: "audit-1",
    at_unix_ms: 1_000_000,
    kind: "goal",
    actor: "Eevee",
    headline: "Goal created",
    outcome: "noted",
    significance: "consequential",
    repeated: 1,
    earliest_at_unix_ms: 1_000_000,
    ...overrides,
  };
}

function trail(overrides: Partial<Trail> = {}): Trail {
  return { entries: [], routine_withheld: 0, total_recorded: 0, ...overrides };
}

describe("relativeTime", () => {
  it("collapses anything under a minute to now", () => {
    // A stack of "37 seconds ago" is noise pretending to be precision.
    expect(relativeTime(1_000, 1_000)).toBe("now");
    expect(relativeTime(1_000, 1_000 + 59_000)).toBe("now");
  });

  it("steps through minutes, hours and days", () => {
    expect(relativeTime(0, 5 * MINUTE)).toBe("5m");
    expect(relativeTime(0, 3 * HOUR)).toBe("3h");
    expect(relativeTime(0, 2 * DAY)).toBe("2d");
  });

  it("does not render a negative duration for a future stamp", () => {
    // A clock that moved backwards must not produce "-4m".
    expect(relativeTime(10 * MINUTE, 0)).toBe("now");
  });
});

describe("repeatLabel", () => {
  it("says nothing for a single event", () => {
    expect(repeatLabel(entry())).toBeNull();
  });

  it("carries the span, because a bare count reads as all at once", () => {
    const collapsed = entry({
      repeated: 9,
      at_unix_ms: 3 * HOUR,
      earliest_at_unix_ms: 0,
    });
    expect(repeatLabel(collapsed)).toBe("×9 over 3h");
  });

  it("omits a span too short to mean anything", () => {
    const burst = entry({ repeated: 4, at_unix_ms: 1_000, earliest_at_unix_ms: 0 });
    expect(spanLabel(burst)).toBeNull();
    expect(repeatLabel(burst)).toBe("×4");
  });
});

describe("outcomeLabel", () => {
  it("labels only what went wrong", () => {
    // A column of green SUCCEEDED badges trains the eye to skip the column
    // where REFUSED lives.
    expect(outcomeLabel("succeeded")).toBeNull();
    expect(outcomeLabel("noted")).toBeNull();
    expect(outcomeLabel("refused")).toBe("refused");
    expect(outcomeLabel("failed")).toBe("failed");
  });
});

describe("kindLabel", () => {
  it("names every kind without falling through to a raw enum", () => {
    for (const kind of [
      "machine",
      "goal",
      "agent",
      "recommendation",
      "scheduler",
      "heard",
      "session",
      "other",
    ] as const) {
      expect(kindLabel(kind)).toMatch(/^[a-z]+$/);
    }
    expect(kindLabel("recommendation")).toBe("judged");
  });
});

describe("trailSummary", () => {
  it("always names the total, so a bounded view cannot look complete", () => {
    const summary = trailSummary(
      trail({ entries: [entry()], total_recorded: 1_847, routine_withheld: 143 }),
    );
    expect(summary).toContain("1 of 1847");
    expect(summary).toContain("143 routine");
  });

  it("drops the routine clause when nothing was withheld", () => {
    expect(trailSummary(trail({ entries: [entry()], total_recorded: 1 }))).toBe("1 of 1");
  });
});

describe("emptyMessage", () => {
  it("distinguishes nothing recorded from nothing consequential", () => {
    expect(emptyMessage(trail())).toBe("Nothing recorded yet.");
    expect(emptyMessage(trail({ total_recorded: 400, routine_withheld: 12 }))).toContain(
      "12 routine entries hidden",
    );
    expect(emptyMessage(trail({ total_recorded: 400, routine_withheld: 1 }))).toContain(
      "1 routine entry hidden",
    );
  });
});
