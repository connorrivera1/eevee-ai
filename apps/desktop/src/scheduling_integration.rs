use eevee_actions::{
    GoalId, RegisteredScheduledAction, ScheduleDefinition, ScheduleId, ScheduleMisfirePolicy,
    ScheduleRetryPolicy, ScheduleTiming, ScheduledActionConsequence, ScheduledExecutionReceipt,
    ScheduledFailure, ScheduledJob, ScheduledJobId, ScheduledVerificationReceipt, ToolRisk,
};
use eevee_kernel::{ApprovalAuthorization, CapabilityRequest, PendingApproval};
use eevee_runtime::{
    ApprovalCompatibilitySource, BoundApprovalRequest, CreateScheduleRequest,
    RegisteredGoalRequest, ScheduledDispatch, SchedulingError, SchedulingService, ToolRegistry,
    canonical_bound_approval, scheduled_action_digest,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

const SCHEDULE_APPROVAL_TTL_MS: u64 = 5 * 60 * 1_000;

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RegisteredScheduleInput {
    pub id: ScheduleId,
    pub owner_id: String,
    pub goal_id: GoalId,
    pub title: String,
    pub tool_id: String,
    pub arguments: Value,
    pub exact_scope: String,
    pub consequence: ScheduledActionConsequence,
    pub timing: ScheduleTiming,
    pub timezone: String,
    pub enabled: bool,
    pub misfire_policy: ScheduleMisfirePolicy,
    pub misfire_grace_ms: u64,
    pub max_execution_lateness_ms: u64,
    pub retry_policy: ScheduleRetryPolicy,
}

pub fn registered_schedule_request(
    registry: &ToolRegistry,
    input: RegisteredScheduleInput,
) -> Result<CreateScheduleRequest, String> {
    let descriptor = registry.require_available(&input.tool_id)?.clone();
    registry.validate_input(&input.tool_id, &input.arguments)?;
    validate_scope(&input.exact_scope)?;
    match (descriptor.risk, input.consequence) {
        (ToolRisk::ReadOnly, ScheduledActionConsequence::ReadOnly) => {}
        (ToolRisk::ReadOnly, _) => {
            return Err("A read-only registered tool must remain a read-only schedule".into());
        }
        (_, ScheduledActionConsequence::ReadOnly) => {
            return Err("A mutating registered tool cannot be scheduled as read-only".into());
        }
        _ => {}
    }
    let action_digest =
        scheduled_action_digest(&descriptor.name, &input.exact_scope, &input.arguments);
    let action = RegisteredScheduledAction {
        tool_id: descriptor.id.clone(),
        tool_version: descriptor.version.clone(),
        capability: descriptor.name.clone(),
        exact_scope: input.exact_scope,
        action_digest,
        input: input.arguments,
        consequence: input.consequence,
        risk: descriptor.risk,
        approval_requirement: descriptor.approval_requirement,
        interruption_policy: descriptor.interruption_policy,
    };
    action.validate()?;
    Ok(CreateScheduleRequest {
        id: input.id,
        owner_id: input.owner_id,
        goal_id: input.goal_id,
        title: input.title,
        action,
        timing: input.timing,
        timezone: input.timezone,
        enabled: input.enabled,
        misfire_policy: input.misfire_policy,
        misfire_grace_ms: input.misfire_grace_ms,
        max_execution_lateness_ms: input.max_execution_lateness_ms,
        retry_policy: input.retry_policy,
    })
}

pub fn scheduled_job_approval_request(
    job: &ScheduledJob,
    schedule_title: &str,
    now_unix_ms: u64,
) -> Result<CapabilityRequest, String> {
    job.validate()?;
    validate_scope(schedule_title)?;
    if job.action.may_execute_automatically() {
        return Err("Read-only automatic scheduled jobs do not require approval".into());
    }
    if now_unix_ms >= job.expires_at_unix_ms {
        return Err("The scheduled job expired before approval could be requested".into());
    }
    let step_id = format!("schedule:{}", job.schedule_id);
    let consequence = consequence_label(job.action.consequence);
    canonical_bound_approval(BoundApprovalRequest {
        source: ApprovalCompatibilitySource::Kernel,
        actor: "eevee-scheduler",
        capability: &job.action.capability,
        goal_id: job.goal_id.as_str(),
        step_id: &step_id,
        invocation_id: job.id.as_str(),
        proposed_action: schedule_title,
        consequence,
        exact_scope: &job.action.exact_scope,
        typed_input: &job.action.input,
        idempotency_key: &job.idempotency_key,
        requested_at_unix_ms: now_unix_ms,
        expires_at_unix_ms: Some(
            now_unix_ms
                .saturating_add(SCHEDULE_APPROVAL_TTL_MS)
                .min(job.expires_at_unix_ms),
        ),
        authorization: ApprovalAuthorization::SingleUse,
        // A scheduled job's card is built from a stored action whose scope and
        // consequence were already fixed when the schedule was created. There
        // is nothing further to render here, and the machine mutation tier —
        // the one detail exists for — is refused a scheduled path outright by
        // `import_registered_goal_approval_at`.
        detail: Vec::new(),
    })
}

#[derive(Clone, Debug, PartialEq)]
pub struct SafeScheduledGoalLaunch {
    pub job_id: ScheduledJobId,
    pub attempt_id: eevee_actions::ScheduleAttemptId,
    pub action_digest: String,
    pub idempotency_key: String,
    pub phase_three_request: RegisteredGoalRequest,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ApprovedScheduledGoalImport {
    pub dispatch: ScheduledDispatch,
    pub phase_three_request: RegisteredGoalRequest,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ScheduledGoalPreparation {
    AwaitingApproval {
        job_id: ScheduledJobId,
        request: CapabilityRequest,
    },
    SafeGoal(SafeScheduledGoalLaunch),
    ApprovedGoalImport(ApprovedScheduledGoalImport),
}

pub fn prepare_due_scheduled_goal(
    scheduling: &mut SchedulingService,
    registry: &ToolRegistry,
    job_id: &ScheduledJobId,
    approval: Option<&PendingApproval>,
    approach_fingerprint: impl Into<String>,
    now_unix_ms: u64,
) -> Result<ScheduledGoalPreparation, String> {
    let schedule = scheduling
        .job(job_id)
        .map_err(|error| error.to_string())
        .and_then(|job| {
            scheduling
                .schedule(&job.schedule_id)
                .cloned()
                .map_err(|error| error.to_string())
        })?;
    let dispatch = match scheduling.claim_job(
        job_id,
        registry,
        approval,
        approach_fingerprint,
        now_unix_ms,
    ) {
        Ok(dispatch) => dispatch,
        Err(SchedulingError::ApprovalRequired(_)) => {
            let job = scheduling.job(job_id).map_err(|error| error.to_string())?;
            let request = scheduled_job_approval_request(job, &schedule.title, now_unix_ms)?;
            return Ok(ScheduledGoalPreparation::AwaitingApproval {
                job_id: job_id.clone(),
                request,
            });
        }
        Err(error) => return Err(error.to_string()),
    };
    let phase_three_request = phase_three_request(&schedule, &dispatch);
    if dispatch.approval_id.is_some() {
        Ok(ScheduledGoalPreparation::ApprovedGoalImport(
            ApprovedScheduledGoalImport {
                dispatch,
                phase_three_request,
            },
        ))
    } else {
        Ok(ScheduledGoalPreparation::SafeGoal(
            SafeScheduledGoalLaunch {
                job_id: dispatch.job_id,
                attempt_id: dispatch.attempt_id,
                action_digest: dispatch.action_digest,
                idempotency_key: dispatch.idempotency_key,
                phase_three_request,
            },
        ))
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ScheduledGoalVerification {
    pub verifier_id: String,
    pub result_reference: String,
    pub verified: bool,
    #[serde(default)]
    pub evidence_references: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ScheduledGoalResult {
    pub job_id: ScheduledJobId,
    pub attempt_id: eevee_actions::ScheduleAttemptId,
    pub phase_three_goal_id: GoalId,
    pub action_digest: String,
    pub idempotency_key: String,
    pub tool_invocation_id: String,
    pub tool_result_reference: String,
    pub execution_succeeded: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verification: Option<ScheduledGoalVerification>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<ScheduledFailure>,
    pub completed_at_unix_ms: u64,
}

pub fn record_scheduled_goal_result(
    scheduling: &mut SchedulingService,
    result: ScheduledGoalResult,
) -> Result<ScheduledJob, String> {
    let job = scheduling
        .job(&result.job_id)
        .map_err(|error| error.to_string())?
        .clone();
    let attempt = job
        .attempts
        .last()
        .ok_or_else(|| "Scheduled job has no claimed attempt".to_string())?;
    if attempt.id != result.attempt_id {
        return Err("Phase 3 result is bound to a different scheduled attempt".into());
    }
    if job.action.action_digest != result.action_digest
        || job.idempotency_key != result.idempotency_key
    {
        return Err("Phase 3 result is bound to a different scheduled action".into());
    }
    if result.completed_at_unix_ms == 0 {
        return Err("Scheduled Phase 3 result requires a completion timestamp".into());
    }
    let audit_reference = format!(
        "audit:scheduler:phase3:{}:{}",
        result.phase_three_goal_id, result.attempt_id
    );
    let execution_receipt = ScheduledExecutionReceipt {
        tool_invocation_id: result.tool_invocation_id,
        tool_result_reference: result.tool_result_reference,
        completed_at_unix_ms: result.completed_at_unix_ms,
        succeeded: result.execution_succeeded,
    };
    if result.execution_succeeded {
        if result.failure.is_some() {
            return Err("Successful scheduled execution cannot include a failure".into());
        }
        let verification = result
            .verification
            .ok_or_else(|| "Successful execution still requires verification".to_string())?;
        scheduling
            .record_execution_succeeded(
                &result.job_id,
                execution_receipt,
                format!("{audit_reference}:execution"),
                result.completed_at_unix_ms,
            )
            .map_err(|error| error.to_string())?;
        scheduling
            .record_verification(
                &result.job_id,
                ScheduledVerificationReceipt {
                    verifier_id: verification.verifier_id,
                    verification_result_reference: verification.result_reference,
                    verified: verification.verified,
                    verified_at_unix_ms: result.completed_at_unix_ms,
                    evidence_references: verification.evidence_references,
                },
                format!("{audit_reference}:verification"),
                result.completed_at_unix_ms,
            )
            .map_err(|error| error.to_string())?;
    } else {
        if result.verification.is_some() {
            return Err("Failed execution cannot claim a verification result".into());
        }
        let failure = result
            .failure
            .ok_or_else(|| "Failed scheduled execution requires an exact blocker".to_string())?;
        scheduling
            .record_execution_failure(
                &result.job_id,
                execution_receipt,
                failure,
                format!("{audit_reference}:execution"),
                result.completed_at_unix_ms,
            )
            .map_err(|error| error.to_string())?;
    }
    scheduling
        .job(&result.job_id)
        .cloned()
        .map_err(|error| error.to_string())
}

fn phase_three_request(
    schedule: &ScheduleDefinition,
    dispatch: &ScheduledDispatch,
) -> RegisteredGoalRequest {
    RegisteredGoalRequest {
        owner_request: format!("Scheduled execution: {}", schedule.title),
        objective: format!(
            "Execute and verify scheduled action '{}' for exact scope '{}'",
            dispatch.capability, dispatch.exact_scope
        ),
        tool_id: dispatch.tool_id.clone(),
        arguments: dispatch.typed_input.clone(),
        exact_scope: Some(dispatch.exact_scope.clone()),
        consequence: Some(consequence_label(schedule.action.consequence).into()),
        context_fingerprint: Some(format!(
            "scheduled:{}:{}:{}",
            dispatch.job_id, dispatch.action_digest, dispatch.idempotency_key
        )),
    }
}

fn consequence_label(consequence: ScheduledActionConsequence) -> &'static str {
    match consequence {
        ScheduledActionConsequence::ReadOnly => {
            "Reads the exact authorized state without modifying it"
        }
        ScheduledActionConsequence::ReversibleMutation => {
            "Changes the exact authorized local state and may require reversal"
        }
        ScheduledActionConsequence::ExternalSideEffect => {
            "Creates an exact authorized external side effect"
        }
        ScheduledActionConsequence::Destructive => {
            "Permanently changes or removes the exact authorized resource"
        }
    }
}

fn validate_scope(value: &str) -> Result<(), String> {
    if value.trim().is_empty() || value.chars().count() > 2_000 {
        return Err("Scheduled scope must be 1-2,000 characters".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use eevee_actions::{ScheduleAttemptStatus, ScheduledJobStatus, SchedulerNotificationKind};
    use eevee_kernel::{ApprovalStatus, PendingApproval};
    use serde_json::json;

    const START: u64 = 10_000;

    fn schedule_input(
        id: &str,
        tool_id: &str,
        arguments: Value,
        scope: &str,
        consequence: ScheduledActionConsequence,
    ) -> RegisteredScheduleInput {
        RegisteredScheduleInput {
            id: ScheduleId::new(id).unwrap(),
            owner_id: "owner".into(),
            goal_id: GoalId::new(format!("goal-{id}")).unwrap(),
            title: format!("Schedule {id}"),
            tool_id: tool_id.into(),
            arguments,
            exact_scope: scope.into(),
            consequence,
            timing: ScheduleTiming::OneShot {
                run_at_unix_ms: START,
            },
            timezone: "America/New_York".into(),
            enabled: true,
            misfire_policy: ScheduleMisfirePolicy::RunOnce,
            misfire_grace_ms: 1_000,
            max_execution_lateness_ms: 60_000,
            retry_policy: ScheduleRetryPolicy {
                max_attempts: 2,
                backoff_ms: 10,
                requires_material_change: true,
                retryable_failure_codes: vec!["tool_failed".into(), "verification_failed".into()],
            },
        }
    }

    fn due_job(
        scheduling: &mut SchedulingService,
        registry: &ToolRegistry,
        request: RegisteredScheduleInput,
    ) -> ScheduledJobId {
        let request = registered_schedule_request(registry, request).unwrap();
        scheduling
            .create_schedule(request, registry, START - 1)
            .unwrap();
        scheduling.tick(START).unwrap().created_job_ids[0].clone()
    }

    fn exact_approved(request: CapabilityRequest, now: u64) -> PendingApproval {
        PendingApproval {
            id: "approval-schedule-1".into(),
            actor: request.actor,
            capability: request.capability,
            scope: request.scope,
            reason: request.reason,
            status: ApprovalStatus::Approved,
            binding: request.binding,
            approving_party: Some("owner".into()),
            resolved_at_unix_ms: Some(now),
            revoked_at_unix_ms: None,
            execution_results: Vec::new(),
            audit_trail: Vec::new(),
        }
    }

    #[test]
    fn safe_due_job_runs_through_phase_three_and_completes_only_with_verification() {
        let registry = ToolRegistry::eevee_defaults();
        let mut scheduling = SchedulingService::new();
        let job_id = due_job(
            &mut scheduling,
            &registry,
            schedule_input(
                "safe",
                "eevee.runtime.inspect",
                json!({}),
                "runtime.health",
                ScheduledActionConsequence::ReadOnly,
            ),
        );
        let prepared = prepare_due_scheduled_goal(
            &mut scheduling,
            &registry,
            &job_id,
            None,
            "runtime-inspect-v1",
            START,
        )
        .unwrap();
        let ScheduledGoalPreparation::SafeGoal(launch) = prepared else {
            panic!("read-only job should enter the safe Phase 3 path");
        };
        assert_eq!(launch.phase_three_request.tool_id, "eevee.runtime.inspect");
        let completed = record_scheduled_goal_result(
            &mut scheduling,
            ScheduledGoalResult {
                job_id: launch.job_id,
                attempt_id: launch.attempt_id,
                phase_three_goal_id: GoalId::new("phase3-safe-goal").unwrap(),
                action_digest: launch.action_digest,
                idempotency_key: launch.idempotency_key,
                tool_invocation_id: "phase3-invocation-1".into(),
                tool_result_reference: "tool-result:runtime-inspect:1".into(),
                execution_succeeded: true,
                verification: Some(ScheduledGoalVerification {
                    verifier_id: "runtime-state-verifier:1".into(),
                    result_reference: "verification:runtime-ready:1".into(),
                    verified: true,
                    evidence_references: vec!["evidence:runtime-ready:1".into()],
                }),
                failure: None,
                completed_at_unix_ms: START + 1,
            },
        )
        .unwrap();
        assert_eq!(completed.status, ScheduledJobStatus::Completed);
        assert_eq!(
            completed.attempts[0].status,
            ScheduleAttemptStatus::Succeeded
        );
        assert_eq!(completed.evidence_references.len(), 1);
    }

    /// PARKED, not deleted: this exercises the approval gate through a
    /// confirm-set tool, and the confirm set no longer contains one that is
    /// registered.
    ///
    /// The owner narrowed it to money and credentials — "she should not be
    /// blocked from absolutely ANYTHING besides those things" — and no
    /// registered tool spends or handles secrets today, so the gate this
    /// asserts is genuinely unreachable in production rather than broken. The
    /// gate itself is still pinned, at the only place the rule lives, by
    /// `eevee_actions::reversal::tests::only_money_and_credentials_wait_for_his_word`.
    ///
    /// Re-enable this — do not rewrite it — the moment a payment or keychain
    /// tool is registered. It is the coverage that says an approval for one
    /// action cannot be spent on another, and that property has not changed.
    #[ignore = "no registered tool is in the confirm set; re-enable with the first money/credential tool"]
    #[test]
    fn consequential_job_waits_for_one_exact_typed_approval() {
        let registry = ToolRegistry::eevee_defaults();
        let mut scheduling = SchedulingService::new();
        let job_id = due_job(
            &mut scheduling,
            &registry,
            // The consequential exemplar is the confirm set's scheduled shape:
            // a push. A scheduled local write no longer waits for anyone.
            schedule_input(
                "approval",
                "eevee.machine.git_push",
                json!({"repository":"/tmp/repo","remote":"origin","branch":"main"}),
                "origin/main from /tmp/repo",
                ScheduledActionConsequence::ExternalSideEffect,
            ),
        );
        let prepared = prepare_due_scheduled_goal(
            &mut scheduling,
            &registry,
            &job_id,
            None,
            "git-push-v1",
            START,
        )
        .unwrap();
        let ScheduledGoalPreparation::AwaitingApproval { request, .. } = prepared else {
            panic!("mutating job should wait for exact approval");
        };
        let binding = request.binding.as_ref().unwrap();
        assert_eq!(binding.tool_invocation_id, job_id.as_str());
        assert_eq!(
            binding.action_digest,
            scheduling.job(&job_id).unwrap().action.action_digest
        );
        assert_eq!(
            scheduling.job(&job_id).unwrap().status,
            ScheduledJobStatus::AwaitingApproval
        );

        let mut mismatch = exact_approved(request.clone(), START);
        mismatch.binding.as_mut().unwrap().exact_scope = "different/path.txt".into();
        let error = prepare_due_scheduled_goal(
            &mut scheduling,
            &registry,
            &job_id,
            Some(&mismatch),
            "artifact-write-v2",
            START + 1,
        )
        .unwrap_err();
        assert!(error.contains("not bound to the exact scheduled action"));

        let approval = exact_approved(request, START);
        let prepared = prepare_due_scheduled_goal(
            &mut scheduling,
            &registry,
            &job_id,
            Some(&approval),
            "artifact-write-v2",
            START + 1,
        )
        .unwrap();
        let ScheduledGoalPreparation::ApprovedGoalImport(import) = prepared else {
            panic!("approved mutation must use the explicit approval-import path");
        };
        assert_eq!(
            import.dispatch.approval_id.as_deref(),
            Some("approval-schedule-1")
        );
    }

    #[test]
    fn failed_phase_three_execution_records_the_exact_blocker_and_notification() {
        let registry = ToolRegistry::eevee_defaults();
        let mut scheduling = SchedulingService::new();
        let job_id = due_job(
            &mut scheduling,
            &registry,
            schedule_input(
                "failure",
                "eevee.runtime.inspect",
                json!({}),
                "runtime.health",
                ScheduledActionConsequence::ReadOnly,
            ),
        );
        let prepared = prepare_due_scheduled_goal(
            &mut scheduling,
            &registry,
            &job_id,
            None,
            "runtime-inspect-v1",
            START,
        )
        .unwrap();
        let ScheduledGoalPreparation::SafeGoal(launch) = prepared else {
            panic!("read-only job should enter the safe Phase 3 path");
        };
        let blocked = record_scheduled_goal_result(
            &mut scheduling,
            ScheduledGoalResult {
                job_id: launch.job_id,
                attempt_id: launch.attempt_id,
                phase_three_goal_id: GoalId::new("phase3-failed-goal").unwrap(),
                action_digest: launch.action_digest,
                idempotency_key: launch.idempotency_key,
                tool_invocation_id: "phase3-invocation-failed".into(),
                tool_result_reference: "tool-result:runtime-inspect:failed".into(),
                execution_succeeded: false,
                verification: None,
                failure: Some(ScheduledFailure {
                    code: "tool_failed".into(),
                    message: "Runtime inspection returned a verified tool failure".into(),
                    retryable: true,
                    permanent: false,
                    evidence_reference: Some("log:runtime-inspect:failed".into()),
                }),
                completed_at_unix_ms: START + 1,
            },
        )
        .unwrap();
        assert_eq!(blocked.status, ScheduledJobStatus::Blocked);
        assert_eq!(blocked.blocker.as_ref().unwrap().code, "tool_failed");
        assert!(scheduling.notifications().iter().any(|notification| {
            notification.kind == SchedulerNotificationKind::RetryRequired
                && notification.job_id.as_ref() == Some(&job_id)
        }));
    }
}
