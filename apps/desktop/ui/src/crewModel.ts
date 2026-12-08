// The CREW surface's model — the deputies Eevee dispatched, ordered and
// labelled for reading.
//
// # What this page is
//
// Not a job queue. It is a *conversation*: every row is something she asked a
// Claude agent to do (the objective, in his words where possible) and what the
// agent said back (its full returned output, not a sentence about having found
// it). The owner's words for what he wanted: "Eevee talking to Claude agents
// dispatched and seeing each agent's thoughts and what it reports back."
//
// # Why the model is separate from the component
//
// Same reason every other HUD surface splits this way: ordering, elapsed time
// and the honest-absence wording are the parts that can be wrong, and a React
// tree is the most expensive place to find that out. The component below this
// renders what these functions decided and makes no decisions of its own.
//
// The shape mirrors `CrewJob` in `apps/desktop/src/lib.rs` exactly. That is a
// deliberate flattening of `eevee_runtime::deputy::Deputy` — see the doc there
// for why the record itself is not what crosses the bridge.

export type CrewStatus = "running" | "finished" | "failed" | "cancelled";

export interface CrewJob {
  id: string;
  /** Exact live-roster identity selected before the durable job started. */
  specialist_agent_id: string | null;
  specialist_name: string | null;
  /** Why that identity matched, or why routing was refused. */
  specialist_reason: string | null;
  /** Her half of the conversation — what she asked the agent to do. */
  objective: string;
  status: CrewStatus;
  /** True when she started this herself, having noticed something. */
  unprompted: boolean;
  started_at_unix_ms: number;
  finished_at_unix_ms: number | null;
  /** Runtime's own reading: live for a running job, frozen for a settled one. */
  elapsed_ms: number;
  /** The agent's half — its full returned output. */
  report: string | null;
  /** Why it could not, and never merely "failed". */
  error: string | null;
  worker_pid: number | null;
  retry_of: string | null;
  killed_by_update: boolean;
  /** True once Eevee has actually said this out loud to him. */
  reported: boolean;
  /**
   * What the agent has actually been doing, oldest first.
   *
   * The middle of a job, which used to be invisible: he could see that a
   * deputy was running and, twenty minutes later, what it concluded, with
   * nothing in between — "I need to see Eevee tasking them, the agents'
   * response, and where they are in the process."
   *
   * Written by `script/eevee-claude-agent` as the stream arrives and read by
   * the Rust roster. Absent on a job whose engine predates it, so treat an
   * undefined value as "this one cannot say", never as "idle".
   */
  steps?: CrewStep[];
}

/** One thing an agent did on its way to an answer. */
export interface CrewStep {
  at_unix_ms: number;
  /** "tool", "result", "thinking" or "done". */
  kind: string;
  detail: string;
}

/**
 * Where this agent is, right now, in one line.
 *
 * The newest step that says something about position. A `result` is what came
 * back rather than what it is doing, so it is only used when it is genuinely
 * the last thing that happened — otherwise the most recent tool call wins,
 * because "reading publish.py" is the answer to "where is it".
 */
export function crewCurrentStep(job: CrewJob): CrewStep | null {
  const steps = job.steps ?? [];
  if (steps.length === 0) return null;
  return steps[steps.length - 1] ?? null;
}

/** A short, human label for one step. */
export function crewStepLabel(step: CrewStep): string {
  const detail = step.detail.trim();
  switch (step.kind) {
    case "tool":
      return detail || "running a tool";
    case "result":
      return detail ? `got: ${detail}` : "got a result";
    case "thinking":
      return detail;
    case "done":
      return detail === "failed" ? "finished — failed" : "finished";
    default:
      return detail || step.kind;
  }
}

export interface CrewRoster {
  now_unix_ms: number;
  jobs: CrewJob[];
}

export interface CrewCounts {
  total: number;
  running: number;
  finished: number;
  failed: number;
  cancelled: number;
  /** Settled jobs he has not been told about yet. */
  unheard: number;
}

export function isRunning(job: CrewJob): boolean {
  return job.status === "running";
}

/**
 * The moment a settled job settled, falling back to when it started.
 *
 * `finished_at_unix_ms` is optional on records written before it existed, and
 * sorting those to the epoch would bury real history under every new job.
 */
function settledAt(job: CrewJob): number {
  return job.finished_at_unix_ms ?? job.started_at_unix_ms;
}

/**
 * Newest first, with live work above settled work.
 *
 * Two groups rather than one flat sort, and the reason is the failure a flat
 * sort has: a job started an hour ago and still running would sit below five
 * quick ones that came and went since, so the one thing on this page that is
 * actually happening right now would be the hardest thing on it to find. The
 * running set is small by construction (the runtime caps concurrency), so
 * floating it costs nothing and makes "is anything working?" answerable at a
 * glance.
 *
 * Within each group, newest first — running jobs by when they started, settled
 * jobs by when they settled, because "what just came back" is the question the
 * lower half exists to answer.
 *
 * Pure: returns a new array and never mutates the input.
 */
