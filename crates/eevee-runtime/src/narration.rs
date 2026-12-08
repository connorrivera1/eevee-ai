//! First-person narration of work in progress.
//!
//! Narration is a *projection*, never a second source of truth. Every line is
//! derived from the durable [`GoalExecutionState`] the runtime already owns, so
//! Eevee cannot narrate work that did not happen. A completion line is
//! emitted only when a verified evidence record backs it, which keeps the
//! Constitution's rule that a successful tool invocation is not proof that the
//! owner's objective succeeded.
//!
//! The projection carries sanitized metadata only: goal and step identifiers,
//! the registered tool ID, the planner's own step objective, and timing. Tool
//! arguments, receipts, outputs, provider references, and approach
//! fingerprints never reach it.

use eevee_actions::{
    ApprovalDecision, ApprovalRequirement, BlockerRecord, EvidenceVerdict, GoalExecutionState,
    GoalStatus, GoalStep, StepStatus, ToolRisk,
};
use serde::Serialize;

pub const MAX_NARRATION_ENTRIES: usize = 12;
const MAX_NARRATION_DETAIL_CHARS: usize = 160;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NarrationKind {
    Planning,
    Working,
    Verifying,
    AwaitingApproval,
    Completed,
    Blocked,
    Failed,
    Cancelled,
}

