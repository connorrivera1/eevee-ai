import { useMemo } from "react";
import {
  crewFailureReason,
  crewHeadline,
  crewObjectiveLine,
  crewSpokenLabel,
  crewStatusLabel,
  crewWhenLabel,
  isRunning,
  orderCrewJobs,
  summarizeCrew,
  type CrewJob,
} from "./crewModel";
import { agentForJob } from "./crewTeams";
import "./opsSurface.css";

export interface OpsSurfaceProps {
  /** Every agent job the runtime has a record of, in any order. */
  jobs: readonly CrewJob[];
  /** The HUD's wall clock, so a running job's elapsed figure ticks. */
  nowUnixMs: number;
  /** Local-time formatter, injected so the component stays pure. */
  formatClock: (unixMs: number) => string;
  /** Drives the assemble-in pass when the view crossfades to Ops. */
  entering: boolean;
  /** Leave the board — rendered as the reel's own "[ > exit ]" tag. */
  onExit: () => void;
}

/*
 * OPS — the dispatch board.
 *
 * The CREW tab is the company map: teams, seats, the conversation. This is
 * the WORK: every agent job the runtime has a record of, as a list, grouped
 * by where each one stands. The two tabs read the same records and must
 * never disagree about them, which is why everything below is a rendering
 * of `crewModel` decisions (`orderCrewJobs`, `summarizeCrew`, the labels)
 * rather than a second opinion.
 *
 * VOCABULARY (owner's standing order, stated seven times): they are AGENTS.
 * No other word for them appears in anything this file renders.
 */

type OpsLaneId = "running" | "needs-him" | "finished" | "failed" | "stopped";

interface OpsLane {
  id: OpsLaneId;
  label: string;
  jobs: CrewJob[];
}

/*
 * Which shelf a job sits on. One job, one lane — a board that shows the
 * same job twice reads as two jobs.
 *
 * NEEDS HIM is every settled job he has not heard yet, whatever way it
 * settled: the answer (or the failure) came back while she could not say
 * it, and the one thing blocking it now is the owner. This is exactly the
 * set `summarizeCrew` counts as `unheard`, so the lane and the stat tile
 * can never drift apart. A failed job he HAS heard keeps the fault shelf.
 */
function opsLaneId(job: CrewJob): OpsLaneId {
  if (isRunning(job)) return "running";
  if (!job.reported) return "needs-him";
  if (job.status === "failed") return "failed";
  if (job.status === "cancelled") return "stopped";
  return "finished";
}

const LANE_ORDER: readonly { id: OpsLaneId; label: string }[] = [
  { id: "running", label: "Running" },
  { id: "needs-him", label: "Needs him" },
  { id: "finished", label: "Finished" },
  { id: "failed", label: "Failed" },
  { id: "stopped", label: "Stopped" },
];

/**
 * The lanes, in reading order, empty shelves omitted. Row order inside a
 * lane is `orderCrewJobs`' order — running newest-started first, settled
 * newest-settled first — so this file adds no sorting opinion of its own.
 */
function opsLanes(jobs: readonly CrewJob[]): OpsLane[] {
  const byId = new Map<OpsLaneId, CrewJob[]>(
    LANE_ORDER.map((lane) => [lane.id, []]),
  );
  for (const job of orderCrewJobs(jobs)) {
    byId.get(opsLaneId(job))?.push(job);
  }
  return LANE_ORDER.map(({ id, label }) => ({
    id,
    label,
    jobs: byId.get(id) ?? [],
  })).filter((lane) => lane.jobs.length > 0);
}

function StatTile({
  className,
  label,
  count,
  lit,
}: {
  className: string;
  label: string;
  count: number;
  lit: boolean;
}) {
  return (
    <article
      className={`ops-stat ${className}${lit ? " is-lit" : ""}`}
      aria-label={`${label}: ${count}`}
    >
      <span className="ops-stat-num">{count}</span>
      <span className="ops-stat-tag">{label}</span>
    </article>
  );
}

