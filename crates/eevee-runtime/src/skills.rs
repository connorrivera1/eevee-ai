//! Production integration for verification-gated reusable skills.
//!
//! The pure lifecycle lives in `eevee-skills`; Core owns the evidence check,
//! capability compatibility, persistence, and conversion back into an
//! executable capability composition.

use std::collections::{BTreeMap, BTreeSet};

use eevee_capabilities::{
    CapabilityComposition, CapabilityExecutionId, CapabilityExecutionStatus, CapabilityId,
    VerificationVerdict,
};
pub use eevee_domains::eevee_skills::{
    SkillDefinition, SkillId, SkillInput, SkillPrecondition, SkillRegressionTest, SkillStep,
    SkillVersion,
};

use crate::EeveeRuntime;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ResolvedSkill {
    pub id: SkillId,
    pub version: u32,
    pub composition: CapabilityComposition,
    pub permissions: BTreeSet<String>,
    pub required_inputs: BTreeSet<String>,
}

impl EeveeRuntime {
    pub fn active_skills(&self) -> impl Iterator<Item = &SkillVersion> {
        self.domain_state.skills.active_versions()
    }

    pub fn resolve_active_skill(
        &self,
        id: &SkillId,
        workspace_id: Option<&str>,
        satisfied_precondition_ids: &BTreeSet<String>,
    ) -> Result<Option<ResolvedSkill>, String> {
        let Some(skill) =
            self.domain_state
                .skills
                .active_by_id(id, workspace_id, satisfied_precondition_ids)
        else {
            return Ok(None);
        };
        self.validate_skill_capabilities(&skill.definition)?;
        Ok(Some(ResolvedSkill {
            id: skill.definition.id.clone(),
            version: skill.definition.version,
            composition: CapabilityComposition {
                steps: skill
                    .definition
                    .steps
                    .iter()
                    .map(|step| eevee_capabilities::CapabilityCompositionStep {
                        id: step.id.clone(),
                        capability_id: CapabilityId::new(step.capability_id.clone())
                            .expect("active skill capability ids were validated"),
                        depends_on: step.depends_on.iter().cloned().collect(),
                    })
                    .collect(),
            },
            permissions: skill.definition.permissions.clone(),
            required_inputs: skill
                .definition
                .inputs
                .iter()
                .filter(|input| input.required)
                .map(|input| input.id.clone())
                .collect(),
        }))
    }

