//! Durable, bounded orchestration for provider-neutral worker executions.

use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::fmt::{Display, Formatter};

use eevee_actions::{
    AGENT_EXECUTION_SCHEMA_VERSION, AgentApprovalReference, AgentAttemptStatus,
    AgentDataClassification, AgentExecutionAttempt, AgentExecutionAttemptId, AgentExecutionBlocker,
    AgentExecutionEvent, AgentExecutionFailure, AgentExecutionId, AgentExecutionRecord,
    AgentExecutionStatus, AgentRecoveryDisposition, AgentRecoveryRecord, AgentResourceUsage,
    AgentTask, AgentWorkerResult, ApprovalRequirement, CostAccounting, EvidenceRecord,
    EvidenceVerdict, IdempotencyBehavior, InterruptionPolicy, MaterialChange, MaterialChangeKind,
    WorkerAvailability, WorkerCostTracking, WorkerDescriptor, WorkerId, WorkerProcessingScope,
};
use eevee_kernel::{
    ApprovalAuthorization, ApprovalStatus, CapabilityRequest, Kernel, PendingApproval,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use crate::approval_adapters::{
    ApprovalCompatibilitySource, BoundApprovalRequest, canonical_bound_approval,
    typed_action_digest,
};

pub const AGENT_EXECUTION_SERVICE_SCHEMA_VERSION: u16 = 1;
pub const DEFAULT_MAX_CONCURRENT_AGENT_EXECUTIONS: usize = 3;
pub const DEFAULT_MAX_AGENT_DELEGATION_DEPTH: u8 = 3;
pub const AGENT_EXECUTION_APPROVAL_CAPABILITY: &str = "eevee.agent.execute";
pub const AGENT_EXECUTION_APPROVAL_TTL_MS: u64 = 5 * 60 * 1_000;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AgentExecutionError {
    InvalidContract(String),
    WorkerNotFound(WorkerId),
    ExecutionNotFound(AgentExecutionId),
    DuplicateIdentifier(String),
    DuplicateIdempotencyKey(String),
    WorkerUnavailable(String),
    CapabilityMismatch(String),
    PrivacyViolation(String),
    BudgetViolation(String),
    ApprovalRequired(AgentExecutionId),
    ApprovalMismatch(String),
    ConcurrencyLimitReached { limit: usize },
    RecursionLimitReached { limit: u8 },
    InvalidTransition(String),
    AttemptsExhausted(AgentExecutionId),
    MaterialChangeRequired,
    EvidenceRejected(String),
}

impl Display for AgentExecutionError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidContract(message)
            | Self::WorkerUnavailable(message)
            | Self::CapabilityMismatch(message)
            | Self::PrivacyViolation(message)
            | Self::BudgetViolation(message)
            | Self::ApprovalMismatch(message)
            | Self::InvalidTransition(message)
            | Self::EvidenceRejected(message) => formatter.write_str(message),
            Self::WorkerNotFound(id) => write!(formatter, "Worker '{id}' was not found"),
            Self::ExecutionNotFound(id) => write!(formatter, "Execution '{id}' was not found"),
            Self::DuplicateIdentifier(id) => write!(formatter, "Identifier '{id}' already exists"),
            Self::DuplicateIdempotencyKey(key) => {
                write!(formatter, "Idempotency key '{key}' has already been used")
            }
            Self::ApprovalRequired(id) => {
                write!(
                    formatter,
                    "Execution '{id}' requires an exact active approval"
                )
            }
            Self::ConcurrencyLimitReached { limit } => {
                write!(
                    formatter,
                    "Agent concurrency limit of {limit} has been reached"
                )
            }
            Self::RecursionLimitReached { limit } => {
                write!(
                    formatter,
                    "Agent delegation depth limit of {limit} has been reached"
                )
            }
            Self::AttemptsExhausted(id) => {
                write!(formatter, "Execution '{id}' exhausted its attempt limit")
            }
            Self::MaterialChangeRequired => formatter
                .write_str("A failed agent approach may only retry after a material change"),
        }
    }
}

impl Error for AgentExecutionError {}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AgentWorkerRegistry {
    #[serde(default)]
    workers: BTreeMap<WorkerId, WorkerDescriptor>,
}

impl AgentWorkerRegistry {
    pub fn new(
        workers: impl IntoIterator<Item = WorkerDescriptor>,
    ) -> Result<Self, AgentExecutionError> {
        let mut registry = Self::default();
        for worker in workers {
            registry.register(worker)?;
        }
        Ok(registry)
    }

    pub fn register(&mut self, descriptor: WorkerDescriptor) -> Result<(), AgentExecutionError> {
        descriptor
            .validate()
            .map_err(AgentExecutionError::InvalidContract)?;
        if self.workers.contains_key(&descriptor.id) {
            return Err(AgentExecutionError::DuplicateIdentifier(
                descriptor.id.to_string(),
            ));
        }
        self.workers.insert(descriptor.id.clone(), descriptor);
        Ok(())
    }

    pub fn descriptor(&self, worker_id: &WorkerId) -> Option<&WorkerDescriptor> {
        self.workers.get(worker_id)
    }

    pub fn descriptors(&self) -> impl Iterator<Item = &WorkerDescriptor> {
        self.workers.values()
    }

