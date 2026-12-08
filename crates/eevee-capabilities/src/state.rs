use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{
    AuthorizationEnvelope, AuthorizationEnvelopeId, CORE_REGISTRY_SCHEMA_VERSION,
    CapabilityExecutionLedger, CapabilityRegistry, CognitiveDemandLedger, FailureJournal,
    VerificationLedger, VerificationVerdict, WorkspaceRegistry,
};

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CoreRegistryState {
    pub schema_version: u16,
    pub capabilities: CapabilityRegistry,
    pub workspaces: WorkspaceRegistry,
    pub authorizations: BTreeMap<AuthorizationEnvelopeId, AuthorizationEnvelope>,
    pub failures: FailureJournal,
    #[serde(default)]
    pub executions: CapabilityExecutionLedger,
    #[serde(default)]
    pub verifications: VerificationLedger,
    #[serde(default)]
    pub demands: CognitiveDemandLedger,
    pub updated_at_unix_ms: u64,
}

impl Default for CoreRegistryState {
    fn default() -> Self {
        Self {
            schema_version: CORE_REGISTRY_SCHEMA_VERSION,
            capabilities: CapabilityRegistry::default(),
            workspaces: WorkspaceRegistry::default(),
            authorizations: BTreeMap::new(),
            failures: FailureJournal::default(),
            executions: CapabilityExecutionLedger::default(),
            verifications: VerificationLedger::default(),
            demands: CognitiveDemandLedger::default(),
            updated_at_unix_ms: 0,
        }
    }
}

impl CoreRegistryState {
    pub fn register_authorization(
        &mut self,
        envelope: AuthorizationEnvelope,
    ) -> Result<(), String> {
        envelope.validate()?;
        if self.authorizations.contains_key(&envelope.id) {
            return Err(format!(
                "Authorization envelope '{}' already exists",
                envelope.id
            ));
        }
        self.updated_at_unix_ms = self.updated_at_unix_ms.max(envelope.created_at_unix_ms);
        self.authorizations.insert(envelope.id.clone(), envelope);
        Ok(())
    }

    pub fn revoke_authorization(
        &mut self,
        id: &AuthorizationEnvelopeId,
        now_unix_ms: u64,
    ) -> Result<bool, String> {
        let envelope = self
            .authorizations
            .get_mut(id)
            .ok_or_else(|| format!("Unknown authorization envelope '{id}'"))?;
        if envelope.revoked {
            return Ok(false);
        }
        envelope.revoked = true;
        envelope.revoked_at_unix_ms = Some(now_unix_ms);
        envelope.validate()?;
        self.updated_at_unix_ms = self.updated_at_unix_ms.max(now_unix_ms);
        Ok(true)
    }

