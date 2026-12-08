use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::tools::{
    ApprovalRequirement, IdempotencyBehavior, InterruptionPolicy, ToolAuditBehavior,
    ToolAvailability, ToolDescriptor, ToolRetryPolicy, ToolRisk, ToolVerificationMethod,
};

pub const GOAL_EXECUTION_SCHEMA_VERSION: u16 = 1;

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

identifier!(GoalId);
identifier!(StepId);
identifier!(AttemptId);
identifier!(InvocationId);
identifier!(CriterionId);
identifier!(EvidenceId);
identifier!(BlockerId);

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
pub enum GoalStatus {
    Queued,
    Planning,
    Executing,
    Verifying,
    Completed,
    Blocked,
    Failed,
    AwaitingApproval,
    Cancelled,
}

impl GoalStatus {
    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Completed | Self::Failed | Self::Cancelled)
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StepStatus {
    Pending,
    Ready,
    Executing,
    Verifying,
    Completed,
    Blocked,
    Failed,
    AwaitingApproval,
    Interrupted,
    Cancelled,
}

impl StepStatus {
    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Completed | Self::Failed | Self::Cancelled)
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AttemptStatus {
    Running,
    Verifying,
    Verified,
    Failed,
    TimedOut,
    Interrupted,
    Cancelled,
}

impl AttemptStatus {
    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            Self::Verified | Self::Failed | Self::TimedOut | Self::Cancelled
        )
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct VerifierReference {
    pub id: String,
    pub version: String,
}

