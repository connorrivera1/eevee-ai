//! Desktop bridge between canonical agent execution and the existing Phase 3
//! registered-tool goal executor.
//!
//! The bridge persists no raw tool output in agent projections. Phase 3 remains
//! authoritative for tool schemas, permission checks, approvals, receipts, and
//! verification; the agent execution completes only after that goal reports
//! direct verified evidence.

use eevee_actions::{
    AgentExecutionAttemptId, AgentExecutionFailure, AgentExecutionId, AgentResourceUsage,
    AgentTaskId, ApprovalRequirement, CostAccounting, ExecutionFailure, FailureCategory, GoalId,
    ToolInvocation, ToolInvocationOutcome, ToolInvocationReceipt,
};
use eevee_runtime::{
    AgentExecutionUiProjection, EeveeRuntime, GoalDispatch, GoalReceiptSummary,
    RegisteredGoalRequest, RegisteredToolAgentTaskRequest, registered_tool_agent_task,
    registered_tool_completion_evidence, registered_tool_worker_result,
};
use serde::Serialize;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use super::goal_tools::{self, GoalToolExecutionContext};

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub(crate) enum DesktopAgentDelegationOutcome {
    Completed {
        phase3: GoalReceiptSummary,
        agent: AgentExecutionUiProjection,
    },
    AwaitingApproval {
        goal_id: String,
        phase3_approval_id: String,
        agent_approval_id: String,
        agent: AgentExecutionUiProjection,
    },
    FailedVerification {
        phase3: GoalReceiptSummary,
        agent: AgentExecutionUiProjection,
    },
}

#[derive(Clone, Debug)]
pub(crate) struct DesktopAgentDelegationRequest {
    pub execution_id: AgentExecutionId,
    pub task_id: AgentTaskId,
    pub attempt_id: AgentExecutionAttemptId,
    pub idempotency_key: String,
    pub goal: RegisteredGoalRequest,
    pub created_at_unix_ms: u64,
}

