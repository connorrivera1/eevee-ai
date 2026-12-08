import { describe, expect, it } from "vitest";
import type { GoalExecutionSummary, PendingApproval } from "./types";
import {
  approvalAuthorizationLabel,
  goalAttentionCount,
  goalStatusLabel,
  hasConfirmedCompletionEvidence,
  orderedGoals,
  visibleGoals,
} from "./goalExecutionModel";

function goal(
  goalId: string,
  status: GoalExecutionSummary["status"],
  updatedAt: number,
  confirmedEvidence = false,
): GoalExecutionSummary {
  return {
    goal_id: goalId,
    owner_request: `Request ${goalId}`,
    objective: `Objective ${goalId}`,
    status,
    attempts: 1,
    max_attempts: 3,
    completed_steps: [],
    blockers: [],
    evidence: confirmedEvidence
      ? [{
        evidence_id: `evidence-${goalId}`,
        kind: "runtime_state",
        label: "Runtime ready",
        summary: "Runtime reported ready",
        verification_status: "confirmed",
        basis: "direct",
        source: "eevee.runtime.inspect",
        captured_at_unix_ms: updatedAt,
      }]
      : [],
    allowed_actions: status === "blocked" ? ["cancel", "resume"] : [],
    priority: "normal",
    created_at_unix_ms: updatedAt - 1,
    updated_at_unix_ms: updatedAt,
    revision: 1,
  };
}

function approval(id: string, goalId?: string): PendingApproval {
  return {
    id,
    actor: "Eevee",
    capability: "write",
    scope: "one action",
    reason: "Approval required",
    status: "pending",
    binding: goalId
      ? {
        goal_id: goalId,
        step_id: `step-${id}`,
        tool_invocation_id: `tool-${id}`,
        proposed_action: "Write a file",
        consequence: "Changes a local file",
        exact_scope: "one file",
        expires_at_unix_ms: 100,
        authorization: "single_use",
      }
      : undefined,
  };
}

describe("goal execution view model", () => {
  it("orders active work before terminal history", () => {
    const ordered = orderedGoals([
      goal("completed-newer", "completed", 30, true),
      goal("blocked", "blocked", 10),
      goal("executing", "executing", 20),
    ]);
    expect(ordered.map((item) => item.goal_id)).toEqual([
      "executing",
      "blocked",
      "completed-newer",
    ]);
  });

  it("never treats evidence-free completion as verified", () => {
    expect(hasConfirmedCompletionEvidence(goal("missing", "completed", 1))).toBe(false);
    expect(hasConfirmedCompletionEvidence(goal("verified", "completed", 1, true))).toBe(true);
    expect(hasConfirmedCompletionEvidence(goal("running", "executing", 1))).toBe(true);
  });

  it("uses visible text labels for status", () => {
    expect(goalStatusLabel("awaiting_approval")).toBe("AWAITING APPROVAL");
    expect(approvalAuthorizationLabel("single_use")).toBe("Single use");
    expect(approvalAuthorizationLabel({ standing: { scope_digest: "digest" } }))
      .toBe("Standing authorization");
  });

  it("counts unique goals and unbound approvals that need attention", () => {
    expect(goalAttentionCount(
      [
        goal("waiting", "awaiting_approval", 3),
        goal("blocked", "blocked", 2),
        goal("verified", "completed", 1, true),
      ],
      [
        approval("linked", "waiting"),
        approval("unbound"),
      ],
    )).toBe(3);
  });

  it("keeps every active goal visible while bounding completed history", () => {
    const active = Array.from({ length: 10 }, (_, index) =>
      goal(`active-${index}`, "executing", 100 - index),
    );
    const history = Array.from({ length: 12 }, (_, index) =>
      goal(`history-${index}`, "completed", 50 - index, true),
    );

    const display = visibleGoals([...history, ...active]);

    expect(display.goals.filter((item) => item.status === "executing")).toHaveLength(10);
    expect(display.goals.filter((item) => item.status === "completed")).toHaveLength(8);
    expect(display.hiddenHistoryCount).toBe(4);
  });
});
