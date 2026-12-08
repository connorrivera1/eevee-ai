import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import { GoalExecutionSection } from "./GoalExecutionSection";

describe("GoalExecutionSection", () => {
  it("exposes a bounded owner-objective planner alongside durable goal state", () => {
    const html = renderToStaticMarkup(
      <GoalExecutionSection
        goals={[]}
        approvals={[]}
        onStartGoal={vi.fn()}
        onInspectRuntime={vi.fn()}
        onCancel={vi.fn()}
        onPause={vi.fn()}
        onPauseAll={vi.fn()}
        onReprioritize={vi.fn()}
        onResume={vi.fn()}
        onResumeAll={vi.fn()}
        snapshotRevision={1}
      />,
    );

    expect(html).toContain('aria-label="Goal execution"');
    expect(html).toContain('id="goal-objective"');
    expect(html).toContain('maxLength="4096"');
    expect(html).toContain("Run goal");
    expect(html).toContain("No active goals.");
  });
});
