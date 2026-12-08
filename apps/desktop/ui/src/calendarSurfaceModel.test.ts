import { describe, expect, it } from "vitest";
import {
  DAY_GRID_END_HOUR,
  DAY_GRID_START_HOUR,
  describeAgendaWindow,
  describeCalendarAccess,
  eventsForDay,
  layoutDay,
  nextUp,
  startsInLabel,
  weekDays,
  weekTitle,
} from "./calendarSurfaceModel";
import {
  buildCalendarAgendaFixture,
  buildCalendarEventFixture,
  FIXTURE_NOW_UNIX_MS,
} from "./calendarFixture";

const HOUR_MS = 60 * 60 * 1000;
const GRID_SPAN_HOURS = DAY_GRID_END_HOUR - DAY_GRID_START_HOUR;

/**
 * The local YYYY-MM-DD of an instant, spelled with the platform's own date
 * parts. Deliberately re-derived here rather than imported: if the model
 * ever drifts to UTC arithmetic, this is the assertion that catches it in
 * whatever timezone the suite runs.
 */
function localKey(unixMs: number): string {
  const at = new Date(unixMs);
  const month = String(at.getMonth() + 1).padStart(2, "0");
  const day = String(at.getDate()).padStart(2, "0");
  return `${at.getFullYear()}-${month}-${day}`;
}

describe("weekDays", () => {
  it("returns seven columns, Sunday first", () => {
    const columns = weekDays(FIXTURE_NOW_UNIX_MS);
    expect(columns.map((column) => column.weekday)).toEqual([
      "Sunday",
      "Monday",
      "Tuesday",
      "Wednesday",
      "Thursday",
      "Friday",
      "Saturday",
    ]);
  });

  it("keys every column with its own real local date", () => {
    for (const column of weekDays(FIXTURE_NOW_UNIX_MS)) {
      expect(column.date).toMatch(/^\d{4}-\d{2}-\d{2}$/);
      expect(column.date).toBe(localKey(column.start_unix_ms));
      expect(column.day_of_month).toBe(new Date(column.start_unix_ms).getDate());
    }
  });

  it("marks today exactly once, on the column that actually holds now", () => {
    const columns = weekDays(FIXTURE_NOW_UNIX_MS);
    const today = columns.filter((column) => column.is_today);
    expect(today).toHaveLength(1);
    expect(today[0].date).toBe(localKey(FIXTURE_NOW_UNIX_MS));
    expect(today[0].start_unix_ms).toBeLessThanOrEqual(FIXTURE_NOW_UNIX_MS);
    expect(today[0].end_unix_ms).toBeGreaterThan(FIXTURE_NOW_UNIX_MS);
  });

  it("tiles the week with no gaps: each day ends where the next begins", () => {
    const columns = weekDays(FIXTURE_NOW_UNIX_MS);
    for (let index = 1; index < columns.length; index += 1) {
      expect(columns[index].start_unix_ms).toBe(columns[index - 1].end_unix_ms);
    }
  });

  it("titles the fixture week with its real year", () => {
    expect(weekTitle(weekDays(FIXTURE_NOW_UNIX_MS))).toMatch(/2025/);
  });
});

describe("eventsForDay", () => {
  it("shows an event spanning midnight in both days it touches", () => {
    const week = weekDays(FIXTURE_NOW_UNIX_MS);
    const evening = week[2];
    const morning = week[3];
    const redEye = buildCalendarEventFixture({
      id: "fixture-red-eye",
      title: "Fixture Red-Eye",
      starts_at_unix_ms: morning.start_unix_ms - HOUR_MS,
      ends_at_unix_ms: morning.start_unix_ms + HOUR_MS,
    });
    expect(eventsForDay([redEye], evening).map((event) => event.id)).toEqual([
      "fixture-red-eye",
    ]);
    expect(eventsForDay([redEye], morning).map((event) => event.id)).toEqual([
      "fixture-red-eye",
    ]);
    expect(eventsForDay([redEye], week[4])).toEqual([]);
  });

  it("floats all-day events above timed ones", () => {
    const week = weekDays(FIXTURE_NOW_UNIX_MS);
    const day = week[1];
    const timed = buildCalendarEventFixture({
      id: "fixture-timed",
      starts_at_unix_ms: day.start_unix_ms + 9 * HOUR_MS,
      ends_at_unix_ms: day.start_unix_ms + 10 * HOUR_MS,
    });
    const allDay = buildCalendarEventFixture({
      id: "fixture-all-day",
      all_day: true,
      starts_at_unix_ms: day.start_unix_ms,
      ends_at_unix_ms: day.end_unix_ms,
    });
    expect(eventsForDay([timed, allDay], day).map((event) => event.id)).toEqual([
      "fixture-all-day",
      "fixture-timed",
    ]);
  });
});

