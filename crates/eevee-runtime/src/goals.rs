use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::fmt::{Display, Formatter};

use eevee_actions::{
    ApprovalDecision, ApprovalRequirement, AttemptId, AttemptStatus, BlockerCategory, BlockerId,
    BlockerRecord, EvidenceRecord, EvidenceSource, EvidenceVerdict, ExecutionAttempt,
    ExecutionFailure, FailedApproach, FailureCategory, GOAL_EXECUTION_SCHEMA_VERSION,
    GoalDefinition, GoalExecutionState, GoalId, GoalPlan, GoalStatus, GoalStep, InterruptionPolicy,
    InterruptionRecoveryDisposition, InvocationId, MaterialChange, MaterialChangeKind,
    PlannedGoalStep, RetryPreparation, StepApproval, StepId, StepStatus, SuccessCriterion,
    ToolAction, ToolInvocation, ToolInvocationOutcome, ToolInvocationReceipt,
    ToolVerificationMethod,
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum GoalExecutionError {
    GoalNotFound(GoalId),
    StepNotFound(StepId),
    AttemptNotFound(AttemptId),
    InvocationNotFound(InvocationId),
    BlockerNotFound(BlockerId),
    DuplicateIdentifier(String),
    InvalidDefinition(String),
    InvalidPlan(String),
    InvalidTransition(String),
    AttemptsExhausted { goal_id: GoalId, step_id: StepId },
    MaterialChangeRequired(String),
    ApprovalRequired(StepId),
    EvidenceMissing(Vec<String>),
    EvidenceRejected(String),
}

impl Display for GoalExecutionError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::GoalNotFound(id) => write!(formatter, "Goal '{id}' was not found"),
            Self::StepNotFound(id) => write!(formatter, "Step '{id}' was not found"),
            Self::AttemptNotFound(id) => write!(formatter, "Attempt '{id}' was not found"),
            Self::InvocationNotFound(id) => {
                write!(formatter, "Invocation '{id}' was not found")
            }
            Self::BlockerNotFound(id) => write!(formatter, "Blocker '{id}' was not found"),
            Self::DuplicateIdentifier(id) => write!(formatter, "Identifier '{id}' already exists"),
            Self::InvalidDefinition(message)
            | Self::InvalidPlan(message)
            | Self::InvalidTransition(message)
            | Self::MaterialChangeRequired(message)
            | Self::EvidenceRejected(message) => formatter.write_str(message),
            Self::AttemptsExhausted { goal_id, step_id } => {
                write!(
                    formatter,
                    "Attempt limit reached for goal '{goal_id}', step '{step_id}'"
                )
            }
            Self::ApprovalRequired(step_id) => {
                write!(formatter, "Step '{step_id}' requires current approval")
            }
            Self::EvidenceMissing(criteria) => {
                write!(
                    formatter,
                    "Verified evidence is missing for: {}",
                    criteria.join(", ")
                )
            }
        }
    }
}

impl Error for GoalExecutionError {}

pub struct GoalRetryRequest {
    pub replacement_action: ToolAction,
    pub context_fingerprint: String,
    pub change_kind: MaterialChangeKind,
    pub change_description: String,
    pub now_unix_ms: u64,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct GoalApprovalSummary {
    pub step_id: StepId,
    pub approval_id: String,
    pub decision: ApprovalDecision,
    pub expires_at_unix_ms: Option<u64>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct GoalExecutionSummary {
    pub goal_id: GoalId,
    pub owner_request: String,
    pub objective: String,
    pub status: GoalStatus,
    pub current_steps: Vec<StepId>,
    pub completed_steps: Vec<StepId>,
    pub approvals: Vec<GoalApprovalSummary>,
    pub active_blocker_ids: Vec<BlockerId>,
    pub attempts: u16,
    pub max_attempts: u16,
    pub verified_evidence_count: usize,
}

/// Durable verifier work derived from an interrupted step without re-running
/// the original side effect.
///
/// The request is intentionally reconstructed from persisted goal state. A
/// process restart therefore cannot lose verify-before-resume work, and an
/// executor cannot mistake it for permission to invoke the tool again.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct RecoveryVerificationRequest {
    pub goal_id: GoalId,
    pub step_id: StepId,
    pub attempt_id: AttemptId,
    pub invocation_id: InvocationId,
    pub verification: ToolVerificationMethod,
    pub success_criteria: Vec<SuccessCriterion>,
}

impl From<&GoalExecutionState> for GoalExecutionSummary {
    fn from(state: &GoalExecutionState) -> Self {
        let steps = state
            .plan
            .as_ref()
            .map_or(&[][..], |plan| plan.steps.as_slice());
        Self {
            goal_id: state.id.clone(),
            owner_request: state.owner_request.clone(),
            objective: state.objective.clone(),
            status: state.status,
            current_steps: steps
                .iter()
                .filter(|step| !matches!(step.status, StepStatus::Pending | StepStatus::Completed))
                .map(|step| step.id.clone())
                .collect(),
            completed_steps: steps
                .iter()
                .filter(|step| step.status == StepStatus::Completed)
                .map(|step| step.id.clone())
                .collect(),
            approvals: steps
                .iter()
                .filter_map(|step| {
                    step.approval.as_ref().map(|approval| GoalApprovalSummary {
                        step_id: step.id.clone(),
                        approval_id: approval.approval_id.clone(),
                        decision: approval.decision,
                        expires_at_unix_ms: approval.expires_at_unix_ms,
                    })
                })
                .collect(),
            active_blocker_ids: state
                .blockers
                .iter()
                .filter(|blocker| blocker.active)
                .map(|blocker| blocker.id.clone())
                .collect(),
            attempts: state.attempts,
            max_attempts: state.max_attempts,
            verified_evidence_count: state
                .evidence
                .iter()
                .filter(|evidence| evidence.verdict == EvidenceVerdict::Verified)
                .count(),
        }
    }
}

/// Provider-neutral, serializable goal state with no clock, storage, or executor dependency.
///
/// Every mutating method accepts caller-owned identifiers and timestamps so the same
/// transition can be durably replayed and audited.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct GoalExecutionService {
    #[serde(default)]
    goals: BTreeMap<GoalId, GoalExecutionState>,
}

impl GoalExecutionService {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn goals(&self) -> impl Iterator<Item = &GoalExecutionState> {
        self.goals.values()
    }

    pub fn goal(&self, goal_id: &GoalId) -> Result<&GoalExecutionState, GoalExecutionError> {
        self.goals
            .get(goal_id)
            .ok_or_else(|| GoalExecutionError::GoalNotFound(goal_id.clone()))
    }

    pub fn summary(&self, goal_id: &GoalId) -> Result<GoalExecutionSummary, GoalExecutionError> {
        self.goal(goal_id).map(GoalExecutionSummary::from)
    }

    pub fn pending_recovery_verifications(&self) -> Vec<RecoveryVerificationRequest> {
        self.goals
            .values()
            .flat_map(|goal| {
                goal.plan
                    .as_ref()
                    .into_iter()
                    .flat_map(|plan| plan.steps.iter())
                    .filter_map(move |step| {
                        if step.status != StepStatus::Verifying
                            || step.recovery_disposition
                                != Some(InterruptionRecoveryDisposition::VerifyBeforeResume)
                        {
                            return None;
                        }
                        let attempt_id = step.current_attempt_id.as_ref()?;
                        let attempt = goal.execution_attempts.iter().find(|attempt| {
                            &attempt.id == attempt_id && attempt.status == AttemptStatus::Verifying
                        })?;
                        Some(RecoveryVerificationRequest {
                            goal_id: goal.id.clone(),
                            step_id: step.id.clone(),
                            attempt_id: attempt.id.clone(),
                            invocation_id: attempt.invocation.invocation_id.clone(),
                            verification: step.action.verification.clone(),
                            success_criteria: step.success_criteria.clone(),
                        })
                    })
            })
            .collect()
    }

    pub fn create_goal(
        &mut self,
        definition: GoalDefinition,
        now_unix_ms: u64,
    ) -> Result<&GoalExecutionState, GoalExecutionError> {
        definition
            .validate()
            .map_err(GoalExecutionError::InvalidDefinition)?;
        if self.goals.contains_key(&definition.id) {
            return Err(GoalExecutionError::DuplicateIdentifier(
                definition.id.to_string(),
            ));
        }

        let goal_id = definition.id.clone();
        self.goals.insert(
            goal_id.clone(),
            GoalExecutionState {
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
                created_at_unix_ms: now_unix_ms,
                updated_at_unix_ms: now_unix_ms,
                completed_at_unix_ms: None,
                interruption_reason: None,
                paused_from_status: None,
                cancellation_reason: None,
            },
        );
        self.goal(&goal_id)
    }

    pub fn start_planning(
        &mut self,
        goal_id: &GoalId,
        now_unix_ms: u64,
    ) -> Result<&GoalExecutionState, GoalExecutionError> {
        let state = self.state_mut(goal_id)?;
        if state.status != GoalStatus::Queued {
            return Err(GoalExecutionError::InvalidTransition(format!(
                "Goal '{}' can only start planning while queued",
                state.id
            )));
        }
        state.status = GoalStatus::Planning;
        state.updated_at_unix_ms = now_unix_ms;
        Ok(state)
    }

    pub fn commit_plan(
        &mut self,
        goal_id: &GoalId,
        steps: Vec<PlannedGoalStep>,
        now_unix_ms: u64,
    ) -> Result<&GoalExecutionState, GoalExecutionError> {
        validate_plan(&steps)?;
        let state = self.state_mut(goal_id)?;
        if state.status != GoalStatus::Planning || state.plan.is_some() {
            return Err(GoalExecutionError::InvalidTransition(format!(
                "Goal '{}' can only commit its first plan while planning",
                state.id
            )));
        }

        let mut planned_steps: Vec<GoalStep> = steps.into_iter().map(GoalStep::from).collect();
        for step in &mut planned_steps {
            if step.depends_on.is_empty() {
                step.status = StepStatus::Ready;
            }
        }
        state.plan = Some(GoalPlan {
            revision: 1,
            committed_at_unix_ms: now_unix_ms,
            steps: planned_steps,
        });
        state.status = GoalStatus::Executing;
        state.updated_at_unix_ms = now_unix_ms;
        Ok(state)
    }

    /// Commits a plan that was produced after the durable goal entered its
    /// planning state.
    ///
    /// Unlike `commit_plan`, this transition may recover a goal that was
    /// blocked by a planning failure. The replacement plan, goal-level
    /// success criteria, and bounded attempt budget are validated before any
    /// state changes. Active planning blockers remain in the audit history but
    /// are resolved by the successful commit.
    pub fn commit_preplanned_goal(
        &mut self,
        goal_id: &GoalId,
        steps: Vec<PlannedGoalStep>,
        success_criteria: Vec<SuccessCriterion>,
        max_attempts: u16,
        now_unix_ms: u64,
    ) -> Result<&GoalExecutionState, GoalExecutionError> {
        validate_plan(&steps)?;
        validate_success_criteria(&success_criteria)?;
        let planned_attempt_budget = steps.iter().try_fold(0_u16, |budget, step| {
            budget.checked_add(step.max_attempts).ok_or_else(|| {
                GoalExecutionError::InvalidPlan(
                    "Plan attempt budget exceeds the durable limit".into(),
                )
            })
        })?;
        if max_attempts == 0 || max_attempts != planned_attempt_budget {
            return Err(GoalExecutionError::InvalidPlan(
                "Goal attempt budget must equal the sum of its planned step limits".into(),
            ));
        }

        let state = self.state_mut(goal_id)?;
        if state.plan.is_some() {
            return Err(GoalExecutionError::InvalidTransition(format!(
                "Goal '{}' already has a committed plan",
                state.id
            )));
        }
        let recoverable_planning_block = state.status == GoalStatus::Blocked
            && state.blockers.iter().any(is_active_planning_blocker)
            && state
                .blockers
                .iter()
                .filter(|blocker| blocker.active)
                .all(is_active_planning_blocker);
        if state.status != GoalStatus::Planning && !recoverable_planning_block {
            return Err(GoalExecutionError::InvalidTransition(format!(
                "Goal '{}' can only commit its first plan while planning or blocked by planning",
                state.id
            )));
        }

        let mut planned_steps: Vec<GoalStep> = steps.into_iter().map(GoalStep::from).collect();
        for step in &mut planned_steps {
            if step.depends_on.is_empty() {
                step.status = StepStatus::Ready;
            }
        }
        for blocker in state.blockers.iter_mut().filter(|blocker| blocker.active) {
            blocker.active = false;
            blocker.resolved_at_unix_ms = Some(now_unix_ms);
        }
        state.success_criteria = success_criteria;
        state.max_attempts = max_attempts;
        state.plan = Some(GoalPlan {
            revision: 1,
            committed_at_unix_ms: now_unix_ms,
            steps: planned_steps,
        });
        state.status = GoalStatus::Executing;
        state.updated_at_unix_ms = now_unix_ms;
        Ok(state)
    }

    /// Records a goal-level planning failure without fabricating an execution
    /// attempt or a completed plan.
    pub fn record_planning_blocker(
        &mut self,
        blocker: BlockerRecord,
        now_unix_ms: u64,
    ) -> Result<(), GoalExecutionError> {
        blocker
            .validate()
            .map_err(GoalExecutionError::InvalidDefinition)?;
        if blocker.step_id.is_some()
            || blocker.category != BlockerCategory::Technical
            || !blocker.code.starts_with("planning_")
        {
            return Err(GoalExecutionError::InvalidDefinition(
                "Planning blockers must be goal-level technical blockers with a planning_ code"
                    .into(),
            ));
        }
        if !blocker.active {
            return Err(GoalExecutionError::InvalidDefinition(
                "New planning blockers must be active".into(),
            ));
        }
        let state = self.state_mut(&blocker.goal_id)?;
        if state.plan.is_some()
            || !matches!(state.status, GoalStatus::Planning | GoalStatus::Blocked)
        {
            return Err(GoalExecutionError::InvalidTransition(format!(
                "Goal '{}' cannot record a planning blocker after planning ended",
                state.id
            )));
        }
        if state.status == GoalStatus::Blocked
            && state
                .blockers
                .iter()
                .filter(|existing| existing.active)
                .any(|existing| !is_active_planning_blocker(existing))
        {
            return Err(GoalExecutionError::InvalidTransition(format!(
                "Goal '{}' is blocked by work outside planning",
                state.id
            )));
        }
        ensure_unique_blocker_id(state, &blocker.id)?;
        state.blockers.push(blocker);
        state.status = GoalStatus::Blocked;
        state.next_action = None;
        state.updated_at_unix_ms = now_unix_ms;
        Ok(())
    }

