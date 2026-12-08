use eevee_kernel::{
    ApprovalAuthorization, ApprovalBinding, ApprovalDetailSection, CapabilityRequest,
};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

pub const DEFAULT_BOUND_APPROVAL_TTL_MS: u64 = 5 * 60 * 1_000;
pub const RANKFORGE_PUBLISH_APPROVAL_TTL_MS: u64 = 30 * 60 * 1_000;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ApprovalCompatibilitySource {
    Kernel,
    HermesNavigation,
    RankForge,
}

pub struct BoundApprovalRequest<'a> {
    pub source: ApprovalCompatibilitySource,
    pub actor: &'a str,
    pub capability: &'a str,
    pub goal_id: &'a str,
    pub step_id: &'a str,
    pub invocation_id: &'a str,
    pub proposed_action: &'a str,
    pub consequence: &'a str,
    pub exact_scope: &'a str,
    pub typed_input: &'a Value,
    pub idempotency_key: &'a str,
    pub requested_at_unix_ms: u64,
    pub expires_at_unix_ms: Option<u64>,
    pub authorization: ApprovalAuthorization,
    /// The literal thing being approved, for approvals a sentence cannot
    /// describe — a shell command, a patch, a process's identity.
    ///
    /// Deliberately *outside* [`typed_action_digest`]. The digest covers the
    /// capability, the scope and the whole typed input, and every detail block
    /// is derived from that same input, so digesting it again would bind
    /// nothing new while making the rendering a consensus problem. What keeps
    /// the two honest is that the detail is a pure function of the arguments —
    /// see `machine_access::machine_mutation_approval`.
    pub detail: Vec<ApprovalDetailSection>,
}

pub fn canonical_bound_approval(
    request: BoundApprovalRequest<'_>,
) -> Result<CapabilityRequest, String> {
    let source_label = match request.source {
        ApprovalCompatibilitySource::Kernel => "kernel",
        ApprovalCompatibilitySource::HermesNavigation => "hermes_navigation",
        ApprovalCompatibilitySource::RankForge => "rankforge",
    };
    let expires_at_unix_ms = request.expires_at_unix_ms.unwrap_or_else(|| {
        request
            .requested_at_unix_ms
            .saturating_add(DEFAULT_BOUND_APPROVAL_TTL_MS)
    });
    let binding = ApprovalBinding {
        goal_id: request.goal_id.trim().into(),
        step_id: request.step_id.trim().into(),
        tool_invocation_id: request.invocation_id.trim().into(),
        proposed_action: request.proposed_action.trim().into(),
        consequence: request.consequence.trim().into(),
        exact_scope: request.exact_scope.trim().into(),
        action_digest: typed_action_digest(
            request.capability,
            request.exact_scope,
            request.typed_input,
        ),
        idempotency_key: request.idempotency_key.trim().into(),
        requested_at_unix_ms: request.requested_at_unix_ms,
        expires_at_unix_ms,
        authorization: request.authorization,
        detail: request.detail,
    };
    binding.validate()?;
    Ok(CapabilityRequest {
        actor: request.actor.trim().into(),
        capability: request.capability.trim().into(),
        scope: request.exact_scope.trim().into(),
        reason: format!(
            "{} approval for {}. Consequence: {}",
            source_label,
            request.proposed_action.trim(),
            request.consequence.trim()
        ),
        binding: Some(binding),
    })
}

pub struct HermesNavigationApprovalRequest<'a> {
    pub goal_id: &'a str,
    pub step_id: &'a str,
    pub invocation_id: &'a str,
    pub action: &'a str,
    pub target: &'a str,
    pub application: Option<&'a str>,
    pub turn_token: &'a str,
    pub now_unix_ms: u64,
}

