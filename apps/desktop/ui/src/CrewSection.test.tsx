import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import CrewSection from "./CrewSection";
import { crewPlainReply, crewSpecialists, type CrewJob } from "./crewModel";

const NOW = 1_754_500_000_000;

function job(overrides: Partial<CrewJob>): CrewJob {
  return {
    id: "job-1",
    specialist_agent_id: "researcher",
    specialist_name: "Researcher",
    specialist_reason: "matched the ask",
    objective: "Find out when the farmers market opens tomorrow.",
    status: "running",
    unprompted: false,
    started_at_unix_ms: NOW - 120_000,
    finished_at_unix_ms: null,
    elapsed_ms: 120_000,
    report: null,
    error: null,
    worker_pid: 4242,
    retry_of: null,
    killed_by_update: false,
    reported: false,
    steps: [],
    ...overrides,
  } as CrewJob;
}

function render(jobs: CrewJob[]): string {
  return renderToStaticMarkup(
    <CrewSection
      jobs={jobs}
      nowUnixMs={NOW}
      formatClock={(ms) => new Date(ms).toISOString().slice(11, 16)}
    />,
  );
}

describe("CrewSection — the company", () => {
  it("draws all eight teams around the core, even when quiet", () => {
    const markup = render([]);
    expect((markup.match(/crew-map-dept /g) ?? []).length).toBe(8);
    expect(markup).toContain("Meridian");
    expect(markup).toContain("Publication");
    expect(markup).toContain("Engineering");
    expect(markup).toContain("Runtime");
    expect(markup).toContain("crew-map-core");
    expect(markup).toContain("8 teams");
  });

  it("routes real work onto a named agent in the right team", () => {
    const markup = render([
      job({ id: "a", objective: "Fix the crash in goal planning" }),
    ]);
    expect(markup).toContain("Engineering: 20 agents, 1 jobs, 1 working now");
    // Every seat renders as its own named node; exactly one is working.
    expect((markup.match(/crew-map-seat /g) ?? []).length).toBe(142);
    expect((markup.match(/is-working/g) ?? []).length).toBe(1);
    expect(markup).toMatch(/aria-label="[A-Z][a-zA-Z-]+ \(Engineering\), working now"/);
  });

  it("keeps the head honest about totals", () => {
    const markup = render([
      job({ id: "a", objective: "fix the bug" }),
      job({ id: "b", objective: "queue the tiktok upload", status: "finished" }),
    ]);
    expect(markup).toContain("2 jobs");
    expect(markup).toContain("1 live");
  });
});

describe("crewPlainReply — plain English, never essays", () => {
  it("condenses a long report to at most two sentences", () => {
    const reply = crewPlainReply(
      job({
        status: "finished",
        report:
          "The market opens at 8am. Parking is free before 9. " +
          "Also I checked three other markets. None open earlier. " +
          "A fifth sentence that must never appear.",
      }),
    );
    expect(reply).toBe("The market opens at 8am. Parking is free before 9.");
  });

  it("drops code fences rather than reciting them", () => {
    const reply = crewPlainReply(
      job({
        status: "finished",
        report: "Done. ```bash\nls -la /tmp\n``` The files are in place.",
      }),
    );
    expect(reply).toContain("Done.");
    expect(reply).not.toContain("ls -la");
  });

  it("returns null when the agent said nothing", () => {
    expect(crewPlainReply(job({ status: "finished", report: null }))).toBeNull();
  });
});

describe("crewSpecialists", () => {
  it("groups by specialist, unrouted last of first-seen order", () => {
    const groups = crewSpecialists([
      job({ id: "a" }),
      job({ id: "b", specialist_name: null, specialist_agent_id: null }),
      job({ id: "c" }),
    ]);
    expect(groups.map((group) => group.name)).toEqual([
      "Researcher",
      "Unrouted",
    ]);
    expect(groups[0].jobs.length).toBe(2);
  });
});
