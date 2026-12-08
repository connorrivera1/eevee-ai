// His calendar, as the Calendar surface renders it.
//
// Events come read-through from macOS EventKit via the Rust calendar bridge —
// Eevee never keeps her own copy of his appointments. Her *suggestions* are
// distinct objects tagged `eevee_suggestion` so a proposed block can never be
// mistaken for something actually booked; accepting one goes through the same
// `calendar.create_event` tool she uses when he asks out loud.
//
// The week grid is built from real local dates. The columns are derived from
// the clock the shell already ticks, never from a fixture's idea of a week —
// the whole point of this surface is that Thursday is the actual Thursday.

/** Mirror of the bridge's access story; an empty calendar is not a fault. */
export type CalendarAccessState =
  | "healthy"
  | "not_determined"
  | "denied"
  | "write_only";

export interface CalendarEventView {
  id: string;
  title: string;
  /** The calendar the event lives on (e.g. "Work"), when the bridge says. */
  calendar: string | null;
  starts_at_unix_ms: number;
  ends_at_unix_ms: number;
  location: string | null;
  all_day: boolean;
  /** Booked fact from EventKit, or a block Eevee is proposing for the day. */
  source: "eventkit" | "eevee_suggestion";
}

export interface CalendarAgendaView {
  access: CalendarAccessState;
  fetched_at_unix_ms: number;
  horizon_days: number;
  events: CalendarEventView[];
}

/** How the access state reads on the surface, honestly and without alarm. */
export function describeCalendarAccess(access: CalendarAccessState): string | null {
  switch (access) {
    case "healthy":
      return null;
    case "not_determined":
      return "Calendar access is waiting on your Allow click — macOS asks the "
        + "first time the agenda is read.";
    case "denied":
      return "Calendar access is switched off in System Settings › Privacy "
        + "& Security › Calendars.";
    case "write_only":
      return "macOS granted add-only access: Eevee can put events on the "
        + "calendar but cannot see what is already there.";
  }
}

export interface DayColumn {
  /** YYYY-MM-DD local, the honest identity of the column. */
  date: string;
  /** Monday, Tuesday, … as rendered in the column head. */
  weekday: string;
  /** Day-of-month for the column head. */
  day_of_month: number;
  start_unix_ms: number;
  end_unix_ms: number;
  is_today: boolean;
}

const WEEKDAY_NAMES = [
  "Sunday",
  "Monday",
  "Tuesday",
  "Wednesday",
  "Thursday",
  "Friday",
  "Saturday",
] as const;

function localDateKey(at: Date): string {
  const month = String(at.getMonth() + 1).padStart(2, "0");
  const day = String(at.getDate()).padStart(2, "0");
  return `${at.getFullYear()}-${month}-${day}`;
}

function startOfLocalDay(unixMs: number): Date {
  const at = new Date(unixMs);
  at.setHours(0, 0, 0, 0);
  return at;
}

/**
 * The week containing `nowUnixMs`, as seven real local days, Sunday first.
 *
 * Built with local `Date` arithmetic on purpose: a fixed-interval walk from a
 * UTC anchor drifts an hour across every DST boundary and the columns stop
 * lining up with the dates on his wall calendar — the exact failure this
 * surface exists to never have. Day ends are the *next* day's midnight, so a
 * 23-hour or 25-hour day still owns every minute of itself.
 */
export function weekDays(nowUnixMs: number, weekOffset = 0): DayColumn[] {
  const today = startOfLocalDay(nowUnixMs);
  const sunday = new Date(today);
  sunday.setDate(today.getDate() - today.getDay() + weekOffset * 7);
  const todayKey = localDateKey(today);
  const columns: DayColumn[] = [];
  for (let index = 0; index < 7; index += 1) {
    const dayStart = new Date(sunday);
    dayStart.setDate(sunday.getDate() + index);
    const dayEnd = new Date(dayStart);
    dayEnd.setDate(dayStart.getDate() + 1);
    columns.push({
      date: localDateKey(dayStart),
      weekday: WEEKDAY_NAMES[dayStart.getDay()],
      day_of_month: dayStart.getDate(),
      start_unix_ms: dayStart.getTime(),
      end_unix_ms: dayEnd.getTime(),
      is_today: localDateKey(dayStart) === todayKey,
    });
  }
  return columns;
}