    pub fn begin_step(
        &mut self,
        goal_id: &GoalId,
        step_id: &StepId,
        attempt_id: AttemptId,
        invocation_id: InvocationId,
        context_fingerprint: impl Into<String>,
        now_unix_ms: u64,
    ) -> Result<ToolInvocation, GoalExecutionError> {
        let context_fingerprint = context_fingerprint.into();
        let state = self.state_mut(goal_id)?;
        ensure_goal_can_execute(state)?;

        if state
            .execution_attempts
            .iter()
            .any(|attempt| attempt.id == attempt_id)
        {
            return Err(GoalExecutionError::DuplicateIdentifier(
                attempt_id.to_string(),
            ));
        }
        if state
            .execution_attempts
            .iter()
            .any(|attempt| attempt.invocation.invocation_id == invocation_id)
        {
            return Err(GoalExecutionError::DuplicateIdentifier(
                invocation_id.to_string(),
            ));
        }

        let step_index = step_index(state, step_id)?;
        let (sequence, effective_action, material_change, effective_context, approval_is_current) = {
            let step = &state.plan.as_ref().expect("plan checked").steps[step_index];
            if step.status == StepStatus::Failed {
                return Err(GoalExecutionError::MaterialChangeRequired(format!(
                    "Step '{}' cannot retry until a material change is recorded",
                    step.id
                )));
            }
            if step.status != StepStatus::Ready {
                return Err(GoalExecutionError::InvalidTransition(format!(
                    "Step '{}' must be ready before execution; it is {:?}",
                    step.id, step.status
                )));
            }
            if step.attempt_ids.len() >= usize::from(step.max_attempts)
                || state.attempts >= state.max_attempts
            {
                return Err(GoalExecutionError::AttemptsExhausted {
                    goal_id: state.id.clone(),
                    step_id: step.id.clone(),
                });
            }

            let sequence = u16::try_from(step.attempt_ids.len() + 1).map_err(|_| {
                GoalExecutionError::AttemptsExhausted {
                    goal_id: state.id.clone(),
                    step_id: step.id.clone(),
                }
            })?;
            let (action, change, expected_context) = if sequence == 1 {
                if step.pending_retry.is_some() {
                    return Err(GoalExecutionError::InvalidTransition(
                        "A first attempt cannot consume retry preparation".into(),
                    ));
                }
                (step.action.clone(), None, context_fingerprint.clone())
            } else {
                let prepared = step.pending_retry.as_ref().ok_or_else(|| {
                    GoalExecutionError::MaterialChangeRequired(format!(
                        "Step '{}' cannot retry until a material change is recorded",
                        step.id
                    ))
                })?;
                if context_fingerprint != prepared.context_fingerprint {
                    return Err(GoalExecutionError::MaterialChangeRequired(
                        "Retry context does not match the prepared material change".into(),
                    ));
                }
                (
                    prepared.replacement_action.clone(),
                    Some(prepared.material_change.clone()),
                    prepared.context_fingerprint.clone(),
                )
            };
            let action_signature = action
                .signature()
                .map_err(GoalExecutionError::InvalidDefinition)?;
            let approval_is_current = step.approval.as_ref().is_some_and(|approval| {
                approval.decision == ApprovalDecision::Approved
                    && approval.action_signature == action_signature
                    && approval
                        .expires_at_unix_ms
                        .is_none_or(|expires| now_unix_ms <= expires)
            });
            (
                sequence,
                action,
                change,
                expected_context,
                approval_is_current,
            )
        };

        if effective_action.approval_requirement == ApprovalRequirement::Always
            && !approval_is_current
        {
            return Err(GoalExecutionError::ApprovalRequired(step_id.clone()));
        }

        let approach_fingerprint = effective_action
            .approach_fingerprint(&effective_context)
            .map_err(GoalExecutionError::InvalidDefinition)?;
        if state
            .failed_approaches
            .iter()
            .any(|failed| failed.approach_fingerprint == approach_fingerprint)
        {
            return Err(GoalExecutionError::MaterialChangeRequired(
                "The prepared retry repeats an already-failed approach".into(),
            ));
        }

        let invocation = ToolInvocation {
            invocation_id,
            goal_id: state.id.clone(),
            step_id: step_id.clone(),
            attempt_id: attempt_id.clone(),
            action: effective_action.clone(),
            context_fingerprint: effective_context,
            requested_at_unix_ms: now_unix_ms,
        };
        invocation
            .validate()
            .map_err(GoalExecutionError::InvalidDefinition)?;
        state.execution_attempts.push(ExecutionAttempt {
            id: attempt_id.clone(),
            step_id: step_id.clone(),
            sequence,
            invocation: invocation.clone(),
            approach_fingerprint,
            material_change,
            status: AttemptStatus::Running,
            receipt: None,
            evidence_ids: Vec::new(),
            started_at_unix_ms: now_unix_ms,
            completed_at_unix_ms: None,
        });
        state.attempts += 1;
        {
            let step = &mut state.plan.as_mut().expect("plan checked").steps[step_index];
            step.action = effective_action;
            step.attempt_ids.push(attempt_id.clone());
            step.current_attempt_id = Some(attempt_id);
            step.pending_retry = None;
            step.status = StepStatus::Executing;
            step.interrupted_from = None;
            step.recovery_disposition = None;
        }
        state.status = GoalStatus::Executing;
        state.next_action = Some(invocation.clone());
        state.updated_at_unix_ms = now_unix_ms;
        Ok(invocation)
    }

    pub fn record_tool_receipt(
        &mut self,
        goal_id: &GoalId,
        receipt: ToolInvocationReceipt,
        now_unix_ms: u64,
    ) -> Result<(), GoalExecutionError> {
        receipt
            .validate()
            .map_err(GoalExecutionError::InvalidDefinition)?;
        let state = self.state_mut(goal_id)?;
        ensure_goal_not_terminal(state)?;
        let attempt_index = invocation_attempt_index(state, &receipt.invocation_id)?;
        let step_id = state.execution_attempts[attempt_index].step_id.clone();
        if state.execution_attempts[attempt_index].status != AttemptStatus::Running {
            return Err(GoalExecutionError::InvalidTransition(format!(
                "Invocation '{}' is not running",
                receipt.invocation_id
            )));
        }

        let attempt_id = state.execution_attempts[attempt_index].id.clone();
        let outcome = receipt.outcome;
        state.execution_attempts[attempt_index].receipt = Some(receipt.clone());
        state.execution_attempts[attempt_index].completed_at_unix_ms =
            Some(receipt.completed_at_unix_ms);
        if state
            .next_action
            .as_ref()
            .is_some_and(|next| next.invocation_id == receipt.invocation_id)
        {
            state.next_action = None;
        }

        match outcome {
            ToolInvocationOutcome::Succeeded => {
                state.execution_attempts[attempt_index].status = AttemptStatus::Verifying;
                let step = step_mut(state, &step_id)?;
                step.status = StepStatus::Verifying;
                step.current_attempt_id = Some(attempt_id);
                state.status = GoalStatus::Verifying;
            }
            ToolInvocationOutcome::Failed | ToolInvocationOutcome::TimedOut => {
                let failure = receipt.failure.expect("validated failed receipt");
                state.execution_attempts[attempt_index].status =
                    if outcome == ToolInvocationOutcome::TimedOut {
                        AttemptStatus::TimedOut
                    } else {
                        AttemptStatus::Failed
                    };
                record_failed_attempt(state, attempt_index, failure, now_unix_ms)?;
            }
            ToolInvocationOutcome::Cancelled => {
                state.execution_attempts[attempt_index].status = AttemptStatus::Cancelled;
                let step = step_mut(state, &step_id)?;
                step.status = StepStatus::Cancelled;
                step.current_attempt_id = Some(attempt_id);
                state.status = GoalStatus::Blocked;
            }
            ToolInvocationOutcome::Interrupted => {
                state.execution_attempts[attempt_index].status = AttemptStatus::Interrupted;
                let step = step_mut(state, &step_id)?;
                step.interrupted_from = Some(StepStatus::Executing);
                step.status = StepStatus::Interrupted;
                step.current_attempt_id = Some(attempt_id);
                state.status = GoalStatus::Blocked;
                state.interruption_reason = Some("Tool invocation was interrupted".into());
            }
        }
        state.updated_at_unix_ms = now_unix_ms;
        Ok(())
    }

    pub fn record_evidence(&mut self, evidence: EvidenceRecord) -> Result<(), GoalExecutionError> {
        evidence
            .validate()
            .map_err(GoalExecutionError::EvidenceRejected)?;
        let state = self.state_mut(&evidence.goal_id)?;
        ensure_goal_not_terminal_unless_completed(state)?;
        if state
            .evidence
            .iter()
            .any(|existing| existing.id == evidence.id)
        {
            return Err(GoalExecutionError::DuplicateIdentifier(
                evidence.id.to_string(),
            ));
        }

        match (&evidence.step_id, &evidence.attempt_id) {
            (Some(step_id), Some(attempt_id)) => {
                let step = step_ref(state, step_id)?;
                if step.current_attempt_id.as_ref() != Some(attempt_id) {
                    return Err(GoalExecutionError::EvidenceRejected(format!(
                        "Evidence for step '{}' must bind its current attempt",
                        step.id
                    )));
                }
                let criterion = step
                    .success_criteria
                    .iter()
                    .find(|criterion| criterion.id == evidence.criterion_id)
                    .ok_or_else(|| {
                        GoalExecutionError::EvidenceRejected(format!(
                            "Criterion '{}' does not belong to step '{}'",
                            evidence.criterion_id, step.id
                        ))
                    })?;
                if evidence.evidence_kind != criterion.evidence_kind
                    || evidence.verifier != criterion.verifier
                {
                    return Err(GoalExecutionError::EvidenceRejected(
                        "Evidence kind and verifier must exactly match the criterion".into(),
                    ));
                }
                let attempt_index = execution_attempt_index(state, attempt_id)?;
                if state.execution_attempts[attempt_index].step_id != *step_id {
                    return Err(GoalExecutionError::EvidenceRejected(
                        "Evidence attempt belongs to a different step".into(),
                    ));
                }
                validate_tool_evidence_source(&evidence, &state.execution_attempts[attempt_index])?;
                state.execution_attempts[attempt_index]
                    .evidence_ids
                    .push(evidence.id.clone());
            }
            (None, None) => {
                let criterion = state
                    .success_criteria
                    .iter()
                    .find(|criterion| criterion.id == evidence.criterion_id)
                    .ok_or_else(|| {
                        GoalExecutionError::EvidenceRejected(format!(
                            "Criterion '{}' does not belong to goal '{}'",
                            evidence.criterion_id, state.id
                        ))
                    })?;
                if evidence.evidence_kind != criterion.evidence_kind
                    || evidence.verifier != criterion.verifier
                {
                    return Err(GoalExecutionError::EvidenceRejected(
                        "Evidence kind and verifier must exactly match the criterion".into(),
                    ));
                }
                if matches!(evidence.source, EvidenceSource::Tool { .. }) {
                    return Err(GoalExecutionError::EvidenceRejected(
                        "Goal-level tool evidence must bind a step and attempt".into(),
                    ));
                }
            }
            _ => {
                return Err(GoalExecutionError::EvidenceRejected(
                    "Evidence must bind both step and attempt, or neither".into(),
                ));
            }
        }
        state.updated_at_unix_ms = state.updated_at_unix_ms.max(evidence.recorded_at_unix_ms);
        state.evidence.push(evidence);
        Ok(())
    }

    pub fn verify_step(
        &mut self,
        goal_id: &GoalId,
        step_id: &StepId,
        attempt_id: &AttemptId,
        now_unix_ms: u64,
    ) -> Result<(), GoalExecutionError> {
        let state = self.state_mut(goal_id)?;
        ensure_goal_not_terminal(state)?;
        let step_index = step_index(state, step_id)?;
        let attempt_index = execution_attempt_index(state, attempt_id)?;
        {
            let step = &state.plan.as_ref().expect("plan checked").steps[step_index];
            let attempt = &state.execution_attempts[attempt_index];
            if step.current_attempt_id.as_ref() != Some(attempt_id) || attempt.step_id != *step_id {
                return Err(GoalExecutionError::InvalidTransition(
                    "Only the current attempt can verify its step".into(),
                ));
            }
            if step.status != StepStatus::Verifying || attempt.status != AttemptStatus::Verifying {
                return Err(GoalExecutionError::InvalidTransition(format!(
                    "Step '{}' and attempt '{}' must both be verifying",
                    step.id, attempt.id
                )));
            }
            let receipt_succeeded = attempt
                .receipt
                .as_ref()
                .is_some_and(|receipt| receipt.outcome == ToolInvocationOutcome::Succeeded);
            let recovered_by_verification = step.recovery_disposition
                == Some(InterruptionRecoveryDisposition::VerifyBeforeResume);
            if !receipt_succeeded && !recovered_by_verification {
                return Err(GoalExecutionError::InvalidTransition(
                    "Verification requires a successful receipt or verify-before-resume recovery"
                        .into(),
                ));
            }
            ensure_criteria_satisfied(
                &step.success_criteria,
                &state.evidence,
                Some(step_id),
                Some(attempt_id),
            )?;
        }

        state.execution_attempts[attempt_index].status = AttemptStatus::Verified;
        state.execution_attempts[attempt_index].completed_at_unix_ms = Some(now_unix_ms);
        {
            let step = &mut state.plan.as_mut().expect("plan checked").steps[step_index];
            step.status = StepStatus::Completed;
            step.completed_at_unix_ms = Some(now_unix_ms);
            step.recovery_disposition = None;
            step.interrupted_from = None;
        }
        refresh_ready_steps(state);
        refresh_goal_status(state, now_unix_ms)?;
        Ok(())
    }

