// The day's plan, as a structure the Today surface can render and the owner
// can approve.
//
// The plan itself is authored by Eevee's chief-of-staff agent into
// `<vault>/plans/YYYY-MM-DD.md` (the generator that `opening_brief_facts`
// already triggers lazily). The Rust side parses that file into this view and
// keeps it on the runtime; the UI never reads the vault directly. `null`
// upstream means "no plan has been drafted yet today", which is a fact the
// surface states honestly rather than papering over.
//
// Ordering is relevance order as she wrote it — the file is the record, the
// view preserves it, and the surface never re-sorts by anything cleverer.

/** Who a plan item belongs to. `shared` renders on both sides of the board. */
export type PlanItemOwner = "eevee" | "connor" | "shared";

export type PlanItemStatus =
  | "pending"
  | "approved"
  | "in_progress"
  | "done"
  | "dropped";

export interface TodayPlanItem {
  /** Stable id derived from the plan line; survives redrafts of other lines. */
  id: string;
  title: string;
  /** The relevance sentence she wrote for the item, when she wrote one. */
  why: string | null;
  owner: PlanItemOwner;
  status: PlanItemStatus;
  /** Relevance order as authored, 0-based. */
  order: number;
}

export interface TodayPlanView {
  /** Local calendar date the plan is for, YYYY-MM-DD. */
  plan_date: string;
  /** When the draft finished, null while the agent is still writing it. */
  drafted_at_unix_ms: number | null;
  /** True while the chief-of-staff agent is drafting; renders as such. */
  drafting: boolean;
  /** Set when the owner approved Eevee's side of the plan. */
  approved_at_unix_ms: number | null;
  /** Her one-line read of the day, above the board. */
  headline: string | null;
  items: TodayPlanItem[];
  /** Vault path the plan was parsed from, for the provenance line. */
  source_path: string;
}

export function itemsFor(
  view: TodayPlanView,
  owner: PlanItemOwner,
): TodayPlanItem[] {
  return view.items
    .filter((item) =>
      item.owner === owner || (owner !== "shared" && item.owner === "shared"))
    .sort((a, b) => a.order - b.order);
}

/**
 * The items an approval covers: Eevee's own and the shared ones, still
 * pending. Connor's personal items are his to do, not hers to start, so
 * approval never touches them.
 */
export function approvableItems(view: TodayPlanView): TodayPlanItem[] {
  return view.items
    .filter((item) => item.owner !== "connor" && item.status === "pending")
    .sort((a, b) => a.order - b.order);
}

export interface PlanProgress {
  done: number;
  total: number;
}

/** Progress over the whole board; dropped items leave the denominator. */
export function planProgress(view: TodayPlanView): PlanProgress {
  const counted = view.items.filter((item) => item.status !== "dropped");
  return {
    done: counted.filter((item) => item.status === "done").length,
    total: counted.length,
  };
}

/**
 * Whether the approve control should be offered at all: a drafted, unapproved
 * plan with at least one item for her. A plan she has nothing in needs no
 * ignition, and a still-drafting plan is not yet a promise to keep.
 */
export function planAwaitingApproval(view: TodayPlanView | null): boolean {
  if (view === null || view.drafting) return false;
  if (view.approved_at_unix_ms !== null) return false;
  return approvableItems(view).length > 0;
}

/** One sentence for the screen-state block and the aria label. */
export function describeTodayPlan(view: TodayPlanView | null): string {
  if (view === null) return "No plan has been drafted for today yet.";
  if (view.drafting) return "Eevee is drafting today's plan now.";
  const progress = planProgress(view);
  const approval = view.approved_at_unix_ms === null
    ? "awaiting his approval"
    : "approved";
  return `Today's plan: ${progress.done} of ${progress.total} done, ${approval}.`;
}
