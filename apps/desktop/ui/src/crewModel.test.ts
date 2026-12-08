import { describe, expect, it } from "vitest";
import {
  CREW_UNAVAILABLE_REASON,
  crewAvailable,
  crewElapsedMs,
  crewFailureReason,
  crewHeadline,
  crewObjectiveLine,
  crewOriginLabel,
  crewReport,
  crewSpokenLabel,
  crewStatusLabel,
  crewWhenLabel,
  crewWorkerLabel,
  elapsedLabel,
  isRunning,
  orderCrewJobs,
  summarizeCrew,
  type CrewJob,
} from "./crewModel";

function job(overrides: Partial<CrewJob> & { id: string }): CrewJob {
  return {
    specialist_agent_id: null,
    specialist_name: null,
    specialist_reason: null,
    objective: "look into the fan noise",
    status: "finished",
    unprompted: false,
    started_at_unix_ms: 1_000,
    finished_at_unix_ms: 2_000,
    elapsed_ms: 1_000,
    report: "It is the thermal sensor.",
    error: null,
    worker_pid: null,
    retry_of: null,
    killed_by_update: false,
    reported: true,
    ...overrides,
  };
}

describe("orderCrewJobs", () => {
  it("floats running work above settled work", () => {
    // The failure a flat newest-first sort has: the old running job is the one
    // thing actually happening, and it would sit last.
    const ordered = orderCrewJobs([
      job({ id: "new-finished", started_at_unix_ms: 9_000, finished_at_unix_ms: 9_500 }),
      job({
        id: "old-running",
        status: "running",
        started_at_unix_ms: 1_000,
        finished_at_unix_ms: null,
      }),
    ]);
    expect(ordered.map((entry) => entry.id)).toEqual(["old-running", "new-finished"]);
  });

  it("orders running jobs newest-started first", () => {
    const running = (id: string, at: number) =>
      job({ id, status: "running", started_at_unix_ms: at, finished_at_unix_ms: null });
    const ordered = orderCrewJobs([running("a", 100), running("c", 300), running("b", 200)]);
    expect(ordered.map((entry) => entry.id)).toEqual(["c", "b", "a"]);
  });

  it("orders settled jobs by when they came back, not when they started", () => {
    const ordered = orderCrewJobs([
      // Started first, finished last — the freshest answer on the page.
      job({ id: "slow", started_at_unix_ms: 100, finished_at_unix_ms: 9_000 }),
      job({ id: "quick", started_at_unix_ms: 5_000, finished_at_unix_ms: 5_100 }),
    ]);
    expect(ordered.map((entry) => entry.id)).toEqual(["slow", "quick"]);
  });

  it("falls back to the start time for a record with no finish stamp", () => {
    const ordered = orderCrewJobs([
      job({ id: "older", started_at_unix_ms: 100, finished_at_unix_ms: null }),
      job({ id: "newer", started_at_unix_ms: 400, finished_at_unix_ms: null }),
    ]);
    expect(ordered.map((entry) => entry.id)).toEqual(["newer", "older"]);
  });

  it("never mutates the roster it was handed", () => {
    const input = [
      job({ id: "a", started_at_unix_ms: 1 }),
      job({ id: "b", status: "running", finished_at_unix_ms: null }),
    ];
    orderCrewJobs(input);
    expect(input.map((entry) => entry.id)).toEqual(["a", "b"]);
  });

  it("returns an empty list for an empty roster", () => {
    expect(orderCrewJobs([])).toEqual([]);
  });
});

describe("crewElapsedMs", () => {
  it("measures a running job live, so the counter moves between polls", () => {
    const running = job({
      id: "r",
      status: "running",
      started_at_unix_ms: 10_000,
      finished_at_unix_ms: null,
      // Stale: what the runtime measured when it answered the last poll.
      elapsed_ms: 1_000,
    });
    expect(crewElapsedMs(running, 45_000)).toBe(35_000);
  });

  it("freezes a settled job at what the runtime measured", () => {
    expect(crewElapsedMs(job({ id: "f", elapsed_ms: 4_200 }), 9_999_999)).toBe(4_200);
  });

  it("never renders negative time when the clock lags the poll", () => {
    const running = job({
      id: "r",
      status: "running",
      started_at_unix_ms: 10_000,
      finished_at_unix_ms: null,
    });
    expect(crewElapsedMs(running, 9_000)).toBe(0);
  });
});