    pub fn verify_goal(
        &mut self,
        goal_id: &GoalId,
        now_unix_ms: u64,
    ) -> Result<(), GoalExecutionError> {
        let state = self.state_mut(goal_id)?;
        ensure_goal_not_terminal_unless_completed(state)?;
        let plan = state.plan.as_ref().ok_or_else(|| {
            GoalExecutionError::InvalidTransition("A goal without a plan cannot verify".into())
        })?;
        if !plan
            .steps
            .iter()
            .all(|step| step.status == StepStatus::Completed)
        {
            return Err(GoalExecutionError::InvalidTransition(
                "All planned steps must be completed before goal verification".into(),
            ));
        }
        ensure_criteria_satisfied(&state.success_criteria, &state.evidence, None, None)?;
        state.status = GoalStatus::Completed;
        state.completed_at_unix_ms = Some(now_unix_ms);
        state.updated_at_unix_ms = now_unix_ms;
        state.next_action = None;
        Ok(())
    }

    pub fn reject_step_verification(
        &mut self,
        goal_id: &GoalId,
        step_id: &StepId,
        attempt_id: &AttemptId,
        failure: ExecutionFailure,
        now_unix_ms: u64,
    ) -> Result<(), GoalExecutionError> {
        failure
            .validate()
            .map_err(GoalExecutionError::InvalidDefinition)?;
        if failure.category != FailureCategory::Verification {
            return Err(GoalExecutionError::InvalidDefinition(
                "Rejected verification must use the verification failure category".into(),
            ));
        }
        let state = self.state_mut(goal_id)?;
        ensure_goal_not_terminal(state)?;
        let step = step_ref(state, step_id)?;
        if step.status != StepStatus::Verifying
            || step.current_attempt_id.as_ref() != Some(attempt_id)
        {
            return Err(GoalExecutionError::InvalidTransition(
                "Only the current verifying attempt can be rejected".into(),
            ));
        }
        let attempt_index = execution_attempt_index(state, attempt_id)?;
        if state.execution_attempts[attempt_index].status != AttemptStatus::Verifying {
            return Err(GoalExecutionError::InvalidTransition(
                "Attempt is not awaiting verification".into(),
            ));
        }
        state.execution_attempts[attempt_index].status = AttemptStatus::Failed;
        state.execution_attempts[attempt_index].completed_at_unix_ms = Some(now_unix_ms);
        record_failed_attempt(state, attempt_index, failure, now_unix_ms)?;
        state.updated_at_unix_ms = now_unix_ms;
        Ok(())
    }

    pub fn prepare_retry(
        &mut self,
        goal_id: &GoalId,
        step_id: &StepId,
        request: GoalRetryRequest,
    ) -> Result<(), GoalExecutionError> {
        let GoalRetryRequest {
            replacement_action,
            context_fingerprint,
            change_kind,
            change_description,
            now_unix_ms,
        } = request;
        replacement_action
            .validate()
            .map_err(GoalExecutionError::InvalidDefinition)?;
        let state = self.state_mut(goal_id)?;
        ensure_goal_not_terminal(state)?;
        let step_index = step_index(state, step_id)?;
        let (last_attempt_id, previous_fingerprint, failure, attempt_count, max_attempts) = {
            let step = &state.plan.as_ref().expect("plan checked").steps[step_index];
            if step.status != StepStatus::Failed {
                return Err(GoalExecutionError::InvalidTransition(format!(
                    "Step '{}' must have a failed attempt before retry preparation",
                    step.id
                )));
            }
            let last_attempt_id = step.current_attempt_id.clone().ok_or_else(|| {
                GoalExecutionError::InvalidTransition("Failed step has no current attempt".into())
            })?;
            let failed = state
                .failed_approaches
                .iter()
                .rev()
                .find(|failed| failed.attempt_id == last_attempt_id)
                .ok_or_else(|| {
                    GoalExecutionError::InvalidTransition(
                        "Failed step has no recorded failed approach".into(),
                    )
                })?;
            (
                last_attempt_id,
                failed.approach_fingerprint.clone(),
                failed.failure.clone(),
                step.attempt_ids.len(),
                step.max_attempts,
            )
        };
        if attempt_count >= usize::from(max_attempts) || state.attempts >= state.max_attempts {
            return Err(GoalExecutionError::AttemptsExhausted {
                goal_id: state.id.clone(),
                step_id: step_id.clone(),
            });
        }
        let current_action = state
            .execution_attempts
            .iter()
            .find(|attempt| attempt.id == last_attempt_id)
            .map(|attempt| &attempt.invocation.action)
            .ok_or_else(|| GoalExecutionError::AttemptNotFound(last_attempt_id.clone()))?;
        if !failure_is_retryable(&failure, current_action) {
            return Err(GoalExecutionError::InvalidTransition(format!(
                "Failure '{}' is not retryable under the tool policy",
                failure.code
            )));
        }

        let new_fingerprint = replacement_action
            .approach_fingerprint(&context_fingerprint)
            .map_err(GoalExecutionError::InvalidDefinition)?;
        let material_change = MaterialChange {
            kind: change_kind,
            description: change_description,
            previous_approach_fingerprint: previous_fingerprint,
            new_approach_fingerprint: new_fingerprint.clone(),
            recorded_at_unix_ms: now_unix_ms,
        };
        material_change
            .validate()
            .map_err(GoalExecutionError::MaterialChangeRequired)?;
        if state
            .failed_approaches
            .iter()
            .any(|failed| failed.approach_fingerprint == new_fingerprint)
        {
            return Err(GoalExecutionError::MaterialChangeRequired(
                "Retry preparation repeats an already-failed approach".into(),
            ));
        }
        let retry_blocker_index = state
            .blockers
            .iter()
            .position(|blocker| {
                blocker.active
                    && blocker.step_id.as_ref() == Some(step_id)
                    && blocker.id.as_str() == last_attempt_id.as_str()
                    && blocker.code == "retry_material_change_required"
            })
            .ok_or_else(|| {
                GoalExecutionError::InvalidTransition(
                    "Retryable failure has no active material-change blocker".into(),
                )
            })?;
        let step = &mut state.plan.as_mut().expect("plan checked").steps[step_index];
        step.pending_retry = Some(RetryPreparation {
            material_change,
            replacement_action,
            context_fingerprint,
            prepared_at_unix_ms: now_unix_ms,
        });
        step.status = StepStatus::Ready;
        let retry_blocker = &mut state.blockers[retry_blocker_index];
        retry_blocker.active = false;
        retry_blocker.resolved_at_unix_ms = Some(now_unix_ms);
        state.status = if state.blockers.iter().any(|blocker| blocker.active) {
            GoalStatus::Blocked
        } else {
            GoalStatus::Executing
        };
        state.updated_at_unix_ms = now_unix_ms;
        Ok(())
    }

    pub fn await_step_approval(
        &mut self,
        goal_id: &GoalId,
        step_id: &StepId,
        approval_id: impl Into<String>,
        expires_at_unix_ms: Option<u64>,
        now_unix_ms: u64,
    ) -> Result<(), GoalExecutionError> {
        let approval_id = approval_id.into();
        if approval_id.trim().is_empty() {
            return Err(GoalExecutionError::InvalidDefinition(
                "Approval id cannot be empty".into(),
            ));
        }
        if expires_at_unix_ms.is_some_and(|expires| expires < now_unix_ms) {
            return Err(GoalExecutionError::InvalidDefinition(
                "Approval expiry cannot predate its request".into(),
            ));
        }
        let state = self.state_mut(goal_id)?;
        ensure_goal_not_terminal(state)?;
        let step = step_mut(state, step_id)?;
        if !matches!(
            step.status,
            StepStatus::Ready | StepStatus::Interrupted | StepStatus::AwaitingApproval
        ) {
            return Err(GoalExecutionError::InvalidTransition(format!(
                "Step '{}' cannot request approval while {:?}",
                step.id, step.status
            )));
        }
        let action = step
            .pending_retry
            .as_ref()
            .map_or(&step.action, |prepared| &prepared.replacement_action);
        if action.approval_requirement == ApprovalRequirement::Never
            && step.recovery_disposition != Some(InterruptionRecoveryDisposition::RenewApproval)
        {
            return Err(GoalExecutionError::InvalidTransition(
                "This step does not require approval".into(),
            ));
        }
        let action_signature = action
            .signature()
            .map_err(GoalExecutionError::InvalidDefinition)?;
        step.approval = Some(StepApproval {
            approval_id,
            action_signature,
            decision: ApprovalDecision::Pending,
            requested_at_unix_ms: now_unix_ms,
            resolved_at_unix_ms: None,
            expires_at_unix_ms,
        });
        step.status = StepStatus::AwaitingApproval;
        state.status = GoalStatus::AwaitingApproval;
        state.updated_at_unix_ms = now_unix_ms;
        Ok(())
    }

    pub fn resolve_step_approval(
        &mut self,
        goal_id: &GoalId,
        step_id: &StepId,
        approval_id: &str,
        decision: ApprovalDecision,
        denial_blocker_id: Option<BlockerId>,
        now_unix_ms: u64,
    ) -> Result<(), GoalExecutionError> {
        if decision == ApprovalDecision::Pending {
            return Err(GoalExecutionError::InvalidTransition(
                "A pending approval cannot resolve an approval".into(),
            ));
        }
        let state = self.state_mut(goal_id)?;
        ensure_goal_not_terminal(state)?;
        let step_index = step_index(state, step_id)?;
        let (signature, expires_at, recovery) = {
            let step = &state.plan.as_ref().expect("plan checked").steps[step_index];
            if step.status != StepStatus::AwaitingApproval {
                return Err(GoalExecutionError::InvalidTransition(format!(
                    "Step '{}' is not awaiting approval",
                    step.id
                )));
            }
            let approval = step.approval.as_ref().ok_or_else(|| {
                GoalExecutionError::InvalidTransition("Step has no approval request".into())
            })?;
            if approval.approval_id != approval_id || approval.decision != ApprovalDecision::Pending
            {
                return Err(GoalExecutionError::InvalidTransition(
                    "Approval id or state does not match the pending request".into(),
                ));
            }
            let action = step
                .pending_retry
                .as_ref()
                .map_or(&step.action, |prepared| &prepared.replacement_action);
            let signature = action
                .signature()
                .map_err(GoalExecutionError::InvalidDefinition)?;
            if signature != approval.action_signature {
                return Err(GoalExecutionError::InvalidTransition(
                    "Approval is stale because the planned action changed".into(),
                ));
            }
            (
                signature,
                approval.expires_at_unix_ms,
                step.recovery_disposition,
            )
        };
        if expires_at.is_some_and(|expires| now_unix_ms > expires) {
            return Err(GoalExecutionError::InvalidTransition(
                "Approval expired before resolution".into(),
            ));
        }

        {
            let step = &mut state.plan.as_mut().expect("plan checked").steps[step_index];
            let approval = step.approval.as_mut().expect("approval checked");
            approval.action_signature = signature;
            approval.decision = decision;
            approval.resolved_at_unix_ms = Some(now_unix_ms);
        }
        match decision {
            ApprovalDecision::Approved => {
                if recovery == Some(InterruptionRecoveryDisposition::RenewApproval) {
                    let attempt_id = state.plan.as_ref().expect("plan checked").steps[step_index]
                        .current_attempt_id
                        .clone()
                        .ok_or_else(|| {
                            GoalExecutionError::InvalidTransition(
                                "Interrupted approval recovery has no attempt".into(),
                            )
                        })?;
                    let attempt_index = execution_attempt_index(state, &attempt_id)?;
                    state.execution_attempts[attempt_index].status = AttemptStatus::Running;
                    let invocation = state.execution_attempts[attempt_index].invocation.clone();
                    let step = &mut state.plan.as_mut().expect("plan checked").steps[step_index];
                    step.status = StepStatus::Executing;
                    step.interrupted_from = None;
                    step.recovery_disposition = None;
                    state.next_action = Some(invocation);
                } else {
                    state.plan.as_mut().expect("plan checked").steps[step_index].status =
                        StepStatus::Ready;
                }
                state.status = GoalStatus::Executing;
            }
            ApprovalDecision::Denied => {
                let blocker_id = denial_blocker_id.ok_or_else(|| {
                    GoalExecutionError::InvalidDefinition(
                        "Denied approval requires a blocker id".into(),
                    )
                })?;
                ensure_unique_blocker_id(state, &blocker_id)?;
                state.plan.as_mut().expect("plan checked").steps[step_index].status =
                    StepStatus::Blocked;
                state.blockers.push(BlockerRecord {
                    id: blocker_id,
                    goal_id: state.id.clone(),
                    step_id: Some(step_id.clone()),
                    category: BlockerCategory::Approval,
                    code: "approval_denied".into(),
                    message: format!("Approval '{approval_id}' was denied"),
                    required_action: "Provide a new authorization or revise the plan".into(),
                    active: true,
                    created_at_unix_ms: now_unix_ms,
                    resolved_at_unix_ms: None,
                });
                state.status = GoalStatus::Blocked;
            }
            ApprovalDecision::Pending => unreachable!("checked above"),
        }
        state.updated_at_unix_ms = now_unix_ms;
        Ok(())
    }

    pub fn record_blocker(
        &mut self,
        blocker: BlockerRecord,
        now_unix_ms: u64,
    ) -> Result<(), GoalExecutionError> {
        blocker
            .validate()
            .map_err(GoalExecutionError::InvalidDefinition)?;
        if !blocker.active {
            return Err(GoalExecutionError::InvalidDefinition(
                "New blockers must be active".into(),
            ));
        }
        let state = self.state_mut(&blocker.goal_id)?;
        ensure_goal_not_terminal(state)?;
        ensure_unique_blocker_id(state, &blocker.id)?;
        if let Some(step_id) = &blocker.step_id {
            let step = step_mut(state, step_id)?;
            if step.status == StepStatus::Completed {
                return Err(GoalExecutionError::InvalidTransition(
                    "A completed step cannot be newly blocked".into(),
                ));
            }
            step.status = StepStatus::Blocked;
        }
        state.blockers.push(blocker);
        state.status = GoalStatus::Blocked;
        state.next_action = None;
        state.updated_at_unix_ms = now_unix_ms;
        Ok(())
    }