    pub fn validate(&self) -> Result<(), AgentExecutionError> {
        for descriptor in self.workers.values() {
            descriptor
                .validate()
                .map_err(AgentExecutionError::InvalidContract)?;
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct AgentRetryRequest {
    pub replacement_input: Value,
    pub replacement_worker_id: Option<WorkerId>,
    pub replacement_capability: Option<String>,
    pub replacement_context_references: Option<Vec<eevee_actions::AgentContextReference>>,
    pub change_kind: MaterialChangeKind,
    pub change_description: String,
    pub changed_at_unix_ms: u64,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct AgentRecoveryDecision {
    pub execution_id: AgentExecutionId,
    pub disposition: AgentRecoveryDisposition,
    pub status: AgentExecutionStatus,
    pub reason: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AgentExecutionService {
    schema_version: u16,
    max_concurrent: usize,
    max_delegation_depth: u8,
    registry: AgentWorkerRegistry,
    #[serde(default)]
    executions: BTreeMap<AgentExecutionId, AgentExecutionRecord>,
}

impl AgentExecutionService {
    pub fn new(
        registry: AgentWorkerRegistry,
        max_concurrent: usize,
        max_delegation_depth: u8,
    ) -> Result<Self, AgentExecutionError> {
        if max_concurrent == 0 {
            return Err(AgentExecutionError::InvalidContract(
                "Agent concurrency limit must be greater than zero".into(),
            ));
        }
        if max_delegation_depth == 0
            || max_delegation_depth > eevee_actions::MAX_AGENT_DELEGATION_DEPTH
        {
            return Err(AgentExecutionError::InvalidContract(
                "Agent delegation limit is outside the supported bound".into(),
            ));
        }
        registry.validate()?;
        Ok(Self {
            schema_version: AGENT_EXECUTION_SERVICE_SCHEMA_VERSION,
            max_concurrent,
            max_delegation_depth,
            registry,
            executions: BTreeMap::new(),
        })
    }

    pub fn eevee_defaults(registry: AgentWorkerRegistry) -> Result<Self, AgentExecutionError> {
        Self::new(
            registry,
            DEFAULT_MAX_CONCURRENT_AGENT_EXECUTIONS,
            DEFAULT_MAX_AGENT_DELEGATION_DEPTH,
        )
    }

    pub fn registry(&self) -> &AgentWorkerRegistry {
        &self.registry
    }

    pub fn executions(&self) -> impl Iterator<Item = &AgentExecutionRecord> {
        self.executions.values()
    }

    pub fn execution(
        &self,
        execution_id: &AgentExecutionId,
    ) -> Result<&AgentExecutionRecord, AgentExecutionError> {
        self.executions
            .get(execution_id)
            .ok_or_else(|| AgentExecutionError::ExecutionNotFound(execution_id.clone()))
    }

    pub fn enqueue(
        &mut self,
        execution_id: AgentExecutionId,
        task: AgentTask,
        now_unix_ms: u64,
    ) -> Result<&AgentExecutionRecord, AgentExecutionError> {
        task.validate()
            .map_err(AgentExecutionError::InvalidContract)?;
        if now_unix_ms == 0 || now_unix_ms < task.created_at_unix_ms {
            return Err(AgentExecutionError::InvalidContract(
                "Execution enqueue time cannot predate its task".into(),
            ));
        }
        if self.executions.contains_key(&execution_id) {
            return Err(AgentExecutionError::DuplicateIdentifier(
                execution_id.to_string(),
            ));
        }
        if self.executions.values().any(|execution| {
            execution.task.worker_id == task.worker_id
                && execution.task.idempotency_key == task.idempotency_key
        }) {
            return Err(AgentExecutionError::DuplicateIdempotencyKey(
                task.idempotency_key.clone(),
            ));
        }
        let descriptor = self.require_task_worker(&task)?;
        if task.delegation_depth > self.max_delegation_depth {
            return Err(AgentExecutionError::RecursionLimitReached {
                limit: self.max_delegation_depth,
            });
        }
        if let Some(parent_id) = task.parent_execution_id.as_ref() {
            let parent = self.execution(parent_id)?;
            if parent.task.goal_id != task.goal_id {
                return Err(AgentExecutionError::InvalidContract(
                    "A delegated task must remain associated with its parent goal".into(),
                ));
            }
            if task.delegation_depth != parent.task.delegation_depth.saturating_add(1) {
                return Err(AgentExecutionError::InvalidContract(
                    "A delegated task depth must be exactly one greater than its parent".into(),
                ));
            }
        }
        let worker_version = descriptor.version.clone();
        let initial_cost = match &descriptor.cost_tracking {
            WorkerCostTracking::Metered { currency } => CostAccounting::Metered {
                currency: currency.clone(),
                accrued_microunits: 0,
            },
            WorkerCostTracking::Unavailable { reason } => CostAccounting::Unavailable {
                reason: reason.clone(),
            },
        };
        let status = if task_requires_approval(descriptor, &task) {
            AgentExecutionStatus::AwaitingApproval
        } else {
            AgentExecutionStatus::Queued
        };
        let event = AgentExecutionEvent {
            status,
            code: if status == AgentExecutionStatus::AwaitingApproval {
                "approval_required"
            } else {
                "queued"
            }
            .into(),
            summary: if status == AgentExecutionStatus::AwaitingApproval {
                "Execution is waiting for exact owner authorization"
            } else {
                "Execution is queued within the bounded worker pool"
            }
            .into(),
            occurred_at_unix_ms: now_unix_ms,
        };
        let record = AgentExecutionRecord {
            schema_version: AGENT_EXECUTION_SCHEMA_VERSION,
            id: execution_id.clone(),
            task,
            worker_version,
            max_attempts: descriptor.retry_policy.max_attempts,
            status,
            attempts: Vec::new(),
            current_attempt_id: None,
            approval: None,
            blocker: None,
            failure: None,
            evidence: Vec::new(),
            recovery_history: Vec::new(),
            event_history: vec![event],
            usage: AgentResourceUsage {
                cost: initial_cost,
                ..AgentResourceUsage::default()
            },
            created_at_unix_ms: now_unix_ms,
            updated_at_unix_ms: now_unix_ms,
            completed_at_unix_ms: None,
        };
        record
            .validate()
            .map_err(AgentExecutionError::InvalidContract)?;
        self.executions.insert(execution_id.clone(), record);
        self.execution(&execution_id)
    }

    pub fn start(
        &mut self,
        execution_id: &AgentExecutionId,
        attempt_id: AgentExecutionAttemptId,
        now_unix_ms: u64,
        kernel: &Kernel,
        approval_id: Option<&str>,
    ) -> Result<&AgentExecutionRecord, AgentExecutionError> {
        let active_count = self
            .executions
            .values()
            .filter(|execution| execution.status.is_active())
            .count();
        if active_count >= self.max_concurrent {
            return Err(AgentExecutionError::ConcurrencyLimitReached {
                limit: self.max_concurrent,
            });
        }
        let (task, descriptor) = {
            let record = self.execution(execution_id)?;
            if !matches!(
                record.status,
                AgentExecutionStatus::Queued | AgentExecutionStatus::AwaitingApproval
            ) {
                return Err(AgentExecutionError::InvalidTransition(format!(
                    "Execution '{}' cannot start while {:?}",
                    record.id, record.status
                )));
            }
            (
                record.task.clone(),
                self.require_task_worker(&record.task)?.clone(),
            )
        };
        if !descriptor.availability.may_start() {
            return Err(AgentExecutionError::WorkerUnavailable(format!(
                "Worker '{}' is unavailable",
                descriptor.id
            )));
        }
        let approval = if task_requires_approval(&descriptor, &task) {
            let approval_id = approval_id
                .ok_or_else(|| AgentExecutionError::ApprovalRequired(execution_id.clone()))?;
            Some(validate_exact_approval(
                kernel,
                approval_id,
                execution_id,
                &task,
                &descriptor,
                now_unix_ms,
            )?)
        } else {
            None
        };
        let approach_fingerprint = task_approach_fingerprint(&task, &descriptor)?;
        let record = self.state_mut(execution_id)?;
        if record
            .attempts
            .iter()
            .any(|attempt| attempt.id == attempt_id)
        {
            return Err(AgentExecutionError::DuplicateIdentifier(
                attempt_id.to_string(),
            ));
        }
        let sequence = u8::try_from(record.attempts.len() + 1)
            .map_err(|_| AgentExecutionError::AttemptsExhausted(execution_id.clone()))?;
        if sequence > descriptor.retry_policy.max_attempts || sequence > record.max_attempts {
            return Err(AgentExecutionError::AttemptsExhausted(execution_id.clone()));
        }
        let material_change = if sequence > 1 {
            let previous_attempt = record
                .attempts
                .last()
                .ok_or(AgentExecutionError::MaterialChangeRequired)?;
            if matches!(
                previous_attempt.status,
                AgentAttemptStatus::Failed | AgentAttemptStatus::TimedOut
            ) {
                let previous = previous_attempt
                    .material_change
                    .clone()
                    .ok_or(AgentExecutionError::MaterialChangeRequired)?;
                if previous.new_approach_fingerprint != approach_fingerprint {
                    return Err(AgentExecutionError::InvalidContract(
                        "Prepared retry fingerprint no longer matches the exact task".into(),
                    ));
                }
                Some(previous)
            } else {
                None
            }
        } else {
            None
        };
        record.attempts.push(AgentExecutionAttempt {
            id: attempt_id.clone(),
            sequence,
            worker_id: descriptor.id.clone(),
            worker_version: descriptor.version.clone(),
            approach_fingerprint,
            material_change,
            status: AgentAttemptStatus::Running,
            result: None,
            failure: None,
            evidence_ids: Vec::new(),
            started_at_unix_ms: now_unix_ms,
            completed_at_unix_ms: None,
        });
        record.current_attempt_id = Some(attempt_id);
        record.status = AgentExecutionStatus::Running;
        record.approval = approval;
        record.blocker = None;
        record.failure = None;
        record.updated_at_unix_ms = now_unix_ms;
        push_event(
            record,
            "started",
            "Worker execution started within its exact task scope",
            now_unix_ms,
        )?;
        self.execution(execution_id)
    }

    pub fn record_usage(
        &mut self,
        execution_id: &AgentExecutionId,
        usage: AgentResourceUsage,
        now_unix_ms: u64,
    ) -> Result<&AgentExecutionRecord, AgentExecutionError> {
        usage
            .validate()
            .map_err(AgentExecutionError::InvalidContract)?;
        let (budget, cost_tracking) = {
            let record = self.execution(execution_id)?;
            (
                record.task.budget.clone(),
                self.require_task_worker(&record.task)?
                    .cost_tracking
                    .clone(),
            )
        };
        validate_usage_cost(&usage, &cost_tracking)?;
        let exceeded = usage.exceeds(&budget);
        let record = self.state_mut(execution_id)?;
        if record.status != AgentExecutionStatus::Running {
            return Err(AgentExecutionError::InvalidTransition(format!(
                "Execution '{}' can only report usage while running",
                record.id
            )));
        }
        record.usage = usage;
        record.updated_at_unix_ms = now_unix_ms;
        if let Some(resource) = exceeded {
            fail_active_attempt(
                record,
                AgentAttemptStatus::Failed,
                AgentExecutionFailure {
                    code: "budget_exhausted".into(),
                    message: format!("Agent {resource} budget was exceeded"),
                    retryable: false,
                },
                now_unix_ms,
            )?;
        }
        self.execution(execution_id)
    }

    pub fn record_worker_result(
        &mut self,
        execution_id: &AgentExecutionId,
        result: AgentWorkerResult,
        now_unix_ms: u64,
    ) -> Result<&AgentExecutionRecord, AgentExecutionError> {
        result
            .validate()
            .map_err(AgentExecutionError::InvalidContract)?;
        if result.completed_at_unix_ms > now_unix_ms {
            return Err(AgentExecutionError::InvalidContract(
                "Worker result completion cannot be in the future".into(),
            ));
        }
        let (budget, cost_tracking) = {
            let record = self.execution(execution_id)?;
            (
                record.task.budget.clone(),
                self.require_task_worker(&record.task)?
                    .cost_tracking
                    .clone(),
            )
        };
        validate_usage_cost(&result.usage, &cost_tracking)?;
        if let Some(resource) = result.usage.exceeds(&budget) {
            let record = self.state_mut(execution_id)?;
            fail_active_attempt(
                record,
                AgentAttemptStatus::Failed,
                AgentExecutionFailure {
                    code: "budget_exhausted".into(),
                    message: format!("Agent {resource} budget was exceeded"),
                    retryable: false,
                },
                now_unix_ms,
            )?;
            return self.execution(execution_id);
        }
        let record = self.state_mut(execution_id)?;
        if record.status != AgentExecutionStatus::Running {
            return Err(AgentExecutionError::InvalidTransition(format!(
                "Execution '{}' cannot record a result while {:?}",
                record.id, record.status
            )));
        }
        let attempt = current_attempt_mut(record)?;
        attempt.result = Some(result.clone());
        attempt.status = AgentAttemptStatus::Verifying;
        record.usage = result.usage;
        record.status = AgentExecutionStatus::Verifying;
        record.updated_at_unix_ms = now_unix_ms;
        push_event(
            record,
            "verifying",
            "Worker output is awaiting independent success-criterion verification",
            now_unix_ms,
        )?;
        self.execution(execution_id)
    }

    pub fn complete_verification(
        &mut self,
        execution_id: &AgentExecutionId,
        evidence: Vec<EvidenceRecord>,
        now_unix_ms: u64,
        kernel: &mut Kernel,
    ) -> Result<&AgentExecutionRecord, AgentExecutionError> {
        let (task, approval) = {
            let record = self.execution(execution_id)?;
            if record.status != AgentExecutionStatus::Verifying {
                return Err(AgentExecutionError::InvalidTransition(format!(
                    "Execution '{}' cannot complete verification while {:?}",
                    record.id, record.status
                )));
            }
            (record.task.clone(), record.approval.clone())
        };
        let mut evidence_ids = BTreeSet::new();
        for item in &evidence {
            item.validate()
                .map_err(AgentExecutionError::EvidenceRejected)?;
            if item.goal_id != task.goal_id
                || item.step_id.as_ref() != Some(&task.step_id)
                || item.verdict != EvidenceVerdict::Verified
                || !evidence_ids.insert(item.id.clone())
            {
                return self.fail_verification(
                    execution_id,
                    "Evidence was not unique, verified, and bound to the exact task",
                    now_unix_ms,
                );
            }
        }
        let missing = task
            .success_criteria
            .iter()
            .filter(|criterion| !evidence.iter().any(|item| item.satisfies(criterion)))
            .map(|criterion| criterion.id.to_string())
            .collect::<Vec<_>>();
        if !missing.is_empty() {
            return self.fail_verification(
                execution_id,
                &format!(
                    "Verified evidence is missing for success criteria: {}",
                    missing.join(", ")
                ),
                now_unix_ms,
            );
        }
        if let Some(approval) = approval.as_ref() {
            kernel
                .record_bound_execution(
                    &approval.approval_id,
                    &approval.action_digest,
                    &approval.idempotency_key,
                    "verified",
                    evidence.first().map(|item| item.id.to_string()),
                    now_unix_ms,
                )
                .map_err(AgentExecutionError::ApprovalMismatch)?;
        }
        let record = self.state_mut(execution_id)?;
        let attempt = current_attempt_mut(record)?;
        attempt.status = AgentAttemptStatus::Completed;
        attempt.completed_at_unix_ms = Some(now_unix_ms);
        attempt.evidence_ids = evidence.iter().map(|item| item.id.clone()).collect();
        record.evidence.extend(evidence);
        record.status = AgentExecutionStatus::Completed;
        record.completed_at_unix_ms = Some(now_unix_ms);
        record.updated_at_unix_ms = now_unix_ms;
        push_event(
            record,
            "completed",
            "Every explicit success criterion has direct verified evidence",
            now_unix_ms,
        )?;
        record
            .validate()
            .map_err(AgentExecutionError::InvalidContract)?;
        self.execution(execution_id)
    }

    pub fn fail(
        &mut self,
        execution_id: &AgentExecutionId,
        failure: AgentExecutionFailure,
        now_unix_ms: u64,
    ) -> Result<&AgentExecutionRecord, AgentExecutionError> {
        failure
            .validate()
            .map_err(AgentExecutionError::InvalidContract)?;
        let record = self.state_mut(execution_id)?;
        if !record.status.is_active() {
            return Err(AgentExecutionError::InvalidTransition(format!(
                "Execution '{}' cannot fail while {:?}",
                record.id, record.status
            )));
        }
        fail_active_attempt(record, AgentAttemptStatus::Failed, failure, now_unix_ms)?;
        self.execution(execution_id)
    }

    pub fn block(
        &mut self,
        execution_id: &AgentExecutionId,
        blocker: AgentExecutionBlocker,
        now_unix_ms: u64,
    ) -> Result<&AgentExecutionRecord, AgentExecutionError> {
        blocker
            .validate()
            .map_err(AgentExecutionError::InvalidContract)?;
        let record = self.state_mut(execution_id)?;
        if record.status.is_terminal() {
            return Err(AgentExecutionError::InvalidTransition(format!(
                "Terminal execution '{}' cannot be blocked",
                record.id
            )));
        }
        if record.status.is_active() {
            let attempt = current_attempt_mut(record)?;
            attempt.status = AgentAttemptStatus::Interrupted;
            attempt.completed_at_unix_ms = Some(now_unix_ms);
        }
        record.status = AgentExecutionStatus::Blocked;
        record.current_attempt_id = None;
        record.blocker = Some(blocker);
        record.updated_at_unix_ms = now_unix_ms;
        push_event(
            record,
            "blocked",
            "Execution stopped at a verified blocker",
            now_unix_ms,
        )?;
        self.execution(execution_id)
    }

    pub fn cancel(
        &mut self,
        execution_id: &AgentExecutionId,
        reason: &str,
        now_unix_ms: u64,
    ) -> Result<&AgentExecutionRecord, AgentExecutionError> {
        if reason.trim().is_empty() {
            return Err(AgentExecutionError::InvalidContract(
                "Cancellation requires a reason".into(),
            ));
        }
        eevee_actions::validate_secret_safe_text(reason)
            .map_err(AgentExecutionError::InvalidContract)?;
        let record = self.state_mut(execution_id)?;
        if record.status.is_terminal() {
            return Err(AgentExecutionError::InvalidTransition(format!(
                "Terminal execution '{}' cannot be cancelled",
                record.id
            )));
        }
        if record.status.is_active() {
            let attempt = current_attempt_mut(record)?;
            attempt.status = AgentAttemptStatus::Cancelled;
            attempt.completed_at_unix_ms = Some(now_unix_ms);
        }
        record.status = AgentExecutionStatus::Cancelled;
        record.current_attempt_id = None;
        record.completed_at_unix_ms = Some(now_unix_ms);
        record.updated_at_unix_ms = now_unix_ms;
        push_event(record, "cancelled", reason, now_unix_ms)?;
        self.execution(execution_id)
    }

    pub fn prepare_retry(
        &mut self,
        execution_id: &AgentExecutionId,
        request: AgentRetryRequest,
    ) -> Result<&AgentExecutionRecord, AgentExecutionError> {
        if !request.replacement_input.is_object() || request.change_description.trim().is_empty() {
            return Err(AgentExecutionError::InvalidContract(
                "Retry requires typed replacement input and a change description".into(),
            ));
        }
        eevee_actions::validate_secret_safe_value(&request.replacement_input)
            .map_err(AgentExecutionError::InvalidContract)?;
        let (
            original_descriptor,
            previous_fingerprint,
            previous_failure,
            attempt_count,
            attempt_limit,
        ) = {
            let record = self.execution(execution_id)?;
            if record.status != AgentExecutionStatus::Failed {
                return Err(AgentExecutionError::InvalidTransition(format!(
                    "Execution '{}' may only retry after failure",
                    record.id
                )));
            }
            (
                self.require_task_worker(&record.task)?.clone(),
                record
                    .attempts
                    .last()
                    .map(|attempt| attempt.approach_fingerprint.clone())
                    .ok_or_else(|| {
                        AgentExecutionError::InvalidTransition(
                            "Execution has no failed approach to replace".into(),
                        )
                    })?,
                record.failure.clone().ok_or_else(|| {
                    AgentExecutionError::InvalidTransition(
                        "Execution has no structured failure to adapt from".into(),
                    )
                })?,
                record.attempts.len(),
                record.max_attempts,
            )
        };
        if attempt_count >= usize::from(attempt_limit) {
            return Err(AgentExecutionError::AttemptsExhausted(execution_id.clone()));
        }
        if !previous_failure.retryable
            || (!original_descriptor
                .retry_policy
                .retryable_failure_codes
                .is_empty()
                && !original_descriptor
                    .retry_policy
                    .retryable_failure_codes
                    .contains(&previous_failure.code))
        {
            return Err(AgentExecutionError::AttemptsExhausted(execution_id.clone()));
        }
        let original_task = self.execution(execution_id)?.task.clone();
        let mut replacement_task = original_task.clone();
        replacement_task.input = request.replacement_input;
        if let Some(worker_id) = request.replacement_worker_id {
            replacement_task.worker_id = worker_id;
        }
        if let Some(capability) = request.replacement_capability {
            replacement_task.required_capability = capability;
        }
        if let Some(context_references) = request.replacement_context_references {
            replacement_task.context_references = context_references;
        }
        replacement_task
            .validate()
            .map_err(AgentExecutionError::InvalidContract)?;
        let replacement_descriptor = self.require_task_worker(&replacement_task)?.clone();
        if attempt_count >= usize::from(replacement_descriptor.retry_policy.max_attempts) {
            return Err(AgentExecutionError::AttemptsExhausted(execution_id.clone()));
        }
        let new_fingerprint =
            task_approach_fingerprint(&replacement_task, &replacement_descriptor)?;
        if new_fingerprint == previous_fingerprint {
            return Err(AgentExecutionError::MaterialChangeRequired);
        }
        validate_material_change_kind(request.change_kind, &original_task, &replacement_task)?;
        let material_change = MaterialChange {
            kind: request.change_kind,
            description: request.change_description,
            previous_approach_fingerprint: previous_fingerprint,
            new_approach_fingerprint: new_fingerprint,
            recorded_at_unix_ms: request.changed_at_unix_ms,
        };
        material_change
            .validate()
            .map_err(AgentExecutionError::InvalidContract)?;
        let record = self.state_mut(execution_id)?;
        record.task = replacement_task;
        record.worker_version = replacement_descriptor.version.clone();
        if let Some(previous_attempt) = record.attempts.last_mut() {
            previous_attempt.material_change = Some(material_change);
        }
        record.status = if task_requires_approval(&replacement_descriptor, &record.task) {
            AgentExecutionStatus::AwaitingApproval
        } else {
            AgentExecutionStatus::Queued
        };
        record.approval = None;
        record.failure = None;
        record.blocker = None;
        record.current_attempt_id = None;
        record.completed_at_unix_ms = None;
        record.updated_at_unix_ms = request.changed_at_unix_ms;
        push_event(
            record,
            "retry_prepared",
            "A materially different bounded retry is ready",
            request.changed_at_unix_ms,
        )?;
        self.execution(execution_id)
    }

    pub fn enforce_timeouts(
        &mut self,
        now_unix_ms: u64,
    ) -> Result<Vec<AgentExecutionId>, AgentExecutionError> {
        let timed_out = self
            .executions
            .values()
            .filter(|record| record.status == AgentExecutionStatus::Running)
            .filter_map(|record| {
                let attempt = record.attempts.last()?;
                (now_unix_ms.saturating_sub(attempt.started_at_unix_ms) >= record.task.timeout_ms)
                    .then(|| record.id.clone())
            })
            .collect::<Vec<_>>();
        for execution_id in &timed_out {
            let record = self.state_mut(execution_id)?;
            fail_active_attempt(
                record,
                AgentAttemptStatus::TimedOut,
                AgentExecutionFailure {
                    code: "agent_timeout".into(),
                    message: format!(
                        "Worker exceeded the exact {} ms execution timeout",
                        record.task.timeout_ms
                    ),
                    retryable: true,
                },
                now_unix_ms,
            )?;
        }
        Ok(timed_out)
    }

    pub fn recover_after_restart(
        &mut self,
        now_unix_ms: u64,
    ) -> Result<Vec<AgentRecoveryDecision>, AgentExecutionError> {
        let candidate_ids = self
            .executions
            .values()
            .filter(|record| {
                matches!(
                    record.status,
                    AgentExecutionStatus::Running
                        | AgentExecutionStatus::Verifying
                        | AgentExecutionStatus::Interrupted
                        | AgentExecutionStatus::AwaitingApproval
                )
            })
            .map(|record| record.id.clone())
            .collect::<Vec<_>>();
        let mut decisions = Vec::new();
        for execution_id in candidate_ids {
            let (descriptor, task, previous_status, prior_approval, budget_exceeded) = {
                let record = self.execution(&execution_id)?;
                (
                    self.require_task_worker(&record.task)?.clone(),
                    record.task.clone(),
                    record.status,
                    record.approval.clone(),
                    record.usage.exceeds(&record.task.budget),
                )
            };
            if previous_status.is_active() {
                let record = self.state_mut(&execution_id)?;
                if let Ok(attempt) = current_attempt_mut(record)
                    && !attempt.status.is_terminal()
                {
                    attempt.status = AgentAttemptStatus::Interrupted;
                    attempt.completed_at_unix_ms = Some(now_unix_ms);
                }
                record.status = AgentExecutionStatus::Interrupted;
                record.current_attempt_id = None;
                record.updated_at_unix_ms = now_unix_ms;
                push_event(
                    record,
                    "interrupted",
                    "Process restart interrupted worker execution; completion is unverified",
                    now_unix_ms,
                )?;
            }
            let stale = now_unix_ms
                > task
                    .created_at_unix_ms
                    .saturating_add(task.recovery_valid_for_ms);
            let (disposition, status, reason, failure, blocker) = if stale {
                (
                    AgentRecoveryDisposition::NoLongerValid,
                    AgentExecutionStatus::Failed,
                    "The exact task expired before restart recovery".to_string(),
                    Some(AgentExecutionFailure {
                        code: "recovery_stale".into(),
                        message: "The exact task expired before restart recovery".into(),
                        retryable: false,
                    }),
                    None,
                )
            } else if budget_exceeded.is_some() {
                (
                    AgentRecoveryDisposition::PermanentlyFailed,
                    AgentExecutionStatus::Failed,
                    "Persisted resource usage already exhausted the task budget".to_string(),
                    Some(AgentExecutionFailure {
                        code: "budget_exhausted".into(),
                        message: "Persisted resource usage already exhausted the task budget"
                            .into(),
                        retryable: false,
                    }),
                    None,
                )
            } else if let WorkerAvailability::Unavailable { reason, permanent } =
                &descriptor.availability
            {
                if *permanent {
                    (
                        AgentRecoveryDisposition::PermanentlyFailed,
                        AgentExecutionStatus::Failed,
                        reason.clone(),
                        Some(AgentExecutionFailure {
                            code: "worker_permanently_unavailable".into(),
                            message: reason.clone(),
                            retryable: false,
                        }),
                        None,
                    )
                } else {
                    (
                        AgentRecoveryDisposition::ManualIntervention,
                        AgentExecutionStatus::Blocked,
                        reason.clone(),
                        None,
                        Some(AgentExecutionBlocker {
                            code: "worker_unavailable".into(),
                            message: reason.clone(),
                            smallest_owner_action: None,
                            recorded_at_unix_ms: now_unix_ms,
                        }),
                    )
                }
            } else if previous_status == AgentExecutionStatus::Verifying {
                (
                    AgentRecoveryDisposition::VerifyBeforeResume,
                    AgentExecutionStatus::Verifying,
                    "Completed worker output must be verified before any re-execution".to_string(),
                    None,
                    None,
                )
            } else if previous_status == AgentExecutionStatus::AwaitingApproval
                || task_requires_approval(&descriptor, &task)
                    && descriptor.resume_policy == InterruptionPolicy::RenewApproval
            {
                (
                    AgentRecoveryDisposition::RenewApproval,
                    AgentExecutionStatus::AwaitingApproval,
                    "Exact authorization must be renewed after restart".to_string(),
                    None,
                    None,
                )
            } else {
                match descriptor.resume_policy {
                    InterruptionPolicy::ResumeAutomatically
                        if descriptor.idempotency != IdempotencyBehavior::None
                            && matches!(
                                descriptor.privacy.processing_scope,
                                WorkerProcessingScope::LocalOnly
                            )
                            && task.data_classification
                                <= AgentDataClassification::OwnerPrivate =>
                    {
                        (
                            AgentRecoveryDisposition::ResumeQueued,
                            AgentExecutionStatus::Queued,
                            "Safe idempotent local work was re-queued after interruption"
                                .to_string(),
                            None,
                            None,
                        )
                    }
                    InterruptionPolicy::VerifyBeforeResume => (
                        AgentRecoveryDisposition::VerifyBeforeResume,
                        AgentExecutionStatus::Verifying,
                        "The prior worker effect must be verified before any re-execution"
                            .to_string(),
                        None,
                        None,
                    ),
                    InterruptionPolicy::RenewApproval => (
                        AgentRecoveryDisposition::RenewApproval,
                        AgentExecutionStatus::AwaitingApproval,
                        "Exact authorization must be renewed after restart".to_string(),
                        None,
                        None,
                    ),
                    _ => (
                        AgentRecoveryDisposition::ManualIntervention,
                        AgentExecutionStatus::Blocked,
                        "This worker cannot safely resume after interruption".to_string(),
                        None,
                        Some(AgentExecutionBlocker {
                            code: "unsafe_to_resume".into(),
                            message: "This worker cannot safely resume after interruption".into(),
                            smallest_owner_action: Some(
                                "Review the interrupted task and choose whether to retry".into(),
                            ),
                            recorded_at_unix_ms: now_unix_ms,
                        }),
                    ),
                }
            };
            let record = self.state_mut(&execution_id)?;
            record.status = status;
            record.approval = if disposition == AgentRecoveryDisposition::VerifyBeforeResume {
                prior_approval
            } else {
                None
            };
            record.failure = failure;
            record.blocker = blocker;
            record.completed_at_unix_ms = status.is_terminal().then_some(now_unix_ms);
            record.updated_at_unix_ms = now_unix_ms;
            let recovery = AgentRecoveryRecord {
                disposition: disposition.clone(),
                reason: reason.clone(),
                recovered_at_unix_ms: now_unix_ms,
            };
            recovery
                .validate()
                .map_err(AgentExecutionError::InvalidContract)?;
            record.recovery_history.push(recovery);
            if disposition == AgentRecoveryDisposition::VerifyBeforeResume
                && let Some(attempt) = record.attempts.last_mut()
            {
                attempt.status = AgentAttemptStatus::Verifying;
                attempt.completed_at_unix_ms = None;
                record.current_attempt_id = Some(attempt.id.clone());
            }
            push_event(record, "restart_recovery", &reason, now_unix_ms)?;
            decisions.push(AgentRecoveryDecision {
                execution_id,
                disposition,
                status,
                reason,
            });
        }
        Ok(decisions)
    }

    pub fn to_durable_json(&self) -> Result<String, AgentExecutionError> {
        self.validate()?;
        serde_json::to_string(self)
            .map_err(|error| AgentExecutionError::InvalidContract(error.to_string()))
    }

    pub fn from_durable_json(value: &str) -> Result<Self, AgentExecutionError> {
        let service: Self = serde_json::from_str(value)
            .map_err(|error| AgentExecutionError::InvalidContract(error.to_string()))?;
        service.validate()?;
        Ok(service)
    }

    pub fn validate(&self) -> Result<(), AgentExecutionError> {
        if self.schema_version != AGENT_EXECUTION_SERVICE_SCHEMA_VERSION {
            return Err(AgentExecutionError::InvalidContract(format!(
                "Unsupported agent execution service schema version {}",
                self.schema_version
            )));
        }
        if self.max_concurrent == 0
            || self.max_delegation_depth == 0
            || self.max_delegation_depth > eevee_actions::MAX_AGENT_DELEGATION_DEPTH
        {
            return Err(AgentExecutionError::InvalidContract(
                "Persisted agent execution bounds are invalid".into(),
            ));
        }
        self.registry.validate()?;
        let mut idempotency_keys = BTreeSet::new();
        for (id, record) in &self.executions {
            if id != &record.id {
                return Err(AgentExecutionError::InvalidContract(
                    "Agent execution map key does not match its record id".into(),
                ));
            }
            record
                .validate()
                .map_err(AgentExecutionError::InvalidContract)?;
            let current_descriptor = self.require_task_worker(&record.task)?;
            if record.worker_version != current_descriptor.version {
                return Err(AgentExecutionError::InvalidContract(
                    "Agent execution worker version does not match the registered descriptor"
                        .into(),
                ));
            }
            for attempt in &record.attempts {
                let attempt_descriptor =
                    self.registry
                        .descriptor(&attempt.worker_id)
                        .ok_or_else(|| {
                            AgentExecutionError::WorkerNotFound(attempt.worker_id.clone())
                        })?;
                if attempt.worker_version != attempt_descriptor.version {
                    return Err(AgentExecutionError::InvalidContract(
                        "Agent attempt worker version does not match the registered descriptor"
                            .into(),
                    ));
                }
            }
            if !idempotency_keys.insert((
                record.task.worker_id.clone(),
                record.task.idempotency_key.clone(),
            )) {
                return Err(AgentExecutionError::DuplicateIdempotencyKey(
                    record.task.idempotency_key.clone(),
                ));
            }
        }
        if self
            .executions
            .values()
            .filter(|record| record.status.is_active())
            .count()
            > self.max_concurrent
        {
            return Err(AgentExecutionError::InvalidContract(
                "Persisted active executions exceed the concurrency limit".into(),
            ));
        }
        Ok(())
    }

    fn require_task_worker(
        &self,
        task: &AgentTask,
    ) -> Result<&WorkerDescriptor, AgentExecutionError> {
        let descriptor = self
            .registry
            .descriptor(&task.worker_id)
            .ok_or_else(|| AgentExecutionError::WorkerNotFound(task.worker_id.clone()))?;
        if !descriptor.supports(&task.required_capability) {
            return Err(AgentExecutionError::CapabilityMismatch(format!(
                "Worker '{}' does not provide capability '{}'",
                descriptor.id, task.required_capability
            )));
        }
        if !descriptor.privacy.permits(task.data_classification) {
            return Err(AgentExecutionError::PrivacyViolation(format!(
                "Worker '{}' cannot receive {:?} task data",
                descriptor.id, task.data_classification
            )));
        }
        if !descriptor.budget_limits.permits(&task.budget)
            || task.timeout_ms > descriptor.maximum_timeout_ms
        {
            return Err(AgentExecutionError::BudgetViolation(format!(
                "Task budget exceeds worker '{}' limits",
                descriptor.id
            )));
        }
        match (&task.budget.max_cost_microunits, &descriptor.cost_tracking) {
            (Some(_), WorkerCostTracking::Unavailable { reason }) => {
                return Err(AgentExecutionError::BudgetViolation(format!(
                    "A monetary cap cannot be enforced because cost accounting is unavailable: {reason}"
                )));
            }
            (
                Some(_),
                WorkerCostTracking::Metered {
                    currency: worker_currency,
                },
            ) if task.budget.cost_currency.as_deref() != Some(worker_currency.as_str()) => {
                return Err(AgentExecutionError::BudgetViolation(
                    "Task and worker cost currencies do not match".into(),
                ));
            }
            _ => {}
        }
        if descriptor.approval_requirement == ApprovalRequirement::Always && !task.approval_required
        {
            return Err(AgentExecutionError::ApprovalMismatch(
                "Worker requires approval but task attempted to bypass it".into(),
            ));
        }
        if descriptor.approval_requirement == ApprovalRequirement::Never && task.approval_required {
            return Err(AgentExecutionError::ApprovalMismatch(
                "Task cannot invent approval semantics for an autonomous worker".into(),
            ));
        }
        if task
            .success_criteria
            .iter()
            .any(|criterion| criterion.verifier != descriptor.verifier)
        {
            return Err(AgentExecutionError::InvalidContract(
                "Every task success criterion must use the registered worker verifier".into(),
            ));
        }
        Ok(descriptor)
    }

    fn state_mut(
        &mut self,
        execution_id: &AgentExecutionId,
    ) -> Result<&mut AgentExecutionRecord, AgentExecutionError> {
        self.executions
            .get_mut(execution_id)
            .ok_or_else(|| AgentExecutionError::ExecutionNotFound(execution_id.clone()))
    }

    fn fail_verification(
        &mut self,
        execution_id: &AgentExecutionId,
        reason: &str,
        now_unix_ms: u64,
    ) -> Result<&AgentExecutionRecord, AgentExecutionError> {
        let record = self.state_mut(execution_id)?;
        fail_active_attempt(
            record,
            AgentAttemptStatus::Failed,
            AgentExecutionFailure {
                code: "verification_failed".into(),
                message: reason.into(),
                retryable: false,
            },
            now_unix_ms,
        )?;
        self.execution(execution_id)
    }
}

fn task_requires_approval(descriptor: &WorkerDescriptor, task: &AgentTask) -> bool {
    match descriptor.approval_requirement {
        ApprovalRequirement::Never => false,
        ApprovalRequirement::Always => true,
        ApprovalRequirement::ConsequenceBased => task.approval_required,
    }
}

fn validate_material_change_kind(
    kind: MaterialChangeKind,
    previous: &AgentTask,
    replacement: &AgentTask,
) -> Result<(), AgentExecutionError> {
    let input_changed = previous.input != replacement.input;
    let context_changed = previous.context_references != replacement.context_references;
    let worker_changed = previous.worker_id != replacement.worker_id;
    let capability_changed = previous.required_capability != replacement.required_capability;
    let supported = match kind {
        MaterialChangeKind::Parameters | MaterialChangeKind::CorrectedInput => input_changed,
        MaterialChangeKind::NewContext | MaterialChangeKind::RenewedPermission => context_changed,
        MaterialChangeKind::DifferentTool => worker_changed,
        MaterialChangeKind::DifferentStrategy => {
            input_changed || context_changed || worker_changed || capability_changed
        }
        MaterialChangeKind::RepairedDependency | MaterialChangeKind::ChangedEnvironment => {
            input_changed || context_changed || worker_changed
        }
    };
    if supported {
        Ok(())
    } else {
        Err(AgentExecutionError::InvalidContract(format!(
            "Retry change kind '{kind:?}' is not supported by the changed typed task fields"
        )))
    }
}

fn validate_usage_cost(
    usage: &AgentResourceUsage,
    cost_tracking: &WorkerCostTracking,
) -> Result<(), AgentExecutionError> {
    match (cost_tracking, &usage.cost) {
        (
            WorkerCostTracking::Metered { currency: expected },
            CostAccounting::Metered {
                currency: actual, ..
            },
        ) if expected == actual => Ok(()),
        (WorkerCostTracking::Unavailable { .. }, CostAccounting::Unavailable { .. }) => Ok(()),
        (WorkerCostTracking::Metered { .. }, CostAccounting::Unavailable { .. }) => {
            Err(AgentExecutionError::BudgetViolation(
                "Metered worker result omitted enforceable cost accounting".into(),
            ))
        }
        (WorkerCostTracking::Unavailable { .. }, CostAccounting::Metered { .. }) => {
            Err(AgentExecutionError::BudgetViolation(
                "Worker reported a cost despite its unavailable accounting contract".into(),
            ))
        }
        _ => Err(AgentExecutionError::BudgetViolation(
            "Worker result cost currency does not match its registered contract".into(),
        )),
    }
}

pub fn agent_approval_typed_input(task: &AgentTask) -> Value {
    json!({
        "task_id": task.id,
        "goal_id": task.goal_id,
        "step_id": task.step_id,
        "worker_id": task.worker_id,
        "required_capability": task.required_capability,
        "objective": task.objective,
        "success_criterion_ids": task
            .success_criteria
            .iter()
            .map(|criterion| criterion.id.as_str())
            .collect::<Vec<_>>(),
        "input": task.input,
        "data_classification": task.data_classification,
        "budget": task.budget,
        "timeout_ms": task.timeout_ms,
        "delegation_depth": task.delegation_depth,
    })
}

pub fn agent_approval_action_digest(task: &AgentTask) -> String {
    typed_action_digest(
        AGENT_EXECUTION_APPROVAL_CAPABILITY,
        task.worker_id.as_str(),
        &agent_approval_typed_input(task),
    )
}

pub fn canonical_agent_approval_request(
    execution_id: &AgentExecutionId,
    task: &AgentTask,
    now_unix_ms: u64,
) -> Result<CapabilityRequest, AgentExecutionError> {
    task.validate()
        .map_err(AgentExecutionError::InvalidContract)?;
    let typed_input = agent_approval_typed_input(task);
    canonical_bound_approval(BoundApprovalRequest {
        source: ApprovalCompatibilitySource::Kernel,
        actor: "eevee-agent-orchestrator",
        capability: AGENT_EXECUTION_APPROVAL_CAPABILITY,
        goal_id: task.goal_id.as_str(),
        step_id: task.step_id.as_str(),
        invocation_id: execution_id.as_str(),
        proposed_action: "Execute one exact registered worker task",
        consequence: "The registered worker may process the exact typed inputs within the stated budget",
        exact_scope: task.worker_id.as_str(),
        typed_input: &typed_input,
        idempotency_key: &task.idempotency_key,
        requested_at_unix_ms: now_unix_ms,
        expires_at_unix_ms: Some(
            now_unix_ms.saturating_add(AGENT_EXECUTION_APPROVAL_TTL_MS),
        ),
        authorization: ApprovalAuthorization::SingleUse,
        detail: Vec::new(),
    })
    .map_err(AgentExecutionError::InvalidContract)
}

fn validate_exact_approval(
    kernel: &Kernel,
    approval_id: &str,
    execution_id: &AgentExecutionId,
    task: &AgentTask,
    descriptor: &WorkerDescriptor,
    now_unix_ms: u64,
) -> Result<AgentApprovalReference, AgentExecutionError> {
    let approval = kernel
        .approval_history()
        .iter()
        .find(|approval| approval.id == approval_id)
        .ok_or_else(|| {
            AgentExecutionError::ApprovalMismatch(format!("Approval '{approval_id}' was not found"))
        })?;
    let reference =
        validate_approval_contract(approval, execution_id, task, descriptor, now_unix_ms)?;
    kernel
        .authorize_bound_action(
            approval_id,
            &reference.action_digest,
            &reference.idempotency_key,
            now_unix_ms,
        )
        .map_err(AgentExecutionError::ApprovalMismatch)?;
    Ok(reference)
}

fn validate_approval_contract(
    approval: &PendingApproval,
    execution_id: &AgentExecutionId,
    task: &AgentTask,
    descriptor: &WorkerDescriptor,
    now_unix_ms: u64,
) -> Result<AgentApprovalReference, AgentExecutionError> {
    if approval.status != ApprovalStatus::Approved {
        return Err(AgentExecutionError::ApprovalMismatch(format!(
            "Approval '{}' is not active",
            approval.id
        )));
    }
    if approval.capability != AGENT_EXECUTION_APPROVAL_CAPABILITY {
        return Err(AgentExecutionError::ApprovalMismatch(
            "Approval is bound to a different capability".into(),
        ));
    }
    let binding = approval.binding.as_ref().ok_or_else(|| {
        AgentExecutionError::ApprovalMismatch(
            "Legacy approval cannot authorize an agent execution".into(),
        )
    })?;
    binding
        .validate()
        .map_err(AgentExecutionError::ApprovalMismatch)?;
    let digest = agent_approval_action_digest(task);
    if binding.goal_id != task.goal_id.as_str()
        || binding.step_id != task.step_id.as_str()
        || binding.tool_invocation_id != execution_id.as_str()
        || binding.exact_scope != descriptor.id.as_str()
        || binding.action_digest != digest
        || binding.idempotency_key != task.idempotency_key
    {
        return Err(AgentExecutionError::ApprovalMismatch(
            "Approval is bound to a different typed agent action".into(),
        ));
    }
    if binding.expires_at_unix_ms <= now_unix_ms {
        return Err(AgentExecutionError::ApprovalMismatch(format!(
            "Approval '{}' has expired",
            approval.id
        )));
    }
    Ok(AgentApprovalReference {
        approval_id: approval.id.clone(),
        action_digest: digest,
        idempotency_key: task.idempotency_key.clone(),
        expires_at_unix_ms: binding.expires_at_unix_ms,
    })
}

fn task_approach_fingerprint(
    task: &AgentTask,
    descriptor: &WorkerDescriptor,
) -> Result<String, AgentExecutionError> {
    let canonical = canonical_json(&json!({
        "worker_id": descriptor.id,
        "worker_version": descriptor.version,
        "capability": task.required_capability,
        "input": task.input,
        "context_references": task.context_references,
        "success_criterion_ids": task
            .success_criteria
            .iter()
            .map(|criterion| criterion.id.as_str())
            .collect::<Vec<_>>(),
    }));
    let bytes = serde_json::to_vec(&canonical)
        .map_err(|error| AgentExecutionError::InvalidContract(error.to_string()))?;
    Ok(format!("{:x}", Sha256::digest(bytes)))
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

fn current_attempt_mut(
    record: &mut AgentExecutionRecord,
) -> Result<&mut AgentExecutionAttempt, AgentExecutionError> {
    let attempt_id = record.current_attempt_id.clone().ok_or_else(|| {
        AgentExecutionError::InvalidTransition("Execution has no current attempt".into())
    })?;
    record
        .attempts
        .iter_mut()
        .find(|attempt| attempt.id == attempt_id)
        .ok_or_else(|| {
            AgentExecutionError::InvalidTransition(
                "Execution current attempt is missing from history".into(),
            )
        })
}

fn fail_active_attempt(
    record: &mut AgentExecutionRecord,
    attempt_status: AgentAttemptStatus,
    failure: AgentExecutionFailure,
    now_unix_ms: u64,
) -> Result<(), AgentExecutionError> {
    failure
        .validate()
        .map_err(AgentExecutionError::InvalidContract)?;
    let attempt = current_attempt_mut(record)?;
    attempt.status = attempt_status;
    attempt.failure = Some(failure.clone());
    attempt.completed_at_unix_ms = Some(now_unix_ms);
    record.status = AgentExecutionStatus::Failed;
    record.failure = Some(failure);
    record.current_attempt_id = None;
    record.updated_at_unix_ms = now_unix_ms;
    record.completed_at_unix_ms = Some(now_unix_ms);
    push_event(
        record,
        if attempt_status == AgentAttemptStatus::TimedOut {
            "timed_out"
        } else {
            "failed"
        },
        if attempt_status == AgentAttemptStatus::TimedOut {
            "Worker execution timed out without claiming completion"
        } else {
            "Worker execution failed with a structured bounded result"
        },
        now_unix_ms,
    )
}

fn push_event(
    record: &mut AgentExecutionRecord,
    code: &str,
    summary: &str,
    now_unix_ms: u64,
) -> Result<(), AgentExecutionError> {
    let event = AgentExecutionEvent {
        status: record.status,
        code: code.into(),
        summary: summary.into(),
        occurred_at_unix_ms: now_unix_ms,
    };
    event
        .validate()
        .map_err(AgentExecutionError::InvalidContract)?;
    record.event_history.push(event);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use eevee_actions::{
        AgentContextReference, AgentExecutionBudget, AgentRetryPolicy, AgentTaskId, CriterionId,
        EvidenceBasis, EvidenceConfidence, EvidenceExpectation, EvidenceId, EvidenceKind,
        EvidenceReference, EvidenceSource, EvidenceValue, EvidenceVerificationResult, GoalId,
        StepId, VerifierReference, WorkerBudgetLimits, WorkerPrivacyPolicy,
    };
    use eevee_events::CorrelationId;
    use eevee_kernel::{ApprovalAuthorization, ApprovalBinding, CapabilityRequest};

    fn verifier() -> VerifierReference {
        VerifierReference {
            id: "eevee.agent.test-verifier".into(),
            version: "1.0.0".into(),
        }
    }

    fn worker(
        id: &str,
        approval_requirement: ApprovalRequirement,
        resume_policy: InterruptionPolicy,
    ) -> WorkerDescriptor {
        WorkerDescriptor {
            schema_version: AGENT_EXECUTION_SCHEMA_VERSION,
            id: WorkerId::new(id).unwrap(),
            version: "1.0.0".into(),
            description: "Execute one bounded test capability".into(),
            capabilities: vec!["runtime.inspect".into()],
            availability: WorkerAvailability::Available,
            privacy: WorkerPrivacyPolicy {
                processing_scope: WorkerProcessingScope::LocalOnly,
                maximum_classification: AgentDataClassification::Sensitive,
                persists_provider_content: false,
            },
            approval_requirement,
            budget_limits: WorkerBudgetLimits {
                max_wall_clock_ms: 20_000,
                max_tool_calls: 4,
                max_output_bytes: 8_192,
                max_cost_microunits: None,
            },
            default_timeout_ms: 1_000,
            maximum_timeout_ms: 10_000,
            retry_policy: AgentRetryPolicy {
                max_attempts: 2,
                requires_material_change: true,
                retryable_failure_codes: vec!["transient".into(), "agent_timeout".into()],
            },
            idempotency: IdempotencyBehavior::Natural,
            resume_policy,
            verifier: verifier(),
            cost_tracking: WorkerCostTracking::Unavailable {
                reason: "Local test worker has no provider charge".into(),
            },
            required_credentials: Vec::new(),
            required_dependencies: vec!["eevee-runtime".into()],
        }
    }

    fn criterion(id: &str) -> eevee_actions::SuccessCriterion {
        eevee_actions::SuccessCriterion {
            id: CriterionId::new(id).unwrap(),
            description: "The expected runtime predicate was independently observed".into(),
            evidence_kind: EvidenceKind::TestResult,
            verifier: verifier(),
            expectation: EvidenceExpectation::PredicatePassed {
                check_id: "runtime-ready".into(),
            },
        }
    }

    fn task(
        id: &str,
        worker_id: &str,
        idempotency_key: &str,
        approval_required: bool,
    ) -> AgentTask {
        AgentTask {
            schema_version: AGENT_EXECUTION_SCHEMA_VERSION,
            id: AgentTaskId::new(id).unwrap(),
            goal_id: GoalId::new("goal-1").unwrap(),
            step_id: StepId::new(format!("step-{id}")).unwrap(),
            worker_id: WorkerId::new(worker_id).unwrap(),
            required_capability: "runtime.inspect".into(),
            objective: "Inspect one durable runtime projection".into(),
            success_criteria: vec![criterion(&format!("criterion-{id}"))],
            input: json!({"projection":"runtime","revision":1}),
            context_references: vec![AgentContextReference::RuntimeSnapshot {
                snapshot_id: "snapshot-1".into(),
            }],
            data_classification: AgentDataClassification::OwnerPrivate,
            approval_required,
            budget: AgentExecutionBudget {
                max_wall_clock_ms: 5_000,
                max_tool_calls: 2,
                max_output_bytes: 2_048,
                max_cost_microunits: None,
                cost_currency: None,
            },
            timeout_ms: 1_000,
            idempotency_key: idempotency_key.into(),
            parent_execution_id: None,
            delegation_depth: 0,
            max_delegation_depth: 3,
            recovery_valid_for_ms: 60_000,
            created_at_unix_ms: 100,
        }
    }

    fn service_with(
        workers: Vec<WorkerDescriptor>,
        max_concurrent: usize,
        max_depth: u8,
    ) -> AgentExecutionService {
        AgentExecutionService::new(
            AgentWorkerRegistry::new(workers).unwrap(),
            max_concurrent,
            max_depth,
        )
        .unwrap()
    }

    fn usage() -> AgentResourceUsage {
        AgentResourceUsage {
            wall_clock_ms: 50,
            tool_calls: 1,
            output_bytes: 64,
            cost: CostAccounting::Unavailable {
                reason: "Local test worker has no provider charge".into(),
            },
        }
    }

    fn result(now: u64) -> AgentWorkerResult {
        AgentWorkerResult {
            summary: "Runtime projection was inspected".into(),
            output: json!({"runtime_status":"ready"}),
            usage: usage(),
            completed_at_unix_ms: now,
        }
    }

    fn evidence(record: &AgentExecutionRecord, now: u64) -> EvidenceRecord {
        let criterion = &record.task.success_criteria[0];
        EvidenceRecord {
            id: EvidenceId::new(format!("evidence-{}", record.id)).unwrap(),
            goal_id: record.task.goal_id.clone(),
            step_id: Some(record.task.step_id.clone()),
            attempt_id: Some(
                eevee_actions::AttemptId::new(format!("goal-attempt-{}", record.id)).unwrap(),
            ),
            criterion_id: criterion.id.clone(),
            evidence_kind: criterion.evidence_kind.clone(),
            verifier: criterion.verifier.clone(),
            source: EvidenceSource::Agent {
                agent_id: record.task.worker_id.to_string(),
                run_id: record.id.to_string(),
            },
            value: EvidenceValue::Predicate {
                check_id: "runtime-ready".into(),
                passed: true,
            },
            basis: EvidenceBasis::Direct,
            confidence: EvidenceConfidence {
                basis_points: 10_000,
                rationale: "Independent deterministic test verifier".into(),
            },
            references: vec![EvidenceReference::Artifact {
                locator: format!("test://{}", record.id),
                digest: Some("sha256:verified".into()),
            }],
            observed_tool_result_summary: "Runtime status was ready".into(),
            verdict: EvidenceVerdict::Verified,
            verification_result: EvidenceVerificationResult {
                verdict: EvidenceVerdict::Verified,
                summary: "The exact expected predicate passed".into(),
                checked_at_unix_ms: now,
            },
            recorded_at_unix_ms: now,
            rejection_reason: None,
        }
    }

    fn approved_kernel(
        execution_id: &AgentExecutionId,
        task: &AgentTask,
        action_digest: Option<String>,
        now: u64,
    ) -> (Kernel, String) {
        let mut kernel = Kernel::default();
        let digest = action_digest.unwrap_or_else(|| agent_approval_action_digest(task));
        let (approval, _) = kernel
            .request_bound_capability(
                CapabilityRequest {
                    actor: "eevee-agent-orchestrator".into(),
                    capability: AGENT_EXECUTION_APPROVAL_CAPABILITY.into(),
                    scope: task.worker_id.to_string(),
                    reason: "Execute one exact bounded worker task".into(),
                    binding: Some(ApprovalBinding {
                        goal_id: task.goal_id.to_string(),
                        step_id: task.step_id.to_string(),
                        tool_invocation_id: execution_id.to_string(),
                        proposed_action: "Execute one exact worker task".into(),
                        consequence: "The registered worker may perform the exact typed action"
                            .into(),
                        exact_scope: task.worker_id.to_string(),
                        action_digest: digest,
                        idempotency_key: task.idempotency_key.clone(),
                        requested_at_unix_ms: now,
                        expires_at_unix_ms: now + 10_000,
                        authorization: ApprovalAuthorization::SingleUse,
                        detail: Vec::new(),
                    }),
                },
                CorrelationId::new("agent-approval-request"),
            )
            .unwrap();
        kernel
            .resolve_approval_as(
                &approval.id,
                true,
                "owner",
                now + 1,
                CorrelationId::new("agent-approval-resolution"),
            )
            .unwrap();
        (kernel, approval.id)
    }

    #[test]
    fn vertical_execution_completes_only_with_direct_verified_evidence() {
        let worker = worker(
            "eevee.worker.read",
            ApprovalRequirement::Never,
            InterruptionPolicy::ResumeAutomatically,
        );
        let mut service = service_with(vec![worker], 2, 2);
        let execution_id = AgentExecutionId::new("execution-1").unwrap();
        service
            .enqueue(
                execution_id.clone(),
                task("1", "eevee.worker.read", "key-1", false),
                100,
            )
            .unwrap();
        let kernel = Kernel::default();
        service
            .start(
                &execution_id,
                AgentExecutionAttemptId::new("attempt-1").unwrap(),
                200,
                &kernel,
                None,
            )
            .unwrap();
        service
            .record_worker_result(&execution_id, result(250), 250)
            .unwrap();
        let proof = evidence(service.execution(&execution_id).unwrap(), 260);
        let mut kernel = Kernel::default();
        let completed = service
            .complete_verification(&execution_id, vec![proof], 260, &mut kernel)
            .unwrap();

        assert_eq!(completed.status, AgentExecutionStatus::Completed);
        assert_eq!(completed.evidence.len(), 1);
        assert_eq!(completed.completed_at_unix_ms, Some(260));
        completed.validate().unwrap();
    }

    #[test]
    fn failed_verification_prevents_completion() {
        let mut service = service_with(
            vec![worker(
                "eevee.worker.verify",
                ApprovalRequirement::Never,
                InterruptionPolicy::VerifyBeforeResume,
            )],
            1,
            1,
        );
        let execution_id = AgentExecutionId::new("execution-verify").unwrap();
        service
            .enqueue(
                execution_id.clone(),
                task("verify", "eevee.worker.verify", "key-verify", false),
                100,
            )
            .unwrap();
        service
            .start(
                &execution_id,
                AgentExecutionAttemptId::new("attempt-verify").unwrap(),
                200,
                &Kernel::default(),
                None,
            )
            .unwrap();
        service
            .record_worker_result(&execution_id, result(250), 250)
            .unwrap();
        let failed = service
            .complete_verification(&execution_id, Vec::new(), 260, &mut Kernel::default())
            .unwrap();
        assert_eq!(failed.status, AgentExecutionStatus::Failed);
        assert_eq!(
            failed.failure.as_ref().map(|failure| failure.code.as_str()),
            Some("verification_failed")
        );
        assert!(failed.evidence.is_empty());
    }

    #[test]
    fn exact_approval_cannot_authorize_different_parameters() {
        let mut service = service_with(
            vec![worker(
                "eevee.worker.write",
                ApprovalRequirement::Always,
                InterruptionPolicy::RenewApproval,
            )],
            1,
            1,
        );
        let execution_id = AgentExecutionId::new("execution-approved").unwrap();
        let approved_task = task("approved", "eevee.worker.write", "key-approved", true);
        service
            .enqueue(execution_id.clone(), approved_task.clone(), 100)
            .unwrap();
        let (wrong_kernel, wrong_approval_id) = approved_kernel(
            &execution_id,
            &approved_task,
            Some("digest-for-different-input".into()),
            150,
        );
        let error = service
            .start(
                &execution_id,
                AgentExecutionAttemptId::new("attempt-approved").unwrap(),
                200,
                &wrong_kernel,
                Some(&wrong_approval_id),
            )
            .unwrap_err();
        assert!(matches!(error, AgentExecutionError::ApprovalMismatch(_)));

        let (kernel, approval_id) = approved_kernel(&execution_id, &approved_task, None, 150);
        assert!(
            service
                .start(
                    &execution_id,
                    AgentExecutionAttemptId::new("attempt-approved").unwrap(),
                    200,
                    &kernel,
                    Some(&approval_id),
                )
                .is_ok()
        );
    }

    #[test]
    fn canonical_agent_approval_adapter_binds_goal_step_execution_and_typed_input() {
        let execution_id = AgentExecutionId::new("execution-adapter").unwrap();
        let task = task("adapter", "eevee.worker.write", "key-adapter", true);
        let request = canonical_agent_approval_request(&execution_id, &task, 1_000).unwrap();
        let binding = request.binding.unwrap();
        assert_eq!(request.capability, AGENT_EXECUTION_APPROVAL_CAPABILITY);
        assert_eq!(binding.goal_id, task.goal_id.as_str());
        assert_eq!(binding.step_id, task.step_id.as_str());
        assert_eq!(binding.tool_invocation_id, execution_id.as_str());
        assert_eq!(binding.exact_scope, task.worker_id.as_str());
        assert_eq!(binding.action_digest, agent_approval_action_digest(&task));
        assert_eq!(binding.idempotency_key, task.idempotency_key);
        assert_eq!(
            binding.expires_at_unix_ms,
            1_000 + AGENT_EXECUTION_APPROVAL_TTL_MS
        );
    }

    #[test]
    fn expired_approval_fails_closed() {
        let mut service = service_with(
            vec![worker(
                "eevee.worker.expiring",
                ApprovalRequirement::Always,
                InterruptionPolicy::RenewApproval,
            )],
            1,
            1,
        );
        let execution_id = AgentExecutionId::new("execution-expiring").unwrap();
        let task = task("expiring", "eevee.worker.expiring", "key-expiring", true);
        service
            .enqueue(execution_id.clone(), task.clone(), 100)
            .unwrap();
        let (kernel, approval_id) = approved_kernel(&execution_id, &task, None, 150);
        let error = service
            .start(
                &execution_id,
                AgentExecutionAttemptId::new("attempt-expiring").unwrap(),
                10_151,
                &kernel,
                Some(&approval_id),
            )
            .unwrap_err();
        assert!(error.to_string().contains("expired"));
    }

    #[test]
    fn concurrency_and_recursive_delegation_are_bounded() {
        let descriptor = worker(
            "eevee.worker.bounded",
            ApprovalRequirement::Never,
            InterruptionPolicy::ResumeAutomatically,
        );
        let mut service = service_with(vec![descriptor], 1, 1);
        let first = AgentExecutionId::new("execution-first").unwrap();
        service
            .enqueue(
                first.clone(),
                task("first", "eevee.worker.bounded", "key-first", false),
                100,
            )
            .unwrap();
        service
            .start(
                &first,
                AgentExecutionAttemptId::new("attempt-first").unwrap(),
                200,
                &Kernel::default(),
                None,
            )
            .unwrap();

        let second = AgentExecutionId::new("execution-second").unwrap();
        service
            .enqueue(
                second.clone(),
                task("second", "eevee.worker.bounded", "key-second", false),
                100,
            )
            .unwrap();
        assert_eq!(
            service
                .start(
                    &second,
                    AgentExecutionAttemptId::new("attempt-second").unwrap(),
                    200,
                    &Kernel::default(),
                    None,
                )
                .unwrap_err(),
            AgentExecutionError::ConcurrencyLimitReached { limit: 1 }
        );

        let mut too_deep = task("too-deep", "eevee.worker.bounded", "key-too-deep", false);
        too_deep.parent_execution_id = Some(first);
        too_deep.delegation_depth = 2;
        too_deep.max_delegation_depth = 2;
        let error = service
            .enqueue(
                AgentExecutionId::new("execution-too-deep").unwrap(),
                too_deep,
                100,
            )
            .unwrap_err();
        assert_eq!(
            error,
            AgentExecutionError::RecursionLimitReached { limit: 1 }
        );
    }

    #[test]
    fn unchanged_failures_are_not_retried_and_attempt_limit_is_enforced() {
        let mut service = service_with(
            vec![worker(
                "eevee.worker.retry",
                ApprovalRequirement::Never,
                InterruptionPolicy::ResumeAutomatically,
            )],
            1,
            1,
        );
        let execution_id = AgentExecutionId::new("execution-retry").unwrap();
        service
            .enqueue(
                execution_id.clone(),
                task("retry", "eevee.worker.retry", "key-retry", false),
                100,
            )
            .unwrap();
        service
            .start(
                &execution_id,
                AgentExecutionAttemptId::new("attempt-retry-1").unwrap(),
                200,
                &Kernel::default(),
                None,
            )
            .unwrap();
        service
            .fail(
                &execution_id,
                AgentExecutionFailure {
                    code: "transient".into(),
                    message: "The selected local input was temporarily unavailable".into(),
                    retryable: true,
                },
                250,
            )
            .unwrap();
        let unchanged = service
            .prepare_retry(
                &execution_id,
                AgentRetryRequest {
                    replacement_input: json!({"projection":"runtime","revision":1}),
                    replacement_worker_id: None,
                    replacement_capability: None,
                    replacement_context_references: None,
                    change_kind: MaterialChangeKind::NewContext,
                    change_description: "Claimed context refresh".into(),
                    changed_at_unix_ms: 300,
                },
            )
            .unwrap_err();
        assert_eq!(unchanged, AgentExecutionError::MaterialChangeRequired);

        service
            .prepare_retry(
                &execution_id,
                AgentRetryRequest {
                    replacement_input: json!({"projection":"runtime","revision":2}),
                    replacement_worker_id: None,
                    replacement_capability: None,
                    replacement_context_references: None,
                    change_kind: MaterialChangeKind::CorrectedInput,
                    change_description: "Selected the repaired durable revision".into(),
                    changed_at_unix_ms: 310,
                },
            )
            .unwrap();
        service
            .start(
                &execution_id,
                AgentExecutionAttemptId::new("attempt-retry-2").unwrap(),
                320,
                &Kernel::default(),
                None,
            )
            .unwrap();
        service
            .fail(
                &execution_id,
                AgentExecutionFailure {
                    code: "transient".into(),
                    message: "The repaired dependency remained unavailable".into(),
                    retryable: true,
                },
                350,
            )
            .unwrap();
        let exhausted = service
            .prepare_retry(
                &execution_id,
                AgentRetryRequest {
                    replacement_input: json!({"projection":"runtime","revision":3}),
                    replacement_worker_id: None,
                    replacement_capability: None,
                    replacement_context_references: None,
                    change_kind: MaterialChangeKind::RepairedDependency,
                    change_description: "A second dependency repair was observed".into(),
                    changed_at_unix_ms: 360,
                },
            )
            .unwrap_err();
        assert_eq!(
            exhausted,
            AgentExecutionError::AttemptsExhausted(execution_id)
        );
    }

    #[test]
    fn failed_execution_can_adapt_to_a_different_registered_worker() {
        let first_worker = worker(
            "eevee.worker.strategy-a",
            ApprovalRequirement::Never,
            InterruptionPolicy::ResumeAutomatically,
        );
        let second_worker = worker(
            "eevee.worker.strategy-b",
            ApprovalRequirement::Never,
            InterruptionPolicy::VerifyBeforeResume,
        );
        let mut service = service_with(vec![first_worker, second_worker], 1, 1);
        let execution_id = AgentExecutionId::new("execution-strategy").unwrap();
        service
            .enqueue(
                execution_id.clone(),
                task("strategy", "eevee.worker.strategy-a", "key-strategy", false),
                100,
            )
            .unwrap();
        service
            .start(
                &execution_id,
                AgentExecutionAttemptId::new("attempt-strategy-a").unwrap(),
                200,
                &Kernel::default(),
                None,
            )
            .unwrap();
        service
            .fail(
                &execution_id,
                AgentExecutionFailure {
                    code: "transient".into(),
                    message: "The first local strategy could not read the projection".into(),
                    retryable: true,
                },
                220,
            )
            .unwrap();
        service
            .prepare_retry(
                &execution_id,
                AgentRetryRequest {
                    replacement_input: json!({"projection":"runtime","revision":1}),
                    replacement_worker_id: Some(WorkerId::new("eevee.worker.strategy-b").unwrap()),
                    replacement_capability: None,
                    replacement_context_references: None,
                    change_kind: MaterialChangeKind::DifferentTool,
                    change_description: "Selected the independent registered fallback worker"
                        .into(),
                    changed_at_unix_ms: 230,
                },
            )
            .unwrap();
        service
            .start(
                &execution_id,
                AgentExecutionAttemptId::new("attempt-strategy-b").unwrap(),
                240,
                &Kernel::default(),
                None,
            )
            .unwrap();
        let record = service.execution(&execution_id).unwrap();
        assert_eq!(
            record.attempts[0].worker_id.as_str(),
            "eevee.worker.strategy-a"
        );
        assert_eq!(
            record.attempts[1].worker_id.as_str(),
            "eevee.worker.strategy-b"
        );
    }

    #[test]
    fn timeout_and_budget_exhaustion_are_recorded_honestly() {
        let descriptor = worker(
            "eevee.worker.budget",
            ApprovalRequirement::Never,
            InterruptionPolicy::ResumeAutomatically,
        );
        let mut service = service_with(vec![descriptor], 2, 1);
        let timeout_id = AgentExecutionId::new("execution-timeout").unwrap();
        service
            .enqueue(
                timeout_id.clone(),
                task("timeout", "eevee.worker.budget", "key-timeout", false),
                100,
            )
            .unwrap();
        service
            .start(
                &timeout_id,
                AgentExecutionAttemptId::new("attempt-timeout").unwrap(),
                200,
                &Kernel::default(),
                None,
            )
            .unwrap();
        assert_eq!(
            service.enforce_timeouts(1_200).unwrap(),
            vec![timeout_id.clone()]
        );
        let timeout = service.execution(&timeout_id).unwrap();
        assert_eq!(timeout.status, AgentExecutionStatus::Failed);
        assert_eq!(
            timeout
                .failure
                .as_ref()
                .map(|failure| failure.code.as_str()),
            Some("agent_timeout")
        );
        assert_eq!(timeout.attempts[0].status, AgentAttemptStatus::TimedOut);

        let budget_id = AgentExecutionId::new("execution-budget").unwrap();
        service
            .enqueue(
                budget_id.clone(),
                task("budget", "eevee.worker.budget", "key-budget", false),
                100,
            )
            .unwrap();
        service
            .start(
                &budget_id,
                AgentExecutionAttemptId::new("attempt-budget").unwrap(),
                200,
                &Kernel::default(),
                None,
            )
            .unwrap();
        let mut over_budget = usage();
        over_budget.output_bytes = 2_049;
        let failed = service.record_usage(&budget_id, over_budget, 220).unwrap();
        assert_eq!(failed.status, AgentExecutionStatus::Failed);
        assert_eq!(
            failed.failure.as_ref().map(|failure| failure.code.as_str()),
            Some("budget_exhausted")
        );
    }

    #[test]
    fn restart_round_trip_requeues_only_safe_work_without_claiming_completion() {
        let descriptor = worker(
            "eevee.worker.recover",
            ApprovalRequirement::Never,
            InterruptionPolicy::ResumeAutomatically,
        );
        let mut service = service_with(vec![descriptor], 1, 1);
        let execution_id = AgentExecutionId::new("execution-recover").unwrap();
        service
            .enqueue(
                execution_id.clone(),
                task("recover", "eevee.worker.recover", "key-recover", false),
                100,
            )
            .unwrap();
        service
            .start(
                &execution_id,
                AgentExecutionAttemptId::new("attempt-recover").unwrap(),
                200,
                &Kernel::default(),
                None,
            )
            .unwrap();

        let durable = service.to_durable_json().unwrap();
        let mut restored = AgentExecutionService::from_durable_json(&durable).unwrap();
        let decisions = restored.recover_after_restart(300).unwrap();
        assert_eq!(
            decisions[0].disposition,
            AgentRecoveryDisposition::ResumeQueued
        );
        let recovered = restored.execution(&execution_id).unwrap();
        assert_eq!(recovered.status, AgentExecutionStatus::Queued);
        assert_eq!(recovered.completed_at_unix_ms, None);
        assert_eq!(
            recovered.attempts[0].status,
            AgentAttemptStatus::Interrupted
        );

        restored
            .start(
                &execution_id,
                AgentExecutionAttemptId::new("attempt-recover-2").unwrap(),
                320,
                &Kernel::default(),
                None,
            )
            .unwrap();
    }

    #[test]
    fn verify_before_resume_uses_verifier_without_rerunning_worker() {
        let descriptor = worker(
            "eevee.worker.recover-verify",
            ApprovalRequirement::Never,
            InterruptionPolicy::VerifyBeforeResume,
        );
        let mut service = service_with(vec![descriptor], 1, 1);
        let execution_id = AgentExecutionId::new("execution-recover-verify").unwrap();
        service
            .enqueue(
                execution_id.clone(),
                task(
                    "recover-verify",
                    "eevee.worker.recover-verify",
                    "key-recover-verify",
                    false,
                ),
                100,
            )
            .unwrap();
        service
            .start(
                &execution_id,
                AgentExecutionAttemptId::new("attempt-recover-verify").unwrap(),
                200,
                &Kernel::default(),
                None,
            )
            .unwrap();
        service
            .record_worker_result(&execution_id, result(250), 250)
            .unwrap();

        let durable = service.to_durable_json().unwrap();
        let mut restored = AgentExecutionService::from_durable_json(&durable).unwrap();
        let decisions = restored.recover_after_restart(300).unwrap();
        assert_eq!(
            decisions[0].disposition,
            AgentRecoveryDisposition::VerifyBeforeResume
        );
        assert_eq!(restored.execution(&execution_id).unwrap().attempts.len(), 1);
        let proof = evidence(restored.execution(&execution_id).unwrap(), 310);
        let completed = restored
            .complete_verification(&execution_id, vec![proof], 310, &mut Kernel::default())
            .unwrap();
        assert_eq!(completed.status, AgentExecutionStatus::Completed);
        assert_eq!(completed.attempts.len(), 1);
    }

    #[test]
    fn interrupted_running_side_effect_can_only_finish_through_direct_recovery_evidence() {
        let descriptor = worker(
            "eevee.worker.side-effect-verifier",
            ApprovalRequirement::Never,
            InterruptionPolicy::VerifyBeforeResume,
        );
        let mut service = service_with(vec![descriptor], 1, 1);
        let execution_id = AgentExecutionId::new("execution-side-effect").unwrap();
        service
            .enqueue(
                execution_id.clone(),
                task(
                    "side-effect",
                    "eevee.worker.side-effect-verifier",
                    "key-side-effect",
                    false,
                ),
                100,
            )
            .unwrap();
        service
            .start(
                &execution_id,
                AgentExecutionAttemptId::new("attempt-side-effect").unwrap(),
                200,
                &Kernel::default(),
                None,
            )
            .unwrap();

        let decisions = service.recover_after_restart(250).unwrap();
        assert_eq!(
            decisions[0].disposition,
            AgentRecoveryDisposition::VerifyBeforeResume
        );
        let recovering = service.execution(&execution_id).unwrap();
        assert_eq!(recovering.status, AgentExecutionStatus::Verifying);
        assert!(recovering.attempts[0].result.is_none());
        let proof = evidence(recovering, 260);
        let completed = service
            .complete_verification(&execution_id, vec![proof], 260, &mut Kernel::default())
            .unwrap();
        assert_eq!(completed.status, AgentExecutionStatus::Completed);
        assert_eq!(completed.attempts.len(), 1);
        assert!(completed.attempts[0].result.is_none());
        assert_eq!(completed.attempts[0].evidence_ids.len(), 1);
    }

    #[test]
    fn stale_and_external_work_do_not_resume_automatically() {
        let mut stale_service = service_with(
            vec![worker(
                "eevee.worker.stale",
                ApprovalRequirement::Never,
                InterruptionPolicy::ResumeAutomatically,
            )],
            1,
            1,
        );
        let stale_id = AgentExecutionId::new("execution-stale").unwrap();
        let mut stale_task = task("stale", "eevee.worker.stale", "key-stale", false);
        stale_task.recovery_valid_for_ms = 100;
        stale_service
            .enqueue(stale_id.clone(), stale_task, 100)
            .unwrap();
        stale_service
            .start(
                &stale_id,
                AgentExecutionAttemptId::new("attempt-stale").unwrap(),
                150,
                &Kernel::default(),
                None,
            )
            .unwrap();
        let stale_decisions = stale_service.recover_after_restart(201).unwrap();
        assert_eq!(
            stale_decisions[0].disposition,
            AgentRecoveryDisposition::NoLongerValid
        );
        assert_eq!(
            stale_service.execution(&stale_id).unwrap().status,
            AgentExecutionStatus::Failed
        );

        let mut external = worker(
            "eevee.worker.external",
            ApprovalRequirement::Never,
            InterruptionPolicy::ResumeAutomatically,
        );
        external.privacy = WorkerPrivacyPolicy {
            processing_scope: WorkerProcessingScope::ExternalProvider {
                provider_reference: "provider-account-reference".into(),
            },
            maximum_classification: AgentDataClassification::OwnerPrivate,
            persists_provider_content: false,
        };
        let mut external_service = service_with(vec![external], 1, 1);
        let external_id = AgentExecutionId::new("execution-external").unwrap();
        external_service
            .enqueue(
                external_id.clone(),
                task("external", "eevee.worker.external", "key-external", false),
                100,
            )
            .unwrap();
        external_service
            .start(
                &external_id,
                AgentExecutionAttemptId::new("attempt-external").unwrap(),
                150,
                &Kernel::default(),
                None,
            )
            .unwrap();
        let external_decisions = external_service.recover_after_restart(200).unwrap();
        assert_eq!(
            external_decisions[0].disposition,
            AgentRecoveryDisposition::ManualIntervention
        );
        assert_eq!(
            external_service.execution(&external_id).unwrap().status,
            AgentExecutionStatus::Blocked
        );
    }

    #[test]
    fn restart_requires_new_approval_for_consequential_work() {
        let descriptor = worker(
            "eevee.worker.renew",
            ApprovalRequirement::Always,
            InterruptionPolicy::RenewApproval,
        );
        let mut service = service_with(vec![descriptor], 1, 1);
        let execution_id = AgentExecutionId::new("execution-renew").unwrap();
        let task = task("renew", "eevee.worker.renew", "key-renew", true);
        service
            .enqueue(execution_id.clone(), task.clone(), 100)
            .unwrap();
        let (kernel, approval_id) = approved_kernel(&execution_id, &task, None, 150);
        service
            .start(
                &execution_id,
                AgentExecutionAttemptId::new("attempt-renew").unwrap(),
                200,
                &kernel,
                Some(&approval_id),
            )
            .unwrap();
        let decisions = service.recover_after_restart(250).unwrap();
        assert_eq!(
            decisions[0].disposition,
            AgentRecoveryDisposition::RenewApproval
        );
        let recovered = service.execution(&execution_id).unwrap();
        assert_eq!(recovered.status, AgentExecutionStatus::AwaitingApproval);
        assert!(recovered.approval.is_none());
        assert_ne!(recovered.status, AgentExecutionStatus::Completed);
    }

    #[test]
    fn future_schema_and_secret_provider_payloads_fail_closed() {
        let mut service = service_with(
            vec![worker(
                "eevee.worker.schema",
                ApprovalRequirement::Never,
                InterruptionPolicy::ResumeAutomatically,
            )],
            1,
            1,
        );
        let execution_id = AgentExecutionId::new("execution-schema").unwrap();
        service
            .enqueue(
                execution_id.clone(),
                task("schema", "eevee.worker.schema", "key-schema", false),
                100,
            )
            .unwrap();
        let mut durable: Value = serde_json::from_str(&service.to_durable_json().unwrap()).unwrap();
        durable["schema_version"] = Value::from(AGENT_EXECUTION_SERVICE_SCHEMA_VERSION + 1);
        assert!(AgentExecutionService::from_durable_json(&durable.to_string()).is_err());

        service
            .start(
                &execution_id,
                AgentExecutionAttemptId::new("attempt-schema").unwrap(),
                200,
                &Kernel::default(),
                None,
            )
            .unwrap();
        let leaked = AgentWorkerResult {
            summary: "Provider returned bearer hidden-value".into(),
            output: json!({"status":"ready"}),
            usage: usage(),
            completed_at_unix_ms: 250,
        };
        assert!(
            service
                .record_worker_result(&execution_id, leaked, 250)
                .unwrap_err()
                .to_string()
                .contains("raw credentials")
        );
    }

    // A finished execution becomes a report the owner can see.
    //
    // Driven through the real lifecycle — enqueue, start, worker result,
    // verification — rather than by hand-assembling a record, because the
    // thing being tested is that a *genuinely completed* execution produces a
    // report, and a record built field by field in a test can be completed in
    // ways the service would never allow.

    use eevee_actions::reporting::report_from_execution;

    fn run_to_completion() -> AgentExecutionRecord {
        let worker = worker(
            "eevee.worker.read",
            ApprovalRequirement::Never,
            InterruptionPolicy::ResumeAutomatically,
        );
        let mut service = service_with(vec![worker], 2, 2);
        let execution_id = AgentExecutionId::new("report-1").unwrap();
        service
            .enqueue(
                execution_id.clone(),
                task("1", "eevee.worker.read", "key-1", false),
                100,
            )
            .unwrap();
        let kernel = Kernel::default();
        service
            .start(
                &execution_id,
                AgentExecutionAttemptId::new("attempt-1").unwrap(),
                200,
                &kernel,
                None,
            )
            .unwrap();
        service
            .record_worker_result(&execution_id, result(250), 250)
            .unwrap();
        let proof = evidence(service.execution(&execution_id).unwrap(), 260);
        let mut kernel = Kernel::default();
        service
            .complete_verification(&execution_id, vec![proof], 260, &mut kernel)
            .unwrap()
            .clone()
    }

    #[test]
    fn a_completed_execution_produces_a_report() {
        // `agent_reports` has held zero rows for the life of the database, not
        // because delegation never ran but because nothing converted a finished
        // execution into a report. This is that conversion.
        let record = run_to_completion();
        let report = report_from_execution(&record).expect("a finished execution reports");

        assert_eq!(report.status, eevee_actions::AgentReportStatus::Completed);
        assert_eq!(report.agent_id, record.task.worker_id.to_string());
        assert!(!report.task.is_empty());
        assert_eq!(report.duration_ms, Some(160));
    }

    #[test]
    fn the_report_carries_the_evidence_that_justified_it() {
        // "Can I trust it" has to have an answer that is not "because it said
        // so". The execution refuses to complete without direct verified
        // evidence for every criterion; the report carries the receipts.
        let record = run_to_completion();
        let report = report_from_execution(&record).unwrap();
        assert_eq!(report.verification_evidence.len(), record.evidence.len());
        assert!(!report.verification_evidence.is_empty());
    }

    #[test]
    fn an_unfinished_execution_reports_nothing() {
        // A report is a claim, and Eevee is held to "never claim a result
        // without direct evidence". A running job has none yet.
        let worker = worker(
            "eevee.worker.read",
            ApprovalRequirement::Never,
            InterruptionPolicy::ResumeAutomatically,
        );
        let mut service = service_with(vec![worker], 2, 2);
        let execution_id = AgentExecutionId::new("report-2").unwrap();
        service
            .enqueue(
                execution_id.clone(),
                task("1", "eevee.worker.read", "key-2", false),
                100,
            )
            .unwrap();
        let running = service.execution(&execution_id).unwrap();
        assert!(report_from_execution(running).is_none());
    }
}