pub(crate) async fn execute_registered_tool_agent_delegation(
    runtime: &mut EeveeRuntime,
    request: DesktopAgentDelegationRequest,
    context: GoalToolExecutionContext,
) -> Result<DesktopAgentDelegationOutcome, String> {
    let descriptor = runtime
        .tool_registry()
        .require_available(&request.goal.tool_id)?
        .clone();
    runtime
        .tool_registry()
        .validate_input(&descriptor.id, &request.goal.arguments)?;
    let tool_arguments_digest = typed_arguments_digest(&request.goal.arguments)?;
    let objective = request.goal.objective.clone();
    let dispatch = runtime.create_registered_goal_at(request.goal, request.created_at_unix_ms)?;

    match dispatch {
        GoalDispatch::Execute {
            goal_id,
            invocation,
        } => {
            // The refusal here used to be "read-only or nothing", which meant
            // an agent she dispatched herself could look but never act — the
            // exact ceiling the owner keeps hitting. The rule is his rule:
            // only the confirm set (money, secrets, publish/as-him — see
            // `requires_owner_confirmation`) needs his word, and those never
            // arrive on this Execute arm because their descriptors still carry
            // `ApprovalRequirement::Always`. Everything else runs, and the
            // agent-execution ledger plus the machine-access record say it ran.
            //
            // Every exit between here and the receipt goes through
            // `abandon_unstarted_delegation`. The goal is already `executing`
            // by this line — `create_registered_goal_at` above started its step
            // and prepared its invocation — so a bare `?` returns the error to
            // the caller and leaves the goal running forever with nothing on
            // the way to finish it. That is not hypothetical: on 2026-08-05 the
            // enqueue below failed with "Worker
            // 'eevee.worker.registered-tool-executor' was not found" (the
            // pre-rename registry, since migrated in `eevee-db`), and goals 13
            // through 16 in his audit log each sat `executing` — one of them
            // for five hours — until an application restart's recovery pass
            // closed them. She read that state and told him a job was in
            // flight when nothing was running.
            if descriptor.approval_requirement != ApprovalRequirement::Never
                || eevee_actions::reversal::requires_owner_confirmation(&descriptor.id).is_some()
            {
                return Err(abandon_unstarted_delegation(
                    runtime,
                    &goal_id,
                    &invocation,
                    request.created_at_unix_ms,
                    DELEGATION_REFUSED,
                    "Only tools outside the owner's confirm set may execute without exact approval"
                        .into(),
                ));
            }
            let task = match registered_tool_agent_task(RegisteredToolAgentTaskRequest {
                task_id: request.task_id,
                goal_id: goal_id.clone(),
                step_id: invocation.step_id.clone(),
                objective,
                tool_id: descriptor.id.clone(),
                tool_version: descriptor.version.clone(),
                tool_arguments_digest,
                approval_required: false,
                idempotency_key: request.idempotency_key,
                timeout_ms: descriptor.timeout_ms,
                created_at_unix_ms: request.created_at_unix_ms,
            }) {
                Ok(task) => task,
                Err(error) => {
                    return Err(abandon_unstarted_delegation(
                        runtime,
                        &goal_id,
                        &invocation,
                        request.created_at_unix_ms,
                        "agent_task_invalid",
                        error,
                    ));
                }
            };
            if let Err(error) = runtime.enqueue_agent_execution(
                request.execution_id.clone(),
                task,
                request.created_at_unix_ms,
            ) {
                return Err(abandon_unstarted_delegation(
                    runtime,
                    &goal_id,
                    &invocation,
                    request.created_at_unix_ms,
                    "agent_execution_not_enqueued",
                    error.to_string(),
                ));
            }
            if let Err(error) = runtime.start_agent_execution(
                &request.execution_id,
                request.attempt_id,
                None,
                request.created_at_unix_ms,
            ) {
                return Err(abandon_unstarted_delegation(
                    runtime,
                    &goal_id,
                    &invocation,
                    request.created_at_unix_ms,
                    "agent_execution_not_started",
                    error.to_string(),
                ));
            }

            let receipt =
                goal_tools::execute_registered_tool(runtime.tool_registry(), &invocation, &context)
                    .await;
            let summary = match runtime.record_registered_goal_receipt(&goal_id, receipt.clone()) {
                Ok(summary) => summary,
                Err(error) => {
                    runtime
                        .fail_agent_execution(
                            &request.execution_id,
                            AgentExecutionFailure {
                                code: "phase3_receipt_rejected".into(),
                                message: "Phase 3 rejected the registered-tool receipt".into(),
                                retryable: false,
                            },
                            receipt.completed_at_unix_ms,
                        )
                        .map_err(|failure| failure.to_string())?;
                    return Err(error);
                }
            };
            let output_bytes = receipt
                .output
                .as_ref()
                .and_then(|output| serde_json::to_vec(output).ok())
                .map_or(0, |bytes| bytes.len() as u64);
            let usage = AgentResourceUsage {
                wall_clock_ms: receipt
                    .completed_at_unix_ms
                    .saturating_sub(receipt.started_at_unix_ms),
                tool_calls: 1,
                output_bytes,
                cost: CostAccounting::Unavailable {
                    reason: "Local registered-tool execution has no provider cost meter".into(),
                },
            };
            runtime
                .record_agent_execution_result(
                    &request.execution_id,
                    registered_tool_worker_result(&summary, usage, receipt.completed_at_unix_ms)?,
                    receipt.completed_at_unix_ms,
                )
                .map_err(|error| error.to_string())?;

            let proof = registered_tool_completion_evidence(
                runtime
                    .agent_execution_coordinator()
                    .service()
                    .execution(&request.execution_id)
                    .map_err(|error| error.to_string())?,
                &summary,
                receipt.completed_at_unix_ms,
            );
            if let Ok(proof) = proof {
                let agent = runtime
                    .complete_agent_execution_verification(
                        &request.execution_id,
                        vec![proof],
                        receipt.completed_at_unix_ms,
                    )
                    .map_err(|error| error.to_string())?;
                return Ok(DesktopAgentDelegationOutcome::Completed {
                    phase3: summary,
                    agent,
                });
            }

            let agent = runtime
                .complete_agent_execution_verification(
                    &request.execution_id,
                    Vec::new(),
                    receipt.completed_at_unix_ms,
                )
                .map_err(|error| error.to_string())?;
            Ok(DesktopAgentDelegationOutcome::FailedVerification {
                phase3: summary,
                agent,
            })
        }
        GoalDispatch::AwaitingApproval {
            goal_id,
            approval_id,
        } => {
            let step_id = first_goal_step_id(runtime, &goal_id)?;
            let task = registered_tool_agent_task(RegisteredToolAgentTaskRequest {
                task_id: request.task_id,
                goal_id: goal_id.clone(),
                step_id,
                objective,
                tool_id: descriptor.id,
                tool_version: descriptor.version,
                tool_arguments_digest,
                approval_required: true,
                idempotency_key: request.idempotency_key,
                timeout_ms: descriptor.timeout_ms,
                created_at_unix_ms: request.created_at_unix_ms,
            })?;
            let agent = runtime
                .enqueue_agent_execution(
                    request.execution_id.clone(),
                    task,
                    request.created_at_unix_ms,
                )
                .map_err(|error| error.to_string())?;
            let agent_approval_id = runtime
                .request_agent_execution_approval(&request.execution_id, request.created_at_unix_ms)
                .map_err(|error| error.to_string())?;
            Ok(DesktopAgentDelegationOutcome::AwaitingApproval {
                goal_id: goal_id.to_string(),
                phase3_approval_id: approval_id,
                agent_approval_id,
                agent,
            })
        }
        GoalDispatch::Verifying { goal_id } => Err(format!(
            "New agent delegation unexpectedly entered verifier-only recovery for '{goal_id}'"
        )),
        GoalDispatch::Blocked { goal_id, reason } => Err(format!(
            "Registered goal '{goal_id}' was blocked before worker execution: {reason}"
        )),
    }
}