    pub fn resolve_blocker(
        &mut self,
        goal_id: &GoalId,
        blocker_id: &BlockerId,
        now_unix_ms: u64,
    ) -> Result<(), GoalExecutionError> {
        let state = self.state_mut(goal_id)?;
        ensure_goal_not_terminal(state)?;
        let blocker_index = state
            .blockers
            .iter()
            .position(|blocker| blocker.id == *blocker_id)
            .ok_or_else(|| GoalExecutionError::BlockerNotFound(blocker_id.clone()))?;
        if !state.blockers[blocker_index].active {
            return Err(GoalExecutionError::InvalidTransition(format!(
                "Blocker '{}' is already resolved",
                blocker_id
            )));
        }
        state.blockers[blocker_index].active = false;
        state.blockers[blocker_index].resolved_at_unix_ms = Some(now_unix_ms);
        if let Some(step_id) = state.blockers[blocker_index].step_id.clone() {
            let still_blocked = state
                .blockers
                .iter()
                .any(|blocker| blocker.active && blocker.step_id.as_ref() == Some(&step_id));
            if !still_blocked {
                let dependencies_are_completed = dependencies_completed(state, &step_id);
                let step = step_mut(state, &step_id)?;
                if step.status == StepStatus::Blocked {
                    step.status = if dependencies_are_completed {
                        StepStatus::Ready
                    } else {
                        StepStatus::Pending
                    };
                }
            }
        }
        refresh_ready_steps(state);
        refresh_goal_status(state, now_unix_ms)?;
        Ok(())
    }

    pub fn interrupt_goal(
        &mut self,
        goal_id: &GoalId,
        reason: impl Into<String>,
        now_unix_ms: u64,
    ) -> Result<(), GoalExecutionError> {
        let reason = reason.into();
        if reason.trim().is_empty() {
            return Err(GoalExecutionError::InvalidDefinition(
                "Interruption reason cannot be empty".into(),
            ));
        }
        let state = self.state_mut(goal_id)?;
        ensure_goal_not_terminal(state)?;
        let plan = state.plan.as_mut().ok_or_else(|| {
            GoalExecutionError::InvalidTransition("A planning goal cannot be interrupted".into())
        })?;
        let mut interrupted_any = false;
        for step in &mut plan.steps {
            if matches!(step.status, StepStatus::Executing | StepStatus::Verifying) {
                step.interrupted_from = Some(step.status);
                step.status = StepStatus::Interrupted;
                step.recovery_disposition = None;
                interrupted_any = true;
                if let Some(attempt_id) = &step.current_attempt_id
                    && let Some(attempt) = state
                        .execution_attempts
                        .iter_mut()
                        .find(|attempt| attempt.id == *attempt_id)
                    && matches!(
                        attempt.status,
                        AttemptStatus::Running | AttemptStatus::Verifying
                    )
                {
                    attempt.status = AttemptStatus::Interrupted;
                }
            }
        }
        if !interrupted_any {
            return Err(GoalExecutionError::InvalidTransition(
                "Goal has no executing or verifying work to interrupt".into(),
            ));
        }
        state.status = GoalStatus::Blocked;
        state.interruption_reason = Some(reason);
        state.next_action = None;
        state.updated_at_unix_ms = now_unix_ms;
        Ok(())
    }

    pub fn pause_goal(
        &mut self,
        goal_id: &GoalId,
        blocker_id: BlockerId,
        reason: impl Into<String>,
        now_unix_ms: u64,
    ) -> Result<(), GoalExecutionError> {
        let reason = reason.into();
        if reason.trim().is_empty() {
            return Err(GoalExecutionError::InvalidDefinition(
                "Pause reason cannot be empty".into(),
            ));
        }
        let state = self.state_mut(goal_id)?;
        ensure_goal_not_terminal(state)?;
        if state.paused_from_status.is_some() {
            return Err(GoalExecutionError::InvalidTransition(format!(
                "Goal '{}' is already paused",
                state.id
            )));
        }
        ensure_unique_blocker_id(state, &blocker_id)?;
        let prior_status = state.status;
        if let Some(plan) = &mut state.plan {
            for step in &mut plan.steps {
                if matches!(step.status, StepStatus::Executing | StepStatus::Verifying) {
                    step.interrupted_from = Some(step.status);
                    step.status = StepStatus::Interrupted;
                    step.recovery_disposition = None;
                    if let Some(attempt_id) = &step.current_attempt_id
                        && let Some(attempt) = state
                            .execution_attempts
                            .iter_mut()
                            .find(|attempt| attempt.id == *attempt_id)
                        && matches!(
                            attempt.status,
                            AttemptStatus::Running | AttemptStatus::Verifying
                        )
                    {
                        attempt.status = AttemptStatus::Interrupted;
                    }
                }
            }
        }
        state.blockers.push(BlockerRecord {
            id: blocker_id,
            goal_id: state.id.clone(),
            step_id: None,
            category: BlockerCategory::HumanControl,
            code: "owner_paused".into(),
            message: reason.clone(),
            required_action: "Resume or cancel the goal".into(),
            active: true,
            created_at_unix_ms: now_unix_ms,
            resolved_at_unix_ms: None,
        });
        state.paused_from_status = Some(prior_status);
        state.status = GoalStatus::Blocked;
        state.interruption_reason = Some(reason);
        state.next_action = None;
        state.updated_at_unix_ms = now_unix_ms;
        Ok(())
    }

    pub fn resume_paused_goal(
        &mut self,
        goal_id: &GoalId,
        blocker_id: &BlockerId,
        now_unix_ms: u64,
    ) -> Result<Vec<InterruptionRecoveryDisposition>, GoalExecutionError> {
        let (prior_status, interrupted_steps) = {
            let state = self.state_mut(goal_id)?;
            ensure_goal_not_terminal(state)?;
            let prior_status = state.paused_from_status.ok_or_else(|| {
                GoalExecutionError::InvalidTransition(format!("Goal '{}' is not paused", state.id))
            })?;
            let blocker = state
                .blockers
                .iter_mut()
                .find(|blocker| &blocker.id == blocker_id)
                .ok_or_else(|| GoalExecutionError::BlockerNotFound(blocker_id.clone()))?;
            if !blocker.active
                || blocker.category != BlockerCategory::HumanControl
                || blocker.code != "owner_paused"
            {
                return Err(GoalExecutionError::InvalidTransition(
                    "Resume requires the active owner-pause blocker".into(),
                ));
            }
            blocker.active = false;
            blocker.resolved_at_unix_ms = Some(now_unix_ms);
            state.paused_from_status = None;
            let interrupted_steps = state
                .plan
                .as_ref()
                .into_iter()
                .flat_map(|plan| plan.steps.iter())
                .filter(|step| step.status == StepStatus::Interrupted)
                .map(|step| step.id.clone())
                .collect::<Vec<_>>();
            (prior_status, interrupted_steps)
        };

        let mut dispositions = Vec::new();
        for step_id in interrupted_steps {
            let never_resume_blocker_id = BlockerId::new(format!(
                "{}-{}-never-resume",
                blocker_id.as_str(),
                step_id.as_str()
            ))
            .map_err(GoalExecutionError::InvalidDefinition)?;
            dispositions.push(self.recover_interrupted_step(
                goal_id,
                &step_id,
                Some(never_resume_blocker_id),
                now_unix_ms,
            )?);
        }

        let state = self.state_mut(goal_id)?;
        if dispositions.is_empty() {
            state.status = prior_status;
            state.interruption_reason = None;
            if state.plan.is_some() {
                refresh_ready_steps(state);
                refresh_goal_status(state, now_unix_ms)?;
            }
        } else if !state.blockers.iter().any(|blocker| blocker.active)
            && !state
                .plan
                .as_ref()
                .into_iter()
                .flat_map(|plan| plan.steps.iter())
                .any(|step| step.status == StepStatus::Interrupted)
        {
            state.interruption_reason = None;
        }
        state.updated_at_unix_ms = now_unix_ms;
        Ok(dispositions)
    }

    pub fn recover_interrupted_step(
        &mut self,
        goal_id: &GoalId,
        step_id: &StepId,
        never_resume_blocker_id: Option<BlockerId>,
        now_unix_ms: u64,
    ) -> Result<InterruptionRecoveryDisposition, GoalExecutionError> {
        let state = self.state_mut(goal_id)?;
        ensure_goal_not_terminal(state)?;
        let step_index = step_index(state, step_id)?;
        let (attempt_id, interrupted_from, policy) = {
            let step = &state.plan.as_ref().expect("plan checked").steps[step_index];
            if step.status != StepStatus::Interrupted {
                return Err(GoalExecutionError::InvalidTransition(format!(
                    "Step '{}' is not interrupted",
                    step.id
                )));
            }
            (
                step.current_attempt_id.clone().ok_or_else(|| {
                    GoalExecutionError::InvalidTransition(
                        "Interrupted step has no current attempt".into(),
                    )
                })?,
                step.interrupted_from.ok_or_else(|| {
                    GoalExecutionError::InvalidTransition(
                        "Interrupted step did not preserve its prior state".into(),
                    )
                })?,
                step.action.interruption_policy,
            )
        };
        let attempt_index = execution_attempt_index(state, &attempt_id)?;
        if state.execution_attempts[attempt_index].status != AttemptStatus::Interrupted {
            return Err(GoalExecutionError::InvalidTransition(
                "Interrupted step attempt is not interrupted".into(),
            ));
        }
        let disposition = if interrupted_from == StepStatus::Verifying {
            InterruptionRecoveryDisposition::VerifyBeforeResume
        } else {
            match policy {
                InterruptionPolicy::ResumeAutomatically => {
                    InterruptionRecoveryDisposition::ResumeAutomatically
                }
                InterruptionPolicy::VerifyBeforeResume => {
                    InterruptionRecoveryDisposition::VerifyBeforeResume
                }
                InterruptionPolicy::RenewApproval => InterruptionRecoveryDisposition::RenewApproval,
                InterruptionPolicy::NeverResume => InterruptionRecoveryDisposition::NeverResume,
            }
        };

        state.plan.as_mut().expect("plan checked").steps[step_index].recovery_disposition =
            Some(disposition);
        match disposition {
            InterruptionRecoveryDisposition::ResumeAutomatically => {
                state.execution_attempts[attempt_index].status = AttemptStatus::Running;
                let invocation = state.execution_attempts[attempt_index].invocation.clone();
                let step = &mut state.plan.as_mut().expect("plan checked").steps[step_index];
                step.status = StepStatus::Executing;
                step.interrupted_from = None;
                state.next_action = Some(invocation);
                state.status = GoalStatus::Executing;
            }
            InterruptionRecoveryDisposition::VerifyBeforeResume => {
                state.execution_attempts[attempt_index].status = AttemptStatus::Verifying;
                state.plan.as_mut().expect("plan checked").steps[step_index].status =
                    StepStatus::Verifying;
                state.status = GoalStatus::Verifying;
            }
            InterruptionRecoveryDisposition::RenewApproval => {
                state.plan.as_mut().expect("plan checked").steps[step_index].status =
                    StepStatus::AwaitingApproval;
                state.status = GoalStatus::AwaitingApproval;
            }
            InterruptionRecoveryDisposition::NeverResume => {
                let blocker_id = never_resume_blocker_id.ok_or_else(|| {
                    GoalExecutionError::InvalidDefinition(
                        "Never-resume recovery requires a blocker id".into(),
                    )
                })?;
                ensure_unique_blocker_id(state, &blocker_id)?;
                state.plan.as_mut().expect("plan checked").steps[step_index].status =
                    StepStatus::Blocked;
                state.blockers.push(BlockerRecord {
                    id: blocker_id,
                    goal_id: state.id.clone(),
                    step_id: Some(step_id.clone()),
                    category: BlockerCategory::Technical,
                    code: "interruption_not_resumable".into(),
                    message: "The selected tool cannot safely resume after interruption".into(),
                    required_action: "Inspect outcome and create a new materially different plan"
                        .into(),
                    active: true,
                    created_at_unix_ms: now_unix_ms,
                    resolved_at_unix_ms: None,
                });
                state.status = GoalStatus::Blocked;
            }
        }
        if !state
            .plan
            .as_ref()
            .expect("plan checked")
            .steps
            .iter()
            .any(|step| step.status == StepStatus::Interrupted)
        {
            state.interruption_reason = None;
        }
        state.updated_at_unix_ms = now_unix_ms;
        Ok(disposition)
    }

    pub fn cancel_goal(
        &mut self,
        goal_id: &GoalId,
        reason: impl Into<String>,
        now_unix_ms: u64,
    ) -> Result<(), GoalExecutionError> {
        let reason = reason.into();
        if reason.trim().is_empty() {
            return Err(GoalExecutionError::InvalidDefinition(
                "Cancellation reason cannot be empty".into(),
            ));
        }
        let state = self.state_mut(goal_id)?;
        ensure_goal_not_terminal(state)?;
        if let Some(plan) = &mut state.plan {
            for step in &mut plan.steps {
                if step.status != StepStatus::Completed {
                    step.status = StepStatus::Cancelled;
                }
            }
        }
        for attempt in &mut state.execution_attempts {
            if matches!(
                attempt.status,
                AttemptStatus::Running | AttemptStatus::Verifying | AttemptStatus::Interrupted
            ) {
                attempt.status = AttemptStatus::Cancelled;
                attempt.completed_at_unix_ms = Some(now_unix_ms);
            }
        }
        state.status = GoalStatus::Cancelled;
        state.cancellation_reason = Some(reason);
        state.paused_from_status = None;
        for blocker in &mut state.blockers {
            if blocker.active && blocker.category == BlockerCategory::HumanControl {
                blocker.active = false;
                blocker.resolved_at_unix_ms = Some(now_unix_ms);
            }
        }
        state.next_action = None;
        state.completed_at_unix_ms = Some(now_unix_ms);
        state.updated_at_unix_ms = now_unix_ms;
        Ok(())
    }

