/**
 * Fixture agenda for the Calendar surface's tests.
 *
 * Every string is obviously fictional and every timestamp is DERIVED from
 * one fixed epoch — never `Date.now()` — so a failing assertion always
 * reproduces. Timed events are anchored to the local day columns the model
 * itself derives from that epoch (`weekDays`), which keeps them inside the
 * visible grid hours in whatever timezone the suite happens to run.
 */

import {
  weekDays,
  type CalendarAgendaView,
  type CalendarEventView,
} from "./calendarSurfaceModel";

/** 2025-06-15T15:06:40Z — the one instant every fixture time hangs off. */
export const FIXTURE_NOW_UNIX_MS = 1_750_000_000_000;

const HOUR_MS = 60 * 60 * 1000;

/** One event, booked unless the caller says otherwise. */
export function buildCalendarEventFixture(
  overrides: Partial<CalendarEventView> & { id: string },
): CalendarEventView {
  return {
    title: "Fixture Standup",
    calendar: "Fixture Work",
    starts_at_unix_ms: FIXTURE_NOW_UNIX_MS + HOUR_MS,
    ends_at_unix_ms: FIXTURE_NOW_UNIX_MS + 2 * HOUR_MS,
    location: null,
    all_day: false,
    source: "eventkit",
    ...overrides,
  };
}

/**
 * A healthy week: two booked facts and one of Eevee's proposals on today's
 * column, plus an all-day event on the following day for the ribbon.
 */
export function buildCalendarAgendaFixture(
  overrides: Partial<CalendarAgendaView> = {},
): CalendarAgendaView {
  const week = weekDays(FIXTURE_NOW_UNIX_MS);
  const today = week.find((column) => column.is_today) ?? week[0];
  const dayAfter = week[Math.min(week.indexOf(today) + 1, week.length - 1)];
  return {
    access: "healthy",
    fetched_at_unix_ms: FIXTURE_NOW_UNIX_MS - 5 * 60 * 1000,
    horizon_days: 7,
    events: [
      buildCalendarEventFixture({
        id: "fixture-standup",
        title: "Fixture Standup",
        location: "Fixture Room 2",
        starts_at_unix_ms: today.start_unix_ms + 9.5 * HOUR_MS,
        ends_at_unix_ms: today.start_unix_ms + 10 * HOUR_MS,
      }),
      buildCalendarEventFixture({
        id: "fixture-focus-block",
        title: "Fixture Focus Block",
        calendar: null,
        source: "eevee_suggestion",
        starts_at_unix_ms: today.start_unix_ms + 13 * HOUR_MS,
        ends_at_unix_ms: today.start_unix_ms + 15 * HOUR_MS,
      }),
      buildCalendarEventFixture({
        id: "fixture-dentist",
        title: "Fixture Dentist",
        location: "Fixture Clinic",
        starts_at_unix_ms: today.start_unix_ms + 16 * HOUR_MS,
        ends_at_unix_ms: today.start_unix_ms + 17 * HOUR_MS,
      }),
      buildCalendarEventFixture({
        id: "fixture-conference-day",
        title: "Fixture Conference Day",
        all_day: true,
        starts_at_unix_ms: dayAfter.start_unix_ms,
        ends_at_unix_ms: dayAfter.end_unix_ms,
      }),
    ],
    ...overrides,
  };
}
