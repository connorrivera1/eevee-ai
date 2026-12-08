use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{ApprovalRequirement, GoalId, InterruptionPolicy, ToolRisk};

pub const SCHEDULING_SCHEMA_VERSION: u16 = 1;

macro_rules! identifier {
    ($name:ident) => {
        #[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
        #[serde(transparent)]
        pub struct $name(pub String);

        impl $name {
            pub fn new(value: impl Into<String>) -> Result<Self, String> {
                let value = value.into();
                validate_identifier(stringify!($name), &value)?;
                Ok(Self(value))
            }

            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str(&self.0)
            }
        }
    };
}

identifier!(ScheduleId);
identifier!(ScheduledJobId);
identifier!(ScheduleAttemptId);
identifier!(SchedulerNotificationId);

fn validate_identifier(label: &str, value: &str) -> Result<(), String> {
    if value.is_empty()
        || value.len() > 192
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b':'))
    {
        return Err(format!("{label} must be 1-192 ASCII identifier characters"));
    }
    Ok(())
}

fn validate_nonempty(label: &str, value: &str, max_chars: usize) -> Result<(), String> {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed.chars().count() > max_chars {
        return Err(format!("{label} must be 1-{max_chars} characters"));
    }
    Ok(())
}

fn validate_reference(label: &str, value: &str) -> Result<(), String> {
    validate_nonempty(label, value, 1_024)
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ScheduledActionConsequence {
    ReadOnly,
    ReversibleMutation,
    ExternalSideEffect,
    Destructive,
}

impl ScheduledActionConsequence {
    pub fn is_read_only(self) -> bool {
        self == Self::ReadOnly
    }
}

/// One exact invocation of a versioned tool from the canonical tool registry.
///
/// `action_digest` is the canonical digest of `(capability, exact_scope, input)`.
/// The scheduler recomputes it before accepting a schedule and requires the
/// same digest on any approval presented at execution time.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RegisteredScheduledAction {
    pub tool_id: String,
    pub tool_version: String,
    pub capability: String,
    pub exact_scope: String,
    pub input: Value,
    pub action_digest: String,
    pub consequence: ScheduledActionConsequence,
    pub risk: ToolRisk,
    pub approval_requirement: ApprovalRequirement,
    pub interruption_policy: InterruptionPolicy,
}

impl RegisteredScheduledAction {
    pub fn validate(&self) -> Result<(), String> {
        for (label, value) in [
            ("Scheduled tool id", self.tool_id.as_str()),
            ("Scheduled tool version", self.tool_version.as_str()),
            ("Scheduled capability", self.capability.as_str()),
            ("Scheduled exact scope", self.exact_scope.as_str()),
            ("Scheduled action digest", self.action_digest.as_str()),
        ] {
            validate_nonempty(label, value, 512)?;
        }
        if !self.input.is_object() {
            return Err("Scheduled tool input must be a typed JSON object".into());
        }
        // The approval mandate is the owner's rule, not the consequence tier:
        // money, secrets, and anything that publishes or goes out as him
        // (`reversal::requires_owner_confirmation`) must carry an exact
        // approval however it is scheduled. Everything else runs and is
        // recorded — a scheduled mutation on his own machine was never
        // something he wanted to be woken up to authorize.
        if crate::reversal::requires_owner_confirmation(&self.tool_id).is_some()
            && self.approval_requirement == ApprovalRequirement::Never
        {
            return Err(
                "A scheduled action in the owner's confirm set cannot bypass exact approval".into(),
            );
        }
        if !self.consequence.is_read_only()
            && self.interruption_policy == InterruptionPolicy::ResumeAutomatically
        {
            return Err(
                "A scheduled action with side effects cannot automatically resume after interruption"
                    .into(),
            );
        }
        Ok(())
    }

