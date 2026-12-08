import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import CalendarSurface from "./CalendarSurface";
import type { CalendarAgendaView } from "./calendarSurfaceModel";
import {
  buildCalendarAgendaFixture,
  buildCalendarEventFixture,
  FIXTURE_NOW_UNIX_MS,
} from "./calendarFixture";

/**
 * The clock formatter is a deterministic stub rather than the real
 * `formatHudClock`: it makes every rendered time assertable by its exact
 * epoch, in whatever timezone the suite runs.
 */
function render(
  agenda: CalendarAgendaView | null = buildCalendarAgendaFixture(),
): string {
  return renderToStaticMarkup(
    <CalendarSurface
      agenda={agenda}
      nowUnixMs={FIXTURE_NOW_UNIX_MS}
      formatClock={(unixMs) => `@${unixMs}`}
      entering={false}
      onExit={vi.fn()}
    />,
  );
}

describe("CalendarSurface", () => {
  it("draws booked facts and Eevee's proposals as unmistakably different objects", () => {
    const html = render();

    expect(html).toContain("Fixture Standup");
    expect(html).toContain('class="calendar-event is-booked"');
    expect(html).toContain("Fixture Focus Block");
    expect(html).toContain('class="calendar-event is-proposed"');
    // Exactly one flag on the page: the one proposal. Booked facts never
    // carry it.
    expect(html.match(/>proposed</g)).toHaveLength(1);
  });

  it("lights exactly one column: the one that is actually today", () => {
    const html = render();

    expect(html).toContain('class="calendar-day-head is-today"');
    expect(html).toContain('class="calendar-day is-today"');
    expect(html.match(/is-today/g)).toHaveLength(2); // one head, one body
  });

  it("keeps all-day events in the head ribbon, off the timed grid", () => {
    const html = render();

    expect(html).toContain('class="calendar-allday-chip is-booked"');
    expect(html).toContain("Fixture Conference Day");
    expect(html).not.toContain(
      '<span class="calendar-event-title">Fixture Conference Day',
    );
  });

  it("chips the next booked event with its clock time and countdown", () => {
    const startsAt = FIXTURE_NOW_UNIX_MS + 95 * 60 * 1000;
    const html = render(
      buildCalendarAgendaFixture({
        events: [
          buildCalendarEventFixture({
            id: "fixture-briefing",
            title: "Fixture Briefing",
            starts_at_unix_ms: startsAt,
            ends_at_unix_ms: startsAt + 60 * 60 * 1000,
          }),
        ],
      }),
    );

    expect(html).toContain("next up");
    expect(html).toContain("Fixture Briefing");
    expect(html).toContain(`@${startsAt}`);
    expect(html).toContain("in 1h 35m");
  });

  it("explains the one-time Allow click calmly when access is undetermined", () => {
    const html = render(buildCalendarAgendaFixture({ access: "not_determined" }));

    expect(html).toContain('role="status"');
    expect(html).toContain("Allow click");
  });

  it("says an empty week honestly, as a fact rather than a fault", () => {
    const html = render(buildCalendarAgendaFixture({ events: [] }));

    expect(html).toContain("Nothing on the calendar this week.");
  });

  it("admits when the agenda has not been read yet", () => {
    const html = render(null);

    expect(html).toContain("been read yet.");
    expect(html).not.toContain("next up");
    expect(html).not.toContain("Nothing on the calendar this week.");
  });

  it("renders its own exit control and the week's hour rules", () => {
    const html = render();

    expect(html).toContain('aria-label="Calendar"');
    expect(html).toContain("[ &gt; exit ]");
    expect(html).toContain("07:00");
    expect(html).toContain("23:00");
  });
});
