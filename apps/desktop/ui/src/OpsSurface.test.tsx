import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import OpsSurface from "./OpsSurface";
import type { CrewJob } from "./crewModel";
import { FIXTURE_NOW_UNIX_MS, buildOpsJobsFixture } from "./opsFixture";

/** Deterministic stand-in for the HUD clock: minutes relative to the epoch. */
const clock = (unixMs: number) =>
  `T${Math.round((unixMs - FIXTURE_NOW_UNIX_MS) / 60_000)}`;

function render(
  jobs: CrewJob[] = buildOpsJobsFixture(),
  entering = false,
): string {
  return renderToStaticMarkup(
    <OpsSurface
      jobs={jobs}
      nowUnixMs={FIXTURE_NOW_UNIX_MS}
      formatClock={clock}
      entering={entering}
      onExit={vi.fn()}
    />,
  );
}

describe("OpsSurface", () => {
  it("puts running work in a lit lane at the top of the board", () => {
    const html = render();

    expect(html).toContain('aria-label="Ops — dispatched agents"');
    expect(html).toContain("lane-running is-lit");

    // The running lane sits above every settled lane.
    const runningAt = html.indexOf("lane-running");
    expect(runningAt).toBeGreaterThan(-1);
    expect(runningAt).toBeLessThan(html.indexOf("lane-needs-him"));
    expect(runningAt).toBeLessThan(html.indexOf("lane-finished"));
    expect(runningAt).toBeLessThan(html.indexOf("lane-failed"));

    // The running job renders IN that lane, live, with its own status ink.
    const runningLane = html.slice(runningAt, html.indexOf("lane-needs-him"));
    expect(runningLane).toContain("Fixture Rivera");
    expect(runningLane).toContain("status-running");
    expect(runningLane).toContain("is-live");
    // Live elapsed figure, measured against the ticking clock — not the
    // stale poll value the fixture deliberately carries.
    expect(runningLane).toContain("4m 10s");
  });

  it("carries the fault ink on failures, with the reason on the row", () => {
    const html = render();
    const failedLane = html.slice(html.indexOf("lane-failed"));

    expect(failedLane).toContain("Fixture Delgado");
    expect(failedLane).toContain("status-failed");
    expect(failedLane).toContain(
      "FIXTURE — the practice channel refused the fictional key.",
    );
  });

  it("marks answers that came back while she could not say them", () => {
    const html = render();
    const needsHim = html.slice(
      html.indexOf("lane-needs-him"),
      html.indexOf("lane-finished"),
    );

    expect(needsHim).toContain("Fixture Marchetti");
    expect(needsHim).toContain(">unheard<");
    expect(needsHim).toContain("Eevee has not told you about this yet.");
  });

  it("reflects the fixture in the counts strip", () => {
    const html = render();

    expect(html).toContain('aria-label="Running: 2"');
    expect(html).toContain('aria-label="Needs him: 2"');
    expect(html).toContain('aria-label="Done: 3"');
    expect(html).toContain('aria-label="Failed: 1"');
  });

  it("is honest when nothing is dispatched", () => {
    const html = render([]);

    expect(html).toContain("No agents are dispatched right now.");
    expect(html).toContain("goals, approvals, and asks");
    // No lane sections render on an empty board (the scroll container,
    // `ops-lanes`, still does).
    expect(html).not.toContain("ops-lane-head");
    expect(html).not.toContain("lane-running");
    expect(html).toContain('aria-label="Running: 0"');
    // The exit tag survives the empty board.
    expect(html).toContain("ops-exit");
  });

  it("never says the forbidden word for them, in any casing", () => {
    const populated = render();
    expect(populated).not.toContain("deputy");
    expect(populated).not.toContain("Deputy");

    const empty = render([]);
    expect(empty).not.toContain("deputy");
    expect(empty).not.toContain("Deputy");
  });

  it("renders its own exit control and the assemble-in pass", () => {
    const html = render();
    expect(html).toContain("ops-exit");
    expect(html).toContain("[ &gt; exit ]");
    expect(html).not.toContain("is-entering");

    expect(render(buildOpsJobsFixture(), true)).toContain("is-entering");
  });
});