    pub fn resume_goal(
        &mut self,
        goal_id: &GoalId,
        now_unix_ms: u64,
    ) -> Result<(), GoalExecutionError> {
        let state = self.state_mut(goal_id)?;
        if state.status != GoalStatus::Blocked {
            return Err(GoalExecutionError::InvalidTransition(format!(
                "Goal '{}' cannot resume while {:?}",
                state.id, state.status
            )));
        }
        if state.blockers.iter().any(|blocker| blocker.active) {
            return Err(GoalExecutionError::InvalidTransition(
                "Goal cannot resume while active blockers remain".into(),
            ));
        }
        let plan = state.plan.as_ref().ok_or_else(|| {
            GoalExecutionError::InvalidTransition("A goal without a plan cannot resume".into())
        })?;
        if plan.steps.iter().any(|step| {
            matches!(
                step.status,
                StepStatus::Interrupted | StepStatus::AwaitingApproval | StepStatus::Blocked
            )
        }) {
            return Err(GoalExecutionError::InvalidTransition(
                "Each interrupted, approval-bound, or blocked step must be resolved first".into(),
            ));
        }
        refresh_ready_steps(state);
        refresh_goal_status(state, now_unix_ms)?;
        Ok(())
    }

    pub fn validate_durable_state(&self) -> Result<(), GoalExecutionError> {
        for (key, state) in &self.goals {
            if key != &state.id {
                return Err(GoalExecutionError::InvalidDefinition(
                    "Goal map key does not match stored goal id".into(),
                ));
            }
            if state.schema_version != GOAL_EXECUTION_SCHEMA_VERSION {
                return Err(GoalExecutionError::InvalidDefinition(format!(
                    "Unsupported goal schema version {}",
                    state.schema_version
                )));
            }
            if state.owner_request.trim().is_empty()
                || state.objective.trim().is_empty()
                || state.owner.trim().is_empty()
                || state.correlation_id.trim().is_empty()
                || state.max_attempts == 0
                || state.attempts > state.max_attempts
                || state.success_criteria.is_empty()
            {
                return Err(GoalExecutionError::InvalidDefinition(format!(
                    "Goal '{}' has invalid durable metadata",
                    state.id
                )));
            }
            if let Some(plan) = &state.plan {
                let planned: Vec<PlannedGoalStep> = plan
                    .steps
                    .iter()
                    .map(|step| PlannedGoalStep {
                        id: step.id.clone(),
                        objective: step.objective.clone(),
                        depends_on: step.depends_on.clone(),
                        action: step.action.clone(),
                        success_criteria: step.success_criteria.clone(),
                        max_attempts: step.max_attempts,
                    })
                    .collect();
                validate_plan(&planned)?;
            } else if state.status == GoalStatus::Blocked {
                let valid_planning_block = state.blockers.iter().any(is_active_planning_blocker)
                    && state
                        .blockers
                        .iter()
                        .filter(|blocker| blocker.active)
                        .all(is_active_planning_blocker);
                let valid_owner_pause = state.paused_from_status.is_some()
                    && state.blockers.iter().any(is_active_owner_pause_blocker)
                    && state
                        .blockers
                        .iter()
                        .filter(|blocker| blocker.active)
                        .all(is_active_owner_pause_blocker);
                if !valid_planning_block && !valid_owner_pause {
                    return Err(GoalExecutionError::InvalidDefinition(format!(
                        "Goal '{}' is blocked without an active planning or owner-pause blocker",
                        state.id
                    )));
                }
            } else if state.status == GoalStatus::Planning
                && state.blockers.iter().any(|blocker| blocker.active)
            {
                return Err(GoalExecutionError::InvalidDefinition(format!(
                    "Goal '{}' is planning while an active blocker remains",
                    state.id
                )));
            } else if !matches!(
                state.status,
                GoalStatus::Queued | GoalStatus::Planning | GoalStatus::Cancelled
            ) {
                return Err(GoalExecutionError::InvalidDefinition(format!(
                    "Goal '{}' has no plan outside planning state",
                    state.id
                )));
            }
            validate_unique_state_ids(state)?;
            for evidence in &state.evidence {
                evidence
                    .validate()
                    .map_err(GoalExecutionError::InvalidDefinition)?;
                if evidence.goal_id != state.id {
                    return Err(GoalExecutionError::InvalidDefinition(
                        "Evidence belongs to a different goal".into(),
                    ));
                }
            }
            for blocker in &state.blockers {
                blocker
                    .validate()
                    .map_err(GoalExecutionError::InvalidDefinition)?;
                if blocker.goal_id != state.id {
                    return Err(GoalExecutionError::InvalidDefinition(
                        "Blocker belongs to a different goal".into(),
                    ));
                }
            }
            if state.paused_from_status.is_some()
                != state.blockers.iter().any(is_active_owner_pause_blocker)
            {
                return Err(GoalExecutionError::InvalidDefinition(format!(
                    "Goal '{}' pause status and blocker are inconsistent",
                    state.id
                )));
            }
            if let Some(next_action) = &state.next_action {
                let attempt = state
                    .execution_attempts
                    .iter()
                    .find(|attempt| attempt.invocation.invocation_id == next_action.invocation_id)
                    .ok_or_else(|| {
                        GoalExecutionError::InvalidDefinition(
                            "Next action has no durable execution attempt".into(),
                        )
                    })?;
                if attempt.status != AttemptStatus::Running || attempt.invocation != *next_action {
                    return Err(GoalExecutionError::InvalidDefinition(
                        "Next action does not match a running attempt".into(),
                    ));
                }
            }
            if state.status == GoalStatus::Completed {
                validate_completed_goal_state(state)?;
            }
        }
        Ok(())
    }

    fn state_mut(
        &mut self,
        goal_id: &GoalId,
    ) -> Result<&mut GoalExecutionState, GoalExecutionError> {
        self.goals
            .get_mut(goal_id)
            .ok_or_else(|| GoalExecutionError::GoalNotFound(goal_id.clone()))
    }
}

fn validate_success_criteria(criteria: &[SuccessCriterion]) -> Result<(), GoalExecutionError> {
    if criteria.is_empty() {
        return Err(GoalExecutionError::InvalidPlan(
            "Every executable goal requires success criteria".into(),
        ));
    }
    let mut ids = BTreeSet::new();
    for criterion in criteria {
        criterion
            .validate()
            .map_err(GoalExecutionError::InvalidPlan)?;
        if !ids.insert(criterion.id.clone()) {
            return Err(GoalExecutionError::DuplicateIdentifier(
                criterion.id.to_string(),
            ));
        }
    }
    Ok(())
}

fn is_active_planning_blocker(blocker: &BlockerRecord) -> bool {
    blocker.active
        && blocker.step_id.is_none()
        && blocker.category == BlockerCategory::Technical
        && blocker.code.starts_with("planning_")
}

fn is_active_owner_pause_blocker(blocker: &BlockerRecord) -> bool {
    blocker.active
        && blocker.step_id.is_none()
        && blocker.category == BlockerCategory::HumanControl
        && blocker.code == "owner_paused"
}

fn validate_plan(steps: &[PlannedGoalStep]) -> Result<(), GoalExecutionError> {
    if steps.is_empty() {
        return Err(GoalExecutionError::InvalidPlan(
            "A committed plan requires at least one step".into(),
        ));
    }
    let mut ids = BTreeSet::new();
    for step in steps {
        step.validate().map_err(GoalExecutionError::InvalidPlan)?;
        if !ids.insert(step.id.clone()) {
            return Err(GoalExecutionError::DuplicateIdentifier(step.id.to_string()));
        }
        if step
            .depends_on
            .iter()
            .any(|dependency| dependency == &step.id)
        {
            return Err(GoalExecutionError::InvalidPlan(format!(
                "Step '{}' cannot depend on itself",
                step.id
            )));
        }
        let unique_dependencies: BTreeSet<_> = step.depends_on.iter().collect();
        if unique_dependencies.len() != step.depends_on.len() {
            return Err(GoalExecutionError::InvalidPlan(format!(
                "Step '{}' contains duplicate dependencies",
                step.id
            )));
        }
    }
    for step in steps {
        for dependency in &step.depends_on {
            if !ids.contains(dependency) {
                return Err(GoalExecutionError::InvalidPlan(format!(
                    "Step '{}' depends on unknown step '{}'",
                    step.id, dependency
                )));
            }
        }
    }

    fn visit(
        step_id: &StepId,
        dependencies: &BTreeMap<&StepId, &[StepId]>,
        visiting: &mut BTreeSet<StepId>,
        visited: &mut BTreeSet<StepId>,
    ) -> bool {
        if visited.contains(step_id) {
            return true;
        }
        if !visiting.insert(step_id.clone()) {
            return false;
        }
        if let Some(step_dependencies) = dependencies.get(step_id) {
            for dependency in *step_dependencies {
                if !visit(dependency, dependencies, visiting, visited) {
                    return false;
                }
            }
        }
        visiting.remove(step_id);
        visited.insert(step_id.clone());
        true
    }

    let dependencies: BTreeMap<_, _> = steps
        .iter()
        .map(|step| (&step.id, step.depends_on.as_slice()))
        .collect();
    let mut visiting = BTreeSet::new();
    let mut visited = BTreeSet::new();
    for step in steps {
        if !visit(&step.id, &dependencies, &mut visiting, &mut visited) {
            return Err(GoalExecutionError::InvalidPlan(
                "Plan dependency graph contains a cycle".into(),
            ));
        }
    }
    Ok(())
}

fn validate_unique_state_ids(state: &GoalExecutionState) -> Result<(), GoalExecutionError> {
    let mut attempt_ids = BTreeSet::new();
    let mut invocation_ids = BTreeSet::new();
    for attempt in &state.execution_attempts {
        if !attempt_ids.insert(&attempt.id) {
            return Err(GoalExecutionError::DuplicateIdentifier(
                attempt.id.to_string(),
            ));
        }
        if !invocation_ids.insert(&attempt.invocation.invocation_id) {
            return Err(GoalExecutionError::DuplicateIdentifier(
                attempt.invocation.invocation_id.to_string(),
            ));
        }
        attempt
            .invocation
            .validate()
            .map_err(GoalExecutionError::InvalidDefinition)?;
        if attempt.invocation.goal_id != state.id
            || attempt.invocation.step_id != attempt.step_id
            || attempt.invocation.attempt_id != attempt.id
        {
            return Err(GoalExecutionError::InvalidDefinition(
                "Execution attempt bindings are inconsistent".into(),
            ));
        }
    }
    let mut evidence_ids = BTreeSet::new();
    for evidence in &state.evidence {
        if !evidence_ids.insert(&evidence.id) {
            return Err(GoalExecutionError::DuplicateIdentifier(
                evidence.id.to_string(),
            ));
        }
    }
    let mut blocker_ids = BTreeSet::new();
    for blocker in &state.blockers {
        if !blocker_ids.insert(&blocker.id) {
            return Err(GoalExecutionError::DuplicateIdentifier(
                blocker.id.to_string(),
            ));
        }
    }
    Ok(())
}

fn ensure_goal_can_execute(state: &GoalExecutionState) -> Result<(), GoalExecutionError> {
    ensure_goal_not_terminal(state)?;
    if state.plan.is_none() {
        return Err(GoalExecutionError::InvalidTransition(
            "Goal must have a committed plan before execution".into(),
        ));
    }
    if state
        .blockers
        .iter()
        .any(|blocker| blocker.active && blocker.code == "retry_material_change_required")
    {
        return Err(GoalExecutionError::MaterialChangeRequired(
            "Retryable failure requires a recorded material change before execution".into(),
        ));
    }
    if state.blockers.iter().any(|blocker| blocker.active) {
        return Err(GoalExecutionError::InvalidTransition(
            "Goal cannot execute while active blockers remain".into(),
        ));
    }
    Ok(())
}

fn ensure_goal_not_terminal(state: &GoalExecutionState) -> Result<(), GoalExecutionError> {
    if state.status.is_terminal() {
        return Err(GoalExecutionError::InvalidTransition(format!(
            "Goal '{}' is terminal in {:?}",
            state.id, state.status
        )));
    }
    Ok(())
}

fn ensure_goal_not_terminal_unless_completed(
    state: &GoalExecutionState,
) -> Result<(), GoalExecutionError> {
    if matches!(state.status, GoalStatus::Failed | GoalStatus::Cancelled) {
        return Err(GoalExecutionError::InvalidTransition(format!(
            "Goal '{}' is terminal in {:?}",
            state.id, state.status
        )));
    }
    Ok(())
}

fn step_index(state: &GoalExecutionState, step_id: &StepId) -> Result<usize, GoalExecutionError> {
    state
        .plan
        .as_ref()
        .and_then(|plan| plan.steps.iter().position(|step| step.id == *step_id))
        .ok_or_else(|| GoalExecutionError::StepNotFound(step_id.clone()))
}

fn step_ref<'a>(
    state: &'a GoalExecutionState,
    step_id: &StepId,
) -> Result<&'a GoalStep, GoalExecutionError> {
    let index = step_index(state, step_id)?;
    Ok(&state.plan.as_ref().expect("step index checked").steps[index])
}

fn step_mut<'a>(
    state: &'a mut GoalExecutionState,
    step_id: &StepId,
) -> Result<&'a mut GoalStep, GoalExecutionError> {
    let index = step_index(state, step_id)?;
    Ok(&mut state.plan.as_mut().expect("step index checked").steps[index])
}

fn execution_attempt_index(
    state: &GoalExecutionState,
    attempt_id: &AttemptId,
) -> Result<usize, GoalExecutionError> {
    state
        .execution_attempts
        .iter()
        .position(|attempt| attempt.id == *attempt_id)
        .ok_or_else(|| GoalExecutionError::AttemptNotFound(attempt_id.clone()))
}

fn invocation_attempt_index(
    state: &GoalExecutionState,
    invocation_id: &InvocationId,
) -> Result<usize, GoalExecutionError> {
    state
        .execution_attempts
        .iter()
        .position(|attempt| attempt.invocation.invocation_id == *invocation_id)
        .ok_or_else(|| GoalExecutionError::InvocationNotFound(invocation_id.clone()))
}

fn ensure_criteria_satisfied(
    criteria: &[SuccessCriterion],
    evidence: &[EvidenceRecord],
    step_id: Option<&StepId>,
    attempt_id: Option<&AttemptId>,
) -> Result<(), GoalExecutionError> {
    let missing: Vec<String> = criteria
        .iter()
        .filter(|criterion| {
            !evidence.iter().any(|record| {
                record.step_id.as_ref() == step_id
                    && record.attempt_id.as_ref() == attempt_id
                    && record.satisfies(criterion)
            })
        })
        .map(|criterion| criterion.id.to_string())
        .collect();
    if missing.is_empty() {
        Ok(())
    } else {
        Err(GoalExecutionError::EvidenceMissing(missing))
    }
}

