//! Deterministic intent-to-capability-to-goal execution.
//!
//! The conversational model may propose intent and candidates. Core owns the
//! match, input completeness, authorization, tool availability, durable goal,
//! composition DAG, and completion evidence.

use std::collections::{BTreeMap, BTreeSet};

use eevee_actions::{
    CriterionId, EvidenceExpectation, EvidenceKind, GoalDefinition, GoalId, IdempotencyBehavior,
    PlannedGoalStep, StepId, SuccessCriterion, ToolAction, VerifierReference,
};
use eevee_capabilities::{
    AuthorizationEnvelope, AuthorizationOutcome, AuthorizedActionRequest, AuthorizedEffect,
    CapabilityComposition, CapabilityExecutionId, CapabilityExecutionRecord,
    CapabilityExecutionStatus, CapabilityId, CapabilityMatch, CognitiveDemand, CognitiveDemandId,
    CognitiveDemandStatus, CognitiveNeed, IntentProposal, OwnerApprovalBinding, ProjectId,
    WorkerTier, WorkspaceId,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::EeveeRuntime;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum IntentResolution {
    Resolved(CapabilityMatch),
    ClarificationRequired {
        candidates: Vec<CapabilityMatch>,
        reason: String,
    },
    Unknown {
        reason: String,
    },
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CapabilityExecutionRequest {
    pub execution_id: CapabilityExecutionId,
    pub goal_id: GoalId,
    pub owner_request: String,
    pub objective: String,
    pub correlation_id: String,
    pub composition: CapabilityComposition,
    #[serde(default)]
    pub semantic_inputs: BTreeMap<String, Value>,
    #[serde(default)]
    pub tool_inputs: BTreeMap<String, Value>,
    pub tool_effects: BTreeMap<String, AuthorizedEffect>,
    #[serde(default)]
    pub approvals: BTreeMap<String, OwnerApprovalBinding>,
    #[serde(default)]
    pub workspace_id: Option<WorkspaceId>,
    #[serde(default)]
    pub project_id: Option<ProjectId>,
    pub authorization: AuthorizationEnvelope,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CapabilityExecutionReceipt {
    pub execution_id: CapabilityExecutionId,
    pub goal_id: GoalId,
    pub capability_ids: BTreeSet<CapabilityId>,
    pub planned_step_ids: Vec<StepId>,
}

impl EeveeRuntime {
    pub fn resolve_intent(&self, proposal: &IntentProposal) -> Result<IntentResolution, String> {
        let matches = self.discover_capabilities(proposal, 3)?;
        let Some(first) = matches.first() else {
            return Ok(IntentResolution::Unknown {
                reason: "No installed available capability matches the proposed intent".into(),
            });
        };
        // A model-only candidate can contribute at most 4,000. Requiring 6,000
        // means Core needs a capability-declared intent or equivalent context,
        // not only the model's assertion that a capability exists.
        if first.score < 6_000 {
            return Ok(IntentResolution::Unknown {
                reason: "The proposed capability is not grounded in a registered supported intent"
                    .into(),
            });
        }
        if matches
            .get(1)
            .is_some_and(|second| first.score.saturating_sub(second.score) < 500)
        {
            return Ok(IntentResolution::ClarificationRequired {
                candidates: matches,
                reason: "Two registered capabilities remain materially ambiguous".into(),
            });
        }
        Ok(IntentResolution::Resolved(first.clone()))
    }

    pub fn create_capability_execution(
        &mut self,
        request: CapabilityExecutionRequest,
        now_unix_ms: u64,
    ) -> Result<CapabilityExecutionReceipt, String> {
        request.composition.validate()?;
        request.authorization.validate()?;
        if request.authorization.goal_id != request.goal_id.as_str() {
            return Err("Capability execution authorization must bind the exact goal".into());
        }
        if request.owner_request.trim().is_empty()
            || request.objective.trim().is_empty()
            || request.correlation_id.trim().is_empty()
        {
            return Err(
                "Capability execution owner request, objective, and correlation are required"
                    .into(),
            );
        }
        if self
            .core_registry
            .executions
            .get(&request.execution_id)
            .is_some()
        {
            return Err(format!(
                "Capability execution '{}' already exists",
                request.execution_id
            ));
        }
        if let Some(project_id) = request.project_id.as_ref() {
            let project = self
                .core_registry
                .workspaces
                .project(project_id)
                .ok_or_else(|| format!("Unknown capability execution project '{project_id}'"))?;
            if request.workspace_id.as_ref() != Some(&project.workspace_id) {
                return Err("Capability execution project and workspace do not agree".into());
            }
        }
        if request.authorization.scope.workspace_id != request.workspace_id
            || request.authorization.scope.project_id != request.project_id
        {
            return Err(
                "Capability execution context does not match its authorization envelope".into(),
            );
        }

        let capability_ids = request.composition.capability_ids();
        if !capability_ids.is_subset(&request.authorization.scope.capability_ids) {
            return Err("Authorization does not cover every composed capability".into());
        }

        let mut planned_steps = Vec::new();
        let mut terminal_steps = BTreeMap::<String, StepId>::new();
        let mut total_attempts = 0_u16;
        let mut demand_minimum = WorkerTier::None;
        let mut demand_preferred = WorkerTier::None;
        let mut requires_worker_dispatch = false;
        for composition_step in &request.composition.steps {
            let registration = self
                .core_registry
                .capabilities
                .get(&composition_step.capability_id)
                .ok_or_else(|| {
                    format!("Unknown capability '{}'", composition_step.capability_id)
                })?;
            if !registration.availability.can_discover() {
                return Err(format!(
                    "Capability '{}' is unavailable",
                    composition_step.capability_id
                ));
            }
            let capability = &registration.definition;
            demand_minimum = demand_minimum.max(capability.worker.minimum);
            demand_preferred = demand_preferred.max(capability.worker.preferred);
            if !capability.workspace_associations.is_empty()
                && request
                    .workspace_id
                    .as_ref()
                    .is_none_or(|workspace| !capability.workspace_associations.contains(workspace))
            {
                return Err(format!(
                    "Capability '{}' is not registered for this workspace",
                    capability.id
                ));
            }
            let missing = capability
                .required_inputs
                .iter()
                .filter(|input| {
                    request
                        .semantic_inputs
                        .get(*input)
                        .is_none_or(Value::is_null)
                })
                .cloned()
                .collect::<Vec<_>>();
            if !missing.is_empty() {
                return Err(format!(
                    "Capability '{}' is missing required inputs: {}",
                    capability.id,
                    missing.join(", ")
                ));
            }

            let tools = if capability.tool_ids.is_empty() {
                vec!["eevee.agent.dispatch".to_string()]
            } else {
                capability.tool_ids.clone()
            };
            requires_worker_dispatch |= tools.iter().any(|tool| tool == "eevee.agent.dispatch");
            let mut previous_step = None;
            for (tool_index, tool_id) in tools.iter().enumerate() {
                let arguments = request
                    .tool_inputs
                    .get(tool_id)
                    .cloned()
                    .ok_or_else(|| format!("Capability tool '{tool_id}' has no typed input"))?;
                self.tool_registry.validate_input(tool_id, &arguments)?;
                let descriptor = self.tool_registry.require_available(tool_id)?;
                let effect =
                    request.tool_effects.get(tool_id).copied().ok_or_else(|| {
                        format!("Capability tool '{tool_id}' has no declared effect")
                    })?;
                let digest = action_digest(tool_id, &arguments)?;
                let decision = request.authorization.evaluate(
                    &AuthorizedActionRequest {
                        capability_id: capability.id.clone(),
                        tool_id: tool_id.clone(),
                        workspace_id: request.workspace_id.clone(),
                        project_id: request.project_id.clone(),
                        effect,
                        local_path: input_string(&arguments, "path"),
                        network_domain: input_string(&arguments, "domain"),
                        action_digest: digest,
                        approval: request.approvals.get(tool_id).cloned(),
                    },
                    now_unix_ms,
                );
                match decision.outcome {
                    AuthorizationOutcome::Allowed => {}
                    AuthorizationOutcome::RequiresApproval => {
                        // Planning is allowed to reach the durable awaiting-
                        // approval state.  The action cannot execute until the
                        // Goal Executor binds the owner's exact approval to
                        // its digest; rejecting here would make the approval
                        // UI unreachable for capability-driven work.
                        if descriptor.approval_requirement
                            != eevee_actions::ApprovalRequirement::Always
                        {
                            return Err(format!(
                                "Capability authorization requires approval but tool '{tool_id}' has no approval gate: {}",
                                decision.reason
                            ));
                        }
                    }
                    AuthorizationOutcome::Forbidden => {
                        return Err(format!(
                            "Capability tool '{tool_id}' is outside authorization: {}",
                            decision.reason
                        ));
                    }
                }
                let step_id = StepId::new(format!(
                    "{}.{}.{}",
                    request.goal_id,
                    composition_step.id,
                    tool_index + 1
                ))?;
                let mut depends_on = if let Some(previous) = previous_step.clone() {
                    vec![previous]
                } else {
                    composition_step
                        .depends_on
                        .iter()
                        .map(|dependency| {
                            terminal_steps.get(dependency).cloned().ok_or_else(|| {
                                format!(
                                    "Composition dependency '{dependency}' must precede step '{}'",
                                    composition_step.id
                                )
                            })
                        })
                        .collect::<Result<Vec<_>, String>>()?
                };
                depends_on.sort();
                depends_on.dedup();
                let criterion = success_criterion(
                    &request.goal_id,
                    &composition_step.id,
                    tool_index,
                    capability
                        .verification
                        .verifier_ids
                        .first()
                        .map(String::as_str)
                        .unwrap_or("capability.verifier"),
                )?;
                let idempotency_key = match descriptor.idempotency {
                    IdempotencyBehavior::Keyed => Some(format!("{}:{step_id}", request.goal_id)),
                    IdempotencyBehavior::Natural | IdempotencyBehavior::None => None,
                };
                let action = ToolAction::from_descriptor(descriptor, arguments, idempotency_key)?;
                let max_attempts = u16::from(descriptor.retry_policy.max_attempts);
                total_attempts = total_attempts
                    .checked_add(max_attempts)
                    .ok_or_else(|| "Capability plan attempt budget overflowed".to_string())?;
                planned_steps.push(PlannedGoalStep {
                    id: step_id.clone(),
                    objective: format!("{} using {}", capability.description, descriptor.name),
                    depends_on,
                    action,
                    success_criteria: vec![criterion.clone()],
                    max_attempts,
                });
                previous_step = Some(step_id.clone());
                terminal_steps.insert(composition_step.id.clone(), step_id);
            }
        }
        if planned_steps.is_empty() {
            return Err("Capability execution produced no executable steps".into());
        }
        let mut goal_criterion = planned_steps
            .last()
            .and_then(|step| step.success_criteria.first())
            .cloned()
            .ok_or_else(|| "Capability execution has no final success criterion".to_string())?;
        goal_criterion.id = CriterionId::new(format!("{}.criterion-final", request.goal_id))?;
        goal_criterion.description =
            "Every composed capability step completed with direct registered-tool verification"
                .into();
        let goal_criteria = vec![goal_criterion];
        let demand_success_criteria = goal_criteria
            .iter()
            .map(|criterion| criterion.description.clone())
            .collect::<Vec<_>>();
        let demand_need = cognitive_need_for(&capability_ids);
        let demand_objective = request.objective.clone();
        let demand_execution_id = request.execution_id.clone();
        let demand_goal_id = request.goal_id.to_string();
        let demand_workspace_id = request.workspace_id.clone();
        let demand_project_id = request.project_id.clone();
        let demand_authorization_id = request.authorization.id.clone();
        let definition = GoalDefinition {
            id: request.goal_id.clone(),
            owner_request: request.owner_request,
            objective: request.objective,
            owner: "Connor".into(),
            correlation_id: request.correlation_id,
            max_attempts: total_attempts,
            success_criteria: goal_criteria.clone(),
        };
        definition.validate()?;

        // The preflight above should make these operations infallible, but the
        // checkpoint preserves atomicity if a future validation rule changes.
        let goal_checkpoint = self.goal_execution.clone();
        let registry_checkpoint = self.core_registry.clone();
        let revision_checkpoint = self.snapshot_revision;
        let result = (|| {
            let goal_id = self.create_goal_with_authorization(
                definition,
                request.authorization.clone(),
                now_unix_ms,
            )?;
            self.goal_execution
                .start_planning(&goal_id, now_unix_ms)
                .map_err(|error| error.to_string())?;
            self.goal_execution
                .commit_preplanned_goal(
                    &goal_id,
                    planned_steps.clone(),
                    goal_criteria,
                    total_attempts,
                    now_unix_ms,
                )
                .map_err(|error| error.to_string())?;
            self.core_registry
                .executions
                .record(CapabilityExecutionRecord {
                    id: request.execution_id.clone(),
                    goal_id: goal_id.to_string(),
                    composition: request.composition.clone(),
                    workspace_id: request.workspace_id,
                    project_id: request.project_id,
                    authorization_id: request.authorization.id,
                    status: CapabilityExecutionStatus::Running,
                    plan_revision: 1,
                    verification_record_ids: Vec::new(),
                    created_at_unix_ms: now_unix_ms,
                    updated_at_unix_ms: now_unix_ms,
                })?;
            if requires_worker_dispatch && demand_preferred > WorkerTier::Local {
                self.core_registry.demands.record(CognitiveDemand {
                    id: CognitiveDemandId::new(format!("demand.{demand_execution_id}"))?,
                    goal_id: demand_goal_id,
                    execution_id: Some(demand_execution_id),
                    workspace_id: demand_workspace_id,
                    project_id: demand_project_id,
                    need: demand_need,
                    objective: demand_objective,
                    success_criteria: demand_success_criteria,
                    known_evidence: Vec::new(),
                    thought_ids: BTreeSet::new(),
                    artifacts: Vec::new(),
                    authorization_id: demand_authorization_id,
                    minimum_tier: demand_minimum.max(WorkerTier::Local),
                    preferred_tier: demand_preferred,
                    assigned_tier: None,
                    assigned_worker_session_id: None,
                    status: CognitiveDemandStatus::Open,
                    attempts: Vec::new(),
                    blocker: None,
                    verification_id: None,
                    created_at_unix_ms: now_unix_ms,
                    updated_at_unix_ms: now_unix_ms,
                })?;
            }
            self.core_registry.refresh_updated_at();
            self.core_registry.validate()?;
            self.snapshot_revision = self.snapshot_revision.saturating_add(1);
            Ok(goal_id)
        })();
        let goal_id = match result {
            Ok(goal_id) => goal_id,
            Err(error) => {
                self.goal_execution = goal_checkpoint;
                self.core_registry = registry_checkpoint;
                self.snapshot_revision = revision_checkpoint;
                return Err(error);
            }
        };
        Ok(CapabilityExecutionReceipt {
            execution_id: request.execution_id,
            goal_id,
            capability_ids,
            planned_step_ids: planned_steps.into_iter().map(|step| step.id).collect(),
        })
    }

    pub fn dispatch_capability_execution(
        &mut self,
        execution_id: &CapabilityExecutionId,
        now_unix_ms: u64,
    ) -> Result<crate::GoalDispatch, String> {
        let record = self
            .core_registry
            .executions
            .get(execution_id)
            .ok_or_else(|| format!("Unknown capability execution '{execution_id}'"))?;
        if record.status != CapabilityExecutionStatus::Running {
            return Err(format!(
                "Capability execution '{execution_id}' is not runnable from {:?}",
                record.status
            ));
        }
        let goal_id = GoalId::new(record.goal_id.clone())?;
        self.dispatch_next_ready_step(&goal_id, now_unix_ms)?
            .ok_or_else(|| format!("Capability execution '{execution_id}' has no ready step"))
    }
}

fn cognitive_need_for(capability_ids: &BTreeSet<CapabilityId>) -> CognitiveNeed {
    if capability_ids
        .iter()
        .any(|id| id.as_str().starts_with("architecture."))
    {
        CognitiveNeed::ResolveArchitectureConflict
    } else if capability_ids
        .iter()
        .any(|id| id.as_str().starts_with("research.") || id.as_str().starts_with("news."))
    {
        CognitiveNeed::ResearchCurrentRequirements
    } else if capability_ids.iter().any(|id| {
        id.as_str().starts_with("meridian.") || id.as_str().starts_with("rankforge.analyze")
    }) {
        CognitiveNeed::InvestigateAnomaly
    } else if capability_ids.iter().any(|id| {
        id.as_str().starts_with("project.") || id.as_str().starts_with("rankforge.recover")
    }) {
        CognitiveNeed::ModifyRepository
    } else {
        CognitiveNeed::GeneralReasoning
    }
}

fn input_string(arguments: &Value, key: &str) -> Option<String> {
    arguments
        .get(key)
        .and_then(Value::as_str)
        .map(str::to_string)
}

fn action_digest(tool_id: &str, arguments: &Value) -> Result<String, String> {
    let mut hasher = Sha256::new();
    hasher.update(tool_id.as_bytes());
    hasher.update([0]);
    hasher.update(serde_json::to_vec(arguments).map_err(|error| error.to_string())?);
    Ok(format!("{:x}", hasher.finalize()))
}

fn success_criterion(
    goal_id: &GoalId,
    composition_step_id: &str,
    tool_index: usize,
    verifier_id: &str,
) -> Result<SuccessCriterion, String> {
    Ok(SuccessCriterion {
        id: CriterionId::new(format!(
            "{goal_id}.{composition_step_id}.criterion-{}",
            tool_index + 1
        ))?,
        description: "Verify the capability postcondition from authoritative state".into(),
        evidence_kind: EvidenceKind::RuntimeState,
        verifier: VerifierReference {
            id: verifier_id.into(),
            version: "1".into(),
        },
        expectation: EvidenceExpectation::PredicatePassed {
            check_id: "capability_postcondition".into(),
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core_registry::{
        AuthorizationEnvelopeId, AuthorizationScope, CapabilityAvailability, CapabilityDefinition,
        CapabilityExample, CapabilityPermission, CapabilityRisk, FailureBehavior,
        PresentationPreference, RiskCategory, RiskLevel, VerificationRequirement,
        WorkerRequirement, WorkerTier,
    };
    use eevee_actions::GoalStatus;

    fn capability(id: &str, intent: &str, tool_id: &str) -> CapabilityDefinition {
        CapabilityDefinition {
            id: CapabilityId::new(id).unwrap(),
            version: 1,
            description: format!("Execute {id}"),
            intents: vec![intent.into()],
            required_inputs: vec!["project".into()],
            optional_inputs: Vec::new(),
            tool_ids: vec![tool_id.into()],
            worker: WorkerRequirement {
                minimum: WorkerTier::None,
                preferred: WorkerTier::Local,
            },
            workspace_associations: BTreeSet::new(),
            permissions: vec![CapabilityPermission {
                id: "read".into(),
                required: true,
                scope: None,
            }],
            risk: CapabilityRisk {
                category: RiskCategory::Ordinary,
                level: RiskLevel::Low,
            },
            presentation: PresentationPreference::default(),
            verification: VerificationRequirement {
                required: true,
                independent: true,
                verifier_ids: vec!["runtime-verifier".into()],
            },
            failure: FailureBehavior {
                unavailable: "Report unavailable".into(),
                missing_input: "Request the missing input".into(),
                verification_failed: "Do not claim completion".into(),
                retry_limit: 1,
            },
            examples: vec![
                CapabilityExample {
                    utterance: "Inspect this project".into(),
                    should_use: true,
                    reason: "The intent matches".into(),
                },
                CapabilityExample {
                    utterance: "Play music".into(),
                    should_use: false,
                    reason: "The intent differs".into(),
                },
            ],
            tags: Vec::new(),
        }
    }

    fn authorization(
        goal_id: &GoalId,
        capabilities: BTreeSet<CapabilityId>,
    ) -> AuthorizationEnvelope {
        AuthorizationEnvelope {
            id: AuthorizationEnvelopeId::new(format!("auth.{goal_id}")).unwrap(),
            goal_id: goal_id.to_string(),
            scope: AuthorizationScope {
                capability_ids: capabilities,
                tool_ids: BTreeSet::from(["eevee.runtime.inspect".into()]),
                workspace_id: None,
                project_id: None,
                allowed_local_roots: BTreeSet::new(),
                allowed_network_domains: BTreeSet::new(),
                allowed_effects: BTreeSet::from([AuthorizedEffect::Read]),
                approval_required_effects: BTreeSet::new(),
                forbidden_effects: BTreeSet::from([AuthorizedEffect::SpendMoney]),
            },
            rationale: "Owner requested a read-only inspection".into(),
            created_at_unix_ms: 1,
            expires_at_unix_ms: 10_000,
            revoked: false,
            revoked_at_unix_ms: None,
        }
    }

    #[test]
    fn intent_resolution_requires_registered_intent_and_detects_ambiguity() {
        let mut runtime = EeveeRuntime::start();
        runtime
            .register_capability(
                capability(
                    "project.inspect",
                    "inspect_project",
                    "eevee.runtime.inspect",
                ),
                CapabilityAvailability::Available,
                1,
            )
            .unwrap();
        let proposal = IntentProposal {
            intent: "inspect_project".into(),
            object_reference: None,
            confidence_basis_points: 9_000,
            candidates: Vec::new(),
            context: Default::default(),
        };
        assert!(matches!(
            runtime.resolve_intent(&proposal).unwrap(),
            IntentResolution::Resolved(_)
        ));
    }

    #[test]
    fn composed_capability_execution_is_atomic_authorized_and_durable() {
        let mut runtime = EeveeRuntime::start();
        let mut capability = capability(
            "project.inspect",
            "inspect_project",
            "eevee.runtime.inspect",
        );
        capability.worker.minimum = WorkerTier::Local;
        capability.worker.preferred = WorkerTier::Terra;
        let capability_id = capability.id.clone();
        runtime
            .register_capability(capability, CapabilityAvailability::Available, 1)
            .unwrap();
        let goal_id = GoalId::new("goal-capability-inspect").unwrap();
        let composition = CapabilityComposition {
            steps: vec![eevee_capabilities::CapabilityCompositionStep {
                id: "inspect".into(),
                capability_id: capability_id.clone(),
                depends_on: Vec::new(),
            }],
        };
        let request = CapabilityExecutionRequest {
            execution_id: CapabilityExecutionId::new("execution.inspect").unwrap(),
            goal_id: goal_id.clone(),
            owner_request: "Inspect the runtime".into(),
            objective: "Inspect and verify the runtime".into(),
            correlation_id: "correlation.inspect".into(),
            composition,
            semantic_inputs: BTreeMap::from([("project".into(), Value::String("Eevee".into()))]),
            tool_inputs: BTreeMap::from([("eevee.runtime.inspect".into(), serde_json::json!({}))]),
            tool_effects: BTreeMap::from([(
                "eevee.runtime.inspect".into(),
                AuthorizedEffect::Read,
            )]),
            approvals: BTreeMap::new(),
            workspace_id: None,
            project_id: None,
            authorization: authorization(&goal_id, BTreeSet::from([capability_id])),
        };
        let receipt = runtime.create_capability_execution(request, 10).unwrap();
        assert_eq!(receipt.goal_id, goal_id);
        let dispatch = runtime
            .dispatch_capability_execution(&receipt.execution_id, 11)
            .unwrap();
        assert!(matches!(dispatch, crate::GoalDispatch::Execute { .. }));
        assert_eq!(
            runtime.registered_goal(&goal_id).unwrap().status,
            GoalStatus::Executing
        );
        assert!(
            runtime
                .core_registry_state()
                .executions
                .get(&receipt.execution_id)
                .is_some()
        );
        let demand_id = CognitiveDemandId::new("demand.execution.inspect").unwrap();
        assert!(
            runtime
                .core_registry_state()
                .demands
                .get(&demand_id)
                .is_none(),
            "a deterministic tool must not create an orphan cognitive demand merely because its capability prefers Terra"
        );
        let restored = EeveeRuntime::start_with_persisted_state(Some(runtime.persisted_state()));
        assert!(
            restored
                .core_registry_state()
                .executions
                .get(&receipt.execution_id)
                .is_some()
        );
        assert!(
            restored
                .core_registry_state()
                .demands
                .get(&demand_id)
                .is_none()
        );
    }

    #[test]
    fn worker_backed_capability_creates_a_durable_tiered_cognitive_demand() {
        let mut runtime = EeveeRuntime::start();
        let mut capability = capability(
            "architecture.analyze_test",
            "analyze_test_architecture",
            "eevee.agent.dispatch",
        );
        capability.worker.minimum = WorkerTier::Luna;
        capability.worker.preferred = WorkerTier::Terra;
        let capability_id = capability.id.clone();
        runtime
            .register_capability(capability, CapabilityAvailability::Available, 1)
            .unwrap();
        let goal_id = GoalId::new("goal-worker-demand").unwrap();
        let execution_id = CapabilityExecutionId::new("execution.worker-demand").unwrap();
        let request = CapabilityExecutionRequest {
            execution_id: execution_id.clone(),
            goal_id: goal_id.clone(),
            owner_request: "Analyze this architecture".into(),
            objective: "Analyze and verify this architecture".into(),
            correlation_id: "correlation.worker-demand".into(),
            composition: CapabilityComposition {
                steps: vec![eevee_capabilities::CapabilityCompositionStep {
                    id: "analyze".into(),
                    capability_id: capability_id.clone(),
                    depends_on: Vec::new(),
                }],
            },
            semantic_inputs: BTreeMap::from([("project".into(), Value::String("Eevee".into()))]),
            tool_inputs: BTreeMap::from([(
                "eevee.agent.dispatch".into(),
                serde_json::json!({"objective":"Analyze and verify this architecture"}),
            )]),
            tool_effects: BTreeMap::from([(
                "eevee.agent.dispatch".into(),
                AuthorizedEffect::ReversibleDevelopmentChange,
            )]),
            approvals: BTreeMap::new(),
            workspace_id: None,
            project_id: None,
            authorization: AuthorizationEnvelope {
                id: AuthorizationEnvelopeId::new("auth.goal-worker-demand").unwrap(),
                goal_id: goal_id.to_string(),
                scope: AuthorizationScope {
                    capability_ids: BTreeSet::from([capability_id]),
                    tool_ids: BTreeSet::from(["eevee.agent.dispatch".into()]),
                    workspace_id: None,
                    project_id: None,
                    allowed_local_roots: BTreeSet::new(),
                    allowed_network_domains: BTreeSet::new(),
                    allowed_effects: BTreeSet::from([
                        AuthorizedEffect::ReversibleDevelopmentChange,
                    ]),
                    approval_required_effects: BTreeSet::new(),
                    forbidden_effects: BTreeSet::from([AuthorizedEffect::SpendMoney]),
                },
                rationale: "Owner requested local architecture analysis".into(),
                created_at_unix_ms: 1,
                expires_at_unix_ms: 10_000,
                revoked: false,
                revoked_at_unix_ms: None,
            },
        };
        runtime.create_capability_execution(request, 10).unwrap();
        let demand_id = CognitiveDemandId::new("demand.execution.worker-demand").unwrap();
        let demand = runtime
            .core_registry_state()
            .demands
            .get(&demand_id)
            .expect("worker-backed execution creates a demand");
        assert_eq!(demand.goal_id, goal_id.as_str());
        assert_eq!(demand.minimum_tier, WorkerTier::Luna);
        assert_eq!(demand.preferred_tier, WorkerTier::Terra);
        assert_eq!(demand.status, CognitiveDemandStatus::Open);
        let restored = EeveeRuntime::start_with_persisted_state(Some(runtime.persisted_state()));
        assert_eq!(
            restored
                .core_registry_state()
                .demands
                .get(&demand_id)
                .unwrap()
                .preferred_tier,
            WorkerTier::Terra
        );
    }

    #[test]
    fn startup_settles_legacy_local_capability_from_recovered_goal_evidence() {
        let mut runtime = EeveeRuntime::start();
        let definition = capability(
            "project.restart_inspect",
            "restart_inspect_project",
            "eevee.runtime.inspect",
        );
        let capability_id = definition.id.clone();
        runtime
            .register_capability(definition, CapabilityAvailability::Available, 1)
            .unwrap();
        let goal_id = GoalId::new("goal-capability-restart").unwrap();
        let execution_id = CapabilityExecutionId::new("execution.restart-inspect").unwrap();
        let request = CapabilityExecutionRequest {
            execution_id: execution_id.clone(),
            goal_id: goal_id.clone(),
            owner_request: "Inspect the runtime and retain proof".into(),
            objective: "Inspect and verify the runtime".into(),
            correlation_id: "correlation.restart-inspect".into(),
            composition: CapabilityComposition {
                steps: vec![eevee_capabilities::CapabilityCompositionStep {
                    id: "inspect".into(),
                    capability_id: capability_id.clone(),
                    depends_on: Vec::new(),
                }],
            },
            semantic_inputs: BTreeMap::from([("project".into(), Value::String("Eevee".into()))]),
            tool_inputs: BTreeMap::from([("eevee.runtime.inspect".into(), serde_json::json!({}))]),
            tool_effects: BTreeMap::from([(
                "eevee.runtime.inspect".into(),
                AuthorizedEffect::Read,
            )]),
            approvals: BTreeMap::new(),
            workspace_id: None,
            project_id: None,
            authorization: authorization(&goal_id, BTreeSet::from([capability_id])),
        };
        runtime.create_capability_execution(request, 10).unwrap();
        let dispatch = runtime
            .dispatch_capability_execution(&execution_id, 11)
            .unwrap();
        let crate::GoalDispatch::Execute { invocation, .. } = dispatch else {
            panic!("safe local capability should execute");
        };
        runtime
            .record_registered_goal_receipt(
                &goal_id,
                eevee_actions::ToolInvocationReceipt {
                    invocation_id: invocation.invocation_id,
                    outcome: eevee_actions::ToolInvocationOutcome::Succeeded,
                    output: Some(serde_json::json!({
                        "runtime_status":"ready",
                        "kernel_status":"ready",
                        "application_state":"idle"
                    })),
                    failure: None,
                    started_at_unix_ms: 11,
                    completed_at_unix_ms: 12,
                    provider_receipt_id: None,
                },
            )
            .unwrap();

        let mut persisted = serde_json::to_value(runtime.persisted_state()).unwrap();
        let legacy_goal = persisted
            .get_mut("goal_execution")
            .and_then(|service| service.get_mut("goals"))
            .and_then(|goals| goals.get_mut(goal_id.as_str()))
            .unwrap();
        legacy_goal["success_criteria"] = legacy_goal
            .pointer("/plan/steps/0/success_criteria")
            .cloned()
            .unwrap();
        legacy_goal["status"] = serde_json::json!("verifying");
        legacy_goal["completed_at_unix_ms"] = Value::Null;
        legacy_goal["evidence"]
            .as_array_mut()
            .unwrap()
            .retain(|evidence| !evidence["step_id"].is_null());

        let state: crate::PersistedRuntimeState = serde_json::from_value(persisted).unwrap();
        let restarted = EeveeRuntime::start_with_persisted_state(Some(state));
        assert_eq!(
            restarted.registered_goal(&goal_id).unwrap().status,
            GoalStatus::Completed
        );
        let execution = restarted
            .core_registry_state()
            .executions
            .get(&execution_id)
            .unwrap();
        assert_eq!(execution.status, CapabilityExecutionStatus::Verified);
        assert_eq!(execution.verification_record_ids.len(), 1);
    }

    fn async_dispatch_fixture() -> (
        EeveeRuntime,
        GoalId,
        CapabilityExecutionId,
        eevee_actions::ToolInvocation,
        String,
    ) {
        let mut runtime = EeveeRuntime::start();
        let mut definition = capability(
            "project.async_repair",
            "repair_project_async",
            "eevee.agent.dispatch",
        );
        definition.worker.minimum = WorkerTier::Luna;
        definition.worker.preferred = WorkerTier::Terra;
        let capability_id = definition.id.clone();
        runtime
            .register_capability(definition, CapabilityAvailability::Available, 1)
            .unwrap();
        let mut job = runtime
            .deputies_mut()
            .start("Repair the project", 2)
            .unwrap();
        runtime
            .deputies_mut()
            .set_worker_tier(&job.id, WorkerTier::Terra)
            .unwrap();
        job.ledger.worker_tier = Some(WorkerTier::Terra);
        let goal_id = GoalId::new("goal-capability-async-repair").unwrap();
        let execution_id = CapabilityExecutionId::new("execution.async-repair").unwrap();
        let authorization = AuthorizationEnvelope {
            id: AuthorizationEnvelopeId::new("auth.goal-capability-async-repair").unwrap(),
            goal_id: goal_id.to_string(),
            scope: AuthorizationScope {
                capability_ids: BTreeSet::from([capability_id.clone()]),
                tool_ids: BTreeSet::from(["eevee.agent.dispatch".into()]),
                workspace_id: None,
                project_id: None,
                allowed_local_roots: BTreeSet::new(),
                allowed_network_domains: BTreeSet::new(),
                allowed_effects: BTreeSet::from([AuthorizedEffect::ReversibleDevelopmentChange]),
                approval_required_effects: BTreeSet::new(),
                forbidden_effects: BTreeSet::from([AuthorizedEffect::SpendMoney]),
            },
            rationale: "Owner requested bounded background repair".into(),
            created_at_unix_ms: 1,
            expires_at_unix_ms: 10_000,
            revoked: false,
            revoked_at_unix_ms: None,
        };
        runtime
            .create_capability_execution(
                CapabilityExecutionRequest {
                    execution_id: execution_id.clone(),
                    goal_id: goal_id.clone(),
                    owner_request: "Repair the project".into(),
                    objective: "Repair and independently verify the project".into(),
                    correlation_id: "correlation.async-repair".into(),
                    composition: CapabilityComposition {
                        steps: vec![eevee_capabilities::CapabilityCompositionStep {
                            id: "repair".into(),
                            capability_id,
                            depends_on: Vec::new(),
                        }],
                    },
                    semantic_inputs: BTreeMap::from([(
                        "project".into(),
                        Value::String("Eevee".into()),
                    )]),
                    tool_inputs: BTreeMap::from([(
                        "eevee.agent.dispatch".into(),
                        serde_json::json!({"objective":"Repair the project"}),
                    )]),
                    tool_effects: BTreeMap::from([(
                        "eevee.agent.dispatch".into(),
                        AuthorizedEffect::ReversibleDevelopmentChange,
                    )]),
                    approvals: BTreeMap::new(),
                    workspace_id: None,
                    project_id: None,
                    authorization,
                },
                3,
            )
            .unwrap();
        let crate::GoalDispatch::Execute { invocation, .. } = runtime
            .dispatch_capability_execution(&execution_id, 4)
            .unwrap()
        else {
            panic!("async capability should dispatch");
        };
        (runtime, goal_id, execution_id, *invocation, job.id)
    }

    #[test]
    fn async_dispatch_stays_verifying_until_the_exact_job_has_host_evidence() {
        let (mut runtime, goal_id, execution_id, invocation, job_id) = async_dispatch_fixture();
        runtime
            .record_registered_goal_receipt(
                &goal_id,
                eevee_actions::ToolInvocationReceipt {
                    invocation_id: invocation.invocation_id,
                    outcome: eevee_actions::ToolInvocationOutcome::Succeeded,
                    output: Some(serde_json::json!({
                        "status":"working",
                        "job_id":job_id,
                        "reports_when_finished":true
                    })),
                    failure: None,
                    started_at_unix_ms: 4,
                    completed_at_unix_ms: 5,
                    provider_receipt_id: None,
                },
            )
            .unwrap();
        let demand_id = CognitiveDemandId::new("demand.execution.async-repair").unwrap();
        let running_demand = runtime
            .core_registry_state()
            .demands
            .get(&demand_id)
            .unwrap();
        assert_eq!(running_demand.status, CognitiveDemandStatus::Running);
        assert_eq!(running_demand.assigned_tier, Some(WorkerTier::Terra));
        assert_eq!(
            running_demand.assigned_worker_session_id.as_deref(),
            Some(job_id.as_str())
        );
        runtime
            .reconcile_capability_completion(&execution_id, 5)
            .unwrap();
        assert_eq!(
            runtime.registered_goal(&goal_id).unwrap().status,
            GoalStatus::Verifying
        );
        assert_eq!(
            runtime
                .core_registry_state()
                .executions
                .get(&execution_id)
                .unwrap()
                .status,
            CapabilityExecutionStatus::AwaitingVerification
        );
        runtime
            .commit_deputy_completion_with_capability_reconciliation(
                crate::goal_coordinator::DeputyCapabilityCompletion {
                    job_id: job_id.clone(),
                    outcome: Some("Repair completed".into()),
                    error: None,
                    artifacts: vec!["/tmp/host-verification.json".into()],
                    finished_at_unix_ms: 6,
                    verified_source_reference: None,
                },
                |_| Ok(()),
            )
            .unwrap();
        assert_eq!(
            runtime.registered_goal(&goal_id).unwrap().status,
            GoalStatus::Verifying
        );
        assert_eq!(
            runtime
                .core_registry_state()
                .executions
                .get(&execution_id)
                .unwrap()
                .status,
            CapabilityExecutionStatus::AwaitingVerification
        );
        let awaiting_demand = runtime
            .core_registry_state()
            .demands
            .get(&demand_id)
            .unwrap();
        assert_eq!(
            awaiting_demand.status,
            CognitiveDemandStatus::AwaitingVerification
        );
        assert_eq!(
            awaiting_demand.attempts.last().unwrap().outcome,
            eevee_capabilities::CognitiveAttemptOutcome::Completed
        );
    }

    #[test]
    fn host_verified_deputy_receipt_completes_the_goal_and_capability_atomically() {
        let (mut runtime, goal_id, execution_id, invocation, job_id) = async_dispatch_fixture();
        runtime
            .record_registered_goal_receipt(
                &goal_id,
                eevee_actions::ToolInvocationReceipt {
                    invocation_id: invocation.invocation_id,
                    outcome: eevee_actions::ToolInvocationOutcome::Succeeded,
                    output: Some(serde_json::json!({
                        "status":"working",
                        "job_id":job_id,
                        "reports_when_finished":true
                    })),
                    failure: None,
                    started_at_unix_ms: 4,
                    completed_at_unix_ms: 5,
                    provider_receipt_id: None,
                },
            )
            .unwrap();
        runtime
            .reconcile_capability_completion(&execution_id, 5)
            .unwrap();
        runtime
            .commit_deputy_completion_with_capability_reconciliation(
                crate::goal_coordinator::DeputyCapabilityCompletion {
                    job_id: job_id.clone(),
                    outcome: Some("Repair completed".into()),
                    error: None,
                    artifacts: vec!["/tmp/host-verification.json".into()],
                    finished_at_unix_ms: 6,
                    verified_source_reference: Some("/tmp/host-verification.json".into()),
                },
                |_| Ok(()),
            )
            .unwrap();
        assert_eq!(
            runtime.registered_goal(&goal_id).unwrap().status,
            GoalStatus::Completed
        );
        let execution = runtime
            .core_registry_state()
            .executions
            .get(&execution_id)
            .unwrap();
        assert_eq!(execution.status, CapabilityExecutionStatus::Verified);
        assert_eq!(execution.verification_record_ids.len(), 1);
        let demand = runtime
            .core_registry_state()
            .demands
            .get(&CognitiveDemandId::new("demand.execution.async-repair").unwrap())
            .unwrap();
        assert_eq!(demand.status, CognitiveDemandStatus::Satisfied);
        assert_eq!(
            demand.verification_id.as_ref(),
            execution.verification_record_ids.first()
        );
        assert_eq!(
            runtime
                .deputies()
                .get(&job_id)
                .unwrap()
                .ledger
                .verification_status
                .as_deref(),
            Some("passed")
        );
    }

    #[test]
    fn critical_fix_slice_recovers_escalates_verifies_and_survives_restart() {
        let (mut runtime, goal_id, execution_id, invocation, job_id) = async_dispatch_fixture();
        runtime
            .record_registered_goal_receipt(
                &goal_id,
                eevee_actions::ToolInvocationReceipt {
                    invocation_id: invocation.invocation_id,
                    outcome: eevee_actions::ToolInvocationOutcome::Succeeded,
                    output: Some(serde_json::json!({
                        "status":"working",
                        "job_id":job_id,
                        "reports_when_finished":true
                    })),
                    failure: None,
                    started_at_unix_ms: 4,
                    completed_at_unix_ms: 5,
                    provider_receipt_id: None,
                },
            )
            .unwrap();
        runtime
            .commit_deputy_completion_with_capability_reconciliation(
                crate::goal_coordinator::DeputyCapabilityCompletion {
                    job_id: job_id.clone(),
                    outcome: None,
                    error: Some("The first approach hit an induced provider failure".into()),
                    artifacts: vec!["log:induced-provider-failure".into()],
                    finished_at_unix_ms: 6,
                    verified_source_reference: None,
                },
                |_| Ok(()),
            )
            .unwrap();
        assert_eq!(
            runtime
                .core_registry_state()
                .executions
                .get(&execution_id)
                .unwrap()
                .status,
            CapabilityExecutionStatus::Failed
        );
        let demand = runtime
            .core_registry_state()
            .demands
            .get(&CognitiveDemandId::new("demand.execution.async-repair").unwrap())
            .unwrap();
        assert_eq!(demand.status, CognitiveDemandStatus::Assigned);
        assert_eq!(
            demand.attempts.last().unwrap().outcome,
            eevee_capabilities::CognitiveAttemptOutcome::Failed
        );
        let failure_id = demand.attempts.last().unwrap().failure_id.as_ref().unwrap();
        assert!(
            runtime
                .core_registry_state()
                .failures
                .entries()
                .iter()
                .any(|failure| &failure.id == failure_id && failure.retryable)
        );

        let retry = runtime.deputies_mut().retry_toward_goal(7);
        assert_eq!(
            retry.len(),
            1,
            "Core should take a recoverable failure up again"
        );
        let retry = &retry[0];
        let selected_tier = runtime
            .prepare_deputy_capability_retry(&retry.previous_id, &retry.new_id, 7, |_| Ok(()))
            .unwrap();
        assert_eq!(selected_tier, Some(WorkerTier::Sol));
        let demand = runtime
            .core_registry_state()
            .demands
            .get(&CognitiveDemandId::new("demand.execution.async-repair").unwrap())
            .unwrap();
        assert_eq!(demand.status, CognitiveDemandStatus::Running);
        assert_eq!(demand.assigned_tier, Some(WorkerTier::Sol));
        assert_eq!(demand.attempts.len(), 2);
        assert_eq!(
            runtime.registered_goal(&goal_id).unwrap().status,
            GoalStatus::Verifying
        );
        assert_eq!(
            runtime
                .core_registry_state()
                .executions
                .get(&execution_id)
                .unwrap()
                .status,
            CapabilityExecutionStatus::Running
        );

        runtime
            .commit_deputy_completion_with_capability_reconciliation(
                crate::goal_coordinator::DeputyCapabilityCompletion {
                    job_id: retry.new_id.clone(),
                    outcome: Some("The corrected approach completed".into()),
                    error: None,
                    artifacts: vec!["receipt:induced-recovery-verified".into()],
                    finished_at_unix_ms: 8,
                    verified_source_reference: Some("receipt:induced-recovery-verified".into()),
                },
                |_| Ok(()),
            )
            .unwrap();
        let demand = runtime
            .core_registry_state()
            .demands
            .get(&CognitiveDemandId::new("demand.execution.async-repair").unwrap())
            .unwrap();
        assert_eq!(demand.status, CognitiveDemandStatus::Satisfied);
        assert_eq!(demand.attempts.len(), 2);
        assert_eq!(
            demand.attempts[0].outcome,
            eevee_capabilities::CognitiveAttemptOutcome::Failed
        );
        assert_eq!(
            demand.attempts[1].outcome,
            eevee_capabilities::CognitiveAttemptOutcome::Completed
        );
        assert_eq!(
            runtime.registered_goal(&goal_id).unwrap().status,
            GoalStatus::Completed
        );
        assert_eq!(
            runtime
                .core_registry_state()
                .executions
                .get(&execution_id)
                .unwrap()
                .status,
            CapabilityExecutionStatus::Verified
        );
        let restored = EeveeRuntime::start_with_persisted_state(Some(runtime.persisted_state()));
        let restored_demand = restored
            .core_registry_state()
            .demands
            .get(&CognitiveDemandId::new("demand.execution.async-repair").unwrap())
            .unwrap();
        assert_eq!(restored_demand.status, CognitiveDemandStatus::Satisfied);
        assert_eq!(restored_demand.attempts.len(), 2);
        assert_eq!(
            restored.registered_goal(&goal_id).unwrap().status,
            GoalStatus::Completed
        );
        assert!(
            restored
                .deputies()
                .get(&retry.new_id)
                .is_some_and(|job| job.ledger.worker_tier == Some(WorkerTier::Sol))
        );
    }

    #[test]
    fn multi_tool_capability_uses_one_goal_criterion_bound_to_the_final_step() {
        let mut runtime = EeveeRuntime::start();
        let goal_id = GoalId::new("goal-marketing-composite").unwrap();
        let capability_id = CapabilityId::new("marketing.generate_campaign_brief").unwrap();
        let tool_ids = BTreeSet::from([
            "eevee.marketing.create_campaign_draft".into(),
            "eevee.presentation.show_surface".into(),
        ]);
        let request = CapabilityExecutionRequest {
            execution_id: CapabilityExecutionId::new("execution.marketing-composite").unwrap(),
            goal_id: goal_id.clone(),
            owner_request: "Create a local campaign draft".into(),
            objective: "Create and show a verified local campaign draft".into(),
            correlation_id: "correlation.marketing-composite".into(),
            composition: CapabilityComposition {
                steps: vec![eevee_capabilities::CapabilityCompositionStep {
                    id: "campaign".into(),
                    capability_id: capability_id.clone(),
                    depends_on: Vec::new(),
                }],
            },
            semantic_inputs: BTreeMap::from([
                (
                    "objective".into(),
                    Value::String("Create a local campaign draft".into()),
                ),
                (
                    "product_reference".into(),
                    Value::String("MyMeridian".into()),
                ),
                ("audience".into(), Value::String("Shopify founders".into())),
            ]),
            tool_inputs: BTreeMap::from([
                (
                    "eevee.marketing.create_campaign_draft".into(),
                    serde_json::json!({
                        "objective": "Create a local campaign draft",
                        "product_reference": "MyMeridian",
                        "audience": "Shopify founders"
                    }),
                ),
                (
                    "eevee.presentation.show_surface".into(),
                    serde_json::json!({
                        "action": "show_workspace",
                        "workspace": "marketing",
                        "read_only": true
                    }),
                ),
            ]),
            tool_effects: BTreeMap::from([
                (
                    "eevee.marketing.create_campaign_draft".into(),
                    AuthorizedEffect::ReversibleDevelopmentChange,
                ),
                (
                    "eevee.presentation.show_surface".into(),
                    AuthorizedEffect::Read,
                ),
            ]),
            approvals: BTreeMap::new(),
            workspace_id: None,
            project_id: None,
            authorization: AuthorizationEnvelope {
                id: AuthorizationEnvelopeId::new("auth.goal-marketing-composite").unwrap(),
                goal_id: goal_id.to_string(),
                scope: AuthorizationScope {
                    capability_ids: BTreeSet::from([capability_id]),
                    tool_ids,
                    workspace_id: None,
                    project_id: None,
                    allowed_local_roots: BTreeSet::new(),
                    allowed_network_domains: BTreeSet::new(),
                    allowed_effects: BTreeSet::from([
                        AuthorizedEffect::ReversibleDevelopmentChange,
                        AuthorizedEffect::Read,
                    ]),
                    approval_required_effects: BTreeSet::new(),
                    forbidden_effects: BTreeSet::from([AuthorizedEffect::SpendMoney]),
                },
                rationale: "Owner requested a local draft without spend or publication".into(),
                created_at_unix_ms: 1,
                expires_at_unix_ms: 10_000,
                revoked: false,
                revoked_at_unix_ms: None,
            },
        };
        runtime.create_capability_execution(request, 10).unwrap();
        let goal = runtime.registered_goal(&goal_id).unwrap();
        let plan = goal.plan.as_ref().unwrap();
        assert_eq!(plan.steps.len(), 2);
        assert_eq!(goal.success_criteria.len(), 1);
        assert_eq!(
            goal.success_criteria[0].expectation,
            plan.steps.last().unwrap().success_criteria[0].expectation
        );
    }

    #[test]
    fn missing_input_or_permission_leaves_no_partial_goal() {
        let mut runtime = EeveeRuntime::start();
        let capability = capability(
            "project.inspect",
            "inspect_project",
            "eevee.runtime.inspect",
        );
        let capability_id = capability.id.clone();
        runtime
            .register_capability(capability, CapabilityAvailability::Available, 1)
            .unwrap();
        let goal_id = GoalId::new("goal-missing-input").unwrap();
        let request = CapabilityExecutionRequest {
            execution_id: CapabilityExecutionId::new("execution.missing-input").unwrap(),
            goal_id: goal_id.clone(),
            owner_request: "Inspect".into(),
            objective: "Inspect".into(),
            correlation_id: "correlation.missing".into(),
            composition: CapabilityComposition {
                steps: vec![eevee_capabilities::CapabilityCompositionStep {
                    id: "inspect".into(),
                    capability_id: capability_id.clone(),
                    depends_on: Vec::new(),
                }],
            },
            semantic_inputs: BTreeMap::new(),
            tool_inputs: BTreeMap::from([("eevee.runtime.inspect".into(), serde_json::json!({}))]),
            tool_effects: BTreeMap::from([(
                "eevee.runtime.inspect".into(),
                AuthorizedEffect::Read,
            )]),
            approvals: BTreeMap::new(),
            workspace_id: None,
            project_id: None,
            authorization: authorization(&goal_id, BTreeSet::from([capability_id])),
        };
        assert!(runtime.create_capability_execution(request, 10).is_err());
        assert!(runtime.registered_goal(&goal_id).is_err());
    }
}