impl NarrationKind {
    /// Live work the owner should see moving, as opposed to a settled outcome.
    pub fn is_active(self) -> bool {
        matches!(self, Self::Planning | Self::Working | Self::Verifying)
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct NarrationUiProjection {
    pub narration_id: String,
    pub goal_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub step_id: Option<String>,
    pub kind: NarrationKind,
    /// First-person and present-tense while the work is live.
    pub line: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub risk: Option<ToolRisk>,
    /// True when this line describes work held behind the canonical approval
    /// gate. Read-only and low-stakes work is false and proceeds on its own.
    pub approval_gated: bool,
    /// True only when a verified evidence record supports the claim. A
    /// completion line without this must never be rendered as success.
    pub evidence_backed: bool,
    pub active: bool,
    pub at_unix_ms: u64,
}

/// Present-tense phrasing for each registered tool the desktop executor
/// implements. Unknown tools fall back to their registered ID rather than
/// inventing a description of work Eevee cannot characterise.
fn tool_gerund(tool_id: &str) -> Option<&'static str> {
    match tool_id {
        "eevee.runtime.inspect" => Some("checking the runtime's current state"),
        "eevee.application.open" => Some("bringing up the application"),
        "eevee.briefing.present" => Some("putting the supporting view on screen"),
        "eevee.goal.write_artifact" => Some("writing that out"),
        "eevee.workspace.read_file" => Some("reading through the file"),
        "eevee.machine.read_file" => Some("reading that file on this Mac"),
        "eevee.machine.search_files" => Some("searching through those files"),
        "eevee.machine.list_directory" => Some("looking at what is in that directory"),
        "eevee.machine.list_processes" => Some("looking at what is running"),
        "eevee.machine.memory_pressure" => Some("checking memory pressure"),
        "eevee.machine.git_history" => Some("reading the repository's history"),
        "eevee.desktop.navigate" => Some("navigating to it"),
        "eevee.rankforge.publish" => Some("publishing it"),
        _ => None,
    }
}

fn bounded_detail(value: &str) -> Option<String> {
    let trimmed = value.trim().trim_end_matches(['.', '!', '?']).trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut detail = trimmed
        .chars()
        .take(MAX_NARRATION_DETAIL_CHARS)
        .collect::<String>();
    if trimmed.chars().count() > MAX_NARRATION_DETAIL_CHARS {
        detail.push('…');
    }
    Some(detail)
}

fn with_detail(lead: String, detail: Option<String>) -> String {
    match detail {
        Some(detail) => format!("{lead} — {detail}."),
        None => format!("{lead}."),
    }
}

fn active_step(goal: &GoalExecutionState) -> Option<&GoalStep> {
    let steps = goal.plan.as_ref().map(|plan| plan.steps.as_slice())?;
    steps
        .iter()
        .find(|step| {
            matches!(
                step.status,
                StepStatus::Executing | StepStatus::Verifying | StepStatus::AwaitingApproval
            )
        })
        .or_else(|| steps.iter().find(|step| step.status == StepStatus::Ready))
}

fn active_blocker(goal: &GoalExecutionState) -> Option<&BlockerRecord> {
    goal.blockers.iter().find(|blocker| blocker.active)
}

fn has_verified_evidence(goal: &GoalExecutionState) -> bool {
    goal.evidence
        .iter()
        .any(|record| record.verdict == EvidenceVerdict::Verified)
}

/// A step is gated when its registered contract demands approval and that
/// approval has not yet been granted. Read-only and low-stakes contracts are
/// never gated here; the registry, not narration, remains the authority.
fn approval_gated(step: Option<&GoalStep>) -> bool {
    let Some(step) = step else {
        return false;
    };
    if step.action.approval_requirement != ApprovalRequirement::Always {
        return false;
    }
    step.approval
        .as_ref()
        .is_none_or(|approval| approval.decision != ApprovalDecision::Approved)
}

fn narrate(goal: &GoalExecutionState) -> Option<NarrationUiProjection> {
    let step = active_step(goal);
    let objective = bounded_detail(&goal.objective);

    let (kind, line, at_unix_ms) = match goal.status {
        GoalStatus::Queued | GoalStatus::Planning => (
            NarrationKind::Planning,
            with_detail("I'm working out how to do this".into(), objective),
            goal.updated_at_unix_ms,
        ),
        GoalStatus::Executing => {
            let detail = step
                .and_then(|step| bounded_detail(&step.objective))
                .or(objective);
            let lead = match step.and_then(|step| tool_gerund(&step.action.tool_id)) {
                Some(gerund) => format!("I'm {gerund}"),
                None => "I'm working through the next step".into(),
            };
            (
                NarrationKind::Working,
                with_detail(lead, detail),
                goal.updated_at_unix_ms,
            )
        }
        GoalStatus::Verifying => (
            NarrationKind::Verifying,
            with_detail("I'm confirming that actually worked".into(), objective),
            goal.updated_at_unix_ms,
        ),
        GoalStatus::AwaitingApproval => (
            NarrationKind::AwaitingApproval,
            with_detail(
                "I need your go-ahead before I continue".into(),
                step.and_then(|step| bounded_detail(&step.objective))
                    .or(objective),
            ),
            goal.updated_at_unix_ms,
        ),
        GoalStatus::Completed => {
            // Completion is only narrated as success when evidence backs it.
            // Without evidence the honest line is that it stopped, not that it
            // worked.
            let lead = if has_verified_evidence(goal) {
                "That's done"
            } else {
                "I've stopped here, but I have no verified evidence it worked"
            };
            (
                NarrationKind::Completed,
                with_detail(lead.into(), objective),
                goal.completed_at_unix_ms.unwrap_or(goal.updated_at_unix_ms),
            )
        }
        GoalStatus::Blocked => (
            NarrationKind::Blocked,
            with_detail(
                "I'm blocked".into(),
                active_blocker(goal)
                    .and_then(|blocker| bounded_detail(&blocker.required_action))
                    .or(objective),
            ),
            goal.updated_at_unix_ms,
        ),
        GoalStatus::Failed => (
            NarrationKind::Failed,
            with_detail(
                "I couldn't finish this and stopped safely".into(),
                active_blocker(goal)
                    .and_then(|blocker| bounded_detail(&blocker.message))
                    .or(objective),
            ),
            goal.updated_at_unix_ms,
        ),
        GoalStatus::Cancelled => (
            NarrationKind::Cancelled,
            with_detail("I've cancelled this".into(), objective),
            goal.updated_at_unix_ms,
        ),
    };

    Some(NarrationUiProjection {
        narration_id: format!("narration-{}", goal.id),
        goal_id: goal.id.to_string(),
        step_id: step.map(|step| step.id.to_string()),
        kind,
        line,
        tool_id: step.map(|step| step.action.tool_id.clone()),
        risk: step.map(|step| step.action.risk),
        approval_gated: goal.status == GoalStatus::AwaitingApproval || approval_gated(step),
        evidence_backed: has_verified_evidence(goal),
        active: kind.is_active(),
        at_unix_ms,
    })
}

/// Newest-first narration feed. Live work sorts ahead of settled outcomes so
/// the owner sees what Eevee is doing right now at the top.
pub(crate) fn bounded_narration<'a>(
    goals: impl Iterator<Item = &'a GoalExecutionState>,
) -> Vec<NarrationUiProjection> {
    let mut projections = goals.filter_map(narrate).collect::<Vec<_>>();
    projections.sort_by(|left, right| {
        right
            .active
            .cmp(&left.active)
            .then_with(|| right.at_unix_ms.cmp(&left.at_unix_ms))
            .then_with(|| left.goal_id.cmp(&right.goal_id))
    });
    projections.truncate(MAX_NARRATION_ENTRIES);
    projections
}