fn validate_completed_goal_state(state: &GoalExecutionState) -> Result<(), GoalExecutionError> {
    let completed_at = state.completed_at_unix_ms.ok_or_else(|| {
        GoalExecutionError::InvalidDefinition(format!(
            "Completed goal '{}' has no completion timestamp",
            state.id
        ))
    })?;
    if state.next_action.is_some() {
        return Err(GoalExecutionError::InvalidDefinition(format!(
            "Completed goal '{}' still has a next action",
            state.id
        )));
    }
    if state.blockers.iter().any(|blocker| blocker.active) {
        return Err(GoalExecutionError::InvalidDefinition(format!(
            "Completed goal '{}' still has an active blocker",
            state.id
        )));
    }
    let plan = state.plan.as_ref().ok_or_else(|| {
        GoalExecutionError::InvalidDefinition(format!(
            "Completed goal '{}' has no durable plan",
            state.id
        ))
    })?;
    for step in &plan.steps {
        if step.status != StepStatus::Completed {
            return Err(GoalExecutionError::InvalidDefinition(format!(
                "Completed goal '{}' contains incomplete step '{}'",
                state.id, step.id
            )));
        }
        let step_completed_at = step.completed_at_unix_ms.ok_or_else(|| {
            GoalExecutionError::InvalidDefinition(format!(
                "Completed step '{}' has no completion timestamp",
                step.id
            ))
        })?;
        if step_completed_at > completed_at {
            return Err(GoalExecutionError::InvalidDefinition(format!(
                "Completed step '{}' postdates goal completion",
                step.id
            )));
        }
        let attempt_id = step.current_attempt_id.as_ref().ok_or_else(|| {
            GoalExecutionError::InvalidDefinition(format!(
                "Completed step '{}' has no verified current attempt",
                step.id
            ))
        })?;
        let attempt = state
            .execution_attempts
            .iter()
            .find(|attempt| attempt.id == *attempt_id && attempt.step_id == step.id)
            .ok_or_else(|| {
                GoalExecutionError::InvalidDefinition(format!(
                    "Completed step '{}' has no matching durable attempt",
                    step.id
                ))
            })?;
        if attempt.status != AttemptStatus::Verified
            || attempt
                .completed_at_unix_ms
                .is_none_or(|attempt_completed_at| attempt_completed_at > step_completed_at)
        {
            return Err(GoalExecutionError::InvalidDefinition(format!(
                "Completed step '{}' does not reference a timestamped verified attempt",
                step.id
            )));
        }
        ensure_criteria_satisfied(
            &step.success_criteria,
            &state.evidence,
            Some(&step.id),
            Some(attempt_id),
        )
        .map_err(|error| {
            GoalExecutionError::InvalidDefinition(format!(
                "Completed step '{}' lacks direct verified criterion evidence: {error}",
                step.id
            ))
        })?;
    }
    ensure_criteria_satisfied(&state.success_criteria, &state.evidence, None, None).map_err(
        |error| {
            GoalExecutionError::InvalidDefinition(format!(
                "Completed goal '{}' lacks direct verified criterion evidence: {error}",
                state.id
            ))
        },
    )?;
    if state
        .evidence
        .iter()
        .filter(|evidence| evidence.verdict == EvidenceVerdict::Verified)
        .any(|evidence| evidence.recorded_at_unix_ms > completed_at)
    {
        return Err(GoalExecutionError::InvalidDefinition(format!(
            "Completed goal '{}' contains completion evidence recorded after completion",
            state.id
        )));
    }
    Ok(())
}

fn validate_tool_evidence_source(
    evidence: &EvidenceRecord,
    attempt: &ExecutionAttempt,
) -> Result<(), GoalExecutionError> {
    if let EvidenceSource::Tool {
        tool_id,
        tool_version,
        invocation_id,
    } = &evidence.source
        && (tool_id != &attempt.invocation.action.tool_id
            || tool_version != &attempt.invocation.action.tool_version
            || invocation_id != &attempt.invocation.invocation_id)
    {
        return Err(GoalExecutionError::EvidenceRejected(
            "Tool evidence source does not match the attempted invocation".into(),
        ));
    }
    Ok(())
}

fn failure_is_retryable(failure: &ExecutionFailure, action: &ToolAction) -> bool {
    failure.retryable
        && (action.retry_policy.retryable_failure_codes.is_empty()
            || action
                .retry_policy
                .retryable_failure_codes
                .iter()
                .any(|code| code == &failure.code))
}

fn record_failed_attempt(
    state: &mut GoalExecutionState,
    attempt_index: usize,
    failure: ExecutionFailure,
    now_unix_ms: u64,
) -> Result<(), GoalExecutionError> {
    let attempt = &state.execution_attempts[attempt_index];
    let failed = FailedApproach {
        goal_id: state.id.clone(),
        step_id: attempt.step_id.clone(),
        attempt_id: attempt.id.clone(),
        approach_fingerprint: attempt.approach_fingerprint.clone(),
        failure: failure.clone(),
        recorded_at_unix_ms: now_unix_ms,
    };
    let step_id = attempt.step_id.clone();
    let attempt_id = attempt.id.clone();
    let action = attempt.invocation.action.clone();
    if state
        .failed_approaches
        .iter()
        .any(|existing| existing.attempt_id == attempt_id)
    {
        return Err(GoalExecutionError::DuplicateIdentifier(
            attempt_id.to_string(),
        ));
    }
    state.failed_approaches.push(failed);
    let step_index = step_index(state, &step_id)?;
    let exhausted = {
        let step = &state.plan.as_ref().expect("step checked").steps[step_index];
        step.attempt_ids.len() >= usize::from(step.max_attempts)
            || state.attempts >= state.max_attempts
    };
    state.plan.as_mut().expect("step checked").steps[step_index].status = StepStatus::Failed;
    if exhausted {
        let blocker_id = BlockerId(attempt_id.0.clone());
        ensure_unique_blocker_id(state, &blocker_id)?;
        state.blockers.push(BlockerRecord {
            id: blocker_id,
            goal_id: state.id.clone(),
            step_id: Some(step_id),
            category: BlockerCategory::Technical,
            code: "attempts_exhausted".into(),
            message: failure.message,
            required_action: "Revise the plan or increase its explicit bounded attempt budget"
                .into(),
            active: true,
            created_at_unix_ms: now_unix_ms,
            resolved_at_unix_ms: None,
        });
        state.status = GoalStatus::Failed;
    } else if !failure_is_retryable(&failure, &action) {
        let blocker_id = BlockerId(attempt_id.0.clone());
        ensure_unique_blocker_id(state, &blocker_id)?;
        state.blockers.push(BlockerRecord {
            id: blocker_id,
            goal_id: state.id.clone(),
            step_id: Some(step_id),
            category: blocker_category_for_failure(failure.category.clone()),
            code: failure.code,
            message: failure.message,
            required_action: "Resolve the boundary and commit a revised authorized plan".into(),
            active: true,
            created_at_unix_ms: now_unix_ms,
            resolved_at_unix_ms: None,
        });
        state.plan.as_mut().expect("step checked").steps[step_index].status = StepStatus::Blocked;
        state.status = GoalStatus::Blocked;
    } else {
        // A retryable failure still pauses until a materially different
        // context or strategy is recorded. It is never represented as active
        // execution with no runnable action.
        let blocker_id = BlockerId(attempt_id.0.clone());
        ensure_unique_blocker_id(state, &blocker_id)?;
        state.blockers.push(BlockerRecord {
            id: blocker_id,
            goal_id: state.id.clone(),
            step_id: Some(step_id),
            category: blocker_category_for_failure(failure.category.clone()),
            code: "retry_material_change_required".into(),
            message: failure.message,
            required_action: retry_owner_action(failure.category).into(),
            active: true,
            created_at_unix_ms: now_unix_ms,
            resolved_at_unix_ms: None,
        });
        state.status = GoalStatus::Blocked;
    }
    Ok(())
}

fn retry_owner_action(category: FailureCategory) -> &'static str {
    match category {
        FailureCategory::Input => {
            "Correct the failed input and retry with a new context fingerprint"
        }
        FailureCategory::Permission | FailureCategory::Authentication => {
            "Renew the required permission or credential and retry with a new context fingerprint"
        }
        FailureCategory::Dependency => {
            "Repair or replace the failed dependency and retry with a new context fingerprint"
        }
        FailureCategory::Network => {
            "Confirm the network state materially changed and retry with a new context fingerprint"
        }
        FailureCategory::ApplicationState => {
            "Change the application state and retry with a new context fingerprint"
        }
        FailureCategory::Verification => {
            "Use new direct evidence or a different verifier strategy before retrying"
        }
        FailureCategory::Timeout => {
            "Change the environment, timeout, or tool strategy before retrying"
        }
        FailureCategory::Environment
        | FailureCategory::ToolUnavailable
        | FailureCategory::Cancelled
        | FailureCategory::Unknown => {
            "Change the environment, tool, or strategy and retry with a new context fingerprint"
        }
    }
}

fn blocker_category_for_failure(category: FailureCategory) -> BlockerCategory {
    match category {
        FailureCategory::Permission | FailureCategory::Authentication => {
            BlockerCategory::Permission
        }
        FailureCategory::Dependency => BlockerCategory::Dependency,
        FailureCategory::Verification => BlockerCategory::Verification,
        FailureCategory::Cancelled => BlockerCategory::Cancelled,
        FailureCategory::Input
        | FailureCategory::Environment
        | FailureCategory::ToolUnavailable
        | FailureCategory::Network
        | FailureCategory::ApplicationState
        | FailureCategory::Timeout
        | FailureCategory::Unknown => BlockerCategory::Technical,
    }
}

fn ensure_unique_blocker_id(
    state: &GoalExecutionState,
    blocker_id: &BlockerId,
) -> Result<(), GoalExecutionError> {
    if state
        .blockers
        .iter()
        .any(|blocker| blocker.id == *blocker_id)
    {
        Err(GoalExecutionError::DuplicateIdentifier(
            blocker_id.to_string(),
        ))
    } else {
        Ok(())
    }
}

fn dependencies_completed(state: &GoalExecutionState, step_id: &StepId) -> bool {
    let Some(plan) = &state.plan else {
        return false;
    };
    let Some(step) = plan.steps.iter().find(|step| step.id == *step_id) else {
        return false;
    };
    step.depends_on.iter().all(|dependency| {
        plan.steps.iter().any(|candidate| {
            candidate.id == *dependency && candidate.status == StepStatus::Completed
        })
    })
}

fn refresh_ready_steps(state: &mut GoalExecutionState) {
    let Some(plan) = &state.plan else {
        return;
    };
    let completed: BTreeSet<_> = plan
        .steps
        .iter()
        .filter(|step| step.status == StepStatus::Completed)
        .map(|step| step.id.clone())
        .collect();
    let plan = state.plan.as_mut().expect("plan checked");
    for step in &mut plan.steps {
        if step.status == StepStatus::Pending
            && step
                .depends_on
                .iter()
                .all(|dependency| completed.contains(dependency))
        {
            step.status = StepStatus::Ready;
        }
    }
}

