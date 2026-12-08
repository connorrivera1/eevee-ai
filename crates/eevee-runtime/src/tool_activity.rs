use eevee_actions::{
    AttemptStatus, EvidenceBasis, EvidenceVerdict, GoalExecutionState, ToolInvocationOutcome,
};
use serde::Serialize;
use std::collections::BTreeSet;

pub const MAX_TOOL_ACTIVITY_ENTRIES: usize = 24;
const MAX_EVIDENCE_LINKS_PER_ACTIVITY: usize = 6;

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct ToolActivityEvidenceLink {
    pub evidence_id: String,
    pub criterion_id: String,
    pub verdict: EvidenceVerdict,
    pub basis: EvidenceBasis,
    pub recorded_at_unix_ms: u64,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct ToolActivityUiProjection {
    pub invocation_id: String,
    pub goal_id: String,
    pub step_id: String,
    pub attempt_id: String,
    pub tool_id: String,
    pub tool_version: String,
    pub tool_name: String,
    pub status: AttemptStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outcome: Option<ToolInvocationOutcome>,
    pub requested_at_unix_ms: u64,
    pub started_at_unix_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub completed_at_unix_ms: Option<u64>,
    pub evidence_count: usize,
    pub evidence: Vec<ToolActivityEvidenceLink>,
}

pub(crate) fn bounded_tool_activity<'a>(
    goals: impl Iterator<Item = &'a GoalExecutionState>,
) -> Vec<ToolActivityUiProjection> {
    let mut projections = goals
        .flat_map(|goal| {
            goal.execution_attempts.iter().map(move |attempt| {
                let matching_evidence = goal
                    .evidence
                    .iter()
                    .filter(|evidence| evidence.attempt_id.as_ref() == Some(&attempt.id))
                    .collect::<Vec<_>>();
                let evidence_count = matching_evidence.len();
                let attempt_evidence_ids = attempt
                    .evidence_ids
                    .iter()
                    .map(|evidence_id| evidence_id.as_str())
                    .collect::<BTreeSet<_>>();
                let mut evidence = matching_evidence
                    .into_iter()
                    .filter(|record| {
                        attempt_evidence_ids.is_empty()
                            || attempt_evidence_ids.contains(record.id.as_str())
                    })
                    .map(|record| ToolActivityEvidenceLink {
                        evidence_id: record.id.to_string(),
                        criterion_id: record.criterion_id.to_string(),
                        verdict: record.verdict,
                        basis: record.basis,
                        recorded_at_unix_ms: record.recorded_at_unix_ms,
                    })
                    .collect::<Vec<_>>();
                evidence.sort_by(|left, right| {
                    right
                        .recorded_at_unix_ms
                        .cmp(&left.recorded_at_unix_ms)
                        .then_with(|| left.evidence_id.cmp(&right.evidence_id))
                });
                evidence.truncate(MAX_EVIDENCE_LINKS_PER_ACTIVITY);

                ToolActivityUiProjection {
                    invocation_id: attempt.invocation.invocation_id.to_string(),
                    goal_id: goal.id.to_string(),
                    step_id: attempt.step_id.to_string(),
                    attempt_id: attempt.id.to_string(),
                    tool_id: attempt.invocation.action.tool_id.clone(),
                    tool_version: attempt.invocation.action.tool_version.clone(),
                    tool_name: attempt.invocation.action.tool_name.clone(),
                    status: attempt.status,
                    outcome: attempt.receipt.as_ref().map(|receipt| receipt.outcome),
                    requested_at_unix_ms: attempt.invocation.requested_at_unix_ms,
                    started_at_unix_ms: attempt.started_at_unix_ms,
                    completed_at_unix_ms: attempt.completed_at_unix_ms.or_else(|| {
                        attempt
                            .receipt
                            .as_ref()
                            .map(|receipt| receipt.completed_at_unix_ms)
                    }),
                    evidence_count,
                    evidence,
                }
            })
        })
        .collect::<Vec<_>>();

    projections.sort_by(|left, right| {
        right
            .completed_at_unix_ms
            .unwrap_or(right.started_at_unix_ms)
            .cmp(&left.completed_at_unix_ms.unwrap_or(left.started_at_unix_ms))
            .then_with(|| right.requested_at_unix_ms.cmp(&left.requested_at_unix_ms))
            .then_with(|| left.invocation_id.cmp(&right.invocation_id))
    });
    projections.truncate(MAX_TOOL_ACTIVITY_ENTRIES);
    projections
}

