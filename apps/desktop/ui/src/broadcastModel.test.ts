import { describe, expect, it } from "vitest";
import { BROADCAST_SURFACE_IDS, buildBroadcast, findChapter } from "./broadcastModel";
import type { MissionControlSnapshot } from "./types";

const EMPTY = null;

function chapter(id: string, snapshot: MissionControlSnapshot | null) {
  return buildBroadcast(snapshot).find((entry) => entry.id === id)!;
}

describe("buildBroadcast", () => {
  it("builds one addressable chapter per surface the owner can reach", () => {
    const chapters = buildBroadcast(EMPTY);

    expect(chapters.map((entry) => entry.id).sort()).toEqual(
      [...BROADCAST_SURFACE_IDS].sort(),
    );
    for (const id of BROADCAST_SURFACE_IDS) {
      expect(findChapter(chapters, id), id).toBeDefined();
    }
    expect(findChapter(chapters, null)).toBeUndefined();
    expect(findChapter(chapters, "nonexistent")).toBeUndefined();
  });

  it("says a subsystem is empty rather than hiding it", () => {
    for (const entry of buildBroadcast(EMPTY)) {
      expect(entry.cells, entry.id).toHaveLength(0);
      expect(entry.emptyLine.trim().length, entry.id).toBeGreaterThan(0);
    }
  });

  it("lists what Eevee touched outside itself, newest and worst first", () => {
    const machine = chapter("machine", {
      tools: [
        {
          tool_id: "eevee.application.open",
          name: "open_application",
          server: "desktop",
          permission_scope: "desktop:open",
          risk: "medium",
          approval_requirement: "consequence_based",
          available: true,
          availability: "available",
        },
      ],
      tool_activity: [
        {
          invocation_id: "i1",
          goal_id: "g",
          step_id: "s",
          attempt_id: "a",
          tool_id: "eevee.application.open",
          tool_version: "1",
          tool_name: "open_application",
          status: "running",
          requested_at_unix_ms: 10,
          started_at_unix_ms: 10,
          evidence_count: 0,
          evidence: [],
        },
        {
          invocation_id: "i2",
          goal_id: "g",
          step_id: "s",
          attempt_id: "a",
          tool_id: "eevee.workspace.read_file",
          tool_version: "1",
          tool_name: "workspace__read_file",
          status: "verified",
          requested_at_unix_ms: 1,
          started_at_unix_ms: 1,
          completed_at_unix_ms: 401,
          evidence_count: 2,
          evidence: [],
        },
      ],
    } as unknown as MissionControlSnapshot);

    expect(machine.title).toBe("ON YOUR MACHINE");
    expect(machine.subtitle).toContain("1 live");
    expect(machine.cells[0].tag).toBe("desktop");
    expect(machine.cells[0].title).toBe("open_application");
    expect(machine.cells[0].tone).toBe("running");
    expect(machine.cells[1].tone).toBe("settled");
    expect(machine.cells[1].detail).toContain("2 receipts");
  });

  it("titles the tool lattice with the real contract count", () => {
    const tools = chapter("tools", {
      tools: [
        {
          tool_id: "eevee.runtime.inspect",
          name: "runtime__inspect",
          server: "runtime",
          permission_scope: "runtime:read",
          risk: "read_only",
          approval_requirement: "never",
          available: true,
          availability: "available",
        },
        {
          tool_id: "eevee.rankforge.publish",
          name: "rankforge__publish",
          server: "rankforge",
          permission_scope: "rankforge:publish",
          risk: "high",
          approval_requirement: "always",
          available: false,
          availability: "unavailable",
          unavailable_reason: "channel token missing",
        },
      ],
    } as MissionControlSnapshot);

    expect(tools.title).toBe("2 REAL TOOLS · WIRED");
    expect(tools.subtitle).toBe("1 available · 1 held back");
    expect(tools.cells.map((cell) => cell.title)).toEqual([
      "rankforge__publish",
      "runtime__inspect",
    ]);
    expect(tools.cells[0].tone).toBe("fault");
    expect(tools.cells[0].detail).toBe("channel token missing");
    expect(tools.cells[1].tone).toBe("settled");
  });

  it("numbers agents in attention order and reports their live status", () => {
    const agents = chapter("agents", {
      agent_executions: [
        {
          execution_id: "done",
          objective: "Finish the rollup",
          worker_id: "w1",
          status: "completed",
          wall_clock_used_ms: 100,
          wall_clock_budget_ms: 100,
          tool_calls_used: 1,
          updated_at_unix_ms: 2,
          verified_evidence_ids: ["e"],
        },
        {
          execution_id: "blocked",
          objective: "Publish the short",
          worker_id: "w2",
          status: "blocked",
          wall_clock_used_ms: 30,
          wall_clock_budget_ms: 120,
          tool_calls_used: 1,
          updated_at_unix_ms: 3,
          verified_evidence_ids: [],
        },
      ],
    } as unknown as MissionControlSnapshot);

    expect(agents.cells.map((cell) => cell.tag)).toEqual(["TASK-01", "TASK-02"]);
    expect(agents.cells[0].title).toBe("Publish the short");
    expect(agents.cells[0].tone).toBe("fault");
    expect(agents.cells[1].tone).toBe("settled");
    expect(agents.subtitle).toBe("1 running · 2 tracked");
  });

  it("counts awaiting approvals ahead of captured evidence in the receipts chapter", () => {
    const receipts = chapter("receipts", {
      pending_approvals: [
        {
          id: "a1",
          actor: "eevee.rankforge",
          capability: "rankforge:publish",
          scope: "channel",
          reason: "external",
          status: "pending",
        },
      ],
      goals: [
        {
          goal_id: "g",
          owner_request: "",
          objective: "",
          status: "executing",
          attempts: 1,
          max_attempts: 3,
          completed_steps: [],
          blockers: [],
          allowed_actions: [],
          created_at_unix_ms: 0,
          updated_at_unix_ms: 0,
          revision: 1,
          evidence: [
            {
              evidence_id: "e1",
              kind: "artifact",
              label: "Clips fetched",
              summary: "",
              verification_status: "confirmed",
              basis: "direct",
              source: "tool",
              captured_at_unix_ms: 0,
            },
          ],
        },
      ],
    } as unknown as MissionControlSnapshot);

    expect(receipts.cells[0].tag).toBe("APPROVAL");
    expect(receipts.cells[0].tone).toBe("waiting");
    expect(receipts.cells[1].tone).toBe("settled");
    expect(receipts.subtitle).toBe("1 verified · 1 captured · 1 awaiting you");
  });
});
