export type SchedulerSupervisorStatus =
  | "starting"
  | "healthy"
  | "degraded"
  | "stopped";

export type ScheduledActionConsequence =
  | "read_only"
  | "reversible_mutation"
  | "external_side_effect"
  | "destructive";

export type ScheduledJobStatus =
  | "queued"
  | "awaiting_approval"
  | "running"
  | "verifying"
  | "retry_pending"
  | "completed"
  | "blocked"
  | "failed"
  | "cancelled"
  | "skipped"
  | "stale";

export type SchedulerNotificationKind =
  | "approval_required"
  | "schedule_misfired"
  | "retry_required"
  | "job_blocked"
  | "job_failed"
  | "job_completed"
  | "schedule_cancelled"
  | "supervisor_degraded";

export interface ScheduleView {
  schedule_id: string;
  goal_id: string;
  title: string;
  tool_id: string;
  consequence: ScheduledActionConsequence;
  requires_approval: boolean;
  timezone: string;
  next_run_unix_ms: number | null;
  enabled: boolean;
  cancelled: boolean;
  updated_at_unix_ms: number;
}

export interface ScheduledJobView {
  job_id: string;
  schedule_id: string;
  goal_id: string;
  tool_id: string;
  status: ScheduledJobStatus;
  scheduled_for_unix_ms: number;
  expires_at_unix_ms: number;
  attempt_count: number;
  evidence_count: number;
  approval_required: boolean;
  blocker_code: string | null;
  updated_at_unix_ms: number;
}

export interface SchedulerNotificationView {
  notification_id: string;
  kind: SchedulerNotificationKind;
  schedule_id: string;
  job_id: string | null;
  created_at_unix_ms: number;
  acknowledged: boolean;
}

export interface SchedulerSupervisorView {
  status: SchedulerSupervisorStatus;
  degraded: boolean;
  last_tick_at_unix_ms: number | null;
  next_wake_at_unix_ms: number | null;
  enabled_schedules: number;
  queued_jobs: number;
  awaiting_approval_jobs: number;
  blocked_jobs: number;
}

export interface SchedulingView {
  supervisor: SchedulerSupervisorView;
  schedules: readonly ScheduleView[];
  jobs: readonly ScheduledJobView[];
  notifications: readonly SchedulerNotificationView[];
}

export type SchedulingAction =
  | "create_safe_health_schedule"
  | "cancel_schedule"
  | "cancel_job";

export interface SchedulingCallbacks {
  onCreateSafeHealthSchedule: () => void | Promise<void>;
  onCancelSchedule: (scheduleId: string) => void | Promise<void>;
  onCancelJob: (jobId: string) => void | Promise<void>;
}

const ACTIVE_JOB_STATUSES = new Set<ScheduledJobStatus>([
  "queued",
  "awaiting_approval",
  "running",
  "verifying",
  "retry_pending",
  "blocked",
]);

const FAILED_JOB_STATUSES = new Set<ScheduledJobStatus>(["failed", "stale"]);

export function orderedSchedules(
  schedules: readonly ScheduleView[],
): ScheduleView[] {
  return [...schedules].sort((left, right) => {
    const leftNext = left.next_run_unix_ms ?? Number.MAX_SAFE_INTEGER;
    const rightNext = right.next_run_unix_ms ?? Number.MAX_SAFE_INTEGER;
    return (
      leftNext - rightNext ||
      left.title.localeCompare(right.title) ||
      left.schedule_id.localeCompare(right.schedule_id)
    );
  });
}

export function activeScheduledJobs(
  jobs: readonly ScheduledJobView[],
): ScheduledJobView[] {
  return jobs
    .filter((job) => ACTIVE_JOB_STATUSES.has(job.status))
    .sort(
      (left, right) =>
        left.scheduled_for_unix_ms - right.scheduled_for_unix_ms ||
        left.job_id.localeCompare(right.job_id),
    );
}

export function failedScheduledJobs(
  jobs: readonly ScheduledJobView[],
): ScheduledJobView[] {
  return jobs
    .filter((job) => FAILED_JOB_STATUSES.has(job.status))
    .sort(
      (left, right) =>
        right.updated_at_unix_ms - left.updated_at_unix_ms ||
        left.job_id.localeCompare(right.job_id),
    );
}

export function visibleNotifications(
  notifications: readonly SchedulerNotificationView[],
): SchedulerNotificationView[] {
  return [...notifications].sort(
    (left, right) =>
      Number(left.acknowledged) - Number(right.acknowledged) ||
      right.created_at_unix_ms - left.created_at_unix_ms ||
      left.notification_id.localeCompare(right.notification_id),
  );
}

export function scheduleCanBeCancelled(schedule: ScheduleView): boolean {
  return !schedule.cancelled;
}

export function jobCanBeCancelled(job: ScheduledJobView): boolean {
  return ACTIVE_JOB_STATUSES.has(job.status);
}

export function verificationSummary(job: ScheduledJobView): string {
  if (job.status === "completed" && job.evidence_count > 0) {
    return `Verified completion retains ${job.evidence_count} supporting evidence record(s).`;
  }
  if (job.status === "completed") {
    return "Completion has no supporting evidence in the scheduler summary.";
  }
  if (job.status === "verifying") {
    return `Verification is in progress with ${job.evidence_count} evidence record(s) retained.`;
  }
  return `${job.evidence_count} supporting evidence record(s) retained; no verified completion is reported.`;
}

export async function dispatchSchedulingAction(
  action: SchedulingAction,
  callbacks: SchedulingCallbacks,
  id?: string,
): Promise<void> {
  switch (action) {
    case "create_safe_health_schedule":
      await callbacks.onCreateSafeHealthSchedule();
      return;
    case "cancel_schedule":
      if (!id) throw new Error("Cancel schedule requires a schedule ID.");
      await callbacks.onCancelSchedule(id);
      return;
    case "cancel_job":
      if (!id) throw new Error("Cancel job requires a job ID.");
      await callbacks.onCancelJob(id);
  }
}

export function schedulingWireLabel(value: string): string {
  return value
    .split("_")
    .map((part) => part.charAt(0).toUpperCase() + part.slice(1))
    .join(" ");
}

export function exactTimestamp(
  unixMs: number | null | undefined,
  fallback = "Not scheduled",
): string {
  if (!unixMs || !Number.isFinite(unixMs)) return fallback;
  return new Date(unixMs).toISOString();
}
