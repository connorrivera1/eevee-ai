import { describe, expect, it } from "vitest";
import {
  approvableItems,
  describeTodayPlan,
  itemsFor,
  planAwaitingApproval,
  planProgress,
} from "./todayModel";
import {
  FIXTURE_NOW_UNIX_MS,
  buildTodayPlanFixture,
  buildTodayPlanItem,
} from "./todayFixture";

describe("itemsFor", () => {
  it("gives her lane her own items plus the shared ones, in authored order", () => {
    const plan = buildTodayPlanFixture({
      items: [
        buildTodayPlanItem({ id: "fixture-late", owner: "eevee", order: 2 }),
        buildTodayPlanItem({ id: "fixture-his", owner: "connor", order: 1 }),
        buildTodayPlanItem({ id: "fixture-shared", owner: "shared", order: 3 }),
        buildTodayPlanItem({ id: "fixture-first", owner: "eevee", order: 0 }),
      ],
    });

    expect(itemsFor(plan, "eevee").map((item) => item.id)).toEqual([
      "fixture-first",
      "fixture-late",
      "fixture-shared",
    ]);
  });

  it("gives his lane his items plus the shared ones", () => {
    const plan = buildTodayPlanFixture();

    expect(itemsFor(plan, "connor").map((item) => item.id)).toEqual([
      "fixture-item-walk",
      "fixture-item-lease",
    ]);
  });

  it("never mutates the view's own ordering", () => {
    const plan = buildTodayPlanFixture({
      items: [
        buildTodayPlanItem({ id: "fixture-b", order: 1 }),
        buildTodayPlanItem({ id: "fixture-a", order: 0 }),
      ],
    });
    itemsFor(plan, "eevee");

    expect(plan.items.map((item) => item.id)).toEqual([
      "fixture-b",
      "fixture-a",
    ]);
  });
});

describe("approvableItems", () => {
  it("covers her pending items and shared pending items, never his", () => {
    const plan = buildTodayPlanFixture();

    expect(approvableItems(plan).map((item) => item.id)).toEqual([
      "fixture-item-ship",
      "fixture-item-walk",
    ]);
  });

  it("leaves out anything already past pending", () => {
    const plan = buildTodayPlanFixture({
      items: [
        buildTodayPlanItem({ id: "fixture-live", status: "in_progress", order: 0 }),
        buildTodayPlanItem({ id: "fixture-done", status: "done", order: 1 }),
        buildTodayPlanItem({ id: "fixture-gone", status: "dropped", order: 2 }),
        buildTodayPlanItem({ id: "fixture-ok", status: "approved", order: 3 }),
      ],
    });

    expect(approvableItems(plan)).toEqual([]);
  });
});

describe("planProgress", () => {
  it("counts done over everything that was not dropped", () => {
    const plan = buildTodayPlanFixture();

    expect(planProgress(plan)).toEqual({ done: 1, total: 4 });
  });

  it("reads zero of zero on an empty board", () => {
    expect(planProgress(buildTodayPlanFixture({ items: [] }))).toEqual({
      done: 0,
      total: 0,
    });
  });
});

describe("planAwaitingApproval", () => {
  it("offers ignition for a drafted, unapproved plan with work for her", () => {
    expect(planAwaitingApproval(buildTodayPlanFixture())).toBe(true);
  });

  it("offers nothing for a missing plan", () => {
    expect(planAwaitingApproval(null)).toBe(false);
  });

  it("offers nothing while she is still drafting", () => {
    expect(
      planAwaitingApproval(
        buildTodayPlanFixture({ drafting: true, drafted_at_unix_ms: null }),
      ),
    ).toBe(false);
  });

  it("offers nothing once the day is approved", () => {
    expect(
      planAwaitingApproval(
        buildTodayPlanFixture({
          approved_at_unix_ms: FIXTURE_NOW_UNIX_MS - 60_000,
        }),
      ),
    ).toBe(false);
  });

  it("offers nothing when every pending item is his alone", () => {
    expect(
      planAwaitingApproval(
        buildTodayPlanFixture({
          items: [
            buildTodayPlanItem({ id: "fixture-his", owner: "connor", order: 0 }),
          ],
        }),
      ),
    ).toBe(false);
  });
});

describe("describeTodayPlan", () => {
  it("states the missing plan", () => {
    expect(describeTodayPlan(null)).toBe(
      "No plan has been drafted for today yet.",
    );
  });

  it("states the draft in progress", () => {
    expect(
      describeTodayPlan(buildTodayPlanFixture({ drafting: true })),
    ).toBe("Eevee is drafting today's plan now.");
  });

  it("states progress and the pending approval", () => {
    expect(describeTodayPlan(buildTodayPlanFixture())).toBe(
      "Today's plan: 1 of 4 done, awaiting his approval.",
    );
  });

  it("states progress on an approved day", () => {
    expect(
      describeTodayPlan(
        buildTodayPlanFixture({
          approved_at_unix_ms: FIXTURE_NOW_UNIX_MS - 60_000,
        }),
      ),
    ).toBe("Today's plan: 1 of 4 done, approved.");
  });
});
