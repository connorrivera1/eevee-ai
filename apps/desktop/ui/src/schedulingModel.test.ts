import { describe, expect, it, vi } from "vitest";
import {
  activeScheduledJobs,
  dispatchSchedulingAction,
  exactTimestamp,
  failedScheduledJobs,
  scheduleCanBeCancelled,
  verificationSummary,
  visibleNotifications,
} from "./schedulingModel";
import type {
  ScheduledJobView,
  SchedulerNotificationView,
  ScheduleView,
  SchedulingCallbacks,
} from "./schedulingModel";

const schedule: ScheduleView = {
  schedule_id: "schedule-1",
  goal_id: "goal-1",
  title: "Inspect Eevee",
  tool_id: "eevee.runtime.inspect",
  consequence: "read_only",
  requires_approval: false,
  timezone: "America/New_York",
  next_run_unix_ms: null,
  enabled: true,
  cancelled: false,
  updated_at_unix_ms: 10_000,
};

function job(overrides: Partial<ScheduledJobView> = {}): ScheduledJobView {
  return {
    job_id: "job-1",
    schedule_id: "schedule-1",
    goal_id: "goal-1",
    tool_id: "eevee.runtime.inspect",
    status: "queued",
    scheduled_for_unix_ms: 10_000,
    expires_at_unix_ms: 30_000,
    attempt_count: 0,
    evidence_count: 0,
    approval_required: false,
    blocker_code: null,
    updated_at_unix_ms: 10_000,
    ...overrides,
  };
}

function callbacks(): SchedulingCallbacks {
  return {
    onCreateSafeHealthSchedule: vi.fn(),
    onCancelSchedule: vi.fn(),
    onCancelJob: vi.fn(),
  };
}

describe("schedulingModel", () => {
  it("separates active work from failed scheduler history", () => {
    const jobs = [
      job(),
      job({ job_id: "job-failed", status: "failed", updated_at_unix_ms: 20_000 }),
      job({ job_id: "job-stale", status: "stale", updated_at_unix_ms: 30_000 }),
      job({ job_id: "job-completed", status: "completed" }),
    ];

    expect(activeScheduledJobs(jobs).map((item) => item.job_id)).toEqual([
      "job-1",
    ]);
    expect(failedScheduledJobs(jobs).map((item) => item.job_id)).toEqual([
      "job-stale",
      "job-failed",
    ]);
  });

  it("reports verification only from status and the redacted evidence count", () => {
    expect(
      verificationSummary(
        job({ status: "completed", attempt_count: 1, evidence_count: 2 }),
      ),
    ).toContain("Verified completion retains 2");
    expect(
      verificationSummary(
        job({ status: "completed", attempt_count: 1, evidence_count: 0 }),
      ),
    ).toContain("no supporting evidence");
    expect(
      verificationSummary(job({ status: "verifying", evidence_count: 1 })),
    ).toContain("in progress");
  });

  it("sorts unacknowledged notifications first without inventing messages", () => {
    const notifications: SchedulerNotificationView[] = [
      {
        notification_id: "acknowledged",
        kind: "job_completed",
        schedule_id: "schedule-1",
        job_id: null,
        created_at_unix_ms: 20_000,
        acknowledged: true,
      },
      {
        notification_id: "current",
        kind: "approval_required",
        schedule_id: "schedule-1",
        job_id: "job-1",
        created_at_unix_ms: 10_000,
        acknowledged: false,
      },
    ];

    expect(
      visibleNotifications(notifications).map(
        (notification) => notification.notification_id,
      ),
    ).toEqual(["current", "acknowledged"]);
  });

  it("allows cancellation only until the schedule is actually cancelled", () => {
    expect(scheduleCanBeCancelled(schedule)).toBe(true);
    expect(scheduleCanBeCancelled({ ...schedule, cancelled: true })).toBe(
      false,
    );
  });

  it("renders null wire timestamps as honest unscheduled state", () => {
    expect(exactTimestamp(schedule.next_run_unix_ms)).toBe("Not scheduled");
  });

  it.each([
    ["create_safe_health_schedule", undefined, "onCreateSafeHealthSchedule"],
    ["cancel_schedule", "schedule-1", "onCancelSchedule"],
    ["cancel_job", "job-1", "onCancelJob"],
  ] as const)("routes %s only to its real callback", async (action, id, key) => {
    const handlers = callbacks();
    await dispatchSchedulingAction(action, handlers, id);

    if (id) expect(handlers[key]).toHaveBeenCalledWith(id);
    else expect(handlers[key]).toHaveBeenCalledWith();
    for (const [candidate, callback] of Object.entries(handlers)) {
      if (candidate !== key) expect(callback).not.toHaveBeenCalled();
    }
  });

  it("rejects cancel actions that omit the exact resource identifier", async () => {
    const handlers = callbacks();

    await expect(
      dispatchSchedulingAction("cancel_schedule", handlers),
    ).rejects.toThrow("schedule ID");
    expect(handlers.onCancelSchedule).not.toHaveBeenCalled();
  });
});
