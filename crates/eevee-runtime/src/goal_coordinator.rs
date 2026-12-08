use eevee_actions::{
    ApprovalDecision, ApprovalRequirement, AttemptId, BlockerCategory, BlockerId, BlockerRecord,
    BriefingNavigationReceipt, BriefingOpenedResourceEvidence, CriterionId, EvidenceBasis,
    EvidenceConfidence, EvidenceExpectation, EvidenceId, EvidenceKind, EvidenceRecord,
    EvidenceReference, EvidenceSource, EvidenceValue, EvidenceVerdict, EvidenceVerificationResult,
    ExecutionFailure, FailureCategory, GoalDefinition, GoalId, GoalStatus, IdempotencyBehavior,
    InvocationId, MaterialChangeKind, PlannedGoalStep, StepId, StepStatus, SuccessCriterion,
    ToolAction, ToolInvocation, ToolInvocationOutcome, ToolInvocationReceipt,
    ToolVerificationMethod, VerifierReference,
};
use eevee_capabilities::{
    CapabilityExecutionId, CapabilityExecutionRecord, CapabilityExecutionStatus,
    CognitiveAttemptOutcome, CognitiveDemandId, CognitiveDemandStatus, EvidenceAuthority,
    FailureCategory as CognitiveFailureCategory, FailureEntry, FailureEntryId,
    VerificationEnvironment, VerificationObservation, VerificationRecordId, WorkerTier,
};
use eevee_domains::{InterruptionValue, ThoughtOrigin, ThoughtRecord, ThoughtSensitivity};
use eevee_events::{
    AuditEvent, CorrelationId, DomainEvent, EventEnvelope, EventPayload, ProjectionEvent,
};
use eevee_kernel::{ApprovalAuthorization, ApprovalStatus, PendingApproval};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

use super::{
    ApprovalCompatibilitySource, BoundApprovalRequest, EeveeRuntime, ExecutorBackedTool,
    GoalRetryRequest, RecoveryVerificationRequest, canonical_bound_approval, now_unix_ms,
};
use crate::machine_access::machine_mutation_approval;

const PLANNING_RESTART_BLOCKER_CODE: &str = "planning_interrupted_by_restart";

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RegisteredGoalRequest {
    pub owner_request: String,
    pub objective: String,
    pub tool_id: String,
    pub arguments: Value,
    #[serde(default)]
    pub exact_scope: Option<String>,
    #[serde(default)]
    pub consequence: Option<String>,
    #[serde(default)]
    pub context_fingerprint: Option<String>,
}

/// One immutable, registered step in a durable owner goal.
///
/// `id` is a plan-local identifier. Dependencies refer to these local ids;
/// the coordinator expands them into goal-bound durable step ids.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RegisteredGoalPlanStepRequest {
    pub id: String,
    pub objective: String,
    pub tool_id: String,
    pub arguments: Value,
    #[serde(default)]
    pub depends_on: Vec<String>,
}

/// A real executable plan. Every step is resolved against the authoritative
/// registry before any durable state is created, so a partially valid plan
/// can never enter the ledger.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RegisteredGoalPlanRequest {
    pub owner_request: String,
    pub objective: String,
    pub steps: Vec<RegisteredGoalPlanStepRequest>,
}

struct ResolvedRegisteredGoalPlan {
    steps: Vec<PlannedGoalStep>,
    total_attempt_budget: u16,
    goal_criterion: SuccessCriterion,
}