fn refresh_goal_status(
    state: &mut GoalExecutionState,
    now_unix_ms: u64,
) -> Result<(), GoalExecutionError> {
    state.updated_at_unix_ms = now_unix_ms;
    if state.blockers.iter().any(|blocker| blocker.active) {
        state.status = GoalStatus::Blocked;
        return Ok(());
    }
    let Some(plan) = &state.plan else {
        if state.status != GoalStatus::Queued {
            state.status = GoalStatus::Planning;
        }
        return Ok(());
    };
    if plan
        .steps
        .iter()
        .all(|step| step.status == StepStatus::Completed)
    {
        if state.success_criteria.is_empty() {
            state.status = GoalStatus::Completed;
            state.completed_at_unix_ms = Some(now_unix_ms);
            state.next_action = None;
        } else {
            state.status = GoalStatus::Verifying;
        }
    } else if plan
        .steps
        .iter()
        .any(|step| step.status == StepStatus::AwaitingApproval)
    {
        state.status = GoalStatus::AwaitingApproval;
    } else if plan
        .steps
        .iter()
        .any(|step| step.status == StepStatus::Interrupted)
    {
        state.status = GoalStatus::Blocked;
    } else if plan
        .steps
        .iter()
        .any(|step| step.status == StepStatus::Verifying)
    {
        state.status = GoalStatus::Verifying;
    } else {
        state.status = GoalStatus::Executing;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use eevee_actions::{
        EvidenceBasis, EvidenceConfidence, EvidenceExpectation, EvidenceId, EvidenceKind,
        EvidenceReference, EvidenceValue, EvidenceVerificationResult, IdempotencyBehavior,
        ToolAuditBehavior, ToolAvailability, ToolRetryPolicy, ToolRisk, ToolVerificationMethod,
        VerifierReference,
    };

    fn id<T>(value: &str, constructor: impl FnOnce(String) -> Result<T, String>) -> T {
        constructor(value.into()).unwrap()
    }

    fn goal_id(value: &str) -> GoalId {
        id(value, GoalId::new)
    }

    fn step_id(value: &str) -> StepId {
        id(value, StepId::new)
    }

    fn attempt_id(value: &str) -> AttemptId {
        id(value, AttemptId::new)
    }

    fn invocation_id(value: &str) -> InvocationId {
        id(value, InvocationId::new)
    }

    fn criterion(id_value: &str) -> SuccessCriterion {
        SuccessCriterion {
            id: id(id_value, eevee_actions::CriterionId::new),
            description: format!("Verify {id_value}"),
            evidence_kind: EvidenceKind::RuntimeState,
            verifier: VerifierReference {
                id: "runtime-state".into(),
                version: "1".into(),
            },
            expectation: EvidenceExpectation::JsonEquals {
                expected: serde_json::json!({"ready": true}),
            },
        }
    }

    fn action(
        name: &str,
        approval_requirement: ApprovalRequirement,
        interruption_policy: InterruptionPolicy,
        max_attempts: u8,
    ) -> ToolAction {
        ToolAction {
            tool_id: format!("eevee.{name}"),
            tool_version: "1.0.0".into(),
            tool_name: format!("runtime__{name}"),
            server: "runtime".into(),
            arguments: serde_json::json!({}),
            permission_scope: "runtime:test".into(),
            risk: ToolRisk::Low,
            approval_requirement,
            idempotency: IdempotencyBehavior::Natural,
            idempotency_key: None,
            timeout_ms: 1_000,
            retry_policy: ToolRetryPolicy {
                max_attempts,
                backoff_ms: 0,
                requires_material_change: true,
                retryable_failure_codes: vec!["retryable".into(), "verification_failed".into()],
            },
            verification: ToolVerificationMethod::RuntimeState {
                field: "ready".into(),
                expected: "true".into(),
            },
            audit_behavior: ToolAuditBehavior::MetadataOnly,
            availability: ToolAvailability::Available,
            interruption_policy,
        }
    }

    fn definition(goal: &str, max_attempts: u16) -> GoalDefinition {
        GoalDefinition {
            id: goal_id(goal),
            owner_request: "Please finish this goal and verify it".into(),
            objective: "Finish the durable goal".into(),
            owner: "owner".into(),
            correlation_id: format!("correlation-{goal}"),
            max_attempts,
            success_criteria: vec![criterion("goal-verified")],
        }
    }

    fn step(
        id_value: &str,
        dependencies: &[&str],
        action: ToolAction,
        max_attempts: u16,
    ) -> PlannedGoalStep {
        PlannedGoalStep {
            id: step_id(id_value),
            objective: format!("Execute {id_value}"),
            depends_on: dependencies.iter().map(|value| step_id(value)).collect(),
            action,
            success_criteria: vec![criterion(&format!("{id_value}-verified"))],
            max_attempts,
        }
    }

    fn success_receipt(invocation: &ToolInvocation, completed_at: u64) -> ToolInvocationReceipt {
        ToolInvocationReceipt {
            invocation_id: invocation.invocation_id.clone(),
            outcome: ToolInvocationOutcome::Succeeded,
            output: Some(serde_json::json!({"accepted": true})),
            failure: None,
            started_at_unix_ms: invocation.requested_at_unix_ms,
            completed_at_unix_ms: completed_at,
            provider_receipt_id: Some(format!("receipt-{}", invocation.invocation_id)),
        }
    }

    fn failed_receipt(invocation: &ToolInvocation, completed_at: u64) -> ToolInvocationReceipt {
        ToolInvocationReceipt {
            invocation_id: invocation.invocation_id.clone(),
            outcome: ToolInvocationOutcome::Failed,
            output: None,
            failure: Some(ExecutionFailure {
                category: FailureCategory::Environment,
                code: "retryable".into(),
                message: "Dependency was not ready".into(),
                retryable: true,
            }),
            started_at_unix_ms: invocation.requested_at_unix_ms,
            completed_at_unix_ms: completed_at,
            provider_receipt_id: None,
        }
    }

    fn evidence(
        goal: &GoalId,
        step: &StepId,
        attempt: &AttemptId,
        criterion: &SuccessCriterion,
        id_value: &str,
        at: u64,
    ) -> EvidenceRecord {
        EvidenceRecord {
            id: id(id_value, EvidenceId::new),
            goal_id: goal.clone(),
            step_id: Some(step.clone()),
            attempt_id: Some(attempt.clone()),
            criterion_id: criterion.id.clone(),
            evidence_kind: criterion.evidence_kind.clone(),
            verifier: criterion.verifier.clone(),
            source: EvidenceSource::Runtime {
                component: "runtime".into(),
                snapshot_id: format!("snapshot-{id_value}"),
            },
            value: EvidenceValue::Json {
                value: serde_json::json!({"ready": true}),
            },
            basis: EvidenceBasis::Direct,
            confidence: EvidenceConfidence {
                basis_points: 10_000,
                rationale: "Direct runtime snapshot".into(),
            },
            references: vec![EvidenceReference::Application {
                application_id: "com.eevee.desktop".into(),
                state_reference: format!("snapshot-{id_value}"),
            }],
            observed_tool_result_summary: "The runtime snapshot reported ready".into(),
            verdict: EvidenceVerdict::Verified,
            verification_result: EvidenceVerificationResult {
                verdict: EvidenceVerdict::Verified,
                summary: "The observed state exactly matched the expected JSON".into(),
                checked_at_unix_ms: at,
            },
            recorded_at_unix_ms: at,
            rejection_reason: None,
        }
    }

    fn goal_evidence(goal: &GoalId, criterion: &SuccessCriterion, at: u64) -> EvidenceRecord {
        EvidenceRecord {
            id: id("goal-evidence", EvidenceId::new),
            goal_id: goal.clone(),
            step_id: None,
            attempt_id: None,
            criterion_id: criterion.id.clone(),
            evidence_kind: criterion.evidence_kind.clone(),
            verifier: criterion.verifier.clone(),
            source: EvidenceSource::Runtime {
                component: "goal-execution".into(),
                snapshot_id: format!("goal-snapshot-{at}"),
            },
            value: EvidenceValue::Json {
                value: serde_json::json!({"ready": true}),
            },
            basis: EvidenceBasis::Direct,
            confidence: EvidenceConfidence {
                basis_points: 10_000,
                rationale: "All planned steps have direct verified evidence".into(),
            },
            references: vec![EvidenceReference::Application {
                application_id: "com.eevee.desktop".into(),
                state_reference: format!("goal-snapshot-{at}"),
            }],
            observed_tool_result_summary: "All planned steps completed with direct evidence".into(),
            verdict: EvidenceVerdict::Verified,
            verification_result: EvidenceVerificationResult {
                verdict: EvidenceVerdict::Verified,
                summary: "The goal-level criterion was verified after every planned step".into(),
                checked_at_unix_ms: at,
            },
            recorded_at_unix_ms: at,
            rejection_reason: None,
        }
    }

    fn completed_single_step_service(goal_name: &str) -> (GoalExecutionService, GoalId, StepId) {
        let mut service = GoalExecutionService::new();
        let goal = goal_id(goal_name);
        let step = step_id("completed-step");
        service.create_goal(definition(goal_name, 1), 1).unwrap();
        service.start_planning(&goal, 2).unwrap();
        service
            .commit_plan(
                &goal,
                vec![self::step(
                    "completed-step",
                    &[],
                    action(
                        "complete",
                        ApprovalRequirement::Never,
                        InterruptionPolicy::VerifyBeforeResume,
                        1,
                    ),
                    1,
                )],
                2,
            )
            .unwrap();
        let attempt = attempt_id("completed-attempt");
        let invocation = service
            .begin_step(
                &goal,
                &step,
                attempt.clone(),
                invocation_id("completed-invocation"),
                "completion-context",
                3,
            )
            .unwrap();
        service
            .record_tool_receipt(&goal, success_receipt(&invocation, 4), 4)
            .unwrap();
        let step_criterion = service.goal(&goal).unwrap().plan.as_ref().unwrap().steps[0]
            .success_criteria[0]
            .clone();
        service
            .record_evidence(evidence(
                &goal,
                &step,
                &attempt,
                &step_criterion,
                "completed-step-evidence",
                5,
            ))
            .unwrap();
        service.verify_step(&goal, &step, &attempt, 6).unwrap();
        let goal_criterion = service.goal(&goal).unwrap().success_criteria[0].clone();
        service
            .record_evidence(goal_evidence(&goal, &goal_criterion, 7))
            .unwrap();
        service.verify_goal(&goal, 8).unwrap();
        (service, goal, step)
    }

    #[test]
    fn queued_goal_can_pause_resume_and_round_trip() {
        let mut service = GoalExecutionService::new();
        let goal = goal_id("goal-paused-queued");
        let blocker = id("goal-paused-queued.owner-pause-1", BlockerId::new);
        service
            .create_goal(definition("goal-paused-queued", 1), 1)
            .unwrap();
        service
            .pause_goal(&goal, blocker.clone(), "Owner paused", 2)
            .unwrap();
        let paused = service.goal(&goal).unwrap();
        assert_eq!(paused.status, GoalStatus::Blocked);
        assert_eq!(paused.paused_from_status, Some(GoalStatus::Queued));
        service.validate_durable_state().unwrap();
        let mut restored: GoalExecutionService =
            serde_json::from_str(&serde_json::to_string(&service).unwrap()).unwrap();
        restored.validate_durable_state().unwrap();
        assert!(
            restored
                .resume_paused_goal(&goal, &blocker, 3)
                .unwrap()
                .is_empty()
        );
        assert_eq!(restored.goal(&goal).unwrap().status, GoalStatus::Queued);
        assert_eq!(restored.goal(&goal).unwrap().paused_from_status, None);
    }

    #[test]
    fn executing_goal_pause_resumes_through_interruption_policy() {
        let mut service = GoalExecutionService::new();
        let goal = goal_id("goal-paused-executing");
        let step = step_id("pause-step");
        let blocker = id("goal-paused-executing.owner-pause-1", BlockerId::new);
        service
            .create_goal(definition("goal-paused-executing", 1), 1)
            .unwrap();
        service.start_planning(&goal, 2).unwrap();
        service
            .commit_plan(
                &goal,
                vec![self::step(
                    "pause-step",
                    &[],
                    action(
                        "pause",
                        ApprovalRequirement::Never,
                        InterruptionPolicy::VerifyBeforeResume,
                        1,
                    ),
                    1,
                )],
                3,
            )
            .unwrap();
        service
            .begin_step(
                &goal,
                &step,
                attempt_id("pause-attempt"),
                invocation_id("pause-invocation"),
                "context",
                4,
            )
            .unwrap();
        service
            .pause_goal(&goal, blocker.clone(), "Owner paused", 5)
            .unwrap();
        assert_eq!(
            service.goal(&goal).unwrap().plan.as_ref().unwrap().steps[0].status,
            StepStatus::Interrupted
        );
        assert_eq!(
            service.resume_paused_goal(&goal, &blocker, 6).unwrap(),
            vec![InterruptionRecoveryDisposition::VerifyBeforeResume]
        );
        let resumed = service.goal(&goal).unwrap();
        assert_eq!(resumed.status, GoalStatus::Verifying);
        assert_eq!(
            resumed.plan.as_ref().unwrap().steps[0].status,
            StepStatus::Verifying
        );
        service.validate_durable_state().unwrap();
    }

    #[test]
    fn cancelling_a_paused_goal_resolves_owner_pause_blocker() {
        let mut service = GoalExecutionService::new();
        let goal = goal_id("goal-paused-cancelled");
        let blocker = id("goal-paused-cancelled.owner-pause-1", BlockerId::new);
        service
            .create_goal(definition("goal-paused-cancelled", 1), 1)
            .unwrap();
        service
            .pause_goal(&goal, blocker, "Owner paused", 2)
            .unwrap();
        service.cancel_goal(&goal, "Owner cancelled", 3).unwrap();
        let cancelled = service.goal(&goal).unwrap();
        assert_eq!(cancelled.status, GoalStatus::Cancelled);
        assert_eq!(cancelled.paused_from_status, None);
        assert!(cancelled.blockers.iter().all(|blocker| !blocker.active));
        service.validate_durable_state().unwrap();
    }

    #[test]
    fn successful_receipts_do_not_complete_without_exact_evidence() {
        let mut service = GoalExecutionService::new();
        let goal = goal_id("goal-success");
        let first = step_id("first");
        let second = step_id("second");
        service
            .create_goal(definition("goal-success", 3), 1)
            .unwrap();
        service.start_planning(&goal, 2).unwrap();
        service
            .commit_plan(
                &goal,
                vec![
                    step(
                        "first",
                        &[],
                        action(
                            "inspect",
                            ApprovalRequirement::Never,
                            InterruptionPolicy::VerifyBeforeResume,
                            2,
                        ),
                        2,
                    ),
                    step(
                        "second",
                        &["first"],
                        action(
                            "confirm",
                            ApprovalRequirement::Never,
                            InterruptionPolicy::VerifyBeforeResume,
                            1,
                        ),
                        1,
                    ),
                ],
                2,
            )
            .unwrap();
        let first_invocation = service
            .begin_step(
                &goal,
                &first,
                attempt_id("attempt-1"),
                invocation_id("invocation-1"),
                "context-1",
                3,
            )
            .unwrap();
        service
            .record_tool_receipt(&goal, success_receipt(&first_invocation, 4), 4)
            .unwrap();
        assert_eq!(service.goal(&goal).unwrap().status, GoalStatus::Verifying);
        assert_eq!(
            service
                .verify_step(&goal, &first, &attempt_id("attempt-1"), 5)
                .unwrap_err(),
            GoalExecutionError::EvidenceMissing(vec!["first-verified".into()])
        );

        let first_criterion = service.goal(&goal).unwrap().plan.as_ref().unwrap().steps[0]
            .success_criteria[0]
            .clone();
        let mut wrong = evidence(
            &goal,
            &first,
            &attempt_id("attempt-1"),
            &first_criterion,
            "evidence-wrong",
            5,
        );
        wrong.verifier.version = "wrong".into();
        assert!(matches!(
            service.record_evidence(wrong),
            Err(GoalExecutionError::EvidenceRejected(_))
        ));
        service
            .record_evidence(evidence(
                &goal,
                &first,
                &attempt_id("attempt-1"),
                &first_criterion,
                "evidence-first",
                6,
            ))
            .unwrap();
        service
            .verify_step(&goal, &first, &attempt_id("attempt-1"), 7)
            .unwrap();
        let state = service.goal(&goal).unwrap();
        assert_eq!(state.status, GoalStatus::Executing);
        assert_eq!(step_ref(state, &second).unwrap().status, StepStatus::Ready);

        let second_invocation = service
            .begin_step(
                &goal,
                &second,
                attempt_id("attempt-2"),
                invocation_id("invocation-2"),
                "context-2",
                8,
            )
            .unwrap();
        service
            .record_tool_receipt(&goal, success_receipt(&second_invocation, 9), 9)
            .unwrap();
        let second_criterion = service.goal(&goal).unwrap().plan.as_ref().unwrap().steps[1]
            .success_criteria[0]
            .clone();
        service
            .record_evidence(evidence(
                &goal,
                &second,
                &attempt_id("attempt-2"),
                &second_criterion,
                "evidence-second",
                10,
            ))
            .unwrap();
        service
            .verify_step(&goal, &second, &attempt_id("attempt-2"), 11)
            .unwrap();
        assert_eq!(service.goal(&goal).unwrap().status, GoalStatus::Verifying);
        let goal_criterion = service.goal(&goal).unwrap().success_criteria[0].clone();
        service
            .record_evidence(goal_evidence(&goal, &goal_criterion, 12))
            .unwrap();
        service.verify_goal(&goal, 13).unwrap();
        assert_eq!(service.goal(&goal).unwrap().status, GoalStatus::Completed);
    }

    #[test]
    fn retries_are_bounded_and_require_a_materially_changed_approach() {
        let mut service = GoalExecutionService::new();
        let goal = goal_id("goal-retry");
        let step_id = step_id("retry-step");
        let original_action = action(
            "retry",
            ApprovalRequirement::Never,
            InterruptionPolicy::VerifyBeforeResume,
            2,
        );
        service.create_goal(definition("goal-retry", 2), 1).unwrap();
        service.start_planning(&goal, 2).unwrap();
        service
            .commit_plan(
                &goal,
                vec![step("retry-step", &[], original_action.clone(), 2)],
                2,
            )
            .unwrap();
        let first = service
            .begin_step(
                &goal,
                &step_id,
                attempt_id("retry-attempt-1"),
                invocation_id("retry-invocation-1"),
                "same-context",
                3,
            )
            .unwrap();
        service
            .record_tool_receipt(&goal, failed_receipt(&first, 4), 4)
            .unwrap();
        let retry_blocker = service
            .goal(&goal)
            .unwrap()
            .blockers
            .iter()
            .find(|blocker| blocker.code == "retry_material_change_required")
            .unwrap();
        assert!(retry_blocker.active);
        assert!(retry_blocker.required_action.contains("retry"));
        assert!(
            retry_blocker
                .required_action
                .contains("context fingerprint")
        );
        assert!(matches!(
            service.begin_step(
                &goal,
                &step_id,
                attempt_id("unprepared"),
                invocation_id("unprepared"),
                "same-context",
                5,
            ),
            Err(GoalExecutionError::MaterialChangeRequired(_))
        ));
        assert!(matches!(
            service.prepare_retry(
                &goal,
                &step_id,
                GoalRetryRequest {
                    replacement_action: original_action.clone(),
                    context_fingerprint: "same-context".into(),
                    change_kind: MaterialChangeKind::NewContext,
                    change_description: "Claimed but unchanged".into(),
                    now_unix_ms: 5,
                },
            ),
            Err(GoalExecutionError::MaterialChangeRequired(_))
        ));
        service
            .prepare_retry(
                &goal,
                &step_id,
                GoalRetryRequest {
                    replacement_action: original_action,
                    context_fingerprint: "changed-context".into(),
                    change_kind: MaterialChangeKind::NewContext,
                    change_description: "Dependency state was refreshed".into(),
                    now_unix_ms: 6,
                },
            )
            .unwrap();
        let retry_blocker = service
            .goal(&goal)
            .unwrap()
            .blockers
            .iter()
            .find(|blocker| blocker.code == "retry_material_change_required")
            .unwrap();
        assert!(!retry_blocker.active);
        assert_eq!(retry_blocker.resolved_at_unix_ms, Some(6));
        let second = service
            .begin_step(
                &goal,
                &step_id,
                attempt_id("retry-attempt-2"),
                invocation_id("retry-invocation-2"),
                "changed-context",
                7,
            )
            .unwrap();
        service
            .record_tool_receipt(&goal, failed_receipt(&second, 8), 8)
            .unwrap();
        let state = service.goal(&goal).unwrap();
        assert_eq!(state.status, GoalStatus::Failed);
        assert_eq!(state.attempts, 2);
        assert_eq!(state.failed_approaches.len(), 2);
        assert!(
            state
                .blockers
                .iter()
                .any(|blocker| { blocker.active && blocker.code == "attempts_exhausted" })
        );
    }

    #[test]
    fn successful_materially_changed_retry_leaves_retry_blocker_resolved() {
        let mut service = GoalExecutionService::new();
        let goal = goal_id("goal-retry-success");
        let step = step_id("retry-step");
        let retry_action = action(
            "retry",
            ApprovalRequirement::Never,
            InterruptionPolicy::VerifyBeforeResume,
            2,
        );
        service
            .create_goal(definition("goal-retry-success", 2), 1)
            .unwrap();
        service.start_planning(&goal, 2).unwrap();
        service
            .commit_plan(
                &goal,
                vec![self::step("retry-step", &[], retry_action.clone(), 2)],
                2,
            )
            .unwrap();
        let first = service
            .begin_step(
                &goal,
                &step,
                attempt_id("retry-success-attempt-1"),
                invocation_id("retry-success-invocation-1"),
                "failed-context",
                3,
            )
            .unwrap();
        service
            .record_tool_receipt(&goal, failed_receipt(&first, 4), 4)
            .unwrap();
        service
            .prepare_retry(
                &goal,
                &step,
                GoalRetryRequest {
                    replacement_action: retry_action,
                    context_fingerprint: "repaired-context".into(),
                    change_kind: MaterialChangeKind::RepairedDependency,
                    change_description: "The dependency health check now passes".into(),
                    now_unix_ms: 5,
                },
            )
            .unwrap();
        let second_attempt = attempt_id("retry-success-attempt-2");
        let second = service
            .begin_step(
                &goal,
                &step,
                second_attempt.clone(),
                invocation_id("retry-success-invocation-2"),
                "repaired-context",
                6,
            )
            .unwrap();
        service
            .record_tool_receipt(&goal, success_receipt(&second, 7), 7)
            .unwrap();
        let step_criterion = service.goal(&goal).unwrap().plan.as_ref().unwrap().steps[0]
            .success_criteria[0]
            .clone();
        service
            .record_evidence(evidence(
                &goal,
                &step,
                &second_attempt,
                &step_criterion,
                "retry-success-evidence",
                8,
            ))
            .unwrap();
        service
            .verify_step(&goal, &step, &second_attempt, 9)
            .unwrap();

        let state = service.goal(&goal).unwrap();
        let retry_blocker = state
            .blockers
            .iter()
            .find(|blocker| blocker.code == "retry_material_change_required")
            .unwrap();
        assert!(!retry_blocker.active);
        assert_eq!(retry_blocker.resolved_at_unix_ms, Some(5));
        assert_eq!(
            state.plan.as_ref().unwrap().steps[0].status,
            StepStatus::Completed
        );
    }

    #[test]
    fn interruption_recovery_preserves_attempt_and_requires_verification() {
        let mut service = GoalExecutionService::new();
        let goal = goal_id("goal-interrupt");
        let step = step_id("interrupt-step");
        service
            .create_goal(definition("goal-interrupt", 2), 1)
            .unwrap();
        service.start_planning(&goal, 2).unwrap();
        service
            .commit_plan(
                &goal,
                vec![self::step(
                    "interrupt-step",
                    &[],
                    action(
                        "interrupt",
                        ApprovalRequirement::Never,
                        InterruptionPolicy::VerifyBeforeResume,
                        2,
                    ),
                    2,
                )],
                2,
            )
            .unwrap();
        service
            .begin_step(
                &goal,
                &step,
                attempt_id("interrupt-attempt"),
                invocation_id("interrupt-invocation"),
                "context",
                3,
            )
            .unwrap();
        service
            .interrupt_goal(&goal, "Process restarted", 4)
            .unwrap();
        let disposition = service
            .recover_interrupted_step(&goal, &step, None, 5)
            .unwrap();
        assert_eq!(
            disposition,
            InterruptionRecoveryDisposition::VerifyBeforeResume
        );
        assert_eq!(service.goal(&goal).unwrap().attempts, 1);
        assert!(service.goal(&goal).unwrap().next_action.is_none());
        let scheduled = service.pending_recovery_verifications();
        assert_eq!(scheduled.len(), 1);
        assert_eq!(scheduled[0].goal_id, goal);
        assert_eq!(scheduled[0].step_id, step);
        assert_eq!(scheduled[0].attempt_id, attempt_id("interrupt-attempt"));
        let restored: GoalExecutionService =
            serde_json::from_str(&serde_json::to_string(&service).unwrap()).unwrap();
        restored.validate_durable_state().unwrap();
        assert_eq!(
            restored.pending_recovery_verifications(),
            scheduled,
            "verifier scheduling must survive restart"
        );

        let criterion = service.goal(&goal).unwrap().plan.as_ref().unwrap().steps[0]
            .success_criteria[0]
            .clone();
        service
            .record_evidence(evidence(
                &goal,
                &step,
                &attempt_id("interrupt-attempt"),
                &criterion,
                "interrupt-evidence",
                6,
            ))
            .unwrap();
        service
            .verify_step(&goal, &step, &attempt_id("interrupt-attempt"), 7)
            .unwrap();
        assert!(service.pending_recovery_verifications().is_empty());
        let goal_criterion = service.goal(&goal).unwrap().success_criteria[0].clone();
        service
            .record_evidence(goal_evidence(&goal, &goal_criterion, 8))
            .unwrap();
        service.verify_goal(&goal, 9).unwrap();
        assert_eq!(service.goal(&goal).unwrap().status, GoalStatus::Completed);
    }

    #[test]
    fn durable_validation_rejects_false_completed_states() {
        let (service, goal, step) = completed_single_step_service("goal-durable-completed");
        service.validate_durable_state().unwrap();

        let mut missing_goal_timestamp = service.clone();
        missing_goal_timestamp
            .goals
            .get_mut(&goal)
            .unwrap()
            .completed_at_unix_ms = None;
        assert!(matches!(
            missing_goal_timestamp.validate_durable_state(),
            Err(GoalExecutionError::InvalidDefinition(message))
                if message.contains("no completion timestamp")
        ));

        let mut incomplete_step = service.clone();
        incomplete_step
            .goals
            .get_mut(&goal)
            .unwrap()
            .plan
            .as_mut()
            .unwrap()
            .steps[0]
            .status = StepStatus::Failed;
        assert!(matches!(
            incomplete_step.validate_durable_state(),
            Err(GoalExecutionError::InvalidDefinition(message))
                if message.contains("incomplete step")
        ));

        let mut missing_step_timestamp = service.clone();
        missing_step_timestamp
            .goals
            .get_mut(&goal)
            .unwrap()
            .plan
            .as_mut()
            .unwrap()
            .steps[0]
            .completed_at_unix_ms = None;
        assert!(matches!(
            missing_step_timestamp.validate_durable_state(),
            Err(GoalExecutionError::InvalidDefinition(message))
                if message.contains("Completed step")
                    && message.contains("completion timestamp")
        ));

        let mut missing_step_evidence = service.clone();
        missing_step_evidence
            .goals
            .get_mut(&goal)
            .unwrap()
            .evidence
            .retain(|evidence| evidence.step_id.as_ref() != Some(&step));
        assert!(matches!(
            missing_step_evidence.validate_durable_state(),
            Err(GoalExecutionError::InvalidDefinition(message))
                if message.contains("direct verified criterion evidence")
        ));

        let mut missing_goal_evidence = service;
        missing_goal_evidence
            .goals
            .get_mut(&goal)
            .unwrap()
            .evidence
            .retain(|evidence| evidence.step_id.is_some());
        assert!(matches!(
            missing_goal_evidence.validate_durable_state(),
            Err(GoalExecutionError::InvalidDefinition(message))
                if message.contains("direct verified criterion evidence")
        ));
    }

    #[test]
    fn approval_is_bound_to_the_exact_action_and_cancellation_is_terminal() {
        let mut service = GoalExecutionService::new();
        let goal = goal_id("goal-approval");
        let step = step_id("approval-step");
        service
            .create_goal(definition("goal-approval", 1), 1)
            .unwrap();
        service.start_planning(&goal, 2).unwrap();
        service
            .commit_plan(
                &goal,
                vec![self::step(
                    "approval-step",
                    &[],
                    action(
                        "approval",
                        ApprovalRequirement::Always,
                        InterruptionPolicy::RenewApproval,
                        1,
                    ),
                    1,
                )],
                2,
            )
            .unwrap();
        assert_eq!(
            service
                .begin_step(
                    &goal,
                    &step,
                    attempt_id("approval-attempt"),
                    invocation_id("approval-invocation"),
                    "context",
                    3,
                )
                .unwrap_err(),
            GoalExecutionError::ApprovalRequired(step.clone())
        );
        service
            .await_step_approval(&goal, &step, "approval-1", Some(10), 4)
            .unwrap();
        service
            .resolve_step_approval(
                &goal,
                &step,
                "approval-1",
                ApprovalDecision::Approved,
                None,
                5,
            )
            .unwrap();
        service
            .begin_step(
                &goal,
                &step,
                attempt_id("approval-attempt"),
                invocation_id("approval-invocation"),
                "context",
                6,
            )
            .unwrap();
        service.cancel_goal(&goal, "Owner cancelled", 7).unwrap();
        assert_eq!(service.goal(&goal).unwrap().status, GoalStatus::Cancelled);
        assert!(matches!(
            service.resume_goal(&goal, 8),
            Err(GoalExecutionError::InvalidTransition(_))
        ));
    }

    #[test]
    fn plan_cycles_are_rejected_and_state_round_trips() {
        let mut service = GoalExecutionService::new();
        let goal = goal_id("goal-cycle");
        service.create_goal(definition("goal-cycle", 2), 1).unwrap();
        service.start_planning(&goal, 2).unwrap();
        assert!(matches!(
            service.commit_plan(
                &goal,
                vec![
                    step(
                        "a",
                        &["b"],
                        action(
                            "a",
                            ApprovalRequirement::Never,
                            InterruptionPolicy::VerifyBeforeResume,
                            1,
                        ),
                        1,
                    ),
                    step(
                        "b",
                        &["a"],
                        action(
                            "b",
                            ApprovalRequirement::Never,
                            InterruptionPolicy::VerifyBeforeResume,
                            1,
                        ),
                        1,
                    ),
                ],
                2,
            ),
            Err(GoalExecutionError::InvalidPlan(_))
        ));

        let encoded = serde_json::to_string(&service).unwrap();
        let decoded: GoalExecutionService = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, service);
        decoded.validate_durable_state().unwrap();
    }
}
