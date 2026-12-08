import { useMemo, useState } from "react";
import {
  activeScheduledJobs,
  dispatchSchedulingAction,
  exactTimestamp,
  failedScheduledJobs,
  jobCanBeCancelled,
  orderedSchedules,
  scheduleCanBeCancelled,
  schedulingWireLabel,
  verificationSummary,
  visibleNotifications,
} from "./schedulingModel";
import type {
  ScheduleView,
  ScheduledJobView,
  SchedulingAction,
  SchedulingCallbacks,
  SchedulingView,
} from "./schedulingModel";

export type {
  ScheduledActionConsequence,
  ScheduledJobStatus,
  ScheduledJobView,
  SchedulerNotificationKind,
  SchedulerNotificationView,
  SchedulerSupervisorStatus,
  SchedulerSupervisorView,
  ScheduleView,
  SchedulingAction,
  SchedulingCallbacks,
  SchedulingView,
} from "./schedulingModel";

export interface SchedulingSectionProps extends SchedulingCallbacks {
  scheduling: SchedulingView;
  disabled?: boolean;
}

const pendingLabels: Record<SchedulingAction, string> = {
  create_safe_health_schedule: "Creating…",
  cancel_schedule: "Cancelling…",
  cancel_job: "Cancelling…",
};

export function SchedulingSection({
  scheduling,
  disabled = false,
  onCreateSafeHealthSchedule,
  onCancelSchedule,
  onCancelJob,
}: SchedulingSectionProps) {
  const schedules = useMemo(
    () => orderedSchedules(scheduling.schedules),
    [scheduling.schedules],
  );
  const activeJobs = useMemo(
    () => activeScheduledJobs(scheduling.jobs),
    [scheduling.jobs],
  );
  const failedJobs = useMemo(
    () => failedScheduledJobs(scheduling.jobs),
    [scheduling.jobs],
  );
  const notifications = useMemo(
    () => visibleNotifications(scheduling.notifications),
    [scheduling.notifications],
  );
  const callbacks = useMemo<SchedulingCallbacks>(
    () => ({
      onCreateSafeHealthSchedule,
      onCancelSchedule,
      onCancelJob,
    }),
    [onCancelJob, onCancelSchedule, onCreateSafeHealthSchedule],
  );
  const [pending, setPending] = useState<string>();
  const [errors, setErrors] = useState<Record<string, string>>({});

  const runAction = async (action: SchedulingAction, id?: string) => {
    if (disabled || pending) return;
    const target = id ?? "scheduler";
    const key = `${action}:${target}`;
    setPending(key);
    setErrors((current) => {
      const next = { ...current };
      delete next[target];
      return next;
    });
    try {
      await dispatchSchedulingAction(action, callbacks, id);
    } catch (error) {
      setErrors((current) => ({
        ...current,
        [target]: error instanceof Error ? error.message : String(error),
      }));
    } finally {
      setPending(undefined);
    }
  };

  const createKey = "create_safe_health_schedule:scheduler";

  return (
    <section className="drawer-section scheduling-section" aria-label="Schedules">
      <header className="drawer-section-heading">
        <span>Schedules</span>
        <span
          className={`evidence-status ${scheduling.supervisor.status}`}
          role="status"
        >
          {schedulingWireLabel(scheduling.supervisor.status)}
        </span>
      </header>

      <div className="goal-card scheduler-supervisor">
        <strong>Scheduler supervisor</strong>
        <p>
          Next wake:{" "}
          {exactTimestamp(
            scheduling.supervisor.next_wake_at_unix_ms,
            "No wake planned",
          )}
        </p>
        <small>
          {scheduling.supervisor.enabled_schedules} enabled ·{" "}
          {scheduling.supervisor.queued_jobs} queued ·{" "}
          {scheduling.supervisor.awaiting_approval_jobs} awaiting approval ·{" "}
          {scheduling.supervisor.blocked_jobs} blocked
        </small>
        {scheduling.supervisor.degraded && (
          <p className="drawer-error" role="alert">
            Scheduler supervision is degraded. No healthy status is claimed.
          </p>
        )}
        <div className="goal-actions">
          <button
            className="button-primary"
            type="button"
            disabled={disabled || Boolean(pending)}
            onClick={() => {
              void runAction("create_safe_health_schedule");
            }}
          >
            {pending === createKey
              ? pendingLabels.create_safe_health_schedule
              : "Create Safe Health Schedule"}
          </button>
        </div>
        {errors.scheduler && (
          <p className="drawer-error" role="alert">
            {errors.scheduler}
          </p>
        )}
      </div>

      <ScheduleList
        schedules={schedules}
        disabled={disabled || Boolean(pending)}
        pending={pending}
        errors={errors}
        onAction={runAction}
      />

      <JobList
        title="Active jobs"
        jobs={activeJobs}
        disabled={disabled || Boolean(pending)}
        pending={pending}
        errors={errors}
        onAction={runAction}
      />

      <JobList
        title="Failed jobs"
        jobs={failedJobs}
        disabled
        pending={pending}
        errors={errors}
        onAction={runAction}
      />

      <div className="scheduler-notifications">
        <h4>Notifications</h4>
        {notifications.length === 0 ? (
          <p className="conversation-empty">No scheduler notifications.</p>
        ) : (
          <ul className="goal-list">
            {notifications.map((notification) => (
              <li className="goal-card" key={notification.notification_id}>
                <strong>{schedulingWireLabel(notification.kind)}</strong>
                <dl>
                  <dt>Schedule</dt>
                  <dd>{notification.schedule_id}</dd>
                  {notification.job_id && (
                    <>
                      <dt>Job</dt>
                      <dd>{notification.job_id}</dd>
                    </>
                  )}
                  <dt>Recorded</dt>
                  <dd>{exactTimestamp(notification.created_at_unix_ms)}</dd>
                  <dt>Status</dt>
                  <dd>
                    {notification.acknowledged
                      ? "Acknowledged"
                      : "Unacknowledged"}
                  </dd>
                </dl>
              </li>
            ))}
          </ul>
        )}
      </div>
    </section>
  );
}