describe("elapsedLabel", () => {
  it("reads seconds under a minute", () => {
    expect(elapsedLabel(7_400)).toBe("7s");
  });

  it("pads seconds inside a minute", () => {
    expect(elapsedLabel(4 * 60_000 + 2_000)).toBe("4m 02s");
  });

  it("drops to minutes past an hour", () => {
    expect(elapsedLabel(3_600_000 + 6 * 60_000)).toBe("1h 06m");
  });

  it("clamps below zero", () => {
    expect(elapsedLabel(-500)).toBe("0s");
  });
});

describe("summarizeCrew", () => {
  it("counts each state and the answers he has not heard", () => {
    const counts = summarizeCrew([
      job({ id: "1", status: "running", finished_at_unix_ms: null, reported: false }),
      job({ id: "2", status: "finished", reported: false }),
      job({ id: "3", status: "finished", reported: true }),
      job({ id: "4", status: "failed", error: "no network", reported: false }),
      job({ id: "5", status: "cancelled", reported: true }),
    ]);
    expect(counts).toEqual({
      total: 5,
      running: 1,
      finished: 2,
      failed: 1,
      cancelled: 1,
      // Running work is not an unheard answer; it has no answer yet.
      unheard: 2,
    });
  });

  it("counts nothing for an empty roster", () => {
    expect(summarizeCrew([])).toEqual({
      total: 0,
      running: 0,
      finished: 0,
      failed: 0,
      cancelled: 0,
      unheard: 0,
    });
  });
});

describe("crewHeadline", () => {
  it("says plainly when nothing has ever been dispatched", () => {
    expect(crewHeadline([])).toBe("No agents have been dispatched.");
  });

  it("leads with live work", () => {
    expect(
      crewHeadline([
        job({ id: "a", status: "running", finished_at_unix_ms: null }),
        job({ id: "b", status: "running", finished_at_unix_ms: null }),
        job({ id: "c" }),
      ]),
    ).toBe("2 agents working.");
  });

  it("does not pluralise a single agent", () => {
    expect(
      crewHeadline([job({ id: "a", status: "running", finished_at_unix_ms: null })]),
    ).toBe("1 agent working.");
  });

  it("says so when everything that ran failed", () => {
    expect(
      crewHeadline([job({ id: "a", status: "failed", report: null, error: "no network" })]),
    ).toBe("Nothing running. The last job failed.");
  });

  it("stays quiet when work simply finished", () => {
    expect(crewHeadline([job({ id: "a" })])).toBe("Nothing running.");
  });
});

describe("crewReport", () => {
  it("returns null for a running job rather than a placeholder", () => {
    // A dash where a result will go is a claim in a quieter font.
    expect(
      crewReport(
        job({ id: "r", status: "running", finished_at_unix_ms: null, report: null }),
      ),
    ).toBeNull();
  });

  it("treats whitespace-only output as nothing said", () => {
    expect(crewReport(job({ id: "b", report: "   \n  " }))).toBeNull();
  });

  it("returns the agent's full answer", () => {
    expect(crewReport(job({ id: "a", report: "47 open handles.\nAll from Chrome." })))
      .toBe("47 open handles.\nAll from Chrome.");
  });
});