export function orderCrewJobs(jobs: readonly CrewJob[]): CrewJob[] {
  const running = jobs
    .filter(isRunning)
    .slice()
    .sort((a, b) => b.started_at_unix_ms - a.started_at_unix_ms);
  const settled = jobs
    .filter((job) => !isRunning(job))
    .slice()
    .sort((a, b) => settledAt(b) - settledAt(a));
  return [...running, ...settled];
}

/**
 * How long this job has been going, against the wall clock the HUD is ticking
 * on.
 *
 * A running job is measured live, so the number on screen moves; a settled one
 * reports what the runtime measured and never moves again. Taking the runtime's
 * `elapsed_ms` for a running job instead would freeze the counter between polls,
 * which is the exact tell that made background work feel imaginary.
 *
 * Clamped at zero: a poll answered a moment before the clock tick can otherwise
 * render "-1s".
 */
export function crewElapsedMs(job: CrewJob, nowUnixMs: number): number {
  if (!isRunning(job)) {
    return Math.max(0, job.elapsed_ms);
  }
  return Math.max(0, nowUnixMs - job.started_at_unix_ms);
}

/** `7s`, `4m 12s`, `1h 06m`. Monospace-friendly and never approximate below a minute. */
export function elapsedLabel(ms: number): string {
  const total = Math.max(0, Math.floor(ms / 1000));
  const seconds = total % 60;
  const minutes = Math.floor(total / 60) % 60;
  const hours = Math.floor(total / 3600);
  if (hours > 0) {
    return `${hours}h ${String(minutes).padStart(2, "0")}m`;
  }
  if (minutes > 0) {
    return `${minutes}m ${String(seconds).padStart(2, "0")}s`;
  }
  return `${seconds}s`;
}

/**
 * The status in words a person reads at a glance.
 *
 * These were WORKING / REPORTED / FAILED / STOPPED — shouted, and "REPORTED"
 * was ambiguous between "the agent reported" and "Eevee told you". The owner,
 * 2026-08-05: "The new crew page is very confusing to read." A row's first job
 * is to say whether the thing is still going, so the words are the plainest
 * ones that carry that.
 */
const STATUS_LABEL: Record<CrewStatus, string> = {
  running: "Running",
  finished: "Done",
  failed: "Failed",
  cancelled: "Stopped",
};

export function crewStatusLabel(status: CrewStatus): string {
  return STATUS_LABEL[status];
}

/**
 * The objective as ONE line, for the collapsed row.
 *
 * She hands agents multi-paragraph briefs, and the row printed every word of
 * them — fifty rows of prose with no way to scan past it, which is the page
 * the owner called confusing. The full text is still one click away in the
 * expanded detail; this is the line he reads to decide whether to open it.
 *
 * All whitespace collapses, so a brief that opens with a heading and a blank
 * line does not arrive as a heading alone.
 */
export function crewObjectiveLine(job: CrewJob, limit = 90): string {
  const flat = job.objective.replace(/\s+/g, " ").trim();
  if (flat === "") return "No objective was recorded.";
  if (flat.length <= limit) return flat;
  // Cut on a word boundary when there is one near the limit; a mid-word slice
  // reads as damage rather than as a summary.
  const slice = flat.slice(0, limit);
  const lastSpace = slice.lastIndexOf(" ");
  const cut = lastSpace > limit * 0.6 ? slice.slice(0, lastSpace) : slice;
  return `${cut.trimEnd()}…`;
}

/**
 * The right-hand figure on a collapsed row: how long a live job has been going,
 * or when a settled one finished.
 *
 * Two different questions, and only one of them is interesting per row. While
 * it runs, the useful number is the one that keeps moving. Once it is done, it
 * is when — the elapsed figure survives in the expanded detail.
 */
export function crewWhenLabel(
  job: CrewJob,
  nowUnixMs: number,
  formatClock: (unixMs: number) => string,
): string {
  if (isRunning(job)) return elapsedLabel(crewElapsedMs(job, nowUnixMs));
  const at = job.finished_at_unix_ms;
  return at === null ? "—" : formatClock(at);
}

/**
 * Whether Eevee has actually said this one out loud to him, in a sentence.
 *
 * The row used to carry a "TOLD YOU / yes" pair, which reads like jargon and
 * meant nothing to anyone who had not read the runtime.
 */
export function crewSpokenLabel(job: CrewJob): string {
  if (isRunning(job)) return "Still working — nothing to tell you yet.";
  return job.reported
    ? "Eevee has told you about this."
    : "Eevee has not told you about this yet.";
}

/** Internal execution availability without exposing worker identity or process IDs. */
export function crewWorkerLabel(job: CrewJob): string {
  return job.worker_pid === null
    ? "No execution process attached."
    : "Execution process is active.";
}