/** The month-and-year line over the grid, from the week's own columns. */
export function weekTitle(columns: DayColumn[]): string {
  if (columns.length === 0) return "";
  const first = new Date(columns[0].start_unix_ms);
  const last = new Date(columns[columns.length - 1].start_unix_ms);
  const firstMonth = first.toLocaleDateString(undefined, { month: "long" });
  const lastMonth = last.toLocaleDateString(undefined, { month: "long" });
  if (firstMonth === lastMonth) {
    return `${firstMonth} ${first.getFullYear()}`;
  }
  if (first.getFullYear() === last.getFullYear()) {
    return `${firstMonth} – ${lastMonth} ${first.getFullYear()}`;
  }
  return `${firstMonth} ${first.getFullYear()} – ${lastMonth} ${last.getFullYear()}`;
}

/**
 * The events that belong to a column, timed ones sorted by start. An event
 * spanning midnight appears in every day it touches, clamped by the renderer.
 */
export function eventsForDay(
  events: readonly CalendarEventView[],
  column: DayColumn,
): CalendarEventView[] {
  return events
    .filter((event) =>
      event.starts_at_unix_ms < column.end_unix_ms
      && event.ends_at_unix_ms > column.start_unix_ms)
    .sort((a, b) =>
      a.all_day === b.all_day
        ? a.starts_at_unix_ms - b.starts_at_unix_ms
        : (a.all_day ? -1 : 1));
}

export interface TimedBlock {
  event: CalendarEventView;
  /** Fraction of the visible day, 0..1, already clamped to the column. */
  top: number;
  height: number;
}

/** Hours the day grid shows; work-shaped, with the evening kept. */
export const DAY_GRID_START_HOUR = 7;
export const DAY_GRID_END_HOUR = 23;

/**
 * Place a column's timed events on the day grid. All-day events are the
 * caller's ribbon; they never occupy grid rows.
 */
export function layoutDay(
  events: readonly CalendarEventView[],
  column: DayColumn,
): TimedBlock[] {
  const gridStart = column.start_unix_ms + DAY_GRID_START_HOUR * 60 * 60 * 1000;
  const gridEnd = column.start_unix_ms + DAY_GRID_END_HOUR * 60 * 60 * 1000;
  const span = gridEnd - gridStart;
  return eventsForDay(events, column)
    .filter((event) => !event.all_day)
    .map((event) => {
      const start = Math.max(event.starts_at_unix_ms, gridStart);
      const end = Math.min(event.ends_at_unix_ms, gridEnd);
      if (end <= start) return null;
      return {
        event,
        top: (start - gridStart) / span,
        height: Math.max((end - start) / span, 0.022),
      };
    })
    .filter((block): block is TimedBlock => block !== null);
}

/** The next event still ahead of now, for the "next up" chip. */
export function nextUp(
  events: readonly CalendarEventView[],
  nowUnixMs: number,
): CalendarEventView | null {
  const upcoming = events
    .filter((event) =>
      !event.all_day
      && event.source === "eventkit"
      && event.starts_at_unix_ms > nowUnixMs)
    .sort((a, b) => a.starts_at_unix_ms - b.starts_at_unix_ms);
  return upcoming[0] ?? null;
}

/** "in 2h 05m" / "in 9m" — the countdown half of the next-up chip. */
export function startsInLabel(event: CalendarEventView, nowUnixMs: number): string {
  const ms = Math.max(0, event.starts_at_unix_ms - nowUnixMs);
  const minutes = Math.ceil(ms / 60_000);
  if (minutes < 60) return `in ${minutes}m`;
  const hours = Math.floor(minutes / 60);
  const rest = minutes % 60;
  return `in ${hours}h ${String(rest).padStart(2, "0")}m`;
}

/** Yesterday's soup stays off the board: agenda is a window, this names it. */
export function describeAgendaWindow(view: CalendarAgendaView): string {
  return view.horizon_days === 1
    ? "today"
    : `the next ${view.horizon_days} days`;
}
