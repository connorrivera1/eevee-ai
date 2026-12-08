import { useEffect, useState } from "react";
import {
  approvableItems,
  describeTodayPlan,
  itemsFor,
  planAwaitingApproval,
  planProgress,
  type PlanItemOwner,
  type TodayPlanItem,
  type TodayPlanView,
} from "./todayModel";
import "./todaySurface.css";

/*
 * The owner's morning board — the dock's Today tab.
 *
 * Eevee's chief-of-staff agent drafts the day into the vault; the runtime
 * parses it into a `TodayPlanView`; this surface renders that view and offers
 * exactly one primary control: "Approve the day", which ignites her side of
 * the work. Connor's personal items are his to do, so approval never touches
 * them (see `approvableItems` in the model).
 *
 * Honesty rules as everywhere: a missing plan, a plan still being written and
 * an empty draft are three different facts, and each one is said plainly
 * rather than papered over with a spinner.
 */

export interface TodaySurfaceProps {
  plan: TodayPlanView | null;
  /** The HUD's wall clock, rendered in the header chrome. */
  nowUnixMs: number;
  /** Local-time formatter, injected so the component stays pure. */
  formatClock: (unixMs: number) => string;
  /** True while the view crossfade is landing; the board assembles in. */
  entering: boolean;
  /** Ignition. May be async — the button latches while it settles. */
  onApprove: () => void | Promise<void>;
  /**
   * The way back. House rule: a surface never depends on the dock for its
   * exit — the dock is chrome that other rules can hide. This surface carries
   * its own `[ > exit ]`, plus Escape.
   */
  onExit: () => void;
}

const WEEKDAYS = [
  "Sunday",
  "Monday",
  "Tuesday",
  "Wednesday",
  "Thursday",
  "Friday",
  "Saturday",
];

const MONTHS = [
  "January",
  "February",
  "March",
  "April",
  "May",
  "June",
  "July",
  "August",
  "September",
  "October",
  "November",
  "December",
];

/**
 * "2026-08-08" → "Saturday, August 8". A calendar date's weekday is pure
 * calendar arithmetic, so this goes through `Date.UTC` and stays identical in
 * every timezone. A string that is not a date comes back as itself — an
 * honest raw value beats an invented one.
 */
function planDateLabel(planDate: string): string {
  const parts = planDate.split("-").map((part) => Number.parseInt(part, 10));
  if (parts.length !== 3 || parts.some((part) => Number.isNaN(part))) {
    return planDate;
  }
  const [year, month, day] = parts;
  if (month < 1 || month > 12 || day < 1 || day > 31) return planDate;
  const stamp = new Date(Date.UTC(year, month - 1, day));
  return `${WEEKDAYS[stamp.getUTCDay()]}, ${MONTHS[month - 1]} ${day}`;
}

const STATUS_LABEL: Record<TodayPlanItem["status"], string> = {
  pending: "pending",
  approved: "approved",
  in_progress: "in work",
  done: "done",
  dropped: "dropped",
};

function ItemCard({ item }: { item: TodayPlanItem }) {
  return (
    <li className={`today-item is-${item.status.replace("_", "-")}`}>
      <span className="today-item-rank" aria-hidden="true">
        {String(item.order + 1).padStart(2, "0")}
      </span>
      <span className="today-item-main">
        <span className="today-item-title">{item.title}</span>
        {item.why !== null && (
          <span className="today-item-why">{item.why}</span>
        )}
      </span>
      {item.owner === "shared" && (
        <span className="today-item-both">both</span>
      )}
      <span className="today-item-status">{STATUS_LABEL[item.status]}</span>
    </li>
  );
}

function Lane({
  view,
  owner,
  label,
  heading,
  who,
  empty,
}: {
  view: TodayPlanView;
  owner: PlanItemOwner;
  label: string;
  heading: string;
  who: string;
  empty: string;
}) {
  const items = itemsFor(view, owner);
  return (
    <section className={`today-lane is-${owner}`} aria-label={label}>
      <header className="today-lane-head">
        <span>
          {heading} {"//"} {who}
        </span>
        <em>{items.length === 1 ? "1 item" : `${items.length} items`}</em>
      </header>
      {items.length === 0 ? (
        <p className="today-lane-empty">{empty}</p>
      ) : (
        <ol className="today-lane-list">
          {items.map((item) => (
            <ItemCard key={item.id} item={item} />
          ))}
        </ol>
      )}
    </section>
  );
}