    /// Promote two independently verified executions of the same composition
    /// into an active, versioned skill. The second execution is the regression
    /// fixture; a single successful run can never self-certify a procedure.
    pub fn promote_repeated_verified_workflow(
        &mut self,
        source_execution_id: &CapabilityExecutionId,
        regression_execution_id: &CapabilityExecutionId,
        skill_id: SkillId,
        intent: String,
        now_unix_ms: u64,
    ) -> Result<SkillVersion, String> {
        if source_execution_id == regression_execution_id {
            return Err("Skill promotion requires a distinct regression execution".into());
        }
        if let Some(existing) = self.domain_state.skills.active_versions().find(|skill| {
            skill.definition.id == skill_id
                && skill.definition.source_execution_id == source_execution_id.to_string()
                && skill
                    .definition
                    .tests
                    .iter()
                    .any(|test| test.fixture_reference == regression_execution_id.to_string())
        }) {
            return Ok(existing.clone());
        }
        let source = self.verified_execution(source_execution_id)?.clone();
        let regression = self.verified_execution(regression_execution_id)?.clone();
        if source.composition != regression.composition
            || source.workspace_id != regression.workspace_id
            || source.project_id != regression.project_id
        {
            return Err(
                "Skill source and regression executions must use the same bounded composition"
                    .into(),
            );
        }

        let source_verification_id = source
            .verification_record_ids
            .first()
            .ok_or_else(|| "Verified source execution has no verification record".to_string())?;
        let regression_verification_id =
            regression.verification_record_ids.first().ok_or_else(|| {
                "Verified regression execution has no verification record".to_string()
            })?;
        let source_verification = self
            .core_registry
            .verifications
            .get(source_verification_id)
            .ok_or_else(|| "Source verification record is missing".to_string())?;
        let regression_verification = self
            .core_registry
            .verifications
            .get(regression_verification_id)
            .ok_or_else(|| "Regression verification record is missing".to_string())?;

        let mut inputs = BTreeMap::<String, SkillInput>::new();
        let mut permissions = BTreeSet::new();
        let mut steps = Vec::new();
        let mut failure_recovery = Vec::new();
        for composition_step in &source.composition.steps {
            let registration = self
                .core_registry
                .capabilities
                .get(&composition_step.capability_id)
                .ok_or_else(|| {
                    format!(
                        "Skill source references unknown capability '{}'",
                        composition_step.capability_id
                    )
                })?;
            if !registration.availability.can_discover() {
                return Err(format!(
                    "Skill source capability '{}' is unavailable",
                    composition_step.capability_id
                ));
            }
            let capability = &registration.definition;
            for input_id in capability
                .required_inputs
                .iter()
                .chain(capability.optional_inputs.iter())
            {
                let required = capability.required_inputs.contains(input_id);
                inputs
                    .entry(input_id.clone())
                    .and_modify(|input| input.required |= required)
                    .or_insert_with(|| SkillInput {
                        id: input_id.clone(),
                        description: format!(
                            "Typed input '{}' required by capability '{}'",
                            input_id, capability.id
                        ),
                        required,
                        sensitive: input_is_sensitive(input_id),
                    });
            }
            let step_permissions = capability
                .permissions
                .iter()
                .map(|permission| permission.id.clone())
                .collect::<BTreeSet<_>>();
            permissions.extend(step_permissions.iter().cloned());
            let tool_id = (capability.tool_ids.len() == 1).then(|| capability.tool_ids[0].clone());
            let postconditions = capability
                .verification
                .verifier_ids
                .iter()
                .map(|verifier| format!("Verified by {verifier}"))
                .collect::<Vec<_>>();
            steps.push(SkillStep {
                id: composition_step.id.clone(),
                description: capability.description.clone(),
                capability_id: capability.id.to_string(),
                tool_id,
                depends_on: composition_step.depends_on.iter().cloned().collect(),
                permission_ids: step_permissions,
                expected_postconditions: if postconditions.is_empty() {
                    vec![source_verification.observation.criterion.clone()]
                } else {
                    postconditions
                },
                failure_recovery: vec![capability.failure.verification_failed.clone()],
            });
            failure_recovery.push(capability.failure.unavailable.clone());
            failure_recovery.push(capability.failure.verification_failed.clone());
        }
        failure_recovery.sort();
        failure_recovery.dedup();

        let version = self.domain_state.skills.next_version(&skill_id);
        let definition = SkillDefinition {
            id: skill_id.clone(),
            version,
            workspace_id: source.workspace_id.as_ref().map(ToString::to_string),
            description: format!(
                "Reusable verified workflow for {}",
                intent.replace('_', " ")
            ),
            intents: vec![intent],
            inputs: inputs.into_values().collect(),
            preconditions: Vec::<SkillPrecondition>::new(),
            permissions,
            steps,
            expected_postconditions: vec![source_verification.observation.criterion.clone()],
            failure_recovery,
            tests: vec![SkillRegressionTest {
                id: format!("verified-regression-{version}"),
                fixture_reference: regression_execution_id.to_string(),
                expected_postconditions: vec![
                    regression_verification.observation.criterion.clone(),
                ],
                passed_at_unix_ms: Some(regression_verification.observation.observed_at_unix_ms),
                evidence_reference: Some(regression_verification_id.to_string()),
            }],
            source_execution_id: source_execution_id.to_string(),
            source_verification_id: source_verification_id.to_string(),
            created_at_unix_ms: now_unix_ms,
        };
        self.validate_skill_capabilities(&definition)?;

        let checkpoint = self.domain_state.clone();
        let revision_checkpoint = self.snapshot_revision;
        let result = (|| {
            self.domain_state
                .skills
                .propose(definition, true, now_unix_ms)?;
            self.domain_state.skills.activate(
                &skill_id,
                version,
                format!("core-repeatability-review:{regression_execution_id}"),
                now_unix_ms,
            )?;
            self.domain_state.refresh_updated_at();
            self.domain_state.validate()?;
            self.snapshot_revision = self.snapshot_revision.saturating_add(1);
            self.domain_state
                .skills
                .active_by_id(
                    &skill_id,
                    source
                        .workspace_id
                        .as_ref()
                        .map(ToString::to_string)
                        .as_deref(),
                    &BTreeSet::new(),
                )
                .cloned()
                .ok_or_else(|| "Promoted skill did not become active".to_string())
        })();
        if result.is_err() {
            self.domain_state = checkpoint;
            self.snapshot_revision = revision_checkpoint;
        }
        result
    }

