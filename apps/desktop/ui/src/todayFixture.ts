// Fixture builder for tests and the DEV preview flow ONLY. Every value is
// obviously fictional; nothing here may ever ship as a default or stand in
// for live data in a real render path.
import type { TodayPlanItem, TodayPlanView } from "./todayModel";

export const FIXTURE_NOW_UNIX_MS = 1_750_000_000_000;

// Derived from the fixed epoch, never from a real clock. UTC on purpose:
// the same string on every machine, in every timezone.
const FIXTURE_PLAN_DATE = new Date(FIXTURE_NOW_UNIX_MS)
  .toISOString()
  .slice(0, 10);

export function buildTodayPlanItem(
  overrides: Partial<TodayPlanItem> & { id: string },
): TodayPlanItem {
  return {
    title: "Fixture: unnamed plan item",
    why: "Fixture reason sentence.",
    owner: "eevee",
    status: "pending",
    order: 0,
    ...overrides,
  };
}

/**
 * The default board is the morning it was built for: a drafted, unapproved
 * plan with work on both sides, one shared item, one thing she already
 * finished overnight and one she dropped — so every rendering rule has a
 * subject without any test hand-rolling the whole view.
 */
export function buildTodayPlanFixture(
  overrides: Partial<TodayPlanView> = {},
): TodayPlanView {
  return {
    plan_date: FIXTURE_PLAN_DATE,
    drafted_at_unix_ms: FIXTURE_NOW_UNIX_MS - 22 * 60_000,
    drafting: false,
    approved_at_unix_ms: null,
    headline: "Fixture read: a light day with one hard deadline at four.",
    items: [
      buildTodayPlanItem({
        id: "fixture-item-ship",
        title: "Fixture: ship the harbor report",
        why: "Fixture deadline lands at four.",
        owner: "eevee",
        status: "pending",
        order: 0,
      }),
      buildTodayPlanItem({
        id: "fixture-item-walk",
        title: "Fixture: walk the reservoir loop",
        why: "Fixture weather window closes at noon.",
        owner: "shared",
        status: "pending",
        order: 1,
      }),
      buildTodayPlanItem({
        id: "fixture-item-lease",
        title: "Fixture: sign the harbor lease",
        why: "Fixture notary closes at five.",
        owner: "connor",
        status: "pending",
        order: 2,
      }),
      buildTodayPlanItem({
        id: "fixture-item-queue",
        title: "Fixture: clear the overnight queue",
        why: null,
        owner: "eevee",
        status: "done",
        order: 3,
      }),
      buildTodayPlanItem({
        id: "fixture-item-kelp",
        title: "Fixture: reprice the kelp futures",
        why: "Fixture market is closed today.",
        owner: "eevee",
        status: "dropped",
        order: 4,
      }),
    ],
    source_path: `/fixture/vault/plans/${FIXTURE_PLAN_DATE}.md`,
    ...overrides,
  };
}