export default function TodaySurface({
  plan,
  nowUnixMs,
  formatClock,
  entering,
  onApprove,
  onExit,
}: TodaySurfaceProps) {
  // The button latches while an async approval settles, so a second press
  // cannot ignite the day twice.
  const [igniting, setIgniting] = useState(false);

  // Escape leaves. Bound on the window rather than the section so it works
  // without the surface having taken focus first (MusicPanel's rationale).
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") onExit();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onExit]);

  const ignite = () => {
    if (igniting) return;
    const outcome = onApprove();
    if (outcome instanceof Promise) {
      setIgniting(true);
      void outcome.finally(() => setIgniting(false));
    }
  };

  const awaiting = planAwaitingApproval(plan);
  const igniteCount = plan !== null && awaiting
    ? approvableItems(plan).length
    : 0;

  return (
    <section
      className={`today-surface${entering ? " is-entering" : ""}`}
      aria-label="Today"
    >
      <header className="today-head">
        <span className="today-head-title">Today</span>
        <span className="today-head-read">{describeTodayPlan(plan)}</span>
        <time className="today-head-clock">{formatClock(nowUnixMs)}</time>
        <button
          type="button"
          className="today-exit"
          onClick={onExit}
          aria-label="Exit to the hub"
        >
          [ &gt; exit ]
        </button>
      </header>

      {plan === null ? (
        <div className="today-state">
          <span className="today-state-tag">no plan yet</span>
          <p>
            No plan drafted yet. Eevee drafts the day when night watch lifts
            at 8:00 — or ask her to draft it now.
          </p>
        </div>
      ) : plan.drafting ? (
        <div className="today-state is-drafting">
          <span className="today-state-tag">drafting now</span>
          <p>
            Eevee is writing today's plan — sized goals, ordered by what
            matters. The board fills in the moment she finishes.
          </p>
        </div>
      ) : (
        <>
          <div className="today-strip">
            <div className="today-strip-lead">
              <span className="today-date">
                {planDateLabel(plan.plan_date)}
              </span>
              {plan.headline !== null ? (
                <p className="today-headline">{plan.headline}</p>
              ) : (
                <p className="today-headline is-missing">
                  — no headline on this draft —
                </p>
              )}
            </div>
            <div className="today-progress">
              <span className="today-progress-figure" aria-hidden="true">
                {planProgress(plan).done}
                <em>/{planProgress(plan).total}</em>
              </span>
              <span className="today-progress-label">
                {planProgress(plan).done} of {planProgress(plan).total} done
              </span>
            </div>
            {awaiting && (
              <div className="today-ignition">
                <span className="today-ignite">
                  <button
                    type="button"
                    className="today-approve"
                    disabled={igniting}
                    onClick={ignite}
                    aria-label="Approve the day"
                  >
                    {igniting ? "igniting…" : "Approve the day"}
                  </button>
                </span>
                <span className="today-ignite-note">
                  puts her agents on{" "}
                  {igniteCount === 1 ? "1 item" : `${igniteCount} items`}
                </span>
              </div>
            )}
            {plan.approved_at_unix_ms !== null && (
              <span className="today-approved">
                approved {formatClock(plan.approved_at_unix_ms)}
              </span>
            )}
          </div>

          {plan.items.length === 0 ? (
            <div className="today-state">
              <span className="today-state-tag">empty draft</span>
              <p>
                The draft came back with nothing on it. That reads as an empty
                day — if it isn't, ask her to take another pass.
              </p>
            </div>
          ) : (
            <div className="today-board">
              <Lane
                view={plan}
                owner="eevee"
                label="Her lane"
                heading="Her lane"
                who="Eevee"
                empty="Nothing on her side today."
              />
              <Lane
                view={plan}
                owner="connor"
                label="His lane"
                heading="His lane"
                who="Connor"
                empty="Nothing on his side today."
              />
            </div>
          )}

          <footer className="today-provenance" aria-label="Plan provenance">
            <span className="today-provenance-path">
              [ {plan.source_path} ]
            </span>
            {plan.drafted_at_unix_ms !== null && (
              <span>[ drafted {formatClock(plan.drafted_at_unix_ms)} ]</span>
            )}
          </footer>
        </>
      )}
    </section>
  );
}
