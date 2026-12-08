//! Provider-neutral contracts for bounded, durable worker execution.
//!
//! These types deliberately contain no provider request payloads, raw credentials,
//! or runtime handles. The runtime owns execution and persistence; workers only
//! receive the explicitly scoped task contract.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    ApprovalRequirement, EvidenceId, EvidenceRecord, GoalId, IdempotencyBehavior,
    InterruptionPolicy, MaterialChange, StepId, SuccessCriterion, VerifierReference,
};

pub const AGENT_EXECUTION_SCHEMA_VERSION: u16 = 1;
pub const MAX_AGENT_CAPABILITIES: usize = 64;
pub const MAX_AGENT_CONTEXT_REFERENCES: usize = 64;
pub const MAX_AGENT_SUCCESS_CRITERIA: usize = 32;
pub const MAX_AGENT_ATTEMPTS: u8 = 8;
pub const MAX_AGENT_DELEGATION_DEPTH: u8 = 8;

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

identifier!(AgentTaskId);
identifier!(AgentExecutionId);
identifier!(AgentExecutionAttemptId);
identifier!(WorkerId);

fn validate_identifier(label: &str, value: &str) -> Result<(), String> {
    if value.is_empty()
        || value.len() > 160
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b':'))
    {
        return Err(format!("{label} must be 1-160 ASCII identifier characters"));
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentExecutionStatus {
    Queued,
    Running,
    Verifying,
    AwaitingApproval,
    Blocked,
    Failed,
    Completed,
    Cancelled,
    Interrupted,
}

impl AgentExecutionStatus {
    pub fn is_active(self) -> bool {
        matches!(self, Self::Running | Self::Verifying)
    }

    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Failed | Self::Completed | Self::Cancelled)
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentAttemptStatus {
    Running,
    Verifying,
    Failed,
    Completed,
    TimedOut,
    Cancelled,
    Interrupted,
}

impl AgentAttemptStatus {
    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            Self::Failed | Self::Completed | Self::TimedOut | Self::Cancelled | Self::Interrupted
        )
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum WorkerAvailability {
    Available,
    Degraded { reason: String },
    Unavailable { reason: String, permanent: bool },
}

impl WorkerAvailability {
    pub fn may_start(&self) -> bool {
        matches!(self, Self::Available | Self::Degraded { .. })
    }

    pub fn validate(&self) -> Result<(), String> {
        match self {
            Self::Available => Ok(()),
            Self::Degraded { reason } | Self::Unavailable { reason, .. }
                if reason.trim().is_empty() =>
            {
                Err("Non-available worker status requires a reason".into())
            }
            _ => Ok(()),
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentDataClassification {
    Public,
    OwnerPrivate,
    Sensitive,
    Secret,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WorkerProcessingScope {
    LocalOnly,
    ExternalProvider { provider_reference: String },
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct WorkerPrivacyPolicy {
    pub processing_scope: WorkerProcessingScope,
    pub maximum_classification: AgentDataClassification,
    pub persists_provider_content: bool,
}

impl WorkerPrivacyPolicy {
    pub fn validate(&self) -> Result<(), String> {
        if let WorkerProcessingScope::ExternalProvider { provider_reference } =
            &self.processing_scope
        {
            validate_identifier("Provider reference", provider_reference)?;
            if self.maximum_classification > AgentDataClassification::OwnerPrivate {
                return Err(
                    "External workers cannot be registered for sensitive or secret data".into(),
                );
            }
            if self.persists_provider_content {
                return Err(
                    "External worker provider content cannot be persisted by the orchestrator"
                        .into(),
                );
            }
        }
        Ok(())
    }

    pub fn permits(&self, classification: AgentDataClassification) -> bool {
        classification <= self.maximum_classification
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum CostAccounting {
    Metered {
        currency: String,
        accrued_microunits: u64,
    },
    Unavailable {
        reason: String,
    },
}

impl CostAccounting {
    pub fn validate(&self) -> Result<(), String> {
        match self {
            Self::Metered { currency, .. } if currency.trim().is_empty() => {
                Err("Metered cost accounting requires a currency".into())
            }
            Self::Unavailable { reason } if reason.trim().is_empty() => {
                Err("Unavailable cost accounting requires an honest reason".into())
            }
            _ => Ok(()),
        }
    }

    pub fn accrued_microunits(&self) -> Option<u64> {
        match self {
            Self::Metered {
                accrued_microunits, ..
            } => Some(*accrued_microunits),
            Self::Unavailable { .. } => None,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum WorkerCostTracking {
    Metered { currency: String },
    Unavailable { reason: String },
}

impl WorkerCostTracking {
    pub fn validate(&self) -> Result<(), String> {
        match self {
            Self::Metered { currency } if currency.trim().is_empty() => {
                Err("Worker cost tracking requires a currency".into())
            }
            Self::Unavailable { reason } if reason.trim().is_empty() => {
                Err("Unavailable worker cost tracking requires a reason".into())
            }
            _ => Ok(()),
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct AgentExecutionBudget {
    pub max_wall_clock_ms: u64,
    pub max_tool_calls: u32,
    pub max_output_bytes: u64,
    pub max_cost_microunits: Option<u64>,
    pub cost_currency: Option<String>,
}

impl AgentExecutionBudget {
    pub fn validate(&self) -> Result<(), String> {
        if self.max_wall_clock_ms == 0 || self.max_output_bytes == 0 {
            return Err("Agent wall-clock and output budgets must be greater than zero".into());
        }
        if self.max_cost_microunits.is_some()
            != self
                .cost_currency
                .as_deref()
                .is_some_and(|currency| !currency.trim().is_empty())
        {
            return Err(
                "A monetary budget requires both max_cost_microunits and cost_currency".into(),
            );
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct WorkerBudgetLimits {
    pub max_wall_clock_ms: u64,
    pub max_tool_calls: u32,
    pub max_output_bytes: u64,
    pub max_cost_microunits: Option<u64>,
}

impl WorkerBudgetLimits {
    pub fn validate(&self) -> Result<(), String> {
        if self.max_wall_clock_ms == 0 || self.max_output_bytes == 0 {
            return Err("Worker wall-clock and output limits must be greater than zero".into());
        }
        Ok(())
    }

    pub fn permits(&self, budget: &AgentExecutionBudget) -> bool {
        budget.max_wall_clock_ms <= self.max_wall_clock_ms
            && budget.max_tool_calls <= self.max_tool_calls
            && budget.max_output_bytes <= self.max_output_bytes
            && match (budget.max_cost_microunits, self.max_cost_microunits) {
                (None, _) => true,
                (Some(requested), Some(maximum)) => requested <= maximum,
                (Some(_), None) => false,
            }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct AgentRetryPolicy {
    pub max_attempts: u8,
    pub requires_material_change: bool,
    #[serde(default)]
    pub retryable_failure_codes: Vec<String>,
}

impl AgentRetryPolicy {
    pub fn validate(&self) -> Result<(), String> {
        if self.max_attempts == 0 || self.max_attempts > MAX_AGENT_ATTEMPTS {
            return Err(format!(
                "Agent retry policy must allow 1-{MAX_AGENT_ATTEMPTS} attempts"
            ));
        }
        if !self.requires_material_change {
            return Err("Agent retries must require a materially changed approach".into());
        }
        if self
            .retryable_failure_codes
            .iter()
            .any(|code| code.trim().is_empty())
        {
            return Err("Retryable failure codes cannot be empty".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct WorkerDescriptor {
    pub schema_version: u16,
    pub id: WorkerId,
    pub version: String,
    pub description: String,
    pub capabilities: Vec<String>,
    pub availability: WorkerAvailability,
    pub privacy: WorkerPrivacyPolicy,
    pub approval_requirement: ApprovalRequirement,
    pub budget_limits: WorkerBudgetLimits,
    pub default_timeout_ms: u64,
    pub maximum_timeout_ms: u64,
    pub retry_policy: AgentRetryPolicy,
    pub idempotency: IdempotencyBehavior,
    pub resume_policy: InterruptionPolicy,
    pub verifier: VerifierReference,
    pub cost_tracking: WorkerCostTracking,
    #[serde(default)]
    pub required_credentials: Vec<String>,
    #[serde(default)]
    pub required_dependencies: Vec<String>,
}

impl WorkerDescriptor {
    pub fn validate(&self) -> Result<(), String> {
        if self.schema_version != AGENT_EXECUTION_SCHEMA_VERSION {
            return Err(format!(
                "Unsupported worker descriptor schema version {}",
                self.schema_version
            ));
        }
        validate_identifier("WorkerId", self.id.as_str())?;
        for (label, value) in [
            ("Worker version", self.version.as_str()),
            ("Worker description", self.description.as_str()),
        ] {
            if value.trim().is_empty() {
                return Err(format!("{label} cannot be empty"));
            }
        }
        if self.capabilities.is_empty() || self.capabilities.len() > MAX_AGENT_CAPABILITIES {
            return Err(format!(
                "Worker must declare 1-{MAX_AGENT_CAPABILITIES} capabilities"
            ));
        }
        let mut capabilities = std::collections::BTreeSet::new();
        for capability in &self.capabilities {
            validate_identifier("Worker capability", capability)?;
            if !capabilities.insert(capability) {
                return Err(format!("Duplicate worker capability '{capability}'"));
            }
        }
        self.availability.validate()?;
        self.privacy.validate()?;
        self.budget_limits.validate()?;
        self.retry_policy.validate()?;
        self.verifier.validate()?;
        self.cost_tracking.validate()?;
        match (&self.cost_tracking, self.budget_limits.max_cost_microunits) {
            (WorkerCostTracking::Metered { .. }, None) => {
                return Err("A metered worker requires an enforceable maximum cost".into());
            }
            (WorkerCostTracking::Unavailable { .. }, Some(_)) => {
                return Err(
                    "A worker without cost accounting cannot claim a monetary limit".into(),
                );
            }
            _ => {}
        }
        if self.default_timeout_ms == 0
            || self.maximum_timeout_ms == 0
            || self.default_timeout_ms > self.maximum_timeout_ms
            || self.maximum_timeout_ms > self.budget_limits.max_wall_clock_ms
        {
            return Err(
                "Worker timeout must be positive, ordered, and within its wall-clock limit".into(),
            );
        }
        if self.resume_policy == InterruptionPolicy::ResumeAutomatically
            && self.idempotency == IdempotencyBehavior::None
        {
            return Err("Automatic worker recovery requires idempotency".into());
        }
        for reference in self
            .required_credentials
            .iter()
            .chain(self.required_dependencies.iter())
        {
            validate_identifier("Credential or dependency reference", reference)?;
        }
        Ok(())
    }

    pub fn supports(&self, capability: &str) -> bool {
        self.capabilities
            .iter()
            .any(|candidate| candidate == capability)
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AgentContextReference {
    Memory { memory_id: String, revision: u32 },
    Artifact { locator: String, digest: String },
    GoalEvidence { evidence_id: EvidenceId },
    RuntimeSnapshot { snapshot_id: String },
}

impl AgentContextReference {
    pub fn validate(&self) -> Result<(), String> {
        match self {
            Self::Memory {
                memory_id,
                revision,
            } => {
                validate_identifier("Memory reference", memory_id)?;
                if *revision == 0 {
                    return Err("Memory reference revision must be greater than zero".into());
                }
            }
            Self::Artifact { locator, digest } => {
                if locator.trim().is_empty() || digest.trim().is_empty() {
                    return Err("Artifact context requires a locator and digest".into());
                }
            }
            Self::GoalEvidence { evidence_id } => {
                validate_identifier("EvidenceId", evidence_id.as_str())?;
            }
            Self::RuntimeSnapshot { snapshot_id } => {
                validate_identifier("Runtime snapshot", snapshot_id)?;
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AgentTask {
    pub schema_version: u16,
    pub id: AgentTaskId,
    pub goal_id: GoalId,
    pub step_id: StepId,
    pub worker_id: WorkerId,
    pub required_capability: String,
    pub objective: String,
    pub success_criteria: Vec<SuccessCriterion>,
    pub input: Value,
    #[serde(default)]
    pub context_references: Vec<AgentContextReference>,
    pub data_classification: AgentDataClassification,
    pub approval_required: bool,
    pub budget: AgentExecutionBudget,
    pub timeout_ms: u64,
    pub idempotency_key: String,
    pub parent_execution_id: Option<AgentExecutionId>,
    pub delegation_depth: u8,
    pub max_delegation_depth: u8,
    pub recovery_valid_for_ms: u64,
    pub created_at_unix_ms: u64,
}

impl AgentTask {
    pub fn validate(&self) -> Result<(), String> {
        if self.schema_version != AGENT_EXECUTION_SCHEMA_VERSION {
            return Err(format!(
                "Unsupported agent task schema version {}",
                self.schema_version
            ));
        }
        validate_identifier("AgentTaskId", self.id.as_str())?;
        validate_identifier("GoalId", self.goal_id.as_str())?;
        validate_identifier("StepId", self.step_id.as_str())?;
        validate_identifier("WorkerId", self.worker_id.as_str())?;
        validate_identifier("Agent capability", &self.required_capability)?;
        if self.objective.trim().is_empty() {
            return Err("Agent task objective cannot be empty".into());
        }
        validate_secret_safe_text(&self.objective)?;
        if self.success_criteria.is_empty()
            || self.success_criteria.len() > MAX_AGENT_SUCCESS_CRITERIA
        {
            return Err(format!(
                "Agent task requires 1-{MAX_AGENT_SUCCESS_CRITERIA} success criteria"
            ));
        }
        let mut criterion_ids = std::collections::BTreeSet::new();
        for criterion in &self.success_criteria {
            criterion.validate()?;
            if !criterion_ids.insert(criterion.id.clone()) {
                return Err(format!(
                    "Duplicate agent task success criterion '{}'",
                    criterion.id
                ));
            }
        }
        if !self.input.is_object() {
            return Err("Agent task input must be a typed JSON object".into());
        }
        validate_secret_safe_value(&self.input)?;
        if self.context_references.len() > MAX_AGENT_CONTEXT_REFERENCES {
            return Err(format!(
                "Agent task cannot contain more than {MAX_AGENT_CONTEXT_REFERENCES} context references"
            ));
        }
        for reference in &self.context_references {
            reference.validate()?;
        }
        self.budget.validate()?;
        if self.timeout_ms == 0 || self.timeout_ms > self.budget.max_wall_clock_ms {
            return Err("Agent timeout must be positive and within its wall-clock budget".into());
        }
        validate_identifier("Agent idempotency key", &self.idempotency_key)?;
        if self.delegation_depth > self.max_delegation_depth
            || self.max_delegation_depth > MAX_AGENT_DELEGATION_DEPTH
        {
            return Err("Agent task exceeds its bounded delegation depth".into());
        }
        if (self.delegation_depth == 0) != self.parent_execution_id.is_none() {
            return Err(
                "Delegated tasks require a parent execution and root tasks cannot claim one".into(),
            );
        }
        if self.recovery_valid_for_ms == 0 || self.created_at_unix_ms == 0 {
            return Err("Agent task requires a recovery lifetime and creation timestamp".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct AgentResourceUsage {
    pub wall_clock_ms: u64,
    pub tool_calls: u32,
    pub output_bytes: u64,
    pub cost: CostAccounting,
}

impl Default for AgentResourceUsage {
    fn default() -> Self {
        Self {
            wall_clock_ms: 0,
            tool_calls: 0,
            output_bytes: 0,
            cost: CostAccounting::Unavailable {
                reason: "Worker usage has not been reported".into(),
            },
        }
    }
}

impl AgentResourceUsage {
    pub fn validate(&self) -> Result<(), String> {
        self.cost.validate()
    }

    pub fn exceeds(&self, budget: &AgentExecutionBudget) -> Option<&'static str> {
        if self.wall_clock_ms > budget.max_wall_clock_ms {
            return Some("wall_clock");
        }
        if self.tool_calls > budget.max_tool_calls {
            return Some("tool_calls");
        }
        if self.output_bytes > budget.max_output_bytes {
            return Some("output_bytes");
        }
        if let Some(maximum) = budget.max_cost_microunits
            && match &self.cost {
                CostAccounting::Metered {
                    accrued_microunits, ..
                } => *accrued_microunits > maximum,
                _ => true,
            }
        {
            return Some("cost");
        }
        None
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AgentWorkerResult {
    pub summary: String,
    pub output: Value,
    pub usage: AgentResourceUsage,
    pub completed_at_unix_ms: u64,
}

impl AgentWorkerResult {
    pub fn validate(&self) -> Result<(), String> {
        if self.summary.trim().is_empty() {
            return Err("Agent worker result requires a summary".into());
        }
        if !self.output.is_object() {
            return Err("Agent worker output must be a typed JSON object".into());
        }
        validate_secret_safe_text(&self.summary)?;
        validate_secret_safe_value(&self.output)?;
        self.usage.validate()
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct AgentExecutionFailure {
    pub code: String,
    pub message: String,
    pub retryable: bool,
}

impl AgentExecutionFailure {
    pub fn validate(&self) -> Result<(), String> {
        validate_identifier("Agent failure code", &self.code)?;
        if self.message.trim().is_empty() {
            return Err("Agent failure requires a message".into());
        }
        validate_secret_safe_text(&self.message)
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct AgentExecutionBlocker {
    pub code: String,
    pub message: String,
    pub smallest_owner_action: Option<String>,
    pub recorded_at_unix_ms: u64,
}

impl AgentExecutionBlocker {
    pub fn validate(&self) -> Result<(), String> {
        validate_identifier("Agent blocker code", &self.code)?;
        if self.message.trim().is_empty() || self.recorded_at_unix_ms == 0 {
            return Err("Agent blocker requires a message and timestamp".into());
        }
        validate_secret_safe_text(&self.message)?;
        if let Some(action) = self.smallest_owner_action.as_deref() {
            if action.trim().is_empty() {
                return Err("Owner action cannot be empty".into());
            }
            validate_secret_safe_text(action)?;
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct AgentApprovalReference {
    pub approval_id: String,
    pub action_digest: String,
    pub idempotency_key: String,
    pub expires_at_unix_ms: u64,
}

impl AgentApprovalReference {
    pub fn validate(&self) -> Result<(), String> {
        for (label, value) in [
            ("Approval id", self.approval_id.as_str()),
            ("Approval action digest", self.action_digest.as_str()),
            ("Approval idempotency key", self.idempotency_key.as_str()),
        ] {
            if value.trim().is_empty() {
                return Err(format!("{label} cannot be empty"));
            }
        }
        if self.expires_at_unix_ms == 0 {
            return Err("Approval reference requires an expiration".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentRecoveryDisposition {
    ResumeQueued,
    VerifyBeforeResume,
    RenewApproval,
    NoLongerValid,
    PermanentlyFailed,
    ManualIntervention,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct AgentRecoveryRecord {
    pub disposition: AgentRecoveryDisposition,
    pub reason: String,
    pub recovered_at_unix_ms: u64,
}

impl AgentRecoveryRecord {
    pub fn validate(&self) -> Result<(), String> {
        if self.reason.trim().is_empty() || self.recovered_at_unix_ms == 0 {
            return Err("Recovery records require a reason and timestamp".into());
        }
        validate_secret_safe_text(&self.reason)
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct AgentExecutionAttempt {
    pub id: AgentExecutionAttemptId,
    pub sequence: u8,
    pub worker_id: WorkerId,
    pub worker_version: String,
    pub approach_fingerprint: String,
    pub material_change: Option<MaterialChange>,
    pub status: AgentAttemptStatus,
    pub result: Option<AgentWorkerResult>,
    pub failure: Option<AgentExecutionFailure>,
    #[serde(default)]
    pub evidence_ids: Vec<EvidenceId>,
    pub started_at_unix_ms: u64,
    pub completed_at_unix_ms: Option<u64>,
}

impl AgentExecutionAttempt {
    pub fn validate(&self) -> Result<(), String> {
        validate_identifier("AgentExecutionAttemptId", self.id.as_str())?;
        validate_identifier("WorkerId", self.worker_id.as_str())?;
        if self.sequence == 0
            || self.worker_version.trim().is_empty()
            || self.approach_fingerprint.trim().is_empty()
            || self.started_at_unix_ms == 0
        {
            return Err("Agent attempt requires a sequence, fingerprint, and start time".into());
        }
        if self.status.is_terminal() != self.completed_at_unix_ms.is_some() {
            return Err("Agent attempt terminal state and completion time are inconsistent".into());
        }
        if self
            .completed_at_unix_ms
            .is_some_and(|completed| completed < self.started_at_unix_ms)
        {
            return Err("Agent attempt completion predates its start".into());
        }
        if let Some(change) = &self.material_change {
            change.validate()?;
        }
        if let Some(result) = &self.result {
            result.validate()?;
        }
        if let Some(failure) = &self.failure {
            failure.validate()?;
        }
        if self.status == AgentAttemptStatus::Completed
            && self.result.is_none()
            && self.evidence_ids.is_empty()
        {
            return Err(
                "Completed agent attempt requires a worker result or direct recovery evidence"
                    .into(),
            );
        }
        if matches!(
            self.status,
            AgentAttemptStatus::Failed | AgentAttemptStatus::TimedOut
        ) && self.failure.is_none()
        {
            return Err("Failed and timed-out attempts require a structured failure".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct AgentExecutionEvent {
    pub status: AgentExecutionStatus,
    pub code: String,
    pub summary: String,
    pub occurred_at_unix_ms: u64,
}

impl AgentExecutionEvent {
    pub fn validate(&self) -> Result<(), String> {
        validate_identifier("Agent event code", &self.code)?;
        if self.summary.trim().is_empty() || self.occurred_at_unix_ms == 0 {
            return Err("Agent event requires a summary and timestamp".into());
        }
        validate_secret_safe_text(&self.summary)
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AgentExecutionRecord {
    pub schema_version: u16,
    pub id: AgentExecutionId,
    pub task: AgentTask,
    pub worker_version: String,
    pub max_attempts: u8,
    pub status: AgentExecutionStatus,
    #[serde(default)]
    pub attempts: Vec<AgentExecutionAttempt>,
    pub current_attempt_id: Option<AgentExecutionAttemptId>,
    pub approval: Option<AgentApprovalReference>,
    pub blocker: Option<AgentExecutionBlocker>,
    pub failure: Option<AgentExecutionFailure>,
    #[serde(default)]
    pub evidence: Vec<EvidenceRecord>,
    #[serde(default)]
    pub recovery_history: Vec<AgentRecoveryRecord>,
    #[serde(default)]
    pub event_history: Vec<AgentExecutionEvent>,
    pub usage: AgentResourceUsage,
    pub created_at_unix_ms: u64,
    pub updated_at_unix_ms: u64,
    pub completed_at_unix_ms: Option<u64>,
}

impl AgentExecutionRecord {
    pub fn validate(&self) -> Result<(), String> {
        if self.schema_version != AGENT_EXECUTION_SCHEMA_VERSION {
            return Err(format!(
                "Unsupported agent execution schema version {}",
                self.schema_version
            ));
        }
        validate_identifier("AgentExecutionId", self.id.as_str())?;
        self.task.validate()?;
        if self.worker_version.trim().is_empty()
            || self.max_attempts == 0
            || self.max_attempts > MAX_AGENT_ATTEMPTS
            || self.created_at_unix_ms == 0
            || self.updated_at_unix_ms < self.created_at_unix_ms
        {
            return Err("Agent execution requires a worker version and valid timestamps".into());
        }
        if self.status.is_terminal() != self.completed_at_unix_ms.is_some() {
            return Err(
                "Agent execution terminal state and completion time are inconsistent".into(),
            );
        }
        if self
            .completed_at_unix_ms
            .is_some_and(|completed| completed < self.created_at_unix_ms)
        {
            return Err("Agent execution completion predates its creation".into());
        }
        let mut attempt_ids = std::collections::BTreeSet::new();
        for attempt in &self.attempts {
            attempt.validate()?;
            if !attempt_ids.insert(attempt.id.clone()) {
                return Err(format!("Duplicate agent attempt '{}'", attempt.id));
            }
        }
        if self.attempts.len() > usize::from(self.max_attempts) {
            return Err("Agent execution attempt history exceeds its fixed limit".into());
        }
        if self
            .current_attempt_id
            .as_ref()
            .is_some_and(|id| !attempt_ids.contains(id))
        {
            return Err("Current agent attempt does not exist".into());
        }
        if let Some(approval) = &self.approval {
            approval.validate()?;
        }
        if let Some(blocker) = &self.blocker {
            blocker.validate()?;
        }
        if let Some(failure) = &self.failure {
            failure.validate()?;
        }
        for evidence in &self.evidence {
            evidence.validate()?;
            if evidence.goal_id != self.task.goal_id
                || evidence.step_id.as_ref() != Some(&self.task.step_id)
            {
                return Err("Agent evidence must bind the task goal and step".into());
            }
        }
        for recovery in &self.recovery_history {
            recovery.validate()?;
        }
        for event in &self.event_history {
            event.validate()?;
        }
        self.usage.validate()?;
        if self.status == AgentExecutionStatus::Completed
            && !self
                .task
                .success_criteria
                .iter()
                .all(|criterion| self.evidence.iter().any(|item| item.satisfies(criterion)))
        {
            return Err("Completed agent execution lacks verified criterion evidence".into());
        }
        Ok(())
    }
}

pub fn validate_secret_safe_value(value: &Value) -> Result<(), String> {
    fn walk(value: &Value) -> Result<(), String> {
        match value {
            Value::Object(fields) => {
                for (key, value) in fields {
                    let normalized = key.to_ascii_lowercase();
                    if [
                        "api_key",
                        "apikey",
                        "access_token",
                        "refresh_token",
                        "authorization",
                        "password",
                        "private_key",
                        "client_secret",
                        "provider_payload",
                        "provider_response",
                        "raw_response",
                        "raw_request",
                        "request_headers",
                        "response_headers",
                    ]
                    .iter()
                    .any(|sensitive| normalized.contains(sensitive))
                    {
                        return Err(
                            "Agent contracts cannot contain raw credentials or raw provider payloads"
                                .into(),
                        );
                    }
                    walk(value)?;
                }
                Ok(())
            }
            Value::Array(values) => {
                for value in values {
                    walk(value)?;
                }
                Ok(())
            }
            Value::String(value) => validate_secret_safe_text(value),
            _ => Ok(()),
        }
    }
    walk(value)
}

pub fn validate_secret_safe_text(value: &str) -> Result<(), String> {
    let normalized = value.to_ascii_lowercase();
    let looks_like_bearer = normalized.contains("bearer ")
        || normalized.contains("authorization:")
        || normalized.contains("private key-----");
    let looks_like_known_token = value
        .split(|character: char| character.is_whitespace() || matches!(character, '"' | '\''))
        .any(|part| {
            (part.starts_with("sk-") || part.starts_with("xox"))
                && part.len() >= 20
                && part.chars().all(|character| {
                    character.is_ascii_alphanumeric() || matches!(character, '-' | '_')
                })
        });
    if looks_like_bearer || looks_like_known_token {
        Err("Agent contracts cannot contain raw credentials or provider secrets".into())
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CriterionId, EvidenceExpectation, EvidenceKind};
    use serde_json::json;

    fn verifier() -> VerifierReference {
        VerifierReference {
            id: "eevee.agent.test-verifier".into(),
            version: "1.0.0".into(),
        }
    }

    fn descriptor() -> WorkerDescriptor {
        WorkerDescriptor {
            schema_version: AGENT_EXECUTION_SCHEMA_VERSION,
            id: WorkerId::new("eevee.worker.local-read").unwrap(),
            version: "1.0.0".into(),
            description: "Read one local runtime projection".into(),
            capabilities: vec!["runtime.inspect".into()],
            availability: WorkerAvailability::Available,
            privacy: WorkerPrivacyPolicy {
                processing_scope: WorkerProcessingScope::LocalOnly,
                maximum_classification: AgentDataClassification::Sensitive,
                persists_provider_content: false,
            },
            approval_requirement: ApprovalRequirement::Never,
            budget_limits: WorkerBudgetLimits {
                max_wall_clock_ms: 10_000,
                max_tool_calls: 2,
                max_output_bytes: 4_096,
                max_cost_microunits: None,
            },
            default_timeout_ms: 1_000,
            maximum_timeout_ms: 5_000,
            retry_policy: AgentRetryPolicy {
                max_attempts: 2,
                requires_material_change: true,
                retryable_failure_codes: vec!["transient".into()],
            },
            idempotency: IdempotencyBehavior::Natural,
            resume_policy: InterruptionPolicy::ResumeAutomatically,
            verifier: verifier(),
            cost_tracking: WorkerCostTracking::Unavailable {
                reason: "Local worker does not incur provider cost".into(),
            },
            required_credentials: Vec::new(),
            required_dependencies: vec!["eevee-runtime".into()],
        }
    }

    fn task() -> AgentTask {
        AgentTask {
            schema_version: AGENT_EXECUTION_SCHEMA_VERSION,
            id: AgentTaskId::new("task-1").unwrap(),
            goal_id: GoalId::new("goal-1").unwrap(),
            step_id: StepId::new("step-1").unwrap(),
            worker_id: descriptor().id,
            required_capability: "runtime.inspect".into(),
            objective: "Inspect the durable runtime projection".into(),
            success_criteria: vec![SuccessCriterion {
                id: CriterionId::new("criterion-1").unwrap(),
                description: "Runtime projection was independently verified".into(),
                evidence_kind: EvidenceKind::TestResult,
                verifier: verifier(),
                expectation: EvidenceExpectation::PredicatePassed {
                    check_id: "runtime-ready".into(),
                },
            }],
            input: json!({"projection":"runtime"}),
            context_references: vec![AgentContextReference::RuntimeSnapshot {
                snapshot_id: "snapshot-1".into(),
            }],
            data_classification: AgentDataClassification::OwnerPrivate,
            approval_required: false,
            budget: AgentExecutionBudget {
                max_wall_clock_ms: 5_000,
                max_tool_calls: 1,
                max_output_bytes: 2_048,
                max_cost_microunits: None,
                cost_currency: None,
            },
            timeout_ms: 1_000,
            idempotency_key: "task-1-v1".into(),
            parent_execution_id: None,
            delegation_depth: 0,
            max_delegation_depth: 2,
            recovery_valid_for_ms: 60_000,
            created_at_unix_ms: 100,
        }
    }

    #[test]
    fn worker_and_task_contracts_are_explicit_and_secret_safe() {
        descriptor().validate().unwrap();
        task().validate().unwrap();

        let mut leaked = task();
        leaked.input = json!({"api_key":"not-allowed"});
        assert!(leaked.validate().unwrap_err().contains("raw credentials"));
    }

    #[test]
    fn external_worker_privacy_fails_closed() {
        let mut worker = descriptor();
        worker.privacy = WorkerPrivacyPolicy {
            processing_scope: WorkerProcessingScope::ExternalProvider {
                provider_reference: "provider-account-1".into(),
            },
            maximum_classification: AgentDataClassification::Sensitive,
            persists_provider_content: false,
        };
        assert!(
            worker
                .validate()
                .unwrap_err()
                .contains("External workers cannot")
        );

        worker.privacy.maximum_classification = AgentDataClassification::OwnerPrivate;
        worker.privacy.persists_provider_content = true;
        assert!(
            worker
                .validate()
                .unwrap_err()
                .contains("cannot be persisted")
        );
    }

    #[test]
    fn automatic_resume_requires_idempotency() {
        let mut worker = descriptor();
        worker.idempotency = IdempotencyBehavior::None;
        assert!(
            worker
                .validate()
                .unwrap_err()
                .contains("requires idempotency")
        );
    }

    #[test]
    fn cost_accounting_never_silently_claims_a_value() {
        let usage = AgentResourceUsage::default();
        assert!(matches!(usage.cost, CostAccounting::Unavailable { .. }));
        assert_eq!(usage.cost.accrued_microunits(), None);

        let mut metered_without_cap = descriptor();
        metered_without_cap.cost_tracking = WorkerCostTracking::Metered {
            currency: "USD".into(),
        };
        assert!(
            metered_without_cap
                .validate()
                .unwrap_err()
                .contains("enforceable maximum cost")
        );
    }

    #[test]
    fn unknown_provider_fields_are_rejected() {
        let mut value = serde_json::to_value(task()).unwrap();
        value["provider_model"] = json!("provider-specific");
        assert!(serde_json::from_value::<AgentTask>(value).is_err());
    }
}