describe("layoutDay", () => {
  const week = weekDays(FIXTURE_NOW_UNIX_MS);
  const day = week[2];

  it("clamps a block that starts before the grid's first hour", () => {
    const early = buildCalendarEventFixture({
      id: "fixture-early",
      starts_at_unix_ms: day.start_unix_ms + (DAY_GRID_START_HOUR - 1) * HOUR_MS,
      ends_at_unix_ms: day.start_unix_ms + (DAY_GRID_START_HOUR + 1) * HOUR_MS,
    });
    const blocks = layoutDay([early], day);
    expect(blocks).toHaveLength(1);
    expect(blocks[0].top).toBeCloseTo(0, 6);
    expect(blocks[0].height).toBeCloseTo(1 / GRID_SPAN_HOURS, 6);
  });

  it("clamps the evening half of a midnight-spanning event and drops its small-hours tail", () => {
    const morning = week[3];
    const redEye = buildCalendarEventFixture({
      id: "fixture-red-eye",
      starts_at_unix_ms: morning.start_unix_ms - 2 * HOUR_MS,
      ends_at_unix_ms: morning.start_unix_ms + HOUR_MS,
    });
    // The evening day keeps the 22:00 -> 23:00 slice its grid can see...
    const evening = layoutDay([redEye], day);
    expect(evening).toHaveLength(1);
    expect(evening[0].top).toBeCloseTo(
      (24 - 2 - DAY_GRID_START_HOUR) / GRID_SPAN_HOURS,
      6,
    );
    expect(evening[0].height).toBeCloseTo(
      (DAY_GRID_END_HOUR - 22) / GRID_SPAN_HOURS,
      6,
    );
    // ...and the 00:00-01:00 tail sits wholly before the next day's grid
    // opens, so that column honestly shows nothing.
    expect(layoutDay([redEye], morning)).toEqual([]);
  });

  it("drops an event that never enters the visible hours", () => {
    const smallHours = buildCalendarEventFixture({
      id: "fixture-small-hours",
      starts_at_unix_ms: day.start_unix_ms + 1 * HOUR_MS,
      ends_at_unix_ms: day.start_unix_ms + 3 * HOUR_MS,
    });
    expect(layoutDay([smallHours], day)).toEqual([]);
  });

  it("keeps all-day events off the timed grid", () => {
    const allDay = buildCalendarEventFixture({
      id: "fixture-all-day",
      all_day: true,
      starts_at_unix_ms: day.start_unix_ms,
      ends_at_unix_ms: day.end_unix_ms,
    });
    expect(layoutDay([allDay], day)).toEqual([]);
  });

  it("gives a tiny event the minimum readable height", () => {
    const blink = buildCalendarEventFixture({
      id: "fixture-blink",
      starts_at_unix_ms: day.start_unix_ms + 10 * HOUR_MS,
      ends_at_unix_ms: day.start_unix_ms + 10 * HOUR_MS + 2 * 60 * 1000,
    });
    const blocks = layoutDay([blink], day);
    expect(blocks).toHaveLength(1);
    expect(blocks[0].height).toBeCloseTo(0.022, 6);
  });
});

describe("nextUp", () => {
  it("skips all-day events and Eevee's proposals for the chip", () => {
    const allDay = buildCalendarEventFixture({
      id: "fixture-all-day",
      all_day: true,
      starts_at_unix_ms: FIXTURE_NOW_UNIX_MS + HOUR_MS,
      ends_at_unix_ms: FIXTURE_NOW_UNIX_MS + 25 * HOUR_MS,
    });
    const proposal = buildCalendarEventFixture({
      id: "fixture-proposal",
      source: "eevee_suggestion",
      starts_at_unix_ms: FIXTURE_NOW_UNIX_MS + 2 * HOUR_MS,
      ends_at_unix_ms: FIXTURE_NOW_UNIX_MS + 3 * HOUR_MS,
    });
    const booked = buildCalendarEventFixture({
      id: "fixture-booked",
      starts_at_unix_ms: FIXTURE_NOW_UNIX_MS + 4 * HOUR_MS,
      ends_at_unix_ms: FIXTURE_NOW_UNIX_MS + 5 * HOUR_MS,
    });
    expect(nextUp([allDay, proposal, booked], FIXTURE_NOW_UNIX_MS)?.id).toBe(
      "fixture-booked",
    );
  });

  it("returns null when nothing booked is still ahead", () => {
    const begun = buildCalendarEventFixture({
      id: "fixture-begun",
      starts_at_unix_ms: FIXTURE_NOW_UNIX_MS - HOUR_MS,
      ends_at_unix_ms: FIXTURE_NOW_UNIX_MS + HOUR_MS,
    });
    expect(nextUp([begun], FIXTURE_NOW_UNIX_MS)).toBeNull();
  });
});

describe("startsInLabel", () => {
  it("counts plain minutes under the hour", () => {
    const soon = buildCalendarEventFixture({
      id: "fixture-soon",
      starts_at_unix_ms: FIXTURE_NOW_UNIX_MS + 9 * 60 * 1000,
      ends_at_unix_ms: FIXTURE_NOW_UNIX_MS + 39 * 60 * 1000,
    });
    expect(startsInLabel(soon, FIXTURE_NOW_UNIX_MS)).toBe("in 9m");
  });

  it("counts hours with zero-padded minutes over the hour", () => {
    const later = buildCalendarEventFixture({
      id: "fixture-later",
      starts_at_unix_ms: FIXTURE_NOW_UNIX_MS + 125 * 60 * 1000,
      ends_at_unix_ms: FIXTURE_NOW_UNIX_MS + 185 * 60 * 1000,
    });
    expect(startsInLabel(later, FIXTURE_NOW_UNIX_MS)).toBe("in 2h 05m");
  });
});

describe("access and window copy", () => {
  it("says nothing at all for healthy access", () => {
    expect(describeCalendarAccess("healthy")).toBeNull();
  });

  it("explains each degraded state without alarm", () => {
    expect(describeCalendarAccess("not_determined")).toContain("Allow click");
    expect(describeCalendarAccess("denied")).toContain("System Settings");
    expect(describeCalendarAccess("write_only")).toContain("add-only");
  });

  it("names the agenda window from the horizon", () => {
    expect(
      describeAgendaWindow(buildCalendarAgendaFixture({ horizon_days: 1 })),
    ).toBe("today");
    expect(
      describeAgendaWindow(buildCalendarAgendaFixture({ horizon_days: 7 })),
    ).toBe("the next 7 days");
  });
});
