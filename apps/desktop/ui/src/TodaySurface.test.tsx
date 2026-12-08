import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import TodaySurface from "./TodaySurface";
import {
  FIXTURE_NOW_UNIX_MS,
  buildTodayPlanFixture,
  buildTodayPlanItem,
} from "./todayFixture";
import type { TodayPlanView } from "./todayModel";

function clockLabel(unixMs: number): string {
  return `clock-${unixMs}`;
}

function render(
  plan: TodayPlanView | null = buildTodayPlanFixture(),
  entering = false,
): string {
  return renderToStaticMarkup(
    <TodaySurface
      plan={plan}
      nowUnixMs={FIXTURE_NOW_UNIX_MS}
      formatClock={clockLabel}
      entering={entering}
      onApprove={vi.fn()}
      onExit={vi.fn()}
    />,
  );
}

function approveCount(html: string): number {
  return (html.match(/aria-label="Approve the day"/g) ?? []).length;
}

describe("TodaySurface", () => {
  it("renders the headline strip: her read, a real weekday date, and progress", () => {
    const plan = buildTodayPlanFixture();
    const html = render(plan);

    expect(html).toContain('aria-label="Today"');
    expect(html).toContain(
      "Fixture read: a light day with one hard deadline at four.",
    );
    // The fixture epoch is 2025-06-15 UTC — a Sunday, in every timezone.
    expect(html).toContain("Sunday, June 15");
    // Dropped items leave the denominator: 5 items, 1 dropped, 1 done.
    expect(html).toContain("1 of 4 done");
    // The header clock renders through the injected formatter.
    expect(html).toContain(`clock-${FIXTURE_NOW_UNIX_MS}`);
  });

  it("carries its own exit control in every state, dock or no dock", () => {
    expect(render()).toContain("[ &gt; exit ]");
    expect(render(null)).toContain("[ &gt; exit ]");
    expect(
      render(buildTodayPlanFixture({ drafting: true, drafted_at_unix_ms: null })),
    ).toContain("[ &gt; exit ]");
  });

  it("offers the approve control exactly once while the plan awaits approval", () => {
    const html = render();

    expect(approveCount(html)).toBe(1);
    expect(html).toContain("today-approve");
    // Approval covers her side only: 2 pending non-Connor items.
    expect(html).toContain("puts her agents on 2 items");
    expect(html).not.toContain("today-approved");
  });

  it("swaps the control for the approved timestamp once the day is ignited", () => {
    const approvedAt = FIXTURE_NOW_UNIX_MS - 5 * 60_000;
    const html = render(
      buildTodayPlanFixture({ approved_at_unix_ms: approvedAt }),
    );

    expect(approveCount(html)).toBe(0);
    expect(html).toContain(`approved ${clockLabel(approvedAt)}`);
  });

  it("splits the board into her lane and his lane, shared items on both", () => {
    const html = render();
    const herStart = html.indexOf('aria-label="Her lane"');
    const hisStart = html.indexOf('aria-label="His lane"');
    expect(herStart).toBeGreaterThan(-1);
    expect(hisStart).toBeGreaterThan(herStart);
    const herLane = html.slice(herStart, hisStart);
    const hisLane = html.slice(hisStart);

    expect(herLane).toContain("Fixture: ship the harbor report");
    expect(herLane).not.toContain("Fixture: sign the harbor lease");
    expect(hisLane).toContain("Fixture: sign the harbor lease");
    expect(hisLane).not.toContain("Fixture: ship the harbor report");
    // The shared item rides both lanes and carries the tag.
    expect(herLane).toContain("Fixture: walk the reservoir loop");
    expect(hisLane).toContain("Fixture: walk the reservoir loop");
    expect(html).toContain(">both<");
  });

  it("styles every item state distinctly, dropped dimmed", () => {
    const html = render(
      buildTodayPlanFixture({
        items: [
          buildTodayPlanItem({ id: "fixture-a", status: "pending", order: 0 }),
          buildTodayPlanItem({ id: "fixture-b", status: "approved", order: 1 }),
          buildTodayPlanItem({
            id: "fixture-c",
            status: "in_progress",
            order: 2,
          }),
          buildTodayPlanItem({ id: "fixture-d", status: "done", order: 3 }),
          buildTodayPlanItem({ id: "fixture-e", status: "dropped", order: 4 }),
        ],
      }),
    );

    expect(html).toContain("is-pending");
    expect(html).toContain("is-approved");
    expect(html).toContain("is-in-progress");
    expect(html).toContain("is-done");
    expect(html).toContain("is-dropped");
    // Relevance ranks render from the authored order, 1-based.
    expect(html).toContain(">01<");
    expect(html).toContain(">05<");
  });

  it("states the no-plan fact honestly and offers no ignition", () => {
    const html = render(null);

    expect(html).toContain(
      "No plan drafted yet. Eevee drafts the day when night watch lifts at 8:00 — or ask her to draft it now.",
    );
    expect(approveCount(html)).toBe(0);
    expect(html).not.toContain('aria-label="Her lane"');
  });

  it("says she is writing while the draft is underway", () => {
    const html = render(
      buildTodayPlanFixture({
        drafting: true,
        drafted_at_unix_ms: null,
        headline: null,
        items: [],
      }),
    );

    expect(html).toContain("drafting now");
    expect(html).toContain("Eevee is writing today");
    expect(approveCount(html)).toBe(0);
    expect(html).not.toContain('aria-label="Her lane"');
  });

  it("says so when the draft came back empty", () => {
    const html = render(buildTodayPlanFixture({ items: [] }));

    expect(html).toContain("The draft came back with nothing on it.");
    expect(approveCount(html)).toBe(0);
  });

  it("renders provenance: source path and drafted time", () => {
    const plan = buildTodayPlanFixture();
    const html = render(plan);

    expect(html).toContain(plan.source_path);
    expect(html).toContain(`drafted ${clockLabel(plan.drafted_at_unix_ms ?? 0)}`);
  });

  it("assembles in when entering, and never says deputies", () => {
    expect(render(buildTodayPlanFixture(), true)).toContain("is-entering");
    expect(render(buildTodayPlanFixture(), false)).not.toContain("is-entering");
    // Her workers are agents in all user-facing copy — house rule.
    expect(render()).not.toContain("deput");
  });
});