export function summarizeCrew(jobs: readonly CrewJob[]): CrewCounts {
  const counts: CrewCounts = {
    total: jobs.length,
    running: 0,
    finished: 0,
    failed: 0,
    cancelled: 0,
    unheard: 0,
  };
  for (const job of jobs) {
    counts[job.status] += 1;
    if (!isRunning(job) && !job.reported) {
      counts.unheard += 1;
    }
  }
  return counts;
}

/**
 * The one-line headline for the surface.
 *
 * Says what is true rather than padding: live work if there is any, otherwise
 * the last thing that came back, otherwise the honest absence.
 */
export function crewHeadline(jobs: readonly CrewJob[]): string {
  const counts = summarizeCrew(jobs);
  if (counts.total === 0) {
    return "No agents have been dispatched.";
  }
  if (counts.running > 0) {
    return counts.running === 1
      ? "1 agent working."
      : `${counts.running} agents working.`;
  }
  if (counts.failed > 0 && counts.finished === 0) {
    return counts.failed === 1
      ? "Nothing running. The last job failed."
      : `Nothing running. ${counts.failed} jobs failed.`;
  }
  return "Nothing running.";
}

/**
 * What the agent said, or the honest reason there is nothing to show.
 *
 * A running job returns `null` — not an empty string, and not a placeholder
 * that reads like an answer. Eevee is held to "never claim a result without
 * direct evidence"; a surface that renders "—" where a report will go is the
 * same claim in a quieter font.
 */
export function crewReport(job: CrewJob): string | null {
  const report = job.report?.trim();
  return report !== undefined && report !== "" ? report : null;
}

/* `crewReportPreview` / `crewReportHasMore` cut the report down to its first
   line for a collapsed row that also printed the whole objective. The row is
   one line now and shows the OBJECTIVE (crewObjectiveLine); the report is not
   previewed at all, it is either open or it is not. */

/**
 * The reason a row failed, in the order that is useful to read.
 *
 * An update-killed job leads with that, because nothing was wrong with the job
 * — the runtime restarted underneath it — and reporting it as a plain failure
 * teaches him to distrust a crew that behaved correctly.
 */
export function crewFailureReason(job: CrewJob): string | null {
  if (job.killed_by_update) {
    const detail = job.error?.trim();
    return detail !== undefined && detail !== ""
      ? `Stopped by an app update — ${detail}`
      : "Stopped by an app update. Nothing was wrong with the job.";
  }
  const error = job.error?.trim();
  return error !== undefined && error !== "" ? error : null;
}

/**
 * Who asked for this job. The distinction is the whole point of `unprompted`.
 *
 * Was "HER CALL" / "YOU ASKED" — two chips of shouted jargon on every collapsed
 * row, competing with the status for the same glance. It is a sentence now, and
 * it lives in the expanded detail where the question is actually being asked.
 */
export function crewOriginLabel(job: CrewJob): string {
  return job.unprompted
    ? "Eevee started this herself."
    : "You asked for this.";
}

/**
 * Whether the dock should offer this widget at all.
 *
 * "Has ever recorded a deputy" rather than "has one running": a page listing
 * what came back is most useful precisely when nothing is running, and a dock
 * entry that goes dead the moment the work finishes would hide the answers.
 */
export function crewAvailable(jobs: readonly CrewJob[]): boolean {
  return jobs.length > 0;
}

export const CREW_UNAVAILABLE_REASON =
  "No agents have been dispatched yet.";

/*
 * ── The company map's plain-English condenser (owner, 2026-08-06 night:
 * agents "should be speaking in plain english, not code, mumbled words, or
 * three paragraph long essays") ──────────────────────────────────────────
 *
 * The dialogue panel shows the agent's reply as at most TWO sentences.
 * Code fences and inline backticks are dropped rather than rendered — a
 * shell transcript is not a sentence — and the full report stays one
 * disclosure away, so nothing is hidden, only condensed.
 */
export function crewPlainReply(job: CrewJob): string | null {
  const report = crewReport(job);
  if (report === null) return null;
  const prose = report
    .replace(/```[\s\S]*?```/g, " ")
    .replace(/`[^`]*`/g, " ")
    .replace(/\s+/g, " ")
    .trim();
  if (prose === "") return null;
  const sentences = prose.split(/(?<=[.!?])\s+/).slice(0, 2);
  let plain = sentences.join(" ");
  if (plain.length > 280) plain = `${plain.slice(0, 277).trimEnd()}…`;
  return plain;
}

/** Unique specialists, in first-seen order — the map's department ring. */
export function crewSpecialists(
  jobs: readonly CrewJob[],
): { name: string; jobs: CrewJob[] }[] {
  const byName = new Map<string, CrewJob[]>();
  for (const job of orderCrewJobs(jobs)) {
    const name = job.specialist_name ?? "Unrouted";
    const bucket = byName.get(name);
    if (bucket === undefined) byName.set(name, [job]);
    else bucket.push(job);
  }
  return [...byName.entries()].map(([name, grouped]) => ({
    name,
    jobs: grouped,
  }));
}
