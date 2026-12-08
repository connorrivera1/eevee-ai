use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::{
    AuthorizationEnvelopeId, CapabilityExecutionId, CapabilityId, ProjectId, VerificationRecordId,
    WorkspaceId, validate_identifier, validate_nonempty_bounded,
};

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CapabilityCompositionStep {
    pub id: String,
    pub capability_id: CapabilityId,
    #[serde(default)]
    pub depends_on: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CapabilityComposition {
    pub steps: Vec<CapabilityCompositionStep>,
}

impl CapabilityComposition {
    pub fn validate(&self) -> Result<(), String> {
        if self.steps.is_empty() || self.steps.len() > 128 {
            return Err("Capability composition must contain 1-128 steps".into());
        }
        let ids = self
            .steps
            .iter()
            .map(|step| {
                validate_identifier("Capability composition step id", &step.id)?;
                Ok(step.id.as_str())
            })
            .collect::<Result<BTreeSet<_>, String>>()?;
        if ids.len() != self.steps.len() {
            return Err("Capability composition step ids must be unique".into());
        }
        for step in &self.steps {
            if step
                .depends_on
                .iter()
                .any(|dependency| dependency == &step.id)
            {
                return Err(format!("Composition step '{}' depends on itself", step.id));
            }
            if step
                .depends_on
                .iter()
                .any(|dependency| !ids.contains(dependency.as_str()))
            {
                return Err(format!(
                    "Composition step '{}' names an unknown dependency",
                    step.id
                ));
            }
        }
        let dependencies = self
            .steps
            .iter()
            .map(|step| {
                (
                    step.id.as_str(),
                    step.depends_on.iter().map(String::as_str).collect(),
                )
            })
            .collect::<BTreeMap<_, BTreeSet<_>>>();
        for step in &self.steps {
            let mut visiting = BTreeSet::new();
            if has_cycle(&step.id, &dependencies, &mut visiting) {
                return Err("Capability composition contains a dependency cycle".into());
            }
        }
        Ok(())
    }

    pub fn capability_ids(&self) -> BTreeSet<CapabilityId> {
        self.steps
            .iter()
            .map(|step| step.capability_id.clone())
            .collect()
    }
}

fn has_cycle<'a>(
    step: &'a str,
    dependencies: &BTreeMap<&'a str, BTreeSet<&'a str>>,
    visiting: &mut BTreeSet<&'a str>,
) -> bool {
    if !visiting.insert(step) {
        return true;
    }
    let cyclic = dependencies
        .get(step)
        .into_iter()
        .flatten()
        .any(|dependency| has_cycle(dependency, dependencies, visiting));
    visiting.remove(step);
    cyclic
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CapabilityExecutionStatus {
    Planned,
    Running,
    AwaitingVerification,
    Verified,
    Uncertain,
    Failed,
    Cancelled,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CapabilityExecutionRecord {
    pub id: CapabilityExecutionId,
    pub goal_id: String,
    pub composition: CapabilityComposition,
    #[serde(default)]
    pub workspace_id: Option<WorkspaceId>,
    #[serde(default)]
    pub project_id: Option<ProjectId>,
    pub authorization_id: AuthorizationEnvelopeId,
    pub status: CapabilityExecutionStatus,
    pub plan_revision: u32,
    #[serde(default)]
    pub verification_record_ids: Vec<VerificationRecordId>,
    pub created_at_unix_ms: u64,
    pub updated_at_unix_ms: u64,
}

impl CapabilityExecutionRecord {
    pub fn validate(&self) -> Result<(), String> {
        validate_identifier("Capability execution goal id", &self.goal_id)?;
        self.composition.validate()?;
        if self.plan_revision == 0 {
            return Err("Capability execution plan revision must be positive".into());
        }
        if self.updated_at_unix_ms < self.created_at_unix_ms {
            return Err("Capability execution update predates creation".into());
        }
        if self.project_id.is_some() && self.workspace_id.is_none() {
            return Err("A project-bound capability execution requires its workspace".into());
        }
        let unique = self.verification_record_ids.iter().collect::<BTreeSet<_>>();
        if unique.len() != self.verification_record_ids.len() {
            return Err("Capability execution verification ids must be unique".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CapabilityExecutionLedger {
    records: BTreeMap<CapabilityExecutionId, CapabilityExecutionRecord>,
    updated_at_unix_ms: u64,
}

impl CapabilityExecutionLedger {
    pub fn record(&mut self, record: CapabilityExecutionRecord) -> Result<(), String> {
        record.validate()?;
        if self.records.contains_key(&record.id) {
            return Err(format!(
                "Capability execution '{}' already exists",
                record.id
            ));
        }
        self.updated_at_unix_ms = self.updated_at_unix_ms.max(record.updated_at_unix_ms);
        self.records.insert(record.id.clone(), record);
        Ok(())
    }

    pub fn get(&self, id: &CapabilityExecutionId) -> Option<&CapabilityExecutionRecord> {
        self.records.get(id)
    }

    pub fn records(&self) -> impl Iterator<Item = &CapabilityExecutionRecord> {
        self.records.values()
    }

    pub fn for_goal(&self, goal_id: &str) -> Option<&CapabilityExecutionRecord> {
        self.records
            .values()
            .find(|record| record.goal_id == goal_id)
    }

    pub fn update_status(
        &mut self,
        id: &CapabilityExecutionId,
        status: CapabilityExecutionStatus,
        now_unix_ms: u64,
    ) -> Result<(), String> {
        let record = self
            .records
            .get_mut(id)
            .ok_or_else(|| format!("Unknown capability execution '{id}'"))?;
        if now_unix_ms < record.updated_at_unix_ms {
            return Err("Capability execution update time cannot move backwards".into());
        }
        record.status = status;
        record.updated_at_unix_ms = now_unix_ms;
        self.updated_at_unix_ms = self.updated_at_unix_ms.max(now_unix_ms);
        Ok(())
    }

    pub fn attach_verification(
        &mut self,
        id: &CapabilityExecutionId,
        verification_id: VerificationRecordId,
        now_unix_ms: u64,
    ) -> Result<(), String> {
        let record = self
            .records
            .get_mut(id)
            .ok_or_else(|| format!("Unknown capability execution '{id}'"))?;
        if record.verification_record_ids.contains(&verification_id) {
            return Ok(());
        }
        record.verification_record_ids.push(verification_id);
        record.updated_at_unix_ms = record.updated_at_unix_ms.max(now_unix_ms);
        self.updated_at_unix_ms = self.updated_at_unix_ms.max(now_unix_ms);
        Ok(())
    }

    pub fn updated_at_unix_ms(&self) -> u64 {
        self.updated_at_unix_ms
    }

    pub fn validate(&self) -> Result<(), String> {
        for (id, record) in &self.records {
            if id != &record.id {
                return Err("Capability execution key does not match record".into());
            }
            record.validate()?;
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum UnknownCapabilityBehavior {
    GenericGoal,
    TemporaryCapability,
    BuildCapability,
    ReportUnavailable,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct UnknownCapabilityDecision {
    pub behavior: UnknownCapabilityBehavior,
    pub reason: String,
}

impl UnknownCapabilityDecision {
    pub fn new(
        generic_tools_can_satisfy: bool,
        likely_reusable: bool,
        high_stakes: bool,
        can_build_safely: bool,
    ) -> Self {
        let (behavior, reason) = if high_stakes {
            (
                UnknownCapabilityBehavior::ReportUnavailable,
                "High-stakes work requires an installed, reviewed capability",
            )
        } else if generic_tools_can_satisfy && !likely_reusable {
            (
                UnknownCapabilityBehavior::GenericGoal,
                "A bounded one-off goal can use existing authorized tools",
            )
        } else if generic_tools_can_satisfy {
            (
                UnknownCapabilityBehavior::TemporaryCapability,
                "A reusable candidate can run temporarily before review",
            )
        } else if can_build_safely {
            (
                UnknownCapabilityBehavior::BuildCapability,
                "The capability can be built and tested without pretending it is installed",
            )
        } else {
            (
                UnknownCapabilityBehavior::ReportUnavailable,
                "No safe implementation or installed capability is available",
            )
        };
        Self {
            behavior,
            reason: reason.into(),
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        validate_nonempty_bounded("Unknown capability decision reason", &self.reason, 1_000)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compositions_reject_cycles_and_unknown_dependencies() {
        let capability = CapabilityId::new("project.inspect").unwrap();
        let cycle = CapabilityComposition {
            steps: vec![
                CapabilityCompositionStep {
                    id: "a".into(),
                    capability_id: capability.clone(),
                    depends_on: vec!["b".into()],
                },
                CapabilityCompositionStep {
                    id: "b".into(),
                    capability_id: capability,
                    depends_on: vec!["a".into()],
                },
            ],
        };
        assert!(cycle.validate().unwrap_err().contains("cycle"));
    }

    #[test]
    fn unknown_high_stakes_capability_never_runs_as_a_generic_goal() {
        let decision = UnknownCapabilityDecision::new(true, false, true, true);
        assert_eq!(
            decision.behavior,
            UnknownCapabilityBehavior::ReportUnavailable
        );
    }
}