#[derive(Clone, Debug, PartialEq)]
pub enum GoalDispatch {
    Execute {
        goal_id: GoalId,
        invocation: Box<ToolInvocation>,
    },
    AwaitingApproval {
        goal_id: GoalId,
        approval_id: String,
    },
    Verifying {
        goal_id: GoalId,
    },
    Blocked {
        goal_id: GoalId,
        reason: String,
    },
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct GoalReceiptSummary {
    pub goal_id: String,
    pub status: GoalStatus,
    pub evidence_id: Option<String>,
    pub verified: bool,
    pub blocker: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DeputyCapabilityCompletion {
    pub job_id: String,
    pub outcome: Option<String>,
    pub error: Option<String>,
    pub artifacts: Vec<String>,
    pub finished_at_unix_ms: u64,
    pub verified_source_reference: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BoundActionAuthorization {
    pub approval_id: String,
    pub action_signature: String,
    pub action_digest: String,
    pub idempotency_key: String,
}

impl EeveeRuntime {
    pub fn tool_registry(&self) -> &super::ToolRegistry {
        &self.tool_registry
    }

    pub fn goal_execution(&self) -> &super::GoalExecutionService {
        &self.goal_execution
    }

    /// Creates and enters the durable planning state before any model or
    /// external planner is invoked.
    pub fn begin_registered_goal_planning_at(
        &mut self,
        owner_request: String,
        objective: String,
        now: u64,
    ) -> Result<GoalId, String> {
        validate_planning_identity(&owner_request, &objective)?;
        let ordinal = self.goal_execution.goals().count().saturating_add(1);
        let goal_id = GoalId::new(format!("goal-{now}-{ordinal}"))?;
        self.goal_execution
            .create_goal(
                GoalDefinition {
                    id: goal_id.clone(),
                    owner_request,
                    objective: objective.clone(),
                    owner: "owner".into(),
                    correlation_id: format!("{goal_id}.correlation"),
                    // The exact aggregate attempt budget is committed with the
                    // validated plan. Planning itself never consumes this
                    // provisional execution attempt.
                    max_attempts: 1,
                    success_criteria: vec![planning_success_criterion()?],
                },
                now,
            )
            .map_err(|error| error.to_string())?;
        self.goal_execution
            .start_planning(&goal_id, now)
            .map_err(|error| error.to_string())?;

        let correlation_id = CorrelationId::new(format!("{goal_id}-planning-started"));
        self.record(EventEnvelope::new(
            EventPayload::Domain(DomainEvent::GoalCreated {
                goal_id: goal_id.to_string(),
                objective,
            }),
            "owner",
            "eevee-goal-planning",
            correlation_id.clone(),
        ));
        self.record_goal_projection(&goal_id, correlation_id);
        Ok(goal_id)
    }

    /// Records a failed or malformed planning result against the already
    /// durable goal. Repeating the exact unchanged failure does not append a
    /// duplicate blocker.
    pub fn record_registered_goal_planning_blocker_at(
        &mut self,
        goal_id: &GoalId,
        code: String,
        message: String,
        required_action: String,
        now: u64,
    ) -> Result<BlockerId, String> {
        let message = sanitize_planning_blocker_text(&message, 4_096);
        let required_action = sanitize_planning_blocker_text(&required_action, 1_024);
        validate_planning_blocker_fields(&code, &message, &required_action)?;
        let goal = self
            .goal_execution
            .goal(goal_id)
            .map_err(|error| error.to_string())?;
        if goal.plan.is_some() || !matches!(goal.status, GoalStatus::Planning | GoalStatus::Blocked)
        {
            return Err(format!(
                "Goal '{goal_id}' cannot record a planning blocker after planning ended"
            ));
        }
        if let Some(existing) = goal.blockers.iter().find(|blocker| {
            blocker.active
                && blocker.step_id.is_none()
                && blocker.code == code
                && blocker.message == message
                && blocker.required_action == required_action
        }) {
            return Ok(existing.id.clone());
        }

        let blocker_id = BlockerId::new(format!(
            "{goal_id}.planning-{}",
            goal.blockers.len().saturating_add(1)
        ))?;
        self.goal_execution
            .record_planning_blocker(
                eevee_actions::BlockerRecord {
                    id: blocker_id.clone(),
                    goal_id: goal_id.clone(),
                    step_id: None,
                    category: eevee_actions::BlockerCategory::Technical,
                    code,
                    message,
                    required_action,
                    active: true,
                    created_at_unix_ms: now,
                    resolved_at_unix_ms: None,
                },
                now,
            )
            .map_err(|error| error.to_string())?;
        self.record_goal_projection(
            goal_id,
            CorrelationId::new(format!("{goal_id}-planning-blocked")),
        );
        Ok(blocker_id)
    }

    /// Resumes only a planner invocation that was interrupted by a process
    /// restart. Exact durable identity is required so a later unrelated owner
    /// request cannot reuse the existing goal id.
    pub fn resume_registered_goal_planning_at(
        &mut self,
        goal_id: &GoalId,
        owner_request: &str,
        objective: &str,
        now: u64,
    ) -> Result<(), String> {
        validate_planning_identity(owner_request, objective)?;
        let blocker_ids = {
            let goal = self
                .goal_execution
                .goal(goal_id)
                .map_err(|error| error.to_string())?;
            if goal.plan.is_some() || goal.status != GoalStatus::Blocked {
                return Err(format!(
                    "Goal '{goal_id}' is not blocked during pre-execution planning"
                ));
            }
            if goal.owner_request != owner_request || goal.objective != objective {
                return Err(
                    "Planning retry identity does not match the durable owner request and objective"
                        .into(),
                );
            }
            let active = goal
                .blockers
                .iter()
                .filter(|blocker| blocker.active)
                .collect::<Vec<_>>();
            if active.is_empty()
                || active.iter().any(|blocker| {
                    blocker.step_id.is_some() || blocker.code != PLANNING_RESTART_BLOCKER_CODE
                })
            {
                return Err(
                    "Only restart-interrupted planning may resume without a revised goal".into(),
                );
            }
            active
                .into_iter()
                .map(|blocker| blocker.id.clone())
                .collect::<Vec<_>>()
        };

        let checkpoint = self.goal_execution.clone();
        for blocker_id in blocker_ids {
            if let Err(error) = self
                .goal_execution
                .resolve_blocker(goal_id, &blocker_id, now)
            {
                self.goal_execution = checkpoint;
                return Err(error.to_string());
            }
        }
        let resumed = self
            .goal_execution
            .goal(goal_id)
            .map_err(|error| error.to_string())?;
        if resumed.status != GoalStatus::Planning
            || resumed.plan.is_some()
            || resumed.completed_at_unix_ms.is_some()
        {
            self.goal_execution = checkpoint;
            return Err("Planning retry did not preserve a non-completed planning goal".into());
        }
        self.record_goal_projection(
            goal_id,
            CorrelationId::new(format!("{goal_id}-planning-retried")),
        );
        Ok(())
    }

    /// Purely validates a planner-produced plan against one existing durable
    /// planning goal. This does not add blockers, resolve blockers, dispatch
    /// work, emit events, or otherwise mutate runtime state.
    pub fn validate_registered_goal_plan_for(
        &self,
        goal_id: &GoalId,
        request: &RegisteredGoalPlanRequest,
    ) -> Result<(), String> {
        let goal = self
            .goal_execution
            .goal(goal_id)
            .map_err(|error| error.to_string())?;
        if goal.plan.is_some() || !matches!(goal.status, GoalStatus::Planning | GoalStatus::Blocked)
        {
            return Err(format!(
                "Goal '{goal_id}' cannot commit a plan while {:?}",
                goal.status
            ));
        }
        validate_goal_plan_request(request)?;
        if request.owner_request != goal.owner_request {
            return Err(
                "Planned owner request does not exactly match the durable owner request".into(),
            );
        }
        if request.objective != goal.objective {
            return Err(
                "Planned objective does not exactly match the durable parsed objective".into(),
            );
        }

        let resolved = self.resolve_registered_goal_plan(goal_id, &request.steps)?;
        let mut validation_state = self.goal_execution.clone();
        validation_state
            .commit_preplanned_goal(
                goal_id,
                resolved.steps,
                vec![resolved.goal_criterion],
                resolved.total_attempt_budget,
                goal.updated_at_unix_ms,
            )
            .map_err(|error| error.to_string())?;
        Ok(())
    }

    /// Commits a planner-produced plan to an existing durable planning goal.
    ///
    /// Invalid output is retained as an exact planning blocker. A valid later
    /// plan resolves those blockers, preserves their audit records, and only
    /// then becomes executable.
    pub fn commit_registered_goal_plan_at(
        &mut self,
        goal_id: &GoalId,
        request: RegisteredGoalPlanRequest,
        now: u64,
    ) -> Result<GoalDispatch, String> {
        if let Err(error) = self.validate_registered_goal_plan_for(goal_id, &request) {
            self.record_registered_goal_planning_blocker_at(
                goal_id,
                "planning_plan_invalid".into(),
                error.clone(),
                "Produce a corrected registered-tool plan that resolves this validation error"
                    .into(),
                now,
            )?;
            return Err(error);
        }
        let resolved = self.resolve_registered_goal_plan(goal_id, &request.steps)?;

        if let Err(error) = self.goal_execution.commit_preplanned_goal(
            goal_id,
            resolved.steps,
            vec![resolved.goal_criterion],
            resolved.total_attempt_budget,
            now,
        ) {
            let error = error.to_string();
            self.record_registered_goal_planning_blocker_at(
                goal_id,
                "planning_plan_invalid".into(),
                error.clone(),
                "Produce a corrected registered-tool plan that resolves this validation error"
                    .into(),
                now,
            )?;
            return Err(error);
        }

        let dispatch = self
            .dispatch_next_ready_step(goal_id, now)?
            .ok_or_else(|| "Committed plan has no runnable first step".to_string())?;
        self.record_goal_projection(
            goal_id,
            CorrelationId::new(format!("{goal_id}-plan-committed")),
        );
        Ok(dispatch)
    }

    pub fn create_registered_goal(
        &mut self,
        request: RegisteredGoalRequest,
    ) -> Result<GoalDispatch, String> {
        self.create_registered_goal_at(request, now_unix_ms())
    }

    pub fn create_registered_goal_at(
        &mut self,
        request: RegisteredGoalRequest,
        now: u64,
    ) -> Result<GoalDispatch, String> {
        if self.domain_state.controls.shutdown_requested {
            return Err("Emergency shutdown is engaged; new goals are disabled".into());
        }
        validate_goal_request(&request)?;
        self.tool_registry
            .validate_input(&request.tool_id, &request.arguments)?;
        reject_spending_action(&request.tool_id, &request.arguments)?;
        let descriptor = effective_descriptor_for_arguments(
            self.tool_registry
                .require_available(&request.tool_id)?
                .clone(),
            &request.arguments,
        )?;
        let ordinal = self.goal_execution.goals().count().saturating_add(1);
        let goal_id = GoalId::new(format!("goal-{now}-{ordinal}"))?;
        let step_id = StepId::new(format!("{goal_id}.step-1"))?;
        let idempotency_key = match descriptor.idempotency {
            IdempotencyBehavior::Keyed => Some(format!("{goal_id}:{step_id}")),
            IdempotencyBehavior::Natural | IdempotencyBehavior::None => None,
        };
        let action =
            ToolAction::from_descriptor(&descriptor, request.arguments.clone(), idempotency_key)?;
        let criterion = criterion_for_action(&action)?;
        let definition = GoalDefinition {
            id: goal_id.clone(),
            owner_request: request.owner_request,
            objective: request.objective.clone(),
            owner: "owner".into(),
            correlation_id: format!("{goal_id}.correlation"),
            max_attempts: u16::from(descriptor.retry_policy.max_attempts),
            success_criteria: vec![criterion.clone()],
        };
        self.goal_execution
            .create_goal(definition, now)
            .map_err(|error| error.to_string())?;
        self.goal_execution
            .start_planning(&goal_id, now)
            .map_err(|error| error.to_string())?;
        self.goal_execution
            .commit_plan(
                &goal_id,
                vec![PlannedGoalStep {
                    id: step_id.clone(),
                    objective: request.objective.clone(),
                    depends_on: Vec::new(),
                    action: action.clone(),
                    success_criteria: vec![criterion],
                    max_attempts: u16::from(descriptor.retry_policy.max_attempts),
                }],
                now,
            )
            .map_err(|error| error.to_string())?;

        let correlation_id = CorrelationId::new(format!("{goal_id}-created"));
        self.record(EventEnvelope::new(
            EventPayload::Domain(DomainEvent::GoalCreated {
                goal_id: goal_id.to_string(),
                objective: request.objective,
            }),
            "owner",
            "eevee-goal-execution",
            correlation_id.clone(),
        ));

        let dispatch = if action.approval_requirement == ApprovalRequirement::Always {
            self.request_goal_approval(
                &goal_id,
                &step_id,
                &action,
                request.exact_scope,
                request.consequence,
                now,
            )?
        } else {
            let context = request
                .context_fingerprint
                .filter(|context| !context.trim().is_empty())
                .unwrap_or_else(|| initial_context(&action));
            self.begin_planned_step(&goal_id, &step_id, None, context, now)?
        };
        self.record_goal_projection(&goal_id, correlation_id);
        Ok(dispatch)
    }

    pub fn create_registered_goal_plan(
        &mut self,
        request: RegisteredGoalPlanRequest,
    ) -> Result<GoalDispatch, String> {
        self.create_registered_goal_plan_at(request, now_unix_ms())
    }

    pub fn create_registered_goal_plan_at(
        &mut self,
        request: RegisteredGoalPlanRequest,
        now: u64,
    ) -> Result<GoalDispatch, String> {
        if self.domain_state.controls.shutdown_requested {
            return Err("Emergency shutdown is engaged; new goals are disabled".into());
        }
        validate_goal_plan_request(&request)?;

        let ordinal = self.goal_execution.goals().count().saturating_add(1);
        let goal_id = GoalId::new(format!("goal-{now}-{ordinal}"))?;
        let mut local_step_ids = BTreeMap::new();
        for (index, step) in request.steps.iter().enumerate() {
            StepId::new(step.id.clone())?;
            if local_step_ids
                .insert(
                    step.id.clone(),
                    StepId::new(format!("{goal_id}.step-{}", index + 1))?,
                )
                .is_some()
            {
                return Err(format!("Duplicate plan step id '{}'", step.id));
            }
        }

        // Resolve the complete plan before mutating runtime state. This is the
        // transaction boundary for registry availability, schemas, exact tool
        // contracts, dependencies, criteria, and attempt budgets.
        let mut planned_steps = Vec::with_capacity(request.steps.len());
        let mut total_attempt_budget = 0_u16;
        for (index, step) in request.steps.iter().enumerate() {
            self.tool_registry
                .validate_input(&step.tool_id, &step.arguments)?;
            reject_spending_action(&step.tool_id, &step.arguments)?;
            let descriptor = effective_descriptor_for_arguments(
                self.tool_registry.require_available(&step.tool_id)?.clone(),
                &step.arguments,
            )?;
            let step_id = local_step_ids
                .get(&step.id)
                .cloned()
                .ok_or_else(|| format!("Plan step '{}' was not resolved", step.id))?;
            let dependencies = step
                .depends_on
                .iter()
                .map(|dependency| {
                    local_step_ids.get(dependency).cloned().ok_or_else(|| {
                        format!(
                            "Plan step '{}' depends on unknown step '{dependency}'",
                            step.id
                        )
                    })
                })
                .collect::<Result<Vec<_>, _>>()?;
            let idempotency_key = match descriptor.idempotency {
                IdempotencyBehavior::Keyed => Some(format!("{goal_id}:{step_id}")),
                IdempotencyBehavior::Natural | IdempotencyBehavior::None => None,
            };
            let action =
                ToolAction::from_descriptor(&descriptor, step.arguments.clone(), idempotency_key)?;
            let mut criterion = criterion_for_action(&action)?;
            criterion.id = CriterionId::new(format!("step-{}-result-verified", index + 1))?;
            total_attempt_budget = total_attempt_budget
                .checked_add(u16::from(descriptor.retry_policy.max_attempts))
                .ok_or_else(|| "Plan attempt budget exceeds the durable limit".to_string())?;
            planned_steps.push(PlannedGoalStep {
                id: step_id,
                objective: step.objective.clone(),
                depends_on: dependencies,
                action,
                success_criteria: vec![criterion],
                max_attempts: u16::from(descriptor.retry_policy.max_attempts),
            });
        }

        let final_step_criterion = last_step_the_executor_will_finish(&planned_steps)
            .and_then(|step| step.success_criteria.first())
            .cloned()
            .ok_or_else(|| {
                // Two ways to have no last step, and they are different
                // problems: nothing to run, or a dependency cycle in which no
                // step is ever ready. `validate_plan` rejects the cycle too,
                // but this runs first and must not report it as emptiness.
                if planned_steps.is_empty() {
                    "Executable plan has no final success criterion".to_string()
                } else {
                    "Plan steps form a dependency cycle, so no step can run last".to_string()
                }
            })?;
        let mut goal_criterion = final_step_criterion;
        goal_criterion.id = CriterionId::new("goal-plan-verified")?;
        goal_criterion.description =
            "Every planned step completed with direct registered-tool verification".into();
        let definition = GoalDefinition {
            id: goal_id.clone(),
            owner_request: request.owner_request,
            objective: request.objective.clone(),
            owner: "owner".into(),
            correlation_id: format!("{goal_id}.correlation"),
            max_attempts: total_attempt_budget,
            success_criteria: vec![goal_criterion],
        };
        self.goal_execution
            .create_goal(definition, now)
            .map_err(|error| error.to_string())?;
        self.goal_execution
            .start_planning(&goal_id, now)
            .map_err(|error| error.to_string())?;
        self.goal_execution
            .commit_plan(&goal_id, planned_steps, now)
            .map_err(|error| error.to_string())?;

        let correlation_id = CorrelationId::new(format!("{goal_id}-created"));
        self.record(EventEnvelope::new(
            EventPayload::Domain(DomainEvent::GoalCreated {
                goal_id: goal_id.to_string(),
                objective: request.objective,
            }),
            "owner",
            "eevee-goal-execution",
            correlation_id.clone(),
        ));
        let dispatch = self
            .dispatch_next_ready_step(&goal_id, now)?
            .ok_or_else(|| "Committed plan has no runnable first step".to_string())?;
        self.record_goal_projection(&goal_id, correlation_id);
        Ok(dispatch)
    }

    fn resolve_registered_goal_plan(
        &self,
        goal_id: &GoalId,
        steps: &[RegisteredGoalPlanStepRequest],
    ) -> Result<ResolvedRegisteredGoalPlan, String> {
        let mut local_step_ids = BTreeMap::new();
        for (index, step) in steps.iter().enumerate() {
            StepId::new(step.id.clone())?;
            if local_step_ids
                .insert(
                    step.id.clone(),
                    StepId::new(format!("{goal_id}.step-{}", index + 1))?,
                )
                .is_some()
            {
                return Err(format!("Duplicate plan step id '{}'", step.id));
            }
        }

        let mut planned_steps = Vec::with_capacity(steps.len());
        let mut total_attempt_budget = 0_u16;
        for (index, step) in steps.iter().enumerate() {
            self.tool_registry
                .validate_input(&step.tool_id, &step.arguments)?;
            let descriptor = effective_descriptor_for_arguments(
                self.tool_registry.require_available(&step.tool_id)?.clone(),
                &step.arguments,
            )?;
            let step_id = local_step_ids
                .get(&step.id)
                .cloned()
                .ok_or_else(|| format!("Plan step '{}' was not resolved", step.id))?;
            let dependencies = step
                .depends_on
                .iter()
                .map(|dependency| {
                    local_step_ids.get(dependency).cloned().ok_or_else(|| {
                        format!(
                            "Plan step '{}' depends on unknown step '{dependency}'",
                            step.id
                        )
                    })
                })
                .collect::<Result<Vec<_>, _>>()?;
            let idempotency_key = match descriptor.idempotency {
                IdempotencyBehavior::Keyed => Some(format!("{goal_id}:{step_id}")),
                IdempotencyBehavior::Natural | IdempotencyBehavior::None => None,
            };
            let action =
                ToolAction::from_descriptor(&descriptor, step.arguments.clone(), idempotency_key)?;
            let mut criterion = criterion_for_action(&action)?;
            criterion.id = CriterionId::new(format!("step-{}-result-verified", index + 1))?;
            total_attempt_budget = total_attempt_budget
                .checked_add(u16::from(descriptor.retry_policy.max_attempts))
                .ok_or_else(|| "Plan attempt budget exceeds the durable limit".to_string())?;
            planned_steps.push(PlannedGoalStep {
                id: step_id,
                objective: step.objective.clone(),
                depends_on: dependencies,
                action,
                success_criteria: vec![criterion],
                max_attempts: u16::from(descriptor.retry_policy.max_attempts),
            });
        }

        let final_step_criterion = last_step_the_executor_will_finish(&planned_steps)
            .and_then(|step| step.success_criteria.first())
            .cloned()
            .ok_or_else(|| {
                // Two ways to have no last step, and they are different
                // problems: nothing to run, or a dependency cycle in which no
                // step is ever ready. `validate_plan` rejects the cycle too,
                // but this runs first and must not report it as emptiness.
                if planned_steps.is_empty() {
                    "Executable plan has no final success criterion".to_string()
                } else {
                    "Plan steps form a dependency cycle, so no step can run last".to_string()
                }
            })?;
        let mut goal_criterion = final_step_criterion;
        goal_criterion.id = CriterionId::new("goal-plan-verified")?;
        goal_criterion.description =
            "Every planned step completed with direct registered-tool verification".into();
        Ok(ResolvedRegisteredGoalPlan {
            steps: planned_steps,
            total_attempt_budget,
            goal_criterion,
        })
    }

    /// Import an exact approval already issued through a canonical compatibility
    /// adapter (for example, a durable scheduled job) into the Phase 3 goal
    /// ledger without asking the owner to approve the same typed action twice.
    pub fn import_registered_goal_approval_at(
        &mut self,
        request: RegisteredGoalRequest,
        approval: &PendingApproval,
        now: u64,
    ) -> Result<GoalDispatch, String> {
        validate_goal_request(&request)?;
        self.tool_registry
            .validate_input(&request.tool_id, &request.arguments)?;
        reject_spending_action(&request.tool_id, &request.arguments)?;
        let descriptor = self
            .tool_registry
            .require_available(&request.tool_id)?
            .clone();
        if descriptor.approval_requirement != ApprovalRequirement::Always {
            return Err("Only approval-bound registered goals may import authorization".into());
        }
        // Importing exists so a durable scheduled job does not ask the owner to
        // approve the same typed action twice. A machine mutation must never
        // arrive that way: importing takes the scope as text from the caller,
        // which is exactly the derivation this tier refuses, and the result
        // would be a shell command or a push running unattended against an
        // approval minted at some other time for some other reason.
        if ExecutorBackedTool::from_tool_id(&request.tool_id)
            .is_some_and(ExecutorBackedTool::is_machine_mutation)
        {
            return Err(
                "A machine mutation cannot import an approval; it is approved when it runs, or not at all"
                    .into(),
            );
        }
        if approval.status != ApprovalStatus::Approved {
            return Err("Imported approval is not active".into());
        }
        let binding = approval
            .binding
            .as_ref()
            .ok_or_else(|| "Imported approval lacks an exact typed binding".to_string())?;
        if binding.expires_at_unix_ms <= now {
            return Err("Imported approval expired before execution".into());
        }
        let exact_scope = request
            .exact_scope
            .as_deref()
            .filter(|scope| !scope.trim().is_empty())
            .ok_or_else(|| "Imported approval requires the exact registered scope".to_string())?;
        let expected_digest =
            super::typed_action_digest(&descriptor.name, exact_scope, &request.arguments);
        if approval.capability != descriptor.name
            || approval.scope != exact_scope
            || binding.exact_scope != exact_scope
            || binding.action_digest != expected_digest
        {
            return Err("Imported approval is bound to a different typed action".into());
        }

        let goal_id = GoalId::new(binding.goal_id.clone())?;
        let step_id = StepId::new(binding.step_id.clone())?;
        let invocation_id = InvocationId::new(binding.tool_invocation_id.clone())?;
        if self.goal_execution.goal(&goal_id).is_ok() {
            return Err(format!("Imported goal '{goal_id}' already exists"));
        }
        let idempotency_key = match descriptor.idempotency {
            IdempotencyBehavior::None => None,
            IdempotencyBehavior::Natural | IdempotencyBehavior::Keyed => {
                Some(binding.idempotency_key.clone())
            }
        };
        let action =
            ToolAction::from_descriptor(&descriptor, request.arguments.clone(), idempotency_key)?;
        let criterion = criterion_for_action(&action)?;
        self.goal_execution
            .create_goal(
                GoalDefinition {
                    id: goal_id.clone(),
                    owner_request: request.owner_request,
                    objective: request.objective.clone(),
                    owner: "owner".into(),
                    correlation_id: format!("{goal_id}.correlation"),
                    max_attempts: u16::from(descriptor.retry_policy.max_attempts),
                    success_criteria: vec![criterion.clone()],
                },
                now,
            )
            .map_err(|error| error.to_string())?;
        self.goal_execution
            .start_planning(&goal_id, now)
            .map_err(|error| error.to_string())?;
        self.goal_execution
            .commit_plan(
                &goal_id,
                vec![PlannedGoalStep {
                    id: step_id.clone(),
                    objective: request.objective.clone(),
                    depends_on: Vec::new(),
                    action: action.clone(),
                    success_criteria: vec![criterion],
                    max_attempts: u16::from(descriptor.retry_policy.max_attempts),
                }],
                now,
            )
            .map_err(|error| error.to_string())?;
        self.goal_execution
            .await_step_approval(
                &goal_id,
                &step_id,
                approval.id.clone(),
                Some(binding.expires_at_unix_ms),
                binding.requested_at_unix_ms,
            )
            .map_err(|error| error.to_string())?;
        self.goal_execution
            .resolve_step_approval(
                &goal_id,
                &step_id,
                &approval.id,
                ApprovalDecision::Approved,
                None,
                now,
            )
            .map_err(|error| error.to_string())?;
        self.kernel.authorize_bound_action(
            &approval.id,
            &binding.action_digest,
            &binding.idempotency_key,
            now,
        )?;

        let context = request
            .context_fingerprint
            .filter(|value| !value.trim().is_empty())
            .unwrap_or_else(|| initial_context(&action));
        let dispatch =
            self.begin_planned_step(&goal_id, &step_id, Some(invocation_id), context, now)?;
        let correlation_id = CorrelationId::new(format!("{goal_id}-imported-approval"));
        self.record(EventEnvelope::new(
            EventPayload::Domain(DomainEvent::GoalCreated {
                goal_id: goal_id.to_string(),
                objective: request.objective,
            }),
            "eevee-scheduler",
            "eevee-goal-execution",
            correlation_id.clone(),
        ));
        self.record(EventEnvelope::new(
            EventPayload::Audit(AuditEvent::BoundApprovalRecorded {
                approval_id: approval.id.clone(),
                goal_id: goal_id.to_string(),
                action_digest: binding.action_digest.clone(),
                expires_at_unix_ms: binding.expires_at_unix_ms,
            }),
            "eevee-kernel",
            "eevee-goal-execution",
            correlation_id.clone(),
        ));
        self.record_goal_projection(&goal_id, correlation_id);
        Ok(dispatch)
    }

    pub fn resolve_registered_goal_approval(
        &mut self,
        approval_id: &str,
        approved: bool,
    ) -> Result<Option<ToolInvocation>, String> {
        let now = now_unix_ms();
        let pending = self
            .kernel
            .approval_history()
            .iter()
            .find(|approval| approval.id == approval_id)
            .cloned()
            .ok_or_else(|| format!("Approval {approval_id} was not found"))?;
        let binding = match pending.binding {
            Some(binding) => binding,
            None => return Ok(None),
        };
        let goal_id = GoalId::new(binding.goal_id.clone())?;
        let step_id = StepId::new(binding.step_id.clone())?;
        let events = self.kernel.resolve_approval_as(
            approval_id,
            approved,
            "owner",
            now,
            CorrelationId::new(format!("{approval_id}-goal-resolution")),
        )?;
        for event in events {
            self.record(event);
        }
        self.goal_execution
            .resolve_step_approval(
                &goal_id,
                &step_id,
                approval_id,
                if approved {
                    ApprovalDecision::Approved
                } else {
                    ApprovalDecision::Denied
                },
                (!approved)
                    .then(|| BlockerId::new(format!("{goal_id}.approval-denied")))
                    .transpose()?,
                now,
            )
            .map_err(|error| error.to_string())?;

        let invocation = if approved {
            self.kernel.authorize_bound_action(
                approval_id,
                &binding.action_digest,
                &binding.idempotency_key,
                now,
            )?;
            if let Some(invocation) = self
                .goal_execution
                .goal(&goal_id)
                .map_err(|error| error.to_string())?
                .next_action
                .clone()
            {
                Some(invocation)
            } else {
                let action = self.current_step_action(&goal_id, &step_id)?.clone();
                let dispatch = self.begin_planned_step(
                    &goal_id,
                    &step_id,
                    Some(InvocationId::new(binding.tool_invocation_id)?),
                    initial_context(&action),
                    now,
                )?;
                match dispatch {
                    GoalDispatch::Execute { invocation, .. } => Some(*invocation),
                    _ => return Err("Approved goal did not produce an executable action".into()),
                }
            }
        } else {
            None
        };
        self.record_goal_projection(
            &goal_id,
            CorrelationId::new(format!("{approval_id}-goal-projection")),
        );
        Ok(invocation)
    }

    pub fn is_registered_goal_approval(&self, approval_id: &str) -> bool {
        self.kernel
            .approval_history()
            .iter()
            .find(|approval| approval.id == approval_id)
            .and_then(|approval| approval.binding.as_ref())
            .is_some_and(|binding| {
                GoalId::new(binding.goal_id.clone())
                    .ok()
                    .is_some_and(|goal_id| self.goal_execution.goal(&goal_id).is_ok())
            })
    }

    pub fn authorization_for_registered_invocation(
        &self,
        invocation: &ToolInvocation,
    ) -> Result<Option<BoundActionAuthorization>, String> {
        if invocation.action.approval_requirement != ApprovalRequirement::Always {
            return Ok(None);
        }
        let goal = self
            .goal_execution
            .goal(&invocation.goal_id)
            .map_err(|error| error.to_string())?;
        let attempt = goal
            .execution_attempts
            .iter()
            .find(|attempt| attempt.invocation.invocation_id == invocation.invocation_id)
            .ok_or_else(|| "High-consequence invocation has no durable attempt".to_string())?;
        if attempt.invocation != *invocation {
            return Err(
                "High-consequence invocation differs from its approved durable action".into(),
            );
        }
        let step = goal
            .plan
            .as_ref()
            .and_then(|plan| plan.steps.iter().find(|step| step.id == invocation.step_id))
            .ok_or_else(|| "High-consequence invocation has no durable step".to_string())?;
        let approval = step
            .approval
            .as_ref()
            .filter(|approval| approval.decision == ApprovalDecision::Approved)
            .ok_or_else(|| "High-consequence invocation lacks owner approval".to_string())?;
        let action_signature = invocation.action.signature()?;
        if approval.action_signature != action_signature {
            return Err("Approval is bound to a different action signature".into());
        }
        let kernel_approval = self
            .kernel
            .approval_history()
            .iter()
            .find(|candidate| candidate.id == approval.approval_id)
            .ok_or_else(|| "Kernel approval record was not found".to_string())?;
        let binding = kernel_approval
            .binding
            .as_ref()
            .ok_or_else(|| "Kernel approval lacks an exact typed binding".to_string())?;
        if binding.tool_invocation_id != invocation.invocation_id.to_string()
            || binding.goal_id != invocation.goal_id.to_string()
            || binding.step_id != invocation.step_id.to_string()
        {
            return Err("Kernel approval is bound to a different goal invocation".into());
        }
        self.kernel.authorize_bound_action(
            &approval.approval_id,
            &binding.action_digest,
            &binding.idempotency_key,
            now_unix_ms(),
        )?;
        Ok(Some(BoundActionAuthorization {
            approval_id: approval.approval_id.clone(),
            action_signature,
            action_digest: binding.action_digest.clone(),
            idempotency_key: binding.idempotency_key.clone(),
        }))
    }

    pub fn record_registered_goal_receipt(
        &mut self,
        goal_id: &GoalId,
        receipt: ToolInvocationReceipt,
    ) -> Result<GoalReceiptSummary, String> {
        let lifecycle_goal_checkpoint = self.goal_execution.clone();
        let lifecycle_registry_checkpoint = self.core_registry.clone();
        let lifecycle_deputies_checkpoint = self.deputies.clone();
        let lifecycle_revision_checkpoint = self.snapshot_revision;
        let now = receipt.completed_at_unix_ms.max(now_unix_ms());
        let invocation_id = receipt.invocation_id.clone();
        let (step_id, attempt_id, action, approval) = {
            let goal = self
                .goal_execution
                .goal(goal_id)
                .map_err(|error| error.to_string())?;
            let attempt = goal
                .execution_attempts
                .iter()
                .find(|attempt| attempt.invocation.invocation_id == invocation_id)
                .ok_or_else(|| format!("Invocation {invocation_id} was not found"))?;
            let step = goal
                .plan
                .as_ref()
                .and_then(|plan| plan.steps.iter().find(|step| step.id == attempt.step_id))
                .ok_or_else(|| format!("Step {} was not found", attempt.step_id))?;
            (
                step.id.clone(),
                attempt.id.clone(),
                attempt.invocation.action.clone(),
                step.approval.clone(),
            )
        };
        if receipt.outcome == ToolInvocationOutcome::Succeeded {
            let output = receipt
                .output
                .as_ref()
                .ok_or_else(|| "Successful tool receipt omitted output".to_string())?;
            self.tool_registry
                .validate_output(&action.tool_id, output)?;
        }
        self.goal_execution
            .record_tool_receipt(goal_id, receipt.clone(), now)
            .map_err(|error| error.to_string())?;

        let mut evidence_id = None;
        let verified = if receipt.outcome == ToolInvocationOutcome::Succeeded {
            let criterion = self.current_step_criterion(goal_id, &step_id)?.clone();
            let evidence = verified_tool_evidence(
                goal_id,
                &step_id,
                &attempt_id,
                &receipt,
                &action,
                &criterion,
                now,
            )?;
            let step_evidence_id = evidence.id.clone();
            let passed = evidence.verdict == EvidenceVerdict::Verified;
            self.goal_execution
                .record_evidence(evidence.clone())
                .map_err(|error| error.to_string())?;
            evidence_id = Some(step_evidence_id.to_string());
            if passed {
                let attempt_id = self
                    .goal_execution
                    .goal(goal_id)
                    .map_err(|error| error.to_string())?
                    .plan
                    .as_ref()
                    .and_then(|plan| plan.steps.iter().find(|step| step.id == step_id))
                    .and_then(|step| step.current_attempt_id.clone())
                    .ok_or_else(|| "Verifying step has no current attempt".to_string())?;
                self.goal_execution
                    .verify_step(goal_id, &step_id, &attempt_id, now)
                    .map_err(|error| error.to_string())?;
                let all_steps_completed = self
                    .goal_execution
                    .goal(goal_id)
                    .map_err(|error| error.to_string())?
                    .plan
                    .as_ref()
                    .is_some_and(|plan| {
                        plan.steps
                            .iter()
                            .all(|step| step.status == StepStatus::Completed)
                    });
                if all_steps_completed {
                    let waits_for_async_completion = self
                        .goal_execution
                        .goal(goal_id)
                        .map_err(|error| error.to_string())?
                        .plan
                        .as_ref()
                        .is_some_and(|plan| {
                            plan.steps
                                .iter()
                                .any(|step| step.action.tool_id == "eevee.agent.dispatch")
                        });
                    if !waits_for_async_completion {
                        let goal_criterion = self
                            .goal_execution
                            .goal(goal_id)
                            .map_err(|error| error.to_string())?
                            .success_criteria
                            .first()
                            .cloned()
                            .ok_or_else(|| {
                                "Executable goal has no success criterion".to_string()
                            })?;
                        let step_evidence = self.verified_step_evidence(goal_id)?;
                        let goal_evidence = goal_completion_evidence(
                            goal_id,
                            &goal_criterion,
                            &step_evidence,
                            now,
                        )?;
                        self.goal_execution
                            .record_evidence(goal_evidence)
                            .map_err(|error| error.to_string())?;
                        self.goal_execution
                            .verify_goal(goal_id, now)
                            .map_err(|error| error.to_string())?;
                    }
                }
                true
            } else {
                let attempt_id = self
                    .goal_execution
                    .goal(goal_id)
                    .map_err(|error| error.to_string())?
                    .plan
                    .as_ref()
                    .and_then(|plan| plan.steps.iter().find(|step| step.id == step_id))
                    .and_then(|step| step.current_attempt_id.clone())
                    .ok_or_else(|| "Rejected verification has no current attempt".to_string())?;
                self.goal_execution
                    .reject_step_verification(
                        goal_id,
                        &step_id,
                        &attempt_id,
                        ExecutionFailure {
                            category: FailureCategory::Verification,
                            code: "verification_failed".into(),
                            message: evidence.verification_result.summary,
                            retryable: true,
                        },
                        now,
                    )
                    .map_err(|error| error.to_string())?;
                false
            }
        } else {
            false
        };

        if action.tool_id == "eevee.agent.dispatch"
            && receipt.outcome == ToolInvocationOutcome::Succeeded
        {
            let job_id = receipt
                .output
                .as_ref()
                .and_then(|output| output.get("job_id"))
                .and_then(Value::as_str)
                .ok_or_else(|| {
                    "Successful worker dispatch omitted its durable job id".to_string()
                })?;
            if let Err(error) = self.start_linked_cognitive_demand(goal_id, job_id, &action, now) {
                self.goal_execution = lifecycle_goal_checkpoint;
                self.core_registry = lifecycle_registry_checkpoint;
                self.deputies = lifecycle_deputies_checkpoint;
                self.snapshot_revision = lifecycle_revision_checkpoint;
                return Err(error);
            }
        }

        if let Some(approval) = approval
            && approval.decision == ApprovalDecision::Approved
            && let Some(kernel_approval) = self
                .kernel
                .approval_history()
                .iter()
                .find(|candidate| candidate.id == approval.approval_id)
                .cloned()
            && let Some(binding) = kernel_approval.binding
        {
            let status = if verified { "verified" } else { "failed" };
            self.kernel.record_bound_execution(
                &approval.approval_id,
                &binding.action_digest,
                &binding.idempotency_key,
                status,
                evidence_id.clone(),
                now,
            )?;
            self.record(EventEnvelope::new(
                EventPayload::Audit(AuditEvent::BoundApprovalConsumed {
                    approval_id: approval.approval_id,
                    goal_id: goal_id.to_string(),
                    evidence_id: evidence_id.clone(),
                }),
                "eevee-runtime",
                "eevee-goal-execution",
                CorrelationId::new(format!("{goal_id}-approval-consumed")),
            ));
        }

        if verified {
            let _ = self.dispatch_next_ready_step(goal_id, now)?;
        }
        let state = self
            .goal_execution
            .goal(goal_id)
            .map_err(|error| error.to_string())?;
        let blocker = state
            .blockers
            .iter()
            .rev()
            .find(|blocker| blocker.active)
            .map(|blocker| blocker.message.clone())
            .or_else(|| {
                state
                    .failed_approaches
                    .last()
                    .map(|failure| failure.failure.message.clone())
            });
        let status = state.status;
        self.record(EventEnvelope::new(
            EventPayload::Audit(AuditEvent::GoalToolFinished {
                goal_id: goal_id.to_string(),
                step_id: step_id.to_string(),
                invocation_id: invocation_id.to_string(),
                status: goal_status_label(status).into(),
                evidence_id: evidence_id.clone(),
            }),
            "eevee-runtime",
            "eevee-goal-execution",
            CorrelationId::new(format!("{goal_id}-tool-finished")),
        ));
        self.record_goal_projection(
            goal_id,
            CorrelationId::new(format!("{goal_id}-receipt-projection")),
        );
        Ok(GoalReceiptSummary {
            goal_id: goal_id.to_string(),
            status,
            evidence_id,
            verified,
            blocker,
        })
    }

    /// Atomically consumes one canonical briefing receipt and its registered
    /// goal receipt. A forged, stale, or otherwise rejected briefing receipt
    /// cannot advance the associated goal, and any later goal-recording error
    /// restores all durable runtime state touched by the pair.
    pub fn record_briefing_navigation_goal_receipt(
        &mut self,
        goal_id: &GoalId,
        briefing_receipt: BriefingNavigationReceipt,
        tool_receipt: ToolInvocationReceipt,
    ) -> Result<(Option<BriefingOpenedResourceEvidence>, GoalReceiptSummary), String> {
        let checkpoint_goal_execution = self.goal_execution.clone();
        let checkpoint_memory = self.memory.clone();
        let checkpoint_approvals = self.kernel.approval_history().to_vec();
        let checkpoint_event_log_len = self.event_log.len();
        let checkpoint_snapshot_revision = self.snapshot_revision;
        let checkpoint_latest_event_summary = self.latest_event_summary.clone();
        let checkpoint_session_manager = self.session_manager.clone();

        // Hold the external audit sink until the pair commits. On rollback,
        // no transient event from a rejected transaction escapes.
        let event_sink = self.event_sink.0.take();
        let result = (|| {
            let opened = self.record_briefing_navigation_receipt(briefing_receipt)?;
            let summary = self.record_registered_goal_receipt(goal_id, tool_receipt)?;
            Ok((opened, summary))
        })();

        match result {
            Ok(committed) => {
                if let Some(sink) = event_sink {
                    for event in &self.event_log[checkpoint_event_log_len..] {
                        sink(event);
                    }
                    self.event_sink.0 = Some(sink);
                }
                Ok(committed)
            }
            Err(error) => {
                self.goal_execution = checkpoint_goal_execution;
                self.memory = checkpoint_memory;
                self.kernel.restore_approval_history(checkpoint_approvals);
                self.event_log.truncate(checkpoint_event_log_len);
                self.snapshot_revision = checkpoint_snapshot_revision;
                self.latest_event_summary = checkpoint_latest_event_summary;
                self.session_manager = checkpoint_session_manager;
                self.event_sink.0 = event_sink;
                Err(error)
            }
        }
    }

    pub fn cancel_registered_goal(
        &mut self,
        goal_id: &GoalId,
        expected_revision: u64,
    ) -> Result<(), String> {
        self.require_snapshot_revision(expected_revision)?;
        let now = now_unix_ms();
        self.goal_execution
            .cancel_goal(goal_id, "Owner cancelled the goal", now)
            .map_err(|error| error.to_string())?;
        if let Some(execution_id) = self
            .core_registry
            .executions
            .for_goal(goal_id.as_str())
            .map(|execution| execution.id.clone())
        {
            self.core_registry.executions.update_status(
                &execution_id,
                eevee_capabilities::CapabilityExecutionStatus::Cancelled,
                now,
            )?;
        }
        let authorization_ids = self
            .core_registry
            .authorizations_for_goal(goal_id.as_str())
            .filter(|envelope| !envelope.revoked)
            .map(|envelope| envelope.id.clone())
            .collect::<Vec<_>>();
        for authorization_id in authorization_ids {
            self.core_registry
                .revoke_authorization(&authorization_id, now)?;
        }
        self.core_registry.refresh_updated_at();
        let correlation_id = CorrelationId::new(format!("{goal_id}-cancelled"));
        self.record(EventEnvelope::new(
            EventPayload::Domain(DomainEvent::GoalCancelled {
                goal_id: goal_id.to_string(),
            }),
            "owner",
            "eevee-goal-execution",
            correlation_id.clone(),
        ));
        self.record_goal_projection(goal_id, correlation_id);
        Ok(())
    }

    pub fn pause_registered_goal(
        &mut self,
        goal_id: &GoalId,
        expected_revision: u64,
        reason: impl Into<String>,
    ) -> Result<BlockerId, String> {
        self.require_snapshot_revision(expected_revision)?;
        let now = now_unix_ms();
        let blocker_ordinal = self
            .goal_execution
            .goal(goal_id)
            .map_err(|error| error.to_string())?
            .blockers
            .len()
            .saturating_add(1);
        let blocker_id = BlockerId::new(format!("{goal_id}.owner-pause-{blocker_ordinal}"))?;
        self.goal_execution
            .pause_goal(goal_id, blocker_id.clone(), reason, now)
            .map_err(|error| error.to_string())?;
        let correlation_id = CorrelationId::new(format!("{goal_id}-paused-{now}"));
        self.record(EventEnvelope::new(
            EventPayload::Domain(DomainEvent::GoalBlocked {
                goal_id: goal_id.to_string(),
                blocker: "owner_paused".into(),
            }),
            "owner",
            "eevee-goal-execution",
            correlation_id.clone(),
        ));
        self.record_goal_projection(goal_id, correlation_id);
        Ok(blocker_id)
    }

    pub fn resume_paused_registered_goal(
        &mut self,
        goal_id: &GoalId,
        blocker_id: &BlockerId,
        expected_revision: u64,
    ) -> Result<Vec<eevee_actions::InterruptionRecoveryDisposition>, String> {
        self.require_snapshot_revision(expected_revision)?;
        let now = now_unix_ms();
        let dispositions = self
            .goal_execution
            .resume_paused_goal(goal_id, blocker_id, now)
            .map_err(|error| error.to_string())?;
        let status = self
            .goal_execution
            .goal(goal_id)
            .map_err(|error| error.to_string())?
            .status;
        let correlation_id = CorrelationId::new(format!("{goal_id}-resumed-{now}"));
        self.record(EventEnvelope::new(
            EventPayload::Domain(DomainEvent::GoalStatusChanged {
                goal_id: goal_id.to_string(),
                status: format!("{status:?}").to_ascii_lowercase(),
            }),
            "owner",
            "eevee-goal-execution",
            correlation_id.clone(),
        ));
        self.record_goal_projection(goal_id, correlation_id);
        Ok(dispositions)
    }

    pub fn resume_registered_goal(
        &mut self,
        goal_id: &GoalId,
        expected_revision: u64,
        context_fingerprint: String,
    ) -> Result<GoalDispatch, String> {
        self.require_snapshot_revision(expected_revision)?;
        if context_fingerprint.trim().is_empty() {
            return Err("Resume requires a verified material context fingerprint".into());
        }
        let (step_id, action, last_context, last_failure) = {
            let state = self
                .goal_execution
                .goal(goal_id)
                .map_err(|error| error.to_string())?;
            if state.status != GoalStatus::Blocked {
                return Err(format!("Goal {goal_id} is not blocked"));
            }
            let step = state
                .plan
                .as_ref()
                .and_then(|plan| {
                    plan.steps
                        .iter()
                        .find(|step| step.status == StepStatus::Failed)
                })
                .ok_or_else(|| "Blocked goal has no retryable failed step".to_string())?;
            let attempt = step
                .current_attempt_id
                .as_ref()
                .and_then(|attempt_id| {
                    state
                        .execution_attempts
                        .iter()
                        .find(|attempt| &attempt.id == attempt_id)
                })
                .ok_or_else(|| "Failed step has no durable attempt".to_string())?;
            let failure = state
                .failed_approaches
                .iter()
                .rev()
                .find(|failed| failed.attempt_id == attempt.id)
                .ok_or_else(|| "Failed step has no durable failure".to_string())?;
            (
                step.id.clone(),
                step.action.clone(),
                attempt.invocation.context_fingerprint.clone(),
                failure.failure.clone(),
            )
        };
        if context_fingerprint == last_context {
            return Err("Unchanged failed actions are not retried".into());
        }
        if !last_failure.retryable {
            return Err(format!(
                "Failure '{}' is permanent and cannot resume",
                last_failure.code
            ));
        }
        self.goal_execution
            .prepare_retry(
                goal_id,
                &step_id,
                GoalRetryRequest {
                    replacement_action: action.clone(),
                    context_fingerprint: context_fingerprint.clone(),
                    change_kind: MaterialChangeKind::ChangedEnvironment,
                    change_description:
                        "Verified execution context changed after the previous failure".into(),
                    now_unix_ms: now_unix_ms(),
                },
            )
            .map_err(|error| error.to_string())?;
        let dispatch = if action.approval_requirement == ApprovalRequirement::Always {
            self.request_goal_approval(
                goal_id,
                &step_id,
                &action,
                None,
                Some("Retries the exact changed high-consequence action once".into()),
                now_unix_ms(),
            )?
        } else {
            self.begin_planned_step(goal_id, &step_id, None, context_fingerprint, now_unix_ms())?
        };
        self.record_goal_projection(goal_id, CorrelationId::new(format!("{goal_id}-resumed")));
        Ok(dispatch)
    }

    pub fn recover_registered_goals_after_restart(&mut self) -> Result<(), String> {
        let now = now_unix_ms();
        self.goal_execution
            .validate_durable_state()
            .map_err(|error| format!("Persisted goal state is invalid: {error}"))?;
        self.kernel.invalidate_bound_approvals_after_restart(now);
        let goal_ids = self
            .goal_execution
            .goals()
            .filter(|goal| !goal.status.is_terminal())
            .map(|goal| goal.id.clone())
            .collect::<Vec<_>>();
        for goal_id in goal_ids {
            let planning_was_interrupted = self
                .goal_execution
                .goal(&goal_id)
                .map_err(|error| error.to_string())
                .is_ok_and(|goal| goal.status == GoalStatus::Planning && goal.plan.is_none());
            if planning_was_interrupted {
                self.record_registered_goal_planning_blocker_at(
                    &goal_id,
                    PLANNING_RESTART_BLOCKER_CODE.into(),
                    "Goal planning was interrupted before a plan was durably committed".into(),
                    "Retry planning with the same owner request and objective after confirming the planner contract remains valid"
                        .into(),
                    now,
                )?;
            }
            let interruptible = self
                .goal_execution
                .goal(&goal_id)
                .map_err(|error| error.to_string())?
                .plan
                .as_ref()
                .is_some_and(|plan| {
                    plan.steps.iter().any(|step| {
                        matches!(step.status, StepStatus::Executing | StepStatus::Verifying)
                    })
                });
            if interruptible {
                self.goal_execution
                    .interrupt_goal(&goal_id, "Application process restarted", now)
                    .map_err(|error| error.to_string())?;
            }
            let owner_paused = self
                .goal_execution
                .goal(&goal_id)
                .map_err(|error| error.to_string())?
                .paused_from_status
                .is_some();
            let interrupted_steps = self
                .goal_execution
                .goal(&goal_id)
                .map_err(|error| error.to_string())?
                .plan
                .as_ref()
                .map(|plan| {
                    plan.steps
                        .iter()
                        .filter(|step| !owner_paused && step.status == StepStatus::Interrupted)
                        .map(|step| step.id.clone())
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            for (index, step_id) in interrupted_steps.into_iter().enumerate() {
                let blocker = BlockerId::new(format!("{goal_id}.restart-{index}"))?;
                let disposition = self
                    .goal_execution
                    .recover_interrupted_step(&goal_id, &step_id, Some(blocker), now)
                    .map_err(|error| error.to_string())?;
                self.record(EventEnvelope::new(
                    EventPayload::Audit(AuditEvent::GoalRecoveryDecision {
                        goal_id: goal_id.to_string(),
                        disposition: format!("{disposition:?}"),
                    }),
                    "eevee-runtime",
                    "eevee-goal-execution",
                    CorrelationId::new(format!("{goal_id}-restart-recovery")),
                ));
            }
            let approvals_to_renew = self
                .goal_execution
                .goal(&goal_id)
                .map_err(|error| error.to_string())?
                .plan
                .as_ref()
                .map(|plan| {
                    plan.steps
                        .iter()
                        .filter(|step| step.status == StepStatus::AwaitingApproval)
                        .filter(|step| {
                            step.approval.as_ref().is_none_or(|approval| {
                                self.kernel
                                    .approval_history()
                                    .iter()
                                    .find(|candidate| candidate.id == approval.approval_id)
                                    .is_none_or(|candidate| {
                                        candidate.status != eevee_kernel::ApprovalStatus::Pending
                                    })
                            })
                        })
                        .map(|step| (step.id.clone(), step.action.clone()))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            for (step_id, action) in approvals_to_renew {
                self.request_goal_approval(
                    &goal_id,
                    &step_id,
                    &action,
                    None,
                    Some("A fresh owner decision is required after restart".into()),
                    now,
                )?;
            }
            if self.reconcile_completed_verifying_goal_after_restart(&goal_id, now)? {
                self.record_goal_projection(
                    &goal_id,
                    CorrelationId::new(format!("{goal_id}-restart-completion")),
                );
            }
        }
        Ok(())
    }

    /// Complete legacy goals that were stranded between step verification and
    /// goal verification by an older multi-tool executor.
    ///
    /// This is deliberately evidence-only recovery: every planned step must
    /// already be completed, every goal criterion must have exact matching
    /// direct verified step evidence, and no blocker may remain active. No tool
    /// is executed or replayed during reconciliation.
    fn reconcile_completed_verifying_goal_after_restart(
        &mut self,
        goal_id: &GoalId,
        now: u64,
    ) -> Result<bool, String> {
        let missing_evidence = {
            let goal = self
                .goal_execution
                .goal(goal_id)
                .map_err(|error| error.to_string())?;
            if goal.plan.as_ref().is_some_and(|plan| {
                plan.steps
                    .iter()
                    .any(|step| step.action.tool_id == "eevee.agent.dispatch")
            }) {
                // A dispatch receipt proves only that the worker started. Its
                // step evidence must never be promoted into outcome evidence
                // on restart; the exact job's host reconciliation receipt is
                // the only completion authority for this goal.
                return Ok(false);
            }
            let eligible = goal.status == GoalStatus::Verifying
                && goal.blockers.iter().all(|blocker| !blocker.active)
                && goal.plan.as_ref().is_some_and(|plan| {
                    plan.steps
                        .iter()
                        .all(|step| step.status == StepStatus::Completed)
                });
            if !eligible {
                return Ok(false);
            }

            goal.success_criteria
                .iter()
                .enumerate()
                .filter(|(_, criterion)| {
                    !goal.evidence.iter().any(|evidence| {
                        evidence.step_id.is_none()
                            && evidence.attempt_id.is_none()
                            && evidence.satisfies(criterion)
                    })
                })
                .map(|(index, criterion)| {
                    goal.evidence
                        .iter()
                        .find(|evidence| {
                            evidence.step_id.is_some()
                                && evidence.attempt_id.is_some()
                                && evidence.satisfies(criterion)
                        })
                        .cloned()
                        .map(|evidence| (index, criterion.clone(), evidence))
                        .ok_or_else(|| {
                            format!(
                                "Goal {goal_id} remains verifying because criterion '{}' has no exact direct step evidence",
                                criterion.id
                            )
                        })
                })
                .collect::<Result<Vec<_>, _>>()?
        };

        for (index, criterion, source_evidence) in missing_evidence {
            let mut hasher = Sha256::new();
            hasher.update(goal_id.as_str().as_bytes());
            hasher.update([0]);
            hasher.update(criterion.id.as_str().as_bytes());
            let digest = format!("{:x}", hasher.finalize());
            let evidence = EvidenceRecord {
                id: EvidenceId::new(format!(
                    "restart-completion-{}-{}",
                    index + 1,
                    &digest[..24]
                ))?,
                goal_id: goal_id.clone(),
                step_id: None,
                attempt_id: None,
                criterion_id: criterion.id.clone(),
                evidence_kind: criterion.evidence_kind.clone(),
                verifier: criterion.verifier.clone(),
                source: EvidenceSource::Runtime {
                    component: "goal-restart-reconciliation".into(),
                    snapshot_id: source_evidence.id.to_string(),
                },
                value: source_evidence.value.clone(),
                basis: EvidenceBasis::Direct,
                confidence: source_evidence.confidence.clone(),
                references: source_evidence.references.clone(),
                observed_tool_result_summary: format!(
                    "Restart reconciliation reused already-recorded direct step evidence {} without replaying the tool",
                    source_evidence.id
                ),
                verdict: EvidenceVerdict::Verified,
                verification_result: EvidenceVerificationResult {
                    verdict: EvidenceVerdict::Verified,
                    summary: "The completed step's exact direct evidence satisfies this legacy goal criterion"
                        .into(),
                    checked_at_unix_ms: now,
                },
                recorded_at_unix_ms: now,
                rejection_reason: None,
            };
            self.goal_execution
                .record_evidence(evidence)
                .map_err(|error| error.to_string())?;
        }
        self.goal_execution
            .verify_goal(goal_id, now)
            .map_err(|error| error.to_string())?;
        Ok(true)
    }

    fn capability_execution_job_id(&self, goal_id: &GoalId) -> Option<String> {
        if let Some(execution) = self.core_registry.executions.for_goal(goal_id.as_str())
            && let Some(job) = self.deputies.all().iter().rev().find(|job| {
                job.ledger.capability_execution_id.as_deref() == Some(execution.id.as_str())
            })
        {
            return Some(job.id.clone());
        }
        self.goal_execution
            .goal(goal_id)
            .ok()?
            .execution_attempts
            .iter()
            .find(|attempt| attempt.invocation.action.tool_id == "eevee.agent.dispatch")?
            .receipt
            .as_ref()?
            .output
            .as_ref()?
            .get("job_id")?
            .as_str()
            .map(str::to_string)
    }

    fn deputy_job_matches_execution(
        &self,
        job_id: &str,
        execution: &eevee_capabilities::CapabilityExecutionRecord,
    ) -> bool {
        if self.deputies.get(job_id).is_some_and(|job| {
            job.ledger.capability_execution_id.as_deref() == Some(execution.id.as_str())
        }) {
            return true;
        }
        GoalId::new(execution.goal_id.clone())
            .ok()
            .is_some_and(|goal_id| {
                self.capability_execution_job_id(&goal_id).as_deref() == Some(job_id)
            })
    }

    fn linked_cognitive_demand_id(
        &self,
        execution_id: &CapabilityExecutionId,
    ) -> Result<Option<CognitiveDemandId>, String> {
        let ids = self
            .core_registry
            .demands
            .records()
            .filter(|demand| demand.execution_id.as_ref() == Some(execution_id))
            .map(|demand| demand.id.clone())
            .collect::<Vec<_>>();
        match ids.as_slice() {
            [] => Ok(None),
            [id] => Ok(Some(id.clone())),
            _ => Err(format!(
                "Capability execution '{execution_id}' has multiple cognitive demands"
            )),
        }
    }

    fn start_linked_cognitive_demand(
        &mut self,
        goal_id: &GoalId,
        job_id: &str,
        action: &ToolAction,
        now: u64,
    ) -> Result<(), String> {
        let execution = self
            .core_registry
            .executions
            .for_goal(goal_id.as_str())
            .cloned()
            .ok_or_else(|| format!("Goal '{goal_id}' has no capability execution"))?;
        let Some(demand_id) = self.linked_cognitive_demand_id(&execution.id)? else {
            return Ok(());
        };
        let tier = self
            .deputies
            .get(job_id)
            .ok_or_else(|| format!("Worker dispatch '{job_id}' has no durable task ledger"))?
            .ledger
            .worker_tier
            .unwrap_or(WorkerTier::Sol);
        let approach_fingerprint = format!("{}:{tier:?}", action.signature()?);
        self.deputies
            .attach_cognitive_scope(
                job_id,
                goal_id.as_str(),
                execution.id.as_str(),
                demand_id.as_str(),
            )
            .map_err(|error| error.message())?;
        self.assign_cognitive_demand(&demand_id, tier, job_id.to_string(), now)?;
        self.start_cognitive_attempt(&demand_id, job_id.to_string(), approach_fingerprint, now)
    }

    pub fn deputy_job_has_pending_capability(&self, job_id: &str) -> bool {
        self.core_registry.executions.records().any(|execution| {
            matches!(
                execution.status,
                CapabilityExecutionStatus::Running
                    | CapabilityExecutionStatus::AwaitingVerification
            ) && self.deputy_job_matches_execution(job_id, execution)
        })
    }

    fn await_verification_for_deputy_capability_job(
        &mut self,
        job_id: &str,
        evidence_references: BTreeSet<String>,
        now: u64,
    ) -> Result<usize, String> {
        let candidates = self
            .core_registry
            .executions
            .records()
            .filter(|execution| {
                matches!(
                    execution.status,
                    CapabilityExecutionStatus::Running
                        | CapabilityExecutionStatus::AwaitingVerification
                )
            })
            .filter_map(|execution| {
                self.deputy_job_matches_execution(job_id, execution)
                    .then_some(execution.clone())
            })
            .collect::<Vec<_>>();
        let mut updated = 0;
        for execution in candidates {
            let Some(demand_id) = self.linked_cognitive_demand_id(&execution.id)? else {
                continue;
            };
            let status = self
                .core_registry
                .demands
                .get(&demand_id)
                .ok_or_else(|| format!("Unknown cognitive demand '{demand_id}'"))?
                .status;
            let demand_now = self
                .core_registry
                .demands
                .get(&demand_id)
                .map(|demand| now.max(demand.updated_at_unix_ms))
                .unwrap_or(now);
            match status {
                CognitiveDemandStatus::Running => {
                    self.finish_cognitive_attempt(
                        &demand_id,
                        CognitiveAttemptOutcome::Completed,
                        None,
                        evidence_references.clone(),
                        demand_now,
                    )?;
                    updated += 1;
                }
                CognitiveDemandStatus::AwaitingVerification => {}
                _ => {
                    return Err(format!(
                        "Cognitive demand '{demand_id}' cannot accept worker completion from {status:?}"
                    ));
                }
            }
            self.capture_background_reasoning_thought(
                &execution,
                &demand_id,
                job_id,
                &evidence_references,
                demand_now,
            )?;
        }
        Ok(updated)
    }

    fn capture_background_reasoning_thought(
        &mut self,
        execution: &CapabilityExecutionRecord,
        demand_id: &CognitiveDemandId,
        job_id: &str,
        evidence_references: &BTreeSet<String>,
        now: u64,
    ) -> Result<(), String> {
        if !execution
            .composition
            .capability_ids()
            .iter()
            .any(|id| id.as_str() == crate::ambient_reasoning::BACKGROUND_REASONING_CAPABILITY_ID)
        {
            return Ok(());
        }
        let thought_id = format!("thought.ambient.{job_id}");
        if self.domain_state.thoughts.get(&thought_id).is_some() {
            self.link_cognitive_thought(demand_id, thought_id, now)?;
            return Ok(());
        }
        let demand = self
            .core_registry
            .demands
            .get(demand_id)
            .cloned()
            .ok_or_else(|| format!("Unknown cognitive demand '{demand_id}'"))?;
        let result = self
            .deputies
            .get(job_id)
            .and_then(|job| job.outcome.as_deref())
            .map(str::trim)
            .filter(|result| !result.is_empty())
            .ok_or_else(|| "Background reasoning completed without a thought result".to_string())?;
        let mut thought = ThoughtRecord::new(
            thought_id.clone(),
            ThoughtOrigin::BackgroundReasoning,
            "Ambient problem hypothesis",
            result,
            format!("cognitive-demand:{demand_id}:worker-result:{job_id}"),
            now,
        )?;
        thought.workspace_id = demand.workspace_id.map(|id| id.to_string());
        thought.project_id = demand.project_id.map(|id| id.to_string());
        thought.goal_id = Some(demand.goal_id);
        thought.confidence_basis_points = 6_500;
        thought.interruption_value = InterruptionValue::Low;
        thought.sensitivity = ThoughtSensitivity::Private;
        thought.evidence_references = evidence_references.clone();
        thought.expires_at_unix_ms = Some(now.saturating_add(7 * 24 * 60 * 60 * 1_000));
        self.record_thought(thought)?;
        self.link_cognitive_thought(demand_id, thought_id, now)?;
        Ok(())
    }

    fn finalize_verified_deputy_capability_job(
        &mut self,
        job_id: &str,
        source_reference: &str,
        now: u64,
    ) -> Result<usize, String> {
        let candidates = self
            .core_registry
            .executions
            .records()
            .filter(|execution| {
                matches!(
                    execution.status,
                    CapabilityExecutionStatus::Running
                        | CapabilityExecutionStatus::AwaitingVerification
                )
            })
            .filter_map(|execution| {
                self.deputy_job_matches_execution(job_id, execution)
                    .then_some(execution.clone())
            })
            .collect::<Vec<_>>();
        let mut finalized = 0;
        for execution in candidates {
            let goal_id = GoalId::new(execution.goal_id.clone())?;
            let capability_ids = execution.composition.capability_ids();
            if capability_ids.len() != 1 {
                continue;
            }
            let capability_id = capability_ids
                .iter()
                .next()
                .cloned()
                .ok_or_else(|| "Capability composition is empty".to_string())?;
            let registration = self
                .core_registry
                .capabilities
                .get(&capability_id)
                .cloned()
                .ok_or_else(|| "Verification capability is no longer registered".to_string())?;
            let verifier_id = registration
                .definition
                .verification
                .verifier_ids
                .first()
                .cloned()
                .ok_or_else(|| "Capability has no registered verifier".to_string())?;

            let goal = self
                .goal_execution
                .goal(&goal_id)
                .map_err(|error| error.to_string())?
                .clone();
            if goal.status == GoalStatus::Verifying {
                let criterion =
                    goal.success_criteria.first().cloned().ok_or_else(|| {
                        "Async capability goal has no success criterion".to_string()
                    })?;
                let evidence = EvidenceRecord {
                    id: EvidenceId::new(format!("{goal_id}.deputy-{job_id}-completion"))?,
                    goal_id: goal_id.clone(),
                    step_id: None,
                    attempt_id: None,
                    criterion_id: criterion.id.clone(),
                    evidence_kind: criterion.evidence_kind.clone(),
                    verifier: criterion.verifier.clone(),
                    source: EvidenceSource::Runtime {
                        component: "deputy-host-reconciliation".into(),
                        snapshot_id: source_reference.to_string(),
                    },
                    value: EvidenceValue::Predicate {
                        check_id: "capability_postcondition".into(),
                        passed: true,
                    },
                    basis: EvidenceBasis::Direct,
                    confidence: EvidenceConfidence {
                        basis_points: 10_000,
                        rationale: "The host verified the exact repository target independently of the worker"
                            .into(),
                    },
                    references: vec![EvidenceReference::Artifact {
                        locator: source_reference.to_string(),
                        digest: None,
                    }],
                    observed_tool_result_summary: format!(
                        "Host verification for {job_id} passed against the exact repository target"
                    ),
                    verdict: EvidenceVerdict::Verified,
                    verification_result: EvidenceVerificationResult {
                        verdict: EvidenceVerdict::Verified,
                        summary: "The bounded worker result passed the host-owned repository verification policy"
                            .into(),
                        checked_at_unix_ms: now,
                    },
                    recorded_at_unix_ms: now,
                    rejection_reason: None,
                };
                self.goal_execution
                    .record_evidence(evidence)
                    .map_err(|error| error.to_string())?;
                self.goal_execution
                    .verify_goal(&goal_id, now)
                    .map_err(|error| error.to_string())?;
            }

            let demand_id = self.linked_cognitive_demand_id(&execution.id)?;
            let verification_now = demand_id
                .as_ref()
                .and_then(|demand_id| self.core_registry.demands.get(demand_id))
                .map(|demand| now.max(demand.updated_at_unix_ms))
                .unwrap_or(now);
            if let Some(demand_id) = demand_id.as_ref() {
                let demand = self
                    .core_registry
                    .demands
                    .get(demand_id)
                    .ok_or_else(|| format!("Unknown cognitive demand '{demand_id}'"))?;
                match demand.status {
                    CognitiveDemandStatus::Running => {
                        self.finish_cognitive_attempt(
                            demand_id,
                            CognitiveAttemptOutcome::Completed,
                            None,
                            BTreeSet::from([source_reference.to_string()]),
                            verification_now,
                        )?;
                    }
                    CognitiveDemandStatus::AwaitingVerification => {}
                    _ => {
                        return Err(format!(
                            "Cognitive demand '{demand_id}' cannot accept worker completion from {:?}",
                            demand.status
                        ));
                    }
                }
                self.capture_background_reasoning_thought(
                    &execution,
                    demand_id,
                    job_id,
                    &BTreeSet::from([source_reference.to_string()]),
                    verification_now,
                )?;
            }

            let observed = format!("host_verified:{job_id}");
            let verification = self.record_capability_verification(
                &execution.id,
                VerificationObservation {
                    record_id: VerificationRecordId::new(format!(
                        "verification.deputy.{}.{}",
                        execution.id, job_id
                    ))?,
                    goal_id: goal_id.to_string(),
                    capability_id,
                    criterion:
                        "The capability's bounded worker result passed host-owned verification"
                            .into(),
                    expected: observed.clone(),
                    observed,
                    authority: EvidenceAuthority::TestHarness,
                    environment: VerificationEnvironment::Prototype,
                    verifier_id,
                    executor_id: "eevee.desktop.deputy-reconciliation".into(),
                    source_reference: source_reference.to_string(),
                    observed_at_unix_ms: verification_now,
                },
                VerificationEnvironment::Prototype,
            )?;
            if let Some(demand_id) = demand_id.as_ref() {
                self.satisfy_cognitive_demand(
                    demand_id,
                    verification.observation.record_id,
                    verification_now,
                )?;
            }
            finalized += 1;
        }
        Ok(finalized)
    }

    fn fail_deputy_capability_job(
        &mut self,
        job_id: &str,
        cancelled: bool,
        reason: &str,
        now: u64,
    ) -> Result<usize, String> {
        let candidates = self
            .core_registry
            .executions
            .records()
            .filter(|execution| {
                matches!(
                    execution.status,
                    CapabilityExecutionStatus::Running
                        | CapabilityExecutionStatus::AwaitingVerification
                )
            })
            .filter_map(|execution| {
                self.deputy_job_matches_execution(job_id, execution)
                    .then_some(execution.clone())
            })
            .collect::<Vec<_>>();
        for execution in &candidates {
            let goal_id = GoalId::new(execution.goal_id.clone())?;
            let mut transition_now = now;
            if let Some(demand_id) = self.linked_cognitive_demand_id(&execution.id)? {
                let demand = self
                    .core_registry
                    .demands
                    .get(&demand_id)
                    .cloned()
                    .ok_or_else(|| format!("Unknown cognitive demand '{demand_id}'"))?;
                transition_now = transition_now.max(demand.updated_at_unix_ms);
                if demand.status == CognitiveDemandStatus::Running {
                    let failed_approach_fingerprint = demand
                        .attempts
                        .last()
                        .map(|attempt| attempt.approach_fingerprint.clone())
                        .ok_or_else(|| {
                            format!("Running cognitive demand '{demand_id}' has no attempt")
                        })?;
                    let failure_id =
                        FailureEntryId::new(format!("failure.deputy.{}.{}", execution.id, job_id))?;
                    self.record_execution_failure(FailureEntry {
                        id: failure_id.clone(),
                        goal_id: goal_id.to_string(),
                        step_id: None,
                        project_id: execution.project_id.clone(),
                        capability_id: execution.composition.capability_ids().into_iter().next(),
                        tool_id: Some("eevee.agent.dispatch".into()),
                        category: if cancelled {
                            CognitiveFailureCategory::Cancelled
                        } else {
                            CognitiveFailureCategory::Unknown
                        },
                        code: if cancelled {
                            "deputy_cancelled".into()
                        } else {
                            "deputy_execution_failed".into()
                        },
                        message: reason.to_string(),
                        failed_approach_fingerprint,
                        root_cause: None,
                        strategy_change: (!cancelled).then(|| {
                            "Preserve the evidence and retry with a materially changed approach or stronger tier"
                                .into()
                        }),
                        evidence_references: vec![format!("deputy:{job_id}")],
                        retryable: !cancelled,
                        recorded_at_unix_ms: transition_now,
                        superseded_by: None,
                    })?;
                    self.finish_cognitive_attempt(
                        &demand_id,
                        CognitiveAttemptOutcome::Failed,
                        Some(failure_id),
                        BTreeSet::from([format!("deputy:{job_id}")]),
                        transition_now,
                    )?;
                }
            }
            if cancelled {
                self.goal_execution
                    .cancel_goal(
                        &goal_id,
                        format!("Bounded worker {job_id} was cancelled"),
                        transition_now,
                    )
                    .map_err(|error| error.to_string())?;
                self.core_registry.executions.update_status(
                    &execution.id,
                    CapabilityExecutionStatus::Cancelled,
                    transition_now,
                )?;
            } else {
                self.goal_execution
                    .record_blocker(
                        BlockerRecord {
                            id: BlockerId::new(format!("{goal_id}.deputy-{job_id}-failed"))?,
                            goal_id: goal_id.clone(),
                            step_id: None,
                            category: BlockerCategory::Technical,
                            code: "deputy_execution_failed".into(),
                            message: reason.to_string(),
                            required_action:
                                "Inspect the preserved worker evidence and retry with a materially corrected approach"
                                    .into(),
                            active: true,
                            created_at_unix_ms: transition_now,
                            resolved_at_unix_ms: None,
                        },
                        transition_now,
                    )
                    .map_err(|error| error.to_string())?;
                self.core_registry.executions.update_status(
                    &execution.id,
                    CapabilityExecutionStatus::Failed,
                    transition_now,
                )?;
            }
        }
        self.core_registry.refresh_updated_at();
        self.snapshot_revision = self.snapshot_revision.saturating_add(1);
        Ok(candidates.len())
    }

    /// Rebind one bounded deputy retry to the same persistent goal and demand.
    ///
    /// The deputy retry loop creates the next transport job. Core performs the
    /// semantic transition here: preserve lineage, strengthen the tier when
    /// possible, clear only the exact recoverable blocker, and start a new
    /// cognitive attempt without replaying the original goal tool action.
    pub fn prepare_deputy_capability_retry(
        &mut self,
        previous_job_id: &str,
        new_job_id: &str,
        now: u64,
        persist: impl FnOnce(&super::PersistedRuntimeState) -> Result<(), String>,
    ) -> Result<Option<WorkerTier>, String> {
        let previous = self
            .deputies
            .get(previous_job_id)
            .cloned()
            .ok_or_else(|| format!("Unknown prior deputy '{previous_job_id}'"))?;
        let next = self
            .deputies
            .get(new_job_id)
            .cloned()
            .ok_or_else(|| format!("Unknown retry deputy '{new_job_id}'"))?;
        let (Some(goal_id), Some(execution_id), Some(demand_id)) = (
            previous.ledger.goal_id.as_deref(),
            previous.ledger.capability_execution_id.as_deref(),
            previous.ledger.cognitive_demand_id.as_deref(),
        ) else {
            return Ok(None);
        };
        let goal_id = GoalId::new(goal_id.to_string())?;
        let execution_id = CapabilityExecutionId::new(execution_id.to_string())?;
        let demand_id = CognitiveDemandId::new(demand_id.to_string())?;
        let demand = self
            .core_registry
            .demands
            .get(&demand_id)
            .cloned()
            .ok_or_else(|| format!("Unknown cognitive demand '{demand_id}'"))?;
        if demand.execution_id.as_ref() != Some(&execution_id)
            || demand.goal_id != goal_id.as_str()
            || demand.status != CognitiveDemandStatus::Assigned
            || !demand.attempts.last().is_some_and(|attempt| {
                attempt.outcome == CognitiveAttemptOutcome::Failed
                    && attempt.worker_session_id == previous_job_id
            })
        {
            return Err("Deputy retry does not match a failed assigned cognitive demand".into());
        }
        let current_tier = demand
            .assigned_tier
            .ok_or_else(|| "Failed cognitive demand lost its assigned tier".to_string())?;
        let next_tier = match current_tier {
            WorkerTier::Luna => WorkerTier::Terra,
            WorkerTier::Terra => WorkerTier::Sol,
            WorkerTier::Sol => WorkerTier::Sol,
            WorkerTier::None | WorkerTier::Local => demand.preferred_tier.max(WorkerTier::Luna),
        };
        let goal_updated = self
            .goal_execution
            .goal(&goal_id)
            .map_err(|error| error.to_string())?
            .updated_at_unix_ms;
        let execution_updated = self
            .core_registry
            .executions
            .get(&execution_id)
            .ok_or_else(|| format!("Unknown capability execution '{execution_id}'"))?
            .updated_at_unix_ms;
        let transition_now = now
            .max(demand.updated_at_unix_ms)
            .max(goal_updated)
            .max(execution_updated);

        let deputies_before = self.deputies.clone();
        let core_before = self.core_registry.clone();
        let goals_before = self.goal_execution.clone();
        let revision_before = self.snapshot_revision;
        let result = (|| {
            self.deputies
                .set_worker_tier(new_job_id, next_tier)
                .map_err(|error| error.message())?;
            self.deputies
                .attach_cognitive_scope(
                    new_job_id,
                    goal_id.as_str(),
                    execution_id.as_str(),
                    demand_id.as_str(),
                )
                .map_err(|error| error.message())?;
            if next_tier > current_tier {
                self.escalate_cognitive_demand(
                    &demand_id,
                    next_tier,
                    new_job_id.to_string(),
                    transition_now,
                )?;
            } else {
                self.release_cognitive_worker(&demand_id, transition_now)?;
                self.assign_cognitive_demand(
                    &demand_id,
                    next_tier,
                    new_job_id.to_string(),
                    transition_now,
                )?;
            }
            let mut hasher = Sha256::new();
            hasher.update(next.objective.as_bytes());
            hasher.update(format!("{next_tier:?}").as_bytes());
            let approach_fingerprint = format!("retry:{:x}", hasher.finalize());
            self.start_cognitive_attempt(
                &demand_id,
                new_job_id.to_string(),
                approach_fingerprint,
                transition_now,
            )?;
            let blocker_id = BlockerId::new(format!("{goal_id}.deputy-{previous_job_id}-failed"))?;
            self.goal_execution
                .resolve_blocker(&goal_id, &blocker_id, transition_now)
                .map_err(|error| error.to_string())?;
            self.core_registry.executions.update_status(
                &execution_id,
                CapabilityExecutionStatus::Running,
                transition_now,
            )?;
            self.core_registry.refresh_updated_at();
            self.core_registry.validate()?;
            self.snapshot_revision = self.snapshot_revision.saturating_add(1);
            persist(&self.persisted_state())?;
            Ok(next_tier)
        })();
        match result {
            Ok(tier) => Ok(Some(tier)),
            Err(error) => {
                self.deputies = deputies_before;
                self.core_registry = core_before;
                self.goal_execution = goals_before;
                self.snapshot_revision = revision_before;
                Err(error)
            }
        }
    }

    /// Commit one durable deputy handoff and its linked capability result as a
    /// single persisted state transition. A successful worker remains only
    /// `awaiting_verification` unless the desktop host supplies its own exact
    /// reconciliation receipt.
    pub fn commit_deputy_completion_with_capability_reconciliation(
        &mut self,
        completion: DeputyCapabilityCompletion,
        persist: impl FnOnce(&super::PersistedRuntimeState) -> Result<(), String>,
    ) -> Result<bool, String> {
        let DeputyCapabilityCompletion {
            job_id,
            outcome,
            error,
            artifacts,
            finished_at_unix_ms,
            verified_source_reference,
        } = completion;
        let completion_evidence = artifacts.iter().cloned().collect::<BTreeSet<_>>();
        let deputies_before = self.deputies.clone();
        let core_before = self.core_registry.clone();
        let domain_before = self.domain_state.clone();
        let goals_before = self.goal_execution.clone();
        let revision_before = self.snapshot_revision;
        let applied = self
            .deputies
            .apply_staged_completion(
                &job_id,
                outcome,
                error.clone(),
                artifacts,
                finished_at_unix_ms,
            )
            .map_err(|error| error.message())?;
        if !applied {
            return Ok(false);
        }
        let reconcile = if let Some(source_reference) = verified_source_reference.as_deref() {
            self.deputies
                .mark_verification_passed(&job_id)
                .map_err(|error| error.message())?;
            self.finalize_verified_deputy_capability_job(
                &job_id,
                source_reference,
                finished_at_unix_ms,
            )
        } else if error.is_some() {
            self.fail_deputy_capability_job(
                &job_id,
                false,
                error.as_deref().unwrap_or("The bounded worker failed"),
                finished_at_unix_ms,
            )
        } else {
            self.await_verification_for_deputy_capability_job(
                &job_id,
                completion_evidence,
                finished_at_unix_ms,
            )
        };
        if let Err(error) = reconcile {
            self.deputies = deputies_before;
            self.core_registry = core_before;
            self.domain_state = domain_before;
            self.goal_execution = goals_before;
            self.snapshot_revision = revision_before;
            return Err(error);
        }
        if let Err(error) = persist(&self.persisted_state()) {
            self.deputies = deputies_before;
            self.core_registry = core_before;
            self.domain_state = domain_before;
            self.goal_execution = goals_before;
            self.snapshot_revision = revision_before;
            return Err(error);
        }
        Ok(true)
    }

    /// Settle a single-capability local execution whose goal was safely
    /// completed by restart reconciliation. Capability verification cites the
    /// recovered goal evidence and never replays an executor.
    pub(crate) fn recover_stranded_capability_executions_after_restart(
        &mut self,
    ) -> Result<(), String> {
        let now = now_unix_ms();
        let candidates = self
            .core_registry
            .executions
            .records()
            .filter(|execution| {
                matches!(
                    execution.status,
                    CapabilityExecutionStatus::Running
                        | CapabilityExecutionStatus::AwaitingVerification
                )
            })
            .cloned()
            .collect::<Vec<_>>();

        for execution in &candidates {
            let goal_id = GoalId::new(execution.goal_id.clone())?;
            let Some(job_id) = self.capability_execution_job_id(&goal_id) else {
                continue;
            };
            let Some(deputy) = self.deputies.get(&job_id).cloned() else {
                continue;
            };
            match deputy.state {
                crate::deputy::DeputyState::Finished
                    if deputy.ledger.verification_status.as_deref() == Some("passed") =>
                {
                    if let Some(source_reference) =
                        deputy.ledger.artifacts.iter().find(|artifact| {
                            artifact.contains("/eevee-deputy-reconciliation/receipts/receipt-")
                        })
                    {
                        self.finalize_verified_deputy_capability_job(
                            &job_id,
                            source_reference,
                            now,
                        )?;
                    }
                }
                crate::deputy::DeputyState::Failed => {
                    self.fail_deputy_capability_job(
                        &job_id,
                        false,
                        deputy
                            .error
                            .as_deref()
                            .unwrap_or("The bounded worker failed"),
                        now,
                    )?;
                }
                crate::deputy::DeputyState::Cancelled => {
                    self.fail_deputy_capability_job(
                        &job_id,
                        true,
                        "The bounded worker was cancelled",
                        now,
                    )?;
                }
                _ => {}
            }
        }

        for execution in candidates {
            let goal_id = GoalId::new(execution.goal_id.clone())?;
            let goal = match self.goal_execution.goal(&goal_id) {
                Ok(goal) if goal.status == GoalStatus::Completed => goal.clone(),
                _ => continue,
            };
            let capability_ids = execution.composition.capability_ids();
            if capability_ids.len() != 1 {
                continue;
            }
            let capability_id = capability_ids
                .iter()
                .next()
                .cloned()
                .ok_or_else(|| "Capability recovery composition is empty".to_string())?;
            let registration = match self.core_registry.capabilities.get(&capability_id) {
                Some(registration)
                    if registration.definition.verification.required
                        && !registration
                            .definition
                            .tool_ids
                            .iter()
                            .any(|tool_id| tool_id == "eevee.agent.dispatch") =>
                {
                    registration.clone()
                }
                _ => continue,
            };
            let verifier_id = registration
                .definition
                .verification
                .verifier_ids
                .first()
                .cloned()
                .ok_or_else(|| "Capability recovery requires a registered verifier".to_string())?;
            let evidence = match goal.evidence.iter().find(|evidence| {
                evidence.step_id.is_none()
                    && evidence.attempt_id.is_none()
                    && evidence.verdict == EvidenceVerdict::Verified
                    && evidence.basis == EvidenceBasis::Direct
            }) {
                Some(evidence) => evidence,
                None => continue,
            };
            let serialized =
                serde_json::to_string(&evidence.value).map_err(|error| error.to_string())?;
            let observed = if serialized.len() <= 8_000 {
                serialized
            } else {
                format!("sha256:{:x}", Sha256::digest(serialized.as_bytes()))
            };
            let executor_id = if registration.definition.tool_ids.len() == 1 {
                registration.definition.tool_ids[0].clone()
            } else {
                "eevee-core.composite-verifier".into()
            };
            self.record_capability_verification(
                &execution.id,
                VerificationObservation {
                    record_id: VerificationRecordId::new(format!(
                        "verification.restart.{}",
                        execution.id
                    ))?,
                    goal_id: goal_id.to_string(),
                    capability_id,
                    criterion:
                        "The capability's registered postcondition is independently verified"
                            .into(),
                    expected: observed.clone(),
                    observed,
                    authority: EvidenceAuthority::DirectObservation,
                    environment: VerificationEnvironment::Prototype,
                    verifier_id,
                    executor_id,
                    source_reference: evidence.id.to_string(),
                    observed_at_unix_ms: now,
                },
                VerificationEnvironment::Prototype,
            )?;
        }
        Ok(())
    }

    pub fn resumable_registered_goal_actions(&self) -> Vec<(GoalId, ToolInvocation)> {
        let mut actions = self
            .goal_execution
            .goals()
            .filter_map(|goal| {
                goal.next_action
                    .as_ref()
                    .map(|action| (goal.id.clone(), action.clone()))
            })
            .collect::<Vec<_>>();
        actions.sort_by_key(|(goal_id, _)| {
            let priority = self
                .domain_state
                .controls
                .priorities
                .get(goal_id.as_str())
                .copied()
                .unwrap_or(crate::domains::TaskPriority::Normal);
            let rank = match priority {
                crate::domains::TaskPriority::Critical => 0,
                crate::domains::TaskPriority::High => 1,
                crate::domains::TaskPriority::Normal => 2,
                crate::domains::TaskPriority::Low => 3,
                crate::domains::TaskPriority::Background => 4,
            };
            (rank, goal_id.clone())
        });
        actions
    }

    pub fn registered_recovery_verifications(
        &self,
    ) -> Result<Vec<(RecoveryVerificationRequest, ToolAction)>, String> {
        self.goal_execution
            .pending_recovery_verifications()
            .into_iter()
            .map(|request| {
                let action = self
                    .goal_execution
                    .goal(&request.goal_id)
                    .map_err(|error| error.to_string())?
                    .plan
                    .as_ref()
                    .and_then(|plan| plan.steps.iter().find(|step| step.id == request.step_id))
                    .map(|step| step.action.clone())
                    .ok_or_else(|| {
                        format!(
                            "Recovery verification step {} was not found",
                            request.step_id
                        )
                    })?;
                Ok((request, action))
            })
            .collect()
    }

    pub fn record_registered_recovery_verification(
        &mut self,
        request: &RecoveryVerificationRequest,
        output: Value,
    ) -> Result<GoalReceiptSummary, String> {
        if !self
            .goal_execution
            .pending_recovery_verifications()
            .iter()
            .any(|candidate| candidate == request)
        {
            return Err("Recovery verification is stale or no longer pending".into());
        }
        let now = now_unix_ms();
        let action = self
            .current_step_action(&request.goal_id, &request.step_id)?
            .clone();
        self.tool_registry
            .validate_output(&action.tool_id, &output)?;
        let criterion = request
            .success_criteria
            .first()
            .cloned()
            .ok_or_else(|| "Recovery verification has no success criterion".to_string())?;
        let receipt = ToolInvocationReceipt {
            invocation_id: request.invocation_id.clone(),
            outcome: ToolInvocationOutcome::Succeeded,
            output: Some(output),
            failure: None,
            started_at_unix_ms: now,
            completed_at_unix_ms: now,
            provider_receipt_id: None,
        };
        let evidence = verified_tool_evidence(
            &request.goal_id,
            &request.step_id,
            &request.attempt_id,
            &receipt,
            &action,
            &criterion,
            now,
        )?;
        let evidence_id = evidence.id.to_string();
        let passed = evidence.verdict == EvidenceVerdict::Verified;
        self.goal_execution
            .record_evidence(evidence.clone())
            .map_err(|error| error.to_string())?;
        if passed {
            self.goal_execution
                .verify_step(&request.goal_id, &request.step_id, &request.attempt_id, now)
                .map_err(|error| error.to_string())?;
            let all_steps_completed = self
                .goal_execution
                .goal(&request.goal_id)
                .map_err(|error| error.to_string())?
                .plan
                .as_ref()
                .is_some_and(|plan| {
                    plan.steps
                        .iter()
                        .all(|step| step.status == StepStatus::Completed)
                });
            if all_steps_completed {
                let goal_criterion = self
                    .goal_execution
                    .goal(&request.goal_id)
                    .map_err(|error| error.to_string())?
                    .success_criteria
                    .first()
                    .cloned()
                    .ok_or_else(|| "Executable goal has no success criterion".to_string())?;
                let step_evidence = self.verified_step_evidence(&request.goal_id)?;
                self.goal_execution
                    .record_evidence(goal_completion_evidence(
                        &request.goal_id,
                        &goal_criterion,
                        &step_evidence,
                        now,
                    )?)
                    .map_err(|error| error.to_string())?;
                self.goal_execution
                    .verify_goal(&request.goal_id, now)
                    .map_err(|error| error.to_string())?;
            }
        } else {
            self.goal_execution
                .reject_step_verification(
                    &request.goal_id,
                    &request.step_id,
                    &request.attempt_id,
                    ExecutionFailure {
                        category: FailureCategory::Verification,
                        code: "restart_verification_failed".into(),
                        message: evidence.verification_result.summary,
                        retryable: true,
                    },
                    now,
                )
                .map_err(|error| error.to_string())?;
        }
        if passed {
            let _ = self.dispatch_next_ready_step(&request.goal_id, now)?;
        }
        let goal = self
            .goal_execution
            .goal(&request.goal_id)
            .map_err(|error| error.to_string())?;
        let status = goal.status;
        let blocker = goal
            .blockers
            .iter()
            .rev()
            .find(|blocker| blocker.active)
            .map(|blocker| blocker.message.clone());
        self.record(EventEnvelope::new(
            EventPayload::Audit(AuditEvent::GoalToolFinished {
                goal_id: request.goal_id.to_string(),
                step_id: request.step_id.to_string(),
                invocation_id: request.invocation_id.to_string(),
                status: goal_status_label(status).into(),
                evidence_id: Some(evidence_id.clone()),
            }),
            "eevee-runtime",
            "eevee-goal-recovery-verifier",
            CorrelationId::new(format!("{}-recovery-verified", request.goal_id)),
        ));
        self.record_goal_projection(
            &request.goal_id,
            CorrelationId::new(format!("{}-recovery-projection", request.goal_id)),
        );
        Ok(GoalReceiptSummary {
            goal_id: request.goal_id.to_string(),
            status,
            evidence_id: Some(evidence_id),
            verified: passed,
            blocker,
        })
    }

    /// Records a verifier-only recovery failure as rejected direct evidence
    /// and transitions the interrupted attempt out of `verifying`. Recovery
    /// failures are never left as log-only diagnostics.
    pub fn record_registered_recovery_failure(
        &mut self,
        request: &RecoveryVerificationRequest,
        failure: ExecutionFailure,
    ) -> Result<GoalReceiptSummary, String> {
        if !self
            .goal_execution
            .pending_recovery_verifications()
            .iter()
            .any(|candidate| candidate == request)
        {
            return Err("Recovery verification is stale or no longer pending".into());
        }
        failure.validate()?;
        if failure.category != FailureCategory::Verification {
            return Err("Recovery verifier failures must use the verification category".into());
        }

        let now = now_unix_ms();
        let action = self
            .current_step_action(&request.goal_id, &request.step_id)?
            .clone();
        let criterion = request
            .success_criteria
            .first()
            .cloned()
            .ok_or_else(|| "Recovery verification has no success criterion".to_string())?;
        let check_id = match &criterion.expectation {
            EvidenceExpectation::PredicatePassed { check_id } => check_id.clone(),
            EvidenceExpectation::DigestEquals { .. } | EvidenceExpectation::JsonEquals { .. } => {
                "recovery_verification".into()
            }
        };
        let failure_summary = format!(
            "Verifier-only recovery failed for '{}': {}",
            action.tool_id, failure.message
        );
        let evidence = EvidenceRecord {
            id: EvidenceId::new(format!(
                "{}.evidence-recovery-failure-{}",
                request.goal_id, request.invocation_id
            ))?,
            goal_id: request.goal_id.clone(),
            step_id: Some(request.step_id.clone()),
            attempt_id: Some(request.attempt_id.clone()),
            criterion_id: criterion.id,
            evidence_kind: criterion.evidence_kind,
            verifier: criterion.verifier,
            source: EvidenceSource::Tool {
                tool_id: action.tool_id.clone(),
                tool_version: action.tool_version,
                invocation_id: request.invocation_id.clone(),
            },
            value: EvidenceValue::Predicate {
                check_id,
                passed: false,
            },
            basis: EvidenceBasis::Direct,
            confidence: EvidenceConfidence {
                basis_points: 10_000,
                rationale:
                    "The registered verifier directly returned an execution failure during restart recovery"
                        .into(),
            },
            references: vec![EvidenceReference::Log {
                source: action.tool_id,
                locator: format!(
                    "recovery-verifier:{}:{}",
                    request.invocation_id, failure.code
                ),
            }],
            observed_tool_result_summary: failure_summary.clone(),
            verdict: EvidenceVerdict::Rejected,
            verification_result: EvidenceVerificationResult {
                verdict: EvidenceVerdict::Rejected,
                summary: failure_summary.clone(),
                checked_at_unix_ms: now,
            },
            recorded_at_unix_ms: now,
            rejection_reason: Some(failure_summary.clone()),
        };
        evidence.validate()?;
        let evidence_id = evidence.id.to_string();
        self.goal_execution
            .record_evidence(evidence)
            .map_err(|error| error.to_string())?;
        self.goal_execution
            .reject_step_verification(
                &request.goal_id,
                &request.step_id,
                &request.attempt_id,
                failure,
                now,
            )
            .map_err(|error| error.to_string())?;

        let goal = self
            .goal_execution
            .goal(&request.goal_id)
            .map_err(|error| error.to_string())?;
        let status = goal.status;
        let blocker = goal
            .blockers
            .iter()
            .rev()
            .find(|blocker| blocker.active)
            .map(|blocker| blocker.message.clone())
            .or_else(|| {
                goal.failed_approaches
                    .last()
                    .map(|approach| approach.failure.message.clone())
            });
        self.record(EventEnvelope::new(
            EventPayload::Audit(AuditEvent::GoalToolFinished {
                goal_id: request.goal_id.to_string(),
                step_id: request.step_id.to_string(),
                invocation_id: request.invocation_id.to_string(),
                status: goal_status_label(status).into(),
                evidence_id: Some(evidence_id.clone()),
            }),
            "eevee-runtime",
            "eevee-goal-recovery-verifier",
            CorrelationId::new(format!("{}-recovery-failed", request.goal_id)),
        ));
        self.record_goal_projection(
            &request.goal_id,
            CorrelationId::new(format!("{}-recovery-failure-projection", request.goal_id)),
        );
        Ok(GoalReceiptSummary {
            goal_id: request.goal_id.to_string(),
            status,
            evidence_id: Some(evidence_id),
            verified: false,
            blocker,
        })
    }

    fn request_goal_approval(
        &mut self,
        goal_id: &GoalId,
        step_id: &StepId,
        action: &ToolAction,
        exact_scope: Option<String>,
        consequence: Option<String>,
        now: u64,
    ) -> Result<GoalDispatch, String> {
        let goal = self
            .goal_execution
            .goal(goal_id)
            .map_err(|error| error.to_string())?;
        let attempts = goal.attempts;
        let invocation_id = goal
            .plan
            .as_ref()
            .and_then(|plan| plan.steps.iter().find(|step| &step.id == step_id))
            .filter(|step| {
                step.recovery_disposition
                    == Some(eevee_actions::InterruptionRecoveryDisposition::RenewApproval)
            })
            .and_then(|step| step.current_attempt_id.as_ref())
            .and_then(|attempt_id| {
                goal.execution_attempts
                    .iter()
                    .find(|attempt| &attempt.id == attempt_id)
            })
            .map(|attempt| attempt.invocation.invocation_id.clone())
            .unwrap_or(next_invocation_id(goal_id, attempts)?);
        let typed_input = action.arguments.clone();
        // A machine mutation writes its own approval, from its own arguments.
        //
        // Every other tool lets the caller phrase the scope and the
        // consequence, which is fine when the action is "open Xcode". It is not
        // fine for a shell command: the caller would be describing, in prose,
        // an action whose real content is a string the owner never sees, and
        // the description could be wrong — honestly or otherwise — while the
        // digest bound the command regardless. So for this tier the caller's
        // text is discarded and the card is rendered from the same arguments
        // the digest covers. `machine_mutation_approval` is a pure function, so
        // "what he read" and "what will run" cannot come apart.
        //
        // Creating a calendar event is the same obligation in a different tier
        // and so gets the same treatment. It touches nothing on the machine, but
        // its real content is a title and a *time*, and a planner sentence that
        // says "put the dentist in for tomorrow" is not something he can check
        // against the time he has in his head. `create_event_approval` renders
        // both from the arguments the digest binds.
        let derived = match ExecutorBackedTool::from_tool_id(&action.tool_id) {
            Some(tool) if tool.is_machine_mutation() => {
                Some(machine_mutation_approval(tool, &typed_input)?)
            }
            Some(ExecutorBackedTool::CalendarCreateEvent) => {
                Some(crate::calendar::create_event_approval(
                    &typed_input,
                    // Unreachable for any clock this runs under, and the
                    // fallback is the fail-closed direction anyway: a `now` of
                    // `i64::MAX` refuses every event as being in the past
                    // rather than minting a card for one.
                    i64::try_from(now_unix_ms()).unwrap_or(i64::MAX),
                )?)
            }
            Some(ExecutorBackedTool::MachineUiAction) => {
                Some(crate::ui_control::protected_action_approval(&typed_input)?)
            }
            Some(ExecutorBackedTool::MachineDriveApp) => {
                Some(crate::app_drive::protected_drive_approval(&typed_input)?)
            }
            Some(ExecutorBackedTool::MachineComputerSession) => Some(
                crate::computer_session::protected_computer_approval(&typed_input)?,
            ),
            _ => None,
        };
        let proposed_action = derived.as_ref().map_or_else(
            || format!("Execute {}", action.tool_name),
            |derived| derived.proposed_action.clone(),
        );
        let scope = derived.as_ref().map_or_else(
            || {
                exact_scope
                    .filter(|scope| !scope.trim().is_empty())
                    .unwrap_or_else(|| exact_scope_for_action(action))
            },
            |derived| derived.exact_scope.clone(),
        );
        let consequence = derived.as_ref().map_or_else(
            || {
                consequence
                    .filter(|consequence| !consequence.trim().is_empty())
                    .unwrap_or_else(|| format!("Executes one exact '{}' action", action.tool_id))
            },
            |derived| derived.consequence.clone(),
        );
        let detail = derived.map(|derived| derived.detail).unwrap_or_default();
        let idempotency_key = action
            .idempotency_key
            .clone()
            .unwrap_or_else(|| invocation_id.to_string());
        let capability_request = canonical_bound_approval(BoundApprovalRequest {
            source: ApprovalCompatibilitySource::Kernel,
            actor: "eevee-goal-execution",
            capability: &action.tool_id,
            goal_id: goal_id.as_str(),
            step_id: step_id.as_str(),
            invocation_id: invocation_id.as_str(),
            proposed_action: &proposed_action,
            consequence: &consequence,
            exact_scope: &scope,
            typed_input: &typed_input,
            idempotency_key: &idempotency_key,
            requested_at_unix_ms: now,
            expires_at_unix_ms: None,
            authorization: ApprovalAuthorization::SingleUse,
            detail,
        })?;
        let (approval, events) = self.kernel.request_bound_capability(
            capability_request,
            CorrelationId::new(format!("{goal_id}-approval-request")),
        )?;
        let binding = approval
            .binding
            .as_ref()
            .ok_or_else(|| "Kernel omitted the exact approval binding".to_string())?;
        self.goal_execution
            .await_step_approval(
                goal_id,
                step_id,
                approval.id.clone(),
                Some(binding.expires_at_unix_ms),
                now,
            )
            .map_err(|error| error.to_string())?;
        for event in events {
            self.record(event);
        }
        self.record(EventEnvelope::new(
            EventPayload::Audit(AuditEvent::BoundApprovalRecorded {
                approval_id: approval.id.clone(),
                goal_id: goal_id.to_string(),
                action_digest: binding.action_digest.clone(),
                expires_at_unix_ms: binding.expires_at_unix_ms,
            }),
            "eevee-kernel",
            "eevee-goal-execution",
            CorrelationId::new(format!("{goal_id}-approval-audit")),
        ));
        Ok(GoalDispatch::AwaitingApproval {
            goal_id: goal_id.clone(),
            approval_id: approval.id,
        })
    }

    pub(crate) fn dispatch_next_ready_step(
        &mut self,
        goal_id: &GoalId,
        now: u64,
    ) -> Result<Option<GoalDispatch>, String> {
        if self.domain_state.controls.shutdown_requested {
            return Err("Emergency shutdown is engaged; goal dispatch is disabled".into());
        }
        if self
            .core_registry
            .authorizations_for_goal(goal_id.as_str())
            .any(|authorization| authorization.revoked)
        {
            return Err("The goal authorization was revoked; no further step may dispatch".into());
        }
        let (status, next_action, ready_step, awaiting_approval) = {
            let goal = self
                .goal_execution
                .goal(goal_id)
                .map_err(|error| error.to_string())?;
            let plan = goal.plan.as_ref();
            (
                goal.status,
                goal.next_action.clone(),
                plan.and_then(|plan| {
                    plan.steps
                        .iter()
                        .find(|step| step.status == StepStatus::Ready)
                        .map(|step| (step.id.clone(), step.action.clone()))
                }),
                plan.and_then(|plan| {
                    plan.steps
                        .iter()
                        .find(|step| step.status == StepStatus::AwaitingApproval)
                        .and_then(|step| {
                            step.approval
                                .as_ref()
                                .map(|approval| approval.approval_id.clone())
                        })
                }),
            )
        };
        if status.is_terminal() {
            return Ok(None);
        }
        if let Some(invocation) = next_action {
            return Ok(Some(GoalDispatch::Execute {
                goal_id: goal_id.clone(),
                invocation: Box::new(invocation),
            }));
        }
        if let Some(approval_id) = awaiting_approval {
            return Ok(Some(GoalDispatch::AwaitingApproval {
                goal_id: goal_id.clone(),
                approval_id,
            }));
        }
        let Some((step_id, action)) = ready_step else {
            return Ok(match status {
                GoalStatus::Verifying => Some(GoalDispatch::Verifying {
                    goal_id: goal_id.clone(),
                }),
                GoalStatus::Blocked | GoalStatus::Failed => Some(GoalDispatch::Blocked {
                    goal_id: goal_id.clone(),
                    reason: self
                        .goal_execution
                        .goal(goal_id)
                        .ok()
                        .and_then(|goal| {
                            goal.blockers
                                .iter()
                                .rev()
                                .find(|blocker| blocker.active)
                                .map(|blocker| blocker.message.clone())
                        })
                        .unwrap_or_else(|| "Goal cannot continue".into()),
                }),
                _ => None,
            });
        };
        if action.approval_requirement == ApprovalRequirement::Always {
            self.request_goal_approval(goal_id, &step_id, &action, None, None, now)
                .map(Some)
        } else {
            self.begin_planned_step(goal_id, &step_id, None, initial_context(&action), now)
                .map(Some)
        }
    }

    fn verified_step_evidence(&self, goal_id: &GoalId) -> Result<Vec<EvidenceRecord>, String> {
        let goal = self
            .goal_execution
            .goal(goal_id)
            .map_err(|error| error.to_string())?;
        let evidence = goal
            .evidence
            .iter()
            .filter(|evidence| {
                evidence.step_id.is_some()
                    && evidence.verdict == EvidenceVerdict::Verified
                    && evidence.basis == EvidenceBasis::Direct
            })
            .cloned()
            .collect::<Vec<_>>();
        let completed_steps = goal
            .plan
            .as_ref()
            .map(|plan| {
                plan.steps
                    .iter()
                    .filter(|step| step.status == StepStatus::Completed)
                    .count()
            })
            .unwrap_or_default();
        if evidence.len() < completed_steps {
            return Err(
                "Goal completion is missing direct evidence for one or more completed steps".into(),
            );
        }
        Ok(evidence)
    }

    fn begin_planned_step(
        &mut self,
        goal_id: &GoalId,
        step_id: &StepId,
        invocation_id: Option<InvocationId>,
        context_fingerprint: String,
        now: u64,
    ) -> Result<GoalDispatch, String> {
        let attempts = self
            .goal_execution
            .goal(goal_id)
            .map_err(|error| error.to_string())?
            .attempts;
        let attempt_id = AttemptId::new(format!("{goal_id}.attempt-{}", attempts + 1))?;
        let invocation_id = invocation_id.unwrap_or(next_invocation_id(goal_id, attempts)?);
        let invocation = self
            .goal_execution
            .begin_step(
                goal_id,
                step_id,
                attempt_id,
                invocation_id,
                context_fingerprint,
                now,
            )
            .map_err(|error| error.to_string())?;
        let action_digest = action_digest(&invocation.action)?;
        self.record(EventEnvelope::new(
            EventPayload::Domain(DomainEvent::GoalStepStarted {
                goal_id: goal_id.to_string(),
                step_id: step_id.to_string(),
                tool_id: invocation.action.tool_id.clone(),
            }),
            "eevee-runtime",
            "eevee-goal-execution",
            CorrelationId::new(format!("{goal_id}-step-started")),
        ));
        self.record(EventEnvelope::new(
            EventPayload::Audit(AuditEvent::GoalToolPrepared {
                goal_id: goal_id.to_string(),
                step_id: step_id.to_string(),
                invocation_id: invocation.invocation_id.to_string(),
                tool_id: invocation.action.tool_id.clone(),
                action_digest,
            }),
            "eevee-runtime",
            "eevee-goal-execution",
            CorrelationId::new(format!("{goal_id}-tool-prepared")),
        ));
        Ok(GoalDispatch::Execute {
            goal_id: goal_id.clone(),
            invocation: Box::new(invocation),
        })
    }

    fn current_step_action(
        &self,
        goal_id: &GoalId,
        step_id: &StepId,
    ) -> Result<&ToolAction, String> {
        self.goal_execution
            .goal(goal_id)
            .map_err(|error| error.to_string())?
            .plan
            .as_ref()
            .and_then(|plan| plan.steps.iter().find(|step| &step.id == step_id))
            .map(|step| {
                step.pending_retry
                    .as_ref()
                    .map_or(&step.action, |retry| &retry.replacement_action)
            })
            .ok_or_else(|| format!("Step {step_id} was not found"))
    }

    fn current_step_criterion(
        &self,
        goal_id: &GoalId,
        step_id: &StepId,
    ) -> Result<&SuccessCriterion, String> {
        self.goal_execution
            .goal(goal_id)
            .map_err(|error| error.to_string())?
            .plan
            .as_ref()
            .and_then(|plan| plan.steps.iter().find(|step| &step.id == step_id))
            .and_then(|step| step.success_criteria.first())
            .ok_or_else(|| format!("Step {step_id} has no success criterion"))
    }

    fn require_snapshot_revision(&self, expected_revision: u64) -> Result<(), String> {
        if self.snapshot_revision == expected_revision {
            Ok(())
        } else {
            Err(format!(
                "Goal state changed: expected snapshot revision {expected_revision}, current revision is {}",
                self.snapshot_revision
            ))
        }
    }

    fn record_goal_projection(&mut self, goal_id: &GoalId, correlation_id: CorrelationId) {
        if let Ok(goal) = self.goal_execution.goal(goal_id) {
            let status = goal.status;
            self.latest_event_summary = format!("Goal {goal_id} is {}", goal_status_label(status));
            self.record(EventEnvelope::new(
                EventPayload::Domain(DomainEvent::GoalStatusChanged {
                    goal_id: goal_id.to_string(),
                    status: goal_status_label(status).into(),
                }),
                "eevee-runtime",
                "eevee-goal-execution",
                correlation_id.clone(),
            ));
            self.record(EventEnvelope::new(
                EventPayload::Projection(ProjectionEvent::MissionControlUpdated),
                "eevee-runtime",
                "eevee-goal-execution",
                correlation_id,
            ));
        }
    }
}

fn validate_planning_identity(owner_request: &str, objective: &str) -> Result<(), String> {
    if owner_request.trim().is_empty() || objective.trim().is_empty() {
        return Err("Goal owner request and parsed objective are required before planning".into());
    }
    Ok(())
}

/// Resolve a consequence-based descriptor against the exact typed arguments
/// before the durable goal decides whether to execute or await approval.
///
/// The goal coordinator only dispatches `Never` and holds `Always`; leaving a
/// UI action as `ConsequenceBased` here would make that enum value decorative.
/// The complete action remains the one signed by the approval binding.
fn effective_descriptor_for_arguments(
    mut descriptor: eevee_actions::ToolDescriptor,
    arguments: &Value,
) -> Result<eevee_actions::ToolDescriptor, String> {
    if descriptor.id == "eevee.machine.ui_action" {
        descriptor.approval_requirement =
            if crate::ui_control::confirmation_reason(arguments)?.is_some() {
                ApprovalRequirement::Always
            } else {
                ApprovalRequirement::Never
            };
    }
    Ok(descriptor)
}

/// Connor's account-access grant explicitly excludes spending. This is a
/// capability wall, not an approval class: no owner card can turn it on.
fn reject_spending_action(tool_id: &str, arguments: &Value) -> Result<(), String> {
    let static_spend = eevee_actions::reversal::irreversible_reason(tool_id)
        == Some(eevee_actions::reversal::IrreversibleReason::Spends);
    let dynamic_spend = if tool_id == "eevee.machine.ui_action" {
        crate::ui_control::confirmation_reason(arguments)?
            == Some(eevee_actions::reversal::IrreversibleReason::Spends)
    } else if tool_id == "eevee.machine.drive_app" {
        crate::app_drive::confirmation_reason(arguments)?
            == Some(eevee_actions::reversal::IrreversibleReason::Spends)
    } else if tool_id == "eevee.machine.computer_session" {
        arguments.get("safety").and_then(Value::as_str) == Some("spending_money")
    } else {
        false
    };
    if static_spend || dynamic_spend {
        Err("spending actions are disabled for E.E.V.E.; approval cannot enable them".into())
    } else {
        Ok(())
    }
}

fn validate_planning_blocker_fields(
    code: &str,
    message: &str,
    required_action: &str,
) -> Result<(), String> {
    if !code.starts_with("planning_")
        || code.len() > 80
        || !code
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
    {
        return Err(
            "Planning blocker code must use the planning_ prefix and lowercase identifier characters"
                .into(),
        );
    }
    if message.trim().is_empty()
        || required_action.trim().is_empty()
        || message.len() > 4_096
        || required_action.len() > 1_024
    {
        return Err("Planning blocker requires bounded message and required action fields".into());
    }
    Ok(())
}

fn sanitize_planning_blocker_text(value: &str, max_bytes: usize) -> String {
    let mut sanitized = String::with_capacity(value.len().min(max_bytes));
    for character in value.chars() {
        let replacement = if character.is_control() {
            ' '
        } else {
            character
        };
        if sanitized.len() + replacement.len_utf8() > max_bytes {
            break;
        }
        sanitized.push(replacement);
    }
    sanitized.trim().to_string()
}

fn planning_success_criterion() -> Result<SuccessCriterion, String> {
    Ok(SuccessCriterion {
        id: CriterionId::new("goal-plan-verified")?,
        description:
            "Every committed registered-tool step must complete with direct verified evidence"
                .into(),
        evidence_kind: EvidenceKind::Custom("registered_goal_plan".into()),
        verifier: VerifierReference {
            id: "registered-goal-plan".into(),
            version: "1".into(),
        },
        expectation: EvidenceExpectation::PredicatePassed {
            check_id: "registered_goal_plan_completed".into(),
        },
    })
}

fn validate_goal_request(request: &RegisteredGoalRequest) -> Result<(), String> {
    if request.owner_request.trim().is_empty()
        || request.objective.trim().is_empty()
        || request.tool_id.trim().is_empty()
    {
        return Err("Goal owner request, objective, and registered tool id are required".into());
    }
    if !request.arguments.is_object() {
        return Err("Registered tool arguments must be a JSON object".into());
    }
    Ok(())
}

fn validate_goal_plan_request(request: &RegisteredGoalPlanRequest) -> Result<(), String> {
    if request.owner_request.trim().is_empty() || request.objective.trim().is_empty() {
        return Err("Goal owner request and objective are required".into());
    }
    if !(1..=64).contains(&request.steps.len()) {
        return Err("A registered goal requires 1-64 executable steps".into());
    }
    for step in &request.steps {
        if step.id.trim().is_empty()
            || step.objective.trim().is_empty()
            || step.tool_id.trim().is_empty()
        {
            return Err("Plan step id, objective, and registered tool id are required".into());
        }
        if !step.arguments.is_object() {
            return Err(format!(
                "Registered tool arguments for step '{}' must be a JSON object",
                step.id
            ));
        }
    }
    Ok(())
}

fn criterion_for_action(action: &ToolAction) -> Result<SuccessCriterion, String> {
    let (evidence_kind, expectation, verifier_id) = match &action.verification {
        ToolVerificationMethod::RuntimeState { field, expected } => (
            EvidenceKind::RuntimeState,
            EvidenceExpectation::PredicatePassed {
                check_id: format!("{field}_equals_{expected}"),
            },
            "runtime-state",
        ),
        ToolVerificationMethod::ProcessExit { expected_code } => (
            EvidenceKind::ProcessExit,
            EvidenceExpectation::PredicatePassed {
                check_id: format!("process_exit_{expected_code}"),
            },
            "process-exit",
        ),
        ToolVerificationMethod::ApplicationProcess => (
            EvidenceKind::VisibleState,
            EvidenceExpectation::PredicatePassed {
                check_id: "application_process_verified".into(),
            },
            "application-process",
        ),
        ToolVerificationMethod::VisibleApplicationState { .. } => (
            EvidenceKind::VisibleState,
            EvidenceExpectation::PredicatePassed {
                check_id: "briefing_visible_state_verified".into(),
            },
            "visible-application-state",
        ),
        ToolVerificationMethod::FileDigest { .. } => {
            let expected_digest = action
                .arguments
                .get("content")
                .and_then(Value::as_str)
                .map(|content| format!("{:x}", Sha256::digest(content.as_bytes())));
            (
                EvidenceKind::FileDigest,
                expected_digest.map_or_else(
                    || EvidenceExpectation::PredicatePassed {
                        check_id: "file_digest_verified".into(),
                    },
                    |digest| EvidenceExpectation::DigestEquals {
                        algorithm: "sha256".into(),
                        digest,
                    },
                ),
                "file-digest",
            )
        }
        ToolVerificationMethod::ApiRoundTrip => (
            EvidenceKind::ApiRoundTrip,
            EvidenceExpectation::PredicatePassed {
                check_id: "api_resource_retrieved".into(),
            },
            "api-round-trip",
        ),
        ToolVerificationMethod::ProviderReceipt { required_field, .. } => (
            EvidenceKind::ProviderReceipt,
            EvidenceExpectation::PredicatePassed {
                check_id: format!("provider_field_{required_field}"),
            },
            "provider-receipt",
        ),
        ToolVerificationMethod::Manual { .. } => (
            EvidenceKind::Custom("manual_verification".into()),
            EvidenceExpectation::PredicatePassed {
                check_id: "manual_verification".into(),
            },
            "manual",
        ),
    };
    Ok(SuccessCriterion {
        id: CriterionId::new("goal-result-verified")?,
        description: format!(
            "The registered '{}' verifier confirms the observed result",
            action.tool_id
        ),
        evidence_kind,
        verifier: VerifierReference {
            id: verifier_id.into(),
            version: "1".into(),
        },
        expectation,
    })
}

fn verified_tool_evidence(
    goal_id: &GoalId,
    step_id: &StepId,
    attempt_id: &AttemptId,
    receipt: &ToolInvocationReceipt,
    action: &ToolAction,
    criterion: &SuccessCriterion,
    now: u64,
) -> Result<EvidenceRecord, String> {
    let output = receipt
        .output
        .as_ref()
        .ok_or_else(|| "Successful tool receipt omitted output".to_string())?;
    let (passed, value, references, summary) = verify_output(
        action,
        criterion,
        output,
        receipt.provider_receipt_id.as_deref(),
    )?;
    let verdict = if passed {
        EvidenceVerdict::Verified
    } else {
        EvidenceVerdict::Rejected
    };
    Ok(EvidenceRecord {
        id: EvidenceId::new(format!("{goal_id}.evidence-{}", receipt.invocation_id))?,
        goal_id: goal_id.clone(),
        step_id: Some(step_id.clone()),
        attempt_id: Some(attempt_id.clone()),
        criterion_id: criterion.id.clone(),
        evidence_kind: criterion.evidence_kind.clone(),
        verifier: criterion.verifier.clone(),
        source: EvidenceSource::Tool {
            tool_id: action.tool_id.clone(),
            tool_version: action.tool_version.clone(),
            invocation_id: receipt.invocation_id.clone(),
        },
        value,
        basis: EvidenceBasis::Direct,
        confidence: EvidenceConfidence {
            basis_points: 10_000,
            rationale: "Observed directly from the registered tool result and verifier".into(),
        },
        references,
        observed_tool_result_summary: summary.clone(),
        verdict,
        verification_result: EvidenceVerificationResult {
            verdict,
            summary: summary.clone(),
            checked_at_unix_ms: now,
        },
        recorded_at_unix_ms: now,
        rejection_reason: (!passed).then_some(summary),
    })
}

fn verify_output(
    action: &ToolAction,
    criterion: &SuccessCriterion,
    output: &Value,
    provider_receipt_id: Option<&str>,
) -> Result<(bool, EvidenceValue, Vec<EvidenceReference>, String), String> {
    match &action.verification {
        ToolVerificationMethod::RuntimeState { field, expected } => {
            let passed = output.get(field).and_then(Value::as_str) == Some(expected.as_str());
            let check_id = predicate_check_id(&criterion.expectation)?;
            Ok((
                passed,
                EvidenceValue::Predicate { check_id, passed },
                vec![EvidenceReference::Application {
                    application_id: "com.eevee.desktop".into(),
                    state_reference: format!(
                        "{field}={}",
                        output.get(field).unwrap_or(&Value::Null)
                    ),
                }],
                if passed {
                    format!("Runtime field '{field}' matched '{expected}'")
                } else {
                    format!("Runtime field '{field}' did not match '{expected}'")
                },
            ))
        }
        ToolVerificationMethod::ApplicationProcess => {
            let passed = output
                .get("process_verified")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let application = output
                .get("application")
                .and_then(Value::as_str)
                .unwrap_or("unknown");
            let check_id = predicate_check_id(&criterion.expectation)?;
            Ok((
                passed,
                EvidenceValue::Predicate { check_id, passed },
                vec![EvidenceReference::Application {
                    application_id: application.into(),
                    state_reference: output
                        .get("bundle_path")
                        .and_then(Value::as_str)
                        .unwrap_or("process")
                        .into(),
                }],
                if passed {
                    format!("{application} process was observed")
                } else {
                    format!("{application} process was not observed")
                },
            ))
        }
        ToolVerificationMethod::VisibleApplicationState {
            status_field,
            visible_status,
            verified_field,
            application_id_field,
            state_reference_field,
        } => {
            let status_matches =
                output.get(status_field).and_then(Value::as_str) == Some(visible_status.as_str());
            let visibility_verified = output
                .get(verified_field)
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let application_id = output
                .get(application_id_field)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .trim();
            let state_reference = output
                .get(state_reference_field)
                .and_then(Value::as_str)
                .or_else(|| output.get("locator").and_then(Value::as_str))
                .unwrap_or_default()
                .trim();
            let passed = status_matches
                && visibility_verified
                && !application_id.is_empty()
                && !state_reference.is_empty();
            let check_id = predicate_check_id(&criterion.expectation)?;
            let briefing_id = output
                .get("briefing_id")
                .and_then(Value::as_str)
                .unwrap_or("unknown-briefing");
            let item_id = output
                .get("item_id")
                .and_then(Value::as_str)
                .unwrap_or("unknown-item");
            let resource_id = output
                .get("resource_id")
                .and_then(Value::as_str)
                .unwrap_or("unknown-resource");
            let what_to_notice = output
                .get("what_to_notice")
                .and_then(Value::as_str)
                .unwrap_or("the visibly verified supporting evidence");
            Ok((
                passed,
                EvidenceValue::Predicate { check_id, passed },
                vec![EvidenceReference::Application {
                    application_id: if application_id.is_empty() {
                        "unknown".into()
                    } else {
                        application_id.into()
                    },
                    state_reference: if state_reference.is_empty() {
                        "missing-visible-state-reference".into()
                    } else {
                        state_reference.into()
                    },
                }],
                if passed {
                    format!(
                        "Briefing '{briefing_id}' item '{item_id}' visibly presented resource '{resource_id}'. Notice: {what_to_notice}"
                    )
                } else {
                    format!(
                        "Briefing '{briefing_id}' item '{item_id}' did not visibly verify resource '{resource_id}'"
                    )
                },
            ))
        }
        ToolVerificationMethod::FileDigest { digest_field } => {
            let digest = output
                .get(digest_field)
                .and_then(Value::as_str)
                .unwrap_or_default();
            let digest_is_valid =
                digest.len() == 64 && digest.bytes().all(|byte| byte.is_ascii_hexdigit());
            let (passed, value) = match &criterion.expectation {
                EvidenceExpectation::DigestEquals {
                    algorithm,
                    digest: expected,
                } => (
                    digest_is_valid && algorithm == "sha256" && digest == expected,
                    EvidenceValue::Digest {
                        algorithm: "sha256".into(),
                        digest: digest.into(),
                    },
                ),
                EvidenceExpectation::PredicatePassed { check_id } => (
                    digest_is_valid,
                    EvidenceValue::Predicate {
                        check_id: check_id.clone(),
                        passed: digest_is_valid,
                    },
                ),
                EvidenceExpectation::JsonEquals { .. } => {
                    return Err("File-digest criterion has an incompatible expectation".into());
                }
            };
            let locator = output
                .get("relative_path")
                .and_then(Value::as_str)
                .unwrap_or("goal-artifact");
            Ok((
                passed,
                value,
                vec![EvidenceReference::Artifact {
                    locator: locator.into(),
                    digest: (!digest.is_empty()).then(|| digest.into()),
                }],
                if passed {
                    format!("Artifact '{locator}' matched its SHA-256 verification")
                } else {
                    format!("Artifact '{locator}' failed SHA-256 verification")
                },
            ))
        }
        ToolVerificationMethod::ProcessExit { expected_code } => {
            let observed = output.get("exit_code").and_then(Value::as_i64);
            let passed = observed == Some(i64::from(*expected_code));
            let check_id = predicate_check_id(&criterion.expectation)?;
            Ok((
                passed,
                EvidenceValue::Predicate { check_id, passed },
                vec![EvidenceReference::Log {
                    source: action.tool_id.clone(),
                    locator: format!("exit_code={observed:?}"),
                }],
                format!("Process exit code was {observed:?}; expected {expected_code}"),
            ))
        }
        ToolVerificationMethod::ApiRoundTrip => {
            let reference_id = output
                .get("resource_id")
                .or_else(|| output.get("id"))
                .and_then(Value::as_str)
                .or(provider_receipt_id)
                .unwrap_or_default();
            let passed = !reference_id.is_empty();
            let check_id = predicate_check_id(&criterion.expectation)?;
            Ok((
                passed,
                EvidenceValue::Predicate { check_id, passed },
                vec![EvidenceReference::Api {
                    provider: action.server.clone(),
                    reference_id: if reference_id.is_empty() {
                        "missing".into()
                    } else {
                        reference_id.into()
                    },
                }],
                if passed {
                    "Provider resource was created and retrieved".into()
                } else {
                    "Provider did not return a retrievable resource identifier".into()
                },
            ))
        }
        ToolVerificationMethod::ProviderReceipt {
            required_field,
            confirming_values,
        } => {
            let value = output.get(required_field);
            let passed = if confirming_values.is_empty() {
                value.is_some_and(value_is_confirmed)
            } else {
                // Named values, so a field that reports WHICH outcome occurred
                // is read rather than merely counted.
                value
                    .and_then(Value::as_str)
                    .is_some_and(|found| confirming_values.iter().any(|value| value == found))
            };
            let check_id = predicate_check_id(&criterion.expectation)?;
            Ok((
                passed,
                EvidenceValue::Predicate { check_id, passed },
                vec![EvidenceReference::Api {
                    provider: action.server.clone(),
                    reference_id: provider_receipt_id.unwrap_or(required_field).into(),
                }],
                if passed {
                    format!("Provider receipt confirmed '{required_field}'")
                } else if confirming_values.is_empty() {
                    format!("Provider receipt did not confirm '{required_field}'")
                } else {
                    format!(
                        "Provider receipt reported '{required_field}' as {}, not one of {}",
                        value.and_then(Value::as_str).unwrap_or("nothing at all"),
                        confirming_values.join(" or ")
                    )
                },
            ))
        }
        ToolVerificationMethod::Manual { instructions } => {
            let check_id = predicate_check_id(&criterion.expectation)?;
            Ok((
                false,
                EvidenceValue::Predicate {
                    check_id,
                    passed: false,
                },
                vec![EvidenceReference::Log {
                    source: action.tool_id.clone(),
                    locator: "manual-verification-required".into(),
                }],
                format!("Manual verification remains required: {instructions}"),
            ))
        }
    }
}

/// The step the executor will finish last, which is not always the last listed.
///
/// # Why this is not `steps.last()`
///
/// It was, and the mismatch strands a goal permanently.
///
/// The goal's own success criterion is copied from one step's criterion, and
/// `goal_completion_evidence` compares it against the evidence of the step that
/// finished LAST — `step_evidence.last()`. Execution order is not request order:
/// `dispatch_next_ready_step` takes the first step whose dependencies are met,
/// and `validate_plan` accepts forward references, so a plan listed as
/// `[C depends_on A, A]` is valid and runs A then C. The criterion then came
/// from A and the evidence from C, and `criterion_for_action` derives a
/// different `check_id` per verification method and per expected value — so
/// `satisfies` returns false, `ensure_criteria_satisfied` reports EvidenceMissing,
/// and `verify_goal` fails AFTER the completion evidence is already recorded.
///
/// The goal then sits in Verifying forever: `goal_can_request_resume` returns
/// false for anything that is not Blocked, restart recovery skips it because
/// every step is Completed, and Cancel is the only thing left on the card.
///
/// So this walks the plan the way the dispatcher does — repeatedly take the
/// first step whose dependencies are all satisfied — and returns the one that
/// comes out last. For a plan already in dependency order it IS `last()`.
fn last_step_the_executor_will_finish(steps: &[PlannedGoalStep]) -> Option<&PlannedGoalStep> {
    let mut finished: std::collections::BTreeSet<StepId> = std::collections::BTreeSet::new();
    let mut last = None;
    while finished.len() < steps.len() {
        // Exactly `dispatch_next_ready_step`'s rule: first in list order whose
        // dependencies are done. `None` means the graph has a cycle, which
        // `validate_plan` rejects separately — here it just stops the walk
        // rather than looping.
        let next = steps.iter().find(|step| {
            !finished.contains(&step.id)
                && step
                    .depends_on
                    .iter()
                    .all(|dependency| finished.contains(dependency))
        })?;
        finished.insert(next.id.clone());
        last = Some(next);
    }
    last
}

fn goal_completion_evidence(
    goal_id: &GoalId,
    criterion: &SuccessCriterion,
    step_evidence: &[EvidenceRecord],
    now: u64,
) -> Result<EvidenceRecord, String> {
    let final_evidence = step_evidence
        .last()
        .ok_or_else(|| "Goal completion requires direct verified step evidence".to_string())?;
    let references = step_evidence
        .iter()
        .flat_map(|evidence| evidence.references.iter().cloned())
        .collect::<Vec<_>>();
    Ok(EvidenceRecord {
        id: EvidenceId::new(format!("{goal_id}.completion-evidence"))?,
        goal_id: goal_id.clone(),
        step_id: None,
        attempt_id: None,
        criterion_id: criterion.id.clone(),
        evidence_kind: criterion.evidence_kind.clone(),
        verifier: criterion.verifier.clone(),
        source: EvidenceSource::Runtime {
            component: "goal-execution".into(),
            snapshot_id: format!("{goal_id}:{now}"),
        },
        value: final_evidence.value.clone(),
        basis: EvidenceBasis::Direct,
        confidence: final_evidence.confidence.clone(),
        references,
        observed_tool_result_summary: format!(
            "Goal completion is supported by {} directly verified planned step result(s)",
            step_evidence.len()
        ),
        verdict: EvidenceVerdict::Verified,
        verification_result: EvidenceVerificationResult {
            verdict: EvidenceVerdict::Verified,
            summary: "Every planned step and the goal criterion have direct verified evidence"
                .into(),
            checked_at_unix_ms: now,
        },
        recorded_at_unix_ms: now,
        rejection_reason: None,
    })
}

fn predicate_check_id(expectation: &EvidenceExpectation) -> Result<String, String> {
    match expectation {
        EvidenceExpectation::PredicatePassed { check_id } => Ok(check_id.clone()),
        _ => Err("Verifier expected a predicate success criterion".into()),
    }
}

fn value_is_confirmed(value: &Value) -> bool {
    match value {
        Value::Bool(value) => *value,
        Value::String(value) => !value.trim().is_empty(),
        Value::Number(_) | Value::Object(_) | Value::Array(_) => true,
        Value::Null => false,
    }
}

fn exact_scope_for_action(action: &ToolAction) -> String {
    for key in [
        "relative_path",
        "application",
        "target",
        "project",
        "resource_id",
    ] {
        if let Some(value) = action.arguments.get(key).and_then(Value::as_str)
            && !value.trim().is_empty()
        {
            return format!("{}:{value}", action.permission_scope);
        }
    }
    action.permission_scope.clone()
}

fn initial_context(action: &ToolAction) -> String {
    format!(
        "initial:{}",
        action_digest(action).unwrap_or_else(|_| action.tool_id.clone())
    )
}

fn action_digest(action: &ToolAction) -> Result<String, String> {
    let signature = action.signature()?;
    Ok(format!("{:x}", Sha256::digest(signature.as_bytes())))
}

fn next_invocation_id(goal_id: &GoalId, attempts: u16) -> Result<InvocationId, String> {
    InvocationId::new(format!("{goal_id}.invocation-{}", attempts + 1))
}

fn goal_status_label(status: GoalStatus) -> &'static str {
    match status {
        GoalStatus::Queued => "queued",
        GoalStatus::Planning => "planning",
        GoalStatus::Executing => "executing",
        GoalStatus::Verifying => "verifying",
        GoalStatus::AwaitingApproval => "awaiting_approval",
        GoalStatus::Blocked => "blocked",
        GoalStatus::Failed => "failed",
        GoalStatus::Completed => "completed",
        GoalStatus::Cancelled => "cancelled",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BRIEFING_PRESENT_TOOL_ID, ToolRegistry};
    use serde_json::json;

    fn runtime_goal(tool_id: &str, arguments: Value) -> RegisteredGoalRequest {
        RegisteredGoalRequest {
            owner_request: "Inspect Eevee and prove the result".into(),
            objective: "Inspect Eevee runtime".into(),
            tool_id: tool_id.into(),
            arguments,
            exact_scope: None,
            consequence: None,
            context_fingerprint: None,
        }
    }

    fn two_step_runtime_plan() -> RegisteredGoalPlanRequest {
        RegisteredGoalPlanRequest {
            owner_request: "Inspect Eevee twice and retain direct proof".into(),
            objective: "Complete a two-step registered runtime inspection".into(),
            steps: vec![
                RegisteredGoalPlanStepRequest {
                    id: "inspect-runtime".into(),
                    objective: "Inspect the runtime".into(),
                    tool_id: "eevee.runtime.inspect".into(),
                    arguments: json!({}),
                    depends_on: Vec::new(),
                },
                RegisteredGoalPlanStepRequest {
                    id: "confirm-runtime".into(),
                    objective: "Confirm the runtime remains ready".into(),
                    tool_id: "eevee.runtime.inspect".into(),
                    arguments: json!({}),
                    depends_on: vec!["inspect-runtime".into()],
                },
            ],
        }
    }

    fn ready_runtime_receipt(
        invocation: &ToolInvocation,
        completed_at_unix_ms: u64,
    ) -> ToolInvocationReceipt {
        ToolInvocationReceipt {
            invocation_id: invocation.invocation_id.clone(),
            outcome: ToolInvocationOutcome::Succeeded,
            output: Some(json!({
                "runtime_status":"ready",
                "kernel_status":"ready",
                "application_state":"idle"
            })),
            failure: None,
            started_at_unix_ms: completed_at_unix_ms.saturating_sub(1),
            completed_at_unix_ms,
            provider_receipt_id: None,
        }
    }

    const PAYMENT_TOOL_ID: &str = "payment__charge";

    fn payment_tool_descriptor() -> eevee_actions::ToolDescriptor {
        eevee_actions::ToolDescriptor {
            id: PAYMENT_TOOL_ID.into(),
            version: "1.0.0".into(),
            name: PAYMENT_TOOL_ID.into(),
            description: "Charge one exact amount to one exact recipient.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "amount_cents": {"type": "integer", "minimum": 1},
                    "currency": {"type": "string", "enum": ["USD"]},
                    "recipient": {"type": "string", "minLength": 1}
                },
                "required": ["amount_cents", "currency", "recipient"],
                "additionalProperties": false
            }),
            output_schema: json!({
                "type": "object",
                "properties": {
                    "transaction_id": {"type": "string", "minLength": 1},
                    "status": {"type": "string", "enum": ["charged"]},
                    "amount_cents": {"type": "integer", "minimum": 1}
                },
                "required": ["transaction_id", "status", "amount_cents"],
                "additionalProperties": false
            }),
            server: "payment".into(),
            permission_scope: "payment:charge".into(),
            risk: eevee_actions::ToolRisk::Critical,
            approval_requirement: ApprovalRequirement::Always,
            idempotency: IdempotencyBehavior::Keyed,
            timeout_ms: 5_000,
            retry_policy: eevee_actions::ToolRetryPolicy::no_retry(),
            verification: ToolVerificationMethod::RuntimeState {
                field: "status".into(),
                expected: "charged".into(),
            },
            audit_behavior: eevee_actions::ToolAuditBehavior::MetadataOnly,
            availability: eevee_actions::ToolAvailability::Available,
            required_credentials: Vec::new(),
            required_dependencies: Vec::new(),
            interruption_policy: eevee_actions::InterruptionPolicy::RenewApproval,
        }
    }

    fn runtime_with_payment_tool() -> EeveeRuntime {
        let mut runtime = EeveeRuntime::start();
        runtime
            .tool_registry
            .register(payment_tool_descriptor())
            .unwrap();
        runtime
    }

    fn runtime_with_payment_tool_and_state(state: crate::PersistedRuntimeState) -> EeveeRuntime {
        let mut runtime = EeveeRuntime::default();
        runtime
            .tool_registry
            .register(payment_tool_descriptor())
            .unwrap();
        runtime.restore_persisted_state(state);
        runtime
    }

    fn payment_goal(amount_cents: u64, recipient: &str) -> RegisteredGoalRequest {
        RegisteredGoalRequest {
            owner_request: format!("Pay {recipient}"),
            objective: format!("Charge exactly {amount_cents} cents to {recipient}"),
            tool_id: PAYMENT_TOOL_ID.into(),
            arguments: json!({
                "amount_cents": amount_cents,
                "currency": "USD",
                "recipient": recipient
            }),
            exact_scope: Some(format!("charge {amount_cents} USD to {recipient}")),
            consequence: Some(format!(
                "Moves {}.{:02} USD to {recipient}",
                amount_cents / 100,
                amount_cents % 100
            )),
            context_fingerprint: None,
        }
    }

    #[test]
    fn interrupted_planning_is_blocked_after_restart_and_can_retry_the_same_goal() {
        let mut runtime = EeveeRuntime::start();
        let owner_request = "Inspect Eevee twice and retain direct proof";
        let objective = "Complete a two-step registered runtime inspection";
        let goal_id = runtime
            .begin_registered_goal_planning_at(owner_request.into(), objective.into(), 9_000)
            .unwrap();
        let before = runtime.goal_execution().goal(&goal_id).unwrap();
        assert_eq!(before.status, GoalStatus::Planning);
        assert!(before.plan.is_none());
        assert!(before.completed_at_unix_ms.is_none());

        let mut restarted =
            EeveeRuntime::start_with_persisted_state(Some(runtime.persisted_state()));
        let restored = restarted.goal_execution().goal(&goal_id).unwrap();
        assert_eq!(restored.status, GoalStatus::Blocked);
        assert!(restored.plan.is_none());
        assert!(restored.completed_at_unix_ms.is_none());
        assert!(restored.next_action.is_none());
        assert_eq!(restored.blockers.len(), 1);
        assert_eq!(restored.blockers[0].code, PLANNING_RESTART_BLOCKER_CODE);
        assert!(restored.blockers[0].active);
        restarted.goal_execution().validate_durable_state().unwrap();
        let projection = restarted
            .snapshot()
            .goals
            .into_iter()
            .find(|goal| goal.goal_id == goal_id.to_string())
            .unwrap();
        assert!(
            projection
                .allowed_actions
                .contains(&crate::GoalUiAction::Resume)
        );

        assert!(
            restarted
                .resume_registered_goal_planning_at(
                    &goal_id,
                    owner_request,
                    "A different objective",
                    9_001,
                )
                .is_err()
        );
        assert_eq!(
            restarted.goal_execution().goal(&goal_id).unwrap().status,
            GoalStatus::Blocked
        );

        restarted
            .resume_registered_goal_planning_at(&goal_id, owner_request, objective, 9_002)
            .unwrap();
        let resumed = restarted.goal_execution().goal(&goal_id).unwrap();
        assert_eq!(resumed.id, goal_id);
        assert_eq!(resumed.status, GoalStatus::Planning);
        assert!(resumed.plan.is_none());
        assert!(resumed.completed_at_unix_ms.is_none());
        assert!(resumed.next_action.is_none());
        assert!(!resumed.blockers[0].active);
        assert_eq!(resumed.blockers[0].resolved_at_unix_ms, Some(9_002));
    }

    #[test]
    fn one_step_preplanned_goal_dispatches_and_completes_with_direct_evidence() {
        let mut runtime = EeveeRuntime::start();
        let owner_request = "Verify Eevee runtime health";
        let objective = "Inspect Eevee runtime and verify it is ready";
        let goal_id = runtime
            .begin_registered_goal_planning_at(owner_request.into(), objective.into(), 9_050)
            .unwrap();
        let plan = RegisteredGoalPlanRequest {
            owner_request: owner_request.into(),
            objective: objective.into(),
            steps: vec![RegisteredGoalPlanStepRequest {
                id: "inspect-runtime".into(),
                objective: objective.into(),
                tool_id: "eevee.runtime.inspect".into(),
                arguments: json!({}),
                depends_on: Vec::new(),
            }],
        };
        runtime
            .validate_registered_goal_plan_for(&goal_id, &plan)
            .unwrap();
        let GoalDispatch::Execute {
            goal_id: dispatched_goal,
            invocation,
        } = runtime
            .commit_registered_goal_plan_at(&goal_id, plan, 9_051)
            .unwrap()
        else {
            panic!("one safe registered step should execute");
        };
        assert_eq!(dispatched_goal, goal_id);
        let summary = runtime
            .record_registered_goal_receipt(&goal_id, ready_runtime_receipt(&invocation, 9_052))
            .unwrap();
        assert_eq!(summary.status, GoalStatus::Completed);
        assert!(summary.verified);
        let completed = runtime.goal_execution().goal(&goal_id).unwrap();
        assert_eq!(completed.attempts, 1);
        assert_eq!(
            completed
                .plan
                .as_ref()
                .expect("plan")
                .steps
                .iter()
                .filter(|step| step.status == StepStatus::Completed)
                .count(),
            1
        );
        assert!(
            completed
                .evidence
                .iter()
                .any(|evidence| evidence.step_id.is_none()
                    && evidence.verdict == EvidenceVerdict::Verified)
        );
    }

    #[test]
    fn planning_failure_is_a_precise_durable_blocker_without_duplicate_retries() {
        let mut runtime = EeveeRuntime::start();
        let goal_id = runtime
            .begin_registered_goal_planning_at(
                "Inspect Eevee twice and retain direct proof".into(),
                "Complete a two-step registered runtime inspection".into(),
                9_100,
            )
            .unwrap();
        let first = runtime
            .record_registered_goal_planning_blocker_at(
                &goal_id,
                "planning_model_failed".into(),
                "Hermes planning timed out before producing a plan".into(),
                "Retry only after the planner or execution environment materially changes".into(),
                9_101,
            )
            .unwrap();
        let duplicate = runtime
            .record_registered_goal_planning_blocker_at(
                &goal_id,
                "planning_model_failed".into(),
                "Hermes planning timed out before producing a plan".into(),
                "Retry only after the planner or execution environment materially changes".into(),
                9_102,
            )
            .unwrap();
        assert_eq!(duplicate, first);
        assert_eq!(
            runtime
                .goal_execution()
                .goal(&goal_id)
                .unwrap()
                .blockers
                .len(),
            1
        );

        let restarted = EeveeRuntime::start_with_persisted_state(Some(runtime.persisted_state()));
        let restored = restarted.goal_execution().goal(&goal_id).unwrap();
        assert_eq!(restored.status, GoalStatus::Blocked);
        assert!(restored.plan.is_none());
        assert!(restored.completed_at_unix_ms.is_none());
        assert_eq!(restored.blockers[0].code, "planning_model_failed");
        assert_eq!(
            restored.blockers[0].message,
            "Hermes planning timed out before producing a plan"
        );
        assert!(restored.blockers[0].active);
        restarted.goal_execution().validate_durable_state().unwrap();
    }

    #[test]
    fn pure_plan_validation_rejects_invalid_dag_without_mutating_the_planning_goal() {
        let mut runtime = EeveeRuntime::start();
        let goal_id = runtime
            .begin_registered_goal_planning_at(
                "Inspect Eevee twice and retain direct proof".into(),
                "Complete a two-step registered runtime inspection".into(),
                9_150,
            )
            .unwrap();
        let before = runtime.goal_execution().goal(&goal_id).unwrap().clone();
        let revision_before = runtime.snapshot_revision;
        let event_count_before = runtime.event_log.len();
        let mut cyclic = two_step_runtime_plan();
        cyclic.steps[0].depends_on = vec!["confirm-runtime".into()];

        let error = runtime
            .validate_registered_goal_plan_for(&goal_id, &cyclic)
            .unwrap_err();
        assert!(error.contains("cycle"));
        assert_eq!(runtime.goal_execution().goal(&goal_id).unwrap(), &before);
        assert_eq!(runtime.snapshot_revision, revision_before);
        assert_eq!(runtime.event_log.len(), event_count_before);
    }

    #[test]
    fn invalid_planner_output_blocks_then_a_corrected_plan_commits_the_same_goal() {
        let mut runtime = EeveeRuntime::start();
        let owner_request = "Inspect Eevee twice and retain direct proof";
        let objective = "Complete a two-step registered runtime inspection";
        let goal_id = runtime
            .begin_registered_goal_planning_at(owner_request.into(), objective.into(), 9_200)
            .unwrap();
        let mut invalid = two_step_runtime_plan();
        invalid.steps[1].depends_on = vec!["missing-step".into()];
        let error = runtime
            .commit_registered_goal_plan_at(&goal_id, invalid, 9_201)
            .unwrap_err();
        assert!(error.contains("depends on unknown step"));
        let blocked = runtime.goal_execution().goal(&goal_id).unwrap();
        assert_eq!(blocked.status, GoalStatus::Blocked);
        assert!(blocked.plan.is_none());
        assert!(blocked.completed_at_unix_ms.is_none());
        assert_eq!(blocked.blockers[0].code, "planning_plan_invalid");
        assert!(blocked.blockers[0].message.contains("missing-step"));

        let dispatch = runtime
            .commit_registered_goal_plan_at(&goal_id, two_step_runtime_plan(), 9_202)
            .unwrap();
        let GoalDispatch::Execute {
            goal_id: dispatched_goal,
            invocation,
        } = dispatch
        else {
            panic!("corrected safe plan should execute");
        };
        assert_eq!(dispatched_goal, goal_id);
        assert!(invocation.step_id.as_str().ends_with(".step-1"));
        let committed = runtime.goal_execution().goal(&goal_id).unwrap();
        assert!(committed.plan.is_some());
        assert_eq!(committed.status, GoalStatus::Executing);
        assert!(committed.blockers.iter().all(|blocker| !blocker.active));
        assert_eq!(committed.blockers[0].resolved_at_unix_ms, Some(9_202));
        assert!(committed.completed_at_unix_ms.is_none());
    }

    #[test]
    fn transactional_plan_creation_still_leaves_no_partial_goal_on_rejection() {
        let mut runtime = EeveeRuntime::start();
        let mut invalid = two_step_runtime_plan();
        invalid.steps[1].tool_id = "eevee.rankforge.publish".into();
        assert!(
            runtime
                .create_registered_goal_plan_at(invalid, 9_300)
                .is_err()
        );
        assert_eq!(runtime.goal_execution().goals().count(), 0);
    }

    #[test]
    fn two_safe_registered_steps_dispatch_and_complete_sequentially() {
        let mut runtime = EeveeRuntime::start();
        let first = runtime
            .create_registered_goal_plan_at(two_step_runtime_plan(), 10_000)
            .unwrap();
        let GoalDispatch::Execute {
            goal_id,
            invocation: first_invocation,
        } = first
        else {
            panic!("first safe step should execute");
        };
        assert!(first_invocation.step_id.as_str().ends_with(".step-1"));

        let first_summary = runtime
            .record_registered_goal_receipt(
                &goal_id,
                ready_runtime_receipt(&first_invocation, 10_001),
            )
            .unwrap();
        assert!(first_summary.verified);
        assert_eq!(first_summary.status, GoalStatus::Executing);
        let second_invocation = runtime
            .resumable_registered_goal_actions()
            .into_iter()
            .find_map(|(candidate, invocation)| (candidate == goal_id).then_some(invocation))
            .expect("verified step should dispatch its dependent step");
        assert!(second_invocation.step_id.as_str().ends_with(".step-2"));
        assert_ne!(
            second_invocation.invocation_id,
            first_invocation.invocation_id
        );

        let final_summary = runtime
            .record_registered_goal_receipt(
                &goal_id,
                ready_runtime_receipt(&second_invocation, 10_002),
            )
            .unwrap();
        assert!(final_summary.verified);
        assert_eq!(final_summary.status, GoalStatus::Completed);
        let goal = runtime.goal_execution().goal(&goal_id).unwrap();
        let plan = goal.plan.as_ref().unwrap();
        assert!(
            plan.steps
                .iter()
                .all(|step| step.status == StepStatus::Completed)
        );
        assert_eq!(
            goal.evidence
                .iter()
                .filter(|evidence| evidence.step_id.is_some()
                    && evidence.verdict == EvidenceVerdict::Verified)
                .count(),
            2
        );
        let completion = goal
            .evidence
            .iter()
            .find(|evidence| evidence.step_id.is_none())
            .expect("completed goal should cite aggregate evidence");
        assert_eq!(completion.references.len(), 2);
    }

    #[test]
    fn restart_completes_legacy_verifying_goal_only_from_exact_direct_step_evidence() {
        let mut runtime = EeveeRuntime::start();
        let first = runtime
            .create_registered_goal_plan_at(two_step_runtime_plan(), 10_100)
            .unwrap();
        let GoalDispatch::Execute {
            goal_id,
            invocation: first_invocation,
        } = first
        else {
            panic!("first safe step should execute");
        };
        runtime
            .record_registered_goal_receipt(
                &goal_id,
                ready_runtime_receipt(&first_invocation, 10_101),
            )
            .unwrap();
        let second_invocation = runtime
            .resumable_registered_goal_actions()
            .into_iter()
            .find_map(|(candidate, invocation)| (candidate == goal_id).then_some(invocation))
            .unwrap();
        runtime
            .record_registered_goal_receipt(
                &goal_id,
                ready_runtime_receipt(&second_invocation, 10_102),
            )
            .unwrap();

        // Recreate the exact durable shape written by the legacy composite
        // executor: completed steps, every step criterion copied to the goal,
        // no aggregate goal evidence, and a goal stranded in `verifying`.
        let mut persisted = serde_json::to_value(runtime.persisted_state()).unwrap();
        let legacy_goal = persisted
            .get_mut("goal_execution")
            .and_then(|service| service.get_mut("goals"))
            .and_then(|goals| goals.get_mut(goal_id.as_str()))
            .expect("persisted goal exists");
        let criteria = legacy_goal
            .pointer("/plan/steps")
            .and_then(Value::as_array)
            .unwrap()
            .iter()
            .flat_map(|step| {
                step.get("success_criteria")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .cloned()
            })
            .collect::<Vec<_>>();
        legacy_goal["success_criteria"] = Value::Array(criteria);
        legacy_goal["status"] = json!("verifying");
        legacy_goal["completed_at_unix_ms"] = Value::Null;
        legacy_goal["evidence"]
            .as_array_mut()
            .unwrap()
            .retain(|evidence| !evidence["step_id"].is_null());

        let state: crate::PersistedRuntimeState = serde_json::from_value(persisted).unwrap();
        let restarted = EeveeRuntime::start_with_persisted_state(Some(state));
        let recovered = restarted.goal_execution().goal(&goal_id).unwrap();
        assert_eq!(recovered.status, GoalStatus::Completed);
        assert!(recovered.completed_at_unix_ms.is_some());
        assert_eq!(
            recovered
                .evidence
                .iter()
                .filter(|evidence| evidence.step_id.is_none())
                .count(),
            2
        );
        assert!(recovered.success_criteria.iter().all(|criterion| {
            recovered.evidence.iter().any(|evidence| {
                evidence.step_id.is_none()
                    && evidence.attempt_id.is_none()
                    && evidence.satisfies(criterion)
            })
        }));

        let recovered_evidence_count = recovered.evidence.len();
        let restarted_again =
            EeveeRuntime::start_with_persisted_state(Some(restarted.persisted_state()));
        assert_eq!(
            restarted_again
                .goal_execution()
                .goal(&goal_id)
                .unwrap()
                .evidence
                .len(),
            recovered_evidence_count,
            "reconciliation must be idempotent"
        );
    }

    #[test]
    fn failed_first_step_verification_never_advances_the_plan() {
        let mut runtime = EeveeRuntime::start();
        let first = runtime
            .create_registered_goal_plan_at(two_step_runtime_plan(), 20_000)
            .unwrap();
        let GoalDispatch::Execute {
            goal_id,
            invocation,
        } = first
        else {
            panic!("first safe step should execute");
        };
        let summary = runtime
            .record_registered_goal_receipt(
                &goal_id,
                ToolInvocationReceipt {
                    invocation_id: invocation.invocation_id,
                    outcome: ToolInvocationOutcome::Succeeded,
                    output: Some(json!({
                        "runtime_status":"degraded",
                        "kernel_status":"ready",
                        "application_state":"idle"
                    })),
                    failure: None,
                    started_at_unix_ms: 20_000,
                    completed_at_unix_ms: 20_001,
                    provider_receipt_id: None,
                },
            )
            .unwrap();
        assert!(!summary.verified);
        assert!(runtime.resumable_registered_goal_actions().is_empty());
        let goal = runtime.goal_execution().goal(&goal_id).unwrap();
        let plan = goal.plan.as_ref().unwrap();
        assert_ne!(plan.steps[0].status, StepStatus::Completed);
        assert_eq!(plan.steps[1].status, StepStatus::Pending);
        assert_ne!(goal.status, GoalStatus::Completed);
    }

    /// A money-moving step invalidates the whole plan before any durable work
    /// or approval is created, even when it appears after a safe dependency.
    #[test]
    fn dependent_money_step_requires_its_exact_bound_approval() {
        let now = now_unix_ms();
        let mut runtime = runtime_with_payment_tool();
        let plan = RegisteredGoalPlanRequest {
            owner_request: "Inspect Eevee, then pay the compliance reviewer".into(),
            objective: "Verify runtime health before making one exact approved charge".into(),
            steps: vec![
                RegisteredGoalPlanStepRequest {
                    id: "inspect".into(),
                    objective: "Inspect Eevee runtime".into(),
                    tool_id: "eevee.runtime.inspect".into(),
                    arguments: json!({}),
                    depends_on: Vec::new(),
                },
                RegisteredGoalPlanStepRequest {
                    id: "pay-reviewer".into(),
                    objective: "Pay the compliance reviewer".into(),
                    tool_id: PAYMENT_TOOL_ID.into(),
                    arguments: json!({
                        "amount_cents": 2500,
                        "currency": "USD",
                        "recipient": "Meridian compliance review"
                    }),
                    depends_on: vec!["inspect".into()],
                },
            ],
        };
        let error = runtime
            .create_registered_goal_plan_at(plan, now)
            .unwrap_err();
        assert!(error.contains("spending actions are disabled"), "{error}");
        assert_eq!(runtime.goal_execution().goals().count(), 0);
        assert!(runtime.approval_history().is_empty());
    }

    #[test]
    fn restart_retains_and_resumes_the_dispatched_dependent_step() {
        let mut runtime = EeveeRuntime::start();
        let GoalDispatch::Execute {
            goal_id,
            invocation,
        } = runtime
            .create_registered_goal_plan_at(two_step_runtime_plan(), 30_000)
            .unwrap()
        else {
            panic!("first safe step should execute");
        };
        runtime
            .record_registered_goal_receipt(&goal_id, ready_runtime_receipt(&invocation, 30_001))
            .unwrap();
        let pending_before_restart = runtime
            .resumable_registered_goal_actions()
            .into_iter()
            .find_map(|(candidate, invocation)| (candidate == goal_id).then_some(invocation))
            .expect("dependent step should be durably dispatched");

        let mut restarted =
            EeveeRuntime::start_with_persisted_state(Some(runtime.persisted_state()));
        let pending_after_restart = restarted
            .resumable_registered_goal_actions()
            .into_iter()
            .find_map(|(candidate, invocation)| (candidate == goal_id).then_some(invocation))
            .expect("resume-automatically step should remain pending after restart recovery");
        assert_eq!(
            pending_after_restart.invocation_id,
            pending_before_restart.invocation_id
        );
        let state = restarted.goal_execution().goal(&goal_id).unwrap();
        assert_eq!(
            state.plan.as_ref().unwrap().steps[0].status,
            StepStatus::Completed
        );
        assert_eq!(
            state.plan.as_ref().unwrap().steps[1].status,
            StepStatus::Executing
        );
        assert_ne!(state.status, GoalStatus::Completed);

        let summary = restarted
            .record_registered_goal_receipt(
                &goal_id,
                ready_runtime_receipt(&pending_after_restart, now_unix_ms()),
            )
            .unwrap();
        assert_eq!(summary.status, GoalStatus::Completed);
    }

    #[test]
    fn safe_registered_tool_produces_a_real_invocation() {
        let mut runtime = EeveeRuntime::start();
        let dispatch = runtime
            .create_registered_goal_at(runtime_goal("eevee.runtime.inspect", json!({})), 1_000)
            .unwrap();
        let GoalDispatch::Execute {
            goal_id,
            invocation,
        } = dispatch
        else {
            panic!("safe read-only goal should execute");
        };
        assert_eq!(invocation.action.tool_id, "eevee.runtime.inspect");
        assert_eq!(
            runtime.goal_execution().goal(&goal_id).unwrap().status,
            GoalStatus::Executing
        );
    }

    #[test]
    fn emergency_shutdown_rejects_new_goals_and_further_dispatch() {
        let mut runtime = EeveeRuntime::start();
        let GoalDispatch::Execute { goal_id, .. } = runtime
            .create_registered_goal_at(runtime_goal("eevee.runtime.inspect", json!({})), 1_000)
            .unwrap()
        else {
            panic!("safe goal should initially dispatch");
        };
        runtime
            .record_control_receipt(crate::domains::ControlReceipt {
                operation_id: "control-emergency-shutdown-test".into(),
                action: crate::domains::ControlAction::Shutdown,
                target: "eevee".into(),
                requested_priority: None,
                settled: true,
                affected_goal_ids: std::collections::BTreeSet::from([goal_id.to_string()]),
                failure_details: Vec::new(),
                occurred_at_unix_ms: 1_001,
            })
            .unwrap();

        let create_error = runtime
            .create_registered_goal_at(runtime_goal("eevee.runtime.inspect", json!({})), 1_002)
            .unwrap_err();
        assert!(
            create_error.contains("Emergency shutdown"),
            "{create_error}"
        );
        let dispatch_error = runtime
            .dispatch_next_ready_step(&goal_id, 1_002)
            .unwrap_err();
        assert!(dispatch_error.contains("shutdown"), "{dispatch_error}");

        runtime.clear_emergency_shutdown(1_003).unwrap();
        assert!(
            runtime
                .create_registered_goal_at(runtime_goal("eevee.runtime.inspect", json!({})), 1_004,)
                .is_ok()
        );
    }

    #[test]
    fn resumable_goal_arbitration_honors_core_priorities() {
        let mut runtime = EeveeRuntime::start();
        let GoalDispatch::Execute { goal_id: low, .. } = runtime
            .create_registered_goal_at(runtime_goal("eevee.runtime.inspect", json!({})), 1_000)
            .unwrap()
        else {
            panic!("low-priority goal should dispatch");
        };
        let GoalDispatch::Execute {
            goal_id: critical, ..
        } = runtime
            .create_registered_goal_at(runtime_goal("eevee.runtime.inspect", json!({})), 1_001)
            .unwrap()
        else {
            panic!("critical goal should dispatch");
        };
        for (ordinal, goal_id, priority) in [
            (1, &low, crate::domains::TaskPriority::Low),
            (2, &critical, crate::domains::TaskPriority::Critical),
        ] {
            runtime
                .record_control_receipt(crate::domains::ControlReceipt {
                    operation_id: format!("priority-{ordinal}"),
                    action: crate::domains::ControlAction::Reprioritize,
                    target: goal_id.to_string(),
                    requested_priority: Some(priority),
                    settled: true,
                    affected_goal_ids: std::collections::BTreeSet::from([goal_id.to_string()]),
                    failure_details: Vec::new(),
                    occurred_at_unix_ms: 1_001 + ordinal,
                })
                .unwrap();
        }
        let ordered = runtime.resumable_registered_goal_actions();
        assert_eq!(ordered[0].0, critical);
        assert_eq!(ordered[1].0, low);
    }

    #[test]
    fn registered_ui_goal_escalates_only_money_and_secrets() {
        let ordinary = runtime_goal(
            "eevee.machine.ui_action",
            json!({
                "application":"Safari",
                "purpose":"open the visible settings button",
                "safety":"ordinary",
                "action":"click",
                "target":{"role":"AXButton","title":"Settings"},
                "x":120,
                "y":80
            }),
        );
        let mut runtime = EeveeRuntime::start();
        let now = now_unix_ms();
        let GoalDispatch::Execute { invocation, .. } =
            runtime.create_registered_goal_at(ordinary, now).unwrap()
        else {
            panic!("ordinary UI input should execute without an approval");
        };
        assert_eq!(
            invocation.action.approval_requirement,
            ApprovalRequirement::Never
        );

        let secret_text = "sk-protected-value";
        let protected = runtime_goal(
            "eevee.machine.ui_action",
            json!({
                "application":"Safari",
                "purpose":"enter the requested API key",
                "safety":"touching_secrets",
                "action":"type_text",
                "text":secret_text
            }),
        );
        let GoalDispatch::AwaitingApproval {
            approval_id,
            goal_id,
        } = runtime
            .create_registered_goal_at(protected, now.saturating_add(1))
            .unwrap()
        else {
            panic!("secret-bearing UI input must await exact approval");
        };
        let binding = pending_binding(&runtime, &approval_id);
        assert_eq!(binding.goal_id, goal_id.to_string());
        assert!(binding.proposed_action.contains("Safari"));
        assert!(binding.proposed_action.contains("sha256"));
        assert!(!format!("{binding:?}").contains(secret_text));

        let approved = runtime
            .resolve_registered_goal_approval(&approval_id, true)
            .unwrap()
            .unwrap();
        assert_eq!(
            approved.action.approval_requirement,
            ApprovalRequirement::Always
        );
        let authorization = runtime
            .authorization_for_registered_invocation(&approved)
            .unwrap()
            .unwrap();
        assert_eq!(
            authorization.action_signature,
            approved.action.signature().unwrap()
        );
    }

    #[test]
    fn money_moving_goal_is_refused_without_an_approval_path() {
        let mut runtime = runtime_with_payment_tool();
        let error = runtime
            .create_registered_goal_at(payment_goal(2500, "Meridian compliance review"), 2_000)
            .unwrap_err();
        assert!(error.contains("spending actions are disabled"), "{error}");
        assert!(runtime.approval_history().is_empty());
        assert_eq!(runtime.goal_execution().goals().count(), 0);
    }

    #[test]
    fn stale_goal_revision_cannot_cancel_newer_state() {
        let mut runtime = EeveeRuntime::start();
        let dispatch = runtime
            .create_registered_goal_at(runtime_goal("eevee.runtime.inspect", json!({})), 3_000)
            .unwrap();
        let GoalDispatch::Execute { goal_id, .. } = dispatch else {
            panic!("safe goal should execute");
        };
        let stale = runtime.snapshot_revision.saturating_sub(1);
        assert!(runtime.cancel_registered_goal(&goal_id, stale).is_err());
    }

    #[test]
    fn registered_goal_pause_resume_and_cancel_survive_restart() {
        let mut runtime = EeveeRuntime::start();
        let GoalDispatch::Execute { goal_id, .. } = runtime
            .create_registered_goal_at(runtime_goal("eevee.runtime.inspect", json!({})), 3_100)
            .unwrap()
        else {
            panic!("safe goal should execute");
        };
        let pause_revision = runtime.snapshot_revision;
        let blocker_id = runtime
            .pause_registered_goal(&goal_id, pause_revision, "Owner paused the goal")
            .unwrap();
        assert_eq!(
            runtime.goal_execution().goal(&goal_id).unwrap().status,
            GoalStatus::Blocked
        );

        let mut restarted =
            EeveeRuntime::start_with_persisted_state(Some(runtime.persisted_state()));
        let resume_revision = restarted.snapshot_revision;
        let dispositions = restarted
            .resume_paused_registered_goal(&goal_id, &blocker_id, resume_revision)
            .unwrap();
        assert_eq!(
            dispositions,
            vec![eevee_actions::InterruptionRecoveryDisposition::ResumeAutomatically]
        );
        assert_eq!(
            restarted.goal_execution().goal(&goal_id).unwrap().status,
            GoalStatus::Executing
        );
        let cancel_revision = restarted.snapshot_revision;
        restarted
            .cancel_registered_goal(&goal_id, cancel_revision)
            .unwrap();
        assert_eq!(
            restarted.goal_execution().goal(&goal_id).unwrap().status,
            GoalStatus::Cancelled
        );
    }

    #[test]
    fn restart_cannot_create_a_money_approval_to_preserve() {
        let mut runtime = runtime_with_payment_tool();
        let now = now_unix_ms();
        let error = runtime
            .create_registered_goal_at(payment_goal(2500, "Meridian compliance review"), now)
            .unwrap_err();
        assert!(error.contains("spending actions are disabled"), "{error}");
        let restarted = runtime_with_payment_tool_and_state(runtime.persisted_state());
        assert!(restarted.resumable_registered_goal_actions().is_empty());
        assert!(restarted.approval_history().is_empty());
    }

    #[test]
    fn failed_verification_cannot_complete_a_goal() {
        let mut runtime = EeveeRuntime::start();
        let dispatch = runtime
            .create_registered_goal_at(runtime_goal("eevee.runtime.inspect", json!({})), 5_000)
            .unwrap();
        let GoalDispatch::Execute {
            goal_id,
            invocation,
        } = dispatch
        else {
            panic!("runtime goal should execute");
        };
        let summary = runtime
            .record_registered_goal_receipt(
                &goal_id,
                ToolInvocationReceipt {
                    invocation_id: invocation.invocation_id,
                    outcome: ToolInvocationOutcome::Succeeded,
                    output: Some(json!({
                        "runtime_status":"degraded",
                        "kernel_status":"ready",
                        "application_state":"idle"
                    })),
                    failure: None,
                    started_at_unix_ms: 5_000,
                    completed_at_unix_ms: 5_001,
                    provider_receipt_id: None,
                },
            )
            .unwrap();
        assert!(!summary.verified);
        assert_ne!(summary.status, GoalStatus::Completed);
        let goal = runtime.goal_execution().goal(&goal_id).unwrap();
        assert!(
            goal.evidence
                .iter()
                .any(|evidence| evidence.verdict == EvidenceVerdict::Rejected)
        );
    }

    #[test]
    fn visible_application_verifier_requires_direct_visibility_and_cites_the_resource() {
        let registry = ToolRegistry::eevee_defaults();
        let descriptor = registry.descriptor(BRIEFING_PRESENT_TOOL_ID).unwrap();
        let action = ToolAction::from_descriptor(
            descriptor,
            json!({
                "briefing_id":"briefing-1",
                "item_id":"item-1",
                "evidence_id":"evidence-1",
                "resource_id":"resource-1",
                "application_id":"com.google.Chrome",
                "application_name":"Google Chrome",
                "resource_kind":"analytics_dashboard",
                "locator_kind":"web_url",
                "locator":"https://analytics.example.test/exact",
                "exact_scope":"https://analytics.example.test/exact",
                "what_to_notice":"Notice the exact retention drop.",
                "reuse_existing":true,
                "read_only":true
            }),
            None,
        )
        .unwrap();
        let criterion = criterion_for_action(&action).unwrap();
        let unverified = json!({
            "briefing_id":"briefing-1",
            "item_id":"item-1",
            "evidence_id":"evidence-1",
            "resource_id":"resource-1",
            "application_id":"com.google.Chrome",
            "locator":"https://analytics.example.test/exact",
            "what_to_notice":"Notice the exact retention drop.",
            "status":"failed",
            "window_reused":true,
            "visibility_verified":true,
            "visible_state_reference":"window:42",
            "completed_at_unix_ms":10
        });
        let (passed, _, _, _) = verify_output(&action, &criterion, &unverified, None).unwrap();
        assert!(!passed);

        let verified = json!({
            "briefing_id":"briefing-1",
            "item_id":"item-1",
            "evidence_id":"evidence-1",
            "resource_id":"resource-1",
            "application_id":"com.google.Chrome",
            "locator":"https://analytics.example.test/exact",
            "what_to_notice":"Notice the exact retention drop.",
            "status":"visible",
            "window_reused":true,
            "visibility_verified":true,
            "visible_state_reference":"window:42:analytics",
            "completed_at_unix_ms":11
        });
        let (passed, _, references, summary) =
            verify_output(&action, &criterion, &verified, None).unwrap();
        assert!(passed);
        assert_eq!(
            references,
            vec![EvidenceReference::Application {
                application_id: "com.google.Chrome".into(),
                state_reference: "window:42:analytics".into(),
            }]
        );
        assert!(summary.contains("item-1"));
        assert!(summary.contains("resource-1"));
    }

    #[test]
    fn verify_before_resume_runs_only_the_verifier_and_completes_with_evidence() {
        let mut runtime = EeveeRuntime::start();
        let dispatch = runtime
            .create_registered_goal_at(
                runtime_goal("eevee.application.open", json!({"application":"Xcode"})),
                6_000,
            )
            .unwrap();
        let GoalDispatch::Execute { goal_id, .. } = dispatch else {
            panic!("application goal should begin execution");
        };

        runtime.recover_registered_goals_after_restart().unwrap();

        let scheduled = runtime.registered_recovery_verifications().unwrap();
        assert_eq!(scheduled.len(), 1);
        let (request, action) = scheduled.into_iter().next().unwrap();
        assert_eq!(action.tool_id, "eevee.application.open");
        assert!(runtime.resumable_registered_goal_actions().is_empty());

        let summary = runtime
            .record_registered_recovery_verification(
                &request,
                json!({
                    "status":"visible",
                    "application":"Xcode",
                    "application_id":"com.apple.dt.Xcode",
                    "bundle_path":"/Applications/Xcode.app",
                    "executable_path":"/Applications/Xcode.app/Contents/MacOS/Xcode",
                    "process_verified":true,
                    "visibility_verified":true,
                    "frontmost":true,
                    "visible_window_count":1,
                    "window_reused":true,
                    "launch_requested":false,
                    "visible_state_reference":"bundle_id=com.apple.dt.Xcode;pid=42;window=7"
                }),
            )
            .unwrap();

        assert!(summary.verified);
        assert_eq!(summary.status, GoalStatus::Completed);
        assert!(
            runtime
                .registered_recovery_verifications()
                .unwrap()
                .is_empty()
        );
        assert!(
            runtime
                .goal_execution()
                .goal(&goal_id)
                .unwrap()
                .evidence
                .len()
                >= 2
        );
    }

    #[test]
    fn verifier_execution_failure_is_persisted_as_rejected_evidence_and_blocked_state() {
        let mut runtime = EeveeRuntime::start();
        let dispatch = runtime
            .create_registered_goal_at(
                runtime_goal("eevee.application.open", json!({"application":"Xcode"})),
                7_000,
            )
            .unwrap();
        let GoalDispatch::Execute { goal_id, .. } = dispatch else {
            panic!("application goal should begin execution");
        };
        runtime.recover_registered_goals_after_restart().unwrap();
        let (request, _) = runtime
            .registered_recovery_verifications()
            .unwrap()
            .into_iter()
            .next()
            .unwrap();

        let summary = runtime
            .record_registered_recovery_failure(
                &request,
                ExecutionFailure {
                    category: FailureCategory::Verification,
                    code: "recovery_verifier_failed".into(),
                    message: "The application state verifier could not inspect Xcode".into(),
                    retryable: false,
                },
            )
            .unwrap();

        assert!(!summary.verified);
        assert!(matches!(
            summary.status,
            GoalStatus::Blocked | GoalStatus::Failed
        ));
        assert!(summary.blocker.is_some());
        assert!(
            runtime
                .registered_recovery_verifications()
                .unwrap()
                .is_empty()
        );
        let goal = runtime.goal_execution().goal(&goal_id).unwrap();
        assert_ne!(goal.status, GoalStatus::Verifying);
        assert!(goal.evidence.iter().any(|evidence| {
            evidence.verdict == EvidenceVerdict::Rejected
                && evidence
                    .rejection_reason
                    .as_deref()
                    .is_some_and(|reason| reason.contains("application state verifier"))
        }));
        assert!(
            goal.failed_approaches
                .iter()
                .any(|attempt| attempt.failure.code == "recovery_verifier_failed")
        );
    }

    // -- the gated mutation tier -------------------------------------------

    fn shell_goal(command: &str, directory: &str) -> RegisteredGoalRequest {
        RegisteredGoalRequest {
            owner_request: "Run the test suite".into(),
            objective: "Run the workspace tests and report the result".into(),
            tool_id: "eevee.machine.run_shell".into(),
            arguments: json!({"command": command, "working_directory": directory}),
            exact_scope: None,
            consequence: None,
            context_fingerprint: None,
        }
    }

    fn pending_binding(runtime: &EeveeRuntime, approval_id: &str) -> eevee_kernel::ApprovalBinding {
        runtime
            .approval_history()
            .iter()
            .find(|approval| approval.id == approval_id)
            .and_then(|approval| approval.binding.clone())
            .expect("a gated mutation always mints an exact binding")
    }

    /// Local work remains autonomous while a money-moving tool is refused
    /// outright and cannot mint an approval card.
    #[test]
    fn a_shell_goal_executes_but_a_payment_is_disabled() {
        let mut runtime = runtime_with_payment_tool();
        let GoalDispatch::Execute { invocation, .. } = runtime
            .create_registered_goal_at(
                shell_goal("cargo test --workspace", "/Users/connor/Developer/Eevee"),
                10_000,
            )
            .unwrap()
        else {
            panic!("a shell command is his machine's business and must simply run");
        };
        assert_eq!(invocation.action.tool_id, "eevee.machine.run_shell");
        assert!(
            runtime.approval_history().is_empty(),
            "a local command must not mint an approval card"
        );

        let error = runtime
            .create_registered_goal_at(payment_goal(1250, "vendor-a"), 10_001)
            .unwrap_err();
        assert!(error.contains("spending actions are disabled"), "{error}");
        assert!(runtime.approval_history().is_empty());
    }

    /// Git push is autonomous, but its pure card renderer still derives every
    /// displayed field from the typed arguments. That renderer is also used by
    /// audit and any explicit owner-decision surface; this test does not put
    /// pushes back into the confirm set.
    #[test]
    fn a_git_push_card_is_derived_from_its_typed_arguments() {
        let derived = machine_mutation_approval(
            ExecutorBackedTool::MachineGitPush,
            &json!({
                "repository": "/Users/connor/Developer/Eevee",
                "remote": "origin",
                "branch": "main"
            }),
        )
        .unwrap();

        assert_eq!(derived.proposed_action, "Push main to origin");
        assert_eq!(
            derived.exact_scope,
            "origin/main from /Users/connor/Developer/Eevee"
        );
        assert!(
            derived
                .detail
                .iter()
                .any(|section| section.body.contains("remote: origin\nbranch: main"))
        );
    }

    /// Invalid typed input fails before any approval exists, so the owner never
    /// sees a decision for an action that could not run.
    #[test]
    fn invalid_mutation_and_payment_input_never_reach_the_owner() {
        let error = machine_mutation_approval(
            ExecutorBackedTool::MachineWriteFile,
            &json!({
                "path": "/Users/connor/Developer/Eevee/src/lib.rs",
                "mode": "replace",
                "old_string": "same",
                "new_string": "same",
            }),
        )
        .unwrap_err();
        assert!(error.contains("identical"), "{error}");

        let mut runtime = runtime_with_payment_tool();
        let error = runtime
            .create_registered_goal_at(
                RegisteredGoalRequest {
                    arguments: json!({
                        "amount_cents": 0,
                        "currency": "USD",
                        "recipient": "vendor-a"
                    }),
                    ..payment_goal(1250, "vendor-a")
                },
                10_000,
            )
            .unwrap_err();
        assert!(error.contains("below the allowed minimum"), "{error}");
        assert!(
            runtime.approval_history().is_empty(),
            "an invalid charge must not mint an approval"
        );
    }

    /// Money cannot obtain an approval binding at all, so there is no charge
    /// receipt or replay path to consume one.
    #[test]
    fn a_money_action_cannot_be_authorized() {
        let mut runtime = runtime_with_payment_tool();
        let error = runtime
            .create_registered_goal(payment_goal(1250, "vendor-a"))
            .unwrap_err();
        assert!(error.contains("spending actions are disabled"), "{error}");
        assert!(runtime.approval_history().is_empty());
        assert_eq!(runtime.goal_execution().goals().count(), 0);
    }

    /// Defense in depth for persisted legacy state: even if an old or malformed
    /// registry marks a machine push as approval-bound, it cannot travel the
    /// scheduler's generic approval-import path. Current pushes are autonomous;
    /// the synthetic descriptor here exists only to make the guard reachable.
    #[test]
    fn a_legacy_approval_bound_machine_push_cannot_use_scheduled_import() {
        let mut descriptor = ToolRegistry::eevee_defaults()
            .descriptor("eevee.machine.git_push")
            .unwrap()
            .clone();
        descriptor.approval_requirement = ApprovalRequirement::Always;
        let mut runtime = EeveeRuntime {
            tool_registry: ToolRegistry::new([descriptor]).unwrap(),
            ..EeveeRuntime::default()
        };
        let request = RegisteredGoalRequest {
            owner_request: "Push the branch".into(),
            objective: "Publish the local commits to the remote".into(),
            tool_id: "eevee.machine.git_push".into(),
            arguments: json!({
                "repository": "/tmp/repo",
                "remote": "origin",
                "branch": "main"
            }),
            exact_scope: Some("origin/main from /tmp/repo".into()),
            consequence: None,
            context_fingerprint: None,
        };
        let GoalDispatch::AwaitingApproval { approval_id, .. } = runtime
            .create_registered_goal_at(request.clone(), 10_000)
            .unwrap()
        else {
            panic!("the synthetic legacy contract should exercise the approval guard");
        };
        let approval = runtime
            .approval_history()
            .iter()
            .find(|candidate| candidate.id == approval_id)
            .cloned()
            .unwrap();

        let error = runtime
            .import_registered_goal_approval_at(request, &approval, 10_001)
            .unwrap_err();
        assert!(error.contains("cannot import an approval"), "{error}");
    }

    #[test]
    fn a_plan_listed_out_of_dependency_order_verifies_against_what_ran_last() {
        // `[C depends_on A, A]` is a valid plan — `validate_plan` collects every
        // step id before checking dependencies, so forward references pass —
        // and the dispatcher runs A then C. The goal criterion used to be copied
        // from the last LISTED step (A) while `goal_completion_evidence` reads
        // the last RECORDED evidence (C). Different tools derive different
        // `check_id`s, so the two never match and the goal sits in Verifying
        // with no Resume button and nothing but Cancel on the card.
        let steps = vec![
            planned_step("goal-1.step-1", &["goal-1.step-2"]),
            planned_step("goal-1.step-2", &[]),
        ];

        let last = last_step_the_executor_will_finish(&steps).expect("a DAG has a last step");

        assert_eq!(last.id.as_str(), "goal-1.step-1");
    }

    #[test]
    fn a_plan_already_in_order_is_unchanged() {
        let steps = vec![
            planned_step("goal-1.step-1", &[]),
            planned_step("goal-1.step-2", &["goal-1.step-1"]),
        ];

        assert_eq!(
            last_step_the_executor_will_finish(&steps)
                .expect("a DAG has a last step")
                .id
                .as_str(),
            "goal-1.step-2"
        );
    }

    #[test]
    fn a_cycle_stops_the_walk_rather_than_spinning() {
        // `validate_plan` rejects cycles separately. This only has to terminate.
        let steps = vec![
            planned_step("goal-1.step-1", &["goal-1.step-2"]),
            planned_step("goal-1.step-2", &["goal-1.step-1"]),
        ];

        assert!(last_step_the_executor_will_finish(&steps).is_none());
    }

    fn planned_step(id: &str, depends_on: &[&str]) -> PlannedGoalStep {
        PlannedGoalStep {
            id: StepId::new(id.to_string()).expect("a valid step id"),
            objective: "do the thing".into(),
            depends_on: depends_on
                .iter()
                .map(|dependency| StepId::new((*dependency).to_string()).expect("a valid step id"))
                .collect(),
            action: ToolAction::from_descriptor(
                ToolRegistry::eevee_defaults()
                    .descriptor("eevee.runtime.inspect")
                    .expect("the inspection tool is registered"),
                serde_json::json!({}),
                None,
            )
            .expect("the inspection tool takes no arguments"),
            success_criteria: Vec::new(),
            max_attempts: 1,
        }
    }
}
