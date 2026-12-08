import { describe, expect, it } from "vitest";
import {
  agentForJob,
  issueKeyForJob,
  CREW_TEAMS,
  groupJobsByTeam,
  teamForJob,
} from "./crewTeams";
import type { CrewJob } from "./crewModel";

function job(overrides: Partial<CrewJob>): CrewJob {
  return {
    id: "job-1",
    specialist_agent_id: null,
    specialist_name: null,
    specialist_reason: null,
    objective: "Tidy the repo",
    status: "running",
    unprompted: false,
    started_at_unix_ms: 0,
    finished_at_unix_ms: null,
    elapsed_ms: 0,
    report: null,
    error: null,
    worker_pid: null,
    retry_of: null,
    killed_by_update: false,
    reported: false,
    steps: [],
    ...overrides,
  } as CrewJob;
}

describe("the company registry", () => {
  it("keeps eight teams, twenty seats each, two in Runtime", () => {
    expect(CREW_TEAMS).toHaveLength(8);
    for (const team of CREW_TEAMS) {
      expect(team.roster.length).toBe(team.id === "runtime" ? 2 : 20);
      expect(team.charter.length).toBeGreaterThan(10);
    }
  });

  it("never repeats a name across the whole company", () => {
    const names = CREW_TEAMS.flatMap((team) => team.roster);
    expect(new Set(names).size).toBe(names.length);
  });
});

describe("teamForJob", () => {
  it("routes by the job's own words", () => {
    expect(teamForJob(job({ objective: "Queue the Tuesday TikTok upload" })))
      .toBe("publication");
    expect(teamForJob(job({ objective: "Fix the crash in goal planning" })))
      .toBe("engineering");
    expect(teamForJob(job({ objective: "Which videos underperformed this week? Pull the analytics." })))
      .toBe("analytics");
    expect(teamForJob(job({ objective: "Draft a reply to the support email about sync" })))
      .toBe("customer_service");
    expect(teamForJob(job({ objective: "Keep an eye on the publish queue overnight" })))
      .toBe("runtime");
  });

  it("prefers an explicit team recorded on the job", () => {
    const explicit = job({ objective: "anything at all" });
    (explicit as CrewJob & { team?: string }).team = "sales";
    expect(teamForJob(explicit)).toBe("sales");
  });

  it("sends the historical unrouted shim work home to Engineering", () => {
    expect(teamForJob(job({ objective: "Continue the standing project" })))
      .toBe("engineering");
  });
});

describe("agentForJob", () => {
  it("assigns a stable name from the team roster", () => {
    const a = agentForJob(job({ id: "abc", objective: "fix the bug" }));
    const b = agentForJob(job({ id: "abc", objective: "fix the bug" }));
    expect(a.name).toBe(b.name);
    expect(a.team.roster).toContain(a.name);
  });

  it("prefers an explicit agent_name the runtime recorded", () => {
    const explicit = job({ id: "abc", objective: "fix the bug" });
    (explicit as CrewJob & { agent_name?: string }).agent_name = "Grace";
    expect(agentForJob(explicit).name).toBe("Grace");
  });
});

describe("groupJobsByTeam", () => {
  it("lists every team even when quiet, with live names tracked", () => {
    const groups = groupJobsByTeam([
      job({ id: "a", objective: "fix the bug", status: "running" }),
      job({ id: "b", objective: "queue the tiktok upload", status: "finished" }),
    ]);
    expect(groups).toHaveLength(8);
    const engineering = groups.find((group) => group.team.id === "engineering");
    expect(engineering?.jobs).toHaveLength(1);
    expect(engineering?.activeNames.size).toBe(1);
    const sales = groups.find((group) => group.team.id === "sales");
    expect(sales?.jobs).toHaveLength(0);
  });
});

describe("issueKeyForJob — one issue, one owner", () => {
  it("keeps every retry and repair generation with the same agent", () => {
    const first = job({
      id: "job-aaa",
      objective:
        "Self-repair: show_surface failed. Durable repair record: repair-b6f7f1599e444bf7aeee88029d4b6be2",
    });
    const retry = job({
      id: "job-zzz",
      objective:
        "Self-repair (attempt 3): show_surface failed. Durable repair record: repair-B6F7F1599E444BF7AEEE88029D4B6BE2",
    });
    expect(agentForJob(first).name).toBe(agentForJob(retry).name);
    expect(issueKeyForJob(first)).toBe(
      "repair-b6f7f1599e444bf7aeee88029d4b6be2",
    );
  });

  it("follows the retry chain when no repair record is named", () => {
    const root = job({ id: "job-root", objective: "fix the flaky test" });
    const retry = job({
      id: "job-retry",
      objective: "fix the flaky test",
      retry_of: "job-root",
    });
    expect(agentForJob(root).name).toBe(agentForJob(retry).name);
  });
});
