import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { AgentExecutionSection } from "./AgentExecutionSection";
import {
  agentCostLabel,
  agentExecutionStatusLabel,
  boundedBudgetPercent,
  hasVerifiedAgentCompletion,
  orderedAgentExecutions,
  visibleAgentExecutions,
} from "./agentExecutionModel";
import type { AgentExecutionView } from "./agentExecutionModel";

function execution(
  overrides: Partial<AgentExecutionView> = {},
): AgentExecutionView {
  return {
    execution_id: "execution-1",
    goal_id: "goal-1",
    step_id: "step-1",
    objective: "Inspect the verified runtime projection",
    worker_id: "eevee.worker.registered-tool-executor",
    worker_version: "1.0.0",
    status: "running",
    attempt_count: 1,
    max_attempts: 3,
    wall_clock_used_ms: 250,
    wall_clock_budget_ms: 1_000,
    tool_calls_used: 1,
    tool_calls_budget: 1,
    output_bytes_used: 512,
    output_bytes_budget: 2_048,
    cost: {
      availability: "unavailable",
      unavailable_reason: "Local execution has no provider cost meter",
    },
    verified_evidence_ids: [],
    updated_at_unix_ms: 100,
    ...overrides,
  };
}

describe("agent execution model", () => {
  it("orders attention states first and preserves all active work", () => {
    const executions = [
      execution({
        execution_id: "complete",
        status: "completed",
        verified_evidence_ids: ["proof"],
        updated_at_unix_ms: 300,
      }),
      execution({
        execution_id: "running",
        status: "running",
        updated_at_unix_ms: 200,
      }),
      execution({
        execution_id: "approval",
        status: "awaiting_approval",
        updated_at_unix_ms: 100,
      }),
    ];
    expect(
      orderedAgentExecutions(executions).map((item) => item.execution_id),
    ).toEqual(["approval", "running", "complete"]);

    const manyActive = Array.from({ length: 12 }, (_, index) =>
      execution({
        execution_id: `active-${index}`,
        updated_at_unix_ms: index,
      }),
    );
    expect(visibleAgentExecutions(manyActive).executions).toHaveLength(12);
  });

  it("bounds percentages and reports unavailable cost honestly", () => {
    expect(boundedBudgetPercent(50, 100)).toBe(50);
    expect(boundedBudgetPercent(150, 100)).toBe(100);
    expect(boundedBudgetPercent(-1, 100)).toBe(0);
    expect(boundedBudgetPercent(1, 0)).toBe(0);
    expect(agentCostLabel(execution().cost)).toContain(
      "no provider cost meter",
    );
    expect(
      agentCostLabel({
        availability: "metered",
        currency: "USD",
        accrued_microunits: 12_500,
      }),
    ).toBe("USD 0.012500");
  });

  it("never accepts evidence-free completed state as verified", () => {
    expect(
      hasVerifiedAgentCompletion(execution({ status: "completed" })),
    ).toBe(false);
    expect(
      hasVerifiedAgentCompletion(
        execution({
          status: "completed",
          verified_evidence_ids: ["evidence-1"],
        }),
      ),
    ).toBe(true);
    expect(agentExecutionStatusLabel("awaiting_approval")).toBe(
      "AWAITING APPROVAL",
    );
  });
});

describe("AgentExecutionSection", () => {
  it("shows EEVEE-owned lifecycle, bounded usage, cost availability, and evidence", () => {
    const html = renderToStaticMarkup(
      <AgentExecutionSection
        executions={[
          execution({
            status: "completed",
            verified_evidence_ids: ["agent-proof-1"],
          }),
        ]}
      />,
    );
    expect(html).toContain('aria-label="Background work"');
    expect(html).toContain("COMPLETED");
    expect(html).toContain("EEVEE-managed");
    expect(html).not.toContain("eevee.worker.registered-tool-executor");
    expect(html).not.toContain("1.0.0");
    expect(html).toContain("1/3");
    expect(html).toContain("250 ms / 1.0 s");
    expect(html).toContain("Local execution has no provider cost meter");
    expect(html).toContain("agent-proof-1");
    expect(html).not.toContain("Completion is unverified");
  });

  it("shows blockers and failures without requiring raw worker output", () => {
    const html = renderToStaticMarkup(
      <AgentExecutionSection
        executions={[
          execution({
            status: "failed",
            failure_code: "verification_failed",
            failure_summary: "Independent verification did not pass",
            blocker_code: "dependency_missing",
            blocker_summary: "The registered dependency is unavailable",
          }),
        ]}
      />,
    );
    expect(html).toContain("verification_failed");
    expect(html).toContain("Independent verification did not pass");
    expect(html).toContain("The registered dependency is unavailable");
    expect(html).not.toContain("provider_payload");
    expect(html).not.toContain("tool_arguments");
  });

  it("flags impossible evidence-free completion", () => {
    const html = renderToStaticMarkup(
      <AgentExecutionSection
        executions={[execution({ status: "completed" })]}
      />,
    );
    expect(html).toContain(
      "Completion is unverified because no confirmed evidence is attached.",
    );
  });
});