function ScheduleList({
  schedules,
  disabled,
  pending,
  errors,
  onAction,
}: {
  schedules: readonly ScheduleView[];
  disabled: boolean;
  pending?: string;
  errors: Record<string, string>;
  onAction: (action: SchedulingAction, id?: string) => Promise<void>;
}) {
  if (schedules.length === 0) {
    return (
      <p className="conversation-empty" role="status">
        No schedules are configured.
      </p>
    );
  }
  return (
    <div className="goal-list schedule-list">
      {schedules.map((schedule) => {
        const canCancel = scheduleCanBeCancelled(schedule);
        const actionKey = `cancel_schedule:${schedule.schedule_id}`;
        return (
          <article className="goal-card schedule-card" key={schedule.schedule_id}>
            <header>
              <strong>{schedule.title}</strong>
              <span
                className={`evidence-status ${
                  schedule.enabled && !schedule.cancelled
                    ? "active"
                    : "disabled"
                }`}
              >
                {schedule.cancelled
                  ? "Cancelled"
                  : schedule.enabled
                    ? "Enabled"
                    : "Disabled"}
              </span>
            </header>
            <dl>
              <dt>Next run</dt>
              <dd>{exactTimestamp(schedule.next_run_unix_ms)}</dd>
              <dt>Timezone</dt>
              <dd>{schedule.timezone}</dd>
              <dt>Tool</dt>
              <dd>{schedule.tool_id}</dd>
              <dt>Consequence</dt>
              <dd>{schedulingWireLabel(schedule.consequence)}</dd>
              <dt>Approval</dt>
              <dd>
                {schedule.requires_approval
                  ? "Required per occurrence"
                  : "Not required"}
              </dd>
              <dt>Updated</dt>
              <dd>{exactTimestamp(schedule.updated_at_unix_ms)}</dd>
            </dl>
            <div className="goal-actions">
              <button
                className="button-secondary"
                type="button"
                disabled={disabled || !canCancel}
                title={
                  canCancel ? undefined : "This schedule is already cancelled."
                }
                onClick={() => {
                  void onAction("cancel_schedule", schedule.schedule_id);
                }}
              >
                {pending === actionKey
                  ? pendingLabels.cancel_schedule
                  : "Cancel Schedule"}
              </button>
            </div>
            {errors[schedule.schedule_id] && (
              <p className="drawer-error" role="alert">
                {errors[schedule.schedule_id]}
              </p>
            )}
          </article>
        );
      })}
    </div>
  );
}

function JobList({
  title,
  jobs,
  disabled,
  pending,
  errors,
  onAction,
}: {
  title: string;
  jobs: readonly ScheduledJobView[];
  disabled: boolean;
  pending?: string;
  errors: Record<string, string>;
  onAction: (action: SchedulingAction, id?: string) => Promise<void>;
}) {
  return (
    <div className="scheduled-job-list">
      <h4>{title}</h4>
      {jobs.length === 0 ? (
        <p className="conversation-empty">No {title.toLowerCase()}.</p>
      ) : (
        <ul className="goal-list">
          {jobs.map((job) => {
            const actionKey = `cancel_job:${job.job_id}`;
            return (
              <li className="goal-card scheduled-job-card" key={job.job_id}>
                <header>
                  <strong>{job.tool_id}</strong>
                  <span className={`evidence-status ${job.status}`}>
                    {schedulingWireLabel(job.status)}
                  </span>
                </header>
                <dl>
                  <dt>Scheduled</dt>
                  <dd>{exactTimestamp(job.scheduled_for_unix_ms)}</dd>
                  <dt>Expires</dt>
                  <dd>{exactTimestamp(job.expires_at_unix_ms)}</dd>
                  <dt>Attempts</dt>
                  <dd>{job.attempt_count}</dd>
                  <dt>Evidence</dt>
                  <dd>{job.evidence_count}</dd>
                  <dt>Approval</dt>
                  <dd>{job.approval_required ? "Required" : "Not required"}</dd>
                </dl>
                <p>{verificationSummary(job)}</p>
                {job.blocker_code && (
                  <p className="drawer-error" role="alert">
                    Blocker: {job.blocker_code}
                  </p>
                )}
                {!disabled && jobCanBeCancelled(job) && (
                  <button
                    className="button-secondary"
                    type="button"
                    disabled={Boolean(pending)}
                    onClick={() => {
                      void onAction("cancel_job", job.job_id);
                    }}
                  >
                    {pending === actionKey
                      ? pendingLabels.cancel_job
                      : "Cancel Job"}
                  </button>
                )}
                {errors[job.job_id] && (
                  <p className="drawer-error" role="alert">
                    {errors[job.job_id]}
                  </p>
                )}
              </li>
            );
          })}
        </ul>
      )}
    </div>
  );
}