    pub fn authorizations_for_goal<'a>(
        &'a self,
        goal_id: &'a str,
    ) -> impl Iterator<Item = &'a AuthorizationEnvelope> + 'a {
        self.authorizations
            .values()
            .filter(move |envelope| envelope.goal_id == goal_id)
    }

    pub fn refresh_updated_at(&mut self) {
        self.updated_at_unix_ms = self
            .updated_at_unix_ms
            .max(self.capabilities.updated_at_unix_ms())
            .max(self.workspaces.updated_at_unix_ms())
            .max(self.failures.updated_at_unix_ms())
            .max(self.executions.updated_at_unix_ms())
            .max(self.verifications.updated_at_unix_ms())
            .max(self.demands.updated_at_unix_ms());
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.schema_version != CORE_REGISTRY_SCHEMA_VERSION {
            return Err(format!(
                "Unsupported Core registry schema version: {}",
                self.schema_version
            ));
        }
        self.capabilities.validate()?;
        self.workspaces.validate()?;
        self.failures.validate()?;
        self.executions.validate()?;
        self.verifications.validate()?;
        self.demands.validate()?;
        for (id, envelope) in &self.authorizations {
            if id != &envelope.id {
                return Err("Authorization registry key does not match its envelope".into());
            }
            envelope.validate()?;
        }
        for execution in self.executions.records() {
            if !self
                .authorizations
                .contains_key(&execution.authorization_id)
            {
                return Err(format!(
                    "Capability execution '{}' references unknown authorization '{}'",
                    execution.id, execution.authorization_id
                ));
            }
            for capability_id in execution.composition.capability_ids() {
                if self.capabilities.get(&capability_id).is_none() {
                    return Err(format!(
                        "Capability execution '{}' references unknown capability '{}'",
                        execution.id, capability_id
                    ));
                }
            }
            for verification_id in &execution.verification_record_ids {
                let verification = self.verifications.get(verification_id).ok_or_else(|| {
                    format!(
                        "Capability execution '{}' references unknown verification '{}'",
                        execution.id, verification_id
                    )
                })?;
                if verification.observation.goal_id != execution.goal_id {
                    return Err("Capability verification belongs to a different goal".into());
                }
            }
        }
        for demand in self.demands.records() {
            let authorization = self
                .authorizations
                .get(&demand.authorization_id)
                .ok_or_else(|| {
                    format!(
                        "Cognitive demand '{}' references unknown authorization '{}'",
                        demand.id, demand.authorization_id
                    )
                })?;
            if authorization.goal_id != demand.goal_id
                || authorization.scope.workspace_id != demand.workspace_id
                || authorization.scope.project_id != demand.project_id
            {
                return Err(format!(
                    "Cognitive demand '{}' does not match its authorization scope",
                    demand.id
                ));
            }
            if let Some(execution_id) = &demand.execution_id {
                let execution = self.executions.get(execution_id).ok_or_else(|| {
                    format!(
                        "Cognitive demand '{}' references unknown execution '{}'",
                        demand.id, execution_id
                    )
                })?;
                if execution.goal_id != demand.goal_id
                    || execution.workspace_id != demand.workspace_id
                    || execution.project_id != demand.project_id
                {
                    return Err(format!(
                        "Cognitive demand '{}' does not match its capability execution",
                        demand.id
                    ));
                }
            }
            for attempt in &demand.attempts {
                if let Some(failure_id) = &attempt.failure_id {
                    let failure = self
                        .failures
                        .entries()
                        .iter()
                        .find(|failure| &failure.id == failure_id)
                        .ok_or_else(|| {
                            format!(
                                "Cognitive demand '{}' references unknown failure '{}'",
                                demand.id, failure_id
                            )
                        })?;
                    if failure.goal_id != demand.goal_id {
                        return Err("Cognitive demand failure belongs to another goal".into());
                    }
                }
            }
            if let Some(verification_id) = &demand.verification_id {
                let verification = self.verifications.get(verification_id).ok_or_else(|| {
                    format!(
                        "Cognitive demand '{}' references unknown verification '{}'",
                        demand.id, verification_id
                    )
                })?;
                if verification.observation.goal_id != demand.goal_id {
                    return Err("Cognitive demand verification belongs to another goal".into());
                }
                if verification.verdict != VerificationVerdict::Verified {
                    return Err("Cognitive demand completion requires verified evidence".into());
                }
            }
        }
        Ok(())
    }

    pub fn to_durable_json(&self) -> Result<String, String> {
        self.validate()?;
        serde_json::to_string(self).map_err(|error| error.to_string())
    }

    pub fn from_durable_json(value: &str) -> Result<Self, String> {
        let mut value: serde_json::Value =
            serde_json::from_str(value).map_err(|error| error.to_string())?;
        let version = value
            .get("schema_version")
            .and_then(serde_json::Value::as_u64)
            .ok_or_else(|| "Core registry schema version is missing".to_string())?;
        match version {
            1 => migrate_v1_worker_tiers(&mut value)?,
            version if version == u64::from(CORE_REGISTRY_SCHEMA_VERSION) => {}
            _ => {
                return Err(format!(
                    "Unsupported Core registry schema version: {version}"
                ));
            }
        }
        let state: Self = serde_json::from_value(value).map_err(|error| error.to_string())?;
        state.validate()?;
        Ok(state)
    }
}