#[cfg(test)]
mod tests {
    use super::*;
    use eevee_actions::{
        ApprovalRequirement, BlockerCategory, BlockerId, CriterionId, EvidenceBasis,
        EvidenceConfidence, EvidenceExpectation, EvidenceId, EvidenceKind, EvidenceRecord,
        EvidenceReference, EvidenceSource, EvidenceValue, EvidenceVerificationResult,
        GOAL_EXECUTION_SCHEMA_VERSION, GoalId, GoalPlan, IdempotencyBehavior, InterruptionPolicy,
        InvocationId, StepId, SuccessCriterion, ToolAction, ToolAuditBehavior, ToolAvailability,
        ToolRetryPolicy, ToolVerificationMethod, VerifierReference,
    };
    use serde_json::json;

    fn action(tool_id: &str, risk: ToolRisk, approval: ApprovalRequirement) -> ToolAction {
        ToolAction {
            tool_id: tool_id.into(),
            tool_version: "1.0.0".into(),
            tool_name: "tool".into(),
            server: "runtime".into(),
            arguments: json!({
                "api_key": "secret-argument-must-not-project",
                "owner_note": "private-argument-must-not-project"
            }),
            permission_scope: "runtime:read".into(),
            risk,
            approval_requirement: approval,
            idempotency: IdempotencyBehavior::Natural,
            idempotency_key: None,
            timeout_ms: 1_000,
            retry_policy: ToolRetryPolicy::no_retry(),
            verification: ToolVerificationMethod::RuntimeState {
                field: "status".into(),
                expected: "ready".into(),
            },
            audit_behavior: ToolAuditBehavior::MetadataOnly,
            availability: ToolAvailability::Available,
            interruption_policy: InterruptionPolicy::ResumeAutomatically,
        }
    }

    fn step(
        id: &str,
        objective: &str,
        status: StepStatus,
        tool_id: &str,
        risk: ToolRisk,
        approval: ApprovalRequirement,
    ) -> GoalStep {
        GoalStep {
            id: StepId::new(id).unwrap(),
            objective: objective.into(),
            depends_on: Vec::new(),
            action: action(tool_id, risk, approval),
            success_criteria: vec![SuccessCriterion {
                id: CriterionId::new("criterion-1").unwrap(),
                description: "Runtime is ready".into(),
                evidence_kind: EvidenceKind::RuntimeState,
                verifier: VerifierReference {
                    id: "runtime-state".into(),
                    version: "1.0.0".into(),
                },
                expectation: EvidenceExpectation::PredicatePassed {
                    check_id: "runtime-ready".into(),
                },
            }],
            max_attempts: 1,
            status,
            attempt_ids: Vec::new(),
            current_attempt_id: None,
            pending_retry: None,
            approval: None,
            interrupted_from: None,
            recovery_disposition: None,
            completed_at_unix_ms: None,
        }
    }

    fn verified_evidence(goal_id: &GoalId) -> EvidenceRecord {
        EvidenceRecord {
            id: EvidenceId::new("evidence-1").unwrap(),
            goal_id: goal_id.clone(),
            step_id: None,
            attempt_id: None,
            criterion_id: CriterionId::new("criterion-1").unwrap(),
            evidence_kind: EvidenceKind::RuntimeState,
            verifier: VerifierReference {
                id: "runtime-state".into(),
                version: "1.0.0".into(),
            },
            source: EvidenceSource::Tool {
                tool_id: "eevee.runtime.inspect".into(),
                tool_version: "1.0.0".into(),
                invocation_id: InvocationId::new("invocation-1").unwrap(),
            },
            value: EvidenceValue::Predicate {
                check_id: "runtime-ready".into(),
                passed: true,
            },
            basis: EvidenceBasis::Direct,
            confidence: EvidenceConfidence {
                basis_points: 10_000,
                rationale: "Observed directly".into(),
            },
            references: vec![EvidenceReference::Log {
                source: "runtime".into(),
                locator: "private-log-locator".into(),
            }],
            observed_tool_result_summary: "private-raw-result".into(),
            verdict: EvidenceVerdict::Verified,
            verification_result: EvidenceVerificationResult {
                verdict: EvidenceVerdict::Verified,
                summary: "Runtime is ready".into(),
                checked_at_unix_ms: 100,
            },
            recorded_at_unix_ms: 100,
            rejection_reason: None,
        }
    }