/// The one abandonment cause that is a decision rather than a fault.
const DELEGATION_REFUSED: &str = "delegation_refused";

/// Close a goal whose worker never started, and hand back the same error.
///
/// The Phase 3 goal is authoritative for what is running, and it has already
/// been told a tool is in flight. Nothing downstream will ever contradict that
/// if the delegation dies before its worker exists: no receipt is coming, no
/// timeout fires, and restart recovery is the only thing that eventually
/// notices. Recording a failed receipt for the invocation Phase 3 itself
/// prepared is the same closer the real execution path uses, so the step fails,
/// the goal blocks with a reason, and `resume_registered_goal` can retry it
/// once the cause is fixed.
///
/// The receipt is best-effort on purpose. If Phase 3 rejects it the caller
/// still gets the original error — swallowing that to report a bookkeeping
/// failure instead would hide the thing that actually broke.
fn abandon_unstarted_delegation(
    runtime: &mut EeveeRuntime,
    goal_id: &GoalId,
    invocation: &ToolInvocation,
    created_at_unix_ms: u64,
    code: &str,
    error: String,
) -> String {
    let receipt = ToolInvocationReceipt {
        invocation_id: invocation.invocation_id.clone(),
        outcome: ToolInvocationOutcome::Failed,
        output: None,
        failure: Some(ExecutionFailure {
            category: FailureCategory::Dependency,
            code: code.into(),
            message: error.clone(),
            // The environmental causes — a missing worker, a rejected task, a
            // duplicate execution id — are worth the same request again once
            // whatever broke is repaired. The confirm-set refusal is not: it
            // is a decision about this exact tool and it will hold every time,
            // so `resume_registered_goal` should refuse rather than re-refuse.
            retryable: code != DELEGATION_REFUSED,
        }),
        started_at_unix_ms: created_at_unix_ms,
        completed_at_unix_ms: created_at_unix_ms,
        provider_receipt_id: None,
    };
    let _ = runtime.record_registered_goal_receipt(goal_id, receipt);
    error
}