pub fn hermes_navigation_approval(
    request: HermesNavigationApprovalRequest<'_>,
) -> Result<CapabilityRequest, String> {
    let typed_input = json!({
        "action": request.action,
        "target": request.target,
        "application": request.application,
        "turn_token": request.turn_token,
    });
    canonical_bound_approval(BoundApprovalRequest {
        source: ApprovalCompatibilitySource::HermesNavigation,
        actor: "eevee-hermes",
        capability: "eevee.desktop.navigate",
        goal_id: request.goal_id,
        step_id: request.step_id,
        invocation_id: request.invocation_id,
        proposed_action: "Navigate to one exact owner-requested destination",
        consequence: "Opens or focuses the exact application or public web destination",
        exact_scope: request.target,
        typed_input: &typed_input,
        idempotency_key: request.turn_token,
        requested_at_unix_ms: request.now_unix_ms,
        expires_at_unix_ms: Some(request.now_unix_ms.saturating_add(30_000)),
        authorization: ApprovalAuthorization::SingleUse,
        detail: Vec::new(),
    })
}

pub struct RankForgePublishApprovalRequest<'a> {
    pub goal_id: &'a str,
    pub step_id: &'a str,
    pub invocation_id: &'a str,
    pub project: &'a str,
    pub video_sha256: &'a str,
    pub privacy: &'a str,
    pub idempotency_key: &'a str,
    pub now_unix_ms: u64,
}

pub fn rankforge_publish_approval(
    request: RankForgePublishApprovalRequest<'_>,
) -> Result<CapabilityRequest, String> {
    let typed_input = json!({
        "project": request.project,
        "video_sha256": request.video_sha256,
        "privacy": request.privacy,
    });
    let exact_scope = format!(
        "{}:{}:{}",
        request.project, request.video_sha256, request.privacy
    );
    canonical_bound_approval(BoundApprovalRequest {
        source: ApprovalCompatibilitySource::RankForge,
        actor: "eevee-rankforge",
        capability: "eevee.rankforge.publish",
        goal_id: request.goal_id,
        step_id: request.step_id,
        invocation_id: request.invocation_id,
        proposed_action: "Publish one exact staged video",
        consequence: "Uploads the exact approved bytes to the owner's YouTube channel",
        exact_scope: &exact_scope,
        typed_input: &typed_input,
        idempotency_key: request.idempotency_key,
        requested_at_unix_ms: request.now_unix_ms,
        expires_at_unix_ms: Some(
            request
                .now_unix_ms
                .saturating_add(RANKFORGE_PUBLISH_APPROVAL_TTL_MS),
        ),
        authorization: ApprovalAuthorization::SingleUse,
        detail: Vec::new(),
    })
}

pub fn typed_action_digest(capability: &str, scope: &str, input: &Value) -> String {
    let canonical = canonical_json(&json!({
        "capability": capability,
        "scope": scope,
        "input": input,
    }));
    let bytes = serde_json::to_vec(&canonical).expect("canonical JSON values always serialize");
    format!("{:x}", Sha256::digest(bytes))
}