    fn goal(id: &str, status: GoalStatus, steps: Vec<GoalStep>) -> GoalExecutionState {
        let goal_id = GoalId::new(id).unwrap();
        GoalExecutionState {
            schema_version: GOAL_EXECUTION_SCHEMA_VERSION,
            id: goal_id,
            owner_request: "Check the runtime".into(),
            objective: "Check the runtime is healthy".into(),
            owner: "owner".into(),
            correlation_id: format!("correlation-{id}"),
            status,
            attempts: 1,
            max_attempts: 3,
            plan: Some(GoalPlan {
                revision: 1,
                committed_at_unix_ms: 10,
                steps,
            }),
            execution_attempts: Vec::new(),
            failed_approaches: Vec::new(),
            blockers: Vec::new(),
            evidence: Vec::new(),
            success_criteria: Vec::new(),
            next_action: None,
            created_at_unix_ms: 10,
            updated_at_unix_ms: 100,
            completed_at_unix_ms: None,
            interruption_reason: None,
            paused_from_status: None,
            cancellation_reason: None,
        }
    }

    #[test]
    fn executing_work_is_narrated_in_first_person_present_tense() {
        let goal = goal(
            "goal-1",
            GoalStatus::Executing,
            vec![step(
                "step-1",
                "Open the analytics dashboard",
                StepStatus::Executing,
                "eevee.application.open",
                ToolRisk::ReadOnly,
                ApprovalRequirement::Never,
            )],
        );

        let narration = bounded_narration(std::iter::once(&goal));

        assert_eq!(narration.len(), 1);
        assert_eq!(narration[0].kind, NarrationKind::Working);
        assert_eq!(
            narration[0].line,
            "I'm bringing up the application — Open the analytics dashboard."
        );
        assert!(narration[0].active);
    }

    #[test]
    fn read_only_low_stakes_work_is_not_marked_approval_gated() {
        for (tool_id, risk) in [
            ("eevee.application.open", ToolRisk::ReadOnly),
            ("eevee.workspace.read_file", ToolRisk::ReadOnly),
            ("eevee.briefing.present", ToolRisk::ReadOnly),
            ("eevee.runtime.inspect", ToolRisk::Low),
        ] {
            let goal = goal(
                "goal-1",
                GoalStatus::Executing,
                vec![step(
                    "step-1",
                    "Look something up",
                    StepStatus::Executing,
                    tool_id,
                    risk,
                    ApprovalRequirement::Never,
                )],
            );

            let narration = bounded_narration(std::iter::once(&goal));

            assert!(
                !narration[0].approval_gated,
                "{tool_id} must proceed without an approval dialog"
            );
            assert_eq!(narration[0].risk, Some(risk));
        }
    }

    #[test]
    fn approval_required_work_is_narrated_as_gated_and_never_as_progress() {
        let goal = goal(
            "goal-1",
            GoalStatus::AwaitingApproval,
            vec![step(
                "step-1",
                "Publish the finished short",
                StepStatus::AwaitingApproval,
                "eevee.rankforge.publish",
                ToolRisk::High,
                ApprovalRequirement::Always,
            )],
        );

        let narration = bounded_narration(std::iter::once(&goal));

        assert_eq!(narration[0].kind, NarrationKind::AwaitingApproval);
        assert!(narration[0].approval_gated);
        assert!(!narration[0].active);
        assert_eq!(
            narration[0].line,
            "I need your go-ahead before I continue — Publish the finished short."
        );
    }

    #[test]
    fn completion_without_verified_evidence_is_never_narrated_as_success() {
        let mut finished = goal("goal-1", GoalStatus::Completed, Vec::new());
        finished.completed_at_unix_ms = Some(200);

        let narration = bounded_narration(std::iter::once(&finished));

        assert!(!narration[0].evidence_backed);
        assert!(!narration[0].line.starts_with("That's done"));
        assert!(narration[0].line.contains("no verified evidence"));

        let mut evidenced = finished.clone();
        evidenced.evidence = vec![verified_evidence(&evidenced.id)];

        let narration = bounded_narration(std::iter::once(&evidenced));

        assert!(narration[0].evidence_backed);
        assert_eq!(
            narration[0].line,
            "That's done — Check the runtime is healthy."
        );
    }