    pub fn require_skill_repair(
        &mut self,
        id: &SkillId,
        version: u32,
        reason: String,
        now_unix_ms: u64,
    ) -> Result<(), String> {
        self.domain_state
            .skills
            .require_repair(id, version, reason, now_unix_ms)?;
        self.domain_state.refresh_updated_at();
        self.domain_state.validate()?;
        self.snapshot_revision = self.snapshot_revision.saturating_add(1);
        Ok(())
    }

    fn verified_execution(
        &self,
        id: &CapabilityExecutionId,
    ) -> Result<&eevee_capabilities::CapabilityExecutionRecord, String> {
        let execution = self
            .core_registry
            .executions
            .get(id)
            .ok_or_else(|| format!("Unknown capability execution '{id}'"))?;
        if execution.status != CapabilityExecutionStatus::Verified
            || execution.verification_record_ids.is_empty()
        {
            return Err("A skill can only be promoted from a verified execution".into());
        }
        for verification_id in &execution.verification_record_ids {
            let verification = self
                .core_registry
                .verifications
                .get(verification_id)
                .ok_or_else(|| format!("Missing verification '{verification_id}'"))?;
            if verification.verdict != VerificationVerdict::Verified {
                return Err("Skill provenance contains non-verified evidence".into());
            }
        }
        Ok(execution)
    }

    fn validate_skill_capabilities(&self, definition: &SkillDefinition) -> Result<(), String> {
        definition.validate()?;
        for step in &definition.steps {
            let capability_id = CapabilityId::new(step.capability_id.clone())?;
            let registration = self
                .core_registry
                .capabilities
                .get(&capability_id)
                .ok_or_else(|| format!("Skill references unknown capability '{capability_id}'"))?;
            if !registration.availability.can_discover() {
                return Err(format!("Skill capability '{capability_id}' is unavailable"));
            }
            if let Some(tool_id) = step.tool_id.as_ref()
                && !registration.definition.tool_ids.contains(tool_id)
            {
                return Err(format!(
                    "Skill step '{}' tool '{}' is not owned by capability '{}'",
                    step.id, tool_id, capability_id
                ));
            }
            let capability_permissions = registration
                .definition
                .permissions
                .iter()
                .map(|permission| permission.id.as_str())
                .collect::<BTreeSet<_>>();
            if step
                .permission_ids
                .iter()
                .any(|permission| !capability_permissions.contains(permission.as_str()))
            {
                return Err(format!(
                    "Skill step '{}' exceeds capability permissions",
                    step.id
                ));
            }
        }
        Ok(())
    }
}

fn input_is_sensitive(input_id: &str) -> bool {
    let input_id = input_id.to_ascii_lowercase();
    [
        "health",
        "token",
        "secret",
        "credential",
        "email",
        "merchant",
        "identity",
    ]
    .iter()
    .any(|needle| input_id.contains(needle))
}

#[cfg(test)]
mod tests {
    use super::*;
    use eevee_capabilities::{
        AuthorizationEnvelope, AuthorizationEnvelopeId, AuthorizationScope, AuthorizedEffect,
        CapabilityCompositionStep, CapabilityExecutionRecord, EvidenceAuthority,
        VerificationEnvironment, VerificationObservation, VerificationRecordId,
    };

