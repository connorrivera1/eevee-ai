import type { CSSProperties } from "react";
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
  type CalendarAgendaView,
  type CalendarEventView,
} from "./calendarSurfaceModel";
import "./calendarSurface.css";

export interface CalendarSurfaceProps {
  /** His agenda, read-through from EventKit. `null` until the first fetch. */
  agenda: CalendarAgendaView | null;
  /** The HUD's wall clock; the week's columns are derived from it. */
  nowUnixMs: number;
  /** Local-time formatter, injected so the component stays pure. */
  formatClock: (unixMs: number) => string;
  entering: boolean;
  onExit: () => void;
}

/**
 * The Calendar destination: his real macOS calendar for the current week,
 * plus the blocks Eevee is proposing for it.
 *
 * All date math lives in `calendarSurfaceModel` — the columns come from
 * `weekDays(nowUnixMs)`, so Thursday is the actual Thursday, which is the
 * whole point of the surface. This component only arranges what the model
 * hands it.
 *
 * The one product safety rule here: a booked fact (`eventkit`) and one of
 * Eevee's proposals (`eevee_suggestion`) must be visually unmistakable —
 * solid --eve-mid panel versus dashed ghost flagged "proposed".
 */
export default function CalendarSurface({
  agenda,
  nowUnixMs,
  formatClock,
  entering,
  onExit,
}: CalendarSurfaceProps) {
  const columns = weekDays(nowUnixMs);
  const events: readonly CalendarEventView[] = agenda === null ? [] : agenda.events;
  const accessNote = agenda === null ? null : describeCalendarAccess(agenda.access);
  const upcoming = agenda === null ? null : nextUp(events, nowUnixMs);
  const weekIsEmpty = columns.every(
    (column) => eventsForDay(events, column).length === 0,
  );

  const hourCount = DAY_GRID_END_HOUR - DAY_GRID_START_HOUR;
  const hours = Array.from(
    { length: hourCount + 1 },
    (_, index) => DAY_GRID_START_HOUR + index,
  );

  return (
    <section
      className={`calendar-surface${entering ? " is-entering" : ""}`}
      aria-label="Calendar"
    >
      <header className="calendar-head">
        <h2 className="calendar-title">{weekTitle(columns)}</h2>
        {agenda !== null && (
          <span className="calendar-window">
            [ reading {describeAgendaWindow(agenda)} ]
          </span>
        )}
        <button type="button" className="calendar-exit" onClick={onExit}>
          [ &gt; exit ]
        </button>
      </header>

      {upcoming !== null && (
        <p className="calendar-next">
          <span className="calendar-next-label">next up</span>
          <span className="calendar-next-title">{upcoming.title}</span>
          <span className="calendar-next-time">
            {formatClock(upcoming.starts_at_unix_ms)}
          </span>
          <span className="calendar-next-in">
            {startsInLabel(upcoming, nowUnixMs)}
          </span>
        </p>
      )}

      {/* Honest states, calmly: the first fetch that has not happened yet,
          an access story that needs him, or a genuinely clear week. */}
      {agenda === null && (
        <div className="calendar-notice" role="status">
          <span className="calendar-notice-label">agenda</span>
          <p>The agenda hasn&apos;t been read yet.</p>
        </div>
      )}
      {accessNote !== null && (
        <div className="calendar-notice" role="status">
          <span className="calendar-notice-label">calendar access</span>
          <p>{accessNote}</p>
        </div>
      )}
      {agenda !== null && accessNote === null && weekIsEmpty && (
        <p className="calendar-empty">Nothing on the calendar this week.</p>
      )}

      <div
        className="calendar-grid"
        style={{ "--cal-hours": hourCount } as CSSProperties}
      >
        <div className="calendar-corner" aria-hidden="true" />
        {columns.map((column) => {
          const allDay = eventsForDay(events, column).filter(
            (event) => event.all_day,
          );
          return (
            <div
              key={`head-${column.date}`}
              className={`calendar-day-head${column.is_today ? " is-today" : ""}`}
              aria-label={`${column.weekday} ${column.day_of_month}${column.is_today ? ", today" : ""}`}
            >
              <span className="calendar-day-name">{column.weekday}</span>
              <span className="calendar-day-number">{column.day_of_month}</span>
              {/* All-day events ride this thin ribbon, never the timed grid. */}
              {allDay.length > 0 && (
                <div className="calendar-allday">
                  {allDay.map((event) => (
                    <span
                      key={event.id}
                      className={`calendar-allday-chip ${
                        event.source === "eventkit" ? "is-booked" : "is-proposed"
                      }`}
                      title={event.title}
                    >
                      {event.title}
                    </span>
                  ))}
                </div>
              )}
            </div>
          );
        })}

        <div className="calendar-gutter" aria-hidden="true">
          {hours.map((hour, index) => (
            <span
              key={hour}
              className="calendar-hour"
              style={{ top: `${(index / hourCount) * 100}%` }}
            >
              {String(hour).padStart(2, "0")}:00
            </span>
          ))}
        </div>
        {columns.map((column) => (
          <div
            key={`day-${column.date}`}
            className={`calendar-day${column.is_today ? " is-today" : ""}`}
          >
            {layoutDay(events, column).map((block) => (
              <div
                key={block.event.id}
                className={`calendar-event ${
                  block.event.source === "eventkit" ? "is-booked" : "is-proposed"
                }`}
                style={{
                  top: `${block.top * 100}%`,
                  height: `${block.height * 100}%`,
                }}
                title={block.event.title}
              >
                <span className="calendar-event-time">
                  {formatClock(block.event.starts_at_unix_ms)}
                </span>
                <span className="calendar-event-title">{block.event.title}</span>
                {block.event.source === "eevee_suggestion" && (
                  <span className="calendar-event-flag">proposed</span>
                )}
              </div>
            ))}
          </div>
        ))}
      </div>
    </section>
  );
}
