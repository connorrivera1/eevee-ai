//! Typed, versioned, verification-gated reusable procedures.
//!
//! A skill is registered operational knowledge, not a prompt fragment. It is
//! proposed only from verified work, reviewed and regression-tested before it
//! becomes active, and moved into repair instead of being silently rewritten
//! when a precondition stops holding.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(transparent)]
pub struct SkillId(String);

impl SkillId {
    pub fn new(value: impl Into<String>) -> Result<Self, String> {
        let value = value.into();
        validate_id("Skill id", &value)?;
        if !value.contains('.') {
            return Err("Skill id must be namespaced".into());
        }
        Ok(Self(value))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for SkillId {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SkillLifecycle {
    Candidate,
    AwaitingReview,
    Testing,
    Active,
    RepairRequired,
    Deprecated,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SkillInput {
    pub id: String,
    pub description: String,
    pub required: bool,
    pub sensitive: bool,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SkillPrecondition {
    pub id: String,
    pub description: String,
    pub check_capability_id: String,
    pub expected: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SkillStep {
    pub id: String,
    pub description: String,
    pub capability_id: String,
    pub tool_id: Option<String>,
    pub depends_on: BTreeSet<String>,
    pub permission_ids: BTreeSet<String>,
    pub expected_postconditions: Vec<String>,
    pub failure_recovery: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SkillRegressionTest {
    pub id: String,
    pub fixture_reference: String,
    pub expected_postconditions: Vec<String>,
    pub passed_at_unix_ms: Option<u64>,
    pub evidence_reference: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SkillDefinition {
    pub id: SkillId,
    pub version: u32,
    pub workspace_id: Option<String>,
    pub description: String,
    pub intents: Vec<String>,
    pub inputs: Vec<SkillInput>,
    pub preconditions: Vec<SkillPrecondition>,
    pub permissions: BTreeSet<String>,
    pub steps: Vec<SkillStep>,
    pub expected_postconditions: Vec<String>,
    pub failure_recovery: Vec<String>,
    pub tests: Vec<SkillRegressionTest>,
    pub source_execution_id: String,
    pub source_verification_id: String,
    pub created_at_unix_ms: u64,
}

impl SkillDefinition {
    pub fn validate(&self) -> Result<(), String> {
        validate_id("Skill id", self.id.as_str())?;
        if self.version == 0 || self.description.trim().is_empty() {
            return Err("Skill requires a positive version and description".into());
        }
        validate_unique_ids("Skill intent", &self.intents)?;
        validate_unique_ids(
            "Skill input",
            &self
                .inputs
                .iter()
                .map(|input| input.id.clone())
                .collect::<Vec<_>>(),
        )?;
        validate_unique_ids(
            "Skill precondition",
            &self
                .preconditions
                .iter()
                .map(|precondition| precondition.id.clone())
                .collect::<Vec<_>>(),
        )?;
        if self.intents.is_empty()
            || self.steps.is_empty()
            || self.expected_postconditions.is_empty()
            || self.failure_recovery.is_empty()
            || self.tests.is_empty()
            || self.source_execution_id.trim().is_empty()
            || self.source_verification_id.trim().is_empty()
        {
            return Err(
                "Skill is missing intents, steps, checks, tests, or verified provenance".into(),
            );
        }
        let step_ids: BTreeSet<_> = self.steps.iter().map(|step| step.id.as_str()).collect();
        if step_ids.len() != self.steps.len() {
            return Err("Skill step ids must be unique".into());
        }
        for step in &self.steps {
            validate_id("Skill step id", &step.id)?;
            validate_id("Skill capability id", &step.capability_id)?;
            if step.description.trim().is_empty() || step.expected_postconditions.is_empty() {
                return Err("Skill steps require descriptions and postconditions".into());
            }
            if step
                .depends_on
                .iter()
                .any(|id| !step_ids.contains(id.as_str()) || id == &step.id)
            {
                return Err("Skill step has an unknown or self dependency".into());
            }
            if !step.permission_ids.is_subset(&self.permissions) {
                return Err("Skill step requests a permission outside the skill envelope".into());
            }
        }
        ensure_acyclic(&self.steps)?;
        for test in &self.tests {
            validate_id("Skill test id", &test.id)?;
            if test.fixture_reference.trim().is_empty() || test.expected_postconditions.is_empty() {
                return Err("Skill tests require a fixture and postconditions".into());
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SkillVersion {
    pub definition: SkillDefinition,
    pub lifecycle: SkillLifecycle,
    pub reviewer_reference: Option<String>,
    pub repair_reason: Option<String>,
    pub updated_at_unix_ms: u64,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SkillRegistry {
    #[serde(default)]
    versions: BTreeMap<SkillId, BTreeMap<u32, SkillVersion>>,
    pub revision: u64,
    pub updated_at_unix_ms: u64,
}

impl SkillRegistry {
    pub fn propose(
        &mut self,
        definition: SkillDefinition,
        source_execution_verified: bool,
        now_unix_ms: u64,
    ) -> Result<(), String> {
        definition.validate()?;
        if !source_execution_verified {
            return Err("A skill can only be proposed from verified work".into());
        }
        let versions = self.versions.entry(definition.id.clone()).or_default();
        if versions.contains_key(&definition.version) {
            return Err("Skill version already exists".into());
        }
        if versions
            .keys()
            .next_back()
            .is_some_and(|latest| definition.version <= *latest)
        {
            return Err("New skill versions must increase monotonically".into());
        }
        versions.insert(
            definition.version,
            SkillVersion {
                definition,
                lifecycle: SkillLifecycle::AwaitingReview,
                reviewer_reference: None,
                repair_reason: None,
                updated_at_unix_ms: now_unix_ms,
            },
        );
        self.bump(now_unix_ms);
        Ok(())
    }

    pub fn activate(
        &mut self,
        id: &SkillId,
        version: u32,
        reviewer_reference: String,
        now_unix_ms: u64,
    ) -> Result<(), String> {
        let skill = self
            .versions
            .get_mut(id)
            .and_then(|versions| versions.get_mut(&version))
            .ok_or_else(|| "Unknown skill version".to_string())?;
        if !matches!(
            skill.lifecycle,
            SkillLifecycle::AwaitingReview | SkillLifecycle::Testing
        ) {
            return Err("Only a reviewed candidate can become active".into());
        }
        if reviewer_reference.trim().is_empty() {
            return Err("Skill activation requires a reviewer".into());
        }
        if skill.definition.tests.iter().any(|test| {
            test.passed_at_unix_ms.is_none()
                || test.evidence_reference.as_deref().is_none_or(str::is_empty)
        }) {
            return Err("Every skill regression test must pass with evidence".into());
        }
        skill.lifecycle = SkillLifecycle::Active;
        skill.reviewer_reference = Some(reviewer_reference);
        skill.updated_at_unix_ms = now_unix_ms;
        self.bump(now_unix_ms);
        Ok(())
    }

    pub fn resolve(
        &self,
        intent: &str,
        workspace_id: Option<&str>,
        satisfied_precondition_ids: &BTreeSet<String>,
    ) -> Option<&SkillVersion> {
        self.versions
            .values()
            .flat_map(|versions| versions.values().rev())
            .filter(|skill| skill.lifecycle == SkillLifecycle::Active)
            .filter(|skill| {
                skill
                    .definition
                    .intents
                    .iter()
                    .any(|candidate| candidate == intent)
            })
            .filter(|skill| {
                skill
                    .definition
                    .workspace_id
                    .as_deref()
                    .is_none_or(|workspace| Some(workspace) == workspace_id)
            })
            .filter(|skill| {
                skill
                    .definition
                    .preconditions
                    .iter()
                    .all(|precondition| satisfied_precondition_ids.contains(&precondition.id))
            })
            .max_by_key(|skill| skill.definition.version)
    }

    pub fn active_by_id(
        &self,
        id: &SkillId,
        workspace_id: Option<&str>,
        satisfied_precondition_ids: &BTreeSet<String>,
    ) -> Option<&SkillVersion> {
        self.versions.get(id)?.values().rev().find(|skill| {
            skill.lifecycle == SkillLifecycle::Active
                && skill
                    .definition
                    .workspace_id
                    .as_deref()
                    .is_none_or(|workspace| Some(workspace) == workspace_id)
                && skill
                    .definition
                    .preconditions
                    .iter()
                    .all(|precondition| satisfied_precondition_ids.contains(&precondition.id))
        })
    }

    pub fn require_repair(
        &mut self,
        id: &SkillId,
        version: u32,
        reason: String,
        now_unix_ms: u64,
    ) -> Result<(), String> {
        if reason.trim().is_empty() {
            return Err("Skill repair requires a reason".into());
        }
        let skill = self
            .versions
            .get_mut(id)
            .and_then(|versions| versions.get_mut(&version))
            .ok_or_else(|| "Unknown skill version".to_string())?;
        skill.lifecycle = SkillLifecycle::RepairRequired;
        skill.repair_reason = Some(reason);
        skill.updated_at_unix_ms = now_unix_ms;
        self.bump(now_unix_ms);
        Ok(())
    }

    pub fn versions(&self) -> impl Iterator<Item = &SkillVersion> {
        self.versions
            .values()
            .flat_map(|versions| versions.values())
    }

    pub fn active_versions(&self) -> impl Iterator<Item = &SkillVersion> {
        self.versions()
            .filter(|skill| skill.lifecycle == SkillLifecycle::Active)
    }

    pub fn next_version(&self, id: &SkillId) -> u32 {
        self.versions
            .get(id)
            .and_then(|versions| versions.keys().next_back().copied())
            .unwrap_or(0)
            .saturating_add(1)
    }

    pub fn validate(&self) -> Result<(), String> {
        for (id, versions) in &self.versions {
            for (version, skill) in versions {
                if id != &skill.definition.id || version != &skill.definition.version {
                    return Err("Skill registry key does not match definition".into());
                }
                skill.definition.validate()?;
                if skill.lifecycle == SkillLifecycle::Active
                    && (skill.reviewer_reference.is_none()
                        || skill
                            .definition
                            .tests
                            .iter()
                            .any(|test| test.evidence_reference.is_none()))
                {
                    return Err("Active skill lacks review or regression evidence".into());
                }
            }
        }
        Ok(())
    }

    fn bump(&mut self, now_unix_ms: u64) {
        self.revision = self.revision.saturating_add(1);
        self.updated_at_unix_ms = self.updated_at_unix_ms.max(now_unix_ms);
    }
}

fn ensure_acyclic(steps: &[SkillStep]) -> Result<(), String> {
    fn visit<'a>(
        id: &'a str,
        steps: &'a BTreeMap<&'a str, &'a SkillStep>,
        visiting: &mut BTreeSet<&'a str>,
        visited: &mut BTreeSet<&'a str>,
    ) -> Result<(), String> {
        if visited.contains(id) {
            return Ok(());
        }
        if !visiting.insert(id) {
            return Err("Skill step graph contains a cycle".into());
        }
        for dependency in &steps[id].depends_on {
            visit(dependency, steps, visiting, visited)?;
        }
        visiting.remove(id);
        visited.insert(id);
        Ok(())
    }
    let by_id: BTreeMap<_, _> = steps.iter().map(|step| (step.id.as_str(), step)).collect();
    let mut visiting = BTreeSet::new();
    let mut visited = BTreeSet::new();
    for id in by_id.keys() {
        visit(id, &by_id, &mut visiting, &mut visited)?;
    }
    Ok(())
}

fn validate_unique_ids(label: &str, values: &[String]) -> Result<(), String> {
    let mut unique = BTreeSet::new();
    for value in values {
        validate_id(label, value)?;
        if !unique.insert(value) {
            return Err(format!("Duplicate {label} '{value}'"));
        }
    }
    Ok(())
}

fn validate_id(label: &str, value: &str) -> Result<(), String> {
    if value.is_empty()
        || value.len() > 180
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_' | b':'))
    {
        return Err(format!("{label} must be a 1-180 character identifier"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn definition(evidenced: bool) -> SkillDefinition {
        SkillDefinition {
            id: SkillId::new("rankforge.recover_failed_upload").unwrap(),
            version: 1,
            workspace_id: Some("RankForge".into()),
            description: "Recover a failed upload without losing the original job".into(),
            intents: vec!["recover_failed_upload".into()],
            inputs: vec![SkillInput {
                id: "job_id".into(),
                description: "Failed job".into(),
                required: true,
                sensitive: false,
            }],
            preconditions: vec![SkillPrecondition {
                id: "job_failed".into(),
                description: "Job remains failed".into(),
                check_capability_id: "rankforge.status".into(),
                expected: "failed".into(),
            }],
            permissions: BTreeSet::from(["rankforge.resume".into()]),
            steps: vec![SkillStep {
                id: "recover".into(),
                description: "Run deterministic recovery".into(),
                capability_id: "rankforge.recover".into(),
                tool_id: Some("rankforge.recover".into()),
                depends_on: BTreeSet::new(),
                permission_ids: BTreeSet::from(["rankforge.resume".into()]),
                expected_postconditions: vec!["job resumes from failed stage".into()],
                failure_recovery: vec!["escalate to a worker".into()],
            }],
            expected_postconditions: vec!["delivery independently verified".into()],
            failure_recovery: vec!["mark the skill for repair and escalate".into()],
            tests: vec![SkillRegressionTest {
                id: "failed-upload-fixture".into(),
                fixture_reference: "fixture:rankforge:failed-upload".into(),
                expected_postconditions: vec!["original job retained".into()],
                passed_at_unix_ms: evidenced.then_some(2),
                evidence_reference: evidenced.then(|| "test-receipt-1".into()),
            }],
            source_execution_id: "execution-1".into(),
            source_verification_id: "verification-1".into(),
            created_at_unix_ms: 1,
        }
    }

    #[test]
    fn unverified_work_cannot_become_a_skill() {
        let mut registry = SkillRegistry::default();
        assert!(registry.propose(definition(true), false, 1).is_err());
        assert_eq!(registry.versions().count(), 0);
    }

    #[test]
    fn skill_requires_review_and_tests_then_moves_to_repair_on_drift() {
        let mut registry = SkillRegistry::default();
        let definition = definition(true);
        let id = definition.id.clone();
        registry.propose(definition, true, 1).unwrap();
        registry.activate(&id, 1, "owner-review".into(), 2).unwrap();
        assert!(
            registry
                .resolve(
                    "recover_failed_upload",
                    Some("RankForge"),
                    &BTreeSet::from(["job_failed".into()]),
                )
                .is_some()
        );
        registry
            .require_repair(&id, 1, "Provider contract changed".into(), 3)
            .unwrap();
        assert!(
            registry
                .resolve(
                    "recover_failed_upload",
                    Some("RankForge"),
                    &BTreeSet::from(["job_failed".into()]),
                )
                .is_none()
        );
    }
}