function OpsRow({
  job,
  nowUnixMs,
  formatClock,
}: {
  job: CrewJob;
  nowUnixMs: number;
  formatClock: (unixMs: number) => string;
}) {
  // The runtime's own recorded identity leads; when routing never named
  // one, fall back to the same deterministic seat the CREW tab shows for
  // this job, so the two surfaces always name the same person.
  const seat = agentForJob(job);
  const name = job.specialist_name ?? seat.name;
  const live = isRunning(job);
  const unheard = !live && !job.reported;
  const failure = job.status === "failed" ? crewFailureReason(job) : null;
  return (
    <li
      className={`ops-row status-${job.status}${live ? " is-live" : ""}${
        unheard ? " is-unheard" : ""
      }`}
    >
      <span className={`ops-row-status status-${job.status}`}>
        {crewStatusLabel(job.status)}
      </span>
      <div className="ops-row-main">
        <p className="ops-row-who">
          <strong>{name}</strong>
          <span className="ops-row-team">{seat.team.name}</span>
        </p>
        <p className="ops-row-objective" title={job.objective}>
          {crewObjectiveLine(job, 170)}
        </p>
        {failure !== null && <p className="ops-row-reason">{failure}</p>}
      </div>
      <div className="ops-row-times">
        <span className="ops-when">
          <em>start</em> <b>{formatClock(job.started_at_unix_ms)}</b>
        </span>
        <span className="ops-when">
          <em>{live ? "run" : "end"}</em>{" "}
          <b>{crewWhenLabel(job, nowUnixMs, formatClock)}</b>
        </span>
        {unheard && (
          <span className="ops-unheard" title={crewSpokenLabel(job)}>
            unheard
          </span>
        )}
      </div>
    </li>
  );
}

export default function OpsSurface({
  jobs,
  nowUnixMs,
  formatClock,
  entering,
  onExit,
}: OpsSurfaceProps) {
  const counts = useMemo(() => summarizeCrew(jobs), [jobs]);
  const lanes = useMemo(() => opsLanes(jobs), [jobs]);
  const headline = crewHeadline(jobs);

  return (
    <section
      className={`ops-surface${entering ? " is-entering" : ""}`}
      aria-label="Ops — dispatched agents"
    >
      <div className="ops-board">
        <header className="ops-head">
          <div className="ops-head-words">
            <h2 className="ops-title">Ops — Dispatch</h2>
            <p className="ops-headline">{headline}</p>
          </div>
          <button type="button" className="ops-exit" onClick={onExit}>
            [ &gt; exit ]
          </button>
        </header>

        {/* The counts strip mirrors `summarizeCrew` one to one; NEEDS HIM
            is its `unheard` figure, which is also exactly that lane. */}
        <div className="ops-stats" role="group" aria-label="Dispatch counts">
          <StatTile
            className="stat-running"
            label="Running"
            count={counts.running}
            lit={counts.running > 0}
          />
          <StatTile
            className="stat-needs-him"
            label="Needs him"
            count={counts.unheard}
            lit={counts.unheard > 0}
          />
          <StatTile
            className="stat-done"
            label="Done"
            count={counts.finished}
            lit={false}
          />
          <StatTile
            className="stat-failed"
            label="Failed"
            count={counts.failed}
            lit={counts.failed > 0}
          />
        </div>

        <div className="ops-lanes">
          {jobs.length === 0 ? (
            <div className="ops-empty">
              <p className="ops-empty-line">
                No agents are dispatched right now.
              </p>
              <p className="ops-empty-why">
                She dispatches agents from goals, approvals, and asks — new
                work lands on this board the moment it starts.
              </p>
            </div>
          ) : (
            lanes.map((lane) => (
              <section
                key={lane.id}
                className={`ops-lane lane-${lane.id}${
                  lane.id === "running" ? " is-lit" : ""
                }`}
                aria-label={`${lane.label}: ${lane.jobs.length} ${
                  lane.jobs.length === 1 ? "job" : "jobs"
                }`}
              >
                <header className="ops-lane-head">
                  <span className="ops-lane-tag">{lane.label}</span>
                  <span className="ops-lane-count">{lane.jobs.length}</span>
                </header>
                <ul className="ops-rows">
                  {lane.jobs.map((job) => (
                    <OpsRow
                      key={job.id}
                      job={job}
                      nowUnixMs={nowUnixMs}
                      formatClock={formatClock}
                    />
                  ))}
                </ul>
              </section>
            ))
          )}
        </div>
      </div>
    </section>
  );
}