fn canonical_json(value: &Value) -> Value {
    match value {
        Value::Object(object) => {
            let mut keys = object.keys().collect::<Vec<_>>();
            keys.sort();
            Value::Object(Map::from_iter(
                keys.into_iter()
                    .map(|key| (key.clone(), canonical_json(&object[key]))),
            ))
        }
        Value::Array(values) => Value::Array(values.iter().map(canonical_json).collect()),
        _ => value.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn digest_is_stable_across_json_object_order() {
        let left = json!({"application":"Xcode","options":{"focus":true,"reuse":true}});
        let right = json!({"options":{"reuse":true,"focus":true},"application":"Xcode"});
        assert_eq!(
            typed_action_digest("eevee.application.open", "Xcode", &left),
            typed_action_digest("eevee.application.open", "Xcode", &right)
        );
    }

    #[test]
    fn hermes_adapter_binds_turn_and_exact_destination() {
        let request = hermes_navigation_approval(HermesNavigationApprovalRequest {
            goal_id: "goal-1",
            step_id: "step-1",
            invocation_id: "invocation-1",
            action: "open_application",
            target: "Xcode",
            application: None,
            turn_token: "11111111-1111-4111-8111-111111111111",
            now_unix_ms: 1_000,
        })
        .unwrap();
        let binding = request.binding.unwrap();
        assert_eq!(binding.goal_id, "goal-1");
        assert_eq!(binding.step_id, "step-1");
        assert_eq!(binding.exact_scope, "Xcode");
        assert_eq!(binding.expires_at_unix_ms, 31_000);
    }

    /// The live navigation path and the registry contract must describe the
    /// same capability, or one of them is lying about the other.
    ///
    /// `eevee.desktop.navigate` is unusual: the thing that actually navigates
    /// is the Hermes bridge tool `eevee_navigate`, driven by the Hermes model
    /// inside a live owner turn, and the only Rust-side artifact it shares with
    /// the registry is the `CapabilityRequest` this adapter mints. So the
    /// descriptor is not a plan for an executor — it is the written-down
    /// contract of a capability that runs elsewhere, and nothing but this test
    /// holds the two halves together.
    ///
    /// It also settles the apparent contradiction between
    /// `ApprovalRequirement::Always` and the interface answering these requests
    /// without prompting. Those are not in conflict: an approval is *always*
    /// minted, single-use, and bound to the turn — auto-approval supplies an
    /// answer to it from the owner's own utterance, it does not skip it. The
    /// assertions below are what makes that claim checkable rather than
    /// asserted, and the digest-coverage one is what keeps it true: every
    /// argument the tool contract admits is inside the approved digest, so a
    /// new input field cannot slip past an approval that never saw it.
    #[test]
    fn navigation_binding_matches_the_registry_contract() {
        use eevee_actions::{ApprovalRequirement, IdempotencyBehavior};

        let turn_token = "11111111-1111-4111-8111-111111111111";
        let request = hermes_navigation_approval(HermesNavigationApprovalRequest {
            goal_id: "goal-1",
            step_id: "step-1",
            invocation_id: "invocation-1",
            action: "open_url",
            target: "https://example.com/",
            application: None,
            turn_token,
            now_unix_ms: 1_000,
        })
        .unwrap();
        let registry = crate::ToolRegistry::eevee_defaults();
        let descriptor = registry
            .descriptor(&request.capability)
            .expect("the live navigation binding must name a registered tool");

        assert_eq!(descriptor.id, "eevee.desktop.navigate");
        assert_eq!(descriptor.approval_requirement, ApprovalRequirement::Always);
        assert_eq!(descriptor.idempotency, IdempotencyBehavior::Keyed);

        let binding = request.binding.expect("navigation is never unbound");
        assert_eq!(binding.authorization, ApprovalAuthorization::SingleUse);
        assert_eq!(binding.idempotency_key, turn_token);
        // An approval that outlived the window in which the action may run
        // would be a reusable one wearing a single-use label.
        assert_eq!(
            binding.expires_at_unix_ms - binding.requested_at_unix_ms,
            descriptor.timeout_ms
        );

        let digested = json!({
            "action": "open_url",
            "target": "https://example.com/",
            "application": Value::Null,
            "turn_token": turn_token,
        });
        assert_eq!(
            binding.action_digest,
            typed_action_digest(&descriptor.id, "https://example.com/", &digested)
        );
        let contract_inputs = descriptor.input_schema["properties"]
            .as_object()
            .expect("the navigation contract declares its inputs")
            .keys()
            .cloned()
            .collect::<std::collections::BTreeSet<_>>();
        let digested_inputs = digested
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(
            contract_inputs, digested_inputs,
            "an argument the tool accepts is outside the approved action digest"
        );
    }

    #[test]
    fn rankforge_adapter_binds_exact_bytes_and_privacy() {
        let video_sha256 = "a".repeat(64);
        let request = rankforge_publish_approval(RankForgePublishApprovalRequest {
            goal_id: "goal-2",
            step_id: "step-2",
            invocation_id: "invocation-2",
            project: "project-1",
            video_sha256: &video_sha256,
            privacy: "private",
            idempotency_key: "publish-project-1",
            now_unix_ms: 2_000,
        })
        .unwrap();
        let binding = request.binding.unwrap();
        assert_eq!(
            binding.exact_scope,
            format!("project-1:{}:private", "a".repeat(64))
        );
        assert_eq!(binding.authorization, ApprovalAuthorization::SingleUse);
    }
}