    fn record_verified_execution(
        runtime: &mut EeveeRuntime,
        suffix: &str,
        at: u64,
    ) -> CapabilityExecutionId {
        let execution_id = CapabilityExecutionId::new(format!("execution.{suffix}")).unwrap();
        let verification_id = VerificationRecordId::new(format!("verification.{suffix}")).unwrap();
        let capability_id = CapabilityId::new("eevee.runtime.inspect").unwrap();
        let authorization_id = AuthorizationEnvelopeId::new(format!("auth.{suffix}")).unwrap();
        runtime
            .core_registry
            .register_authorization(AuthorizationEnvelope {
                id: authorization_id.clone(),
                goal_id: format!("goal-{suffix}"),
                scope: AuthorizationScope {
                    capability_ids: BTreeSet::from([capability_id.clone()]),
                    tool_ids: BTreeSet::from(["eevee.runtime.inspect".into()]),
                    workspace_id: None,
                    project_id: None,
                    allowed_local_roots: BTreeSet::new(),
                    allowed_network_domains: BTreeSet::new(),
                    allowed_effects: BTreeSet::from([AuthorizedEffect::Read]),
                    approval_required_effects: BTreeSet::new(),
                    forbidden_effects: BTreeSet::new(),
                },
                rationale: "verified skill fixture".into(),
                created_at_unix_ms: at,
                expires_at_unix_ms: at + 1_000,
                revoked: false,
                revoked_at_unix_ms: None,
            })
            .unwrap();
        let observation = VerificationObservation {
            record_id: verification_id.clone(),
            goal_id: format!("goal-{suffix}"),
            capability_id: capability_id.clone(),
            criterion: "Runtime status was independently observed".into(),
            expected: "ready".into(),
            observed: "ready".into(),
            authority: EvidenceAuthority::DirectObservation,
            environment: VerificationEnvironment::Prototype,
            verifier_id: "runtime-probe".into(),
            executor_id: "runtime-inspector".into(),
            source_reference: format!("receipt-{suffix}"),
            observed_at_unix_ms: at,
        };
        runtime
            .core_registry
            .verifications
            .record(observation.evaluate(true, VerificationEnvironment::Prototype))
            .unwrap();
        runtime
            .core_registry
            .executions
            .record(CapabilityExecutionRecord {
                id: execution_id.clone(),
                goal_id: format!("goal-{suffix}"),
                composition: CapabilityComposition {
                    steps: vec![CapabilityCompositionStep {
                        id: "inspect".into(),
                        capability_id,
                        depends_on: Vec::new(),
                    }],
                },
                workspace_id: None,
                project_id: None,
                authorization_id,
                status: CapabilityExecutionStatus::Verified,
                plan_revision: 1,
                verification_record_ids: vec![verification_id],
                created_at_unix_ms: at,
                updated_at_unix_ms: at,
            })
            .unwrap();
        execution_id
    }

    #[test]
    fn two_verified_runs_promote_persist_and_resolve_skill_first() {
        let mut runtime = EeveeRuntime::start();
        let source = record_verified_execution(&mut runtime, "source", 10);
        let regression = record_verified_execution(&mut runtime, "regression", 20);
        let skill_id = SkillId::new("runtime.inspect_repeatably").unwrap();
        let promoted = runtime
            .promote_repeated_verified_workflow(
                &source,
                &regression,
                skill_id.clone(),
                "inspect_runtime_repeatably".into(),
                30,
            )
            .unwrap();
        assert_eq!(promoted.definition.version, 1);
        let resolved = runtime
            .resolve_active_skill(&skill_id, None, &BTreeSet::new())
            .unwrap()
            .unwrap();
        assert_eq!(resolved.composition.steps.len(), 1);

        let restored = EeveeRuntime::start_with_persisted_state(Some(runtime.persisted_state()));
        assert!(
            restored
                .resolve_active_skill(&skill_id, None, &BTreeSet::new(),)
                .unwrap()
                .is_some()
        );
    }

    #[test]
    fn one_run_cannot_self_certify_a_skill() {
        let mut runtime = EeveeRuntime::start();
        let source = record_verified_execution(&mut runtime, "only", 10);
        assert!(
            runtime
                .promote_repeated_verified_workflow(
                    &source,
                    &source,
                    SkillId::new("runtime.invalid_skill").unwrap(),
                    "invalid_skill".into(),
                    20,
                )
                .is_err()
        );
        assert_eq!(runtime.active_skills().count(), 0);
    }
}