describe("crewObjectiveLine", () => {
  it("flattens a multi-paragraph brief into one line", () => {
    const line = crewObjectiveLine(
      job({ id: "a", objective: "Check the fans.\n\nThen write it up." }),
      90,
    );
    expect(line).toBe("Check the fans. Then write it up.");
    expect(line).not.toContain("\n");
  });

  it("truncates on a word boundary at the limit", () => {
    const line = crewObjectiveLine(
      job({ id: "a", objective: "alpha bravo charlie delta echo foxtrot" }),
      20,
    );
    expect(line).toBe("alpha bravo charlie…");
    expect(line.length).toBeLessThanOrEqual(21);
  });

  it("cuts mid-word rather than losing most of the line to one long token", () => {
    expect(crewObjectiveLine(job({ id: "a", objective: "x".repeat(50) }), 10))
      .toBe(`${"x".repeat(10)}…`);
  });

  it("says so when there is no objective at all", () => {
    expect(crewObjectiveLine(job({ id: "a", objective: "   " })))
      .toBe("No objective was recorded.");
  });
});

describe("crewWhenLabel", () => {
  const clock = (unixMs: number) => `T+${Math.floor(unixMs / 1000)}`;

  it("ticks the elapsed figure while the job runs", () => {
    const running = job({
      id: "a",
      status: "running",
      started_at_unix_ms: 10_000,
      finished_at_unix_ms: null,
    });
    expect(crewWhenLabel(running, 100_000, clock)).toBe("1m 30s");
  });

  it("shows when a settled job finished, not how long it took", () => {
    expect(crewWhenLabel(job({ id: "a", finished_at_unix_ms: 42_000 }), 100_000, clock))
      .toBe("T+42");
  });

  it("is an honest dash when a settled job never recorded a finish", () => {
    expect(crewWhenLabel(job({ id: "a", finished_at_unix_ms: null }), 100_000, clock))
      .toBe("—");
  });
});

describe("crewFailureReason", () => {
  it("carries the reason, never merely 'failed'", () => {
    expect(crewFailureReason(job({ id: "a", status: "failed", error: "no network" })))
      .toBe("no network");
  });

  it("names an update restart as what it was", () => {
    expect(
      crewFailureReason(
        job({ id: "a", status: "failed", error: null, killed_by_update: true }),
      ),
    ).toBe("Stopped by an app update. Nothing was wrong with the job.");
  });

  it("is null when nothing went wrong", () => {
    expect(crewFailureReason(job({ id: "a" }))).toBeNull();
  });
});

describe("labels and availability", () => {
  it("names each state in plain words, not shouted jargon", () => {
    expect(crewStatusLabel("running")).toBe("Running");
    expect(crewStatusLabel("finished")).toBe("Done");
    expect(crewStatusLabel("failed")).toBe("Failed");
    expect(crewStatusLabel("cancelled")).toBe("Stopped");
  });

  it("distinguishes her own initiative from his request, in a sentence", () => {
    expect(crewOriginLabel(job({ id: "a", unprompted: true })))
      .toBe("Eevee started this herself.");
    expect(crewOriginLabel(job({ id: "b", unprompted: false })))
      .toBe("You asked for this.");
  });

  it("says plainly whether she has told him and whether execution is active", () => {
    expect(crewSpokenLabel(job({ id: "a", reported: true })))
      .toBe("Eevee has told you about this.");
    expect(crewSpokenLabel(job({ id: "b", reported: false })))
      .toBe("Eevee has not told you about this yet.");
    expect(crewSpokenLabel(job({ id: "c", status: "running", reported: false })))
      .toBe("Still working — nothing to tell you yet.");
    expect(crewWorkerLabel(job({ id: "d", worker_pid: null })))
      .toBe("No execution process attached.");
    expect(crewWorkerLabel(job({ id: "e", worker_pid: 91 })))
      .toBe("Execution process is active.");
  });

  it("keeps offering the page after the work has finished", () => {
    expect(crewAvailable([job({ id: "a" })])).toBe(true);
    expect(isRunning(job({ id: "a" }))).toBe(false);
  });

  it("withholds the page, with a reason, when nothing has ever run", () => {
    expect(crewAvailable([])).toBe(false);
    expect(CREW_UNAVAILABLE_REASON).toBe("No agents have been dispatched yet.");
  });
});