    #[test]
    fn blocked_work_narrates_the_smallest_owner_action() {
        let mut blocked = goal("goal-1", GoalStatus::Blocked, Vec::new());
        blocked.blockers = vec![BlockerRecord {
            id: BlockerId::new("blocker-1").unwrap(),
            goal_id: blocked.id.clone(),
            step_id: None,
            category: BlockerCategory::Permission,
            code: "permission_missing".into(),
            message: "The workspace scope is not granted".into(),
            required_action: "Grant the workspace read scope".into(),
            active: true,
            created_at_unix_ms: 90,
            resolved_at_unix_ms: None,
        }];

        let narration = bounded_narration(std::iter::once(&blocked));

        assert_eq!(narration[0].kind, NarrationKind::Blocked);
        assert_eq!(
            narration[0].line,
            "I'm blocked — Grant the workspace read scope."
        );
    }

    #[test]
    fn live_work_sorts_ahead_of_settled_outcomes_and_the_feed_is_bounded() {
        let mut goals = Vec::new();
        for index in 0..MAX_NARRATION_ENTRIES + 4 {
            let mut finished = goal(
                &format!("goal-done-{index}"),
                GoalStatus::Completed,
                Vec::new(),
            );
            finished.updated_at_unix_ms = 1_000 + index as u64;
            finished.completed_at_unix_ms = Some(1_000 + index as u64);
            goals.push(finished);
        }
        let mut live = goal(
            "goal-live",
            GoalStatus::Executing,
            vec![step(
                "step-1",
                "Read the report",
                StepStatus::Executing,
                "eevee.workspace.read_file",
                ToolRisk::ReadOnly,
                ApprovalRequirement::Never,
            )],
        );
        // Deliberately the oldest entry: liveness must still win over recency.
        live.updated_at_unix_ms = 1;
        goals.push(live);

        let narration = bounded_narration(goals.iter());

        assert_eq!(narration.len(), MAX_NARRATION_ENTRIES);
        assert_eq!(narration[0].goal_id, "goal-live");
        assert!(narration[0].active);
        assert!(!narration[1].active);
    }

    #[test]
    fn narration_carries_no_arguments_receipts_or_private_references() {
        let mut goal = goal(
            "goal-1",
            GoalStatus::Completed,
            vec![step(
                "step-1",
                "Read the report",
                StepStatus::Completed,
                "eevee.workspace.read_file",
                ToolRisk::ReadOnly,
                ApprovalRequirement::Never,
            )],
        );
        goal.evidence = vec![verified_evidence(&goal.id)];

        let serialized = serde_json::to_string(&bounded_narration(std::iter::once(&goal))).unwrap();

        for forbidden in [
            "secret-argument-must-not-project",
            "private-argument-must-not-project",
            "private-log-locator",
            "private-raw-result",
        ] {
            assert!(
                !serialized.contains(forbidden),
                "narration leaked {forbidden}"
            );
        }
    }

    #[test]
    fn an_unknown_tool_is_never_given_an_invented_description() {
        let goal = goal(
            "goal-1",
            GoalStatus::Executing,
            vec![step(
                "step-1",
                "Do the unmapped thing",
                StepStatus::Executing,
                "eevee.future.unmapped",
                ToolRisk::Medium,
                ApprovalRequirement::Never,
            )],
        );

        let narration = bounded_narration(std::iter::once(&goal));

        assert_eq!(
            narration[0].line,
            "I'm working through the next step — Do the unmapped thing."
        );
    }

    #[test]
    fn a_long_objective_is_bounded_before_it_reaches_the_owner() {
        let mut long = goal("goal-1", GoalStatus::Planning, Vec::new());
        long.objective = "o".repeat(MAX_NARRATION_DETAIL_CHARS + 40);

        let narration = bounded_narration(std::iter::once(&long));

        assert!(narration[0].line.ends_with("…."));
        assert!(narration[0].line.chars().count() < MAX_NARRATION_DETAIL_CHARS + 60);
    }
}
