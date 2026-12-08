import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import { SchedulingSection } from "./SchedulingSection";
import type { SchedulingView } from "./SchedulingSection";

function scheduling(): SchedulingView {
  return {
    supervisor: {
      status: "healthy",
      degraded: false,
      last_tick_at_unix_ms: null,
      next_wake_at_unix_ms: 20_000,
      enabled_schedules: 1,
      queued_jobs: 0,
      awaiting_approval_jobs: 1,
      blocked_jobs: 0,
    },
    schedules: [
      {
        schedule_id: "schedule-runtime",
        goal_id: "goal-runtime",
        title: "Inspect Eevee runtime",
        tool_id: "eevee.runtime.inspect",
        consequence: "read_only",
        requires_approval: false,
        timezone: "America/New_York",
        next_run_unix_ms: 20_000,
        enabled: true,
        cancelled: false,
        updated_at_unix_ms: 9_000,
      },
    ],
    jobs: [
      {
        job_id: "job-active",
        schedule_id: "schedule-runtime",
        goal_id: "goal-runtime",
        tool_id: "eevee.runtime.inspect",
        scheduled_for_unix_ms: 10_000,
        expires_at_unix_ms: 30_000,
        status: "awaiting_approval",
        attempt_count: 0,
        evidence_count: 0,
        approval_required: true,
        blocker_code: null,
        updated_at_unix_ms: 10_000,
      },
      {
        job_id: "job-failed",
        schedule_id: "schedule-old",
        goal_id: "goal-old",
        tool_id: "eevee.runtime.inspect",
        scheduled_for_unix_ms: 5_000,
        expires_at_unix_ms: 8_000,
        status: "failed",
        attempt_count: 1,
        evidence_count: 1,
        approval_required: false,
        blocker_code: "tool_failed",
        updated_at_unix_ms: 8_000,
      },
    ],
    notifications: [
      {
        notification_id: "notification-1",
        kind: "approval_required",
        schedule_id: "schedule-runtime",
        job_id: "job-active",
        created_at_unix_ms: 10_000,
        acknowledged: false,
      },
    ],
  };
}

function render(view = scheduling()): string {
  return renderToStaticMarkup(
    <SchedulingSection
      scheduling={view}
      onCreateSafeHealthSchedule={vi.fn()}
      onCancelSchedule={vi.fn()}
      onCancelJob={vi.fn()}
    />,
  );
}

describe("SchedulingSection", () => {
  it("renders only fields present in the frozen runtime scheduling summary", () => {
    const html = render();

    expect(html).toContain('aria-label="Schedules"');
    expect(html).toContain("Scheduler supervisor");
    expect(html).toContain("1970-01-01T00:00:20.000Z");
    expect(html).toContain("Inspect Eevee runtime");
    expect(html).toContain("Read Only");
    expect(html).toContain("Active jobs");
    expect(html).toContain("Awaiting Approval");
    expect(html).toContain("Failed jobs");
    expect(html).toContain("tool_failed");
    expect(html).toContain("Approval Required");
    expect(html).toContain("Unacknowledged");
  });

  it("offers only real create and cancellation callbacks", () => {
    const html = render();

    expect(html).toContain("Create Safe Health Schedule");
    expect(html).toContain("Cancel Schedule");
    expect(html).toContain("Cancel Job");
    expect(html).not.toContain("Run Now");
    expect(html).not.toContain(">Acknowledge<");
  });

  it("renders degraded supervision and honest empty states", () => {
    const view = scheduling();
    view.supervisor.status = "degraded";
    view.supervisor.degraded = true;
    view.supervisor.next_wake_at_unix_ms = null;
    view.supervisor.enabled_schedules = 0;
    view.supervisor.awaiting_approval_jobs = 0;
    view.schedules = [];
    view.jobs = [];
    view.notifications = [];
    const html = render(view);

    expect(html).toContain("Scheduler supervision is degraded");
    expect(html).toContain("No schedules are configured.");
    expect(html).toContain("No scheduler notifications.");
    expect(html).toContain("Active jobs");
    expect(html).toContain("Failed jobs");
  });
});
