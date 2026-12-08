import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { ToolActivitySection } from "./ToolActivitySection";
import {
  confirmedEvidenceCount,
  orderedToolActivity,
  toolActivityStartedLabel,
  toolActivityStatusLabel,
  toolActivityTimeLabel,
  visibleToolActivity,
} from "./toolActivityModel";
import type { ToolActivityView } from "./types";

function activity(
  overrides: Partial<ToolActivityView> = {},
): ToolActivityView {
  return {
    invocation_id: "invocation-1",
    goal_id: "goal-1",
    step_id: "step-1",
    attempt_id: "attempt-1",
    tool_id: "eevee.runtime.inspect",
    tool_version: "1.0.0",
    tool_name: "runtime__inspect",
    status: "verified",
    outcome: "succeeded",
    requested_at_unix_ms: 100,
    started_at_unix_ms: 110,
    completed_at_unix_ms: 135,
    evidence_count: 1,
    evidence: [
      {
        evidence_id: "evidence-1",
        criterion_id: "runtime-ready",
        verdict: "verified",
        basis: "direct",
        recorded_at_unix_ms: 135,
      },
    ],
    ...overrides,
  };
}

describe("tool activity model", () => {
  it("keeps failures and active work visible before bounded history", () => {
    const entries = Array.from({ length: 14 }, (_, index) =>
      activity({
        invocation_id: `invocation-${index}`,
        status: index === 0 ? "failed" : index === 1 ? "running" : "verified",
        completed_at_unix_ms: index === 1 ? undefined : index,
        started_at_unix_ms: index,
      }),
    );

    expect(
      orderedToolActivity(entries).slice(0, 2).map((entry) => entry.status),
    ).toEqual(["failed", "running"]);
    const visible = visibleToolActivity(entries);
    expect(visible.activity).toHaveLength(12);
    expect(visible.hiddenCount).toBe(2);
  });

  it("counts only direct verified evidence and formats honest timing", () => {
    const entry = activity({
      started_at_unix_ms: 100,
      completed_at_unix_ms: 1_600,
      evidence: [
        activity().evidence[0],
        {
          evidence_id: "evidence-inferred",
          criterion_id: "runtime-ready",
          verdict: "verified",
          basis: "inferred",
          recorded_at_unix_ms: 120,
        },
        {
          evidence_id: "evidence-rejected",
          criterion_id: "runtime-ready",
          verdict: "rejected",
          basis: "direct",
          recorded_at_unix_ms: 130,
        },
      ],
    });
    expect(confirmedEvidenceCount(entry.evidence)).toBe(1);
    expect(toolActivityTimeLabel(entry)).toBe("1.5 s");
    expect(toolActivityStartedLabel(0)).toBe("1970-01-01 00:00:00");
    expect(
      toolActivityTimeLabel({
        started_at_unix_ms: 100,
      }),
    ).toBe("In progress");
    expect(toolActivityStatusLabel("timed_out")).toBe("TIMED OUT");
  });
});

describe("ToolActivitySection", () => {
  it("renders registered tool metadata and evidence links without raw payloads", () => {
    const html = renderToStaticMarkup(
      <ToolActivitySection activity={[activity()]} />,
    );

    expect(html).toContain('aria-label="Tool activity"');
    expect(html).toContain("runtime__inspect");
    expect(html).toContain("goal-1");
    expect(html).toContain("step-1");
    expect(html).toContain("1970-01-01 00:00:00");
    expect(html).toContain("Evidence 1/1 confirmed");
    expect(html).toContain("evidence-1");
    expect(html).not.toContain("arguments");
    expect(html).not.toContain("output");
    expect(html).not.toContain("provider_receipt");
  });

  it("reports empty activity honestly", () => {
    const html = renderToStaticMarkup(
      <ToolActivitySection activity={[]} />,
    );
    expect(html).toContain("No registered tool activity.");
  });
});