impl VerifierReference {
    pub fn validate(&self) -> Result<(), String> {
        if self.id.trim().is_empty() || self.version.trim().is_empty() {
            return Err("Verifier id and version cannot be empty".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceKind {
    ToolReceipt,
    RuntimeState,
    ProcessExit,
    FileDigest,
    ApiRoundTrip,
    ProviderReceipt,
    VisibleState,
    TestResult,
    Custom(String),
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum EvidenceExpectation {
    JsonEquals { expected: Value },
    DigestEquals { algorithm: String, digest: String },
    PredicatePassed { check_id: String },
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum EvidenceValue {
    Json { value: Value },
    Digest { algorithm: String, digest: String },
    Predicate { check_id: String, passed: bool },
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceVerdict {
    Verified,
    Rejected,
    Unverified,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceBasis {
    Direct,
    Inferred,
    Unverified,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct EvidenceConfidence {
    /// A provider-neutral confidence value from 0 (none) to 10,000 (certain).
    pub basis_points: u16,
    pub rationale: String,
}

impl EvidenceConfidence {
    pub fn validate(&self) -> Result<(), String> {
        if self.basis_points > 10_000 {
            return Err("Evidence confidence cannot exceed 10,000 basis points".into());
        }
        if self.rationale.trim().is_empty() {
            return Err("Evidence confidence requires a rationale".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum EvidenceReference {
    Artifact {
        locator: String,
        #[serde(default)]
        digest: Option<String>,
    },
    Process {
        process_id: u32,
        executable: String,
    },
    Log {
        source: String,
        locator: String,
    },
    Api {
        provider: String,
        reference_id: String,
    },
    Application {
        application_id: String,
        state_reference: String,
    },
}

impl EvidenceReference {
    pub fn validate(&self) -> Result<(), String> {
        let values: Vec<&str> = match self {
            Self::Artifact { locator, digest } => {
                let mut values = vec![locator.as_str()];
                if let Some(digest) = digest {
                    values.push(digest.as_str());
                }
                values
            }
            Self::Process {
                process_id,
                executable,
            } => {
                if *process_id == 0 {
                    return Err("Process evidence requires a non-zero process id".into());
                }
                vec![executable.as_str()]
            }
            Self::Log { source, locator } => vec![source.as_str(), locator.as_str()],
            Self::Api {
                provider,
                reference_id,
            } => vec![provider.as_str(), reference_id.as_str()],
            Self::Application {
                application_id,
                state_reference,
            } => vec![application_id.as_str(), state_reference.as_str()],
        };
        if values.iter().any(|value| value.trim().is_empty()) {
            return Err("Evidence references cannot contain empty identifiers".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct EvidenceVerificationResult {
    pub verdict: EvidenceVerdict,
    pub summary: String,
    pub checked_at_unix_ms: u64,
}

impl EvidenceVerificationResult {
    pub fn validate(&self) -> Result<(), String> {
        if self.summary.trim().is_empty() {
            return Err("Evidence verification requires a result summary".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum EvidenceSource {
    Tool {
        tool_id: String,
        tool_version: String,
        invocation_id: InvocationId,
    },
    Runtime {
        component: String,
        snapshot_id: String,
    },
    Test {
        suite: String,
        run_id: String,
    },
    Agent {
        agent_id: String,
        run_id: String,
    },
    OwnerApproval {
        approval_id: String,
    },
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct SuccessCriterion {
    pub id: CriterionId,
    pub description: String,
    pub evidence_kind: EvidenceKind,
    pub verifier: VerifierReference,
    pub expectation: EvidenceExpectation,
}

impl SuccessCriterion {
    pub fn validate(&self) -> Result<(), String> {
        validate_identifier("CriterionId", self.id.as_str())?;
        if self.description.trim().is_empty() {
            return Err("Success criterion description cannot be empty".into());
        }
        self.verifier.validate()?;
        match &self.expectation {
            EvidenceExpectation::JsonEquals { .. } => {}
            EvidenceExpectation::DigestEquals { algorithm, digest } => {
                if algorithm.trim().is_empty() || digest.trim().is_empty() {
                    return Err("Digest expectation requires an algorithm and digest".into());
                }
            }
            EvidenceExpectation::PredicatePassed { check_id } => {
                if check_id.trim().is_empty() {
                    return Err("Predicate expectation requires a check id".into());
                }
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct EvidenceRecord {
    pub id: EvidenceId,
    pub goal_id: GoalId,
    pub step_id: Option<StepId>,
    pub attempt_id: Option<AttemptId>,
    pub criterion_id: CriterionId,
    pub evidence_kind: EvidenceKind,
    pub verifier: VerifierReference,
    pub source: EvidenceSource,
    pub value: EvidenceValue,
    pub basis: EvidenceBasis,
    pub confidence: EvidenceConfidence,
    #[serde(default)]
    pub references: Vec<EvidenceReference>,
    pub observed_tool_result_summary: String,
    pub verdict: EvidenceVerdict,
    pub verification_result: EvidenceVerificationResult,
    pub recorded_at_unix_ms: u64,
    #[serde(default)]
    pub rejection_reason: Option<String>,
}

impl EvidenceRecord {
    pub fn validate(&self) -> Result<(), String> {
        validate_identifier("EvidenceId", self.id.as_str())?;
        validate_identifier("GoalId", self.goal_id.as_str())?;
        validate_identifier("CriterionId", self.criterion_id.as_str())?;
        if self.step_id.is_some() != self.attempt_id.is_some() {
            return Err("Step evidence must bind both step_id and attempt_id".into());
        }
        self.verifier.validate()?;
        self.confidence.validate()?;
        for reference in &self.references {
            reference.validate()?;
        }
        if self.observed_tool_result_summary.trim().is_empty() {
            return Err("Evidence requires an observed tool result summary".into());
        }
        self.verification_result.validate()?;
        if self.verification_result.verdict != self.verdict {
            return Err("Evidence verdict and verification result must match".into());
        }
        if self.verification_result.checked_at_unix_ms > self.recorded_at_unix_ms {
            return Err("Evidence cannot be recorded before verification completed".into());
        }
        if self.basis == EvidenceBasis::Direct && self.references.is_empty() {
            return Err(
                "Direct evidence requires an artifact, process, log, API, or application reference"
                    .into(),
            );
        }
        if self.verdict == EvidenceVerdict::Verified
            && (self.basis != EvidenceBasis::Direct || self.confidence.basis_points == 0)
        {
            return Err(
                "Verified completion evidence must be direct and have non-zero confidence".into(),
            );
        }
        if self.verdict == EvidenceVerdict::Rejected
            && self
                .rejection_reason
                .as_deref()
                .is_none_or(|reason| reason.trim().is_empty())
        {
            return Err("Rejected evidence requires a precise reason".into());
        }
        Ok(())
    }

    pub fn satisfies(&self, criterion: &SuccessCriterion) -> bool {
        if self.verdict != EvidenceVerdict::Verified
            || self.basis != EvidenceBasis::Direct
            || self.verification_result.verdict != EvidenceVerdict::Verified
            || self.criterion_id != criterion.id
            || self.evidence_kind != criterion.evidence_kind
            || self.verifier != criterion.verifier
        {
            return false;
        }
        matches!(
            (&criterion.expectation, &self.value),
            (
                EvidenceExpectation::JsonEquals { expected },
                EvidenceValue::Json { value }
            ) if value == expected
        ) || matches!(
            (&criterion.expectation, &self.value),
            (
                EvidenceExpectation::DigestEquals {
                    algorithm: expected_algorithm,
                    digest: expected_digest,
                },
                EvidenceValue::Digest { algorithm, digest }
            ) if algorithm == expected_algorithm && digest == expected_digest
        ) || matches!(
            (&criterion.expectation, &self.value),
            (
                EvidenceExpectation::PredicatePassed {
                    check_id: expected_check,
                },
                EvidenceValue::Predicate { check_id, passed: true }
            ) if check_id == expected_check
        )
    }
}

/// An immutable snapshot of the exact tool contract and arguments selected for a step.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct ToolAction {
    pub tool_id: String,
    pub tool_version: String,
    pub tool_name: String,
    pub server: String,
    pub arguments: Value,
    pub permission_scope: String,
    pub risk: ToolRisk,
    pub approval_requirement: ApprovalRequirement,
    pub idempotency: IdempotencyBehavior,
    pub idempotency_key: Option<String>,
    pub timeout_ms: u64,
    pub retry_policy: ToolRetryPolicy,
    pub verification: ToolVerificationMethod,
    pub audit_behavior: ToolAuditBehavior,
    pub availability: ToolAvailability,
    pub interruption_policy: InterruptionPolicy,
}

impl ToolAction {
    pub fn from_descriptor(
        descriptor: &ToolDescriptor,
        arguments: Value,
        idempotency_key: Option<String>,
    ) -> Result<Self, String> {
        descriptor.validate()?;
        if !descriptor.availability.is_available() {
            return Err(format!("Tool '{}' is unavailable", descriptor.name));
        }
        if descriptor.input_schema.get("type").and_then(Value::as_str) == Some("object")
            && !arguments.is_object()
        {
            return Err("Tool arguments must be a JSON object".into());
        }
        let action = Self {
            tool_id: descriptor.id.clone(),
            tool_version: descriptor.version.clone(),
            tool_name: descriptor.name.clone(),
            server: descriptor.server.clone(),
            arguments,
            permission_scope: descriptor.permission_scope.clone(),
            risk: descriptor.risk,
            approval_requirement: descriptor.approval_requirement,
            idempotency: descriptor.idempotency,
            idempotency_key,
            timeout_ms: descriptor.timeout_ms,
            retry_policy: descriptor.retry_policy.clone(),
            verification: descriptor.verification.clone(),
            audit_behavior: descriptor.audit_behavior,
            availability: descriptor.availability.clone(),
            interruption_policy: descriptor.interruption_policy,
        };
        action.validate()?;
        Ok(action)
    }

    pub fn validate(&self) -> Result<(), String> {
        for (label, value) in [
            ("tool id", self.tool_id.as_str()),
            ("tool version", self.tool_version.as_str()),
            ("tool name", self.tool_name.as_str()),
            ("permission scope", self.permission_scope.as_str()),
        ] {
            if value.trim().is_empty() {
                return Err(format!("{label} cannot be empty"));
            }
        }
        if !self.arguments.is_object() {
            return Err("Tool arguments must be a JSON object".into());
        }
        if self.timeout_ms == 0 || self.retry_policy.max_attempts == 0 {
            return Err("Tool timeout and maximum attempts must be greater than zero".into());
        }
        if !self.availability.is_available() {
            return Err("Unavailable tools cannot be planned".into());
        }
        match self.idempotency {
            IdempotencyBehavior::Keyed
                if self
                    .idempotency_key
                    .as_deref()
                    .is_none_or(|key| key.trim().is_empty()) =>
            {
                return Err("Keyed tools require a non-empty idempotency key".into());
            }
            IdempotencyBehavior::None if self.idempotency_key.is_some() => {
                return Err("Non-idempotent tools cannot claim an idempotency key".into());
            }
            _ => {}
        }
        if self.interruption_policy == InterruptionPolicy::ResumeAutomatically
            && self.idempotency == IdempotencyBehavior::None
        {
            return Err("Automatic interruption recovery requires idempotency".into());
        }
        Ok(())
    }

    pub fn signature(&self) -> Result<String, String> {
        canonical_json(&serde_json::json!({
            "tool_id": self.tool_id,
            "tool_version": self.tool_version,
            "tool_name": self.tool_name,
            "arguments": self.arguments,
            "permission_scope": self.permission_scope,
            "idempotency_key": self.idempotency_key,
        }))
    }

    pub fn approach_fingerprint(&self, context_fingerprint: &str) -> Result<String, String> {
        if context_fingerprint.trim().is_empty() {
            return Err("Execution context fingerprint cannot be empty".into());
        }
        Ok(format!(
            "{}|context={context_fingerprint}",
            self.signature()?
        ))
    }
}

fn canonical_json(value: &Value) -> Result<String, String> {
    fn write(value: &Value, output: &mut String) -> Result<(), String> {
        match value {
            Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {
                output.push_str(&serde_json::to_string(value).map_err(|error| error.to_string())?);
            }
            Value::Array(values) => {
                output.push('[');
                for (index, value) in values.iter().enumerate() {
                    if index > 0 {
                        output.push(',');
                    }
                    write(value, output)?;
                }
                output.push(']');
            }
            Value::Object(values) => {
                output.push('{');
                let mut entries: Vec<_> = values.iter().collect();
                entries.sort_unstable_by_key(|(key, _)| *key);
                for (index, (key, value)) in entries.into_iter().enumerate() {
                    if index > 0 {
                        output.push(',');
                    }
                    output
                        .push_str(&serde_json::to_string(key).map_err(|error| error.to_string())?);
                    output.push(':');
                    write(value, output)?;
                }
                output.push('}');
            }
        }
        Ok(())
    }

    let mut output = String::new();
    write(value, &mut output)?;
    Ok(output)
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct ToolInvocation {
    pub invocation_id: InvocationId,
    pub goal_id: GoalId,
    pub step_id: StepId,
    pub attempt_id: AttemptId,
    pub action: ToolAction,
    pub context_fingerprint: String,
    pub requested_at_unix_ms: u64,
}

impl ToolInvocation {
    pub fn validate(&self) -> Result<(), String> {
        validate_identifier("InvocationId", self.invocation_id.as_str())?;
        validate_identifier("GoalId", self.goal_id.as_str())?;
        validate_identifier("StepId", self.step_id.as_str())?;
        validate_identifier("AttemptId", self.attempt_id.as_str())?;
        self.action.validate()?;
        if self.context_fingerprint.trim().is_empty() {
            return Err("Execution context fingerprint cannot be empty".into());
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolInvocationOutcome {
    Succeeded,
    Failed,
    TimedOut,
    Cancelled,
    Interrupted,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureCategory {
    Input,
    Permission,
    Dependency,
    Environment,
    ToolUnavailable,
    Network,
    Authentication,
    ApplicationState,
    Verification,
    Timeout,
    Cancelled,
    Unknown,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ExecutionFailure {
    pub category: FailureCategory,
    pub code: String,
    pub message: String,
    pub retryable: bool,
}

impl ExecutionFailure {
    pub fn validate(&self) -> Result<(), String> {
        if self.code.trim().is_empty() || self.message.trim().is_empty() {
            return Err("Execution failures require a precise code and message".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct ToolInvocationReceipt {
    pub invocation_id: InvocationId,
    pub outcome: ToolInvocationOutcome,
    pub output: Option<Value>,
    pub failure: Option<ExecutionFailure>,
    pub started_at_unix_ms: u64,
    pub completed_at_unix_ms: u64,
    #[serde(default)]
    pub provider_receipt_id: Option<String>,
}

impl ToolInvocationReceipt {
    pub fn validate(&self) -> Result<(), String> {
        validate_identifier("InvocationId", self.invocation_id.as_str())?;
        if self.completed_at_unix_ms < self.started_at_unix_ms {
            return Err("Tool receipt completion predates its start".into());
        }
        match self.outcome {
            ToolInvocationOutcome::Succeeded if self.failure.is_some() => {
                return Err("Successful tool receipts cannot contain a failure".into());
            }
            ToolInvocationOutcome::Failed | ToolInvocationOutcome::TimedOut
                if self.failure.is_none() =>
            {
                return Err("Failed and timed-out tool receipts require a failure".into());
            }
            _ => {}
        }
        if let Some(failure) = &self.failure {
            failure.validate()?;
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MaterialChangeKind {
    Parameters,
    CorrectedInput,
    NewContext,
    DifferentTool,
    RepairedDependency,
    ChangedEnvironment,
    DifferentStrategy,
    RenewedPermission,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct MaterialChange {
    pub kind: MaterialChangeKind,
    pub description: String,
    pub previous_approach_fingerprint: String,
    pub new_approach_fingerprint: String,
    pub recorded_at_unix_ms: u64,
}

impl MaterialChange {
    pub fn validate(&self) -> Result<(), String> {
        if self.description.trim().is_empty() {
            return Err("Material change requires a precise description".into());
        }
        if self.previous_approach_fingerprint.trim().is_empty()
            || self.new_approach_fingerprint.trim().is_empty()
            || self.previous_approach_fingerprint == self.new_approach_fingerprint
        {
            return Err("Material change must produce a different approach fingerprint".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct RetryPreparation {
    pub material_change: MaterialChange,
    pub replacement_action: ToolAction,
    pub context_fingerprint: String,
    pub prepared_at_unix_ms: u64,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct FailedApproach {
    pub goal_id: GoalId,
    pub step_id: StepId,
    pub attempt_id: AttemptId,
    pub approach_fingerprint: String,
    pub failure: ExecutionFailure,
    pub recorded_at_unix_ms: u64,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BlockerCategory {
    Approval,
    Permission,
    Dependency,
    Safety,
    Legal,
    Financial,
    Technical,
    Verification,
    HumanControl,
    Cancelled,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct BlockerRecord {
    pub id: BlockerId,
    pub goal_id: GoalId,
    pub step_id: Option<StepId>,
    pub category: BlockerCategory,
    pub code: String,
    pub message: String,
    pub required_action: String,
    pub active: bool,
    pub created_at_unix_ms: u64,
    pub resolved_at_unix_ms: Option<u64>,
}

impl BlockerRecord {
    pub fn validate(&self) -> Result<(), String> {
        validate_identifier("BlockerId", self.id.as_str())?;
        if self.code.trim().is_empty()
            || self.message.trim().is_empty()
            || self.required_action.trim().is_empty()
        {
            return Err("Blockers require a code, message, and required action".into());
        }
        if self.active == self.resolved_at_unix_ms.is_some() {
            return Err("Blocker active and resolved state are inconsistent".into());
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalDecision {
    Pending,
    Approved,
    Denied,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct StepApproval {
    pub approval_id: String,
    pub action_signature: String,
    pub decision: ApprovalDecision,
    pub requested_at_unix_ms: u64,
    pub resolved_at_unix_ms: Option<u64>,
    pub expires_at_unix_ms: Option<u64>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum InterruptionRecoveryDisposition {
    ResumeAutomatically,
    VerifyBeforeResume,
    RenewApproval,
    NeverResume,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct PlannedGoalStep {
    pub id: StepId,
    pub objective: String,
    #[serde(default)]
    pub depends_on: Vec<StepId>,
    pub action: ToolAction,
    pub success_criteria: Vec<SuccessCriterion>,
    pub max_attempts: u16,
}

impl PlannedGoalStep {
    pub fn validate(&self) -> Result<(), String> {
        validate_identifier("StepId", self.id.as_str())?;
        if self.objective.trim().is_empty() {
            return Err("Step objective cannot be empty".into());
        }
        self.action.validate()?;
        if self.success_criteria.is_empty() {
            return Err("Every executable step requires success criteria".into());
        }
        validate_criteria(&self.success_criteria)?;
        if self.max_attempts == 0
            || self.max_attempts > u16::from(self.action.retry_policy.max_attempts)
        {
            return Err("Step attempts must fit the selected tool retry policy".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct GoalStep {
    pub id: StepId,
    pub objective: String,
    pub depends_on: Vec<StepId>,
    pub action: ToolAction,
    pub success_criteria: Vec<SuccessCriterion>,
    pub max_attempts: u16,
    pub status: StepStatus,
    #[serde(default)]
    pub attempt_ids: Vec<AttemptId>,
    pub current_attempt_id: Option<AttemptId>,
    pub pending_retry: Option<RetryPreparation>,
    pub approval: Option<StepApproval>,
    pub interrupted_from: Option<StepStatus>,
    pub recovery_disposition: Option<InterruptionRecoveryDisposition>,
    pub completed_at_unix_ms: Option<u64>,
}

impl From<PlannedGoalStep> for GoalStep {
    fn from(step: PlannedGoalStep) -> Self {
        Self {
            id: step.id,
            objective: step.objective,
            depends_on: step.depends_on,
            action: step.action,
            success_criteria: step.success_criteria,
            max_attempts: step.max_attempts,
            status: StepStatus::Pending,
            attempt_ids: Vec::new(),
            current_attempt_id: None,
            pending_retry: None,
            approval: None,
            interrupted_from: None,
            recovery_disposition: None,
            completed_at_unix_ms: None,
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct GoalPlan {
    pub revision: u32,
    pub committed_at_unix_ms: u64,
    pub steps: Vec<GoalStep>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct ExecutionAttempt {
    pub id: AttemptId,
    pub step_id: StepId,
    pub sequence: u16,
    pub invocation: ToolInvocation,
    pub approach_fingerprint: String,
    pub material_change: Option<MaterialChange>,
    pub status: AttemptStatus,
    pub receipt: Option<ToolInvocationReceipt>,
    #[serde(default)]
    pub evidence_ids: Vec<EvidenceId>,
    pub started_at_unix_ms: u64,
    pub completed_at_unix_ms: Option<u64>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct GoalDefinition {
    pub id: GoalId,
    pub owner_request: String,
    pub objective: String,
    pub owner: String,
    pub correlation_id: String,
    pub max_attempts: u16,
    #[serde(default)]
    pub success_criteria: Vec<SuccessCriterion>,
}

impl GoalDefinition {
    pub fn validate(&self) -> Result<(), String> {
        validate_identifier("GoalId", self.id.as_str())?;
        if self.owner_request.trim().is_empty()
            || self.objective.trim().is_empty()
            || self.owner.trim().is_empty()
            || self.correlation_id.trim().is_empty()
        {
            return Err(
                "Goal owner request, objective, owner, and correlation id cannot be empty".into(),
            );
        }
        if self.max_attempts == 0 {
            return Err("Goal max_attempts must be greater than zero".into());
        }
        if self.success_criteria.is_empty() {
            return Err("Every executable goal requires success criteria".into());
        }
        validate_criteria(&self.success_criteria)
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct GoalExecutionState {
    pub schema_version: u16,
    pub id: GoalId,
    #[serde(default)]
    pub owner_request: String,
    pub objective: String,
    pub owner: String,
    pub correlation_id: String,
    pub status: GoalStatus,
    pub attempts: u16,
    pub max_attempts: u16,
    pub plan: Option<GoalPlan>,
    #[serde(default)]
    pub execution_attempts: Vec<ExecutionAttempt>,
    #[serde(default)]
    pub failed_approaches: Vec<FailedApproach>,
    #[serde(default)]
    pub blockers: Vec<BlockerRecord>,
    #[serde(default)]
    pub evidence: Vec<EvidenceRecord>,
    #[serde(default)]
    pub success_criteria: Vec<SuccessCriterion>,
    pub next_action: Option<ToolInvocation>,
    pub created_at_unix_ms: u64,
    pub updated_at_unix_ms: u64,
    pub completed_at_unix_ms: Option<u64>,
    pub interruption_reason: Option<String>,
    #[serde(default)]
    pub paused_from_status: Option<GoalStatus>,
    pub cancellation_reason: Option<String>,
}

fn validate_criteria(criteria: &[SuccessCriterion]) -> Result<(), String> {
    let mut ids = std::collections::BTreeSet::new();
    for criterion in criteria {
        criterion.validate()?;
        if !ids.insert(criterion.id.clone()) {
            return Err(format!("Duplicate success criterion '{}'", criterion.id));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn descriptor() -> ToolDescriptor {
        ToolDescriptor {
            id: "eevee.runtime.inspect".into(),
            version: "1.0.0".into(),
            name: "runtime__inspect".into(),
            description: "Inspect runtime state".into(),
            input_schema: serde_json::json!({
                "type": "object",
                "additionalProperties": false
            }),
            output_schema: serde_json::json!({
                "type": "object",
                "properties": {"status": {"type": "string"}},
                "required": ["status"],
                "additionalProperties": false
            }),
            server: "runtime".into(),
            permission_scope: "runtime:read".into(),
            risk: ToolRisk::ReadOnly,
            approval_requirement: ApprovalRequirement::Never,
            idempotency: IdempotencyBehavior::Natural,
            timeout_ms: 1_000,
            retry_policy: ToolRetryPolicy {
                max_attempts: 2,
                backoff_ms: 0,
                requires_material_change: true,
                retryable_failure_codes: vec!["not_ready".into()],
            },
            verification: ToolVerificationMethod::RuntimeState {
                field: "status".into(),
                expected: "ready".into(),
            },
            audit_behavior: ToolAuditBehavior::MetadataOnly,
            availability: ToolAvailability::Available,
            required_credentials: Vec::new(),
            required_dependencies: Vec::new(),
            interruption_policy: InterruptionPolicy::VerifyBeforeResume,
        }
    }

    fn criterion() -> SuccessCriterion {
        SuccessCriterion {
            id: CriterionId::new("runtime-ready").unwrap(),
            description: "Runtime reports ready".into(),
            evidence_kind: EvidenceKind::RuntimeState,
            verifier: VerifierReference {
                id: "runtime-state-verifier".into(),
                version: "1".into(),
            },
            expectation: EvidenceExpectation::JsonEquals {
                expected: serde_json::json!({"status": "ready"}),
            },
        }
    }

    #[test]
    fn tool_action_captures_the_enriched_descriptor_contract() {
        let action =
            ToolAction::from_descriptor(&descriptor(), serde_json::json!({}), None).unwrap();
        assert_eq!(action.tool_id, "eevee.runtime.inspect");
        assert_eq!(action.permission_scope, "runtime:read");
        assert_eq!(
            action.interruption_policy,
            InterruptionPolicy::VerifyBeforeResume
        );
        assert!(
            action
                .signature()
                .unwrap()
                .contains("\"tool_version\":\"1.0.0\"")
        );
    }

    #[test]
    fn automatic_recovery_requires_an_idempotent_tool() {
        let mut descriptor = descriptor();
        descriptor.idempotency = IdempotencyBehavior::None;
        descriptor.interruption_policy = InterruptionPolicy::ResumeAutomatically;
        assert_eq!(
            ToolAction::from_descriptor(&descriptor, serde_json::json!({}), None),
            Err("Automatic interruption recovery requires idempotency".into())
        );
    }

    #[test]
    fn evidence_must_exactly_match_criterion_and_verifier() {
        let criterion = criterion();
        let mut evidence = EvidenceRecord {
            id: EvidenceId::new("evidence-1").unwrap(),
            goal_id: GoalId::new("goal-1").unwrap(),
            step_id: Some(StepId::new("step-1").unwrap()),
            attempt_id: Some(AttemptId::new("attempt-1").unwrap()),
            criterion_id: criterion.id.clone(),
            evidence_kind: EvidenceKind::RuntimeState,
            verifier: criterion.verifier.clone(),
            source: EvidenceSource::Runtime {
                component: "runtime".into(),
                snapshot_id: "snapshot-1".into(),
            },
            value: EvidenceValue::Json {
                value: serde_json::json!({"status": "ready"}),
            },
            basis: EvidenceBasis::Direct,
            confidence: EvidenceConfidence {
                basis_points: 10_000,
                rationale: "Direct runtime state snapshot".into(),
            },
            references: vec![EvidenceReference::Application {
                application_id: "com.eevee.desktop".into(),
                state_reference: "snapshot-1".into(),
            }],
            observed_tool_result_summary: "Runtime reported ready".into(),
            verdict: EvidenceVerdict::Verified,
            verification_result: EvidenceVerificationResult {
                verdict: EvidenceVerdict::Verified,
                summary: "Snapshot exactly matched the criterion".into(),
                checked_at_unix_ms: 10,
            },
            recorded_at_unix_ms: 10,
            rejection_reason: None,
        };
        assert!(evidence.satisfies(&criterion));
        evidence.verifier.version = "2".into();
        assert!(!evidence.satisfies(&criterion));
    }

    #[test]
    fn goal_state_is_a_versioned_durable_schema() {
        let definition = GoalDefinition {
            id: GoalId::new("goal-1").unwrap(),
            owner_request: "Check whether the runtime is ready".into(),
            objective: "Inspect runtime".into(),
            owner: "owner".into(),
            correlation_id: "corr-1".into(),
            max_attempts: 2,
            success_criteria: vec![criterion()],
        };
        definition.validate().unwrap();
        let state = GoalExecutionState {
            schema_version: GOAL_EXECUTION_SCHEMA_VERSION,
            id: definition.id,
            owner_request: definition.owner_request,
            objective: definition.objective,
            owner: definition.owner,
            correlation_id: definition.correlation_id,
            status: GoalStatus::Queued,
            attempts: 0,
            max_attempts: definition.max_attempts,
            plan: None,
            execution_attempts: Vec::new(),
            failed_approaches: Vec::new(),
            blockers: Vec::new(),
            evidence: Vec::new(),
            success_criteria: definition.success_criteria,
            next_action: None,
            created_at_unix_ms: 1,
            updated_at_unix_ms: 1,
            completed_at_unix_ms: None,
            interruption_reason: None,
            paused_from_status: None,
            cancellation_reason: None,
        };
        let encoded = serde_json::to_string(&state).unwrap();
        let decoded: GoalExecutionState = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, state);
    }

    #[test]
    fn action_signatures_are_canonical_across_object_key_order() {
        let left = ToolAction::from_descriptor(
            &descriptor(),
            serde_json::from_str(r#"{"outer":{"z":1,"a":2},"b":3}"#).unwrap(),
            None,
        )
        .unwrap();
        let right = ToolAction::from_descriptor(
            &descriptor(),
            serde_json::from_str(r#"{"b":3,"outer":{"a":2,"z":1}}"#).unwrap(),
            None,
        )
        .unwrap();
        assert_eq!(left.signature().unwrap(), right.signature().unwrap());
        assert_eq!(
            left.approach_fingerprint("context").unwrap(),
            right.approach_fingerprint("context").unwrap()
        );
    }
}
