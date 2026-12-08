//! Production adapters and owner-safe projections for canonical agent execution.
//!
//! This module intentionally contains no worker transport. It binds existing
//! Hermes planning and Phase 3 registered-tool execution to explicit worker
//! contracts while unsupported external workers remain honestly unavailable.

use eevee_actions::{
    AGENT_EXECUTION_SCHEMA_VERSION, AgentContextReference, AgentDataClassification,
    AgentExecutionBudget, AgentExecutionRecord, AgentExecutionStatus, AgentResourceUsage,
    AgentRetryPolicy, AgentTask, AgentTaskId, AgentWorkerResult, ApprovalRequirement, AttemptId,
    CostAccounting, CriterionId, EvidenceBasis, EvidenceConfidence, EvidenceExpectation,
    EvidenceId, EvidenceKind, EvidenceRecord, EvidenceReference, EvidenceSource, EvidenceValue,
    EvidenceVerdict, EvidenceVerificationResult, GoalId, IdempotencyBehavior, InterruptionPolicy,
    StepId, SuccessCriterion, VerifierReference, WorkerAvailability, WorkerBudgetLimits,
    WorkerCostTracking, WorkerDescriptor, WorkerId, WorkerPrivacyPolicy, WorkerProcessingScope,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{AgentExecutionError, AgentExecutionService, AgentWorkerRegistry, GoalReceiptSummary};

pub const AGENT_EXECUTION_COORDINATOR_SCHEMA_VERSION: u16 = 1;
pub const HERMES_PLANNER_WORKER_ID: &str = "eevee.worker.hermes-planner";
pub const REGISTERED_TOOL_WORKER_ID: &str = "eevee.worker.registered-tool-executor";
pub const YOUTUBE_ANALYTICS_WORKER_ID: &str = "eevee.worker.youtube-analytics";
pub const EXTERNAL_RESEARCH_WORKER_ID: &str = "eevee.worker.external-research";
pub const HERMES_PLAN_CAPABILITY: &str = "eevee.plan.goal";
pub const REGISTERED_TOOL_CAPABILITY: &str = "eevee.tools.execute-registered";
pub const HERMES_PLAN_VERIFIER_ID: &str = "eevee.verifier.hermes-plan-structure";
pub const REGISTERED_TOOL_VERIFIER_ID: &str = "eevee.verifier.registered-tool-goal";

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AgentExecutionCoordinator {
    schema_version: u16,
    service: AgentExecutionService,
}

impl Default for AgentExecutionCoordinator {
    fn default() -> Self {
        Self::new().expect("Eevee's canonical worker descriptors must be valid")
    }
}

impl AgentExecutionCoordinator {
    pub fn new() -> Result<Self, AgentExecutionError> {
        Ok(Self {
            schema_version: AGENT_EXECUTION_COORDINATOR_SCHEMA_VERSION,
            service: AgentExecutionService::eevee_defaults(eevee_worker_registry()?)?,
        })
    }

    pub fn service(&self) -> &AgentExecutionService {
        &self.service
    }

    pub fn service_mut(&mut self) -> &mut AgentExecutionService {
        &mut self.service
    }

    pub fn projections(&self) -> Vec<AgentExecutionUiProjection> {
        self.service
            .executions()
            .map(AgentExecutionUiProjection::from)
            .collect()
    }

    pub fn to_durable_json(&self) -> Result<String, AgentExecutionError> {
        self.validate()?;
        serde_json::to_string(self)
            .map_err(|error| AgentExecutionError::InvalidContract(error.to_string()))
    }

    pub fn from_durable_json(value: &str) -> Result<Self, AgentExecutionError> {
        let coordinator: Self = serde_json::from_str(value)
            .map_err(|error| AgentExecutionError::InvalidContract(error.to_string()))?;
        coordinator.validate()?;
        Ok(coordinator)
    }

    pub fn validate(&self) -> Result<(), AgentExecutionError> {
        if self.schema_version != AGENT_EXECUTION_COORDINATOR_SCHEMA_VERSION {
            return Err(AgentExecutionError::InvalidContract(format!(
                "Unsupported agent execution coordinator schema version {}",
                self.schema_version
            )));
        }
        self.service.validate()
    }
}

pub fn eevee_worker_registry() -> Result<AgentWorkerRegistry, AgentExecutionError> {
    AgentWorkerRegistry::new([
        hermes_planner_descriptor(),
        registered_tool_worker_descriptor(),
        unavailable_external_descriptor(
            YOUTUBE_ANALYTICS_WORKER_ID,
            "eevee.analytics.youtube",
            "YouTube Analytics worker is not connected to the canonical executor",
            "youtube-analytics-oauth",
        ),
        unavailable_external_descriptor(
            EXTERNAL_RESEARCH_WORKER_ID,
            "eevee.research.external",
            "External research worker has no approved provider adapter",
            "external-research-provider",
        ),
    ])
}

pub fn hermes_planner_descriptor() -> WorkerDescriptor {
    WorkerDescriptor {
        schema_version: AGENT_EXECUTION_SCHEMA_VERSION,
        id: WorkerId::new(HERMES_PLANNER_WORKER_ID).expect("static worker id is valid"),
        version: "1.0.0".into(),
        description:
            "Produce one bounded structured plan through Eevee's protected Hermes transport".into(),
        capabilities: vec![HERMES_PLAN_CAPABILITY.into()],
        availability: WorkerAvailability::Available,
        privacy: WorkerPrivacyPolicy {
            processing_scope: WorkerProcessingScope::ExternalProvider {
                provider_reference: "hermes-runtime-provider".into(),
            },
            maximum_classification: AgentDataClassification::OwnerPrivate,
            persists_provider_content: false,
        },
        approval_requirement: ApprovalRequirement::Never,
        budget_limits: WorkerBudgetLimits {
            max_wall_clock_ms: 120_000,
            max_tool_calls: 0,
            max_output_bytes: 64 * 1_024,
            max_cost_microunits: None,
        },
        default_timeout_ms: 60_000,
        maximum_timeout_ms: 120_000,
        retry_policy: AgentRetryPolicy {
            max_attempts: 2,
            requires_material_change: true,
            retryable_failure_codes: vec![
                "hermes_transport_repaired".into(),
                "hermes_context_changed".into(),
            ],
        },
        idempotency: IdempotencyBehavior::Keyed,
        // A provider process killed before it returned a complete structured
        // plan has no result that can be verified. The linked goal records a
        // restart blocker; a renewed owner action creates a fresh planning
        // execution instead of pretending the interrupted call can resume.
        resume_policy: InterruptionPolicy::NeverResume,
        verifier: VerifierReference {
            id: HERMES_PLAN_VERIFIER_ID.into(),
            version: "1.0.0".into(),
        },
        cost_tracking: WorkerCostTracking::Unavailable {
            reason: "Hermes transport does not expose trustworthy per-task cost metering".into(),
        },
        required_credentials: vec!["hermes-client-credential".into()],
        required_dependencies: vec!["hermes-local-transport".into()],
    }
}

pub fn registered_tool_worker_descriptor() -> WorkerDescriptor {
    WorkerDescriptor {
        schema_version: AGENT_EXECUTION_SCHEMA_VERSION,
        id: WorkerId::new(REGISTERED_TOOL_WORKER_ID).expect("static worker id is valid"),
        version: "1.0.0".into(),
        description:
            "Execute one exact action selected from Eevee's authoritative Phase 3 tool registry"
                .into(),
        capabilities: vec![REGISTERED_TOOL_CAPABILITY.into()],
        availability: WorkerAvailability::Available,
        privacy: WorkerPrivacyPolicy {
            processing_scope: WorkerProcessingScope::LocalOnly,
            maximum_classification: AgentDataClassification::Sensitive,
            persists_provider_content: false,
        },
        approval_requirement: ApprovalRequirement::ConsequenceBased,
        budget_limits: WorkerBudgetLimits {
            max_wall_clock_ms: 60_000,
            max_tool_calls: 1,
            max_output_bytes: 64 * 1_024,
            max_cost_microunits: None,
        },
        default_timeout_ms: 30_000,
        maximum_timeout_ms: 60_000,
        retry_policy: AgentRetryPolicy {
            max_attempts: 3,
            requires_material_change: true,
            retryable_failure_codes: vec![
                "tool_dependency_repaired".into(),
                "tool_input_corrected".into(),
                "tool_environment_changed".into(),
            ],
        },
        idempotency: IdempotencyBehavior::Keyed,
        resume_policy: InterruptionPolicy::VerifyBeforeResume,
        verifier: VerifierReference {
            id: REGISTERED_TOOL_VERIFIER_ID.into(),
            version: "1.0.0".into(),
        },
        cost_tracking: WorkerCostTracking::Unavailable {
            reason: "Local registered-tool execution has no provider cost meter".into(),
        },
        required_credentials: Vec::new(),
        required_dependencies: vec!["eevee-phase3-tool-registry".into()],
    }
}

fn unavailable_external_descriptor(
    worker_id: &str,
    capability: &str,
    reason: &str,
    credential: &str,
) -> WorkerDescriptor {
    WorkerDescriptor {
        schema_version: AGENT_EXECUTION_SCHEMA_VERSION,
        id: WorkerId::new(worker_id).expect("static worker id is valid"),
        version: "0.0.0-unavailable".into(),
        description: format!("Unavailable external worker contract for {capability}"),
        capabilities: vec![capability.into()],
        availability: WorkerAvailability::Unavailable {
            reason: reason.into(),
            permanent: false,
        },
        privacy: WorkerPrivacyPolicy {
            processing_scope: WorkerProcessingScope::ExternalProvider {
                provider_reference: format!("{worker_id}.provider"),
            },
            maximum_classification: AgentDataClassification::Public,
            persists_provider_content: false,
        },
        approval_requirement: ApprovalRequirement::ConsequenceBased,
        budget_limits: WorkerBudgetLimits {
            max_wall_clock_ms: 60_000,
            max_tool_calls: 0,
            max_output_bytes: 32 * 1_024,
            max_cost_microunits: None,
        },
        default_timeout_ms: 30_000,
        maximum_timeout_ms: 60_000,
        retry_policy: AgentRetryPolicy {
            max_attempts: 1,
            requires_material_change: true,
            retryable_failure_codes: Vec::new(),
        },
        idempotency: IdempotencyBehavior::None,
        resume_policy: InterruptionPolicy::NeverResume,
        verifier: VerifierReference {
            id: format!("{worker_id}.verifier"),
            version: "0.0.0-unavailable".into(),
        },
        cost_tracking: WorkerCostTracking::Unavailable {
            reason: "No canonical provider adapter is available to report cost".into(),
        },
        required_credentials: vec![credential.into()],
        required_dependencies: vec!["canonical-provider-adapter".into()],
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct HermesPlanningTaskRequest {
    pub task_id: AgentTaskId,
    pub goal_id: GoalId,
    pub step_id: StepId,
    pub objective: String,
    pub planning_input: Value,
    #[serde(default)]
    pub context_references: Vec<AgentContextReference>,
    pub data_classification: AgentDataClassification,
    pub idempotency_key: String,
    pub created_at_unix_ms: u64,
}

pub fn hermes_planning_task(request: HermesPlanningTaskRequest) -> Result<AgentTask, String> {
    let task = AgentTask {
        schema_version: AGENT_EXECUTION_SCHEMA_VERSION,
        id: request.task_id,
        goal_id: request.goal_id,
        step_id: request.step_id,
        worker_id: WorkerId::new(HERMES_PLANNER_WORKER_ID)?,
        required_capability: HERMES_PLAN_CAPABILITY.into(),
        objective: request.objective,
        success_criteria: vec![predicate_criterion(
            "hermes-plan-structured",
            "Hermes returned a bounded plan that passed structural validation",
            HERMES_PLAN_VERIFIER_ID,
            "hermes-plan-structure-valid",
        )?],
        input: request.planning_input,
        context_references: request.context_references,
        data_classification: request.data_classification,
        approval_required: false,
        budget: AgentExecutionBudget {
            max_wall_clock_ms: 60_000,
            max_tool_calls: 0,
            max_output_bytes: 32 * 1_024,
            max_cost_microunits: None,
            cost_currency: None,
        },
        timeout_ms: 60_000,
        idempotency_key: request.idempotency_key,
        parent_execution_id: None,
        delegation_depth: 0,
        max_delegation_depth: 3,
        recovery_valid_for_ms: 5 * 60 * 1_000,
        created_at_unix_ms: request.created_at_unix_ms,
    };
    task.validate()?;
    Ok(task)
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RegisteredToolAgentTaskRequest {
    pub task_id: AgentTaskId,
    pub goal_id: GoalId,
    pub step_id: StepId,
    pub objective: String,
    pub tool_id: String,
    pub tool_version: String,
    pub tool_arguments_digest: String,
    pub approval_required: bool,
    pub idempotency_key: String,
    pub timeout_ms: u64,
    pub created_at_unix_ms: u64,
}

pub fn registered_tool_agent_task(
    request: RegisteredToolAgentTaskRequest,
) -> Result<AgentTask, String> {
    let task = AgentTask {
        schema_version: AGENT_EXECUTION_SCHEMA_VERSION,
        id: request.task_id,
        goal_id: request.goal_id,
        step_id: request.step_id,
        worker_id: WorkerId::new(REGISTERED_TOOL_WORKER_ID)?,
        required_capability: REGISTERED_TOOL_CAPABILITY.into(),
        objective: request.objective,
        success_criteria: vec![predicate_criterion(
            "registered-tool-goal-completed",
            "The Phase 3 goal completed with its own direct verified evidence",
            REGISTERED_TOOL_VERIFIER_ID,
            "phase3-goal-completed-with-evidence",
        )?],
        input: json!({
            "tool_id": request.tool_id,
            "tool_version": request.tool_version,
            "tool_arguments_digest": request.tool_arguments_digest,
        }),
        context_references: Vec::new(),
        data_classification: AgentDataClassification::Sensitive,
        approval_required: request.approval_required,
        budget: AgentExecutionBudget {
            max_wall_clock_ms: request.timeout_ms,
            max_tool_calls: 1,
            max_output_bytes: 64 * 1_024,
            max_cost_microunits: None,
            cost_currency: None,
        },
        timeout_ms: request.timeout_ms,
        idempotency_key: request.idempotency_key,
        parent_execution_id: None,
        delegation_depth: 0,
        max_delegation_depth: 3,
        recovery_valid_for_ms: 5 * 60 * 1_000,
        created_at_unix_ms: request.created_at_unix_ms,
    };
    task.validate()?;
    Ok(task)
}

fn predicate_criterion(
    id: &str,
    description: &str,
    verifier_id: &str,
    check_id: &str,
) -> Result<SuccessCriterion, String> {
    Ok(SuccessCriterion {
        id: CriterionId::new(id)?,
        description: description.into(),
        evidence_kind: EvidenceKind::TestResult,
        verifier: VerifierReference {
            id: verifier_id.into(),
            version: "1.0.0".into(),
        },
        expectation: EvidenceExpectation::PredicatePassed {
            check_id: check_id.into(),
        },
    })
}

pub fn registered_tool_worker_result(
    summary: &GoalReceiptSummary,
    usage: AgentResourceUsage,
    completed_at_unix_ms: u64,
) -> Result<AgentWorkerResult, String> {
    let result = AgentWorkerResult {
        summary: if summary.verified {
            "Phase 3 registered-tool goal returned a verified result".into()
        } else {
            "Phase 3 registered-tool goal did not return verified completion".into()
        },
        output: json!({
            "phase3_goal_id": summary.goal_id,
            "status": summary.status,
            "verified": summary.verified,
            "evidence_id": summary.evidence_id,
            "blocker_present": summary.blocker.is_some(),
        }),
        usage,
        completed_at_unix_ms,
    };
    result.validate()?;
    Ok(result)
}

pub fn registered_tool_completion_evidence(
    record: &AgentExecutionRecord,
    summary: &GoalReceiptSummary,
    now_unix_ms: u64,
) -> Result<EvidenceRecord, String> {
    if summary.goal_id != record.task.goal_id.as_str()
        || summary.status != eevee_actions::GoalStatus::Completed
        || !summary.verified
    {
        return Err(
            "Phase 3 goal completion evidence is absent, unverified, or bound to another goal"
                .into(),
        );
    }
    let source_evidence_id = summary
        .evidence_id
        .as_deref()
        .ok_or_else(|| "Verified Phase 3 completion omitted its evidence id".to_string())?;
    let criterion = record
        .task
        .success_criteria
        .first()
        .ok_or_else(|| "Registered-tool agent task has no success criterion".to_string())?;
    let evidence = EvidenceRecord {
        id: EvidenceId::new(format!("agent-proof-{}", record.id))?,
        goal_id: record.task.goal_id.clone(),
        step_id: Some(record.task.step_id.clone()),
        attempt_id: Some(AttemptId::new(format!("agent-goal-attempt-{}", record.id))?),
        criterion_id: criterion.id.clone(),
        evidence_kind: criterion.evidence_kind.clone(),
        verifier: criterion.verifier.clone(),
        source: EvidenceSource::Runtime {
            component: "eevee-phase3-goal-execution".into(),
            snapshot_id: source_evidence_id.into(),
        },
        value: EvidenceValue::Predicate {
            check_id: "phase3-goal-completed-with-evidence".into(),
            passed: true,
        },
        basis: EvidenceBasis::Direct,
        confidence: EvidenceConfidence {
            basis_points: 10_000,
            rationale: "Canonical Phase 3 goal state contained direct verified evidence".into(),
        },
        references: vec![EvidenceReference::Log {
            source: "eevee-goal-execution".into(),
            locator: source_evidence_id.into(),
        }],
        observed_tool_result_summary:
            "The registered Phase 3 goal completed and cited its verified evidence".into(),
        verdict: EvidenceVerdict::Verified,
        verification_result: EvidenceVerificationResult {
            verdict: EvidenceVerdict::Verified,
            summary: "Phase 3 goal completion and evidence binding were verified".into(),
            checked_at_unix_ms: now_unix_ms,
        },
        recorded_at_unix_ms: now_unix_ms,
        rejection_reason: None,
    };
    evidence.validate()?;
    Ok(evidence)
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentCostAvailability {
    Metered,
    Unavailable,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AgentCostUiProjection {
    pub availability: AgentCostAvailability,
    pub currency: Option<String>,
    pub accrued_microunits: Option<u64>,
    pub unavailable_reason: Option<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AgentExecutionUiProjection {
    pub execution_id: String,
    pub goal_id: String,
    pub step_id: String,
    pub objective: String,
    pub worker_id: String,
    pub worker_version: String,
    pub status: AgentExecutionStatus,
    pub attempt_count: usize,
    pub max_attempts: u8,
    pub wall_clock_used_ms: u64,
    pub wall_clock_budget_ms: u64,
    pub tool_calls_used: u32,
    pub tool_calls_budget: u32,
    pub output_bytes_used: u64,
    pub output_bytes_budget: u64,
    pub cost: AgentCostUiProjection,
    pub verified_evidence_ids: Vec<String>,
    pub failure_code: Option<String>,
    pub failure_summary: Option<String>,
    pub blocker_code: Option<String>,
    pub blocker_summary: Option<String>,
    pub updated_at_unix_ms: u64,
}

impl From<&AgentExecutionRecord> for AgentExecutionUiProjection {
    fn from(record: &AgentExecutionRecord) -> Self {
        let cost = match &record.usage.cost {
            CostAccounting::Metered {
                currency,
                accrued_microunits,
            } => AgentCostUiProjection {
                availability: AgentCostAvailability::Metered,
                currency: Some(currency.clone()),
                accrued_microunits: Some(*accrued_microunits),
                unavailable_reason: None,
            },
            CostAccounting::Unavailable { reason } => AgentCostUiProjection {
                availability: AgentCostAvailability::Unavailable,
                currency: None,
                accrued_microunits: None,
                unavailable_reason: Some(reason.clone()),
            },
        };
        Self {
            execution_id: record.id.to_string(),
            goal_id: record.task.goal_id.to_string(),
            step_id: record.task.step_id.to_string(),
            objective: record.task.objective.clone(),
            worker_id: record.task.worker_id.to_string(),
            worker_version: record.worker_version.clone(),
            status: record.status,
            attempt_count: record.attempts.len(),
            max_attempts: record.max_attempts,
            wall_clock_used_ms: record.usage.wall_clock_ms,
            wall_clock_budget_ms: record.task.budget.max_wall_clock_ms,
            tool_calls_used: record.usage.tool_calls,
            tool_calls_budget: record.task.budget.max_tool_calls,
            output_bytes_used: record.usage.output_bytes,
            output_bytes_budget: record.task.budget.max_output_bytes,
            cost,
            verified_evidence_ids: record
                .evidence
                .iter()
                .filter(|evidence| evidence.verdict == EvidenceVerdict::Verified)
                .map(|evidence| evidence.id.to_string())
                .collect(),
            failure_code: record.failure.as_ref().map(|failure| failure.code.clone()),
            failure_summary: record
                .failure
                .as_ref()
                .map(|failure| failure.message.clone()),
            blocker_code: record.blocker.as_ref().map(|blocker| blocker.code.clone()),
            blocker_summary: record
                .blocker
                .as_ref()
                .map(|blocker| blocker.message.clone()),
            updated_at_unix_ms: record.updated_at_unix_ms,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AgentExecutionAuditMetadata {
    pub execution_id: String,
    pub task_id: String,
    pub goal_id: String,
    pub step_id: String,
    pub worker_id: String,
    pub worker_version: String,
    pub status: AgentExecutionStatus,
    pub attempt_count: usize,
    pub verified_evidence_count: usize,
    pub failure_code: Option<String>,
    pub blocker_code: Option<String>,
    pub event_code: String,
    pub occurred_at_unix_ms: u64,
}

pub fn agent_execution_audit_metadata(
    record: &AgentExecutionRecord,
    event_code: &str,
    occurred_at_unix_ms: u64,
) -> Result<AgentExecutionAuditMetadata, String> {
    eevee_actions::validate_secret_safe_text(event_code)?;
    if event_code.trim().is_empty() || occurred_at_unix_ms == 0 {
        return Err("Agent audit metadata requires an event code and timestamp".into());
    }
    Ok(AgentExecutionAuditMetadata {
        execution_id: record.id.to_string(),
        task_id: record.task.id.to_string(),
        goal_id: record.task.goal_id.to_string(),
        step_id: record.task.step_id.to_string(),
        worker_id: record.task.worker_id.to_string(),
        worker_version: record.worker_version.clone(),
        status: record.status,
        attempt_count: record.attempts.len(),
        verified_evidence_count: record
            .evidence
            .iter()
            .filter(|evidence| evidence.verdict == EvidenceVerdict::Verified)
            .count(),
        failure_code: record.failure.as_ref().map(|failure| failure.code.clone()),
        blocker_code: record.blocker.as_ref().map(|blocker| blocker.code.clone()),
        event_code: event_code.into(),
        occurred_at_unix_ms,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use eevee_actions::{
        AgentExecutionAttemptId, AgentExecutionFailure, AgentExecutionId, AgentRecoveryDisposition,
        MaterialChangeKind,
    };
    use eevee_kernel::Kernel;

    fn registered_task(id: &str, approval_required: bool) -> AgentTask {
        registered_tool_agent_task(RegisteredToolAgentTaskRequest {
            task_id: AgentTaskId::new(format!("task-{id}")).unwrap(),
            goal_id: GoalId::new(format!("goal-{id}")).unwrap(),
            step_id: StepId::new(format!("step-{id}")).unwrap(),
            objective: format!("Inspect registered runtime state for {id}"),
            tool_id: "eevee.runtime.inspect".into(),
            tool_version: "1.0.0".into(),
            tool_arguments_digest: format!("sha256-{id}"),
            approval_required,
            idempotency_key: format!("key-{id}"),
            timeout_ms: 1_000,
            created_at_unix_ms: 100,
        })
        .unwrap()
    }

    #[test]
    fn production_registry_is_valid_and_unsupported_external_workers_are_honest() {
        let registry = eevee_worker_registry().unwrap();
        assert!(
            registry
                .descriptor(&WorkerId::new(HERMES_PLANNER_WORKER_ID).unwrap())
                .unwrap()
                .availability
                .may_start()
        );
        let youtube = registry
            .descriptor(&WorkerId::new(YOUTUBE_ANALYTICS_WORKER_ID).unwrap())
            .unwrap();
        assert!(matches!(
            youtube.availability,
            WorkerAvailability::Unavailable {
                permanent: false,
                ..
            }
        ));
        assert!(matches!(
            youtube.cost_tracking,
            WorkerCostTracking::Unavailable { .. }
        ));
    }

    #[test]
    fn hermes_adapter_rejects_sensitive_external_context_and_raw_secrets() {
        let task = hermes_planning_task(HermesPlanningTaskRequest {
            task_id: AgentTaskId::new("task-hermes").unwrap(),
            goal_id: GoalId::new("goal-hermes").unwrap(),
            step_id: StepId::new("step-hermes").unwrap(),
            objective: "Plan one bounded local inspection".into(),
            planning_input: json!({"scope":"runtime"}),
            context_references: Vec::new(),
            data_classification: AgentDataClassification::Sensitive,
            idempotency_key: "key-hermes".into(),
            created_at_unix_ms: 100,
        })
        .unwrap();
        let mut coordinator = AgentExecutionCoordinator::new().unwrap();
        let error = coordinator
            .service_mut()
            .enqueue(
                AgentExecutionId::new("execution-hermes").unwrap(),
                task,
                100,
            )
            .unwrap_err();
        assert!(matches!(error, AgentExecutionError::PrivacyViolation(_)));

        let leaked = hermes_planning_task(HermesPlanningTaskRequest {
            task_id: AgentTaskId::new("task-hermes-leak").unwrap(),
            goal_id: GoalId::new("goal-hermes-leak").unwrap(),
            step_id: StepId::new("step-hermes-leak").unwrap(),
            objective: "Plan one bounded local inspection".into(),
            planning_input: json!({"provider_payload":"must-not-persist"}),
            context_references: Vec::new(),
            data_classification: AgentDataClassification::OwnerPrivate,
            idempotency_key: "key-hermes-leak".into(),
            created_at_unix_ms: 100,
        });
        assert!(leaked.unwrap_err().contains("raw provider payload"));
    }

    #[test]
    fn registered_tool_projection_and_audit_omit_typed_arguments() {
        let mut coordinator = AgentExecutionCoordinator::new().unwrap();
        let execution_id = AgentExecutionId::new("execution-projection").unwrap();
        let mut task = registered_task("projection", false);
        task.input = json!({
            "tool_id":"eevee.runtime.inspect",
            "tool_version":"1.0.0",
            "tool_arguments_digest":"owner-private-marker"
        });
        coordinator
            .service_mut()
            .enqueue(execution_id.clone(), task, 100)
            .unwrap();
        let record = coordinator.service().execution(&execution_id).unwrap();
        let projection = AgentExecutionUiProjection::from(record);
        let audit = agent_execution_audit_metadata(record, "queued", 101).unwrap();
        let projection_json = serde_json::to_string(&projection).unwrap();
        let audit_json = serde_json::to_string(&audit).unwrap();
        assert!(!projection_json.contains("owner-private-marker"));
        assert!(!audit_json.contains("owner-private-marker"));
        assert_eq!(
            projection.cost.availability,
            AgentCostAvailability::Unavailable
        );
        assert_eq!(audit.event_code, "queued");
    }

    #[test]
    fn phase3_completion_adapter_requires_exact_verified_goal_evidence() {
        let mut coordinator = AgentExecutionCoordinator::new().unwrap();
        let execution_id = AgentExecutionId::new("execution-proof").unwrap();
        coordinator
            .service_mut()
            .enqueue(execution_id.clone(), registered_task("proof", false), 100)
            .unwrap();
        coordinator
            .service_mut()
            .start(
                &execution_id,
                AgentExecutionAttemptId::new("attempt-proof").unwrap(),
                120,
                &Kernel::default(),
                None,
            )
            .unwrap();
        let summary = GoalReceiptSummary {
            goal_id: "goal-proof".into(),
            status: eevee_actions::GoalStatus::Completed,
            evidence_id: Some("phase3-evidence-proof".into()),
            verified: true,
            blocker: None,
        };
        coordinator
            .service_mut()
            .record_worker_result(
                &execution_id,
                registered_tool_worker_result(
                    &summary,
                    AgentResourceUsage {
                        wall_clock_ms: 10,
                        tool_calls: 1,
                        output_bytes: 32,
                        cost: CostAccounting::Unavailable {
                            reason: "Local registered tool has no provider cost".into(),
                        },
                    },
                    130,
                )
                .unwrap(),
                130,
            )
            .unwrap();
        let proof = registered_tool_completion_evidence(
            coordinator.service().execution(&execution_id).unwrap(),
            &summary,
            140,
        )
        .unwrap();
        let completed = coordinator
            .service_mut()
            .complete_verification(&execution_id, vec![proof], 140, &mut Kernel::default())
            .unwrap();
        assert_eq!(completed.status, AgentExecutionStatus::Completed);

        let wrong = GoalReceiptSummary {
            goal_id: "goal-other".into(),
            status: eevee_actions::GoalStatus::Completed,
            evidence_id: Some("other-evidence".into()),
            verified: true,
            blocker: None,
        };
        assert!(registered_tool_completion_evidence(completed, &wrong, 150).is_err());
    }

    #[test]
    fn coordinator_persistence_preserves_interruption_without_inventing_completion() {
        let mut coordinator = AgentExecutionCoordinator::new().unwrap();
        let execution_id = AgentExecutionId::new("execution-restart").unwrap();
        coordinator
            .service_mut()
            .enqueue(execution_id.clone(), registered_task("restart", false), 100)
            .unwrap();
        coordinator
            .service_mut()
            .start(
                &execution_id,
                AgentExecutionAttemptId::new("attempt-restart").unwrap(),
                120,
                &Kernel::default(),
                None,
            )
            .unwrap();
        let durable = coordinator.to_durable_json().unwrap();
        let mut restored = AgentExecutionCoordinator::from_durable_json(&durable).unwrap();
        let decisions = restored.service_mut().recover_after_restart(130).unwrap();
        assert_eq!(
            decisions[0].disposition,
            AgentRecoveryDisposition::VerifyBeforeResume
        );
        assert_ne!(
            restored.service().execution(&execution_id).unwrap().status,
            AgentExecutionStatus::Completed
        );
    }

    #[test]
    fn failures_and_material_retries_remain_bounded_in_projection() {
        let mut coordinator = AgentExecutionCoordinator::new().unwrap();
        let execution_id = AgentExecutionId::new("execution-failure").unwrap();
        coordinator
            .service_mut()
            .enqueue(execution_id.clone(), registered_task("failure", false), 100)
            .unwrap();
        coordinator
            .service_mut()
            .start(
                &execution_id,
                AgentExecutionAttemptId::new("attempt-failure").unwrap(),
                120,
                &Kernel::default(),
                None,
            )
            .unwrap();
        coordinator
            .service_mut()
            .fail(
                &execution_id,
                AgentExecutionFailure {
                    code: "tool_input_corrected".into(),
                    message: "The selected typed input could not be verified".into(),
                    retryable: true,
                },
                130,
            )
            .unwrap();
        let projection = AgentExecutionUiProjection::from(
            coordinator.service().execution(&execution_id).unwrap(),
        );
        assert_eq!(
            projection.failure_code.as_deref(),
            Some("tool_input_corrected")
        );
        assert_eq!(projection.attempt_count, 1);
        assert_eq!(projection.max_attempts, 3);

        let unchanged = coordinator.service_mut().prepare_retry(
            &execution_id,
            crate::AgentRetryRequest {
                replacement_input: json!({
                    "tool_id":"eevee.runtime.inspect",
                    "tool_version":"1.0.0",
                    "tool_arguments_digest":"sha256-failure"
                }),
                replacement_worker_id: None,
                replacement_capability: None,
                replacement_context_references: None,
                change_kind: MaterialChangeKind::CorrectedInput,
                change_description: "Claimed input correction".into(),
                changed_at_unix_ms: 140,
            },
        );
        assert!(matches!(
            unchanged,
            Err(AgentExecutionError::MaterialChangeRequired)
        ));
    }
}
