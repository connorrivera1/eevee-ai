use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::fmt::{Display, Formatter};

use eevee_actions::scheduling::{
    RegisteredScheduledAction, SCHEDULING_SCHEMA_VERSION, ScheduleAttemptId, ScheduleAttemptPhase,
    ScheduleAttemptStatus, ScheduleDefinition, ScheduleId, ScheduleMisfirePolicy,
    ScheduleRetryPolicy, ScheduleTiming, ScheduledAttempt, ScheduledExecutionReceipt,
    ScheduledFailure, ScheduledJob, ScheduledJobId, ScheduledJobStatus,
    ScheduledVerificationReceipt, SchedulerNotification, SchedulerNotificationId,
    SchedulerNotificationKind, SchedulerSupervisorProjection, SchedulerSupervisorStatus,
    SchedulerWakePlan,
};
use eevee_actions::{GoalId, InterruptionPolicy};
use eevee_kernel::{ApprovalAuthorization, ApprovalStatus, PendingApproval};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use crate::ToolRegistry;

pub const SCHEDULING_SERVICE_SCHEMA_VERSION: u16 = 1;
pub const MAX_SCHEDULES: usize = 1_024;
pub const MAX_JOBS: usize = 16_384;
pub const MAX_NOTIFICATIONS: usize = 4_096;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SchedulingError {
    InvalidState(String),
    ScheduleNotFound(ScheduleId),
    JobNotFound(ScheduledJobId),
    DuplicateSchedule(ScheduleId),
    CapacityExceeded(&'static str),
    InvalidTransition(String),
    ToolContractChanged(String),
    NotDue(ScheduledJobId),
    ApprovalRequired(ScheduledJobId),
    ApprovalMismatch(String),
    ApprovalExpired(String),
    ApprovalRevoked(String),
    ApprovalConsumed(String),
    AttemptsExhausted(ScheduledJobId),
    MaterialChangeRequired(ScheduledJobId),
}

impl Display for SchedulingError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidState(message)
            | Self::InvalidTransition(message)
            | Self::ToolContractChanged(message)
            | Self::ApprovalMismatch(message)
            | Self::ApprovalExpired(message)
            | Self::ApprovalRevoked(message)
            | Self::ApprovalConsumed(message) => formatter.write_str(message),
            Self::ScheduleNotFound(id) => write!(formatter, "Schedule '{id}' was not found"),
            Self::JobNotFound(id) => write!(formatter, "Scheduled job '{id}' was not found"),
            Self::DuplicateSchedule(id) => write!(formatter, "Schedule '{id}' already exists"),
            Self::CapacityExceeded(resource) => {
                write!(formatter, "Scheduler {resource} capacity was reached")
            }
            Self::NotDue(id) => write!(formatter, "Scheduled job '{id}' is not due"),
            Self::ApprovalRequired(id) => {
                write!(formatter, "Scheduled job '{id}' requires exact approval")
            }
            Self::AttemptsExhausted(id) => {
                write!(
                    formatter,
                    "Scheduled job '{id}' exhausted its attempt limit"
                )
            }
            Self::MaterialChangeRequired(id) => write!(
                formatter,
                "Scheduled job '{id}' requires a materially changed approach"
            ),
        }
    }
}