/// Version 1 used the names Terra and Luna in the opposite strength order.
/// Swap persisted capability contracts once so their effective rigor is
/// preserved while version 2 adopts the directive's Luna -> Terra -> Sol
/// ladder. IDs and model/provider choices remain otherwise untouched.
fn migrate_v1_worker_tiers(value: &mut serde_json::Value) -> Result<(), String> {
    let object = value
        .as_object_mut()
        .ok_or_else(|| "Core registry payload must be an object".to_string())?;
    object.insert(
        "schema_version".into(),
        serde_json::Value::from(CORE_REGISTRY_SCHEMA_VERSION),
    );
    let Some(registrations) = object
        .get_mut("capabilities")
        .and_then(|capabilities| capabilities.get_mut("registrations"))
        .and_then(serde_json::Value::as_object_mut)
    else {
        return Ok(());
    };
    for registration in registrations.values_mut() {
        let Some(worker) = registration
            .get_mut("definition")
            .and_then(|definition| definition.get_mut("worker"))
            .and_then(serde_json::Value::as_object_mut)
        else {
            continue;
        };
        for key in ["minimum", "preferred"] {
            let Some(tier) = worker.get(key).and_then(serde_json::Value::as_str) else {
                continue;
            };
            let replacement = match tier {
                "terra" => Some("luna"),
                "luna" => Some("terra"),
                _ => None,
            };
            if let Some(replacement) = replacement {
                worker.insert(key.into(), serde_json::Value::String(replacement.into()));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AuthorizationScope, AuthorizedEffect, CapabilityId, ProjectId, WorkspaceId};
    use std::collections::BTreeSet;

    #[test]
    fn core_state_round_trips_and_preserves_goal_authorization() {
        let mut state = CoreRegistryState::default();
        state
            .register_authorization(AuthorizationEnvelope {
                id: AuthorizationEnvelopeId::new("auth.goal-1").unwrap(),
                goal_id: "goal-1".into(),
                scope: AuthorizationScope {
                    capability_ids: BTreeSet::from([
                        CapabilityId::new("project.implement").unwrap()
                    ]),
                    tool_ids: BTreeSet::new(),
                    workspace_id: Some(WorkspaceId::new("workspace.eevee").unwrap()),
                    project_id: Some(ProjectId::new("project.eevee").unwrap()),
                    allowed_local_roots: BTreeSet::from(["/work/Eevee".into()]),
                    allowed_network_domains: BTreeSet::new(),
                    allowed_effects: BTreeSet::from([AuthorizedEffect::EditDevelopmentCode]),
                    approval_required_effects: BTreeSet::new(),
                    forbidden_effects: BTreeSet::from([AuthorizedEffect::EmergencyTransport]),
                },
                rationale: "Complete the project goal".into(),
                created_at_unix_ms: 1,
                expires_at_unix_ms: 10_000,
                revoked: false,
                revoked_at_unix_ms: None,
            })
            .unwrap();
        let restored =
            CoreRegistryState::from_durable_json(&state.to_durable_json().unwrap()).unwrap();
        assert_eq!(restored, state);
        assert_eq!(restored.authorizations_for_goal("goal-1").count(), 1);
    }

    #[test]
    fn version_one_worker_names_migrate_without_changing_effective_rigor() {
        use crate::{
            CapabilityAvailability, CapabilityDefinition, CapabilityExample, CapabilityPermission,
            CapabilityRisk, FailureBehavior, PresentationPreference, RiskCategory, RiskLevel,
            VerificationRequirement, WorkerRequirement,
        };

        let mut state = CoreRegistryState::default();
        state
            .capabilities
            .register(
                CapabilityDefinition {
                    id: CapabilityId::new("research.deep").unwrap(),
                    version: 1,
                    description: "Run deep research".into(),
                    intents: vec!["research_deep".into()],
                    required_inputs: vec!["objective".into()],
                    optional_inputs: Vec::new(),
                    tool_ids: vec!["research.lookup".into()],
                    worker: WorkerRequirement {
                        minimum: crate::WorkerTier::Luna,
                        preferred: crate::WorkerTier::Terra,
                    },
                    workspace_associations: BTreeSet::new(),
                    permissions: vec![CapabilityPermission {
                        id: "public_read".into(),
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
                        verifier_ids: vec!["research.verify".into()],
                    },
                    failure: FailureBehavior {
                        unavailable: "Report unavailable".into(),
                        missing_input: "Request input".into(),
                        verification_failed: "Keep investigating".into(),
                        retry_limit: 1,
                    },
                    examples: vec![
                        CapabilityExample {
                            utterance: "Research this".into(),
                            should_use: true,
                            reason: "Research requested".into(),
                        },
                        CapabilityExample {
                            utterance: "Open a map".into(),
                            should_use: false,
                            reason: "Different intent".into(),
                        },
                    ],
                    tags: Vec::new(),
                },
                CapabilityAvailability::Available,
                1,
            )
            .unwrap();
        let mut old = serde_json::to_value(&state).unwrap();
        old["schema_version"] = serde_json::Value::from(1);
        old["capabilities"]["registrations"]["research.deep"]["definition"]["worker"]["minimum"] =
            serde_json::Value::String("terra".into());
        old["capabilities"]["registrations"]["research.deep"]["definition"]["worker"]["preferred"] =
            serde_json::Value::String("luna".into());

        let restored = CoreRegistryState::from_durable_json(&old.to_string()).unwrap();
        let worker = &restored
            .capabilities
            .get(&CapabilityId::new("research.deep").unwrap())
            .unwrap()
            .definition
            .worker;
        assert_eq!(worker.minimum, crate::WorkerTier::Luna);
        assert_eq!(worker.preferred, crate::WorkerTier::Terra);
    }
}
