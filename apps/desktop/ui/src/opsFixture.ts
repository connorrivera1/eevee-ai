// Fixture builder for the Ops surface's tests and the DEV preview flow ONLY.
// Same contract as `ambientHudFixture` / `missionControlFixture`: every value
// is obviously fictional, and nothing here may ever ship as a default or stand
// in for live data in a real render path.
//
// The shape is `CrewJob` from `crewModel.ts` — the runtime's own record of a
// dispatched agent job — because the Ops board renders exactly that and
// nothing invented. Objectives are worded so `teamForJob`'s keyword routing
// lands each job on a stable team, which keeps the rendered team names
// deterministic without this file reaching into `crewTeams` itself.
import type { CrewJob } from "./crewModel";

export const FIXTURE_NOW_UNIX_MS = 1_750_000_000_000;

const MINUTE_MS = 60_000;
const HOUR_MS = 60 * MINUTE_MS;

/** One fully-populated fictional job; overrides win field by field. */
function fixtureJob(overrides: Partial<CrewJob> & { id: string }): CrewJob {
  return {
    specialist_agent_id: "fixture-agent-000",
    specialist_name: "Fixture Placeholder",
    specialist_reason: "FIXTURE — deterministic test routing.",
    objective: "FIXTURE — stand in for a real objective.",
    status: "finished",
    unprompted: false,
    started_at_unix_ms: FIXTURE_NOW_UNIX_MS - HOUR_MS,
    finished_at_unix_ms: FIXTURE_NOW_UNIX_MS - HOUR_MS + 5 * MINUTE_MS,
    elapsed_ms: 5 * MINUTE_MS,
    report: "FIXTURE — a wholly fictional report body.",
    error: null,
    worker_pid: null,
    retry_of: null,
    killed_by_update: false,
    reported: true,
    ...overrides,
  };
}

/**
 * A roster exercising every lane the board draws: two running jobs, answers
 * he has and has not heard, one failure with its reason, one stopped job
 * that came back while she could not say it.
 *
 * `overrides[i]` merges into the i-th job, so a test can flip one field
 * (`buildOpsJobsFixture([{ status: "failed" }])`) without restating the rest.
 */
export function buildOpsJobsFixture(
  overrides: readonly Partial<CrewJob>[] = [],
): CrewJob[] {
  const now = FIXTURE_NOW_UNIX_MS;
  const jobs: CrewJob[] = [
    // RUNNING — dispatched four minutes ago, still going. "build" routes it
    // to Engineering.
    fixtureJob({
      id: "fixture-job-run-1",
      specialist_agent_id: "fixture-agent-eng-01",
      specialist_name: "Fixture Rivera",
      specialist_reason: "FIXTURE ENG — build work goes to the build desk.",
      objective:
        "FIXTURE — trace the flaky sandbox build and say exactly why it reddens on the second pass.",
      status: "running",
      started_at_unix_ms: now - 4 * MINUTE_MS - 10_000,
      finished_at_unix_ms: null,
      // Stale on purpose: what the runtime measured at the last poll. The
      // surface must measure a running job live, not trust this.
      elapsed_ms: 1_000,
      report: null,
      worker_pid: 4242,
      reported: false,
    }),
    // RUNNING — her own initiative, seconds old. "monitor" routes to Runtime.
    fixtureJob({
      id: "fixture-job-run-2",
      specialist_agent_id: "fixture-agent-run-01",
      specialist_name: "Fixture Okafor",
      specialist_reason: "FIXTURE RUNTIME — watches are runtime work.",
      objective: "FIXTURE — monitor the fixture feed watchdog overnight.",
      status: "running",
      unprompted: true,
      started_at_unix_ms: now - 22_000,
      finished_at_unix_ms: null,
      elapsed_ms: 0,
      report: null,
      worker_pid: 4243,
      reported: false,
    }),
    // FINISHED and heard. "retention" routes to Analytics.
    fixtureJob({
      id: "fixture-job-done-1",
      specialist_agent_id: "fixture-agent-ana-01",
      specialist_name: "Fixture Tanaka",
      specialist_reason: "FIXTURE ANALYTICS — retention reads are theirs.",
      objective: "FIXTURE — summarize the fixture retention dip in plain words.",
      started_at_unix_ms: now - 52 * MINUTE_MS,
      finished_at_unix_ms: now - 30 * MINUTE_MS,
      elapsed_ms: 22 * MINUTE_MS,
      report: "FIXTURE — the dip is an artifact of the fictional sample.",
    }),
    // FINISHED but NOT heard — the answer came back while she could not say
    // it. This is the board's NEEDS HIM lane. "poster" routes to Ads.
    fixtureJob({
      id: "fixture-job-done-unheard",
      specialist_agent_id: "fixture-agent-ads-01",
      specialist_name: "Fixture Marchetti",
      specialist_reason: "FIXTURE ADS — poster copy is marketing work.",
      objective: "FIXTURE — draft the fixture launch poster copy, two lines.",
      started_at_unix_ms: now - 18 * MINUTE_MS,
      finished_at_unix_ms: now - 6 * MINUTE_MS,
      elapsed_ms: 12 * MINUTE_MS,
      report: "FIXTURE — two fictional lines, ready to read.",
      reported: false,
    }),
    // FINISHED and heard, older. "inbox" routes to Customer Service.
    fixtureJob({
      id: "fixture-job-done-2",
      specialist_agent_id: "fixture-agent-cs-01",
      specialist_name: "Fixture Bellweather",
      specialist_reason: "FIXTURE CS — the inbox is their desk.",
      objective: "FIXTURE — reply to the fixture support inbox backlog.",
      started_at_unix_ms: now - 3 * HOUR_MS,
      finished_at_unix_ms: now - 2 * HOUR_MS,
      elapsed_ms: HOUR_MS,
      report: "FIXTURE — nine fictional drafts staged for approval.",
    }),
    // FAILED, with the reason on record and already heard. "upload" routes
    // to Publication.
    fixtureJob({
      id: "fixture-job-failed-1",
      specialist_agent_id: "fixture-agent-pub-01",
      specialist_name: "Fixture Delgado",
      specialist_reason: "FIXTURE PUB — uploads are publication work.",
      objective: "FIXTURE — upload the fixture short to the practice channel.",
      status: "failed",
      started_at_unix_ms: now - 90 * MINUTE_MS,
      finished_at_unix_ms: now - 80 * MINUTE_MS,
      elapsed_ms: 10 * MINUTE_MS,
      report: null,
      error: "FIXTURE — the practice channel refused the fictional key.",
    }),
    // STOPPED, and he has not been told — an unheard outcome, so it is
    // blocked on him too. "revenue" routes to Sales.
    fixtureJob({
      id: "fixture-job-stopped-unheard",
      specialist_agent_id: "fixture-agent-sales-01",
      specialist_name: "Fixture Holloway",
      specialist_reason: "FIXTURE SALES — revenue sheets are their desk.",
      objective: "FIXTURE — comb the fixture revenue sheet for drift.",
      status: "cancelled",
      started_at_unix_ms: now - 40 * MINUTE_MS,
      finished_at_unix_ms: now - 38 * MINUTE_MS,
      elapsed_ms: 2 * MINUTE_MS,
      report: null,
      reported: false,
    }),
  ];
  return jobs.map((job, index) => ({ ...job, ...(overrides[index] ?? {}) }));
}
