use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::{
    CapabilityId, RiskCategory, RiskLevel, WorkerTier, WorkspaceId, validate_identifier,
    validate_nonempty_bounded,
};

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct WorkerRequirement {
    pub minimum: WorkerTier,
    pub preferred: WorkerTier,
}

impl WorkerRequirement {
    pub fn validate(&self) -> Result<(), String> {
        if self.preferred < self.minimum {
            return Err("Preferred worker tier cannot be lower than the minimum tier".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CapabilityPermission {
    pub id: String,
    pub required: bool,
    #[serde(default)]
    pub scope: Option<String>,
}

impl CapabilityPermission {
    fn validate(&self) -> Result<(), String> {
        validate_identifier("Capability permission id", &self.id)?;
        if let Some(scope) = self.scope.as_deref() {
            validate_nonempty_bounded("Capability permission scope", scope, 500)?;
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CapabilityRisk {
    pub category: RiskCategory,
    pub level: RiskLevel,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PresentationPreference {
    #[serde(default)]
    pub preferred_surface: Option<String>,
    #[serde(default)]
    pub supported_actions: Vec<String>,
}

impl PresentationPreference {
    fn validate(&self) -> Result<(), String> {
        if let Some(surface) = self.preferred_surface.as_deref() {
            validate_identifier("Preferred surface", surface)?;
        } else if !self.supported_actions.is_empty() {
            return Err("Surface actions require a preferred surface".into());
        }
        validate_unique_identifiers("Surface action", &self.supported_actions)
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct VerificationRequirement {
    pub required: bool,
    pub independent: bool,
    #[serde(default)]
    pub verifier_ids: Vec<String>,
}

impl VerificationRequirement {
    fn validate(&self) -> Result<(), String> {
        validate_unique_identifiers("Verifier", &self.verifier_ids)?;
        if self.required && self.verifier_ids.is_empty() {
            return Err("Required capability verification needs at least one verifier".into());
        }
        if self.independent && !self.required {
            return Err("Independent verification cannot be optional".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct FailureBehavior {
    pub unavailable: String,
    pub missing_input: String,
    pub verification_failed: String,
    pub retry_limit: u16,
}

impl FailureBehavior {
    fn validate(&self) -> Result<(), String> {
        validate_nonempty_bounded("Unavailable failure behavior", &self.unavailable, 500)?;
        validate_nonempty_bounded("Missing-input failure behavior", &self.missing_input, 500)?;
        validate_nonempty_bounded(
            "Verification failure behavior",
            &self.verification_failed,
            500,
        )?;
        if self.retry_limit > 100 {
            return Err("Capability retry limit cannot exceed 100".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CapabilityExample {
    pub utterance: String,
    pub should_use: bool,
    pub reason: String,
}

impl CapabilityExample {
    fn validate(&self) -> Result<(), String> {
        validate_nonempty_bounded("Capability example utterance", &self.utterance, 500)?;
        validate_nonempty_bounded("Capability example reason", &self.reason, 500)
    }
}

/// The complete runtime contract for one dynamically installable capability.
///
/// This intentionally contains every field required by directive section 192,
/// plus a version and tags for deterministic upgrades and bounded discovery.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CapabilityDefinition {
    pub id: CapabilityId,
    pub version: u32,
    pub description: String,
    pub intents: Vec<String>,
    pub required_inputs: Vec<String>,
    #[serde(default)]
    pub optional_inputs: Vec<String>,
    #[serde(default)]
    pub tool_ids: Vec<String>,
    pub worker: WorkerRequirement,
    #[serde(default)]
    pub workspace_associations: BTreeSet<WorkspaceId>,
    #[serde(default)]
    pub permissions: Vec<CapabilityPermission>,
    pub risk: CapabilityRisk,
    #[serde(default)]
    pub presentation: PresentationPreference,
    pub verification: VerificationRequirement,
    pub failure: FailureBehavior,
    pub examples: Vec<CapabilityExample>,
    #[serde(default)]
    pub tags: Vec<String>,
}

impl CapabilityDefinition {
    pub fn validate(&self) -> Result<(), String> {
        validate_identifier("Capability id", self.id.as_str())?;
        if !self.id.as_str().contains('.') {
            return Err("Capability id must be namespaced, for example project.create".into());
        }
        if self.version == 0 {
            return Err("Capability version must be greater than zero".into());
        }
        validate_nonempty_bounded("Capability description", &self.description, 2_000)?;
        validate_unique_identifiers("Capability intent", &self.intents)?;
        if self.intents.is_empty() {
            return Err("Capability requires at least one supported intent".into());
        }
        validate_unique_identifiers("Required input", &self.required_inputs)?;
        validate_unique_identifiers("Optional input", &self.optional_inputs)?;
        let required: BTreeSet<_> = self.required_inputs.iter().collect();
        if self
            .optional_inputs
            .iter()
            .any(|input| required.contains(input))
        {
            return Err("A capability input cannot be both required and optional".into());
        }
        validate_unique_identifiers("Tool id", &self.tool_ids)?;
        self.worker.validate()?;
        if self.tool_ids.is_empty() && self.worker.preferred == WorkerTier::None {
            return Err("Capability requires a tool or a worker".into());
        }
        let mut permission_ids = BTreeSet::new();
        for permission in &self.permissions {
            permission.validate()?;
            if !permission_ids.insert(permission.id.as_str()) {
                return Err(format!(
                    "Duplicate capability permission '{}'",
                    permission.id
                ));
            }
        }
        self.presentation.validate()?;
        self.verification.validate()?;
        self.failure.validate()?;
        if self.examples.is_empty()
            || !self.examples.iter().any(|example| example.should_use)
            || !self.examples.iter().any(|example| !example.should_use)
        {
            return Err(
                "Capability examples must include when it should and should not be used".into(),
            );
        }
        for example in &self.examples {
            example.validate()?;
        }
        validate_unique_identifiers("Capability tag", &self.tags)
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum CapabilityAvailability {
    Available,
    Degraded { reason: String },
    Unavailable { reason: String },
}

impl Default for CapabilityAvailability {
    fn default() -> Self {
        Self::Unavailable {
            reason: "Capability has not passed an availability check".into(),
        }
    }
}

impl CapabilityAvailability {
    pub fn can_discover(&self) -> bool {
        !matches!(self, Self::Unavailable { .. })
    }

    fn validate(&self) -> Result<(), String> {
        match self {
            Self::Available => Ok(()),
            Self::Degraded { reason } | Self::Unavailable { reason } => {
                validate_nonempty_bounded("Capability availability reason", reason, 1_000)
            }
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CapabilityRegistration {
    pub definition: CapabilityDefinition,
    pub availability: CapabilityAvailability,
    pub installed_at_unix_ms: u64,
    pub updated_at_unix_ms: u64,
}

impl CapabilityRegistration {
    pub fn validate(&self) -> Result<(), String> {
        self.definition.validate()?;
        self.availability.validate()?;
        if self.updated_at_unix_ms < self.installed_at_unix_ms {
            return Err("Capability update predates installation".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct IntentContext {
    #[serde(default)]
    pub active_application: Option<String>,
    #[serde(default)]
    pub selected_surface: Option<String>,
    #[serde(default)]
    pub selected_object_id: Option<String>,
    #[serde(default)]
    pub selected_input_kind: Option<String>,
    #[serde(default)]
    pub active_project_id: Option<ProjectIdRef>,
    #[serde(default)]
    pub active_workspace_id: Option<WorkspaceId>,
    #[serde(default)]
    pub screen_state_reference: Option<String>,
    #[serde(default)]
    pub recent_topics: Vec<String>,
    #[serde(default)]
    pub recent_task_ids: Vec<String>,
    #[serde(default)]
    pub ambient_context_reference: Option<String>,
}

/// A local reference avoids importing the full project registry into the
/// conversational intent schema while retaining a typed serialized value.
pub type ProjectIdRef = crate::ProjectId;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct IntentCandidate {
    pub capability_id: CapabilityId,
    /// 0-10,000 basis points; generated confidence is never authority.
    pub confidence_basis_points: u16,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct IntentProposal {
    pub intent: String,
    #[serde(default)]
    pub object_reference: Option<String>,
    pub confidence_basis_points: u16,
    #[serde(default)]
    pub candidates: Vec<IntentCandidate>,
    #[serde(default)]
    pub context: IntentContext,
}

impl IntentProposal {
    pub fn validate(&self) -> Result<(), String> {
        validate_identifier("Intent", &self.intent)?;
        if self.confidence_basis_points > 10_000 {
            return Err("Intent confidence cannot exceed 10,000 basis points".into());
        }
        if let Some(object) = self.object_reference.as_deref() {
            validate_nonempty_bounded("Intent object reference", object, 500)?;
        }
        let mut seen = BTreeSet::new();
        for candidate in &self.candidates {
            if candidate.confidence_basis_points > 10_000 {
                return Err(
                    "Capability candidate confidence cannot exceed 10,000 basis points".into(),
                );
            }
            if !seen.insert(candidate.capability_id.as_str()) {
                return Err(format!(
                    "Duplicate intent candidate '{}'",
                    candidate.capability_id
                ));
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CapabilityMatch {
    pub capability_id: CapabilityId,
    pub version: u32,
    pub score: u32,
    pub reasons: Vec<String>,
    pub availability: CapabilityAvailability,
}

/// A Core-owned explanation that a strongly matched requested capability is
/// registered but cannot currently execute.
///
/// This is deliberately separate from normal discovery: unavailable
/// capabilities must not be advertised to a model as executable, but every
/// conversation channel still needs the same authoritative missing-access
/// fact when the owner explicitly asks to use one.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct UnavailableCapabilityMatch {
    pub capability_id: CapabilityId,
    pub reason: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RegistrationChange {
    Installed,
    Updated,
    Unchanged,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CapabilityRegistry {
    revision: u64,
    updated_at_unix_ms: u64,
    registrations: BTreeMap<CapabilityId, CapabilityRegistration>,
}

impl CapabilityRegistry {
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn updated_at_unix_ms(&self) -> u64 {
        self.updated_at_unix_ms
    }

    pub fn len(&self) -> usize {
        self.registrations.len()
    }

    pub fn is_empty(&self) -> bool {
        self.registrations.is_empty()
    }

    pub fn get(&self, id: &CapabilityId) -> Option<&CapabilityRegistration> {
        self.registrations.get(id)
    }

    pub fn registrations(&self) -> impl Iterator<Item = &CapabilityRegistration> {
        self.registrations.values()
    }

    /// Match only explicit availability questions and direct action requests
    /// against unavailable registrations. Definitions remain excluded from
    /// `discover`, so this can report missing access without making the
    /// capability selectable or executable.
    pub fn match_unavailable_request(&self, request: &str) -> Option<UnavailableCapabilityMatch> {
        let normalized = normalized_phrase(request);
        let addressed = without_presence_address(&normalized);
        let availability_question = [
            "can you",
            "are you able",
            "do you have access",
            "have access",
            "access right now",
            "is connected",
            "are connected",
            "is available",
            "right now",
        ]
        .iter()
        .any(|cue| addressed.contains(cue));
        let action_request = addressed.split_whitespace().next().is_some_and(|word| {
            matches!(
                word,
                "access"
                    | "analyze"
                    | "build"
                    | "check"
                    | "connect"
                    | "create"
                    | "fix"
                    | "get"
                    | "load"
                    | "open"
                    | "pull"
                    | "read"
                    | "retrieve"
                    | "review"
                    | "run"
                    | "show"
                    | "start"
                    | "use"
            )
        });
        if !availability_question && !action_request {
            return None;
        }

        self.registrations
            .values()
            .filter_map(|registration| {
                let CapabilityAvailability::Unavailable { reason } = &registration.availability
                else {
                    return None;
                };
                let score = unavailable_request_relevance(request, registration);
                (score >= 4).then_some((score, registration, reason))
            })
            .max_by(|(left_score, left, _), (right_score, right, _)| {
                left_score
                    .cmp(right_score)
                    .then_with(|| right.definition.id.cmp(&left.definition.id))
            })
            .map(|(_, registration, reason)| UnavailableCapabilityMatch {
                capability_id: registration.definition.id.clone(),
                reason: reason.clone(),
            })
    }

    pub fn register(
        &mut self,
        definition: CapabilityDefinition,
        availability: CapabilityAvailability,
        now_unix_ms: u64,
    ) -> Result<RegistrationChange, String> {
        definition.validate()?;
        availability.validate()?;
        let id = definition.id.clone();
        let (change, installed_at_unix_ms) = match self.registrations.get(&id) {
            None => (RegistrationChange::Installed, now_unix_ms),
            Some(existing)
                if existing.definition == definition && existing.availability == availability =>
            {
                return Ok(RegistrationChange::Unchanged);
            }
            Some(existing) if definition.version < existing.definition.version => {
                return Err(format!(
                    "Capability '{}' cannot downgrade from version {} to {}",
                    id, existing.definition.version, definition.version
                ));
            }
            Some(existing) => (RegistrationChange::Updated, existing.installed_at_unix_ms),
        };
        self.registrations.insert(
            id,
            CapabilityRegistration {
                definition,
                availability,
                installed_at_unix_ms,
                updated_at_unix_ms: now_unix_ms,
            },
        );
        self.bump(now_unix_ms);
        Ok(change)
    }

    pub fn set_availability(
        &mut self,
        id: &CapabilityId,
        availability: CapabilityAvailability,
        now_unix_ms: u64,
    ) -> Result<bool, String> {
        availability.validate()?;
        let registration = self
            .registrations
            .get_mut(id)
            .ok_or_else(|| format!("Unknown capability '{id}'"))?;
        if registration.availability == availability {
            return Ok(false);
        }
        registration.availability = availability;
        registration.updated_at_unix_ms = now_unix_ms;
        self.bump(now_unix_ms);
        Ok(true)
    }

    pub fn unregister(&mut self, id: &CapabilityId, now_unix_ms: u64) -> bool {
        let removed = self.registrations.remove(id).is_some();
        if removed {
            self.bump(now_unix_ms);
        }
        removed
    }

    pub fn discover(
        &self,
        proposal: &IntentProposal,
        limit: usize,
    ) -> Result<Vec<CapabilityMatch>, String> {
        proposal.validate()?;
        if limit == 0 || limit > 64 {
            return Err("Capability discovery limit must be 1-64".into());
        }
        let candidates: BTreeMap<_, _> = proposal
            .candidates
            .iter()
            .map(|candidate| (&candidate.capability_id, candidate.confidence_basis_points))
            .collect();
        let mut matches = Vec::new();
        for registration in self.registrations.values() {
            if !registration.availability.can_discover() {
                continue;
            }
            let definition = &registration.definition;
            let mut score = 0u32;
            let mut reasons = Vec::new();
            if definition
                .intents
                .iter()
                .any(|intent| intent == &proposal.intent)
            {
                score += 6_000;
                reasons.push("supported_intent".into());
            }
            if let Some(confidence) = candidates.get(&definition.id) {
                score += 2_000 + (u32::from(*confidence) * 2_000 / 10_000);
                reasons.push("conversational_candidate".into());
            }
            if let Some(workspace_id) = proposal.context.active_workspace_id.as_ref() {
                if definition.workspace_associations.contains(workspace_id) {
                    score += 1_600;
                    reasons.push("active_workspace".into());
                } else if definition.workspace_associations.is_empty() {
                    score += 100;
                    reasons.push("workspace_neutral".into());
                }
            }
            if proposal.context.selected_surface.as_deref()
                == definition.presentation.preferred_surface.as_deref()
                && proposal.context.selected_surface.is_some()
            {
                score += 1_200;
                reasons.push("selected_surface".into());
            }
            if let Some(input_kind) = proposal.context.selected_input_kind.as_deref()
                && definition
                    .required_inputs
                    .iter()
                    .chain(&definition.optional_inputs)
                    .any(|input| input == input_kind)
            {
                score += 800;
                reasons.push("selected_object_type".into());
            }
            if let Some(application) = proposal.context.active_application.as_deref()
                && definition.tags.iter().any(|tag| tag == application)
            {
                score += 300;
                reasons.push("active_application".into());
            }
            if score == 0 {
                continue;
            }
            if matches!(
                registration.availability,
                CapabilityAvailability::Degraded { .. }
            ) {
                score = score.saturating_sub(250);
                reasons.push("degraded_availability".into());
            }
            matches.push(CapabilityMatch {
                capability_id: definition.id.clone(),
                version: definition.version,
                score,
                reasons,
                availability: registration.availability.clone(),
            });
        }
        matches.sort_by(|left, right| {
            right
                .score
                .cmp(&left.score)
                .then_with(|| left.capability_id.cmp(&right.capability_id))
        });
        matches.truncate(limit);
        Ok(matches)
    }

    pub fn validate(&self) -> Result<(), String> {
        for (id, registration) in &self.registrations {
            if id != &registration.definition.id {
                return Err(format!(
                    "Capability registry key '{id}' does not match definition '{}'",
                    registration.definition.id
                ));
            }
            registration.validate()?;
        }
        Ok(())
    }

    fn bump(&mut self, now_unix_ms: u64) {
        self.revision = self.revision.saturating_add(1);
        self.updated_at_unix_ms = self.updated_at_unix_ms.max(now_unix_ms);
    }
}

fn normalized_phrase(text: &str) -> String {
    text.split(|character: char| !character.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_ascii_lowercase)
        .collect::<Vec<_>>()
        .join(" ")
}

fn without_presence_address(normalized: &str) -> &str {
    for prefix in ["hey eevee ", "eevee ", "quick one "] {
        if let Some(rest) = normalized.strip_prefix(prefix) {
            return rest;
        }
    }
    normalized
}

fn unavailable_request_relevance(query: &str, registration: &CapabilityRegistration) -> usize {
    let definition = &registration.definition;
    lexical_relevance(
        query,
        &format!("{} {}", definition.id, definition.intents.join(" ")),
    ) * 2
        + lexical_relevance(
            query,
            &format!(
                "{} {} {}",
                definition.description,
                definition
                    .examples
                    .iter()
                    .filter(|example| example.should_use)
                    .map(|example| example.utterance.as_str())
                    .collect::<Vec<_>>()
                    .join(" "),
                definition.tags.join(" ")
            ),
        )
}

fn lexical_relevance(query: &str, corpus: &str) -> usize {
    let terms = |value: &str| {
        value
            .to_ascii_lowercase()
            .split(|character: char| !character.is_ascii_alphanumeric())
            .filter(|term| term.len() >= 3 && !CAPABILITY_MATCH_STOPWORDS.contains(term))
            .map(str::to_string)
            .collect::<BTreeSet<_>>()
    };
    let query_terms = terms(query);
    if query_terms.is_empty() {
        return 0;
    }
    let corpus_terms = terms(corpus);
    query_terms.intersection(&corpus_terms).count()
}

const CAPABILITY_MATCH_STOPWORDS: &[&str] = &[
    "about", "and", "are", "been", "being", "can", "could", "did", "does", "for", "from", "how",
    "into", "just", "now", "our", "please", "should", "talking", "that", "the", "these", "this",
    "those", "was", "were", "what", "when", "where", "which", "who", "why", "with", "would", "you",
    "your",
];

fn validate_unique_identifiers(label: &str, values: &[String]) -> Result<(), String> {
    let mut seen = BTreeSet::new();
    for value in values {
        validate_identifier(label, value)?;
        if !seen.insert(value.as_str()) {
            return Err(format!("Duplicate {label} '{value}'"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn capability(id: &str, intent: &str) -> CapabilityDefinition {
        CapabilityDefinition {
            id: CapabilityId::new(id).unwrap(),
            version: 1,
            description: format!("Capability {id}"),
            intents: vec![intent.into()],
            required_inputs: vec!["selected_item".into()],
            optional_inputs: vec!["context".into()],
            tool_ids: vec![format!("{id}.tool")],
            worker: WorkerRequirement {
                minimum: WorkerTier::Luna,
                preferred: WorkerTier::Terra,
            },
            workspace_associations: BTreeSet::new(),
            permissions: vec![CapabilityPermission {
                id: "read_data".into(),
                required: true,
                scope: Some("selected object".into()),
            }],
            risk: CapabilityRisk {
                category: RiskCategory::Ordinary,
                level: RiskLevel::Low,
            },
            presentation: PresentationPreference {
                preferred_surface: Some("ProjectSurface".into()),
                supported_actions: vec!["SHOW".into(), "SELECT".into()],
            },
            verification: VerificationRequirement {
                required: true,
                independent: true,
                verifier_ids: vec!["runtime.state".into()],
            },
            failure: FailureBehavior {
                unavailable: "Report the missing integration".into(),
                missing_input: "Resolve the selected item or ask once".into(),
                verification_failed: "Do not claim completion".into(),
                retry_limit: 2,
            },
            examples: vec![
                CapabilityExample {
                    utterance: "Work on this project".into(),
                    should_use: true,
                    reason: "A project is selected".into(),
                },
                CapabilityExample {
                    utterance: "What time is it?".into(),
                    should_use: false,
                    reason: "No project operation is requested".into(),
                },
            ],
            tags: vec!["Xcode".into()],
        }
    }

    #[test]
    fn definition_requires_the_complete_install_contract() {
        let mut definition = capability("project.create", "create_project");
        assert_eq!(definition.validate(), Ok(()));
        definition.examples.retain(|example| example.should_use);
        assert!(
            definition
                .validate()
                .unwrap_err()
                .contains("should and should not")
        );
    }

    #[test]
    fn registry_is_dynamic_versioned_and_refuses_downgrade() {
        let mut registry = CapabilityRegistry::default();
        let original = capability("project.create", "create_project");
        assert_eq!(
            registry
                .register(original.clone(), CapabilityAvailability::Available, 10)
                .unwrap(),
            RegistrationChange::Installed
        );
        assert_eq!(
            registry
                .register(original, CapabilityAvailability::Available, 11)
                .unwrap(),
            RegistrationChange::Unchanged
        );
        let mut upgraded = capability("project.create", "create_project");
        upgraded.version = 2;
        assert_eq!(
            registry
                .register(upgraded, CapabilityAvailability::Available, 12)
                .unwrap(),
            RegistrationChange::Updated
        );
        assert!(
            registry
                .register(
                    capability("project.create", "create_project"),
                    CapabilityAvailability::Available,
                    13
                )
                .unwrap_err()
                .contains("cannot downgrade")
        );
    }

    #[test]
    fn discovery_uses_intent_workspace_surface_and_selected_object() {
        let workspace = WorkspaceId::new("workspace.meridian").unwrap();
        let mut target = capability("meridian.investigate_customer", "investigate_customer");
        target.workspace_associations.insert(workspace.clone());
        target.presentation.preferred_surface = Some("MeridianSurface".into());
        target.required_inputs = vec!["merchant_case".into()];

        let mut unrelated = capability("rankforge.analyze_video", "investigate_performance");
        unrelated
            .workspace_associations
            .insert(WorkspaceId::new("workspace.rankforge").unwrap());

        let mut registry = CapabilityRegistry::default();
        registry
            .register(target, CapabilityAvailability::Available, 1)
            .unwrap();
        registry
            .register(unrelated, CapabilityAvailability::Available, 1)
            .unwrap();
        let matches = registry
            .discover(
                &IntentProposal {
                    intent: "investigate_customer".into(),
                    object_reference: Some("case-42".into()),
                    confidence_basis_points: 9_600,
                    candidates: Vec::new(),
                    context: IntentContext {
                        active_workspace_id: Some(workspace),
                        selected_surface: Some("MeridianSurface".into()),
                        selected_input_kind: Some("merchant_case".into()),
                        ..Default::default()
                    },
                },
                8,
            )
            .unwrap();
        assert_eq!(matches.len(), 1);
        assert_eq!(
            matches[0].capability_id.as_str(),
            "meridian.investigate_customer"
        );
        assert_eq!(
            matches[0].reasons,
            vec![
                "supported_intent",
                "active_workspace",
                "selected_surface",
                "selected_object_type"
            ]
        );
    }

    #[test]
    fn unavailable_capabilities_are_not_exposed_to_conversation() {
        let mut registry = CapabilityRegistry::default();
        registry
            .register(
                capability("health.review_ecg", "review_ecg"),
                CapabilityAvailability::Unavailable {
                    reason: "Health connector is not installed".into(),
                },
                1,
            )
            .unwrap();
        let result = registry
            .discover(
                &IntentProposal {
                    intent: "review_ecg".into(),
                    object_reference: None,
                    confidence_basis_points: 9_900,
                    candidates: Vec::new(),
                    context: IntentContext::default(),
                },
                8,
            )
            .unwrap();
        assert!(result.is_empty());
    }

    #[test]
    fn unavailable_access_matching_is_core_owned_bounded_and_not_discovery() {
        let mut registry = CapabilityRegistry::default();
        registry
            .register(
                capability("health.review_ecg", "review_ecg"),
                CapabilityAvailability::Unavailable {
                    reason: "Health connector is not installed".into(),
                },
                1,
            )
            .unwrap();
        registry
            .register(
                capability("news.get_current_events", "get_current_events"),
                CapabilityAvailability::Available,
                1,
            )
            .unwrap();

        let availability = registry
            .match_unavailable_request("Can you access health ECG data right now?")
            .expect("explicit missing access must be reported by Core");
        assert_eq!(availability.capability_id.as_str(), "health.review_ecg");
        assert_eq!(availability.reason, "Health connector is not installed");

        let action = registry
            .match_unavailable_request("Eevee, review this health ECG")
            .expect("an addressed direct action must use the same Core decision");
        assert_eq!(action.capability_id, availability.capability_id);

        assert!(
            registry
                .match_unavailable_request("What is an ECG?")
                .is_none(),
            "a factual definition is not an access request"
        );
        assert!(
            registry
                .match_unavailable_request("What's happening in current events right now?")
                .is_none(),
            "an available capability is never reported unavailable"
        );
    }
}