fn first_goal_step_id(
    runtime: &EeveeRuntime,
    goal_id: &GoalId,
) -> Result<eevee_actions::StepId, String> {
    runtime
        .goal_execution()
        .goal(goal_id)
        .map_err(|error| error.to_string())?
        .plan
        .as_ref()
        .and_then(|plan| plan.steps.first())
        .map(|step| step.id.clone())
        .ok_or_else(|| format!("Registered goal '{goal_id}' has no executable step"))
}

fn typed_arguments_digest(arguments: &Value) -> Result<String, String> {
    fn canonical(value: &Value) -> Value {
        match value {
            Value::Object(object) => {
                let mut keys = object.keys().collect::<Vec<_>>();
                keys.sort();
                Value::Object(Map::from_iter(
                    keys.into_iter()
                        .map(|key| (key.clone(), canonical(&object[key]))),
                ))
            }
            Value::Array(values) => Value::Array(values.iter().map(canonical).collect()),
            _ => value.clone(),
        }
    }
    eevee_actions::validate_secret_safe_value(arguments)?;
    let bytes = serde_json::to_vec(&canonical(arguments)).map_err(|error| error.to_string())?;
    Ok(format!("{:x}", Sha256::digest(bytes)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use eevee_actions::{AgentExecutionStatus, GoalStatus};
    use std::path::PathBuf;

    fn context(runtime_status: &str) -> GoalToolExecutionContext {
        GoalToolExecutionContext {
            artifact_root: PathBuf::from("/tmp/eevee-agent-integration-artifacts"),
            runtime: goal_tools::RuntimeInspection {
                runtime_status: runtime_status.into(),
                kernel_status: "ready".into(),
                application_state: "idle".into(),
            },
            authorization: None,
            hermes_connectivity: None,
            current_information: None,
            machine_access: None,
            memory_recall: None,
            reminders: None,
            // Nothing under test here reaches a calendar.
            calendar: None,
            outside_world: None,
            owner_profile: None,
            owner_text: None,
        }
    }

    fn request(
        id: &str,
        tool_id: &str,
        arguments: Value,
        exact_scope: Option<String>,
        consequence: Option<String>,
    ) -> DesktopAgentDelegationRequest {
        DesktopAgentDelegationRequest {
            execution_id: AgentExecutionId::new(format!("execution-{id}")).unwrap(),
            task_id: AgentTaskId::new(format!("task-{id}")).unwrap(),
            attempt_id: AgentExecutionAttemptId::new(format!("attempt-{id}")).unwrap(),
            idempotency_key: format!("key-{id}"),
            goal: RegisteredGoalRequest {
                owner_request: format!("Execute {tool_id} through the canonical agent"),
                objective: format!("Verify {tool_id} through Phase 3"),
                tool_id: tool_id.into(),
                arguments,
                exact_scope,
                consequence,
                context_fingerprint: Some(format!("context-{id}")),
            },
            created_at_unix_ms: 100,
        }
    }

    #[tokio::test]
    async fn read_only_delegation_executes_phase3_tool_and_completes_with_evidence() {
        let mut runtime = EeveeRuntime::start();
        let outcome = execute_registered_tool_agent_delegation(
            &mut runtime,
            request(
                "read",
                "eevee.runtime.inspect",
                serde_json::json!({}),
                None,
                None,
            ),
            context("ready"),
        )
        .await
        .unwrap();
        let DesktopAgentDelegationOutcome::Completed { phase3, agent } = outcome else {
            panic!("read-only delegation should complete");
        };
        assert_eq!(phase3.status, GoalStatus::Completed);
        assert!(phase3.verified);
        assert_eq!(agent.status, AgentExecutionStatus::Completed);
        assert_eq!(agent.verified_evidence_ids.len(), 1);
        assert_eq!(agent.tool_calls_used, 1);
        assert_eq!(
            runtime.snapshot().agent_executions,
            vec![agent],
            "the desktop bridge must project through runtime-owned durable state"
        );
    }

    /// The production bridge, not the runtime primitive underneath it.
    ///
    /// This is the path the owner's machine actually takes when he asks whether
    /// his agents are operational, and it is the one that has to leave a trace.
    /// `agent_reports` read zero on his machine for the life of the database
    /// while this exact function ran and completed successfully — the execution
    /// finished, the evidence verified, and nothing wrote down that any of it
    /// had happened.
    #[tokio::test]
    async fn a_delegation_through_the_desktop_bridge_files_a_report() {
        let mut runtime = EeveeRuntime::start();
        execute_registered_tool_agent_delegation(
            &mut runtime,
            request(
                "reported",
                "eevee.runtime.inspect",
                serde_json::json!({}),
                None,
                None,
            ),
            context("ready"),
        )
        .await
        .unwrap();

        let reports = runtime.snapshot().agent_reports;
        assert_eq!(
            reports.len(),
            1,
            "a verified delegation leaves exactly one report behind"
        );
        assert_eq!(
            reports[0].status,
            eevee_actions::AgentReportStatus::Completed
        );
        assert!(
            !reports[0].verification_evidence.is_empty(),
            "and it carries the evidence, so 'can I trust it' has an answer \
             that is not 'because she said so'"
        );
    }

    #[tokio::test]
    async fn consequential_delegation_waits_without_executing_the_tool() {
        let mut runtime = EeveeRuntime::start();
        // The consequential exemplar must still carry `Always` and be both
        // available and inside the worker's wall-clock budget.
        // `write_artifact` stood here until local writes stopped asking; a
        // push's 120s timeout busts the budget and navigation has no Phase 3
        // executor, which leaves the enrolment commit — the click that is his
        // identity confirmation, and therefore still waits.
        let outcome = execute_registered_tool_agent_delegation(
            &mut runtime,
            request(
                "approval",
                "eevee.voice.learn_mine",
                serde_json::json!({}),
                Some("owner voiceprint".into()),
                Some("Commits the collected turns as the owner's voice".into()),
            ),
            context("ready"),
        )
        .await
        .unwrap();
        let DesktopAgentDelegationOutcome::AwaitingApproval {
            goal_id,
            phase3_approval_id,
            agent_approval_id,
            agent,
        } = outcome
        else {
            panic!("consequential delegation should await approval");
        };
        assert!(!phase3_approval_id.is_empty());
        assert!(!agent_approval_id.is_empty());
        assert_eq!(agent.status, AgentExecutionStatus::AwaitingApproval);
        let goal = runtime
            .goal_execution()
            .goal(&GoalId::new(goal_id).unwrap())
            .unwrap();
        assert_eq!(goal.status, GoalStatus::AwaitingApproval);
        assert!(goal.execution_attempts.is_empty());
        assert_eq!(runtime.snapshot().agent_executions, vec![agent]);
    }

    /// A delegation that never reaches its worker must not stay "running".
    ///
    /// This is the shape of the failure his machine actually took. The enqueue
    /// below fails for a different reason than his did — a duplicate execution
    /// id here, a pre-rename worker registry there — but it fails at the same
    /// line, after `create_registered_goal_at` has already marked the goal
    /// `executing` and prepared its invocation. Before this test, the error
    /// went back to the caller and the goal stayed `executing` with no attempt
    /// left to finish it: `eevee.runtime.inspect` goals 13 through 16 sat that
    /// way in his audit log, one for five hours, each closed only by the next
    /// application restart. Anything reading the goal in between — the mission
    /// control snapshot, and therefore her — saw a job in flight that had no
    /// worker behind it.
    #[tokio::test]
    async fn a_delegation_that_never_starts_its_worker_does_not_stay_executing() {
        let mut runtime = EeveeRuntime::start();
        let first = request(
            "collision",
            "eevee.runtime.inspect",
            serde_json::json!({}),
            None,
            None,
        );
        execute_registered_tool_agent_delegation(&mut runtime, first.clone(), context("ready"))
            .await
            .expect("the first delegation runs normally");

        // Same execution id, so the enqueue is rejected — the goal for THIS
        // request is created and executing by then.
        let mut collided = request(
            "collision-second",
            "eevee.runtime.inspect",
            serde_json::json!({}),
            None,
            None,
        );
        collided.execution_id = first.execution_id.clone();
        let goals_before = runtime.goal_execution().goals().count();
        let error =
            execute_registered_tool_agent_delegation(&mut runtime, collided, context("ready"))
                .await
                .expect_err("a duplicate execution id cannot be enqueued");
        assert!(
            !error.trim().is_empty(),
            "the caller still learns why the delegation failed"
        );

        let stranded = runtime
            .goal_execution()
            .goals()
            .find(|goal| !goal.status.is_terminal() && goal.status != GoalStatus::Blocked)
            .map(|goal| format!("{} is {:?}", goal.id, goal.status));
        assert_eq!(
            stranded, None,
            "no goal may be left mid-flight when its worker never started"
        );
        assert_eq!(
            runtime.goal_execution().goals().count(),
            goals_before + 1,
            "the abandoned goal is closed in place, not deleted"
        );
        let closed = runtime
            .goal_execution()
            .goals()
            .filter(|goal| goal.status != GoalStatus::Completed)
            .map(|goal| {
                (
                    goal.status,
                    goal.execution_attempts
                        .last()
                        .and_then(|attempt| attempt.receipt.as_ref())
                        .and_then(|receipt| receipt.failure.as_ref())
                        .map(|failure| failure.code.clone()),
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(
            closed,
            vec![(
                GoalStatus::Failed,
                Some("agent_execution_not_enqueued".into())
            )],
            "and it carries the reason he can act on"
        );
    }

    #[tokio::test]
    async fn failed_phase3_verification_prevents_agent_completion() {
        let mut runtime = EeveeRuntime::start();
        let outcome = execute_registered_tool_agent_delegation(
            &mut runtime,
            request(
                "verification-failure",
                "eevee.runtime.inspect",
                serde_json::json!({}),
                None,
                None,
            ),
            context("degraded"),
        )
        .await
        .unwrap();
        let DesktopAgentDelegationOutcome::FailedVerification { phase3, agent } = outcome else {
            panic!("unverified Phase 3 output must fail agent verification");
        };
        assert!(!phase3.verified);
        assert_ne!(phase3.status, GoalStatus::Completed);
        assert_eq!(agent.status, AgentExecutionStatus::Failed);
        assert_eq!(agent.failure_code.as_deref(), Some("verification_failed"));
        assert!(agent.verified_evidence_ids.is_empty());
        assert_eq!(runtime.snapshot().agent_executions, vec![agent]);
    }

    #[test]
    fn typed_argument_digest_is_canonical_and_rejects_secrets() {
        let left = serde_json::json!({"a":1,"nested":{"b":2,"c":3}});
        let right = serde_json::json!({"nested":{"c":3,"b":2},"a":1});
        assert_eq!(
            typed_arguments_digest(&left).unwrap(),
            typed_arguments_digest(&right).unwrap()
        );
        assert!(
            typed_arguments_digest(&serde_json::json!({
                "access_token":"must-not-enter-agent-state"
            }))
            .is_err()
        );
    }
}
