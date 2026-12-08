// Fixture builder for the Controls surface — tests and the dev preview ONLY.
// Same contract as `missionControlFixture`: every value is obviously
// fictional, and nothing here may ever ship as a default or stand in for
// live data in a real render path.
import type {
  MissionControlSnapshot,
  PendingApproval,
  ToolProjectionView,
} from "./types";
import type { SchedulingView } from "./schedulingModel";

export const FIXTURE_NOW_UNIX_MS = 1_750_000_000_000;

export interface ControlsFixture {
  nowUnixMs: number;
  /** The slice of the snapshot the Controls room actually reads. */
  snapshot: MissionControlSnapshot;
  scheduling: SchedulingView;
}

export function buildControlsFixture(
  overrides: Partial<ControlsFixture> = {},
): ControlsFixture {
  const now = FIXTURE_NOW_UNIX_MS;

  const scheduling: SchedulingView = {
    supervisor: {
      status: "healthy",
      degraded: false,
      last_tick_at_unix_ms: now - 30_000,
      next_wake_at_unix_ms: now + 300_000,
      enabled_schedules: 2,
      queued_jobs: 1,
      awaiting_approval_jobs: 1,
      blocked_jobs: 0,
    },
    schedules: [
      {
        schedule_id: "fixture-schedule-1",
        goal_id: "fixture-goal-1",
        title: "Fixture schedule: nightly sweep",
        tool_id: "fixture.sweep",
        consequence: "read_only",
        requires_approval: false,
        timezone: "America/New_York",
        next_run_unix_ms: now + 300_000,
        enabled: true,
        cancelled: false,
        updated_at_unix_ms: now - 600_000,
      },
      {
        schedule_id: "fixture-schedule-2",
        goal_id: "fixture-goal-2",
        title: "Fixture schedule: weekly digest",
        tool_id: "fixture.digest",
        consequence: "external_side_effect",
        requires_approval: true,
        timezone: "America/New_York",
        next_run_unix_ms: now + 900_000,
        enabled: true,
        cancelled: false,
        updated_at_unix_ms: now - 1_200_000,
      },
    ],
    jobs: [
      {
        job_id: "fixture-job-active",
        schedule_id: "fixture-schedule-1",
        goal_id: "fixture-goal-1",
        tool_id: "fixture.sweep",
        status: "running",
        scheduled_for_unix_ms: now - 60_000,
        expires_at_unix_ms: now + 240_000,
        attempt_count: 1,
        evidence_count: 0,
        approval_required: false,
        blocker_code: null,
        updated_at_unix_ms: now - 45_000,
      },
      {
        job_id: "fixture-job-failed",
        schedule_id: "fixture-schedule-2",
        goal_id: "fixture-goal-2",
        tool_id: "fixture.digest",
        status: "failed",
        scheduled_for_unix_ms: now - 3_600_000,
        expires_at_unix_ms: now - 3_000_000,
        attempt_count: 2,
        evidence_count: 1,
        approval_required: true,
        blocker_code: "fixture_tool_failed",
        updated_at_unix_ms: now - 2_900_000,
      },
    ],
    notifications: [
      {
        notification_id: "fixture-notification-1",
        kind: "job_failed",
        schedule_id: "fixture-schedule-2",
        job_id: "fixture-job-failed",
        created_at_unix_ms: now - 2_900_000,
        acknowledged: false,
      },
    ],
  };

  const pendingApprovals: PendingApproval[] = [
    {
      id: "fixture-approval-1",
      actor: "fixture-agent",
      capability: "fixture.capability.write",
      scope: "fixture-scope",
      reason: "Fixture approval one",
      status: "pending",
    },
    {
      id: "fixture-approval-2",
      actor: "fixture-agent",
      capability: "fixture.capability.publish",
      scope: "fixture-scope",
      reason: "Fixture approval two",
      status: "pending",
    },
  ];

  const tools: ToolProjectionView[] = [
    {
      tool_id: "fixture.sweep",
      name: "fixture_sweep",
      server: "fixture-server",
      permission_scope: "fixture-scope",
      risk: "read_only",
      approval_requirement: "never",
      available: true,
      availability: "available",
      unavailable_reason: null,
    },
    {
      tool_id: "fixture.digest",
      name: "fixture_digest",
      server: "fixture-server",
      permission_scope: "fixture-scope",
      risk: "medium",
      approval_requirement: "consequence_based",
      available: true,
      availability: "available",
      unavailable_reason: null,
    },
    {
      tool_id: "fixture.probe",
      name: "fixture_probe",
      server: "fixture-server",
      permission_scope: "fixture-scope",
      risk: "low",
      approval_requirement: "never",
      available: true,
      availability: "available",
      unavailable_reason: null,
    },
  ];

  // The Controls room reads runtime/kernel/event status, the tool census, the
  // approvals debt and the scheduling summary. The rest of the snapshot is
  // deliberately absent rather than invented — the same narrowing cast
  // `missionControlFixture` uses.
  const snapshot = {
    snapshot_revision: 7,
    runtime_status: "ready",
    kernel_status: "ready",
    event_system_status: "ready",
    event_count: 512,
    latest_event_summary: "Fixture sweep finished clean",
    pending_approvals: pendingApprovals,
    tools,
    scheduling,
  } as MissionControlSnapshot;

  return { nowUnixMs: now, snapshot, scheduling, ...overrides };
}
