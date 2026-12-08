use eevee_actions::scheduling::{
    ScheduleId, ScheduledActionConsequence, ScheduledJobId, ScheduledJobStatus,
    SchedulerNotificationId, SchedulerNotificationKind, SchedulerSupervisorStatus,
};
use serde::Serialize;

use crate::SchedulingService;

pub const MAX_SCHEDULE_UI_SUMMARIES: usize = 128;
pub const MAX_SCHEDULED_JOB_UI_SUMMARIES: usize = 128;
pub const MAX_SCHEDULER_NOTIFICATION_UI_SUMMARIES: usize = 128;

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct SchedulerSupervisorUiSummary {
    pub status: SchedulerSupervisorStatus,
    pub degraded: bool,
    pub last_tick_at_unix_ms: Option<u64>,
    pub next_wake_at_unix_ms: Option<u64>,
    pub enabled_schedules: usize,
    pub queued_jobs: usize,
    pub awaiting_approval_jobs: usize,
    pub blocked_jobs: usize,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct ScheduleUiSummary {
    pub schedule_id: ScheduleId,
    pub goal_id: String,
    pub title: String,
    pub tool_id: String,
    pub consequence: ScheduledActionConsequence,
    pub requires_approval: bool,
    pub timezone: String,
    pub next_run_unix_ms: Option<u64>,
    pub enabled: bool,
    pub cancelled: bool,
    pub updated_at_unix_ms: u64,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct ScheduledJobUiSummary {
    pub job_id: ScheduledJobId,
    pub schedule_id: ScheduleId,
    pub goal_id: String,
    pub tool_id: String,
    pub status: ScheduledJobStatus,
    pub scheduled_for_unix_ms: u64,
    pub expires_at_unix_ms: u64,
    pub attempt_count: usize,
    pub evidence_count: usize,
    pub approval_required: bool,
    pub blocker_code: Option<String>,
    pub updated_at_unix_ms: u64,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct SchedulerNotificationUiSummary {
    pub notification_id: SchedulerNotificationId,
    pub kind: SchedulerNotificationKind,
    pub schedule_id: ScheduleId,
    pub job_id: Option<ScheduledJobId>,
    pub created_at_unix_ms: u64,
    pub acknowledged: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct SchedulingUiSummary {
    pub supervisor: SchedulerSupervisorUiSummary,
    pub schedules: Vec<ScheduleUiSummary>,
    pub jobs: Vec<ScheduledJobUiSummary>,
    pub notifications: Vec<SchedulerNotificationUiSummary>,
}

pub fn scheduling_ui_summary(service: &SchedulingService) -> SchedulingUiSummary {
    let supervisor = service.supervisor();
    let mut schedules = service
        .schedules()
        .map(|schedule| ScheduleUiSummary {
            schedule_id: schedule.id.clone(),
            goal_id: schedule.goal_id.to_string(),
            title: schedule.title.clone(),
            tool_id: schedule.action.tool_id.clone(),
            consequence: schedule.action.consequence,
            requires_approval: !schedule.action.may_execute_automatically(),
            timezone: schedule.timezone.clone(),
            next_run_unix_ms: schedule.next_run_unix_ms,
            enabled: schedule.enabled,
            cancelled: schedule.cancelled_at_unix_ms.is_some(),
            updated_at_unix_ms: schedule.updated_at_unix_ms,
        })
        .collect::<Vec<_>>();
    schedules.sort_by(|left, right| {
        left.next_run_unix_ms
            .unwrap_or(u64::MAX)
            .cmp(&right.next_run_unix_ms.unwrap_or(u64::MAX))
            .then_with(|| left.schedule_id.cmp(&right.schedule_id))
    });
    schedules.truncate(MAX_SCHEDULE_UI_SUMMARIES);

    let mut jobs = service
        .jobs()
        .map(|job| ScheduledJobUiSummary {
            job_id: job.id.clone(),
            schedule_id: job.schedule_id.clone(),
            goal_id: job.goal_id.to_string(),
            tool_id: job.action.tool_id.clone(),
            status: job.status,
            scheduled_for_unix_ms: job.scheduled_for_unix_ms,
            expires_at_unix_ms: job.expires_at_unix_ms,
            attempt_count: job.attempts.len(),
            evidence_count: job.evidence_references.len(),
            approval_required: !job.action.may_execute_automatically(),
            blocker_code: job.blocker.as_ref().map(|blocker| blocker.code.clone()),
            updated_at_unix_ms: job.updated_at_unix_ms,
        })
        .collect::<Vec<_>>();
    jobs.sort_by(|left, right| {
        right
            .updated_at_unix_ms
            .cmp(&left.updated_at_unix_ms)
            .then_with(|| left.job_id.cmp(&right.job_id))
    });
    jobs.truncate(MAX_SCHEDULED_JOB_UI_SUMMARIES);

    let mut notifications = service
        .notifications()
        .iter()
        .map(|notification| SchedulerNotificationUiSummary {
            notification_id: notification.id.clone(),
            kind: notification.kind,
            schedule_id: notification.schedule_id.clone(),
            job_id: notification.job_id.clone(),
            created_at_unix_ms: notification.created_at_unix_ms,
            acknowledged: notification.acknowledged_at_unix_ms.is_some(),
        })
        .collect::<Vec<_>>();
    notifications.sort_by(|left, right| {
        right
            .created_at_unix_ms
            .cmp(&left.created_at_unix_ms)
            .then_with(|| left.notification_id.cmp(&right.notification_id))
    });
    notifications.truncate(MAX_SCHEDULER_NOTIFICATION_UI_SUMMARIES);

    SchedulingUiSummary {
        supervisor: SchedulerSupervisorUiSummary {
            status: supervisor.status,
            degraded: supervisor.status == SchedulerSupervisorStatus::Degraded,
            last_tick_at_unix_ms: supervisor.last_tick_at_unix_ms,
            next_wake_at_unix_ms: supervisor.next_wake_at_unix_ms,
            enabled_schedules: supervisor.enabled_schedules,
            queued_jobs: supervisor.queued_jobs,
            awaiting_approval_jobs: supervisor.awaiting_approval_jobs,
            blocked_jobs: supervisor.blocked_jobs,
        },
        schedules,
        jobs,
        notifications,
    }
}