impl Error for SchedulingError {}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CreateScheduleRequest {
    pub id: ScheduleId,
    pub owner_id: String,
    pub goal_id: GoalId,
    pub title: String,
    pub action: RegisteredScheduledAction,
    pub timing: ScheduleTiming,
    pub timezone: String,
    pub enabled: bool,
    pub misfire_policy: ScheduleMisfirePolicy,
    pub misfire_grace_ms: u64,
    pub max_execution_lateness_ms: u64,
    pub retry_policy: ScheduleRetryPolicy,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ScheduledDispatch {
    pub job_id: ScheduledJobId,
    pub schedule_id: ScheduleId,
    pub goal_id: GoalId,
    pub owner_id: String,
    pub tool_id: String,
    pub tool_version: String,
    pub capability: String,
    pub exact_scope: String,
    pub typed_input: Value,
    pub action_digest: String,
    pub idempotency_key: String,
    pub attempt_id: ScheduleAttemptId,
    pub approval_id: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SchedulerTickResult {
    pub created_job_ids: Vec<ScheduledJobId>,
    pub skipped_occurrences: u64,
    pub wake_plan: SchedulerWakePlan,
    pub supervisor: SchedulerSupervisorProjection,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SchedulerRecoveryReport {
    pub resumable_job_ids: Vec<ScheduledJobId>,
    pub verification_job_ids: Vec<ScheduledJobId>,
    pub renewed_approval_job_ids: Vec<ScheduledJobId>,
    pub stale_job_ids: Vec<ScheduledJobId>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct SchedulingServiceState {
    schema_version: u16,
    #[serde(default)]
    schedules: BTreeMap<ScheduleId, ScheduleDefinition>,
    #[serde(default)]
    jobs: BTreeMap<ScheduledJobId, ScheduledJob>,
    #[serde(default)]
    occurrence_index: BTreeSet<String>,
    #[serde(default)]
    notifications: Vec<SchedulerNotification>,
    #[serde(default)]
    consumed_single_use_approval_ids: BTreeSet<String>,
    notification_sequence: u64,
    supervisor: SchedulerSupervisorProjection,
}

impl Default for SchedulingServiceState {
    fn default() -> Self {
        Self {
            schema_version: SCHEDULING_SERVICE_SCHEMA_VERSION,
            schedules: BTreeMap::new(),
            jobs: BTreeMap::new(),
            occurrence_index: BTreeSet::new(),
            notifications: Vec::new(),
            consumed_single_use_approval_ids: BTreeSet::new(),
            notification_sequence: 0,
            supervisor: SchedulerSupervisorProjection {
                status: SchedulerSupervisorStatus::Starting,
                detail: None,
                last_tick_at_unix_ms: None,
                next_wake_at_unix_ms: None,
                enabled_schedules: 0,
                queued_jobs: 0,
                awaiting_approval_jobs: 0,
                blocked_jobs: 0,
            },
        }
    }
}

/// Deterministic, persistence-ready scheduling state machine.
///
/// This service performs no I/O and owns no clock. Callers persist the returned
/// JSON transactionally and execute `ScheduledDispatch` values through the
/// canonical tool registry and goal/evidence pipeline.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(transparent)]
pub struct SchedulingService {
    state: SchedulingServiceState,
}

impl SchedulingService {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn schedules(&self) -> impl Iterator<Item = &ScheduleDefinition> {
        self.state.schedules.values()
    }

    pub fn jobs(&self) -> impl Iterator<Item = &ScheduledJob> {
        self.state.jobs.values()
    }

    pub fn notifications(&self) -> &[SchedulerNotification] {
        &self.state.notifications
    }

    pub fn supervisor(&self) -> &SchedulerSupervisorProjection {
        &self.state.supervisor
    }

    pub fn schedule(
        &self,
        schedule_id: &ScheduleId,
    ) -> Result<&ScheduleDefinition, SchedulingError> {
        self.state
            .schedules
            .get(schedule_id)
            .ok_or_else(|| SchedulingError::ScheduleNotFound(schedule_id.clone()))
    }

    pub fn job(&self, job_id: &ScheduledJobId) -> Result<&ScheduledJob, SchedulingError> {
        self.state
            .jobs
            .get(job_id)
            .ok_or_else(|| SchedulingError::JobNotFound(job_id.clone()))
    }

    pub fn create_schedule(
        &mut self,
        request: CreateScheduleRequest,
        registry: &ToolRegistry,
        now_unix_ms: u64,
    ) -> Result<&ScheduleDefinition, SchedulingError> {
        require_timestamp(now_unix_ms)?;
        if self.state.schedules.len() >= MAX_SCHEDULES {
            return Err(SchedulingError::CapacityExceeded("schedule"));
        }
        if self.state.schedules.contains_key(&request.id) {
            return Err(SchedulingError::DuplicateSchedule(request.id));
        }
        validate_registered_action(&request.action, registry)?;
        let definition = ScheduleDefinition {
            schema_version: SCHEDULING_SCHEMA_VERSION,
            id: request.id,
            owner_id: request.owner_id,
            goal_id: request.goal_id,
            title: request.title,
            next_run_unix_ms: request.enabled.then(|| request.timing.first_run_unix_ms()),
            action: request.action,
            timing: request.timing,
            timezone: request.timezone,
            enabled: request.enabled,
            misfire_policy: request.misfire_policy,
            misfire_grace_ms: request.misfire_grace_ms,
            max_execution_lateness_ms: request.max_execution_lateness_ms,
            retry_policy: request.retry_policy,
            created_at_unix_ms: now_unix_ms,
            updated_at_unix_ms: now_unix_ms,
            cancelled_at_unix_ms: None,
        };
        definition
            .validate()
            .map_err(SchedulingError::InvalidState)?;
        let id = definition.id.clone();
        self.state.schedules.insert(id.clone(), definition);
        self.refresh_supervisor(None);
        Ok(self
            .state
            .schedules
            .get(&id)
            .expect("newly inserted schedule must exist"))
    }

    pub fn cancel_schedule(
        &mut self,
        schedule_id: &ScheduleId,
        now_unix_ms: u64,
    ) -> Result<(), SchedulingError> {
        require_timestamp(now_unix_ms)?;
        let (owner_id, already_cancelled) = {
            let schedule = self
                .state
                .schedules
                .get_mut(schedule_id)
                .ok_or_else(|| SchedulingError::ScheduleNotFound(schedule_id.clone()))?;
            let already_cancelled = schedule.cancelled_at_unix_ms.is_some();
            schedule.enabled = false;
            schedule.next_run_unix_ms = None;
            schedule.updated_at_unix_ms = now_unix_ms;
            schedule.cancelled_at_unix_ms.get_or_insert(now_unix_ms);
            (schedule.owner_id.clone(), already_cancelled)
        };
        let job_ids = self
            .state
            .jobs
            .values()
            .filter(|job| job.schedule_id == *schedule_id && !job.status.is_terminal())
            .map(|job| job.id.clone())
            .collect::<Vec<_>>();
        for job_id in job_ids {
            self.cancel_job_internal(&job_id, now_unix_ms)?;
        }
        if !already_cancelled {
            self.push_notification(
                SchedulerNotificationKind::ScheduleCancelled,
                owner_id,
                schedule_id.clone(),
                None,
                "Schedule cancelled; all pending jobs were cancelled".into(),
                now_unix_ms,
            );
        }
        self.refresh_supervisor(None);
        Ok(())
    }

    pub fn cancel_job(
        &mut self,
        job_id: &ScheduledJobId,
        now_unix_ms: u64,
    ) -> Result<(), SchedulingError> {
        require_timestamp(now_unix_ms)?;
        self.cancel_job_internal(job_id, now_unix_ms)?;
        self.refresh_supervisor(None);
        Ok(())
    }

    pub fn set_schedule_enabled(
        &mut self,
        schedule_id: &ScheduleId,
        enabled: bool,
        now_unix_ms: u64,
    ) -> Result<(), SchedulingError> {
        require_timestamp(now_unix_ms)?;
        let schedule = self
            .state
            .schedules
            .get_mut(schedule_id)
            .ok_or_else(|| SchedulingError::ScheduleNotFound(schedule_id.clone()))?;
        if schedule.cancelled_at_unix_ms.is_some() {
            return Err(SchedulingError::InvalidTransition(
                "A cancelled schedule cannot be re-enabled".into(),
            ));
        }
        schedule.enabled = enabled;
        schedule.next_run_unix_ms = enabled.then(|| match &schedule.timing {
            ScheduleTiming::OneShot { run_at_unix_ms } => *run_at_unix_ms,
            ScheduleTiming::Recurring {
                anchor_unix_ms,
                interval_ms,
            } => first_occurrence_at_or_after(*anchor_unix_ms, *interval_ms, now_unix_ms),
        });
        schedule.updated_at_unix_ms = now_unix_ms;
        self.refresh_supervisor(None);
        Ok(())
    }

    pub fn tick(&mut self, now_unix_ms: u64) -> Result<SchedulerTickResult, SchedulingError> {
        require_timestamp(now_unix_ms)?;
        self.promote_due_retries(now_unix_ms);

        let schedule_ids = self
            .state
            .schedules
            .values()
            .filter(|schedule| {
                schedule.enabled
                    && schedule.cancelled_at_unix_ms.is_none()
                    && schedule
                        .next_run_unix_ms
                        .is_some_and(|next_run| next_run <= now_unix_ms)
            })
            .map(|schedule| schedule.id.clone())
            .collect::<Vec<_>>();

        let mut created_job_ids = Vec::new();
        let mut skipped_occurrences = 0_u64;
        for schedule_id in schedule_ids {
            let schedule = self
                .state
                .schedules
                .get(&schedule_id)
                .cloned()
                .expect("collected schedules must exist");
            let Some(next_run) = schedule.next_run_unix_ms else {
                continue;
            };
            let due = due_occurrences(&schedule.timing, next_run, now_unix_ms);
            let selected = selected_occurrences(
                &due,
                schedule.misfire_policy,
                schedule.misfire_grace_ms,
                now_unix_ms,
            );
            let skipped = due.count.saturating_sub(selected.len() as u64);
            skipped_occurrences = skipped_occurrences.saturating_add(skipped);

            {
                let stored = self
                    .state
                    .schedules
                    .get_mut(&schedule_id)
                    .expect("collected schedule must still exist");
                stored.next_run_unix_ms = due.next_run_unix_ms;
                if matches!(stored.timing, ScheduleTiming::OneShot { .. }) {
                    stored.enabled = false;
                }
                stored.updated_at_unix_ms = now_unix_ms;
            }

            if skipped > 0 {
                self.push_notification(
                    SchedulerNotificationKind::ScheduleMisfired,
                    schedule.owner_id.clone(),
                    schedule.id.clone(),
                    None,
                    format!(
                        "Skipped {skipped} overdue occurrence(s) under the configured misfire policy"
                    ),
                    now_unix_ms,
                );
            }
            for occurrence in selected {
                if let Some(job_id) = self.enqueue_occurrence(&schedule, occurrence, now_unix_ms)? {
                    created_job_ids.push(job_id);
                }
            }
        }

        let wake_plan = self.plan_wake(now_unix_ms);
        self.state.supervisor.status = SchedulerSupervisorStatus::Healthy;
        self.state.supervisor.detail = None;
        self.state.supervisor.last_tick_at_unix_ms = Some(now_unix_ms);
        self.state.supervisor.next_wake_at_unix_ms = wake_plan.wake_at_unix_ms;
        self.refresh_supervisor(Some(now_unix_ms));
        Ok(SchedulerTickResult {
            created_job_ids,
            skipped_occurrences,
            wake_plan,
            supervisor: self.state.supervisor.clone(),
        })
    }

    pub fn plan_wake(&self, now_unix_ms: u64) -> SchedulerWakePlan {
        let mut candidates = Vec::<(u64, String)>::new();
        for schedule in self.state.schedules.values() {
            if schedule.enabled
                && schedule.cancelled_at_unix_ms.is_none()
                && let Some(next_run) = schedule.next_run_unix_ms
            {
                candidates.push((
                    next_run.max(now_unix_ms),
                    format!("schedule:{}", schedule.id),
                ));
            }
        }
        for job in self.state.jobs.values() {
            match job.status {
                ScheduledJobStatus::Queued => candidates.push((
                    job.not_before_unix_ms.max(now_unix_ms),
                    format!("job:{}", job.id),
                )),
                ScheduledJobStatus::RetryPending => {
                    if let Some(retry_at) = job.next_retry_at_unix_ms {
                        candidates.push((retry_at.max(now_unix_ms), format!("retry:{}", job.id)));
                    }
                }
                _ => {}
            }
        }
        candidates.sort();
        let wake_at_unix_ms = candidates.first().map(|candidate| candidate.0);
        let reasons = wake_at_unix_ms.map_or_else(Vec::new, |wake_at| {
            candidates
                .into_iter()
                .take_while(|candidate| candidate.0 == wake_at)
                .map(|candidate| candidate.1)
                .collect()
        });
        SchedulerWakePlan {
            computed_at_unix_ms: now_unix_ms,
            wake_at_unix_ms,
            reasons,
        }
    }

    pub fn claim_job(
        &mut self,
        job_id: &ScheduledJobId,
        registry: &ToolRegistry,
        approval: Option<&PendingApproval>,
        approach_fingerprint: impl Into<String>,
        now_unix_ms: u64,
    ) -> Result<ScheduledDispatch, SchedulingError> {
        require_timestamp(now_unix_ms)?;
        let approach_fingerprint = approach_fingerprint.into();
        validate_fingerprint(&approach_fingerprint)?;
        let snapshot = self.job(job_id)?.clone();
        let schedule = self.schedule(&snapshot.schedule_id)?.clone();
        if !matches!(
            snapshot.status,
            ScheduledJobStatus::Queued | ScheduledJobStatus::AwaitingApproval
        ) {
            return Err(SchedulingError::InvalidTransition(format!(
                "Scheduled job '{}' cannot be claimed while {:?}",
                snapshot.id, snapshot.status
            )));
        }
        if now_unix_ms < snapshot.not_before_unix_ms {
            return Err(SchedulingError::NotDue(snapshot.id));
        }
        if now_unix_ms > snapshot.expires_at_unix_ms {
            self.mark_stale(job_id, now_unix_ms, "job_execution_window_expired")?;
            return Err(SchedulingError::InvalidTransition(format!(
                "Scheduled job '{job_id}' is stale and cannot execute"
            )));
        }
        if snapshot.attempts.len() >= usize::from(schedule.retry_policy.max_attempts) {
            return Err(SchedulingError::AttemptsExhausted(snapshot.id));
        }
        if snapshot
            .last_approach_fingerprint
            .as_deref()
            .is_some_and(|previous| previous == approach_fingerprint)
        {
            return Err(SchedulingError::MaterialChangeRequired(snapshot.id));
        }
        if let Err(contract_error) = validate_registered_action(&snapshot.action, registry) {
            self.record_preclaim_failure(
                job_id,
                approach_fingerprint.clone(),
                ScheduledFailure {
                    code: "tool_contract_unavailable".into(),
                    message: "The registered tool contract was unavailable or no longer matched"
                        .into(),
                    retryable: true,
                    permanent: false,
                    evidence_reference: Some(format!(
                        "tool-registry:{}:{}",
                        snapshot.action.tool_id, snapshot.action.tool_version
                    )),
                },
                format!("audit:scheduler:tool-contract:{}", snapshot.id),
                now_unix_ms,
            )?;
            return Err(contract_error);
        }

        let approval_use = if snapshot.action.may_execute_automatically() {
            None
        } else {
            match approval {
                Some(approval) => {
                    Some(self.validate_execution_approval(&snapshot, approval, now_unix_ms)?)
                }
                None => {
                    let job = self
                        .state
                        .jobs
                        .get_mut(job_id)
                        .expect("validated job must exist");
                    job.status = ScheduledJobStatus::AwaitingApproval;
                    job.updated_at_unix_ms = now_unix_ms;
                    self.notify_once(
                        SchedulerNotificationKind::ApprovalRequired,
                        &snapshot,
                        "Exact approval is required before this scheduled action can execute",
                        now_unix_ms,
                    );
                    self.refresh_supervisor(None);
                    return Err(SchedulingError::ApprovalRequired(snapshot.id));
                }
            }
        };

        let ordinal = snapshot.attempts.len() as u16 + 1;
        let attempt_id = attempt_id(&snapshot.id, ordinal);
        let approval_id = approval_use.as_ref().map(|approval| approval.id.clone());
        if approval_use
            .as_ref()
            .is_some_and(|approval| approval.single_use)
        {
            self.state
                .consumed_single_use_approval_ids
                .insert(approval_id.clone().expect("approval id checked"));
        }
        let audit_reference = format!("audit:scheduler:claim:{}:{}", snapshot.id.as_str(), ordinal);
        {
            let job = self
                .state
                .jobs
                .get_mut(job_id)
                .expect("validated job must exist");
            job.attempts.push(ScheduledAttempt {
                id: attempt_id.clone(),
                ordinal,
                phase: ScheduleAttemptPhase::Execution,
                status: ScheduleAttemptStatus::Running,
                approach_fingerprint: approach_fingerprint.clone(),
                material_change_fingerprint: None,
                started_at_unix_ms: now_unix_ms,
                completed_at_unix_ms: None,
                execution_receipt: None,
                verification_receipt: None,
                failure: None,
                audit_references: vec![audit_reference.clone()],
            });
            job.status = ScheduledJobStatus::Running;
            job.next_retry_at_unix_ms = None;
            job.last_approach_fingerprint = Some(approach_fingerprint);
            job.approval_id = approval_id.clone();
            job.blocker = None;
            job.audit_references.push(audit_reference);
            job.updated_at_unix_ms = now_unix_ms;
        }
        self.refresh_supervisor(None);
        Ok(ScheduledDispatch {
            job_id: snapshot.id,
            schedule_id: snapshot.schedule_id,
            goal_id: snapshot.goal_id,
            owner_id: snapshot.owner_id,
            tool_id: snapshot.action.tool_id,
            tool_version: snapshot.action.tool_version,
            capability: snapshot.action.capability,
            exact_scope: snapshot.action.exact_scope,
            typed_input: snapshot.action.input,
            action_digest: snapshot.action.action_digest,
            idempotency_key: snapshot.idempotency_key,
            attempt_id,
            approval_id,
        })
    }

    pub fn record_preclaim_failure(
        &mut self,
        job_id: &ScheduledJobId,
        approach_fingerprint: impl Into<String>,
        failure: ScheduledFailure,
        audit_reference: impl Into<String>,
        now_unix_ms: u64,
    ) -> Result<(), SchedulingError> {
        require_timestamp(now_unix_ms)?;
        failure.validate().map_err(SchedulingError::InvalidState)?;
        let approach_fingerprint = approach_fingerprint.into();
        validate_fingerprint(&approach_fingerprint)?;
        let audit_reference = audit_reference.into();
        validate_reference(&audit_reference)?;
        let snapshot = self.job(job_id)?.clone();
        let schedule = self.schedule(&snapshot.schedule_id)?.clone();
        if !matches!(
            snapshot.status,
            ScheduledJobStatus::Queued | ScheduledJobStatus::AwaitingApproval
        ) {
            return Err(SchedulingError::InvalidTransition(format!(
                "Preflight failure cannot be recorded while job '{}' is {:?}",
                snapshot.id, snapshot.status
            )));
        }
        if snapshot
            .last_approach_fingerprint
            .as_deref()
            .is_some_and(|previous| previous == approach_fingerprint)
        {
            return Err(SchedulingError::MaterialChangeRequired(snapshot.id));
        }
        if snapshot.attempts.len() >= usize::from(schedule.retry_policy.max_attempts) {
            return Err(SchedulingError::AttemptsExhausted(snapshot.id));
        }
        let ordinal = snapshot.attempts.len() as u16 + 1;
        {
            let job = self
                .state
                .jobs
                .get_mut(job_id)
                .expect("validated job must exist");
            job.attempts.push(ScheduledAttempt {
                id: attempt_id(job_id, ordinal),
                ordinal,
                phase: ScheduleAttemptPhase::Preflight,
                status: ScheduleAttemptStatus::Failed,
                approach_fingerprint: approach_fingerprint.clone(),
                material_change_fingerprint: None,
                started_at_unix_ms: now_unix_ms,
                completed_at_unix_ms: Some(now_unix_ms),
                execution_receipt: None,
                verification_receipt: None,
                failure: Some(failure.clone()),
                audit_references: vec![audit_reference.clone()],
            });
            job.last_approach_fingerprint = Some(approach_fingerprint);
            job.audit_references.push(audit_reference);
            job.updated_at_unix_ms = now_unix_ms;
        }
        self.finish_failed_attempt(job_id, &schedule, failure, now_unix_ms)
    }

    pub fn record_execution_succeeded(
        &mut self,
        job_id: &ScheduledJobId,
        receipt: ScheduledExecutionReceipt,
        audit_reference: impl Into<String>,
        now_unix_ms: u64,
    ) -> Result<(), SchedulingError> {
        require_timestamp(now_unix_ms)?;
        receipt.validate().map_err(SchedulingError::InvalidState)?;
        if !receipt.succeeded {
            return Err(SchedulingError::InvalidTransition(
                "A successful execution receipt must report success".into(),
            ));
        }
        let audit_reference = audit_reference.into();
        validate_reference(&audit_reference)?;
        let job = self
            .state
            .jobs
            .get_mut(job_id)
            .ok_or_else(|| SchedulingError::JobNotFound(job_id.clone()))?;
        if job.status != ScheduledJobStatus::Running {
            return Err(SchedulingError::InvalidTransition(format!(
                "Job '{job_id}' is not running"
            )));
        }
        let attempt = current_running_attempt(job)?;
        attempt.phase = ScheduleAttemptPhase::Verification;
        attempt.status = ScheduleAttemptStatus::AwaitingVerification;
        attempt.execution_receipt = Some(receipt);
        attempt.audit_references.push(audit_reference.clone());
        job.status = ScheduledJobStatus::Verifying;
        job.audit_references.push(audit_reference);
        job.updated_at_unix_ms = now_unix_ms;
        self.refresh_supervisor(None);
        Ok(())
    }

    pub fn record_execution_failure(
        &mut self,
        job_id: &ScheduledJobId,
        receipt: ScheduledExecutionReceipt,
        failure: ScheduledFailure,
        audit_reference: impl Into<String>,
        now_unix_ms: u64,
    ) -> Result<(), SchedulingError> {
        require_timestamp(now_unix_ms)?;
        receipt.validate().map_err(SchedulingError::InvalidState)?;
        failure.validate().map_err(SchedulingError::InvalidState)?;
        if receipt.succeeded {
            return Err(SchedulingError::InvalidTransition(
                "A failed execution receipt cannot report success".into(),
            ));
        }
        let audit_reference = audit_reference.into();
        validate_reference(&audit_reference)?;
        let schedule_id = self.job(job_id)?.schedule_id.clone();
        let schedule = self.schedule(&schedule_id)?.clone();
        {
            let job = self
                .state
                .jobs
                .get_mut(job_id)
                .expect("validated job must exist");
            if job.status != ScheduledJobStatus::Running {
                return Err(SchedulingError::InvalidTransition(format!(
                    "Job '{job_id}' is not running"
                )));
            }
            let attempt = current_running_attempt(job)?;
            attempt.status = ScheduleAttemptStatus::Failed;
            attempt.completed_at_unix_ms = Some(now_unix_ms);
            attempt.execution_receipt = Some(receipt);
            attempt.failure = Some(failure.clone());
            attempt.audit_references.push(audit_reference.clone());
            job.audit_references.push(audit_reference);
            job.updated_at_unix_ms = now_unix_ms;
        }
        self.finish_failed_attempt(job_id, &schedule, failure, now_unix_ms)
    }

    pub fn record_timeout(
        &mut self,
        job_id: &ScheduledJobId,
        failure: ScheduledFailure,
        audit_reference: impl Into<String>,
        now_unix_ms: u64,
    ) -> Result<(), SchedulingError> {
        require_timestamp(now_unix_ms)?;
        failure.validate().map_err(SchedulingError::InvalidState)?;
        let audit_reference = audit_reference.into();
        validate_reference(&audit_reference)?;
        let schedule_id = self.job(job_id)?.schedule_id.clone();
        let schedule = self.schedule(&schedule_id)?.clone();
        {
            let job = self
                .state
                .jobs
                .get_mut(job_id)
                .expect("validated job must exist");
            if job.status != ScheduledJobStatus::Running {
                return Err(SchedulingError::InvalidTransition(format!(
                    "Job '{job_id}' is not running"
                )));
            }
            let attempt = current_running_attempt(job)?;
            attempt.status = ScheduleAttemptStatus::TimedOut;
            attempt.completed_at_unix_ms = Some(now_unix_ms);
            attempt.failure = Some(failure.clone());
            attempt.audit_references.push(audit_reference.clone());
            job.audit_references.push(audit_reference);
            job.updated_at_unix_ms = now_unix_ms;
        }
        self.finish_failed_attempt(job_id, &schedule, failure, now_unix_ms)
    }

    pub fn record_verification(
        &mut self,
        job_id: &ScheduledJobId,
        receipt: ScheduledVerificationReceipt,
        audit_reference: impl Into<String>,
        now_unix_ms: u64,
    ) -> Result<(), SchedulingError> {
        require_timestamp(now_unix_ms)?;
        receipt.validate().map_err(SchedulingError::InvalidState)?;
        let audit_reference = audit_reference.into();
        validate_reference(&audit_reference)?;
        let snapshot = self.job(job_id)?.clone();
        let schedule = self.schedule(&snapshot.schedule_id)?.clone();
        if snapshot.status != ScheduledJobStatus::Verifying {
            return Err(SchedulingError::InvalidTransition(format!(
                "Job '{job_id}' is not awaiting verification"
            )));
        }
        if receipt.verified {
            {
                let job = self
                    .state
                    .jobs
                    .get_mut(job_id)
                    .expect("validated job must exist");
                let attempt = current_verification_attempt(job)?;
                attempt.status = ScheduleAttemptStatus::Succeeded;
                attempt.completed_at_unix_ms = Some(now_unix_ms);
                attempt.verification_receipt = Some(receipt.clone());
                attempt.audit_references.push(audit_reference.clone());
                job.status = ScheduledJobStatus::Completed;
                job.evidence_references
                    .extend(receipt.evidence_references.clone());
                job.audit_references.push(audit_reference);
                job.updated_at_unix_ms = now_unix_ms;
                job.completed_at_unix_ms = Some(now_unix_ms);
                job.blocker = None;
            }
            self.notify_once(
                SchedulerNotificationKind::JobCompleted,
                &snapshot,
                "Scheduled action completed with verified supporting evidence",
                now_unix_ms,
            );
            self.refresh_supervisor(None);
            return Ok(());
        }

        let failure = ScheduledFailure {
            code: "verification_failed".into(),
            message: "The scheduled action ran, but its success criteria were not verified".into(),
            retryable: true,
            permanent: false,
            evidence_reference: Some(receipt.verification_result_reference.clone()),
        };
        {
            let job = self
                .state
                .jobs
                .get_mut(job_id)
                .expect("validated job must exist");
            let attempt = current_verification_attempt(job)?;
            attempt.status = ScheduleAttemptStatus::Failed;
            attempt.completed_at_unix_ms = Some(now_unix_ms);
            attempt.verification_receipt = Some(receipt);
            attempt.failure = Some(failure.clone());
            attempt.audit_references.push(audit_reference.clone());
            job.audit_references.push(audit_reference);
            job.updated_at_unix_ms = now_unix_ms;
        }
        self.finish_failed_attempt(job_id, &schedule, failure, now_unix_ms)
    }

    pub fn prepare_retry(
        &mut self,
        job_id: &ScheduledJobId,
        new_approach_fingerprint: impl Into<String>,
        material_change_description: impl Into<String>,
        now_unix_ms: u64,
    ) -> Result<(), SchedulingError> {
        require_timestamp(now_unix_ms)?;
        let new_approach_fingerprint = new_approach_fingerprint.into();
        validate_fingerprint(&new_approach_fingerprint)?;
        let material_change_description = material_change_description.into();
        if material_change_description.trim().is_empty()
            || material_change_description.chars().count() > 2_000
        {
            return Err(SchedulingError::InvalidState(
                "Retry material change requires a precise bounded description".into(),
            ));
        }
        let snapshot = self.job(job_id)?.clone();
        let schedule = self.schedule(&snapshot.schedule_id)?.clone();
        if snapshot.status != ScheduledJobStatus::Blocked {
            return Err(SchedulingError::InvalidTransition(format!(
                "Job '{job_id}' is not blocked for a retry"
            )));
        }
        if snapshot.attempts.len() >= usize::from(schedule.retry_policy.max_attempts) {
            return Err(SchedulingError::AttemptsExhausted(snapshot.id));
        }
        let previous = snapshot
            .last_approach_fingerprint
            .as_deref()
            .ok_or_else(|| SchedulingError::MaterialChangeRequired(snapshot.id.clone()))?;
        if previous == new_approach_fingerprint {
            return Err(SchedulingError::MaterialChangeRequired(snapshot.id));
        }
        let last_failure = snapshot
            .attempts
            .last()
            .and_then(|attempt| attempt.failure.as_ref())
            .ok_or_else(|| {
                SchedulingError::InvalidTransition(
                    "Blocked retry has no recorded failed approach".into(),
                )
            })?;
        if !failure_is_retryable(&schedule.retry_policy, last_failure) {
            return Err(SchedulingError::InvalidTransition(
                "The last scheduled failure is not retryable".into(),
            ));
        }
        let audit_digest = digest_text(&format!(
            "{}:{}:{}",
            previous, new_approach_fingerprint, material_change_description
        ));
        let job = self
            .state
            .jobs
            .get_mut(job_id)
            .expect("validated job must exist");
        if let Some(attempt) = job.attempts.last_mut() {
            attempt.material_change_fingerprint = Some(new_approach_fingerprint);
            attempt
                .audit_references
                .push(format!("audit:scheduler:material-change:{audit_digest}"));
        }
        job.status = ScheduledJobStatus::RetryPending;
        job.next_retry_at_unix_ms =
            Some(now_unix_ms.saturating_add(schedule.retry_policy.backoff_ms));
        job.blocker = None;
        job.updated_at_unix_ms = now_unix_ms;
        self.refresh_supervisor(None);
        Ok(())
    }

    pub fn recover_after_restart(
        &mut self,
        now_unix_ms: u64,
    ) -> Result<SchedulerRecoveryReport, SchedulingError> {
        require_timestamp(now_unix_ms)?;
        let job_ids = self.state.jobs.keys().cloned().collect::<Vec<_>>();
        let mut report = SchedulerRecoveryReport {
            resumable_job_ids: Vec::new(),
            verification_job_ids: Vec::new(),
            renewed_approval_job_ids: Vec::new(),
            stale_job_ids: Vec::new(),
        };
        for job_id in job_ids {
            let snapshot = self
                .state
                .jobs
                .get(&job_id)
                .cloned()
                .expect("collected job must exist");
            if snapshot.status.is_terminal() {
                continue;
            }
            if now_unix_ms > snapshot.expires_at_unix_ms {
                self.mark_stale(&job_id, now_unix_ms, "restart_job_stale")?;
                report.stale_job_ids.push(job_id);
                continue;
            }
            let attempts_exhausted =
                self.state
                    .schedules
                    .get(&snapshot.schedule_id)
                    .is_some_and(|schedule| {
                        snapshot.attempts.len() >= usize::from(schedule.retry_policy.max_attempts)
                    });
            match snapshot.status {
                ScheduledJobStatus::Running => match snapshot.action.interruption_policy {
                    InterruptionPolicy::ResumeAutomatically
                        if snapshot.action.may_execute_automatically() && !attempts_exhausted =>
                    {
                        self.interrupt_current_attempt(&job_id, now_unix_ms)?;
                        let job = self
                            .state
                            .jobs
                            .get_mut(&job_id)
                            .expect("validated job must exist");
                        job.status = ScheduledJobStatus::Queued;
                        job.last_approach_fingerprint = None;
                        job.blocker = None;
                        job.updated_at_unix_ms = now_unix_ms;
                        report.resumable_job_ids.push(job_id);
                    }
                    InterruptionPolicy::VerifyBeforeResume => {
                        let job = self
                            .state
                            .jobs
                            .get_mut(&job_id)
                            .expect("validated job must exist");
                        let attempt = job.attempts.last_mut().ok_or_else(|| {
                            SchedulingError::InvalidState(
                                "Running job has no persisted attempt".into(),
                            )
                        })?;
                        attempt.phase = ScheduleAttemptPhase::Verification;
                        attempt.status = ScheduleAttemptStatus::AwaitingVerification;
                        attempt.execution_receipt = None;
                        attempt.failure = None;
                        attempt.completed_at_unix_ms = None;
                        job.status = ScheduledJobStatus::Verifying;
                        job.updated_at_unix_ms = now_unix_ms;
                        report.verification_job_ids.push(job_id);
                    }
                    InterruptionPolicy::RenewApproval if !attempts_exhausted => {
                        self.interrupt_current_attempt(&job_id, now_unix_ms)?;
                        let job = self
                            .state
                            .jobs
                            .get_mut(&job_id)
                            .expect("validated job must exist");
                        job.status = ScheduledJobStatus::AwaitingApproval;
                        job.approval_id = None;
                        job.updated_at_unix_ms = now_unix_ms;
                        report.renewed_approval_job_ids.push(job_id);
                    }
                    InterruptionPolicy::NeverResume
                    | InterruptionPolicy::ResumeAutomatically
                    | InterruptionPolicy::RenewApproval => {
                        self.mark_stale(
                            &job_id,
                            now_unix_ms,
                            "unsafe_interrupted_job_not_resumable",
                        )?;
                        report.stale_job_ids.push(job_id);
                    }
                },
                ScheduledJobStatus::Verifying => {
                    report.verification_job_ids.push(job_id);
                }
                ScheduledJobStatus::AwaitingApproval => {
                    let job = self
                        .state
                        .jobs
                        .get_mut(&job_id)
                        .expect("validated job must exist");
                    job.approval_id = None;
                    job.updated_at_unix_ms = now_unix_ms;
                    report.renewed_approval_job_ids.push(job_id);
                }
                ScheduledJobStatus::Queued => {
                    report.resumable_job_ids.push(job_id);
                }
                ScheduledJobStatus::RetryPending => {
                    if snapshot
                        .next_retry_at_unix_ms
                        .is_some_and(|retry_at| retry_at <= now_unix_ms)
                    {
                        let job = self
                            .state
                            .jobs
                            .get_mut(&job_id)
                            .expect("validated job must exist");
                        job.status = ScheduledJobStatus::Queued;
                        job.next_retry_at_unix_ms = None;
                        job.updated_at_unix_ms = now_unix_ms;
                        report.resumable_job_ids.push(job_id);
                    }
                }
                ScheduledJobStatus::Blocked => {}
                ScheduledJobStatus::Completed
                | ScheduledJobStatus::Failed
                | ScheduledJobStatus::Cancelled
                | ScheduledJobStatus::Skipped
                | ScheduledJobStatus::Stale => unreachable!("terminal jobs were skipped"),
            }
        }
        let wake = self.plan_wake(now_unix_ms);
        self.state.supervisor.status = SchedulerSupervisorStatus::Healthy;
        self.state.supervisor.detail = None;
        self.state.supervisor.last_tick_at_unix_ms = Some(now_unix_ms);
        self.state.supervisor.next_wake_at_unix_ms = wake.wake_at_unix_ms;
        self.refresh_supervisor(Some(now_unix_ms));
        Ok(report)
    }

    pub fn acknowledge_notification(
        &mut self,
        notification_id: &SchedulerNotificationId,
        now_unix_ms: u64,
    ) -> Result<(), SchedulingError> {
        require_timestamp(now_unix_ms)?;
        let notification = self
            .state
            .notifications
            .iter_mut()
            .find(|notification| notification.id == *notification_id)
            .ok_or_else(|| {
                SchedulingError::InvalidState(format!(
                    "Scheduler notification '{notification_id}' was not found"
                ))
            })?;
        notification
            .acknowledged_at_unix_ms
            .get_or_insert(now_unix_ms);
        Ok(())
    }

    pub fn mark_supervisor_degraded(
        &mut self,
        reason: impl Into<String>,
        now_unix_ms: u64,
    ) -> Result<(), SchedulingError> {
        require_timestamp(now_unix_ms)?;
        let reason = reason.into();
        if reason.trim().is_empty() || reason.chars().count() > 2_000 {
            return Err(SchedulingError::InvalidState(
                "Scheduler degradation requires a bounded reason".into(),
            ));
        }
        self.state.supervisor.status = SchedulerSupervisorStatus::Degraded;
        self.state.supervisor.detail = Some(reason.clone());
        self.state.supervisor.last_tick_at_unix_ms = Some(now_unix_ms);
        let schedule = self.state.schedules.values().next().cloned();
        if let Some(schedule) = schedule {
            self.push_notification(
                SchedulerNotificationKind::SupervisorDegraded,
                schedule.owner_id,
                schedule.id,
                None,
                reason,
                now_unix_ms,
            );
        }
        self.refresh_supervisor(Some(now_unix_ms));
        Ok(())
    }

    pub fn to_durable_json(&self) -> Result<String, SchedulingError> {
        self.validate()?;
        serde_json::to_string(&self.state)
            .map_err(|error| SchedulingError::InvalidState(error.to_string()))
    }

    pub fn from_durable_json(serialized: &str) -> Result<Self, SchedulingError> {
        let state: SchedulingServiceState = serde_json::from_str(serialized)
            .map_err(|error| SchedulingError::InvalidState(error.to_string()))?;
        let service = Self { state };
        service.validate()?;
        Ok(service)
    }

    pub fn validate(&self) -> Result<(), SchedulingError> {
        if self.state.schema_version != SCHEDULING_SERVICE_SCHEMA_VERSION {
            return Err(SchedulingError::InvalidState(format!(
                "Unsupported scheduling-service schema version: {}; expected {}",
                self.state.schema_version, SCHEDULING_SERVICE_SCHEMA_VERSION
            )));
        }
        if self.state.schedules.len() > MAX_SCHEDULES
            || self.state.jobs.len() > MAX_JOBS
            || self.state.notifications.len() > MAX_NOTIFICATIONS
        {
            return Err(SchedulingError::InvalidState(
                "Persisted scheduler state exceeds its bounded capacity".into(),
            ));
        }
        for (id, schedule) in &self.state.schedules {
            if id != &schedule.id {
                return Err(SchedulingError::InvalidState(
                    "Persisted schedule key does not match its id".into(),
                ));
            }
            schedule.validate().map_err(SchedulingError::InvalidState)?;
        }
        let mut observed_occurrences = BTreeSet::new();
        for (id, job) in &self.state.jobs {
            if id != &job.id {
                return Err(SchedulingError::InvalidState(
                    "Persisted job key does not match its id".into(),
                ));
            }
            job.validate().map_err(SchedulingError::InvalidState)?;
            if !self.state.schedules.contains_key(&job.schedule_id) {
                return Err(SchedulingError::InvalidState(format!(
                    "Persisted job '{}' references a missing schedule",
                    job.id
                )));
            }
            if !observed_occurrences.insert(job.occurrence_key.clone()) {
                return Err(SchedulingError::InvalidState(
                    "Persisted scheduled occurrences are duplicated".into(),
                ));
            }
            if !self.state.occurrence_index.contains(&job.occurrence_key) {
                return Err(SchedulingError::InvalidState(format!(
                    "Persisted job '{}' is missing from the occurrence index",
                    job.id
                )));
            }
        }
        for notification in &self.state.notifications {
            notification
                .validate()
                .map_err(SchedulingError::InvalidState)?;
        }
        for approval_id in &self.state.consumed_single_use_approval_ids {
            validate_identifier("Consumed scheduler approval id", approval_id)?;
        }
        self.state
            .supervisor
            .validate()
            .map_err(SchedulingError::InvalidState)
    }

    fn validate_execution_approval(
        &self,
        job: &ScheduledJob,
        approval: &PendingApproval,
        now_unix_ms: u64,
    ) -> Result<ApprovalUse, SchedulingError> {
        match approval.status {
            ApprovalStatus::Approved => {}
            ApprovalStatus::Expired => {
                return Err(SchedulingError::ApprovalExpired(format!(
                    "Approval '{}' expired",
                    approval.id
                )));
            }
            ApprovalStatus::Revoked => {
                return Err(SchedulingError::ApprovalRevoked(format!(
                    "Approval '{}' was revoked",
                    approval.id
                )));
            }
            ApprovalStatus::Consumed => {
                return Err(SchedulingError::ApprovalConsumed(format!(
                    "Approval '{}' was already consumed",
                    approval.id
                )));
            }
            ApprovalStatus::Pending | ApprovalStatus::Denied => {
                return Err(SchedulingError::ApprovalMismatch(format!(
                    "Approval '{}' is not approved",
                    approval.id
                )));
            }
        }
        if approval
            .approving_party
            .as_deref()
            .is_none_or(|party| party.trim().is_empty())
        {
            return Err(SchedulingError::ApprovalMismatch(
                "Scheduled approval has no approving identity".into(),
            ));
        }
        let binding = approval.binding.as_ref().ok_or_else(|| {
            SchedulingError::ApprovalMismatch(
                "Scheduled actions require a canonical typed approval binding".into(),
            )
        })?;
        binding.validate().map_err(|message| {
            SchedulingError::ApprovalMismatch(format!(
                "Approval '{}' has an invalid canonical binding: {message}",
                approval.id
            ))
        })?;
        if approval.revoked_at_unix_ms.is_some() {
            return Err(SchedulingError::ApprovalRevoked(format!(
                "Approval '{}' carries a revocation record",
                approval.id
            )));
        }
        if binding.expires_at_unix_ms <= now_unix_ms {
            return Err(SchedulingError::ApprovalExpired(format!(
                "Approval '{}' expired before scheduled execution",
                approval.id
            )));
        }
        if approval.capability != job.action.capability
            || approval.scope != job.action.exact_scope
            || binding.goal_id != job.goal_id.as_str()
            || binding.tool_invocation_id != job.id.as_str()
            || binding.exact_scope != job.action.exact_scope
            || binding.action_digest != job.action.action_digest
            || binding.idempotency_key != job.idempotency_key
        {
            return Err(SchedulingError::ApprovalMismatch(format!(
                "Approval '{}' is not bound to the exact scheduled action",
                approval.id
            )));
        }
        let single_use = match &binding.authorization {
            ApprovalAuthorization::SingleUse => true,
            ApprovalAuthorization::Standing { scope_digest } => {
                if scope_digest != &job.action.action_digest {
                    return Err(SchedulingError::ApprovalMismatch(format!(
                        "Standing approval '{}' has a different typed scope",
                        approval.id
                    )));
                }
                false
            }
        };
        if single_use
            && self
                .state
                .consumed_single_use_approval_ids
                .contains(&approval.id)
        {
            return Err(SchedulingError::ApprovalConsumed(format!(
                "Approval '{}' was already consumed by another scheduled job",
                approval.id
            )));
        }
        Ok(ApprovalUse {
            id: approval.id.clone(),
            single_use,
        })
    }

    fn enqueue_occurrence(
        &mut self,
        schedule: &ScheduleDefinition,
        scheduled_for_unix_ms: u64,
        now_unix_ms: u64,
    ) -> Result<Option<ScheduledJobId>, SchedulingError> {
        if self.state.jobs.len() >= MAX_JOBS {
            return Err(SchedulingError::CapacityExceeded("job"));
        }
        let occurrence_key = occurrence_key(&schedule.id, scheduled_for_unix_ms);
        if self.state.occurrence_index.contains(&occurrence_key) {
            return Ok(None);
        }
        let id = scheduled_job_id(&schedule.id, scheduled_for_unix_ms);
        let expires_at_unix_ms =
            scheduled_for_unix_ms.saturating_add(schedule.max_execution_lateness_ms);
        let stale = now_unix_ms > expires_at_unix_ms;
        let blocker = stale.then(|| ScheduledFailure {
            code: "scheduled_occurrence_stale".into(),
            message: "The occurrence exceeded its explicit execution window".into(),
            retryable: false,
            permanent: true,
            evidence_reference: Some(format!(
                "scheduler:time:{}:{}",
                scheduled_for_unix_ms, now_unix_ms
            )),
        });
        let job = ScheduledJob {
            schema_version: SCHEDULING_SCHEMA_VERSION,
            id: id.clone(),
            occurrence_key: occurrence_key.clone(),
            schedule_id: schedule.id.clone(),
            goal_id: schedule.goal_id.clone(),
            owner_id: schedule.owner_id.clone(),
            action: schedule.action.clone(),
            idempotency_key: format!("scheduled:{}", digest_text(&occurrence_key)),
            scheduled_for_unix_ms,
            not_before_unix_ms: scheduled_for_unix_ms,
            expires_at_unix_ms,
            status: if stale {
                ScheduledJobStatus::Stale
            } else if schedule.action.may_execute_automatically() {
                ScheduledJobStatus::Queued
            } else {
                ScheduledJobStatus::AwaitingApproval
            },
            attempts: Vec::new(),
            next_retry_at_unix_ms: None,
            last_approach_fingerprint: None,
            approval_id: None,
            evidence_references: Vec::new(),
            audit_references: vec![format!(
                "audit:scheduler:enqueued:{}",
                digest_text(&occurrence_key)
            )],
            blocker,
            created_at_unix_ms: now_unix_ms,
            updated_at_unix_ms: now_unix_ms,
            completed_at_unix_ms: stale.then_some(now_unix_ms),
            cancelled_at_unix_ms: None,
        };
        job.validate().map_err(SchedulingError::InvalidState)?;
        self.state.occurrence_index.insert(occurrence_key);
        self.state.jobs.insert(id.clone(), job.clone());
        if stale {
            self.notify_once(
                SchedulerNotificationKind::JobBlocked,
                &job,
                "Scheduled occurrence was stale and was not executed",
                now_unix_ms,
            );
        } else if job.status == ScheduledJobStatus::AwaitingApproval {
            self.notify_once(
                SchedulerNotificationKind::ApprovalRequired,
                &job,
                "Scheduled action requires an exact current approval",
                now_unix_ms,
            );
        }
        Ok(Some(id))
    }

    fn finish_failed_attempt(
        &mut self,
        job_id: &ScheduledJobId,
        schedule: &ScheduleDefinition,
        failure: ScheduledFailure,
        now_unix_ms: u64,
    ) -> Result<(), SchedulingError> {
        let exhausted = self.state.jobs.get(job_id).is_some_and(|job| {
            job.attempts.len() >= usize::from(schedule.retry_policy.max_attempts)
        });
        let retryable = failure_is_retryable(&schedule.retry_policy, &failure);
        let snapshot = self.job(job_id)?.clone();
        {
            let job = self
                .state
                .jobs
                .get_mut(job_id)
                .expect("validated job must exist");
            job.blocker = Some(failure.clone());
            job.updated_at_unix_ms = now_unix_ms;
            if retryable && !exhausted {
                job.status = ScheduledJobStatus::Blocked;
            } else {
                job.status = ScheduledJobStatus::Failed;
                job.completed_at_unix_ms = Some(now_unix_ms);
            }
        }
        if retryable && !exhausted {
            self.notify_once(
                SchedulerNotificationKind::JobBlocked,
                &snapshot,
                "Scheduled action is blocked until its recorded failure is resolved",
                now_unix_ms,
            );
            self.notify_once(
                SchedulerNotificationKind::RetryRequired,
                &snapshot,
                "Scheduled action failed; a material change is required before retry",
                now_unix_ms,
            );
        } else {
            self.notify_once(
                SchedulerNotificationKind::JobFailed,
                &snapshot,
                if exhausted {
                    "Scheduled action exhausted its bounded attempts"
                } else {
                    "Scheduled action failed permanently"
                },
                now_unix_ms,
            );
        }
        self.refresh_supervisor(None);
        Ok(())
    }

    fn cancel_job_internal(
        &mut self,
        job_id: &ScheduledJobId,
        now_unix_ms: u64,
    ) -> Result<(), SchedulingError> {
        let job = self
            .state
            .jobs
            .get_mut(job_id)
            .ok_or_else(|| SchedulingError::JobNotFound(job_id.clone()))?;
        if job.status.is_terminal() {
            if job.status == ScheduledJobStatus::Cancelled {
                return Ok(());
            }
            return Err(SchedulingError::InvalidTransition(format!(
                "Terminal job '{job_id}' cannot be cancelled"
            )));
        }
        if let Some(attempt) = job.attempts.last_mut()
            && !attempt.status.is_terminal()
        {
            attempt.status = ScheduleAttemptStatus::Cancelled;
            attempt.completed_at_unix_ms = Some(now_unix_ms);
        }
        job.status = ScheduledJobStatus::Cancelled;
        job.cancelled_at_unix_ms = Some(now_unix_ms);
        job.completed_at_unix_ms = Some(now_unix_ms);
        job.next_retry_at_unix_ms = None;
        job.updated_at_unix_ms = now_unix_ms;
        Ok(())
    }

    fn mark_stale(
        &mut self,
        job_id: &ScheduledJobId,
        now_unix_ms: u64,
        code: &str,
    ) -> Result<(), SchedulingError> {
        let snapshot = self.job(job_id)?.clone();
        {
            let job = self
                .state
                .jobs
                .get_mut(job_id)
                .expect("validated job must exist");
            if let Some(attempt) = job.attempts.last_mut()
                && !attempt.status.is_terminal()
            {
                attempt.status = ScheduleAttemptStatus::Interrupted;
                attempt.completed_at_unix_ms = Some(now_unix_ms);
                attempt.failure = Some(ScheduledFailure {
                    code: code.into(),
                    message: "Interrupted scheduled work was not safe to resume".into(),
                    retryable: false,
                    permanent: true,
                    evidence_reference: None,
                });
            }
            job.status = ScheduledJobStatus::Stale;
            job.blocker = Some(ScheduledFailure {
                code: code.into(),
                message: "The scheduled job is no longer valid for automatic execution".into(),
                retryable: false,
                permanent: true,
                evidence_reference: Some(format!("scheduler:recovery:{now_unix_ms}")),
            });
            job.completed_at_unix_ms = Some(now_unix_ms);
            job.updated_at_unix_ms = now_unix_ms;
            job.next_retry_at_unix_ms = None;
        }
        self.notify_once(
            SchedulerNotificationKind::JobBlocked,
            &snapshot,
            "Scheduled job became stale and was not resumed",
            now_unix_ms,
        );
        Ok(())
    }

    fn interrupt_current_attempt(
        &mut self,
        job_id: &ScheduledJobId,
        now_unix_ms: u64,
    ) -> Result<(), SchedulingError> {
        let job = self
            .state
            .jobs
            .get_mut(job_id)
            .ok_or_else(|| SchedulingError::JobNotFound(job_id.clone()))?;
        let attempt = job.attempts.last_mut().ok_or_else(|| {
            SchedulingError::InvalidState("Running job has no persisted attempt".into())
        })?;
        attempt.status = ScheduleAttemptStatus::Interrupted;
        attempt.completed_at_unix_ms = Some(now_unix_ms);
        attempt.failure = Some(ScheduledFailure {
            code: "process_interrupted".into(),
            message: "The scheduler process ended before the attempt outcome was known".into(),
            retryable: true,
            permanent: false,
            evidence_reference: Some(format!("scheduler:restart:{now_unix_ms}")),
        });
        Ok(())
    }

    fn promote_due_retries(&mut self, now_unix_ms: u64) {
        for job in self.state.jobs.values_mut() {
            if job.status == ScheduledJobStatus::RetryPending
                && job
                    .next_retry_at_unix_ms
                    .is_some_and(|retry_at| retry_at <= now_unix_ms)
            {
                job.status = ScheduledJobStatus::Queued;
                job.next_retry_at_unix_ms = None;
                job.updated_at_unix_ms = now_unix_ms;
            }
        }
    }

    fn notify_once(
        &mut self,
        kind: SchedulerNotificationKind,
        job: &ScheduledJob,
        message: &str,
        now_unix_ms: u64,
    ) {
        if self.state.notifications.iter().any(|notification| {
            notification.kind == kind
                && notification.job_id.as_ref() == Some(&job.id)
                && notification.acknowledged_at_unix_ms.is_none()
        }) {
            return;
        }
        self.push_notification(
            kind,
            job.owner_id.clone(),
            job.schedule_id.clone(),
            Some(job.id.clone()),
            message.into(),
            now_unix_ms,
        );
    }

    fn push_notification(
        &mut self,
        kind: SchedulerNotificationKind,
        owner_id: String,
        schedule_id: ScheduleId,
        job_id: Option<ScheduledJobId>,
        message: String,
        now_unix_ms: u64,
    ) {
        if self.state.notifications.len() >= MAX_NOTIFICATIONS {
            if let Some(index) = self
                .state
                .notifications
                .iter()
                .position(|notification| notification.acknowledged_at_unix_ms.is_some())
            {
                self.state.notifications.remove(index);
            } else {
                self.state.notifications.remove(0);
            }
        }
        self.state.notification_sequence = self.state.notification_sequence.saturating_add(1);
        self.state.notifications.push(SchedulerNotification {
            id: SchedulerNotificationId(format!(
                "scheduler-notification:{}",
                self.state.notification_sequence
            )),
            kind,
            owner_id,
            schedule_id,
            job_id,
            message,
            created_at_unix_ms: now_unix_ms,
            acknowledged_at_unix_ms: None,
        });
    }

    fn refresh_supervisor(&mut self, now_unix_ms: Option<u64>) {
        self.state.supervisor.enabled_schedules = self
            .state
            .schedules
            .values()
            .filter(|schedule| schedule.enabled)
            .count();
        self.state.supervisor.queued_jobs = self
            .state
            .jobs
            .values()
            .filter(|job| {
                matches!(
                    job.status,
                    ScheduledJobStatus::Queued | ScheduledJobStatus::RetryPending
                )
            })
            .count();
        self.state.supervisor.awaiting_approval_jobs = self
            .state
            .jobs
            .values()
            .filter(|job| job.status == ScheduledJobStatus::AwaitingApproval)
            .count();
        self.state.supervisor.blocked_jobs = self
            .state
            .jobs
            .values()
            .filter(|job| {
                matches!(
                    job.status,
                    ScheduledJobStatus::Blocked
                        | ScheduledJobStatus::Failed
                        | ScheduledJobStatus::Stale
                )
            })
            .count();
        if let Some(now) = now_unix_ms {
            self.state.supervisor.last_tick_at_unix_ms = Some(now);
        }
    }
}

#[derive(Clone, Debug)]
struct ApprovalUse {
    id: String,
    single_use: bool,
}

#[derive(Clone, Debug)]
struct DueOccurrences {
    first_unix_ms: u64,
    interval_ms: Option<u64>,
    count: u64,
    next_run_unix_ms: Option<u64>,
}

fn due_occurrences(
    timing: &ScheduleTiming,
    next_run_unix_ms: u64,
    now_unix_ms: u64,
) -> DueOccurrences {
    match timing {
        ScheduleTiming::OneShot { .. } => DueOccurrences {
            first_unix_ms: next_run_unix_ms,
            interval_ms: None,
            count: 1,
            next_run_unix_ms: None,
        },
        ScheduleTiming::Recurring { interval_ms, .. } => {
            let count = now_unix_ms
                .saturating_sub(next_run_unix_ms)
                .checked_div(*interval_ms)
                .unwrap_or_default()
                .saturating_add(1);
            let next = next_run_unix_ms.saturating_add(interval_ms.saturating_mul(count));
            DueOccurrences {
                first_unix_ms: next_run_unix_ms,
                interval_ms: Some(*interval_ms),
                count,
                next_run_unix_ms: Some(next),
            }
        }
    }
}

fn selected_occurrences(
    due: &DueOccurrences,
    policy: ScheduleMisfirePolicy,
    misfire_grace_ms: u64,
    now_unix_ms: u64,
) -> Vec<u64> {
    let last = due.interval_ms.map_or(due.first_unix_ms, |interval| {
        due.first_unix_ms
            .saturating_add(interval.saturating_mul(due.count.saturating_sub(1)))
    });
    match policy {
        ScheduleMisfirePolicy::Skip => {
            if now_unix_ms <= last.saturating_add(misfire_grace_ms) {
                vec![last]
            } else {
                Vec::new()
            }
        }
        ScheduleMisfirePolicy::RunOnce => vec![last],
        ScheduleMisfirePolicy::CatchUp { max_jobs } => {
            let selected_count = due.count.min(u64::from(max_jobs));
            (0..selected_count)
                .map(|offset| {
                    due.interval_ms.map_or(due.first_unix_ms, |interval| {
                        due.first_unix_ms
                            .saturating_add(interval.saturating_mul(offset))
                    })
                })
                .collect()
        }
    }
}

fn first_occurrence_at_or_after(anchor: u64, interval: u64, at: u64) -> u64 {
    if at <= anchor {
        return anchor;
    }
    let elapsed = at.saturating_sub(anchor);
    let intervals = elapsed.saturating_add(interval.saturating_sub(1)) / interval;
    anchor.saturating_add(interval.saturating_mul(intervals))
}

fn validate_registered_action(
    action: &RegisteredScheduledAction,
    registry: &ToolRegistry,
) -> Result<(), SchedulingError> {
    action.validate().map_err(SchedulingError::InvalidState)?;
    let digest = scheduled_action_digest(&action.capability, &action.exact_scope, &action.input);
    if action.action_digest != digest {
        return Err(SchedulingError::InvalidState(
            "Scheduled action digest does not match its typed parameters".into(),
        ));
    }
    let descriptor = registry
        .require_available(&action.tool_id)
        .map_err(SchedulingError::ToolContractChanged)?;
    if descriptor.version != action.tool_version
        || descriptor.name != action.capability
        || descriptor.risk != action.risk
        || descriptor.approval_requirement != action.approval_requirement
        || descriptor.interruption_policy != action.interruption_policy
    {
        return Err(SchedulingError::ToolContractChanged(format!(
            "Registered contract for '{}' no longer matches the scheduled action",
            action.tool_id
        )));
    }
    registry
        .validate_input(&action.tool_id, &action.input)
        .map_err(SchedulingError::ToolContractChanged)
}

pub fn scheduled_action_digest(capability: &str, exact_scope: &str, input: &Value) -> String {
    let canonical = canonical_json(&json!({
        "capability": capability,
        "scope": exact_scope,
        "input": input,
    }));
    let bytes = serde_json::to_vec(&canonical).expect("canonical JSON must serialize");
    format!("{:x}", Sha256::digest(bytes))
}

fn canonical_json(value: &Value) -> Value {
    match value {
        Value::Object(object) => {
            let mut keys = object.keys().collect::<Vec<_>>();
            keys.sort();
            Value::Object(Map::from_iter(
                keys.into_iter()
                    .map(|key| (key.clone(), canonical_json(&object[key]))),
            ))
        }
        Value::Array(values) => Value::Array(values.iter().map(canonical_json).collect()),
        _ => value.clone(),
    }
}

fn occurrence_key(schedule_id: &ScheduleId, scheduled_for_unix_ms: u64) -> String {
    format!(
        "occurrence:{}",
        digest_text(&format!("{schedule_id}:{scheduled_for_unix_ms}"))
    )
}

fn scheduled_job_id(schedule_id: &ScheduleId, scheduled_for_unix_ms: u64) -> ScheduledJobId {
    ScheduledJobId(format!(
        "scheduled-job:{}",
        digest_text(&format!("{schedule_id}:{scheduled_for_unix_ms}"))
    ))
}

fn attempt_id(job_id: &ScheduledJobId, ordinal: u16) -> ScheduleAttemptId {
    ScheduleAttemptId(format!(
        "schedule-attempt:{}",
        digest_text(&format!("{job_id}:{ordinal}"))
    ))
}

fn digest_text(value: &str) -> String {
    format!("{:x}", Sha256::digest(value.as_bytes()))
}

fn current_running_attempt(
    job: &mut ScheduledJob,
) -> Result<&mut ScheduledAttempt, SchedulingError> {
    let attempt = job.attempts.last_mut().ok_or_else(|| {
        SchedulingError::InvalidState("Running job has no persisted attempt".into())
    })?;
    if attempt.status != ScheduleAttemptStatus::Running {
        return Err(SchedulingError::InvalidState(
            "Running job's current attempt is not running".into(),
        ));
    }
    Ok(attempt)
}

fn current_verification_attempt(
    job: &mut ScheduledJob,
) -> Result<&mut ScheduledAttempt, SchedulingError> {
    let attempt = job.attempts.last_mut().ok_or_else(|| {
        SchedulingError::InvalidState("Verifying job has no persisted attempt".into())
    })?;
    if attempt.status != ScheduleAttemptStatus::AwaitingVerification {
        return Err(SchedulingError::InvalidState(
            "Verifying job's current attempt is not awaiting verification".into(),
        ));
    }
    Ok(attempt)
}

fn failure_is_retryable(policy: &ScheduleRetryPolicy, failure: &ScheduledFailure) -> bool {
    failure.retryable
        && !failure.permanent
        && policy
            .retryable_failure_codes
            .iter()
            .any(|code| code == &failure.code)
}

fn validate_identifier(label: &str, value: &str) -> Result<(), SchedulingError> {
    if value.is_empty()
        || value.len() > 192
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b':'))
    {
        return Err(SchedulingError::InvalidState(format!(
            "{label} must be a bounded ASCII identifier"
        )));
    }
    Ok(())
}

fn validate_fingerprint(value: &str) -> Result<(), SchedulingError> {
    if value.trim().is_empty() || value.chars().count() > 512 {
        return Err(SchedulingError::InvalidState(
            "Scheduled approach fingerprint must be non-empty and bounded".into(),
        ));
    }
    Ok(())
}

fn validate_reference(value: &str) -> Result<(), SchedulingError> {
    if value.trim().is_empty() || value.chars().count() > 1_024 {
        return Err(SchedulingError::InvalidState(
            "Scheduled audit reference must be non-empty and bounded".into(),
        ));
    }
    Ok(())
}

fn require_timestamp(now_unix_ms: u64) -> Result<(), SchedulingError> {
    if now_unix_ms == 0 {
        Err(SchedulingError::InvalidState(
            "Scheduler operations require a non-zero caller-owned timestamp".into(),
        ))
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eevee_actions::scheduling::ScheduledActionConsequence;
    use eevee_actions::{
        ApprovalRequirement, IdempotencyBehavior, ToolAuditBehavior, ToolAvailability,
        ToolDescriptor, ToolRetryPolicy, ToolRisk, ToolVerificationMethod,
    };
    use eevee_kernel::{ApprovalAuditEntry, ApprovalBinding};
    use serde_json::json;

    const START: u64 = 1_000_000;

    fn registry() -> ToolRegistry {
        ToolRegistry::new([
            ToolDescriptor {
                id: "eevee.runtime.inspect".into(),
                version: "1.0.0".into(),
                name: "runtime__inspect".into(),
                description: "Inspect runtime state".into(),
                input_schema: json!({
                    "type": "object",
                    "properties": {"section": {"type": "string"}},
                    "required": ["section"],
                    "additionalProperties": false
                }),
                output_schema: json!({"type": "object"}),
                server: "runtime".into(),
                permission_scope: "runtime.read".into(),
                risk: ToolRisk::ReadOnly,
                approval_requirement: ApprovalRequirement::Never,
                idempotency: IdempotencyBehavior::Natural,
                timeout_ms: 5_000,
                retry_policy: ToolRetryPolicy {
                    max_attempts: 3,
                    backoff_ms: 10,
                    requires_material_change: true,
                    retryable_failure_codes: vec!["dependency_unavailable".into()],
                },
                verification: ToolVerificationMethod::RuntimeState {
                    field: "status".into(),
                    expected: "ready".into(),
                },
                audit_behavior: ToolAuditBehavior::MetadataOnly,
                availability: ToolAvailability::Available,
                required_credentials: Vec::new(),
                required_dependencies: Vec::new(),
                interruption_policy: InterruptionPolicy::ResumeAutomatically,
            },
            ToolDescriptor {
                id: "eevee.rankforge.publish".into(),
                version: "1.0.0".into(),
                name: "rankforge__publish".into(),
                description: "Publish an exact video".into(),
                input_schema: json!({
                    "type": "object",
                    "properties": {"video_sha256": {"type": "string"}},
                    "required": ["video_sha256"],
                    "additionalProperties": false
                }),
                output_schema: json!({"type": "object"}),
                server: "rankforge".into(),
                permission_scope: "youtube.publish".into(),
                risk: ToolRisk::High,
                approval_requirement: ApprovalRequirement::Always,
                idempotency: IdempotencyBehavior::Keyed,
                timeout_ms: 30_000,
                retry_policy: ToolRetryPolicy::no_retry(),
                verification: ToolVerificationMethod::ProviderReceipt {
                    required_field: "video_id".into(),
                    confirming_values: Vec::new(),
                },
                audit_behavior: ToolAuditBehavior::MetadataOnly,
                availability: ToolAvailability::Available,
                required_credentials: vec!["youtube".into()],
                required_dependencies: Vec::new(),
                interruption_policy: InterruptionPolicy::RenewApproval,
            },
        ])
        .unwrap()
    }

    fn action(read_only: bool) -> RegisteredScheduledAction {
        let (
            tool_id,
            tool_version,
            capability,
            exact_scope,
            input,
            consequence,
            risk,
            approval,
            interruption,
        ) = if read_only {
            (
                "eevee.runtime.inspect",
                "1.0.0",
                "runtime__inspect",
                "runtime.health",
                json!({"section":"health"}),
                ScheduledActionConsequence::ReadOnly,
                ToolRisk::ReadOnly,
                ApprovalRequirement::Never,
                InterruptionPolicy::ResumeAutomatically,
            )
        } else {
            (
                "eevee.rankforge.publish",
                "1.0.0",
                "rankforge__publish",
                "project-1:sha256:private",
                json!({"video_sha256":"abc123"}),
                ScheduledActionConsequence::ExternalSideEffect,
                ToolRisk::High,
                ApprovalRequirement::Always,
                InterruptionPolicy::RenewApproval,
            )
        };
        RegisteredScheduledAction {
            tool_id: tool_id.into(),
            tool_version: tool_version.into(),
            capability: capability.into(),
            exact_scope: exact_scope.into(),
            action_digest: scheduled_action_digest(capability, exact_scope, &input),
            input,
            consequence,
            risk,
            approval_requirement: approval,
            interruption_policy: interruption,
        }
    }

    fn request(id: &str, timing: ScheduleTiming, read_only: bool) -> CreateScheduleRequest {
        CreateScheduleRequest {
            id: ScheduleId::new(id).unwrap(),
            owner_id: "owner-1".into(),
            goal_id: GoalId::new(format!("goal-{id}")).unwrap(),
            title: format!("Schedule {id}"),
            action: action(read_only),
            timing,
            timezone: "America/New_York".into(),
            enabled: true,
            misfire_policy: ScheduleMisfirePolicy::RunOnce,
            misfire_grace_ms: 5_000,
            max_execution_lateness_ms: 86_400_000,
            retry_policy: ScheduleRetryPolicy {
                max_attempts: 2,
                backoff_ms: 100,
                requires_material_change: true,
                retryable_failure_codes: vec![
                    "dependency_unavailable".into(),
                    "verification_failed".into(),
                ],
            },
        }
    }

    fn due_job(
        service: &mut SchedulingService,
        registry: &ToolRegistry,
        read_only: bool,
    ) -> ScheduledJobId {
        service
            .create_schedule(
                request(
                    if read_only { "safe" } else { "unsafe" },
                    ScheduleTiming::OneShot {
                        run_at_unix_ms: START,
                    },
                    read_only,
                ),
                registry,
                START - 1,
            )
            .unwrap();
        service.tick(START).unwrap().created_job_ids[0].clone()
    }

    fn exact_approval(job: &ScheduledJob, now: u64) -> PendingApproval {
        PendingApproval {
            id: "approval-1".into(),
            actor: "owner".into(),
            capability: job.action.capability.clone(),
            scope: job.action.exact_scope.clone(),
            reason: "Approve exact scheduled publish".into(),
            status: ApprovalStatus::Approved,
            binding: Some(ApprovalBinding {
                goal_id: job.goal_id.to_string(),
                step_id: format!("schedule:{}", job.schedule_id),
                tool_invocation_id: job.id.to_string(),
                proposed_action: "Publish exact staged video".into(),
                consequence: "Creates one external YouTube resource".into(),
                exact_scope: job.action.exact_scope.clone(),
                action_digest: job.action.action_digest.clone(),
                idempotency_key: job.idempotency_key.clone(),
                requested_at_unix_ms: now - 10,
                expires_at_unix_ms: now + 1_000,
                authorization: ApprovalAuthorization::SingleUse,
                detail: Vec::new(),
            }),
            approving_party: Some("owner-1".into()),
            resolved_at_unix_ms: Some(now - 5),
            revoked_at_unix_ms: None,
            execution_results: Vec::new(),
            audit_trail: vec![ApprovalAuditEntry {
                occurred_at_unix_ms: now - 5,
                event: "approved".into(),
                actor: "owner-1".into(),
                detail: "Exact scheduled publish approved".into(),
            }],
        }
    }

    fn execution_receipt(succeeded: bool, now: u64) -> ScheduledExecutionReceipt {
        ScheduledExecutionReceipt {
            tool_invocation_id: "invocation-1".into(),
            tool_result_reference: "result:scheduler:1".into(),
            completed_at_unix_ms: now,
            succeeded,
        }
    }

    fn verification_receipt(verified: bool, now: u64) -> ScheduledVerificationReceipt {
        ScheduledVerificationReceipt {
            verifier_id: "runtime-state-verifier:1".into(),
            verification_result_reference: "verification:scheduler:1".into(),
            verified,
            verified_at_unix_ms: now,
            evidence_references: if verified {
                vec!["evidence:scheduler:1".into()]
            } else {
                Vec::new()
            },
        }
    }

    fn retryable_failure() -> ScheduledFailure {
        ScheduledFailure {
            code: "dependency_unavailable".into(),
            message: "Dependency was unavailable".into(),
            retryable: true,
            permanent: false,
            evidence_reference: Some("log:scheduler:dependency".into()),
        }
    }

    #[test]
    fn one_shot_job_survives_restart_without_duplicate() {
        let registry = registry();
        let mut service = SchedulingService::new();
        let job_id = due_job(&mut service, &registry, true);
        let serialized = service.to_durable_json().unwrap();
        let mut restored = SchedulingService::from_durable_json(&serialized).unwrap();
        assert_eq!(
            restored
                .recover_after_restart(START + 1)
                .unwrap()
                .resumable_job_ids,
            vec![job_id.clone()]
        );
        assert!(restored.tick(START + 1).unwrap().created_job_ids.is_empty());
        assert_eq!(restored.jobs().count(), 1);
    }

    #[test]
    fn recurring_tick_deduplicates_and_catch_up_is_bounded() {
        let registry = registry();
        let mut service = SchedulingService::new();
        let mut recurring = request(
            "recurring",
            ScheduleTiming::Recurring {
                anchor_unix_ms: START,
                interval_ms: 1_000,
            },
            true,
        );
        recurring.misfire_policy = ScheduleMisfirePolicy::CatchUp { max_jobs: 2 };
        service
            .create_schedule(recurring, &registry, START - 1)
            .unwrap();
        let tick = service.tick(START + 5_000).unwrap();
        assert_eq!(tick.created_job_ids.len(), 2);
        assert_eq!(tick.skipped_occurrences, 4);
        assert!(
            service
                .tick(START + 5_000)
                .unwrap()
                .created_job_ids
                .is_empty()
        );
        assert_eq!(
            service
                .schedule(&ScheduleId::new("recurring").unwrap())
                .unwrap()
                .next_run_unix_ms,
            Some(START + 6_000)
        );
    }

    #[test]
    fn skip_misfire_does_not_create_a_late_job() {
        let registry = registry();
        let mut service = SchedulingService::new();
        let mut skipped = request(
            "skip",
            ScheduleTiming::OneShot {
                run_at_unix_ms: START,
            },
            true,
        );
        skipped.misfire_policy = ScheduleMisfirePolicy::Skip;
        skipped.misfire_grace_ms = 10;
        service
            .create_schedule(skipped, &registry, START - 1)
            .unwrap();
        let tick = service.tick(START + 11).unwrap();
        assert!(tick.created_job_ids.is_empty());
        assert_eq!(tick.skipped_occurrences, 1);
        assert!(service.notifications().iter().any(|notification| {
            notification.kind == SchedulerNotificationKind::ScheduleMisfired
        }));
    }

    #[test]
    fn exact_approval_cannot_authorize_different_parameters() {
        let registry = registry();
        let mut service = SchedulingService::new();
        let job_id = due_job(&mut service, &registry, false);
        let mut approval = exact_approval(service.job(&job_id).unwrap(), START);
        approval.binding.as_mut().unwrap().exact_scope = "different-project".into();
        let error = service
            .claim_job(&job_id, &registry, Some(&approval), "approach-1", START)
            .unwrap_err();
        assert!(matches!(error, SchedulingError::ApprovalMismatch(_)));
        assert_eq!(
            service.job(&job_id).unwrap().status,
            ScheduledJobStatus::AwaitingApproval
        );
    }

    #[test]
    fn expired_and_revoked_approvals_fail_closed() {
        let registry = registry();
        for (suffix, status, expected) in [
            ("expired", ApprovalStatus::Approved, "expired"),
            ("revoked", ApprovalStatus::Revoked, "revoked"),
        ] {
            let mut service = SchedulingService::new();
            let mut request = request(
                &format!("unsafe-{suffix}"),
                ScheduleTiming::OneShot {
                    run_at_unix_ms: START,
                },
                false,
            );
            request.id = ScheduleId::new(format!("unsafe-{suffix}")).unwrap();
            service
                .create_schedule(request, &registry, START - 1)
                .unwrap();
            let job_id = service.tick(START).unwrap().created_job_ids[0].clone();
            let mut approval = exact_approval(service.job(&job_id).unwrap(), START);
            approval.status = status;
            if suffix == "expired" {
                approval.binding.as_mut().unwrap().expires_at_unix_ms = START;
            }
            let error = service
                .claim_job(&job_id, &registry, Some(&approval), "approach-1", START)
                .unwrap_err();
            assert!(error.to_string().contains(expected));
        }
    }

    #[test]
    fn single_use_approval_cannot_be_reused() {
        let registry = registry();
        let mut service = SchedulingService::new();
        let job_id = due_job(&mut service, &registry, false);
        let approval = exact_approval(service.job(&job_id).unwrap(), START);
        service
            .claim_job(&job_id, &registry, Some(&approval), "approach-1", START)
            .unwrap();

        let mut second = request(
            "unsafe-second",
            ScheduleTiming::OneShot {
                run_at_unix_ms: START + 1,
            },
            false,
        );
        second.id = ScheduleId::new("unsafe-second").unwrap();
        service.create_schedule(second, &registry, START).unwrap();
        let second_id = service.tick(START + 1).unwrap().created_job_ids[0].clone();
        let mut rebound = approval;
        let second_job = service.job(&second_id).unwrap();
        let binding = rebound.binding.as_mut().unwrap();
        binding.goal_id = second_job.goal_id.to_string();
        binding.tool_invocation_id = second_job.id.to_string();
        binding.idempotency_key = second_job.idempotency_key.clone();
        let error = service
            .claim_job(
                &second_id,
                &registry,
                Some(&rebound),
                "approach-2",
                START + 1,
            )
            .unwrap_err();
        assert!(matches!(error, SchedulingError::ApprovalConsumed(_)));
    }

    #[test]
    fn failed_action_requires_material_change_and_exhausts_attempts() {
        let registry = registry();
        let mut service = SchedulingService::new();
        let job_id = due_job(&mut service, &registry, true);
        service
            .claim_job(&job_id, &registry, None, "approach-1", START)
            .unwrap();
        service
            .record_execution_failure(
                &job_id,
                execution_receipt(false, START + 1),
                retryable_failure(),
                "audit:failure:1",
                START + 1,
            )
            .unwrap();
        assert_eq!(
            service.job(&job_id).unwrap().status,
            ScheduledJobStatus::Blocked
        );
        assert!(matches!(
            service.prepare_retry(&job_id, "approach-1", "no change", START + 2),
            Err(SchedulingError::MaterialChangeRequired(_))
        ));
        service
            .prepare_retry(
                &job_id,
                "approach-2",
                "Dependency configuration was repaired",
                START + 2,
            )
            .unwrap();
        service.tick(START + 102).unwrap();
        service
            .claim_job(&job_id, &registry, None, "approach-2", START + 102)
            .unwrap();
        service
            .record_execution_failure(
                &job_id,
                execution_receipt(false, START + 103),
                retryable_failure(),
                "audit:failure:2",
                START + 103,
            )
            .unwrap();
        let job = service.job(&job_id).unwrap();
        assert_eq!(job.status, ScheduledJobStatus::Failed);
        assert_eq!(job.attempts.len(), 2);
        assert!(matches!(
            service.prepare_retry(&job_id, "approach-3", "another change", START + 104),
            Err(SchedulingError::InvalidTransition(_))
        ));
    }

    #[test]
    fn repeated_identical_preclaim_failure_is_not_recorded_twice() {
        let registry = registry();
        let mut service = SchedulingService::new();
        let job_id = due_job(&mut service, &registry, true);
        service
            .record_preclaim_failure(
                &job_id,
                "preflight-1",
                retryable_failure(),
                "audit:preflight:1",
                START,
            )
            .unwrap();
        service
            .prepare_retry(
                &job_id,
                "preflight-2",
                "Dependency state changed",
                START + 1,
            )
            .unwrap();
        service.tick(START + 101).unwrap();
        let error = service
            .record_preclaim_failure(
                &job_id,
                "preflight-1",
                retryable_failure(),
                "audit:preflight:duplicate",
                START + 101,
            )
            .unwrap_err();
        assert!(matches!(error, SchedulingError::MaterialChangeRequired(_)));
        assert_eq!(service.job(&job_id).unwrap().attempts.len(), 1);
    }

    #[test]
    fn unavailable_tool_contract_is_a_bounded_preclaim_failure() {
        let mut registry = registry();
        let mut service = SchedulingService::new();
        let job_id = due_job(&mut service, &registry, true);
        registry
            .set_availability(
                "eevee.runtime.inspect",
                ToolAvailability::Unavailable {
                    reason: "dependency removed".into(),
                },
            )
            .unwrap();
        assert!(matches!(
            service.claim_job(&job_id, &registry, None, "contract-1", START),
            Err(SchedulingError::ToolContractChanged(_))
        ));
        let job = service.job(&job_id).unwrap();
        assert_eq!(job.status, ScheduledJobStatus::Failed);
        assert_eq!(job.attempts.len(), 1);
        assert_eq!(
            job.attempts[0].failure.as_ref().unwrap().code,
            "tool_contract_unavailable"
        );
        assert!(
            service
                .claim_job(&job_id, &registry, None, "contract-1", START + 1)
                .is_err()
        );
        assert_eq!(service.job(&job_id).unwrap().attempts.len(), 1);
    }

    #[test]
    fn completion_requires_verified_evidence() {
        let registry = registry();
        let mut service = SchedulingService::new();
        let job_id = due_job(&mut service, &registry, true);
        service
            .claim_job(&job_id, &registry, None, "approach-1", START)
            .unwrap();
        service
            .record_execution_succeeded(
                &job_id,
                execution_receipt(true, START + 1),
                "audit:execution:1",
                START + 1,
            )
            .unwrap();
        assert_eq!(
            service.job(&job_id).unwrap().status,
            ScheduledJobStatus::Verifying
        );
        service
            .record_verification(
                &job_id,
                verification_receipt(true, START + 2),
                "audit:verification:1",
                START + 2,
            )
            .unwrap();
        let job = service.job(&job_id).unwrap();
        assert_eq!(job.status, ScheduledJobStatus::Completed);
        assert_eq!(job.evidence_references, vec!["evidence:scheduler:1"]);
        service.validate().unwrap();
    }

    #[test]
    fn failed_verification_prevents_completion() {
        let registry = registry();
        let mut service = SchedulingService::new();
        let job_id = due_job(&mut service, &registry, true);
        service
            .claim_job(&job_id, &registry, None, "approach-1", START)
            .unwrap();
        service
            .record_execution_succeeded(
                &job_id,
                execution_receipt(true, START + 1),
                "audit:execution:1",
                START + 1,
            )
            .unwrap();
        service
            .record_verification(
                &job_id,
                verification_receipt(false, START + 2),
                "audit:verification:failed",
                START + 2,
            )
            .unwrap();
        assert_eq!(
            service.job(&job_id).unwrap().status,
            ScheduledJobStatus::Blocked
        );
        assert!(service.job(&job_id).unwrap().evidence_references.is_empty());
    }

    #[test]
    fn restart_resumes_safe_work_but_requires_new_approval_for_unsafe_work() {
        let registry = registry();
        let mut service = SchedulingService::new();
        let safe_id = due_job(&mut service, &registry, true);
        service
            .claim_job(&safe_id, &registry, None, "safe-approach", START)
            .unwrap();

        let unsafe_request = request(
            "restart-unsafe",
            ScheduleTiming::OneShot {
                run_at_unix_ms: START + 1,
            },
            false,
        );
        service
            .create_schedule(unsafe_request, &registry, START)
            .unwrap();
        let unsafe_id = service.tick(START + 1).unwrap().created_job_ids[0].clone();
        let approval = exact_approval(service.job(&unsafe_id).unwrap(), START + 1);
        service
            .claim_job(
                &unsafe_id,
                &registry,
                Some(&approval),
                "unsafe-approach",
                START + 1,
            )
            .unwrap();

        let serialized = service.to_durable_json().unwrap();
        let mut restored = SchedulingService::from_durable_json(&serialized).unwrap();
        let report = restored.recover_after_restart(START + 2).unwrap();
        assert_eq!(report.resumable_job_ids, vec![safe_id.clone()]);
        assert_eq!(report.renewed_approval_job_ids, vec![unsafe_id.clone()]);
        assert_eq!(
            restored.job(&safe_id).unwrap().status,
            ScheduledJobStatus::Queued
        );
        assert_eq!(
            restored.job(&unsafe_id).unwrap().status,
            ScheduledJobStatus::AwaitingApproval
        );
        assert!(restored.job(&unsafe_id).unwrap().approval_id.is_none());
    }

    #[test]
    fn stale_cross_day_job_is_never_auto_resumed() {
        let registry = registry();
        let mut service = SchedulingService::new();
        let mut stale = request(
            "stale",
            ScheduleTiming::OneShot {
                run_at_unix_ms: START,
            },
            false,
        );
        stale.max_execution_lateness_ms = 1_000;
        service
            .create_schedule(stale, &registry, START - 1)
            .unwrap();
        let job_id = service.tick(START + 86_400_000).unwrap().created_job_ids[0].clone();
        assert_eq!(
            service.job(&job_id).unwrap().status,
            ScheduledJobStatus::Stale
        );
        assert!(matches!(
            service.claim_job(&job_id, &registry, None, "approach", START + 86_400_000),
            Err(SchedulingError::InvalidTransition(_))
        ));
        assert!(
            service
                .recover_after_restart(START + 86_400_001)
                .unwrap()
                .resumable_job_ids
                .is_empty()
        );
    }

    #[test]
    fn per_job_cancel_and_wake_plan_are_persisted() {
        let registry = registry();
        let mut service = SchedulingService::new();
        let job_id = due_job(&mut service, &registry, true);
        service.cancel_job(&job_id, START + 1).unwrap();
        assert_eq!(
            service.job(&job_id).unwrap().status,
            ScheduledJobStatus::Cancelled
        );
        assert!(service.plan_wake(START + 1).wake_at_unix_ms.is_none());
        let restored =
            SchedulingService::from_durable_json(&service.to_durable_json().unwrap()).unwrap();
        assert_eq!(
            restored.job(&job_id).unwrap().status,
            ScheduledJobStatus::Cancelled
        );
    }

    #[test]
    fn future_schema_fails_closed() {
        let service = SchedulingService::new();
        let mut value: Value = serde_json::from_str(&service.to_durable_json().unwrap()).unwrap();
        value["schema_version"] = json!(SCHEDULING_SERVICE_SCHEMA_VERSION + 1);
        assert!(SchedulingService::from_durable_json(&value.to_string()).is_err());
    }
}
