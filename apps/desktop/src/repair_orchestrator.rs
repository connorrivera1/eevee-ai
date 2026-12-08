//! Durable, fail-closed orchestration for host-observed self-repair.
//!
//! A repair is not complete when a deputy says that a patch is ready. The
//! host records the original failure evidence, selects a lane that does not
//! depend on the failed subsystem, and advances the record through verified
//! patch and verified deployment as separate states. Records are private,
//! bounded, atomically replaced sidecars so a restart cannot turn an in-flight
//! repair into an invented success.

use eevee_actions::{
    FailureCategory, IdempotencyBehavior, InterruptionPolicy, ToolInvocation,
    ToolInvocationOutcome, ToolInvocationReceipt,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const SCHEMA_VERSION: u8 = 1;
const FILE_PREFIX: &str = "repair-";
const FILE_SUFFIX: &str = ".json";
const MAX_RECORD_BYTES: u64 = 4 * 1024 * 1024;
const MAX_IDENTIFIER_BYTES: usize = 200;
const MAX_TOOL_ID_BYTES: usize = 512;
const MAX_FAILURE_CODE_BYTES: usize = 256;
const MAX_FAILURE_MESSAGE_BYTES: usize = 16 * 1024;
const MAX_RECEIPT_ID_BYTES: usize = 2 * 1024;
static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum RepairLane {
    /// The ordinary Hermes/deputy lane. It is valid only when that lane is not
    /// the thing that failed.
    Worker,
    /// A fresh host-owned runtime instance which does not depend on the live
    /// agent task registry. Exact wrapper failures remain blocked because that
    /// executable cannot verify its own repair.
    IndependentBootstrap,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum RepairBlocker {
    Credentials,
    Permission,
    SigningIdentity,
    PolicyOrApproval,
    InvalidInput,
    RequestCancelled,
    UnsafeOriginalReplay,
    IndependentBootstrapUnavailable,
    DeploymentVerificationUnavailable,
}

impl RepairBlocker {
    pub(crate) fn requires_owner(self) -> bool {
        matches!(
            self,
            Self::Credentials
                | Self::Permission
                | Self::SigningIdentity
                | Self::PolicyOrApproval
                | Self::InvalidInput
                | Self::RequestCancelled
        )
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum FailureDisposition {
    Repairable,
    Blocked { blocker: RepairBlocker },
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RepairFailureEvidence {
    pub category: Option<FailureCategory>,
    pub code: String,
    pub message: String,
    pub retryable: bool,
    pub disposition: FailureDisposition,
}

impl RepairFailureEvidence {
    pub(crate) fn system(
        code: impl Into<String>,
        message: impl Into<String>,
        retryable: bool,
        disposition: FailureDisposition,
    ) -> Result<Self, String> {
        let evidence = Self {
            category: None,
            code: code.into(),
            message: message.into(),
            retryable,
            disposition,
        };
        evidence.validate()?;
        Ok(evidence)
    }

    fn from_receipt(receipt: &ToolInvocationReceipt) -> Result<Self, String> {
        // Outcome is authoritative. Providers sometimes attach the underlying
        // transport failure to a receipt that the owner cancelled; accepting
        // that category would turn a cancellation into an automatic repair and
        // eventual replay.
        let evidence = if receipt.outcome == ToolInvocationOutcome::Cancelled {
            Self {
                category: Some(FailureCategory::Cancelled),
                code: receipt
                    .failure
                    .as_ref()
                    .map(|failure| failure.code.clone())
                    .unwrap_or_else(|| "tool_cancelled".into()),
                message: receipt
                    .failure
                    .as_ref()
                    .map(|failure| failure.message.clone())
                    .unwrap_or_else(|| "the tool invocation was cancelled".into()),
                retryable: false,
                disposition: FailureDisposition::Blocked {
                    blocker: RepairBlocker::RequestCancelled,
                },
            }
        } else if let Some(failure) = &receipt.failure {
            Self {
                category: Some(failure.category.clone()),
                code: failure.code.clone(),
                message: failure.message.clone(),
                retryable: failure.retryable,
                disposition: disposition_for_failure(&failure.category, &failure.code),
            }
        } else {
            Self {
                category: match receipt.outcome {
                    ToolInvocationOutcome::Cancelled => Some(FailureCategory::Cancelled),
                    ToolInvocationOutcome::TimedOut => Some(FailureCategory::Timeout),
                    _ => None,
                },
                code: format!("tool_{:?}", receipt.outcome).to_ascii_lowercase(),
                message: format!(
                    "the tool ended with outcome {:?} without structured failure detail",
                    receipt.outcome
                ),
                retryable: false,
                disposition: match receipt.outcome {
                    ToolInvocationOutcome::Cancelled => FailureDisposition::Blocked {
                        blocker: RepairBlocker::RequestCancelled,
                    },
                    _ => FailureDisposition::Repairable,
                },
            }
        };
        evidence.validate()?;
        Ok(evidence)
    }

    fn validate(&self) -> Result<(), String> {
        validate_bounded_text("repair failure code", &self.code, MAX_FAILURE_CODE_BYTES)?;
        validate_bounded_text(
            "repair failure message",
            &self.message,
            MAX_FAILURE_MESSAGE_BYTES,
        )
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum OriginalInvocationRetryDisposition {
    /// There was no complete invocation to replay (for example, a provider
    /// bootstrap failed before the tool invocation existed).
    NotApplicable,
    /// Both the tool's idempotency and interruption contracts explicitly
    /// permit automatic replay after the repair is deployed.
    AutomaticAfterRepair,
    /// Check the provider/runtime receipt before deciding whether to replay.
    VerifyBeforeReplay,
    /// A fresh approval must be bound to the exact preserved action.
    RenewApproval,
    /// The original action must never be replayed automatically.
    NeverReplay,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RepairTrigger {
    pub tool_id: String,
    /// Exact arguments passed to the conversational tool boundary. They are
    /// retained even when invocation construction failed before a receipt
    /// existed.
    pub arguments: Value,
    pub invocation: Option<ToolInvocation>,
    pub receipt: Option<ToolInvocationReceipt>,
    pub idempotency: Option<IdempotencyBehavior>,
    pub interruption_policy: Option<InterruptionPolicy>,
    pub original_retry: OriginalInvocationRetryDisposition,
    pub failure: RepairFailureEvidence,
}

impl RepairTrigger {
    /// Preserve the complete invocation and receipt without translating them
    /// into a string first.
    pub(crate) fn from_failed_invocation(
        invocation: ToolInvocation,
        receipt: ToolInvocationReceipt,
    ) -> Result<Self, String> {
        invocation.validate()?;
        receipt.validate()?;
        if receipt.outcome == ToolInvocationOutcome::Succeeded {
            return Err("a successful tool receipt cannot trigger repair".into());
        }
        if receipt.invocation_id != invocation.invocation_id {
            return Err("repair invocation and receipt ids do not match".into());
        }
        let failure = RepairFailureEvidence::from_receipt(&receipt)?;
        let trigger = Self {
            tool_id: invocation.action.tool_id.clone(),
            arguments: invocation.action.arguments.clone(),
            idempotency: Some(invocation.action.idempotency),
            interruption_policy: Some(invocation.action.interruption_policy),
            original_retry: original_retry_disposition(
                invocation.action.idempotency,
                invocation.action.interruption_policy,
            ),
            invocation: Some(invocation),
            receipt: Some(receipt),
            failure,
        };
        trigger.validate()?;
        Ok(trigger)
    }

    /// Preserve a failure that occurred before invocation construction or in a
    /// host subsystem which has no tool invocation at all.
    pub(crate) fn from_system_failure(
        tool_id: impl Into<String>,
        arguments: Value,
        failure: RepairFailureEvidence,
    ) -> Result<Self, String> {
        let trigger = Self {
            tool_id: tool_id.into(),
            arguments,
            invocation: None,
            receipt: None,
            idempotency: None,
            interruption_policy: None,
            original_retry: OriginalInvocationRetryDisposition::NotApplicable,
            failure,
        };
        trigger.validate()?;
        Ok(trigger)
    }

    fn validate(&self) -> Result<(), String> {
        validate_tool_id(&self.tool_id)?;
        self.failure.validate()?;
        if self.invocation.is_some() != self.receipt.is_some() {
            return Err(
                "a repair trigger must preserve its invocation and receipt together".into(),
            );
        }
        if let Some(invocation) = &self.invocation {
            invocation.validate()?;
            if invocation.action.tool_id != self.tool_id {
                return Err("repair trigger tool id does not match its invocation".into());
            }
            if invocation.action.arguments != self.arguments {
                return Err("repair trigger arguments do not match its invocation".into());
            }
            if self.idempotency != Some(invocation.action.idempotency)
                || self.interruption_policy != Some(invocation.action.interruption_policy)
            {
                return Err("repair trigger retry contracts do not match its invocation".into());
            }
            let expected = original_retry_disposition(
                invocation.action.idempotency,
                invocation.action.interruption_policy,
            );
            if self.original_retry != expected {
                return Err("repair trigger original-action retry disposition is unsafe".into());
            }
        } else if self.idempotency.is_some()
            || self.interruption_policy.is_some()
            || self.original_retry != OriginalInvocationRetryDisposition::NotApplicable
        {
            return Err("a trigger without an invocation cannot claim a replay contract".into());
        }

        if let Some(receipt) = &self.receipt {
            receipt.validate()?;
            if receipt.outcome == ToolInvocationOutcome::Succeeded {
                return Err("a successful tool receipt cannot trigger repair".into());
            }
            if let Some(invocation) = &self.invocation
                && receipt.invocation_id != invocation.invocation_id
            {
                return Err("repair invocation and receipt ids do not match".into());
            }
            let expected_failure = RepairFailureEvidence::from_receipt(receipt)?;
            if self.failure != expected_failure {
                return Err("repair failure evidence does not match its receipt".into());
            }
        }

        // This is deliberately checked even though constructors derive it. A
        // sidecar is untrusted persisted input after restart.
        if (matches!(self.idempotency, Some(IdempotencyBehavior::None))
            || matches!(
                self.interruption_policy,
                Some(InterruptionPolicy::NeverResume)
            ))
            && self.original_retry != OriginalInvocationRetryDisposition::NeverReplay
        {
            return Err(
                "non-idempotent or never-resume actions cannot be replayed automatically".into(),
            );
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum OriginalInvocationReplayState {
    /// An older resolved record, a system failure, or an action whose contract
    /// never allowed automatic replay.
    #[default]
    NotApplicable,
    /// The exact preserved invocation is safe to execute after deployment.
    Pending,
    Succeeded {
        invocation_id: String,
        output_sha256: String,
        replayed_at_unix_ms: u64,
    },
    Failed {
        invocation_id: String,
        failure_code: String,
        failure_message: String,
        failed_at_unix_ms: u64,
    },
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum RepairState {
    Ready {
        lane: RepairLane,
    },
    Running {
        lane: RepairLane,
        attempt: u8,
        /// Exact durable deputy ledger id. A repair cannot be "running"
        /// before a real worker exists, and completion must settle this same
        /// job rather than whichever worker happens to finish next.
        job_id: String,
        started_at_unix_ms: u64,
    },
    RetryWaiting {
        lane: RepairLane,
        attempt: u8,
        /// None only when deputy dispatch itself failed and no job existed.
        job_id: Option<String>,
        failed_at_unix_ms: u64,
        retry_not_before_unix_ms: u64,
        failure_code: String,
        failure_message: String,
    },
    /// Source changes passed the reconciler's fixed verification command. This
    /// is intentionally nonterminal: the installed application may still be
    /// the old executable.
    PatchVerified {
        lane: RepairLane,
        attempt: u8,
        job_id: String,
        expected_head: String,
        verification_receipt_id: String,
        verified_at_unix_ms: u64,
    },
    /// The exact verified head was deployed and an installed-artifact receipt
    /// was validated by the host.
    Resolved {
        lane: RepairLane,
        attempt: u8,
        job_id: String,
        expected_head: String,
        deployment_receipt_id: String,
        resolved_at_unix_ms: u64,
        #[serde(default)]
        original_replay: OriginalInvocationReplayState,
    },
    Blocked {
        blocker: RepairBlocker,
        /// Exact deputy whose completion caused the blocker, or None when the
        /// trigger itself was blocked before any repair job existed.
        job_id: Option<String>,
        failure_code: String,
        failure_message: String,
        blocked_at_unix_ms: u64,
    },
    Exhausted {
        lane: RepairLane,
        attempts: u8,
        /// None only when the final failure happened before deputy creation.
        job_id: Option<String>,
        failure_code: String,
        failure_message: String,
        exhausted_at_unix_ms: u64,
    },
}

impl RepairState {
    pub(crate) fn is_terminal(&self) -> bool {
        matches!(
            self,
            Self::Resolved { .. } | Self::Blocked { .. } | Self::Exhausted { .. }
        )
    }

    fn lane(&self) -> Option<RepairLane> {
        match self {
            Self::Ready { lane }
            | Self::Running { lane, .. }
            | Self::RetryWaiting { lane, .. }
            | Self::PatchVerified { lane, .. }
            | Self::Resolved { lane, .. }
            | Self::Exhausted { lane, .. } => Some(*lane),
            Self::Blocked { .. } => None,
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RepairRecord {
    pub schema_version: u8,
    pub repair_id: String,
    pub observed_at_unix_ms: u64,
    pub updated_at_unix_ms: u64,
    pub generation: u32,
    pub trigger: RepairTrigger,
    pub state: RepairState,
}

impl RepairRecord {
    pub(crate) fn observe(
        repair_id: impl Into<String>,
        trigger: RepairTrigger,
        observed_at_unix_ms: u64,
    ) -> Result<Self, String> {
        let state = match trigger.failure.disposition {
            FailureDisposition::Repairable => RepairState::Ready {
                lane: lane_for_tool(&trigger.tool_id),
            },
            FailureDisposition::Blocked { blocker } => RepairState::Blocked {
                blocker,
                job_id: None,
                failure_code: trigger.failure.code.clone(),
                failure_message: trigger.failure.message.clone(),
                blocked_at_unix_ms: observed_at_unix_ms,
            },
        };
        let record = Self {
            schema_version: SCHEMA_VERSION,
            repair_id: repair_id.into(),
            observed_at_unix_ms,
            updated_at_unix_ms: observed_at_unix_ms,
            generation: 0,
            trigger,
            state,
        };
        record.validate()?;
        Ok(record)
    }

    fn validate(&self) -> Result<(), String> {
        if self.schema_version != SCHEMA_VERSION {
            return Err(format!(
                "unsupported repair schema version {}",
                self.schema_version
            ));
        }
        validate_identifier("repair id", &self.repair_id)?;
        if self.updated_at_unix_ms < self.observed_at_unix_ms {
            return Err("repair update predates its observation".into());
        }
        self.trigger.validate()?;

        if let FailureDisposition::Blocked { blocker } = self.trigger.failure.disposition {
            match self.state {
                RepairState::Blocked {
                    blocker: state_blocker,
                    ..
                } if state_blocker == blocker => {}
                _ => {
                    return Err(
                        "an owner- or policy-blocked trigger cannot enter a repair lane".into(),
                    );
                }
            }
        }

        if let Some(lane) = self.state.lane() {
            let required = lane_for_tool(&self.trigger.tool_id);
            if lane != required {
                return Err(format!(
                    "repair lane {lane:?} is unsafe for tool {:?}; {required:?} is required",
                    self.trigger.tool_id
                ));
            }
        }
        validate_state(&self.state, &self.trigger, self.updated_at_unix_ms)
    }

    fn apply(
        &self,
        event: RepairEvent,
        now_unix_ms: u64,
        policy: RepairRetryPolicy,
    ) -> Result<Self, String> {
        self.validate()?;
        policy.validate()?;
        if now_unix_ms < self.updated_at_unix_ms {
            return Err("repair transition predates the current record".into());
        }
        let verified_late_patch = matches!(
            (&self.state, &event),
            (
                RepairState::Exhausted {
                    job_id: Some(failed_job_id),
                    failure_code,
                    ..
                },
                RepairEvent::PatchVerified { job_id, .. }
            ) if failed_job_id == job_id && failure_code == "repair_patch_unverified"
        );
        let pending_original_replay = matches!(
            (&self.state, &event),
            (
                RepairState::Resolved {
                    original_replay: OriginalInvocationReplayState::Pending,
                    ..
                },
                RepairEvent::OriginalReplaySucceeded { .. }
                    | RepairEvent::OriginalReplayFailed { .. }
            )
        );
        if self.state.is_terminal() && !verified_late_patch && !pending_original_replay {
            return Err("terminal repair records cannot transition".into());
        }

        let next_state = match (&self.state, event) {
            (RepairState::Ready { lane }, RepairEvent::StartAttempt { job_id }) => {
                validate_identifier("repair deputy job id", &job_id)?;
                RepairState::Running {
                    lane: *lane,
                    attempt: 1,
                    job_id,
                    started_at_unix_ms: now_unix_ms,
                }
            }
            (
                RepairState::RetryWaiting { lane, attempt, .. },
                RepairEvent::StartAttempt { job_id },
            ) => {
                validate_identifier("repair deputy job id", &job_id)?;
                match decide(self, now_unix_ms, policy)? {
                    RepairDecision::StartAttempt {
                        lane: decision_lane,
                        attempt: decision_attempt,
                    } if decision_lane == *lane
                        && decision_attempt == attempt.saturating_add(1) =>
                    {
                        RepairState::Running {
                            lane: *lane,
                            attempt: decision_attempt,
                            job_id,
                            started_at_unix_ms: now_unix_ms,
                        }
                    }
                    RepairDecision::WaitUntil { retry_at_unix_ms } => {
                        return Err(format!("repair retry is held until {retry_at_unix_ms}"));
                    }
                    RepairDecision::Exhausted { .. } => {
                        return Err("repair retry policy is exhausted".into());
                    }
                    _ => return Err("repair is not ready for another attempt".into()),
                }
            }
            (
                RepairState::Ready { lane },
                RepairEvent::DispatchFailed {
                    failure_code,
                    failure_message,
                },
            ) => failed_attempt_state(
                *lane,
                1,
                None,
                AttemptFailure {
                    code: failure_code,
                    message: failure_message,
                },
                self.observed_at_unix_ms,
                now_unix_ms,
                policy,
            )?,
            (
                RepairState::RetryWaiting { lane, attempt, .. },
                RepairEvent::DispatchFailed {
                    failure_code,
                    failure_message,
                },
            ) => {
                let next_attempt = match decide(self, now_unix_ms, policy)? {
                    RepairDecision::StartAttempt {
                        lane: decision_lane,
                        attempt: decision_attempt,
                    } if decision_lane == *lane
                        && decision_attempt == attempt.saturating_add(1) =>
                    {
                        decision_attempt
                    }
                    RepairDecision::WaitUntil { retry_at_unix_ms } => {
                        return Err(format!("repair retry is held until {retry_at_unix_ms}"));
                    }
                    RepairDecision::Exhausted { .. } => {
                        return Err("repair retry policy is exhausted".into());
                    }
                    _ => return Err("repair is not ready for another dispatch".into()),
                };
                failed_attempt_state(
                    *lane,
                    next_attempt,
                    None,
                    AttemptFailure {
                        code: failure_code,
                        message: failure_message,
                    },
                    self.observed_at_unix_ms,
                    now_unix_ms,
                    policy,
                )?
            }
            (
                RepairState::Running {
                    lane,
                    attempt,
                    job_id: running_job_id,
                    ..
                },
                RepairEvent::AttemptFailed {
                    job_id,
                    failure_code,
                    failure_message,
                },
            ) => {
                if job_id != *running_job_id {
                    return Err(
                        "repair completion job id does not match the running attempt".into(),
                    );
                }
                failed_attempt_state(
                    *lane,
                    *attempt,
                    Some(job_id),
                    AttemptFailure {
                        code: failure_code,
                        message: failure_message,
                    },
                    self.observed_at_unix_ms,
                    now_unix_ms,
                    policy,
                )?
            }
            (
                RepairState::Running {
                    lane,
                    attempt,
                    job_id: running_job_id,
                    ..
                },
                RepairEvent::PatchVerified {
                    job_id,
                    expected_head,
                    verification_receipt_id,
                },
            ) => {
                if job_id != *running_job_id {
                    return Err(
                        "repair verification job id does not match the running attempt".into(),
                    );
                }
                validate_git_head(&expected_head)?;
                validate_bounded_text(
                    "verification receipt id",
                    &verification_receipt_id,
                    MAX_RECEIPT_ID_BYTES,
                )?;
                RepairState::PatchVerified {
                    lane: *lane,
                    attempt: *attempt,
                    job_id,
                    expected_head,
                    verification_receipt_id,
                    verified_at_unix_ms: now_unix_ms,
                }
            }
            (
                RepairState::RetryWaiting {
                    lane,
                    attempt,
                    job_id: Some(failed_job_id),
                    failure_code,
                    ..
                },
                RepairEvent::PatchVerified {
                    job_id,
                    expected_head,
                    verification_receipt_id,
                },
            ) if failed_job_id == &job_id && failure_code == "repair_patch_unverified" => {
                patch_verified_state(
                    *lane,
                    *attempt,
                    job_id,
                    expected_head,
                    verification_receipt_id,
                    now_unix_ms,
                )?
            }
            (
                RepairState::Exhausted {
                    lane,
                    attempts,
                    job_id: Some(failed_job_id),
                    failure_code,
                    ..
                },
                RepairEvent::PatchVerified {
                    job_id,
                    expected_head,
                    verification_receipt_id,
                },
            ) if failed_job_id == &job_id && failure_code == "repair_patch_unverified" => {
                patch_verified_state(
                    *lane,
                    *attempts,
                    job_id,
                    expected_head,
                    verification_receipt_id,
                    now_unix_ms,
                )?
            }
            (
                RepairState::PatchVerified {
                    lane,
                    attempt,
                    job_id,
                    expected_head,
                    ..
                },
                RepairEvent::DeploymentVerified {
                    expected_head: deployed_head,
                    deployment_receipt_id,
                },
            ) => {
                if deployed_head != *expected_head {
                    return Err(
                        "deployment receipt head does not match the verified repair head".into(),
                    );
                }
                validate_bounded_text(
                    "deployment receipt id",
                    &deployment_receipt_id,
                    MAX_RECEIPT_ID_BYTES,
                )?;
                RepairState::Resolved {
                    lane: *lane,
                    attempt: *attempt,
                    job_id: job_id.clone(),
                    expected_head: expected_head.clone(),
                    deployment_receipt_id,
                    resolved_at_unix_ms: now_unix_ms,
                    original_replay: if self.trigger.original_retry
                        == OriginalInvocationRetryDisposition::AutomaticAfterRepair
                    {
                        OriginalInvocationReplayState::Pending
                    } else {
                        OriginalInvocationReplayState::NotApplicable
                    },
                }
            }
            (
                RepairState::Resolved {
                    lane,
                    attempt,
                    job_id,
                    expected_head,
                    deployment_receipt_id,
                    resolved_at_unix_ms,
                    original_replay: OriginalInvocationReplayState::Pending,
                },
                RepairEvent::OriginalReplaySucceeded {
                    invocation_id,
                    output_sha256,
                },
            ) => {
                validate_original_replay_invocation(&self.trigger, &invocation_id)?;
                validate_sha256(&output_sha256)?;
                RepairState::Resolved {
                    lane: *lane,
                    attempt: *attempt,
                    job_id: job_id.clone(),
                    expected_head: expected_head.clone(),
                    deployment_receipt_id: deployment_receipt_id.clone(),
                    resolved_at_unix_ms: *resolved_at_unix_ms,
                    original_replay: OriginalInvocationReplayState::Succeeded {
                        invocation_id,
                        output_sha256,
                        replayed_at_unix_ms: now_unix_ms,
                    },
                }
            }
            (
                RepairState::Resolved {
                    lane,
                    attempt,
                    job_id,
                    expected_head,
                    deployment_receipt_id,
                    resolved_at_unix_ms,
                    original_replay: OriginalInvocationReplayState::Pending,
                },
                RepairEvent::OriginalReplayFailed {
                    invocation_id,
                    failure_code,
                    failure_message,
                },
            ) => {
                validate_original_replay_invocation(&self.trigger, &invocation_id)?;
                validate_bounded_text(
                    "original replay failure code",
                    &failure_code,
                    MAX_FAILURE_CODE_BYTES,
                )?;
                validate_bounded_text(
                    "original replay failure message",
                    &failure_message,
                    MAX_FAILURE_MESSAGE_BYTES,
                )?;
                RepairState::Resolved {
                    lane: *lane,
                    attempt: *attempt,
                    job_id: job_id.clone(),
                    expected_head: expected_head.clone(),
                    deployment_receipt_id: deployment_receipt_id.clone(),
                    resolved_at_unix_ms: *resolved_at_unix_ms,
                    original_replay: OriginalInvocationReplayState::Failed {
                        invocation_id,
                        failure_code,
                        failure_message,
                        failed_at_unix_ms: now_unix_ms,
                    },
                }
            }
            (
                _,
                RepairEvent::Block {
                    blocker,
                    job_id,
                    failure_code,
                    failure_message,
                },
            ) => {
                match (&self.state, job_id.as_deref()) {
                    (
                        RepairState::Running {
                            job_id: running_job_id,
                            ..
                        },
                        Some(completed_job_id),
                    ) if running_job_id == completed_job_id => {}
                    (RepairState::Running { .. }, _) => {
                        return Err(
                            "repair blocker job id does not match the running attempt".into()
                        );
                    }
                    (
                        RepairState::PatchVerified {
                            job_id: verified_job_id,
                            ..
                        },
                        Some(completed_job_id),
                    ) if verified_job_id == completed_job_id => {}
                    (RepairState::PatchVerified { .. }, _) => {
                        return Err(
                            "repair blocker job id does not match the verified patch".into()
                        );
                    }
                    (_, Some(_)) => {
                        return Err("a non-running repair cannot claim a blocker deputy".into());
                    }
                    (_, None) => {}
                }
                validate_bounded_text(
                    "repair blocker code",
                    &failure_code,
                    MAX_FAILURE_CODE_BYTES,
                )?;
                validate_bounded_text(
                    "repair blocker message",
                    &failure_message,
                    MAX_FAILURE_MESSAGE_BYTES,
                )?;
                RepairState::Blocked {
                    blocker,
                    job_id,
                    failure_code,
                    failure_message,
                    blocked_at_unix_ms: now_unix_ms,
                }
            }
            _ => return Err("repair event is invalid for the current state".into()),
        };

        let mut next = self.clone();
        next.updated_at_unix_ms = now_unix_ms;
        next.generation = self
            .generation
            .checked_add(1)
            .ok_or_else(|| "repair generation overflowed".to_string())?;
        next.state = next_state;
        next.validate()?;
        Ok(next)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum RepairEvent {
    StartAttempt {
        job_id: String,
    },
    /// The host could not create a deputy, so there is no Running state or job
    /// id to invent. It still consumes one bounded attempt.
    DispatchFailed {
        failure_code: String,
        failure_message: String,
    },
    AttemptFailed {
        job_id: String,
        failure_code: String,
        failure_message: String,
    },
    PatchVerified {
        job_id: String,
        expected_head: String,
        verification_receipt_id: String,
    },
    DeploymentVerified {
        expected_head: String,
        deployment_receipt_id: String,
    },
    OriginalReplaySucceeded {
        invocation_id: String,
        output_sha256: String,
    },
    OriginalReplayFailed {
        invocation_id: String,
        failure_code: String,
        failure_message: String,
    },
    Block {
        blocker: RepairBlocker,
        job_id: Option<String>,
        failure_code: String,
        failure_message: String,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct RepairRetryPolicy {
    pub window_ms: u64,
    pub backoff_ms: u64,
    pub max_attempts: u8,
}

impl RepairRetryPolicy {
    pub(crate) const fn standard() -> Self {
        Self {
            window_ms: 2 * 60 * 60_000,
            backoff_ms: 60_000,
            max_attempts: 3,
        }
    }

    fn validate(self) -> Result<(), String> {
        if self.window_ms == 0 || self.max_attempts == 0 {
            return Err("repair retry policy needs a window and at least one attempt".into());
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum RepairDecision {
    StartAttempt { lane: RepairLane, attempt: u8 },
    Running { lane: RepairLane, attempt: u8 },
    WaitUntil { retry_at_unix_ms: u64 },
    AwaitVerifiedDeployment,
    Resolved,
    Blocked { blocker: RepairBlocker },
    Exhausted { attempts: u8 },
}

/// Pure retry decision. It never mutates the record and therefore can be used
/// by startup replay and the live dispatcher without creating two policies.
pub(crate) fn decide(
    record: &RepairRecord,
    now_unix_ms: u64,
    policy: RepairRetryPolicy,
) -> Result<RepairDecision, String> {
    record.validate()?;
    policy.validate()?;
    Ok(match &record.state {
        RepairState::Ready { lane } => RepairDecision::StartAttempt {
            lane: *lane,
            attempt: 1,
        },
        RepairState::Running { lane, attempt, .. } => RepairDecision::Running {
            lane: *lane,
            attempt: *attempt,
        },
        RepairState::RetryWaiting {
            lane,
            attempt,
            retry_not_before_unix_ms,
            ..
        } => {
            if *attempt >= policy.max_attempts
                || now_unix_ms.saturating_sub(record.observed_at_unix_ms) >= policy.window_ms
            {
                RepairDecision::Exhausted { attempts: *attempt }
            } else if now_unix_ms < *retry_not_before_unix_ms {
                RepairDecision::WaitUntil {
                    retry_at_unix_ms: *retry_not_before_unix_ms,
                }
            } else {
                RepairDecision::StartAttempt {
                    lane: *lane,
                    attempt: attempt.saturating_add(1),
                }
            }
        }
        RepairState::PatchVerified { .. } => RepairDecision::AwaitVerifiedDeployment,
        RepairState::Resolved { .. } => RepairDecision::Resolved,
        RepairState::Blocked { blocker, .. } => RepairDecision::Blocked { blocker: *blocker },
        RepairState::Exhausted { attempts, .. } => RepairDecision::Exhausted {
            attempts: *attempts,
        },
    })
}

/// A worker-lane failure is routed to a bootstrap which cannot invoke that
/// same worker. Wrapper segments are treated conservatively because a wrapper
/// failure under any namespace can prevent Hermes from starting at all.
pub(crate) fn tool_targets_worker_wrapper(tool_id: &str) -> bool {
    tool_id
        .split(['.', ':', '/'])
        .any(|segment| segment == "wrapper" || segment.ends_with("_wrapper"))
}

pub(crate) fn lane_for_tool(tool_id: &str) -> RepairLane {
    let is_worker_namespace = matches!(
        tool_id,
        "system:provider.hermes"
            | "eevee.hermes"
            | "eevee.agent"
            | "eevee.worker"
            | "system:agent"
            | "system:worker"
    ) || tool_id.starts_with("eevee.hermes.")
        || tool_id.starts_with("eevee.agent.")
        || tool_id.starts_with("eevee.worker.")
        || tool_id.starts_with("system:agent.")
        || tool_id.starts_with("system:worker.");
    if is_worker_namespace || tool_targets_worker_wrapper(tool_id) {
        RepairLane::IndependentBootstrap
    } else {
        RepairLane::Worker
    }
}

pub(crate) fn repair_directory(data_dir: &Path) -> PathBuf {
    data_dir.join("repairs").join("pending")
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct StagedRepair {
    pub path: PathBuf,
    pub record: RepairRecord,
}

#[derive(Debug, Default)]
pub(crate) struct RepairScan {
    pub valid: Vec<StagedRepair>,
    pub malformed: Vec<(PathBuf, String)>,
}

/// Create the first durable generation. Repeating the exact create is
/// idempotent; conflicting evidence under the same repair id is rejected.
pub(crate) fn create(directory: &Path, record: &RepairRecord) -> Result<PathBuf, String> {
    record.validate()?;
    if record.generation != 0 {
        return Err("a new repair sidecar must start at generation zero".into());
    }
    prepare_directory(directory)?;
    let path = record_path(directory, &record.repair_id)?;
    let _lock = RecordLock::acquire(directory, &record.repair_id)?;
    if path.exists() {
        let existing = load_path(&path)?;
        return if existing == *record {
            Ok(path)
        } else {
            Err("different repair evidence already exists under this repair id".into())
        };
    }
    write_atomic(directory, &path, record, false)?;
    Ok(path)
}

pub(crate) fn load_for_id(
    directory: &Path,
    repair_id: &str,
) -> Result<Option<StagedRepair>, String> {
    let path = record_path(directory, repair_id)?;
    if !path.exists() {
        return Ok(None);
    }
    let record = load_path(&path)?;
    if record.repair_id != repair_id {
        return Err("repair filename and record id do not match".into());
    }
    Ok(Some(StagedRepair { path, record }))
}

/// Load and validate every durable repair for startup replay. Malformed files
/// are surfaced rather than interpreted as success or deleted.
pub(crate) fn scan(directory: &Path) -> RepairScan {
    let mut scan = RepairScan::default();
    if !directory.exists() {
        return scan;
    }
    if let Err(error) = prepare_directory(directory) {
        scan.malformed.push((directory.to_path_buf(), error));
        return scan;
    }
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) => {
            scan.malformed.push((
                directory.to_path_buf(),
                format!("could not list repair sidecars: {error}"),
            ));
            return scan;
        }
    };
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => {
                scan.malformed.push((
                    directory.to_path_buf(),
                    format!("could not inspect a repair sidecar: {error}"),
                ));
                continue;
            }
        };
        let path = entry.path();
        let Some(repair_id) = repair_id_from_filename(&path) else {
            continue;
        };
        match load_path(&path) {
            Ok(record) if record.repair_id == repair_id => {
                scan.valid.push(StagedRepair { path, record });
            }
            Ok(_) => scan
                .malformed
                .push((path, "repair filename and record id do not match".into())),
            Err(error) => scan.malformed.push((path, error)),
        }
    }
    scan
}

/// A day: an order of magnitude past the two-hour dedup window, which is the
/// only live mechanism that still reads a terminal record.
const TERMINAL_RECORD_RETENTION_MS: u64 = 24 * 60 * 60 * 1_000;

/// Remove terminal repair records old enough that nothing will read them again.
///
/// Terminal is absolute — `Resolved`, `Blocked` and `Exhausted` accept no
/// further transitions, and no code path re-arms one when the world changes;
/// a fresh failure mints a fresh record instead. But nothing removed them
/// either, so `repairs/pending` became a museum: exhausted records and
/// permission markers from days ago were re-read and re-rendered into every
/// owner projection, and an exhausted corpse swallows matching new failures
/// for the rest of its dedup window. History belongs in the journal;
/// pending/ is for work.
pub(crate) fn sweep_stale_terminal_records(directory: &Path, now_unix_ms: u64) -> Vec<String> {
    let mut swept = Vec::new();
    for staged in scan(directory).valid {
        if !staged.record.state.is_terminal() {
            continue;
        }
        if now_unix_ms.saturating_sub(staged.record.updated_at_unix_ms)
            < TERMINAL_RECORD_RETENTION_MS
        {
            continue;
        }
        // Take the record lock so a concurrent projection never reads a
        // half-removed pair; terminal records cannot transition, so there is
        // no state to re-check under it.
        let Ok(_lock) = RecordLock::acquire(directory, &staged.record.repair_id) else {
            continue;
        };
        if fs::remove_file(&staged.path).is_err() {
            continue;
        }
        if let Ok(lock) = lock_path(directory, &staged.record.repair_id) {
            let _ = fs::remove_file(lock);
        }
        swept.push(staged.record.repair_id.clone());
    }
    swept
}

/// Atomically apply one validated state-machine event. `expected_generation`
/// prevents an old live task from overwriting a newer startup-replay decision.
pub(crate) fn transition(
    directory: &Path,
    repair_id: &str,
    expected_generation: u32,
    event: RepairEvent,
    now_unix_ms: u64,
    policy: RepairRetryPolicy,
) -> Result<RepairRecord, String> {
    prepare_directory(directory)?;
    let path = record_path(directory, repair_id)?;
    let _lock = RecordLock::acquire(directory, repair_id)?;
    let current = load_path(&path)?;
    if current.repair_id != repair_id {
        return Err("repair filename and record id do not match".into());
    }
    if current.generation != expected_generation {
        return Err(format!(
            "repair generation changed from {expected_generation} to {}",
            current.generation
        ));
    }
    let next = current.apply(event, now_unix_ms, policy)?;
    write_atomic(directory, &path, &next, true)?;
    Ok(next)
}

fn disposition_for_failure(category: &FailureCategory, code: &str) -> FailureDisposition {
    // `registry_input_rejected` is `Input`-categorized but is not a fact only
    // the owner can supply: it fires when a caller's arguments do not match
    // the tool's own registered JSON Schema (a missing/misnamed required
    // field, for example). That shape mismatch lives entirely in the calling
    // convention or the schema itself, both fixable by engineering or a
    // repair deputy, so routing it to `RepairBlocker::InvalidInput` — which
    // `requires_owner()` — asked the human to do something he has no unique
    // ability to do. Every other `Input` failure (a bad path, a value only
    // the requester could have supplied) still blocks on the owner.
    if code == "registry_input_rejected" {
        return FailureDisposition::Repairable;
    }
    match category {
        FailureCategory::Authentication => FailureDisposition::Blocked {
            blocker: RepairBlocker::Credentials,
        },
        FailureCategory::Permission => FailureDisposition::Blocked {
            blocker: RepairBlocker::Permission,
        },
        FailureCategory::Input => FailureDisposition::Blocked {
            blocker: RepairBlocker::InvalidInput,
        },
        FailureCategory::Cancelled => FailureDisposition::Blocked {
            blocker: RepairBlocker::RequestCancelled,
        },
        FailureCategory::Dependency
        | FailureCategory::Environment
        | FailureCategory::ToolUnavailable
        | FailureCategory::Network
        | FailureCategory::ApplicationState
        | FailureCategory::Verification
        | FailureCategory::Timeout
        | FailureCategory::Unknown => FailureDisposition::Repairable,
    }
}

fn original_retry_disposition(
    idempotency: IdempotencyBehavior,
    interruption: InterruptionPolicy,
) -> OriginalInvocationRetryDisposition {
    if idempotency == IdempotencyBehavior::None || interruption == InterruptionPolicy::NeverResume {
        return OriginalInvocationRetryDisposition::NeverReplay;
    }
    match interruption {
        InterruptionPolicy::ResumeAutomatically => {
            OriginalInvocationRetryDisposition::AutomaticAfterRepair
        }
        InterruptionPolicy::VerifyBeforeResume => {
            OriginalInvocationRetryDisposition::VerifyBeforeReplay
        }
        InterruptionPolicy::RenewApproval => OriginalInvocationRetryDisposition::RenewApproval,
        InterruptionPolicy::NeverResume => OriginalInvocationRetryDisposition::NeverReplay,
    }
}

fn validate_state(
    state: &RepairState,
    trigger: &RepairTrigger,
    updated_at_unix_ms: u64,
) -> Result<(), String> {
    match state {
        RepairState::Ready { .. } => Ok(()),
        RepairState::Running {
            attempt,
            job_id,
            started_at_unix_ms,
            ..
        } => {
            validate_attempt(*attempt)?;
            validate_identifier("repair deputy job id", job_id)?;
            validate_state_timestamp(
                "repair attempt start",
                *started_at_unix_ms,
                updated_at_unix_ms,
            )
        }
        RepairState::RetryWaiting {
            attempt,
            job_id,
            failed_at_unix_ms,
            retry_not_before_unix_ms,
            failure_code,
            failure_message,
            ..
        } => {
            validate_attempt(*attempt)?;
            if let Some(job_id) = job_id {
                validate_identifier("repair deputy job id", job_id)?;
            }
            validate_state_timestamp(
                "repair attempt failure",
                *failed_at_unix_ms,
                updated_at_unix_ms,
            )?;
            if retry_not_before_unix_ms < failed_at_unix_ms {
                return Err("repair retry time predates the attempt failure".into());
            }
            validate_bounded_text(
                "repair attempt failure code",
                failure_code,
                MAX_FAILURE_CODE_BYTES,
            )?;
            validate_bounded_text(
                "repair attempt failure message",
                failure_message,
                MAX_FAILURE_MESSAGE_BYTES,
            )
        }
        RepairState::PatchVerified {
            attempt,
            job_id,
            expected_head,
            verification_receipt_id,
            verified_at_unix_ms,
            ..
        } => {
            validate_attempt(*attempt)?;
            validate_identifier("repair deputy job id", job_id)?;
            validate_git_head(expected_head)?;
            validate_bounded_text(
                "verification receipt id",
                verification_receipt_id,
                MAX_RECEIPT_ID_BYTES,
            )?;
            validate_state_timestamp(
                "repair patch verification",
                *verified_at_unix_ms,
                updated_at_unix_ms,
            )
        }
        RepairState::Resolved {
            attempt,
            job_id,
            expected_head,
            deployment_receipt_id,
            resolved_at_unix_ms,
            original_replay,
            ..
        } => {
            validate_attempt(*attempt)?;
            validate_identifier("repair deputy job id", job_id)?;
            validate_git_head(expected_head)?;
            validate_bounded_text(
                "deployment receipt id",
                deployment_receipt_id,
                MAX_RECEIPT_ID_BYTES,
            )?;
            validate_state_timestamp(
                "repair resolution",
                *resolved_at_unix_ms,
                updated_at_unix_ms,
            )?;
            validate_original_replay_state(original_replay, trigger, updated_at_unix_ms)
        }
        RepairState::Blocked {
            job_id,
            failure_code,
            failure_message,
            blocked_at_unix_ms,
            ..
        } => {
            if let Some(job_id) = job_id {
                validate_identifier("repair deputy job id", job_id)?;
            }
            validate_bounded_text("repair blocker code", failure_code, MAX_FAILURE_CODE_BYTES)?;
            validate_bounded_text(
                "repair blocker message",
                failure_message,
                MAX_FAILURE_MESSAGE_BYTES,
            )?;
            validate_state_timestamp("repair blocker", *blocked_at_unix_ms, updated_at_unix_ms)
        }
        RepairState::Exhausted {
            attempts,
            job_id,
            failure_code,
            failure_message,
            exhausted_at_unix_ms,
            ..
        } => {
            validate_attempt(*attempts)?;
            if let Some(job_id) = job_id {
                validate_identifier("repair deputy job id", job_id)?;
            }
            validate_bounded_text(
                "exhausted repair code",
                failure_code,
                MAX_FAILURE_CODE_BYTES,
            )?;
            validate_bounded_text(
                "exhausted repair message",
                failure_message,
                MAX_FAILURE_MESSAGE_BYTES,
            )?;
            validate_state_timestamp(
                "repair exhaustion",
                *exhausted_at_unix_ms,
                updated_at_unix_ms,
            )
        }
    }
}

struct AttemptFailure {
    code: String,
    message: String,
}

fn failed_attempt_state(
    lane: RepairLane,
    attempt: u8,
    job_id: Option<String>,
    failure: AttemptFailure,
    observed_at_unix_ms: u64,
    now_unix_ms: u64,
    policy: RepairRetryPolicy,
) -> Result<RepairState, String> {
    let AttemptFailure {
        code: failure_code,
        message: failure_message,
    } = failure;
    validate_attempt(attempt)?;
    if let Some(job_id) = job_id.as_deref() {
        validate_identifier("repair deputy job id", job_id)?;
    }
    validate_bounded_text(
        "repair attempt failure code",
        &failure_code,
        MAX_FAILURE_CODE_BYTES,
    )?;
    validate_bounded_text(
        "repair attempt failure message",
        &failure_message,
        MAX_FAILURE_MESSAGE_BYTES,
    )?;
    let window_expired = now_unix_ms.saturating_sub(observed_at_unix_ms) >= policy.window_ms;
    Ok(if attempt >= policy.max_attempts || window_expired {
        RepairState::Exhausted {
            lane,
            attempts: attempt,
            job_id,
            failure_code,
            failure_message,
            exhausted_at_unix_ms: now_unix_ms,
        }
    } else {
        RepairState::RetryWaiting {
            lane,
            attempt,
            job_id,
            failed_at_unix_ms: now_unix_ms,
            retry_not_before_unix_ms: now_unix_ms.saturating_add(policy.backoff_ms),
            failure_code,
            failure_message,
        }
    })
}

fn patch_verified_state(
    lane: RepairLane,
    attempt: u8,
    job_id: String,
    expected_head: String,
    verification_receipt_id: String,
    now_unix_ms: u64,
) -> Result<RepairState, String> {
    validate_attempt(attempt)?;
    validate_identifier("repair deputy job id", &job_id)?;
    validate_git_head(&expected_head)?;
    validate_bounded_text(
        "verification receipt id",
        &verification_receipt_id,
        MAX_RECEIPT_ID_BYTES,
    )?;
    Ok(RepairState::PatchVerified {
        lane,
        attempt,
        job_id,
        expected_head,
        verification_receipt_id,
        verified_at_unix_ms: now_unix_ms,
    })
}

fn validate_attempt(attempt: u8) -> Result<(), String> {
    if attempt == 0 {
        Err("repair attempt must be positive".into())
    } else {
        Ok(())
    }
}

fn validate_state_timestamp(label: &str, value: u64, updated: u64) -> Result<(), String> {
    if value > updated {
        Err(format!("{label} is later than the record update"))
    } else {
        Ok(())
    }
}

fn validate_identifier(label: &str, value: &str) -> Result<(), String> {
    if value.is_empty()
        || value.len() > MAX_IDENTIFIER_BYTES
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
    {
        return Err(format!(
            "{label} must be 1-{MAX_IDENTIFIER_BYTES} safe ASCII identifier characters"
        ));
    }
    Ok(())
}

fn validate_tool_id(value: &str) -> Result<(), String> {
    if value.is_empty()
        || value.len() > MAX_TOOL_ID_BYTES
        || !value.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-' | b':' | b'/')
        })
    {
        return Err(format!(
            "repair tool id must be 1-{MAX_TOOL_ID_BYTES} safe ASCII characters"
        ));
    }
    Ok(())
}

fn validate_bounded_text(label: &str, value: &str, max_bytes: usize) -> Result<(), String> {
    if value.trim().is_empty() || value.len() > max_bytes {
        Err(format!(
            "{label} must be non-empty and at most {max_bytes} bytes"
        ))
    } else {
        Ok(())
    }
}

fn validate_git_head(value: &str) -> Result<(), String> {
    if !matches!(value.len(), 40 | 64) || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        Err("verified repair head must be an exact 40- or 64-character Git object id".into())
    } else {
        Ok(())
    }
}

fn validate_sha256(value: &str) -> Result<(), String> {
    if value.len() != 64
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        Err("repair replay output digest must be a lowercase SHA-256".into())
    } else {
        Ok(())
    }
}

fn validate_original_replay_invocation(
    trigger: &RepairTrigger,
    invocation_id: &str,
) -> Result<(), String> {
    if trigger.original_retry != OriginalInvocationRetryDisposition::AutomaticAfterRepair {
        return Err("the original invocation contract does not permit automatic replay".into());
    }
    let invocation = trigger
        .invocation
        .as_ref()
        .ok_or_else(|| "the repair has no original invocation to replay".to_string())?;
    validate_identifier("original replay invocation id", invocation_id)?;
    if invocation.invocation_id.as_str() != invocation_id {
        return Err("original replay invocation id does not match the repair trigger".into());
    }
    Ok(())
}

fn validate_original_replay_state(
    replay: &OriginalInvocationReplayState,
    trigger: &RepairTrigger,
    updated_at_unix_ms: u64,
) -> Result<(), String> {
    match replay {
        // Kept valid for schema-forward compatibility: records resolved by an
        // older build deserialize the new field through its serde default and
        // must not be re-executed merely because the application upgraded.
        OriginalInvocationReplayState::NotApplicable => Ok(()),
        OriginalInvocationReplayState::Pending => {
            let invocation_id = trigger
                .invocation
                .as_ref()
                .map(|invocation| invocation.invocation_id.as_str())
                .ok_or_else(|| "a pending replay has no original invocation".to_string())?;
            validate_original_replay_invocation(trigger, invocation_id)
        }
        OriginalInvocationReplayState::Succeeded {
            invocation_id,
            output_sha256,
            replayed_at_unix_ms,
        } => {
            validate_original_replay_invocation(trigger, invocation_id)?;
            validate_sha256(output_sha256)?;
            validate_state_timestamp(
                "original invocation replay",
                *replayed_at_unix_ms,
                updated_at_unix_ms,
            )
        }
        OriginalInvocationReplayState::Failed {
            invocation_id,
            failure_code,
            failure_message,
            failed_at_unix_ms,
        } => {
            validate_original_replay_invocation(trigger, invocation_id)?;
            validate_bounded_text(
                "original replay failure code",
                failure_code,
                MAX_FAILURE_CODE_BYTES,
            )?;
            validate_bounded_text(
                "original replay failure message",
                failure_message,
                MAX_FAILURE_MESSAGE_BYTES,
            )?;
            validate_state_timestamp(
                "original invocation replay failure",
                *failed_at_unix_ms,
                updated_at_unix_ms,
            )
        }
    }
}

fn record_path(directory: &Path, repair_id: &str) -> Result<PathBuf, String> {
    validate_identifier("repair id", repair_id)?;
    Ok(directory.join(format!(
        "{FILE_PREFIX}{}{FILE_SUFFIX}",
        hex_encode(repair_id.as_bytes())
    )))
}

fn lock_path(directory: &Path, repair_id: &str) -> Result<PathBuf, String> {
    validate_identifier("repair id", repair_id)?;
    Ok(directory.join(format!(".repair-{}.lock", hex_encode(repair_id.as_bytes()))))
}

fn load_path(path: &Path) -> Result<RepairRecord, String> {
    let metadata = fs::symlink_metadata(path)
        .map_err(|error| format!("could not inspect repair sidecar: {error}"))?;
    if !metadata.file_type().is_file() {
        return Err("repair sidecar is not a regular file".into());
    }
    if metadata.len() > MAX_RECORD_BYTES {
        return Err("repair sidecar exceeds the durable evidence limit".into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if metadata.permissions().mode() & 0o077 != 0 {
            fs::set_permissions(path, fs::Permissions::from_mode(0o600))
                .map_err(|error| format!("could not restrict repair sidecar: {error}"))?;
        }
    }
    let payload =
        fs::read(path).map_err(|error| format!("could not read repair sidecar: {error}"))?;
    let record: RepairRecord = serde_json::from_slice(&payload)
        .map_err(|error| format!("repair sidecar is malformed: {error}"))?;
    record.validate()?;
    Ok(record)
}

fn prepare_directory(directory: &Path) -> Result<(), String> {
    fs::create_dir_all(directory)
        .map_err(|error| format!("could not create repair directory: {error}"))?;
    let metadata = fs::symlink_metadata(directory)
        .map_err(|error| format!("could not inspect repair directory: {error}"))?;
    if !metadata.file_type().is_dir() {
        return Err("repair directory is not a real directory".into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(directory, fs::Permissions::from_mode(0o700))
            .map_err(|error| format!("could not restrict repair directory: {error}"))?;
    }
    Ok(())
}

fn write_atomic(
    directory: &Path,
    destination: &Path,
    record: &RepairRecord,
    replace: bool,
) -> Result<(), String> {
    record.validate()?;
    let mut payload = serde_json::to_vec(record)
        .map_err(|error| format!("could not encode repair sidecar: {error}"))?;
    payload.push(b'\n');
    if payload.len() as u64 > MAX_RECORD_BYTES {
        return Err("repair sidecar exceeds the durable evidence limit".into());
    }
    let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let temporary = directory.join(format!(
        ".repair-write-{}-{sequence}.tmp",
        std::process::id()
    ));
    let result = (|| -> Result<(), String> {
        let mut options = OpenOptions::new();
        options.create_new(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options
            .open(&temporary)
            .map_err(|error| format!("could not create repair staging file: {error}"))?;
        file.write_all(&payload)
            .map_err(|error| format!("could not write repair staging file: {error}"))?;
        file.sync_all()
            .map_err(|error| format!("could not sync repair staging file: {error}"))?;
        if replace {
            fs::rename(&temporary, destination)
                .map_err(|error| format!("could not replace repair sidecar: {error}"))?;
        } else {
            fs::hard_link(&temporary, destination).map_err(|error| {
                if error.kind() == std::io::ErrorKind::AlreadyExists {
                    "a repair sidecar already exists under this repair id".to_string()
                } else {
                    format!("could not publish repair sidecar: {error}")
                }
            })?;
            fs::remove_file(&temporary)
                .map_err(|error| format!("could not retire repair staging file: {error}"))?;
        }
        sync_directory(directory)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

struct RecordLock {
    file: File,
}

impl RecordLock {
    fn acquire(directory: &Path, repair_id: &str) -> Result<Self, String> {
        let path = lock_path(directory, repair_id)?;
        #[cfg(unix)]
        {
            use std::os::fd::AsRawFd;
            use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

            // A create-new sentinel survives a crash and permanently wedges
            // the repair. Keep a stable file and let the kernel own the lock;
            // process death releases flock automatically.
            let mut options = OpenOptions::new();
            options
                .read(true)
                .write(true)
                .create(true)
                .mode(0o600)
                .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC);
            let file = options
                .open(&path)
                .map_err(|error| format!("could not open repair sidecar lock: {error}"))?;
            let metadata = file
                .metadata()
                .map_err(|error| format!("could not inspect repair sidecar lock: {error}"))?;
            if !metadata.file_type().is_file() {
                return Err("repair sidecar lock is not a regular file".into());
            }
            fs::set_permissions(&path, fs::Permissions::from_mode(0o600))
                .map_err(|error| format!("could not restrict repair sidecar lock: {error}"))?;
            let result = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
            if result != 0 {
                let error = std::io::Error::last_os_error();
                let raw = error.raw_os_error();
                if raw == Some(libc::EWOULDBLOCK) || raw == Some(libc::EAGAIN) {
                    return Err("repair sidecar is locked by another host transition".into());
                }
                return Err(format!("could not lock repair sidecar: {error}"));
            }
            Ok(Self { file })
        }
        #[cfg(not(unix))]
        {
            let _ = path;
            Err("repair sidecar locking is unavailable on this platform".into())
        }
    }
}

impl Drop for RecordLock {
    fn drop(&mut self) {
        #[cfg(unix)]
        unsafe {
            use std::os::fd::AsRawFd;
            libc::flock(self.file.as_raw_fd(), libc::LOCK_UN);
        }
    }
}

fn sync_directory(directory: &Path) -> Result<(), String> {
    File::open(directory)
        .and_then(|file| file.sync_all())
        .map_err(|error| format!("could not sync repair directory: {error}"))
}

fn repair_id_from_filename(path: &Path) -> Option<String> {
    let name = path.file_name()?.to_str()?;
    let encoded = name.strip_prefix(FILE_PREFIX)?.strip_suffix(FILE_SUFFIX)?;
    String::from_utf8(hex_decode(encoded)?).ok()
}

fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut encoded = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        encoded.push(HEX[(byte >> 4) as usize] as char);
        encoded.push(HEX[(byte & 0x0f) as usize] as char);
    }
    encoded
}

fn hex_decode(encoded: &str) -> Option<Vec<u8>> {
    if encoded.is_empty() || !encoded.len().is_multiple_of(2) {
        return None;
    }
    encoded
        .as_bytes()
        .chunks_exact(2)
        .map(|pair| Some((hex_value(pair[0])? << 4) | hex_value(pair[1])?))
        .collect()
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eevee_actions::{
        ApprovalRequirement, AttemptId, ExecutionFailure, GoalId, InvocationId, StepId, ToolAction,
        ToolAuditBehavior, ToolAvailability, ToolDescriptor, ToolRetryPolicy, ToolRisk,
        ToolVerificationMethod,
    };

    const HEAD: &str = "0123456789abcdef0123456789abcdef01234567";

    fn failed_invocation(
        tool_id: &str,
        idempotency: IdempotencyBehavior,
        interruption_policy: InterruptionPolicy,
        category: FailureCategory,
    ) -> (ToolInvocation, ToolInvocationReceipt) {
        let arguments = serde_json::json!({"target": "exact"});
        let descriptor = ToolDescriptor {
            id: tool_id.into(),
            version: "1.0.0".into(),
            name: tool_id.into(),
            description: "Test the exact repair trigger.".into(),
            input_schema: serde_json::json!({"type": "object"}),
            output_schema: serde_json::json!({"type": "object"}),
            server: "test".into(),
            permission_scope: "test:run".into(),
            risk: ToolRisk::Low,
            approval_requirement: ApprovalRequirement::Never,
            idempotency,
            timeout_ms: 1_000,
            retry_policy: ToolRetryPolicy::no_retry(),
            verification: ToolVerificationMethod::ProcessExit { expected_code: 0 },
            audit_behavior: ToolAuditBehavior::MetadataOnly,
            availability: ToolAvailability::Available,
            required_credentials: Vec::new(),
            required_dependencies: Vec::new(),
            interruption_policy,
        };
        let idempotency_key =
            (idempotency == IdempotencyBehavior::Keyed).then(|| "repair-test-key".to_string());
        let action = ToolAction::from_descriptor(&descriptor, arguments, idempotency_key).unwrap();
        let invocation = ToolInvocation {
            invocation_id: InvocationId::new("repair-invocation-1").unwrap(),
            goal_id: GoalId::new("conversation").unwrap(),
            step_id: StepId::new("tool-call").unwrap(),
            attempt_id: AttemptId::new("attempt-1").unwrap(),
            action,
            context_fingerprint: "conversation".into(),
            requested_at_unix_ms: 900,
        };
        let receipt = ToolInvocationReceipt {
            invocation_id: invocation.invocation_id.clone(),
            outcome: ToolInvocationOutcome::Failed,
            output: Some(serde_json::json!({"partial": "evidence"})),
            failure: Some(ExecutionFailure {
                category,
                code: "provider_failed".into(),
                message: "the provider returned a bounded failure".into(),
                retryable: true,
            }),
            started_at_unix_ms: 1_000,
            completed_at_unix_ms: 1_001,
            provider_receipt_id: Some("provider-receipt-1".into()),
        };
        (invocation, receipt)
    }

    fn system_record(tool_id: &str) -> RepairRecord {
        let failure = RepairFailureEvidence::system(
            "bootstrap_failed",
            "the worker bootstrap failed before invocation",
            true,
            FailureDisposition::Repairable,
        )
        .unwrap();
        let trigger = RepairTrigger::from_system_failure(
            tool_id,
            serde_json::json!({"profile": "live"}),
            failure,
        )
        .unwrap();
        RepairRecord::observe("repair-1", trigger, 1_000).unwrap()
    }

    #[test]
    fn stale_terminal_records_sweep_while_live_or_fresh_ones_stay() {
        let directory = tempfile::tempdir().unwrap();
        let dir = directory.path();

        // Terminal at generation zero: a permission-blocked trigger, the
        // shape the calendar TCC prompt leaves behind.
        let failure = RepairFailureEvidence::system(
            "permission_prompt",
            "waiting for the calendar permission prompt",
            false,
            FailureDisposition::Blocked {
                blocker: RepairBlocker::Permission,
            },
        )
        .unwrap();
        let trigger = RepairTrigger::from_system_failure(
            "system:calendar",
            serde_json::json!({"subsystem": "calendar"}),
            failure,
        )
        .unwrap();
        let blocked = RepairRecord::observe("repair-blocked", trigger, 1_000).unwrap();
        create(dir, &blocked).unwrap();

        // Live work: a repairable record still waiting for its lane.
        let ready = system_record("system:worker.bootstrap");
        create(dir, &ready).unwrap();

        // One millisecond too fresh: nothing goes.
        assert!(
            sweep_stale_terminal_records(dir, 1_000 + TERMINAL_RECORD_RETENTION_MS - 1).is_empty()
        );
        // Old enough: the terminal record goes, json and lock both, and the
        // live record is untouched.
        let swept = sweep_stale_terminal_records(dir, 1_000 + TERMINAL_RECORD_RETENTION_MS);
        assert_eq!(swept, vec!["repair-blocked".to_string()]);
        assert!(!lock_path(dir, "repair-blocked").unwrap().exists());
        let remaining = scan(dir);
        assert!(remaining.malformed.is_empty());
        assert_eq!(remaining.valid.len(), 1);
        assert_eq!(remaining.valid[0].record.repair_id, "repair-1");
    }

    /// Reproduces the 2026-08-07/08 incident: a repair sidecar written under
    /// an older classification rule (`registry_input_rejected` mapped to
    /// `Blocked{InvalidInput}`) no longer revalidates once
    /// `disposition_for_failure` was fixed to call it `Repairable`. The record
    /// on disk still carries the old, now-inconsistent `disposition`, so
    /// `RepairTrigger::validate`'s recomputed-evidence check
    /// (`self.failure != expected_failure`) rejects it.
    ///
    /// `scan` must keep that one sidecar's damage contained to itself: an
    /// unrelated, fully valid record for a different repair id has to load
    /// normally. Before the fix in `run_pending_repair_tick` and
    /// `dispatch_tool_repair`, every caller either got the malformed list
    /// like this or (worse, in those two call sites) refused to dispatch
    /// anything at all merely because this one record existed.
    #[test]
    fn one_stale_reclassified_record_does_not_taint_an_unrelated_valid_one() {
        let directory = tempfile::tempdir().unwrap();
        let dir = directory.path();

        let (invocation, receipt) = failed_invocation(
            "eevee.application.open",
            IdempotencyBehavior::Natural,
            InterruptionPolicy::VerifyBeforeResume,
            FailureCategory::Input,
        );
        let mut receipt = receipt;
        receipt.failure = Some(ExecutionFailure {
            category: FailureCategory::Input,
            code: "registry_input_rejected".into(),
            message: "input.application is required".into(),
            retryable: false,
        });
        let trigger = RepairTrigger::from_failed_invocation(invocation, receipt.clone()).unwrap();
        // `from_failed_invocation` derives the *current* (fixed) disposition,
        // so build a record that instead carries the stale, pre-fix shape
        // directly, bypassing the constructor the way an old on-disk sidecar
        // does.
        let mut stale = RepairRecord::observe("repair-stale-reclassified", trigger, 1_000).unwrap();
        stale.trigger.failure.disposition = FailureDisposition::Blocked {
            blocker: RepairBlocker::InvalidInput,
        };
        stale.state = RepairState::Blocked {
            blocker: RepairBlocker::InvalidInput,
            job_id: None,
            failure_code: "registry_input_rejected".into(),
            failure_message: "input.application is required".into(),
            blocked_at_unix_ms: 1_000,
        };
        // Bypass `create`'s validation the way a hand-edited or
        // pre-fix-vintage file on disk would; this is deliberately writing
        // bytes directly rather than going through the validated API.
        let raw_path = record_path(dir, &stale.repair_id).unwrap();
        prepare_directory(dir).unwrap();
        fs::write(&raw_path, serde_json::to_vec(&stale).unwrap()).unwrap();

        // A completely unrelated, valid, freshly observed record.
        let healthy = system_record("system:worker.bootstrap");
        create(dir, &healthy).unwrap();

        let scanned = scan(dir);
        assert_eq!(scanned.malformed.len(), 1);
        assert!(
            scanned.malformed[0]
                .1
                .contains("repair failure evidence does not match its receipt")
        );
        assert_eq!(scanned.valid.len(), 1);
        assert_eq!(scanned.valid[0].record.repair_id, "repair-1");
    }

    fn receipt_record(
        repair_id: &str,
        idempotency: IdempotencyBehavior,
        interruption_policy: InterruptionPolicy,
    ) -> RepairRecord {
        let (invocation, receipt) = failed_invocation(
            "eevee.application.open",
            idempotency,
            interruption_policy,
            FailureCategory::Environment,
        );
        let trigger = RepairTrigger::from_failed_invocation(invocation, receipt).unwrap();
        RepairRecord::observe(repair_id, trigger, 1_000).unwrap()
    }

    fn deploy_record(record: &RepairRecord, job_id: &str) -> RepairRecord {
        let policy = RepairRetryPolicy::standard();
        record
            .apply(
                RepairEvent::StartAttempt {
                    job_id: job_id.into(),
                },
                1_001,
                policy,
            )
            .unwrap()
            .apply(
                RepairEvent::PatchVerified {
                    job_id: job_id.into(),
                    expected_head: HEAD.into(),
                    verification_receipt_id: format!("verification-{job_id}"),
                },
                1_002,
                policy,
            )
            .unwrap()
            .apply(
                RepairEvent::DeploymentVerified {
                    expected_head: HEAD.into(),
                    deployment_receipt_id: format!("deployment-{job_id}"),
                },
                1_003,
                policy,
            )
            .unwrap()
    }

    #[test]
    fn worker_bootstrap_failures_never_route_through_the_worker() {
        for tool_id in [
            "system:provider.hermes",
            "eevee.hermes.connectivity",
            "eevee.agent.dispatch",
            "eevee.agent.wrapper.spawn",
            "system:worker.health",
            "provider:claude_wrapper/start",
        ] {
            assert_eq!(
                lane_for_tool(tool_id),
                RepairLane::IndependentBootstrap,
                "{tool_id}"
            );
            assert!(matches!(
                system_record(tool_id).state,
                RepairState::Ready {
                    lane: RepairLane::IndependentBootstrap
                }
            ));
        }
        assert_eq!(lane_for_tool("eevee.application.open"), RepairLane::Worker);
    }

    #[test]
    fn exact_invocation_receipt_and_retry_contract_survive_round_trip() {
        let (invocation, receipt) = failed_invocation(
            "eevee.agent.dispatch",
            IdempotencyBehavior::Natural,
            InterruptionPolicy::NeverResume,
            FailureCategory::Environment,
        );
        let trigger =
            RepairTrigger::from_failed_invocation(invocation.clone(), receipt.clone()).unwrap();
        assert_eq!(trigger.arguments, invocation.action.arguments);
        assert_eq!(trigger.invocation, Some(invocation));
        assert_eq!(trigger.receipt, Some(receipt));
        assert_eq!(trigger.idempotency, Some(IdempotencyBehavior::Natural));
        assert_eq!(
            trigger.interruption_policy,
            Some(InterruptionPolicy::NeverResume)
        );
        assert_eq!(
            trigger.original_retry,
            OriginalInvocationRetryDisposition::NeverReplay
        );

        let encoded = serde_json::to_vec(&trigger).unwrap();
        let decoded: RepairTrigger = serde_json::from_slice(&encoded).unwrap();
        assert_eq!(decoded, trigger);
        decoded.validate().unwrap();
    }

    #[test]
    fn persisted_receipt_backed_record_rejects_asymmetric_evidence() {
        let directory = tempfile::tempdir().unwrap().path().join("repairs");
        prepare_directory(&directory).unwrap();
        let (invocation, receipt) = failed_invocation(
            "eevee.application.open",
            IdempotencyBehavior::Natural,
            InterruptionPolicy::NeverResume,
            FailureCategory::Environment,
        );
        let trigger = RepairTrigger::from_failed_invocation(invocation, receipt).unwrap();
        let record = RepairRecord::observe("repair-complete-evidence", trigger, 1_100).unwrap();
        record.validate().unwrap();
        let persisted = serde_json::to_value(record).unwrap();

        for (removed_field, repair_id) in [
            ("receipt", "repair-missing-receipt"),
            ("invocation", "repair-missing-invocation"),
        ] {
            let mut tampered = persisted.clone();
            tampered["repair_id"] = Value::String(repair_id.into());
            tampered["trigger"][removed_field] = Value::Null;
            let path = record_path(&directory, repair_id).unwrap();
            fs::write(&path, serde_json::to_vec(&tampered).unwrap()).unwrap();

            let error = load_for_id(&directory, repair_id).unwrap_err();
            assert!(
                error.contains("must preserve its invocation and receipt together"),
                "removing {removed_field} returned: {error}"
            );
        }
    }

    #[test]
    fn cancelled_outcome_overrides_environment_failure_and_never_replays() {
        let (invocation, mut receipt) = failed_invocation(
            "eevee.application.open",
            IdempotencyBehavior::Natural,
            InterruptionPolicy::NeverResume,
            FailureCategory::Environment,
        );
        receipt.outcome = ToolInvocationOutcome::Cancelled;

        let trigger = RepairTrigger::from_failed_invocation(invocation, receipt).unwrap();
        assert_eq!(
            trigger.interruption_policy,
            Some(InterruptionPolicy::NeverResume)
        );
        assert_eq!(
            trigger.original_retry,
            OriginalInvocationRetryDisposition::NeverReplay
        );
        assert_eq!(trigger.failure.category, Some(FailureCategory::Cancelled));
        assert_eq!(
            trigger.failure.disposition,
            FailureDisposition::Blocked {
                blocker: RepairBlocker::RequestCancelled
            }
        );

        let record = RepairRecord::observe("repair-cancelled", trigger, 1_100).unwrap();
        assert!(matches!(
            record.state,
            RepairState::Blocked {
                blocker: RepairBlocker::RequestCancelled,
                job_id: None,
                ..
            }
        ));
    }

    #[test]
    fn persisted_receipt_failure_disposition_tampering_is_rejected() {
        let directory = tempfile::tempdir().unwrap().path().join("repairs");
        let (invocation, mut receipt) = failed_invocation(
            "eevee.application.open",
            IdempotencyBehavior::Natural,
            InterruptionPolicy::NeverResume,
            FailureCategory::Environment,
        );
        receipt.outcome = ToolInvocationOutcome::Cancelled;
        let trigger = RepairTrigger::from_failed_invocation(invocation, receipt).unwrap();
        let record = RepairRecord::observe("repair-tampered", trigger, 1_100).unwrap();
        let path = create(&directory, &record).unwrap();

        let mut persisted: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        persisted["trigger"]["failure"]["disposition"] = serde_json::json!({"kind": "repairable"});
        fs::write(&path, serde_json::to_vec(&persisted).unwrap()).unwrap();

        let error = load_for_id(&directory, "repair-tampered").unwrap_err();
        assert!(
            error.contains("repair failure evidence does not match its receipt"),
            "{error}"
        );
    }

    /// `eevee.application.open` rejected `{"name": "Notes", "turn_token": ...}`
    /// because its registered schema requires `application`, not `name` — the
    /// caller used a different tool's calling convention
    /// (`eevee.desktop.navigate` takes `target`/`turn_token`). That schema
    /// mismatch is `Input`-categorized, but it is not a fact only the owner
    /// can supply: the fix is aligning the caller or the schema, not asking a
    /// human to do something he has no unique ability to do. Before this
    /// fix, `registry_input_rejected` always produced
    /// `Blocked{InvalidInput}`, whose `requires_owner()` is `true` — which is
    /// exactly how `repair-ba3b8527121341eeb1c8df8251865c62` ended up
    /// permanently stuck asking for "owner action" that no owner action
    /// could ever satisfy.
    #[test]
    fn registry_input_rejected_is_repairable_not_owner_blocked() {
        let (invocation, mut receipt) = failed_invocation(
            "eevee.application.open",
            IdempotencyBehavior::Natural,
            InterruptionPolicy::VerifyBeforeResume,
            FailureCategory::Input,
        );
        receipt.failure = Some(ExecutionFailure {
            category: FailureCategory::Input,
            code: "registry_input_rejected".into(),
            message: "input.application is required".into(),
            retryable: false,
        });
        let trigger = RepairTrigger::from_failed_invocation(invocation, receipt).unwrap();
        assert_eq!(trigger.failure.disposition, FailureDisposition::Repairable);
    }

    /// Every other `Input`-categorized failure still blocks on the owner —
    /// only the schema-shape-mismatch code is exempted.
    #[test]
    fn other_input_failures_still_block_on_the_owner() {
        let (invocation, mut receipt) = failed_invocation(
            "eevee.workspace.read_file",
            IdempotencyBehavior::Natural,
            InterruptionPolicy::VerifyBeforeResume,
            FailureCategory::Input,
        );
        receipt.failure = Some(ExecutionFailure {
            category: FailureCategory::Input,
            code: "machine_path_not_found".into(),
            message: "the requested path does not exist".into(),
            retryable: false,
        });
        let trigger = RepairTrigger::from_failed_invocation(invocation, receipt).unwrap();
        assert_eq!(
            trigger.failure.disposition,
            FailureDisposition::Blocked {
                blocker: RepairBlocker::InvalidInput
            }
        );
    }

    #[test]
    fn non_idempotent_and_never_resume_actions_are_never_auto_replayed() {
        assert_eq!(
            original_retry_disposition(IdempotencyBehavior::None, InterruptionPolicy::NeverResume),
            OriginalInvocationRetryDisposition::NeverReplay
        );
        assert_eq!(
            original_retry_disposition(
                IdempotencyBehavior::Natural,
                InterruptionPolicy::NeverResume
            ),
            OriginalInvocationRetryDisposition::NeverReplay
        );
        assert_eq!(
            original_retry_disposition(
                IdempotencyBehavior::Keyed,
                InterruptionPolicy::VerifyBeforeResume
            ),
            OriginalInvocationRetryDisposition::VerifyBeforeReplay
        );
        assert_eq!(
            original_retry_disposition(
                IdempotencyBehavior::Natural,
                InterruptionPolicy::ResumeAutomatically
            ),
            OriginalInvocationRetryDisposition::AutomaticAfterRepair
        );
    }

    #[test]
    fn owner_blockers_are_terminal_and_never_recurse() {
        let failure = RepairFailureEvidence::system(
            "signer_missing",
            "no stable signing identity is installed",
            false,
            FailureDisposition::Blocked {
                blocker: RepairBlocker::SigningIdentity,
            },
        )
        .unwrap();
        let trigger =
            RepairTrigger::from_system_failure("system:deployment.signing", Value::Null, failure)
                .unwrap();
        let record = RepairRecord::observe("repair-signing", trigger, 1_000).unwrap();
        assert!(record.state.is_terminal());
        assert_eq!(
            decide(&record, 2_000, RepairRetryPolicy::standard()).unwrap(),
            RepairDecision::Blocked {
                blocker: RepairBlocker::SigningIdentity
            }
        );
        assert!(
            record
                .apply(
                    RepairEvent::StartAttempt {
                        job_id: "deputy-blocked".into(),
                    },
                    2_000,
                    RepairRetryPolicy::standard()
                )
                .is_err()
        );
    }

    #[test]
    fn retry_policy_backs_off_and_exhausts_without_claiming_success() {
        let policy = RepairRetryPolicy {
            window_ms: 10_000,
            backoff_ms: 100,
            max_attempts: 2,
        };
        let ready = system_record("eevee.application.open");
        let running = ready
            .apply(
                RepairEvent::StartAttempt {
                    job_id: "deputy-attempt-1".into(),
                },
                1_001,
                policy,
            )
            .unwrap();
        let waiting = running
            .apply(
                RepairEvent::AttemptFailed {
                    job_id: "deputy-attempt-1".into(),
                    failure_code: "tests_failed".into(),
                    failure_message: "the fixed verification command failed".into(),
                },
                1_010,
                policy,
            )
            .unwrap();
        assert_eq!(
            decide(&waiting, 1_050, policy).unwrap(),
            RepairDecision::WaitUntil {
                retry_at_unix_ms: 1_110
            }
        );
        assert_eq!(
            decide(&waiting, 1_110, policy).unwrap(),
            RepairDecision::StartAttempt {
                lane: RepairLane::Worker,
                attempt: 2
            }
        );
        let running = waiting
            .apply(
                RepairEvent::StartAttempt {
                    job_id: "deputy-attempt-2".into(),
                },
                1_110,
                policy,
            )
            .unwrap();
        let exhausted = running
            .apply(
                RepairEvent::AttemptFailed {
                    job_id: "deputy-attempt-2".into(),
                    failure_code: "tests_failed_again".into(),
                    failure_message: "the bounded second attempt also failed".into(),
                },
                1_120,
                policy,
            )
            .unwrap();
        assert!(matches!(
            exhausted.state,
            RepairState::Exhausted { attempts: 2, .. }
        ));
        assert_eq!(
            decide(&exhausted, 1_200, policy).unwrap(),
            RepairDecision::Exhausted { attempts: 2 }
        );
    }

    #[test]
    fn dispatch_failures_never_invent_a_deputy_job_id() {
        let policy = RepairRetryPolicy {
            window_ms: 10_000,
            backoff_ms: 100,
            max_attempts: 2,
        };
        let ready = system_record("eevee.application.open");
        let waiting = ready
            .apply(
                RepairEvent::DispatchFailed {
                    failure_code: "dispatch_failed".into(),
                    failure_message: "the first deputy could not be persisted".into(),
                },
                1_001,
                policy,
            )
            .unwrap();
        assert!(matches!(
            waiting.state,
            RepairState::RetryWaiting {
                attempt: 1,
                job_id: None,
                ..
            }
        ));

        let exhausted = waiting
            .apply(
                RepairEvent::DispatchFailed {
                    failure_code: "dispatch_failed_again".into(),
                    failure_message: "the second deputy also could not be persisted".into(),
                },
                1_101,
                policy,
            )
            .unwrap();
        assert!(matches!(
            exhausted.state,
            RepairState::Exhausted {
                attempts: 2,
                job_id: None,
                ..
            }
        ));
    }

    #[test]
    fn repair_completion_requires_and_preserves_the_exact_job_id() {
        let policy = RepairRetryPolicy {
            window_ms: 10_000,
            backoff_ms: 100,
            max_attempts: 3,
        };
        let ready = system_record("eevee.application.open");
        let first_running = ready
            .apply(
                RepairEvent::StartAttempt {
                    job_id: "deputy-exact-1".into(),
                },
                1_001,
                policy,
            )
            .unwrap();

        let wrong_failure = first_running.apply(
            RepairEvent::AttemptFailed {
                job_id: "deputy-wrong".into(),
                failure_code: "tests_failed".into(),
                failure_message: "the wrong deputy cannot settle this repair".into(),
            },
            1_002,
            policy,
        );
        assert!(wrong_failure.unwrap_err().contains("job id does not match"));
        let wrong_patch = first_running.apply(
            RepairEvent::PatchVerified {
                job_id: "deputy-wrong".into(),
                expected_head: HEAD.into(),
                verification_receipt_id: "verification-wrong".into(),
            },
            1_002,
            policy,
        );
        assert!(wrong_patch.unwrap_err().contains("job id does not match"));

        let waiting = first_running
            .apply(
                RepairEvent::AttemptFailed {
                    job_id: "deputy-exact-1".into(),
                    failure_code: "tests_failed".into(),
                    failure_message: "the exact first deputy failed verification".into(),
                },
                1_002,
                policy,
            )
            .unwrap();
        assert!(matches!(
            waiting.state,
            RepairState::RetryWaiting {
                job_id: Some(ref job_id),
                ..
            } if job_id == "deputy-exact-1"
        ));

        let second_running = waiting
            .apply(
                RepairEvent::StartAttempt {
                    job_id: "deputy-exact-2".into(),
                },
                1_102,
                policy,
            )
            .unwrap();
        let patched = second_running
            .apply(
                RepairEvent::PatchVerified {
                    job_id: "deputy-exact-2".into(),
                    expected_head: HEAD.into(),
                    verification_receipt_id: "verification-exact-2".into(),
                },
                1_103,
                policy,
            )
            .unwrap();
        assert!(matches!(
            patched.state,
            RepairState::PatchVerified {
                ref job_id,
                ..
            } if job_id == "deputy-exact-2"
        ));

        let resolved = patched
            .apply(
                RepairEvent::DeploymentVerified {
                    expected_head: HEAD.into(),
                    deployment_receipt_id: "deployment-exact-2".into(),
                },
                1_104,
                policy,
            )
            .unwrap();
        assert!(matches!(
            resolved.state,
            RepairState::Resolved {
                ref job_id,
                ..
            } if job_id == "deputy-exact-2"
        ));
    }

    #[test]
    fn late_patch_verification_only_corrects_the_exact_unverified_job() {
        let waiting_policy = RepairRetryPolicy {
            window_ms: 10_000,
            backoff_ms: 100,
            max_attempts: 2,
        };
        let running = system_record("eevee.application.open")
            .apply(
                RepairEvent::StartAttempt {
                    job_id: "deputy-late-waiting".into(),
                },
                1_001,
                waiting_policy,
            )
            .unwrap();
        let waiting = running
            .apply(
                RepairEvent::AttemptFailed {
                    job_id: "deputy-late-waiting".into(),
                    failure_code: "repair_patch_unverified".into(),
                    failure_message: "the completion arrived before its sidecar".into(),
                },
                1_002,
                waiting_policy,
            )
            .unwrap();
        assert!(matches!(waiting.state, RepairState::RetryWaiting { .. }));
        assert!(
            waiting
                .apply(
                    RepairEvent::PatchVerified {
                        job_id: "deputy-different".into(),
                        expected_head: HEAD.into(),
                        verification_receipt_id: "late-wrong-job".into(),
                    },
                    1_003,
                    waiting_policy,
                )
                .is_err()
        );
        let patched = waiting
            .apply(
                RepairEvent::PatchVerified {
                    job_id: "deputy-late-waiting".into(),
                    expected_head: HEAD.into(),
                    verification_receipt_id: "late-exact-waiting".into(),
                },
                1_003,
                waiting_policy,
            )
            .unwrap();
        assert!(matches!(
            patched.state,
            RepairState::PatchVerified {
                ref job_id,
                ..
            } if job_id == "deputy-late-waiting"
        ));

        let unrelated_failure = running
            .apply(
                RepairEvent::AttemptFailed {
                    job_id: "deputy-late-waiting".into(),
                    failure_code: "tests_failed".into(),
                    failure_message: "a real verification failure cannot be overwritten".into(),
                },
                1_002,
                waiting_policy,
            )
            .unwrap();
        assert!(
            unrelated_failure
                .apply(
                    RepairEvent::PatchVerified {
                        job_id: "deputy-late-waiting".into(),
                        expected_head: HEAD.into(),
                        verification_receipt_id: "late-unrelated-failure".into(),
                    },
                    1_003,
                    waiting_policy,
                )
                .is_err()
        );

        let exhausted_policy = RepairRetryPolicy {
            window_ms: 10_000,
            backoff_ms: 100,
            max_attempts: 1,
        };
        let exhausted_running = system_record("eevee.application.open")
            .apply(
                RepairEvent::StartAttempt {
                    job_id: "deputy-late-exhausted".into(),
                },
                1_001,
                exhausted_policy,
            )
            .unwrap();
        let exhausted = exhausted_running
            .apply(
                RepairEvent::AttemptFailed {
                    job_id: "deputy-late-exhausted".into(),
                    failure_code: "repair_patch_unverified".into(),
                    failure_message: "the last completion arrived before its sidecar".into(),
                },
                1_002,
                exhausted_policy,
            )
            .unwrap();
        assert!(matches!(exhausted.state, RepairState::Exhausted { .. }));
        assert!(
            exhausted
                .apply(
                    RepairEvent::PatchVerified {
                        job_id: "deputy-different".into(),
                        expected_head: HEAD.into(),
                        verification_receipt_id: "late-exhausted-wrong-job".into(),
                    },
                    1_003,
                    exhausted_policy,
                )
                .is_err()
        );
        let patched = exhausted
            .apply(
                RepairEvent::PatchVerified {
                    job_id: "deputy-late-exhausted".into(),
                    expected_head: HEAD.into(),
                    verification_receipt_id: "late-exact-exhausted".into(),
                },
                1_003,
                exhausted_policy,
            )
            .unwrap();
        assert!(matches!(
            patched.state,
            RepairState::PatchVerified {
                ref job_id,
                ..
            } if job_id == "deputy-late-exhausted"
        ));

        let exhausted_unrelated = exhausted_running
            .apply(
                RepairEvent::AttemptFailed {
                    job_id: "deputy-late-exhausted".into(),
                    failure_code: "tests_failed".into(),
                    failure_message: "an exhausted real failure remains terminal".into(),
                },
                1_002,
                exhausted_policy,
            )
            .unwrap();
        assert!(
            exhausted_unrelated
                .apply(
                    RepairEvent::PatchVerified {
                        job_id: "deputy-late-exhausted".into(),
                        expected_head: HEAD.into(),
                        verification_receipt_id: "late-exhausted-unrelated".into(),
                    },
                    1_003,
                    exhausted_policy,
                )
                .is_err()
        );
    }

    #[test]
    fn patch_verification_is_not_resolution_without_exact_deployment_receipt() {
        let policy = RepairRetryPolicy::standard();
        let ready = system_record("eevee.application.open");
        let running = ready
            .apply(
                RepairEvent::StartAttempt {
                    job_id: "deputy-patch-1".into(),
                },
                1_001,
                policy,
            )
            .unwrap();
        let patched = running
            .apply(
                RepairEvent::PatchVerified {
                    job_id: "deputy-patch-1".into(),
                    expected_head: HEAD.into(),
                    verification_receipt_id: "reconcile-receipt-1".into(),
                },
                1_100,
                policy,
            )
            .unwrap();
        assert!(!patched.state.is_terminal());
        assert_eq!(
            decide(&patched, 1_101, policy).unwrap(),
            RepairDecision::AwaitVerifiedDeployment
        );
        assert!(
            patched
                .apply(
                    RepairEvent::DeploymentVerified {
                        expected_head: "ffffffffffffffffffffffffffffffffffffffff".into(),
                        deployment_receipt_id: "deployment-1".into(),
                    },
                    1_200,
                    policy,
                )
                .is_err()
        );
        let resolved = patched
            .apply(
                RepairEvent::DeploymentVerified {
                    expected_head: HEAD.into(),
                    deployment_receipt_id: "deployment-1".into(),
                },
                1_200,
                policy,
            )
            .unwrap();
        assert!(resolved.state.is_terminal());
        assert_eq!(
            decide(&resolved, 1_201, policy).unwrap(),
            RepairDecision::Resolved
        );
    }

    #[test]
    fn patch_verified_block_requires_exact_job_and_is_terminal() {
        let policy = RepairRetryPolicy::standard();
        let patched = system_record("eevee.application.open")
            .apply(
                RepairEvent::StartAttempt {
                    job_id: "deputy-patch-block".into(),
                },
                1_001,
                policy,
            )
            .unwrap()
            .apply(
                RepairEvent::PatchVerified {
                    job_id: "deputy-patch-block".into(),
                    expected_head: HEAD.into(),
                    verification_receipt_id: "verification-before-block".into(),
                },
                1_002,
                policy,
            )
            .unwrap();

        for job_id in [None, Some("deputy-different".to_string())] {
            let error = patched
                .apply(
                    RepairEvent::Block {
                        blocker: RepairBlocker::DeploymentVerificationUnavailable,
                        job_id,
                        failure_code: "deployment_unverified".into(),
                        failure_message: "deployment verification could not be completed".into(),
                    },
                    1_003,
                    policy,
                )
                .unwrap_err();
            assert!(error.contains("job id does not match the verified patch"));
        }

        let blocked = patched
            .apply(
                RepairEvent::Block {
                    blocker: RepairBlocker::DeploymentVerificationUnavailable,
                    job_id: Some("deputy-patch-block".into()),
                    failure_code: "deployment_unverified".into(),
                    failure_message: "deployment verification could not be completed".into(),
                },
                1_003,
                policy,
            )
            .unwrap();
        assert!(matches!(
            blocked.state,
            RepairState::Blocked {
                blocker: RepairBlocker::DeploymentVerificationUnavailable,
                job_id: Some(ref job_id),
                ..
            } if job_id == "deputy-patch-block"
        ));
        assert_eq!(
            decide(&blocked, 1_004, policy).unwrap(),
            RepairDecision::Blocked {
                blocker: RepairBlocker::DeploymentVerificationUnavailable
            }
        );

        assert!(
            blocked
                .apply(
                    RepairEvent::Block {
                        blocker: RepairBlocker::DeploymentVerificationUnavailable,
                        job_id: Some("deputy-patch-block".into()),
                        failure_code: "deployment_unverified".into(),
                        failure_message: "a replay cannot mutate a terminal blocker".into(),
                    },
                    1_004,
                    policy,
                )
                .unwrap_err()
                .contains("terminal repair records cannot transition")
        );
        assert!(
            blocked
                .apply(
                    RepairEvent::DeploymentVerified {
                        expected_head: HEAD.into(),
                        deployment_receipt_id: "late-deployment".into(),
                    },
                    1_004,
                    policy,
                )
                .unwrap_err()
                .contains("terminal repair records cannot transition")
        );
    }

    #[test]
    fn automatic_original_replay_is_pending_only_after_deployment_and_settles_once() {
        let policy = RepairRetryPolicy::standard();
        let ready = receipt_record(
            "repair-automatic-replay",
            IdempotencyBehavior::Natural,
            InterruptionPolicy::ResumeAutomatically,
        );
        assert_eq!(
            ready.trigger.original_retry,
            OriginalInvocationRetryDisposition::AutomaticAfterRepair
        );
        let invocation_id = ready
            .trigger
            .invocation
            .as_ref()
            .unwrap()
            .invocation_id
            .as_str()
            .to_string();
        let patched = ready
            .apply(
                RepairEvent::StartAttempt {
                    job_id: "deputy-automatic-replay".into(),
                },
                1_001,
                policy,
            )
            .unwrap()
            .apply(
                RepairEvent::PatchVerified {
                    job_id: "deputy-automatic-replay".into(),
                    expected_head: HEAD.into(),
                    verification_receipt_id: "verification-automatic-replay".into(),
                },
                1_002,
                policy,
            )
            .unwrap();
        assert!(matches!(patched.state, RepairState::PatchVerified { .. }));

        let pending = patched
            .apply(
                RepairEvent::DeploymentVerified {
                    expected_head: HEAD.into(),
                    deployment_receipt_id: "deployment-automatic-replay".into(),
                },
                1_003,
                policy,
            )
            .unwrap();
        assert!(matches!(
            pending.state,
            RepairState::Resolved {
                original_replay: OriginalInvocationReplayState::Pending,
                ..
            }
        ));

        assert!(
            pending
                .apply(
                    RepairEvent::OriginalReplaySucceeded {
                        invocation_id: "different-invocation".into(),
                        output_sha256: "a".repeat(64),
                    },
                    1_004,
                    policy,
                )
                .is_err()
        );
        assert!(
            pending
                .apply(
                    RepairEvent::OriginalReplaySucceeded {
                        invocation_id: invocation_id.clone(),
                        output_sha256: "A".repeat(64),
                    },
                    1_004,
                    policy,
                )
                .is_err()
        );

        let succeeded = pending
            .apply(
                RepairEvent::OriginalReplaySucceeded {
                    invocation_id: invocation_id.clone(),
                    output_sha256: "a".repeat(64),
                },
                1_004,
                policy,
            )
            .unwrap();
        assert!(matches!(
            succeeded.state,
            RepairState::Resolved {
                original_replay: OriginalInvocationReplayState::Succeeded {
                    ref invocation_id,
                    ref output_sha256,
                    replayed_at_unix_ms: 1_004,
                },
                ..
            } if invocation_id == "repair-invocation-1" && output_sha256 == &"a".repeat(64)
        ));
        assert!(
            succeeded
                .apply(
                    RepairEvent::OriginalReplaySucceeded {
                        invocation_id: invocation_id.clone(),
                        output_sha256: "b".repeat(64),
                    },
                    1_005,
                    policy,
                )
                .is_err()
        );

        let failed = pending
            .apply(
                RepairEvent::OriginalReplayFailed {
                    invocation_id: invocation_id.clone(),
                    failure_code: "replay_failed".into(),
                    failure_message: "the exact replay returned a bounded failure".into(),
                },
                1_004,
                policy,
            )
            .unwrap();
        assert!(matches!(
            failed.state,
            RepairState::Resolved {
                original_replay: OriginalInvocationReplayState::Failed {
                    ref invocation_id,
                    ref failure_code,
                    failed_at_unix_ms: 1_004,
                    ..
                },
                ..
            } if invocation_id == "repair-invocation-1" && failure_code == "replay_failed"
        ));
        assert!(
            failed
                .apply(
                    RepairEvent::OriginalReplayFailed {
                        invocation_id,
                        failure_code: "replayed_twice".into(),
                        failure_message: "a settled replay cannot be settled twice".into(),
                    },
                    1_005,
                    policy,
                )
                .is_err()
        );
    }

    #[test]
    fn forbidden_original_replay_contracts_never_become_pending() {
        let policy = RepairRetryPolicy::standard();
        let never_replay = deploy_record(
            &receipt_record(
                "repair-never-replay",
                IdempotencyBehavior::Natural,
                InterruptionPolicy::NeverResume,
            ),
            "deputy-never-replay",
        );
        assert!(matches!(
            never_replay.state,
            RepairState::Resolved {
                original_replay: OriginalInvocationReplayState::NotApplicable,
                ..
            }
        ));
        assert!(
            never_replay
                .apply(
                    RepairEvent::OriginalReplaySucceeded {
                        invocation_id: "repair-invocation-1".into(),
                        output_sha256: "a".repeat(64),
                    },
                    1_004,
                    policy,
                )
                .is_err()
        );

        let not_applicable = deploy_record(
            &system_record("eevee.application.open"),
            "deputy-not-applicable",
        );
        assert!(matches!(
            not_applicable.state,
            RepairState::Resolved {
                original_replay: OriginalInvocationReplayState::NotApplicable,
                ..
            }
        ));
        assert!(
            not_applicable
                .apply(
                    RepairEvent::OriginalReplayFailed {
                        invocation_id: "repair-invocation-1".into(),
                        failure_code: "must_not_replay".into(),
                        failure_message: "system failures have no invocation to replay".into(),
                    },
                    1_004,
                    policy,
                )
                .is_err()
        );
    }

    #[test]
    fn legacy_resolved_record_defaults_to_non_replaying() {
        let policy = RepairRetryPolicy::standard();
        let resolved = deploy_record(
            &receipt_record(
                "repair-legacy-resolved",
                IdempotencyBehavior::Natural,
                InterruptionPolicy::ResumeAutomatically,
            ),
            "deputy-legacy-resolved",
        );
        assert!(matches!(
            resolved.state,
            RepairState::Resolved {
                original_replay: OriginalInvocationReplayState::Pending,
                ..
            }
        ));

        let mut persisted = serde_json::to_value(resolved).unwrap();
        persisted["state"]
            .as_object_mut()
            .unwrap()
            .remove("original_replay");
        let legacy: RepairRecord = serde_json::from_value(persisted).unwrap();
        legacy.validate().unwrap();
        assert!(matches!(
            legacy.state,
            RepairState::Resolved {
                original_replay: OriginalInvocationReplayState::NotApplicable,
                ..
            }
        ));
        assert!(
            legacy
                .apply(
                    RepairEvent::OriginalReplaySucceeded {
                        invocation_id: "repair-invocation-1".into(),
                        output_sha256: "a".repeat(64),
                    },
                    1_004,
                    policy,
                )
                .is_err()
        );
    }

    #[test]
    fn private_atomic_sidecar_round_trips_and_rejects_stale_generation() {
        let directory = tempfile::tempdir().unwrap().path().join("repairs");
        let policy = RepairRetryPolicy::standard();
        let record = system_record("eevee.application.open");
        let path = create(&directory, &record).unwrap();
        assert_eq!(
            load_for_id(&directory, "repair-1").unwrap().unwrap().record,
            record
        );

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&directory).unwrap().permissions().mode() & 0o777,
                0o700
            );
            assert_eq!(
                fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }

        let running = transition(
            &directory,
            "repair-1",
            0,
            RepairEvent::StartAttempt {
                job_id: "deputy-sidecar-1".into(),
            },
            1_001,
            policy,
        )
        .unwrap();
        assert_eq!(running.generation, 1);
        assert!(
            transition(
                &directory,
                "repair-1",
                0,
                RepairEvent::AttemptFailed {
                    job_id: "deputy-sidecar-1".into(),
                    failure_code: "stale".into(),
                    failure_message: "a stale writer must not replace generation one".into(),
                },
                1_002,
                policy,
            )
            .unwrap_err()
            .contains("generation changed")
        );
        assert_eq!(scan(&directory).valid.len(), 1);
        assert!(scan(&directory).malformed.is_empty());
        assert!(fs::read_dir(&directory).unwrap().all(|entry| {
            let name = entry.unwrap().file_name();
            let name = name.to_string_lossy();
            !name.ends_with(".tmp")
        }));
    }

    #[cfg(unix)]
    #[test]
    fn stale_persistent_lock_file_is_reused() {
        let directory = tempfile::tempdir().unwrap().path().join("repairs");
        prepare_directory(&directory).unwrap();
        let stale_lock = lock_path(&directory, "repair-1").unwrap();
        fs::write(&stale_lock, b"stale process marker").unwrap();

        let record = system_record("eevee.application.open");
        create(&directory, &record).unwrap();
        assert!(stale_lock.exists());

        let running = transition(
            &directory,
            "repair-1",
            0,
            RepairEvent::StartAttempt {
                job_id: "deputy-after-stale-lock".into(),
            },
            1_001,
            RepairRetryPolicy::standard(),
        )
        .unwrap();
        assert!(matches!(
            running.state,
            RepairState::Running {
                ref job_id,
                ..
            } if job_id == "deputy-after-stale-lock"
        ));
    }

    #[test]
    fn corrupted_lane_is_rejected_on_restart() {
        let mut record = system_record("eevee.agent.dispatch");
        record.state = RepairState::Ready {
            lane: RepairLane::Worker,
        };
        assert!(record.validate().unwrap_err().contains("unsafe"));
    }
}
