use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolRisk {
    ReadOnly,
    Low,
    Medium,
    High,
    Critical,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalRequirement {
    Never,
    ConsequenceBased,
    Always,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum IdempotencyBehavior {
    None,
    Natural,
    Keyed,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ToolRetryPolicy {
    pub max_attempts: u8,
    pub backoff_ms: u64,
    pub requires_material_change: bool,
    #[serde(default)]
    pub retryable_failure_codes: Vec<String>,
}

impl ToolRetryPolicy {
    pub fn no_retry() -> Self {
        Self {
            max_attempts: 1,
            backoff_ms: 0,
            requires_material_change: true,
            retryable_failure_codes: Vec::new(),
        }
    }
}

/// The digest key a tool is assumed to use when it does not say.
fn default_digest_field() -> String {
    "sha256".to_string()
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ToolVerificationMethod {
    RuntimeState {
        field: String,
        expected: String,
    },
    ProcessExit {
        expected_code: i32,
    },
    ApplicationProcess,
    VisibleApplicationState {
        status_field: String,
        visible_status: String,
        verified_field: String,
        application_id_field: String,
        state_reference_field: String,
    },
    FileDigest {
        /// Which key in the tool's output carries the hex digest.
        ///
        /// It used to be hard-coded `"sha256"` at the one place that reads it,
        /// which is fine for a tool that writes a file and says so, and silently
        /// fatal for one whose digest has a domain name of its own.
        /// `eevee.rankforge.produce_draft` emits `video_sha256` — its schema
        /// sets `additionalProperties: false`, so it could not have emitted
        /// `sha256` even if someone had thought to — and every successful draft
        /// was therefore read as a missing digest and recorded as REJECTED
        /// evidence. A rendered video, a blocked goal, and no way to resume.
        ///
        /// Defaulted so descriptors and any persisted verification method that
        /// predate the field still deserialize to the old behaviour.
        #[serde(default = "default_digest_field")]
        digest_field: String,
    },
    ApiRoundTrip,
    ProviderReceipt {
        required_field: String,
        /// The values of `required_field` that count as confirmation.
        ///
        /// Empty means "any non-empty value", which is the right reading for a
        /// receipt id or a boolean `verified` flag — the field's PRESENCE is the
        /// confirmation.
        ///
        /// It is the wrong reading for a field whose whole job is to say which
        /// of several things happened. `eevee.engineer.investigate` returns a
        /// `status` constrained by its own schema to
        /// `found | rejected | blocked | exhausted`, and verified on the mere
        /// presence of `status` — so an investigation the policy engine
        /// BLOCKED, or one rejected for overclaiming, completed the goal with
        /// evidence reading "Provider receipt confirmed 'status'". Every one of
        /// the four values is a non-blank string; the check could not fail.
        #[serde(default)]
        confirming_values: Vec<String>,
    },
    Manual {
        instructions: String,
    },
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolAuditBehavior {
    MetadataOnly,
    SanitizedInputAndOutput,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ToolAvailability {
    Available,
    Degraded { reason: String },
    Unavailable { reason: String },
}

impl ToolAvailability {
    pub fn is_available(&self) -> bool {
        matches!(self, Self::Available | Self::Degraded { .. })
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum InterruptionPolicy {
    ResumeAutomatically,
    VerifyBeforeResume,
    RenewApproval,
    NeverResume,
}

/// A tool exposed by a capability provider (MCP server), as advertised to agents.
/// `name` is the fully namespaced form `{server}__{tool}` so the executor can
/// route calls back to the right server.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct ToolDescriptor {
    pub id: String,
    pub version: String,
    pub name: String,
    pub description: String,
    /// JSON Schema for the tool input, passed through verbatim to the model.
    pub input_schema: serde_json::Value,
    /// JSON Schema for the verified result persisted by the orchestrator.
    pub output_schema: serde_json::Value,
    /// The capability server this tool belongs to (e.g. "playwright", "fetch").
    pub server: String,
    pub permission_scope: String,
    pub risk: ToolRisk,
    pub approval_requirement: ApprovalRequirement,
    pub idempotency: IdempotencyBehavior,
    pub timeout_ms: u64,
    pub retry_policy: ToolRetryPolicy,
    pub verification: ToolVerificationMethod,
    pub audit_behavior: ToolAuditBehavior,
    pub availability: ToolAvailability,
    #[serde(default)]
    pub required_credentials: Vec<String>,
    #[serde(default)]
    pub required_dependencies: Vec<String>,
    pub interruption_policy: InterruptionPolicy,
}

impl ToolDescriptor {
    pub fn validate(&self) -> Result<(), String> {
        for (label, value) in [
            ("tool id", self.id.as_str()),
            ("tool version", self.version.as_str()),
            ("tool name", self.name.as_str()),
            ("tool description", self.description.as_str()),
            ("permission scope", self.permission_scope.as_str()),
        ] {
            if value.trim().is_empty() {
                return Err(format!("{label} cannot be empty"));
            }
        }
        if !self.input_schema.is_object() || !self.output_schema.is_object() {
            return Err("Tool input and output schemas must be JSON Schema objects".into());
        }
        if self.timeout_ms == 0 {
            return Err("Tool timeout must be greater than zero".into());
        }
        if self.retry_policy.max_attempts == 0 {
            return Err("Tool retry policy must allow at least one attempt".into());
        }
        // The approval invariant is the owner's confirm set, not the risk
        // tier. Risk used to imply approval here, which quietly made every
        // High/Critical tool an interruption whatever the owner's rule said —
        // a shell command and a publish are both "Critical", and only one of
        // them is his to be asked about. What cannot happen is the reverse: a
        // tool on the confirm set (money, secrets, publish/as-him) registered
        // as approval-free.
        if crate::reversal::requires_owner_confirmation(&self.id).is_some()
            && self.approval_requirement == ApprovalRequirement::Never
        {
            return Err("A confirm-set tool cannot bypass approval".into());
        }
        if let ToolVerificationMethod::VisibleApplicationState {
            status_field,
            visible_status,
            verified_field,
            application_id_field,
            state_reference_field,
        } = &self.verification
        {
            for (label, value) in [
                ("visible-state status field", status_field.as_str()),
                ("visible-state status value", visible_status.as_str()),
                ("visible-state verification field", verified_field.as_str()),
                (
                    "visible-state application id field",
                    application_id_field.as_str(),
                ),
                (
                    "visible-state reference field",
                    state_reference_field.as_str(),
                ),
            ] {
                if value.trim().is_empty() {
                    return Err(format!("{label} cannot be empty"));
                }
            }
        }
        Ok(())
    }
}

/// A tool invocation requested by a model turn.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct ToolCall {
    /// Provider-issued id (Anthropic `tool_use.id`) echoed back in the result.
    pub id: String,
    /// Fully namespaced tool name (`{server}__{tool}`).
    pub name: String,
    pub arguments: serde_json::Value,
}

impl ToolCall {
    /// Split a namespaced name into (server, tool). Falls back to ("", name)
    /// for un-namespaced internal tools.
    pub fn server_and_tool(&self) -> (&str, &str) {
        match self.name.split_once("__") {
            Some((server, tool)) => (server, tool),
            None => ("", self.name.as_str()),
        }
    }
}

/// The outcome of a tool invocation, fed back to the model as a tool_result.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct ToolResult {
    pub call_id: String,
    pub content: String,
    pub is_error: bool,
}

impl ToolResult {
    pub fn ok(call_id: impl Into<String>, content: impl Into<String>) -> Self {
        Self {
            call_id: call_id.into(),
            content: content.into(),
            is_error: false,
        }
    }

    pub fn error(call_id: impl Into<String>, content: impl Into<String>) -> Self {
        Self {
            call_id: call_id.into(),
            content: content.into(),
            is_error: true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn descriptor() -> ToolDescriptor {
        ToolDescriptor {
            id: "eevee.runtime.inspect".into(),
            version: "1.0.0".into(),
            name: "runtime__inspect".into(),
            description: "Inspect current runtime state".into(),
            input_schema: serde_json::json!({
                "type": "object",
                "additionalProperties": false
            }),
            output_schema: serde_json::json!({
                "type": "object",
                "properties": {"status": {"type": "string"}},
                "required": ["status"],
                "additionalProperties": false
            }),
            server: "runtime".into(),
            permission_scope: "runtime:read".into(),
            risk: ToolRisk::ReadOnly,
            approval_requirement: ApprovalRequirement::Never,
            idempotency: IdempotencyBehavior::Natural,
            timeout_ms: 1_000,
            retry_policy: ToolRetryPolicy::no_retry(),
            verification: ToolVerificationMethod::RuntimeState {
                field: "status".into(),
                expected: "ready".into(),
            },
            audit_behavior: ToolAuditBehavior::MetadataOnly,
            availability: ToolAvailability::Available,
            required_credentials: Vec::new(),
            required_dependencies: Vec::new(),
            interruption_policy: InterruptionPolicy::ResumeAutomatically,
        }
    }

    #[test]
    fn descriptor_requires_complete_execution_contract() {
        assert_eq!(descriptor().validate(), Ok(()));
        let mut invalid = descriptor();
        invalid.timeout_ms = 0;
        assert_eq!(
            invalid.validate(),
            Err("Tool timeout must be greater than zero".into())
        );
        invalid.timeout_ms = 1;
        // Risk alone no longer implies approval — the owner's confirm set
        // does. A High-risk local tool may be approval-free...
        invalid.risk = ToolRisk::High;
        assert_eq!(invalid.validate(), Ok(()));
        // ...but a confirm-set tool may not. The confirm set is money and
        // credentials only; publishing was removed from it on the owner's
        // instruction, so the example here is a spend.
        invalid.id = "payment__charge".into();
        assert_eq!(
            invalid.validate(),
            Err("A confirm-set tool cannot bypass approval".into())
        );
    }

    #[test]
    fn unavailable_tool_is_not_executable() {
        assert!(ToolAvailability::Available.is_available());
        assert!(
            !ToolAvailability::Unavailable {
                reason: "credential missing".into()
            }
            .is_available()
        );
    }

    #[test]
    fn namespaced_tool_name_splits() {
        let call = ToolCall {
            id: "tu_1".into(),
            name: "playwright__browser_navigate".into(),
            arguments: serde_json::json!({}),
        };
        assert_eq!(call.server_and_tool(), ("playwright", "browser_navigate"));
    }

    #[test]
    fn internal_tool_name_has_empty_server() {
        let call = ToolCall {
            id: "tu_2".into(),
            name: "record_report".into(),
            arguments: serde_json::json!({}),
        };
        assert_eq!(call.server_and_tool(), ("", "record_report"));
    }
}
