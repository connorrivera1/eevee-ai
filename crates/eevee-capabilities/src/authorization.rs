use std::collections::BTreeSet;
use std::path::{Component, Path};

use serde::{Deserialize, Serialize};

use crate::{
    AuthorizationEnvelopeId, CapabilityId, ProjectId, WorkspaceId, validate_identifier,
    validate_nonempty_bounded,
};

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthorizedEffect {
    Read,
    CreateLocalFile,
    EditDevelopmentCode,
    RunTest,
    RestartDevelopmentService,
    InspectLog,
    ReversibleDevelopmentChange,
    NetworkRead,
    NavigatePortal,
    ExternalWrite,
    Communication,
    Publish,
    SpendMoney,
    IdentityVerification,
    LegalAgreement,
    SecurityChange,
    ProductionMutation,
    DestructiveAction,
    EmergencyTransport,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AuthorizationScope {
    pub capability_ids: BTreeSet<CapabilityId>,
    #[serde(default)]
    pub tool_ids: BTreeSet<String>,
    #[serde(default)]
    pub workspace_id: Option<WorkspaceId>,
    #[serde(default)]
    pub project_id: Option<ProjectId>,
    #[serde(default)]
    pub allowed_local_roots: BTreeSet<String>,
    #[serde(default)]
    pub allowed_network_domains: BTreeSet<String>,
    pub allowed_effects: BTreeSet<AuthorizedEffect>,
    #[serde(default)]
    pub approval_required_effects: BTreeSet<AuthorizedEffect>,
    #[serde(default)]
    pub forbidden_effects: BTreeSet<AuthorizedEffect>,
}

impl AuthorizationScope {
    fn validate(&self) -> Result<(), String> {
        if self.capability_ids.is_empty() {
            return Err("Authorization scope requires at least one capability".into());
        }
        for tool_id in &self.tool_ids {
            validate_identifier("Authorized tool id", tool_id)?;
        }
        for root in &self.allowed_local_roots {
            validate_safe_absolute_path("Authorized local root", root)?;
        }
        for domain in &self.allowed_network_domains {
            validate_domain(domain)?;
        }
        if !self
            .approval_required_effects
            .is_subset(&self.allowed_effects)
        {
            return Err("Approval-required effects must also be allowed effects".into());
        }
        if !self.allowed_effects.is_disjoint(&self.forbidden_effects) {
            return Err("An authorization effect cannot be both allowed and forbidden".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AuthorizationEnvelope {
    pub id: AuthorizationEnvelopeId,
    pub goal_id: String,
    pub scope: AuthorizationScope,
    pub rationale: String,
    pub created_at_unix_ms: u64,
    pub expires_at_unix_ms: u64,
    pub revoked: bool,
    #[serde(default)]
    pub revoked_at_unix_ms: Option<u64>,
}

impl AuthorizationEnvelope {
    pub fn validate(&self) -> Result<(), String> {
        validate_identifier("Authorization envelope id", self.id.as_str())?;
        validate_identifier("Authorization goal id", &self.goal_id)?;
        validate_nonempty_bounded("Authorization rationale", &self.rationale, 2_000)?;
        self.scope.validate()?;
        if self.expires_at_unix_ms <= self.created_at_unix_ms {
            return Err("Authorization envelope must expire after it is created".into());
        }
        match (self.revoked, self.revoked_at_unix_ms) {
            (true, Some(at)) if at >= self.created_at_unix_ms => {}
            (false, None) => {}
            _ => return Err("Authorization revoked state and timestamp are inconsistent".into()),
        }
        Ok(())
    }

    pub fn evaluate(
        &self,
        request: &AuthorizedActionRequest,
        now_unix_ms: u64,
    ) -> AuthorizationDecision {
        if let Err(error) = self.validate() {
            return AuthorizationDecision::forbidden(self.id.clone(), error);
        }
        if let Err(error) = request.validate() {
            return AuthorizationDecision::forbidden(self.id.clone(), error);
        }
        if self.revoked {
            return AuthorizationDecision::forbidden(
                self.id.clone(),
                "Authorization envelope was revoked",
            );
        }
        if now_unix_ms < self.created_at_unix_ms || now_unix_ms > self.expires_at_unix_ms {
            return AuthorizationDecision::forbidden(
                self.id.clone(),
                "Authorization envelope is not active at this time",
            );
        }
        if !self.scope.capability_ids.contains(&request.capability_id) {
            return AuthorizationDecision::forbidden(
                self.id.clone(),
                format!(
                    "Capability '{}' is outside the authorization envelope",
                    request.capability_id
                ),
            );
        }
        if !self.scope.tool_ids.is_empty() && !self.scope.tool_ids.contains(&request.tool_id) {
            return AuthorizationDecision::forbidden(
                self.id.clone(),
                format!(
                    "Tool '{}' is outside the authorization envelope",
                    request.tool_id
                ),
            );
        }
        if self.scope.workspace_id.as_ref() != request.workspace_id.as_ref()
            && self.scope.workspace_id.is_some()
        {
            return AuthorizationDecision::forbidden(
                self.id.clone(),
                "Workspace does not match the authorization envelope",
            );
        }
        if self.scope.project_id.as_ref() != request.project_id.as_ref()
            && self.scope.project_id.is_some()
        {
            return AuthorizationDecision::forbidden(
                self.id.clone(),
                "Project does not match the authorization envelope",
            );
        }
        if self.scope.forbidden_effects.contains(&request.effect) {
            return AuthorizationDecision::forbidden(
                self.id.clone(),
                "The requested effect is explicitly forbidden",
            );
        }
        if !self.scope.allowed_effects.contains(&request.effect) {
            return AuthorizationDecision::forbidden(
                self.id.clone(),
                "The requested effect is not authorized",
            );
        }
        if let Some(path) = request.local_path.as_deref()
            && !self
                .scope
                .allowed_local_roots
                .iter()
                .any(|root| path_is_within(path, root))
        {
            return AuthorizationDecision::forbidden(
                self.id.clone(),
                "The requested path is outside the authorized local roots",
            );
        }
        if let Some(domain) = request.network_domain.as_deref()
            && !self
                .scope
                .allowed_network_domains
                .iter()
                .any(|allowed| domain == allowed || domain.ends_with(&format!(".{allowed}")))
        {
            return AuthorizationDecision::forbidden(
                self.id.clone(),
                "The requested domain is outside the authorization envelope",
            );
        }
        if self
            .scope
            .approval_required_effects
            .contains(&request.effect)
            && !request.approval.as_ref().is_some_and(|approval| {
                approval.valid_for(&self.id, &request.action_digest, now_unix_ms)
            })
        {
            return AuthorizationDecision::approval_required(
                self.id.clone(),
                "This authorized effect still requires explicit owner approval",
            );
        }
        AuthorizationDecision::allowed(
            self.id.clone(),
            "Action is inside the active authorization envelope",
        )
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct OwnerApprovalBinding {
    pub envelope_id: AuthorizationEnvelopeId,
    pub action_digest: String,
    pub granted_by_owner: bool,
    pub granted_at_unix_ms: u64,
    pub expires_at_unix_ms: u64,
    pub revoked: bool,
}

impl OwnerApprovalBinding {
    fn valid_for(
        &self,
        envelope_id: &AuthorizationEnvelopeId,
        action_digest: &str,
        now_unix_ms: u64,
    ) -> bool {
        self.granted_by_owner
            && !self.revoked
            && &self.envelope_id == envelope_id
            && self.action_digest == action_digest
            && self.granted_at_unix_ms > 0
            && self.granted_at_unix_ms <= now_unix_ms
            && now_unix_ms <= self.expires_at_unix_ms
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AuthorizedActionRequest {
    pub capability_id: CapabilityId,
    pub tool_id: String,
    #[serde(default)]
    pub workspace_id: Option<WorkspaceId>,
    #[serde(default)]
    pub project_id: Option<ProjectId>,
    pub effect: AuthorizedEffect,
    #[serde(default)]
    pub local_path: Option<String>,
    #[serde(default)]
    pub network_domain: Option<String>,
    pub action_digest: String,
    #[serde(default)]
    pub approval: Option<OwnerApprovalBinding>,
}

impl AuthorizedActionRequest {
    pub fn validate(&self) -> Result<(), String> {
        validate_identifier("Action tool id", &self.tool_id)?;
        validate_nonempty_bounded("Action digest", &self.action_digest, 512)?;
        if let Some(path) = self.local_path.as_deref() {
            validate_safe_absolute_path("Action local path", path)?;
        }
        if let Some(domain) = self.network_domain.as_deref() {
            validate_domain(domain)?;
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthorizationOutcome {
    Allowed,
    RequiresApproval,
    Forbidden,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AuthorizationDecision {
    pub envelope_id: AuthorizationEnvelopeId,
    pub outcome: AuthorizationOutcome,
    pub reason: String,
}

impl AuthorizationDecision {
    fn allowed(id: AuthorizationEnvelopeId, reason: impl Into<String>) -> Self {
        Self {
            envelope_id: id,
            outcome: AuthorizationOutcome::Allowed,
            reason: reason.into(),
        }
    }

    fn approval_required(id: AuthorizationEnvelopeId, reason: impl Into<String>) -> Self {
        Self {
            envelope_id: id,
            outcome: AuthorizationOutcome::RequiresApproval,
            reason: reason.into(),
        }
    }

    fn forbidden(id: AuthorizationEnvelopeId, reason: impl Into<String>) -> Self {
        Self {
            envelope_id: id,
            outcome: AuthorizationOutcome::Forbidden,
            reason: reason.into(),
        }
    }
}

fn validate_domain(value: &str) -> Result<(), String> {
    validate_nonempty_bounded("Network domain", value, 253)?;
    if value.starts_with('.')
        || value.ends_with('.')
        || value.contains("..")
        || !value.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'.' || byte == b'-'
        })
    {
        return Err(format!("Invalid normalized network domain '{value}'"));
    }
    Ok(())
}

fn validate_safe_absolute_path(label: &str, value: &str) -> Result<(), String> {
    validate_nonempty_bounded(label, value, 4_096)?;
    let path = Path::new(value);
    if !path.is_absolute()
        || path
            .components()
            .any(|component| matches!(component, Component::ParentDir))
    {
        return Err(format!("{label} must be an absolute normalized path"));
    }
    Ok(())
}

fn path_is_within(candidate: &str, root: &str) -> bool {
    let candidate = Path::new(candidate);
    let root = Path::new(root);
    candidate == root || candidate.starts_with(root)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn envelope() -> AuthorizationEnvelope {
        AuthorizationEnvelope {
            id: AuthorizationEnvelopeId::new("auth.goal-1").unwrap(),
            goal_id: "goal-1".into(),
            scope: AuthorizationScope {
                capability_ids: BTreeSet::from([CapabilityId::new("project.implement").unwrap()]),
                tool_ids: BTreeSet::from(["machine.write_file".into()]),
                workspace_id: Some(WorkspaceId::new("workspace.eevee").unwrap()),
                project_id: Some(ProjectId::new("project.eevee").unwrap()),
                allowed_local_roots: BTreeSet::from(["/work/Eevee".into()]),
                allowed_network_domains: BTreeSet::from(["github.com".into()]),
                allowed_effects: BTreeSet::from([
                    AuthorizedEffect::EditDevelopmentCode,
                    AuthorizedEffect::ProductionMutation,
                    AuthorizedEffect::SpendMoney,
                ]),
                approval_required_effects: BTreeSet::from([
                    AuthorizedEffect::ProductionMutation,
                    AuthorizedEffect::SpendMoney,
                ]),
                forbidden_effects: BTreeSet::from([AuthorizedEffect::EmergencyTransport]),
            },
            rationale: "Implement the approved EEVEE project goal".into(),
            created_at_unix_ms: 100,
            expires_at_unix_ms: 10_000,
            revoked: false,
            revoked_at_unix_ms: None,
        }
    }

    fn request(effect: AuthorizedEffect) -> AuthorizedActionRequest {
        AuthorizedActionRequest {
            capability_id: CapabilityId::new("project.implement").unwrap(),
            tool_id: "machine.write_file".into(),
            workspace_id: Some(WorkspaceId::new("workspace.eevee").unwrap()),
            project_id: Some(ProjectId::new("project.eevee").unwrap()),
            effect,
            local_path: Some("/work/Eevee/crates/new.rs".into()),
            network_domain: None,
            action_digest: "sha256:exact-action".into(),
            approval: None,
        }
    }

    #[test]
    fn already_authorized_reversible_work_does_not_ask_again() {
        let decision = envelope().evaluate(&request(AuthorizedEffect::EditDevelopmentCode), 500);
        assert_eq!(decision.outcome, AuthorizationOutcome::Allowed);
    }

    #[test]
    fn consequential_effect_requires_exact_owner_approval() {
        let envelope = envelope();
        let mut request = request(AuthorizedEffect::ProductionMutation);
        assert_eq!(
            envelope.evaluate(&request, 500).outcome,
            AuthorizationOutcome::RequiresApproval
        );
        request.approval = Some(OwnerApprovalBinding {
            envelope_id: envelope.id.clone(),
            action_digest: request.action_digest.clone(),
            granted_by_owner: true,
            granted_at_unix_ms: 450,
            expires_at_unix_ms: 600,
            revoked: false,
        });
        assert_eq!(
            envelope.evaluate(&request, 500).outcome,
            AuthorizationOutcome::Allowed
        );
    }

    #[test]
    fn path_and_capability_scope_fail_closed() {
        let envelope = envelope();
        let mut request = request(AuthorizedEffect::EditDevelopmentCode);
        request.local_path = Some("/work/Other/file".into());
        assert_eq!(
            envelope.evaluate(&request, 500).outcome,
            AuthorizationOutcome::Forbidden
        );
        request.local_path = Some("/work/Eevee/file".into());
        request.capability_id = CapabilityId::new("research.investigate").unwrap();
        assert_eq!(
            envelope.evaluate(&request, 500).outcome,
            AuthorizationOutcome::Forbidden
        );
    }

    #[test]
    fn expired_or_revoked_envelopes_never_authorize() {
        let mut value = envelope();
        assert_eq!(
            value
                .evaluate(&request(AuthorizedEffect::EditDevelopmentCode), 10_001)
                .outcome,
            AuthorizationOutcome::Forbidden
        );
        value.revoked = true;
        value.revoked_at_unix_ms = Some(200);
        assert_eq!(
            value
                .evaluate(&request(AuthorizedEffect::EditDevelopmentCode), 500)
                .outcome,
            AuthorizationOutcome::Forbidden
        );
    }
}