#[cfg(test)]
mod tests {
    use super::*;
    use eevee_actions::{
        ApprovalRequirement, AttemptId, CriterionId, EvidenceConfidence, EvidenceId, EvidenceKind,
        EvidenceRecord, EvidenceReference, EvidenceSource, EvidenceValue,
        EvidenceVerificationResult, ExecutionAttempt, GOAL_EXECUTION_SCHEMA_VERSION, GoalId,
        GoalStatus, IdempotencyBehavior, InterruptionPolicy, InvocationId, StepId, ToolAction,
        ToolAuditBehavior, ToolAvailability, ToolInvocation, ToolInvocationReceipt,
        ToolRetryPolicy, ToolRisk, ToolVerificationMethod,
    };
    use serde_json::json;

    fn action(arguments: serde_json::Value) -> ToolAction {
        ToolAction {
            tool_id: "eevee.runtime.inspect".into(),
            tool_version: "1.0.0".into(),
            tool_name: "runtime__inspect".into(),
            server: "runtime".into(),
            arguments,
            permission_scope: "runtime:read".into(),
            risk: ToolRisk::ReadOnly,
            approval_requirement: ApprovalRequirement::Never,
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

    fn evidence(
        goal_id: &GoalId,
        step_id: &StepId,
        attempt_id: &AttemptId,
        evidence_id: &str,
        recorded_at_unix_ms: u64,
    ) -> EvidenceRecord {
        EvidenceRecord {
            id: EvidenceId::new(evidence_id).unwrap(),
            goal_id: goal_id.clone(),
            step_id: Some(step_id.clone()),
            attempt_id: Some(attempt_id.clone()),
            criterion_id: CriterionId::new("runtime-ready").unwrap(),
            evidence_kind: EvidenceKind::RuntimeState,
            verifier: eevee_actions::VerifierReference {
                id: "runtime-state".into(),
                version: "1.0.0".into(),
            },
            source: EvidenceSource::Tool {
                tool_id: "eevee.runtime.inspect".into(),
                tool_version: "1.0.0".into(),
                invocation_id: InvocationId::new(format!("invocation-{attempt_id}")).unwrap(),
            },
            value: EvidenceValue::Predicate {
                check_id: "runtime-ready".into(),
                passed: true,
            },
            basis: EvidenceBasis::Direct,
            confidence: EvidenceConfidence {
                basis_points: 10_000,
                rationale: "Runtime state was observed directly".into(),
            },
            references: vec![EvidenceReference::Log {
                source: "runtime".into(),
                locator: "private-log-location".into(),
            }],
            observed_tool_result_summary: "Private raw result".into(),
            verdict: EvidenceVerdict::Verified,
            verification_result: EvidenceVerificationResult {
                verdict: EvidenceVerdict::Verified,
                summary: "Runtime is ready".into(),
                checked_at_unix_ms: recorded_at_unix_ms,
            },
            recorded_at_unix_ms,
            rejection_reason: None,
        }
    }

    fn goal(index: usize, completed_at_unix_ms: u64) -> GoalExecutionState {
        let goal_id = GoalId::new(format!("goal-{index}")).unwrap();
        let step_id = StepId::new(format!("step-{index}")).unwrap();
        let attempt_id = AttemptId::new(format!("attempt-{index}")).unwrap();
        let invocation_id = InvocationId::new(format!("invocation-{index}")).unwrap();
        let evidence_id = EvidenceId::new(format!("evidence-{index}")).unwrap();
        GoalExecutionState {
            schema_version: GOAL_EXECUTION_SCHEMA_VERSION,
            id: goal_id.clone(),
            owner_request: "Inspect runtime".into(),
            objective: "Inspect runtime".into(),
            owner: "owner".into(),
            correlation_id: format!("correlation-{index}"),
            status: GoalStatus::Completed,
            attempts: 1,
            max_attempts: 1,
            plan: None,
            execution_attempts: vec![ExecutionAttempt {
                id: attempt_id.clone(),
                step_id: step_id.clone(),
                sequence: 1,
                invocation: ToolInvocation {
                    invocation_id: invocation_id.clone(),
                    goal_id: goal_id.clone(),
                    step_id: step_id.clone(),
                    attempt_id: attempt_id.clone(),
                    action: action(json!({
                        "api_key": "secret-input-must-not-project",
                        "owner_data": "private-input-must-not-project"
                    })),
                    context_fingerprint: "runtime-ready".into(),
                    requested_at_unix_ms: completed_at_unix_ms.saturating_sub(2),
                },
                approach_fingerprint: "private-approach-fingerprint".into(),
                material_change: None,
                status: AttemptStatus::Verified,
                receipt: Some(ToolInvocationReceipt {
                    invocation_id,
                    outcome: ToolInvocationOutcome::Succeeded,
                    output: Some(json!({
                        "secret": "secret-output-must-not-project"
                    })),
                    failure: None,
                    started_at_unix_ms: completed_at_unix_ms.saturating_sub(1),
                    completed_at_unix_ms,
                    provider_receipt_id: Some("private-provider-receipt".into()),
                }),
                evidence_ids: vec![evidence_id],
                started_at_unix_ms: completed_at_unix_ms.saturating_sub(1),
                completed_at_unix_ms: Some(completed_at_unix_ms),
            }],
            failed_approaches: Vec::new(),
            blockers: Vec::new(),
            evidence: vec![evidence(
                &goal_id,
                &step_id,
                &attempt_id,
                &format!("evidence-{index}"),
                completed_at_unix_ms,
            )],
            success_criteria: Vec::new(),
            next_action: None,
            created_at_unix_ms: completed_at_unix_ms.saturating_sub(3),
            updated_at_unix_ms: completed_at_unix_ms,
            completed_at_unix_ms: Some(completed_at_unix_ms),
            interruption_reason: None,
            paused_from_status: None,
            cancellation_reason: None,
        }
    }

    #[test]
    fn feed_is_bounded_newest_first_and_contains_only_sanitized_metadata() {
        let goals = (0..MAX_TOOL_ACTIVITY_ENTRIES + 3)
            .map(|index| goal(index, index as u64 + 100))
            .collect::<Vec<_>>();

        let projection = bounded_tool_activity(goals.iter());

        assert_eq!(projection.len(), MAX_TOOL_ACTIVITY_ENTRIES);
        assert_eq!(
            projection
                .first()
                .map(|activity| activity.invocation_id.as_str()),
            Some("invocation-26")
        );
        assert_eq!(
            projection
                .last()
                .map(|activity| activity.invocation_id.as_str()),
            Some("invocation-3")
        );
        assert_eq!(projection[0].evidence_count, 1);
        assert_eq!(projection[0].evidence[0].verdict, EvidenceVerdict::Verified);

        let serialized = serde_json::to_string(&projection).unwrap();
        for forbidden in [
            "secret-input-must-not-project",
            "private-input-must-not-project",
            "secret-output-must-not-project",
            "private-provider-receipt",
            "private-approach-fingerprint",
            "private-log-location",
            "Private raw result",
        ] {
            assert!(
                !serialized.contains(forbidden),
                "projection leaked {forbidden}"
            );
        }
    }
}