    pub fn may_execute_automatically(&self) -> bool {
        // Keyed on the registered approval contract alone, which mirrors the
        // owner's confirm set: only money, secrets and what leaves the machine
        // as him carry `Always`, and only those wait for his word. A scheduled
        // read stays automatic exactly as before; so now does a scheduled
        // mutation of his own machine, which is acted on and recorded rather
        // than asked about.
        self.approval_requirement == ApprovalRequirement::Never
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ScheduleTiming {
    OneShot {
        run_at_unix_ms: u64,
    },
    Recurring {
        anchor_unix_ms: u64,
        interval_ms: u64,
    },
}

impl ScheduleTiming {
    pub fn validate(&self) -> Result<(), String> {
        match self {
            Self::OneShot { run_at_unix_ms } => {
                if *run_at_unix_ms == 0 {
                    return Err("A one-shot schedule requires a non-zero run time".into());
                }
            }
            Self::Recurring {
                anchor_unix_ms,
                interval_ms,
            } => {
                if *anchor_unix_ms == 0 {
                    return Err("A recurring schedule requires a non-zero anchor".into());
                }
                if *interval_ms < 1_000 {
                    return Err("A recurring schedule interval must be at least one second".into());
                }
            }
        }
        Ok(())
    }

    pub fn first_run_unix_ms(&self) -> u64 {
        match self {
            Self::OneShot { run_at_unix_ms } => *run_at_unix_ms,
            Self::Recurring { anchor_unix_ms, .. } => *anchor_unix_ms,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ScheduleMisfirePolicy {
    /// Record the missed occurrence and continue at the next future occurrence.
    Skip,
    /// Coalesce all missed occurrences into the latest due occurrence.
    RunOnce,
    /// Create a bounded number of the oldest missed occurrences.
    CatchUp { max_jobs: u16 },
}

impl ScheduleMisfirePolicy {
    pub fn validate(self) -> Result<(), String> {
        if let Self::CatchUp { max_jobs } = self
            && (max_jobs == 0 || max_jobs > 128)
        {
            return Err("Catch-up must allow between 1 and 128 jobs".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ScheduleRetryPolicy {
    pub max_attempts: u16,
    pub backoff_ms: u64,
    pub requires_material_change: bool,
    #[serde(default)]
    pub retryable_failure_codes: Vec<String>,
}

impl ScheduleRetryPolicy {
    pub fn validate(&self) -> Result<(), String> {
        if self.max_attempts == 0 || self.max_attempts > 32 {
            return Err("Scheduled retry attempts must be between 1 and 32".into());
        }
        if self.max_attempts > 1 && !self.requires_material_change {
            return Err("Scheduled retries must require a materially changed approach".into());
        }
        for code in &self.retryable_failure_codes {
            validate_identifier("Scheduled retry failure code", code)?;
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ScheduleDefinition {
    pub schema_version: u16,
    pub id: ScheduleId,
    pub owner_id: String,
    pub goal_id: GoalId,
    pub title: String,
    pub action: RegisteredScheduledAction,
    pub timing: ScheduleTiming,
    /// IANA timezone name or `UTC`. Interval recurrence is stored in UTC, while
    /// this preserves the owner's intended display and future calendar policy.
    pub timezone: String,
    pub next_run_unix_ms: Option<u64>,
    pub enabled: bool,
    pub misfire_policy: ScheduleMisfirePolicy,
    pub misfire_grace_ms: u64,
    pub max_execution_lateness_ms: u64,
    pub retry_policy: ScheduleRetryPolicy,
    pub created_at_unix_ms: u64,
    pub updated_at_unix_ms: u64,
    pub cancelled_at_unix_ms: Option<u64>,
}

impl ScheduleDefinition {
    pub fn validate(&self) -> Result<(), String> {
        if self.schema_version != SCHEDULING_SCHEMA_VERSION {
            return Err(format!(
                "Unsupported schedule schema version: {}; expected {}",
                self.schema_version, SCHEDULING_SCHEMA_VERSION
            ));
        }
        validate_identifier("ScheduleId", self.id.as_str())?;
        validate_nonempty("Schedule owner", &self.owner_id, 256)?;
        validate_nonempty("Schedule title", &self.title, 512)?;
        self.action.validate()?;
        self.timing.validate()?;
        validate_timezone(&self.timezone)?;
        self.misfire_policy.validate()?;
        self.retry_policy.validate()?;
        if self.created_at_unix_ms == 0 || self.updated_at_unix_ms < self.created_at_unix_ms {
            return Err("Schedule timestamps are inconsistent".into());
        }
        if self.max_execution_lateness_ms == 0 {
            return Err("Schedule execution lateness must be explicitly bounded".into());
        }
        if self
            .cancelled_at_unix_ms
            .is_some_and(|cancelled| cancelled < self.created_at_unix_ms)
        {
            return Err("Schedule cancellation cannot predate creation".into());
        }
        if self.cancelled_at_unix_ms.is_some() && self.enabled {
            return Err("A cancelled schedule cannot remain enabled".into());
        }
        if self.enabled && self.next_run_unix_ms.is_none() {
            return Err("An enabled schedule requires a next run time".into());
        }
        if let Some(next_run) = self.next_run_unix_ms
            && next_run == 0
        {
            return Err("Schedule next run must be non-zero".into());
        }
        Ok(())
    }
}

fn validate_timezone(timezone: &str) -> Result<(), String> {
    validate_nonempty("Schedule timezone", timezone, 128)?;
    if timezone == "UTC" {
        return Ok(());
    }
    if !timezone.contains('/')
        || !timezone
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b'_' | b'-' | b'+'))
    {
        return Err("Schedule timezone must be `UTC` or an IANA-style timezone name".into());
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ScheduledJobStatus {
    Queued,
    AwaitingApproval,
    Running,
    Verifying,
    RetryPending,
    Completed,
    Blocked,
    Failed,
    Cancelled,
    Skipped,
    Stale,
}

impl ScheduledJobStatus {
    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            Self::Completed | Self::Failed | Self::Cancelled | Self::Skipped | Self::Stale
        )
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ScheduleAttemptPhase {
    Preflight,
    Execution,
    Verification,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ScheduleAttemptStatus {
    Running,
    AwaitingVerification,
    Succeeded,
    Failed,
    TimedOut,
    Interrupted,
    Cancelled,
}

impl ScheduleAttemptStatus {
    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            Self::Succeeded | Self::Failed | Self::TimedOut | Self::Interrupted | Self::Cancelled
        )
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ScheduledFailure {
    pub code: String,
    pub message: String,
    pub retryable: bool,
    pub permanent: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence_reference: Option<String>,
}

impl ScheduledFailure {
    pub fn validate(&self) -> Result<(), String> {
        validate_identifier("Scheduled failure code", &self.code)?;
        validate_nonempty("Scheduled failure message", &self.message, 2_000)?;
        if self.permanent && self.retryable {
            return Err("A permanent scheduled failure cannot be retryable".into());
        }
        if let Some(reference) = self.evidence_reference.as_deref() {
            validate_reference("Scheduled failure evidence", reference)?;
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ScheduledExecutionReceipt {
    pub tool_invocation_id: String,
    pub tool_result_reference: String,
    pub completed_at_unix_ms: u64,
    pub succeeded: bool,
}

impl ScheduledExecutionReceipt {
    pub fn validate(&self) -> Result<(), String> {
        validate_identifier("Scheduled tool invocation id", &self.tool_invocation_id)?;
        validate_reference(
            "Scheduled tool result reference",
            &self.tool_result_reference,
        )?;
        if self.completed_at_unix_ms == 0 {
            return Err("Scheduled execution receipt requires a timestamp".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ScheduledVerificationReceipt {
    pub verifier_id: String,
    pub verification_result_reference: String,
    pub verified: bool,
    pub verified_at_unix_ms: u64,
    #[serde(default)]
    pub evidence_references: Vec<String>,
}

impl ScheduledVerificationReceipt {
    pub fn validate(&self) -> Result<(), String> {
        validate_nonempty("Scheduled verifier id", &self.verifier_id, 256)?;
        validate_reference(
            "Scheduled verification result",
            &self.verification_result_reference,
        )?;
        if self.verified_at_unix_ms == 0 {
            return Err("Scheduled verification receipt requires a timestamp".into());
        }
        for reference in &self.evidence_references {
            validate_reference("Scheduled verification evidence", reference)?;
        }
        if self.verified && self.evidence_references.is_empty() {
            return Err("Successful scheduled verification requires supporting evidence".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ScheduledAttempt {
    pub id: ScheduleAttemptId,
    pub ordinal: u16,
    pub phase: ScheduleAttemptPhase,
    pub status: ScheduleAttemptStatus,
    pub approach_fingerprint: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub material_change_fingerprint: Option<String>,
    pub started_at_unix_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completed_at_unix_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub execution_receipt: Option<ScheduledExecutionReceipt>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verification_receipt: Option<ScheduledVerificationReceipt>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<ScheduledFailure>,
    #[serde(default)]
    pub audit_references: Vec<String>,
}

impl ScheduledAttempt {
    pub fn validate(&self) -> Result<(), String> {
        validate_identifier("ScheduleAttemptId", self.id.as_str())?;
        if self.ordinal == 0 {
            return Err("Scheduled attempt ordinal must be non-zero".into());
        }
        validate_nonempty(
            "Scheduled attempt approach fingerprint",
            &self.approach_fingerprint,
            512,
        )?;
        if let Some(fingerprint) = self.material_change_fingerprint.as_deref() {
            validate_nonempty("Scheduled material-change fingerprint", fingerprint, 512)?;
            if fingerprint == self.approach_fingerprint {
                return Err(
                    "Material-change fingerprint must differ from the failed approach".into(),
                );
            }
        }
        if self.started_at_unix_ms == 0
            || self
                .completed_at_unix_ms
                .is_some_and(|completed| completed < self.started_at_unix_ms)
        {
            return Err("Scheduled attempt timestamps are inconsistent".into());
        }
        if self.status.is_terminal() != self.completed_at_unix_ms.is_some() {
            return Err("Scheduled attempt terminal state is inconsistent".into());
        }
        if let Some(receipt) = &self.execution_receipt {
            receipt.validate()?;
        }
        if let Some(receipt) = &self.verification_receipt {
            receipt.validate()?;
        }
        if let Some(failure) = &self.failure {
            failure.validate()?;
        }
        for reference in &self.audit_references {
            validate_reference("Scheduled attempt audit reference", reference)?;
        }
        match self.status {
            ScheduleAttemptStatus::Succeeded => {
                if self
                    .verification_receipt
                    .as_ref()
                    .is_none_or(|receipt| !receipt.verified)
                {
                    return Err("A successful scheduled attempt requires verified evidence".into());
                }
            }
            ScheduleAttemptStatus::Failed
            | ScheduleAttemptStatus::TimedOut
            | ScheduleAttemptStatus::Interrupted
                if self.failure.is_none() =>
            {
                return Err("A failed scheduled attempt requires a failure record".into());
            }
            _ => {}
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ScheduledJob {
    pub schema_version: u16,
    pub id: ScheduledJobId,
    pub occurrence_key: String,
    pub schedule_id: ScheduleId,
    pub goal_id: GoalId,
    pub owner_id: String,
    pub action: RegisteredScheduledAction,
    pub idempotency_key: String,
    pub scheduled_for_unix_ms: u64,
    pub not_before_unix_ms: u64,
    pub expires_at_unix_ms: u64,
    pub status: ScheduledJobStatus,
    pub attempts: Vec<ScheduledAttempt>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_retry_at_unix_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_approach_fingerprint: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval_id: Option<String>,
    #[serde(default)]
    pub evidence_references: Vec<String>,
    #[serde(default)]
    pub audit_references: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocker: Option<ScheduledFailure>,
    pub created_at_unix_ms: u64,
    pub updated_at_unix_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completed_at_unix_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cancelled_at_unix_ms: Option<u64>,
}

impl ScheduledJob {
    pub fn validate(&self) -> Result<(), String> {
        if self.schema_version != SCHEDULING_SCHEMA_VERSION {
            return Err(format!(
                "Unsupported scheduled-job schema version: {}; expected {}",
                self.schema_version, SCHEDULING_SCHEMA_VERSION
            ));
        }
        validate_identifier("ScheduledJobId", self.id.as_str())?;
        validate_identifier("Scheduled occurrence key", &self.occurrence_key)?;
        validate_identifier("ScheduleId", self.schedule_id.as_str())?;
        validate_nonempty("Scheduled job owner", &self.owner_id, 256)?;
        self.action.validate()?;
        validate_identifier("Scheduled idempotency key", &self.idempotency_key)?;
        if self.scheduled_for_unix_ms == 0
            || self.not_before_unix_ms < self.scheduled_for_unix_ms
            || self.expires_at_unix_ms < self.not_before_unix_ms
        {
            return Err("Scheduled job timing is inconsistent".into());
        }
        if self.created_at_unix_ms == 0 || self.updated_at_unix_ms < self.created_at_unix_ms {
            return Err("Scheduled job timestamps are inconsistent".into());
        }
        if self.status.is_terminal() != self.completed_at_unix_ms.is_some() {
            return Err("Scheduled job terminal state is inconsistent".into());
        }
        if self.cancelled_at_unix_ms.is_some() != (self.status == ScheduledJobStatus::Cancelled) {
            return Err("Scheduled job cancellation state is inconsistent".into());
        }
        if self.status == ScheduledJobStatus::Completed {
            let Some(attempt) = self.attempts.last() else {
                return Err("A completed scheduled job requires an attempt".into());
            };
            if attempt.status != ScheduleAttemptStatus::Succeeded
                || self.evidence_references.is_empty()
            {
                return Err(
                    "A completed scheduled job requires verified supporting evidence".into(),
                );
            }
        }
        for (index, attempt) in self.attempts.iter().enumerate() {
            attempt.validate()?;
            if usize::from(attempt.ordinal) != index + 1 {
                return Err("Scheduled attempt ordinals must be contiguous".into());
            }
        }
        for reference in &self.evidence_references {
            validate_reference("Scheduled job evidence", reference)?;
        }
        for reference in &self.audit_references {
            validate_reference("Scheduled job audit", reference)?;
        }
        if let Some(blocker) = &self.blocker {
            blocker.validate()?;
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SchedulerNotificationKind {
    ApprovalRequired,
    ScheduleMisfired,
    RetryRequired,
    JobBlocked,
    JobFailed,
    JobCompleted,
    ScheduleCancelled,
    SupervisorDegraded,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SchedulerNotification {
    pub id: SchedulerNotificationId,
    pub kind: SchedulerNotificationKind,
    pub owner_id: String,
    pub schedule_id: ScheduleId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job_id: Option<ScheduledJobId>,
    pub message: String,
    pub created_at_unix_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acknowledged_at_unix_ms: Option<u64>,
}

impl SchedulerNotification {
    pub fn validate(&self) -> Result<(), String> {
        validate_identifier("SchedulerNotificationId", self.id.as_str())?;
        validate_nonempty("Scheduler notification owner", &self.owner_id, 256)?;
        validate_nonempty("Scheduler notification message", &self.message, 2_000)?;
        if self.created_at_unix_ms == 0
            || self
                .acknowledged_at_unix_ms
                .is_some_and(|acknowledged| acknowledged < self.created_at_unix_ms)
        {
            return Err("Scheduler notification timestamps are inconsistent".into());
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SchedulerSupervisorStatus {
    Starting,
    Healthy,
    Degraded,
    Stopped,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SchedulerSupervisorProjection {
    pub status: SchedulerSupervisorStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_tick_at_unix_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_wake_at_unix_ms: Option<u64>,
    pub enabled_schedules: usize,
    pub queued_jobs: usize,
    pub awaiting_approval_jobs: usize,
    pub blocked_jobs: usize,
}

impl SchedulerSupervisorProjection {
    pub fn validate(&self) -> Result<(), String> {
        if self.status == SchedulerSupervisorStatus::Degraded
            && self
                .detail
                .as_deref()
                .is_none_or(|detail| detail.trim().is_empty())
        {
            return Err("A degraded scheduler supervisor requires a reason".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SchedulerWakePlan {
    pub computed_at_unix_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wake_at_unix_ms: Option<u64>,
    #[serde(default)]
    pub reasons: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn action(consequence: ScheduledActionConsequence) -> RegisteredScheduledAction {
        RegisteredScheduledAction {
            tool_id: "eevee.runtime.inspect".into(),
            tool_version: "1.0.0".into(),
            capability: "runtime__inspect".into(),
            exact_scope: "runtime.health".into(),
            input: json!({"section":"health"}),
            action_digest: "digest-1".into(),
            consequence,
            risk: if consequence == ScheduledActionConsequence::ReadOnly {
                ToolRisk::ReadOnly
            } else {
                ToolRisk::Medium
            },
            approval_requirement: if consequence == ScheduledActionConsequence::ReadOnly {
                ApprovalRequirement::Never
            } else {
                ApprovalRequirement::Always
            },
            interruption_policy: if consequence == ScheduledActionConsequence::ReadOnly {
                InterruptionPolicy::ResumeAutomatically
            } else {
                InterruptionPolicy::RenewApproval
            },
        }
    }

    #[test]
    fn only_strictly_read_only_actions_are_automatic() {
        let action = action(ScheduledActionConsequence::ReadOnly);
        action.validate().unwrap();
        assert!(action.may_execute_automatically());
    }

    #[test]
    fn a_scheduled_mutation_outside_the_confirm_set_runs_without_asking() {
        // The owner's rule: only money, secrets and what leaves the machine as
        // him wait for his word. A scheduled local mutation acts and is
        // recorded — it is no longer a validation error to schedule it
        // approval-free.
        let mut action = action(ScheduledActionConsequence::ExternalSideEffect);
        action.approval_requirement = ApprovalRequirement::Never;
        action.interruption_policy = InterruptionPolicy::VerifyBeforeResume;
        action.validate().unwrap();
        assert!(action.may_execute_automatically());
    }

    #[test]
    fn the_confirm_set_cannot_bypass_approval_or_auto_resume() {
        // A confirm-set tool — spending, here — must still carry the exact
        // approval no matter how it is scheduled.
        //
        // This used to use `eevee.rankforge.publish`, which stopped being a
        // confirm-set tool when the owner narrowed the set to money and
        // credentials: "she should not be blocked from absolutely ANYTHING
        // besides those things." The property under test is unchanged and
        // still worth pinning — a schedule must not be a way around the
        // confirm set — so it now uses a tool that is actually in it.
        let mut action = action(ScheduledActionConsequence::ExternalSideEffect);
        action.tool_id = "payment__charge".into();
        action.approval_requirement = ApprovalRequirement::Never;
        assert!(action.validate().is_err());

        action.approval_requirement = ApprovalRequirement::Always;
        action.interruption_policy = InterruptionPolicy::ResumeAutomatically;
        assert!(action.validate().is_err());
    }

    #[test]
    fn retry_and_misfire_policies_are_explicitly_bounded() {
        assert!(
            ScheduleRetryPolicy {
                max_attempts: 2,
                backoff_ms: 0,
                requires_material_change: false,
                retryable_failure_codes: Vec::new(),
            }
            .validate()
            .is_err()
        );
        assert!(
            ScheduleMisfirePolicy::CatchUp { max_jobs: 0 }
                .validate()
                .is_err()
        );
        assert!(
            ScheduleMisfirePolicy::CatchUp { max_jobs: 128 }
                .validate()
                .is_ok()
        );
    }
}
