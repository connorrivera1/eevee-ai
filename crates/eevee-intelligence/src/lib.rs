//! The swappable cognition boundary for one E.E.V.E.E. intelligence.
//!
//! This crate owns no UI, tools, memory database, model process, or provider
//! credential. It defines the contract between those durable capabilities and
//! whichever foundation model currently supplies E.E.V.E.E.'s cognition.
//! Changing the local or deep-capability provider must not require rebuilding
//! the rest of E.E.V.E.E.
//!
//! Deep capability is deliberately not represented as another personality. It
//! receives a bounded, policy-filtered internal packet and returns work to the
//! same persistent E.E.V.E.E., which owns the final decision and owner-facing
//! text.

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::cmp::Reverse;
use std::collections::BTreeSet;
use thiserror::Error;

pub mod conversation;
pub mod provider_contracts;
pub mod providers;

pub const DEFAULT_PRIMARY_MODEL: &str = "LFM2.5-1.2B-Instruct";
pub const DEFAULT_DEEP_CAPABILITY_MODEL: &str = "GPT-5.6 Sol";
pub const DEFAULT_PRIMARY_PROVIDER_MODEL: &str = "LiquidAI/LFM2.5-1.2B-Instruct-MLX-4bit";
pub const PREFERRED_PRIMARY_PROVIDER_MODEL: &str = "LiquidAI/LFM2.5-2.6B-MLX-4bit";
pub const DEFAULT_DEEP_CAPABILITY_PROVIDER_MODEL: &str = "gpt-5.6-sol";
pub const DEFAULT_DEEP_CAPABILITY_CONTEXT_BYTES: usize = 48 * 1024;

// Compatibility aliases for callers migrating from the pre-Codex naming.
// They intentionally resolve to the current deep-capability backend; no Qwen
// Max route remains in the active architecture.
pub const DEFAULT_EXPERT_MODEL: &str = DEFAULT_DEEP_CAPABILITY_MODEL;
pub const DEFAULT_EXPERT_PROVIDER_MODEL: &str = DEFAULT_DEEP_CAPABILITY_PROVIDER_MODEL;
pub const DEFAULT_EXPERT_CONTEXT_BYTES: usize = DEFAULT_DEEP_CAPABILITY_CONTEXT_BYTES;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelRole {
    PrimaryLocal,
    InternalExpert,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelLocation {
    Local,
    Remote,
}

/// A logical model and the provider-specific identifier used to reach it.
/// E.E.V.E.E.'s identity is intentionally absent from this type.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct FoundationModel {
    pub logical_name: String,
    pub provider_model: String,
    pub role: ModelRole,
    pub location: ModelLocation,
}

impl FoundationModel {
    pub fn primary(provider_model: impl Into<String>) -> Self {
        Self {
            logical_name: DEFAULT_PRIMARY_MODEL.into(),
            provider_model: provider_model.into(),
            role: ModelRole::PrimaryLocal,
            location: ModelLocation::Local,
        }
    }

    pub fn expert(provider_model: impl Into<String>) -> Self {
        Self::deep_capability(provider_model)
    }

    pub fn deep_capability(provider_model: impl Into<String>) -> Self {
        Self {
            logical_name: DEFAULT_DEEP_CAPABILITY_MODEL.into(),
            provider_model: provider_model.into(),
            role: ModelRole::InternalExpert,
            location: ModelLocation::Remote,
        }
    }

    fn validate(&self) -> Result<(), IntelligenceError> {
        if self.logical_name.trim().is_empty() || self.provider_model.trim().is_empty() {
            return Err(IntelligenceError::InvalidConfiguration(
                "model names cannot be empty".into(),
            ));
        }
        if self.role == ModelRole::PrimaryLocal && self.location != ModelLocation::Local {
            return Err(IntelligenceError::InvalidConfiguration(
                "the primary cognition model must be local".into(),
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Complexity {
    Routine,
    Moderate,
    High,
    VeryHigh,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Consequence {
    Low,
    Normal,
    High,
    Critical,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CognitiveTask {
    Conversation,
    ContextInference,
    Planning,
    ToolSelection,
    ToolRecovery,
    Coding,
    Debugging,
    SecurityAnalysis,
    IncidentResponse,
    MemoryDecision,
    ProactiveDecision,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct ReasoningSignals {
    /// Confidence reported by the primary model, in basis points.
    pub primary_confidence_basis_points: Option<u16>,
    pub failed_attempts: u8,
    pub complexity: Option<Complexity>,
    pub consequence: Option<Consequence>,
    pub estimated_code_files: u16,
    pub unfamiliar_architecture: bool,
    pub contradictory_evidence: u8,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct EscalationPolicy {
    pub score_threshold: u16,
    pub low_confidence_basis_points: u16,
    pub repeated_failure_threshold: u8,
    pub large_code_scope_files: u16,
}

impl Default for EscalationPolicy {
    fn default() -> Self {
        Self {
            score_threshold: 6,
            low_confidence_basis_points: 6_000,
            repeated_failure_threshold: 2,
            large_code_scope_files: 20,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct EscalationDecision {
    pub escalate: bool,
    pub score: u16,
    pub reasons: Vec<String>,
}

impl EscalationPolicy {
    pub fn decide(&self, signals: &ReasoningSignals) -> EscalationDecision {
        let mut score = 0_u16;
        let mut reasons = Vec::new();

        if signals
            .primary_confidence_basis_points
            .is_some_and(|value| value < self.low_confidence_basis_points)
        {
            score = score.saturating_add(3);
            reasons.push("primary confidence is low".into());
        }
        if signals.failed_attempts >= self.repeated_failure_threshold {
            score = score.saturating_add(4);
            reasons.push("multiple materially different attempts failed".into());
        } else if signals.failed_attempts == 1 {
            score = score.saturating_add(1);
        }
        match signals.complexity {
            Some(Complexity::High) => {
                score = score.saturating_add(2);
                reasons.push("reasoning complexity is high".into());
            }
            Some(Complexity::VeryHigh) => {
                score = score.saturating_add(4);
                reasons.push("reasoning complexity is very high".into());
            }
            _ => {}
        }
        match signals.consequence {
            Some(Consequence::High) => {
                score = score.saturating_add(2);
                reasons.push("the consequence of a wrong answer is high".into());
            }
            Some(Consequence::Critical) => {
                score = score.saturating_add(4);
                reasons.push("the consequence of a wrong answer is critical".into());
            }
            _ => {}
        }
        if signals.estimated_code_files >= self.large_code_scope_files {
            score = score.saturating_add(2);
            reasons.push("the code scope is large".into());
        }
        if signals.unfamiliar_architecture {
            score = score.saturating_add(2);
            reasons.push("the architecture is unfamiliar".into());
        }
        if signals.contradictory_evidence > 0 {
            score = score.saturating_add(
                2_u16.saturating_mul(u16::from(signals.contradictory_evidence.min(2))),
            );
            reasons.push("available evidence contradicts itself".into());
        }

        EscalationDecision {
            escalate: score >= self.score_threshold,
            score,
            reasons,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ContextKind {
    ActiveTask,
    CurrentScreen,
    RecentConversation,
    Memory,
    ToolResult,
    RepositoryEvidence,
    RuntimeEvidence,
    Policy,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ContextSensitivity {
    Public,
    OwnerPrivate,
    Sensitive,
    Secret,
    LocalOnly,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ContextItem {
    pub kind: ContextKind,
    pub sensitivity: ContextSensitivity,
    pub provenance: String,
    pub content: String,
    /// Higher values survive bounded expert-context assembly first.
    pub priority: u8,
    /// A separate policy decision from sensitivity. Both must permit exposure.
    pub allow_internal_expert: bool,
}

impl ContextItem {
    fn expert_eligible(&self) -> bool {
        self.allow_internal_expert
            && !matches!(
                self.sensitivity,
                ContextSensitivity::Secret | ContextSensitivity::LocalOnly
            )
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ToolDefinition {
    pub name: String,
    pub description: String,
    pub input_schema: Value,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RequestedToolCall {
    pub name: String,
    pub arguments: Value,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CognitionRequest {
    pub request_id: String,
    pub task: CognitiveTask,
    pub owner_goal: String,
    pub system_identity: String,
    pub context: Vec<ContextItem>,
    pub tools: Vec<ToolDefinition>,
    pub signals: ReasoningSignals,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ObservationRequest {
    pub cognition: CognitionRequest,
    pub observation: ContextItem,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ToolContinuationRequest {
    pub cognition: CognitionRequest,
    pub tool_call: RequestedToolCall,
    pub result: ContextItem,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum InvocationPhase {
    Primary,
    ExpertAnalysis,
    PrimarySynthesis,
    Observation,
    ToolContinuation,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ModelInvocation {
    pub request_id: String,
    pub phase: InvocationPhase,
    pub task: CognitiveTask,
    pub owner_goal: String,
    pub system_identity: String,
    pub context: Vec<ContextItem>,
    pub tools: Vec<ToolDefinition>,
    /// Advice from the hidden expert. It is context for the primary, never a
    /// user-visible assistant turn.
    pub internal_expert_advice: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct ModelUsage {
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub latency_ms: Option<u64>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ModelResponse {
    pub text: String,
    pub confidence_basis_points: Option<u16>,
    pub tool_calls: Vec<RequestedToolCall>,
    pub usage: ModelUsage,
}

impl ModelResponse {
    fn validate(&self) -> Result<(), IntelligenceError> {
        if self.text.trim().is_empty() && self.tool_calls.is_empty() {
            return Err(IntelligenceError::InvalidModelResponse(
                "a model response must contain text or a tool call".into(),
            ));
        }
        if self
            .confidence_basis_points
            .is_some_and(|confidence| confidence > 10_000)
        {
            return Err(IntelligenceError::InvalidModelResponse(
                "model confidence cannot exceed 10000 basis points".into(),
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ExpertReceipt {
    pub invoked: bool,
    pub model: Option<String>,
    pub decision: EscalationDecision,
    pub context_items_sent: usize,
    pub context_bytes_sent: usize,
    pub failure: Option<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct IntelligenceResponse {
    /// Always produced by the primary cognition model.
    pub text: String,
    pub tool_calls: Vec<RequestedToolCall>,
    pub primary_model: String,
    pub primary_usage: ModelUsage,
    /// Runtime/audit data. User surfaces need not expose it during normal use.
    pub expert: ExpertReceipt,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct IntelligenceConfig {
    pub primary: FoundationModel,
    pub expert: Option<FoundationModel>,
    pub escalation: EscalationPolicy,
    pub expert_context_bytes: usize,
}

impl Default for IntelligenceConfig {
    fn default() -> Self {
        Self {
            primary: FoundationModel::primary(DEFAULT_PRIMARY_PROVIDER_MODEL),
            expert: Some(FoundationModel::expert(DEFAULT_EXPERT_PROVIDER_MODEL)),
            escalation: EscalationPolicy::default(),
            expert_context_bytes: DEFAULT_EXPERT_CONTEXT_BYTES,
        }
    }
}

impl IntelligenceConfig {
    pub fn validate(&self) -> Result<(), IntelligenceError> {
        self.primary.validate()?;
        if self.primary.role != ModelRole::PrimaryLocal {
            return Err(IntelligenceError::InvalidConfiguration(
                "the configured primary model has the wrong role".into(),
            ));
        }
        if let Some(expert) = &self.expert {
            expert.validate()?;
            if expert.role != ModelRole::InternalExpert {
                return Err(IntelligenceError::InvalidConfiguration(
                    "the configured expert model has the wrong role".into(),
                ));
            }
        }
        if self.expert_context_bytes == 0 {
            return Err(IntelligenceError::InvalidConfiguration(
                "expert context must have a positive byte bound".into(),
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Error)]
pub enum BackendError {
    #[error("backend unavailable: {0}")]
    Unavailable(String),
    #[error("backend request failed: {0}")]
    Request(String),
}

#[derive(Debug, Error)]
pub enum IntelligenceError {
    #[error("invalid intelligence configuration: {0}")]
    InvalidConfiguration(String),
    #[error("primary cognition failed: {0}")]
    PrimaryFailed(String),
    #[error("invalid model response: {0}")]
    InvalidModelResponse(String),
}

#[async_trait]
pub trait CognitionBackend: Send + Sync {
    async fn invoke(
        &self,
        model: &FoundationModel,
        request: ModelInvocation,
    ) -> Result<ModelResponse, BackendError>;
}

#[async_trait]
pub trait EeveeIntelligence: Send + Sync {
    async fn generate(
        &self,
        request: CognitionRequest,
    ) -> Result<IntelligenceResponse, IntelligenceError>;

    async fn reason(
        &self,
        request: CognitionRequest,
    ) -> Result<IntelligenceResponse, IntelligenceError>;

    async fn observe(
        &self,
        request: ObservationRequest,
    ) -> Result<IntelligenceResponse, IntelligenceError>;

    async fn use_tool(
        &self,
        request: ToolContinuationRequest,
    ) -> Result<IntelligenceResponse, IntelligenceError>;
}

/// One intelligence backed by a primary local model and an optional hidden
/// expert resource. The two backend values may use different transports.
pub struct UnifiedEeveeIntelligence<P, E> {
    config: IntelligenceConfig,
    primary: P,
    expert: Option<E>,
}

impl<P, E> UnifiedEeveeIntelligence<P, E>
where
    P: CognitionBackend,
    E: CognitionBackend,
{
    pub fn new(
        config: IntelligenceConfig,
        primary: P,
        expert: Option<E>,
    ) -> Result<Self, IntelligenceError> {
        config.validate()?;
        Ok(Self {
            config,
            primary,
            expert,
        })
    }

    pub fn config(&self) -> &IntelligenceConfig {
        &self.config
    }

    async fn run(
        &self,
        mut request: CognitionRequest,
        phase: InvocationPhase,
    ) -> Result<IntelligenceResponse, IntelligenceError> {
        let first = self
            .primary
            .invoke(&self.config.primary, invocation(&request, phase, None))
            .await
            .map_err(|error| IntelligenceError::PrimaryFailed(error.to_string()))?;
        first.validate()?;

        if request.signals.primary_confidence_basis_points.is_none() {
            request.signals.primary_confidence_basis_points = first.confidence_basis_points;
        }
        let decision = self.config.escalation.decide(&request.signals);
        let mut receipt = ExpertReceipt {
            invoked: false,
            model: None,
            decision: decision.clone(),
            context_items_sent: 0,
            context_bytes_sent: 0,
            failure: None,
        };

        if !decision.escalate {
            return Ok(response_from_primary(&self.config, first, receipt));
        }

        let (Some(expert_model), Some(expert_backend)) =
            (self.config.expert.as_ref(), self.expert.as_ref())
        else {
            receipt.failure = Some("internal expert is not configured or available".into());
            return Ok(response_from_primary(&self.config, first, receipt));
        };

        let packet = expert_context(&request.context, self.config.expert_context_bytes);
        receipt.invoked = true;
        receipt.model = Some(expert_model.logical_name.clone());
        receipt.context_items_sent = packet.items.len();
        receipt.context_bytes_sent = packet.bytes;

        let mut expert_request = request.clone();
        expert_request.context = packet.items;
        // The expert advises. It never acts in the world or speaks to Connor.
        expert_request.tools.clear();
        let advice = match expert_backend
            .invoke(
                expert_model,
                invocation(&expert_request, InvocationPhase::ExpertAnalysis, None),
            )
            .await
        {
            Ok(advice) => {
                if let Err(error) = advice.validate() {
                    receipt.failure = Some(error.to_string());
                    return Ok(response_from_primary(&self.config, first, receipt));
                }
                advice.text
            }
            Err(error) => {
                receipt.failure = Some(error.to_string());
                return Ok(response_from_primary(&self.config, first, receipt));
            }
        };

        let synthesis = self
            .primary
            .invoke(
                &self.config.primary,
                invocation(&request, InvocationPhase::PrimarySynthesis, Some(advice)),
            )
            .await
            .map_err(|error| IntelligenceError::PrimaryFailed(error.to_string()))?;
        synthesis.validate()?;
        Ok(response_from_primary(&self.config, synthesis, receipt))
    }
}

#[async_trait]
impl<P, E> EeveeIntelligence for UnifiedEeveeIntelligence<P, E>
where
    P: CognitionBackend,
    E: CognitionBackend,
{
    async fn generate(
        &self,
        request: CognitionRequest,
    ) -> Result<IntelligenceResponse, IntelligenceError> {
        self.run(request, InvocationPhase::Primary).await
    }

    async fn reason(
        &self,
        mut request: CognitionRequest,
    ) -> Result<IntelligenceResponse, IntelligenceError> {
        if request.signals.complexity.is_none() {
            request.signals.complexity = Some(Complexity::High);
        }
        self.run(request, InvocationPhase::Primary).await
    }

    async fn observe(
        &self,
        mut request: ObservationRequest,
    ) -> Result<IntelligenceResponse, IntelligenceError> {
        request.cognition.context.push(request.observation);
        self.run(request.cognition, InvocationPhase::Observation)
            .await
    }

    async fn use_tool(
        &self,
        mut request: ToolContinuationRequest,
    ) -> Result<IntelligenceResponse, IntelligenceError> {
        request.cognition.context.push(ContextItem {
            kind: ContextKind::ToolResult,
            sensitivity: request.result.sensitivity,
            provenance: format!("tool:{}", request.tool_call.name),
            content: request.result.content,
            priority: request.result.priority,
            allow_internal_expert: request.result.allow_internal_expert,
        });
        self.run(request.cognition, InvocationPhase::ToolContinuation)
            .await
    }
}

fn invocation(
    request: &CognitionRequest,
    phase: InvocationPhase,
    internal_expert_advice: Option<String>,
) -> ModelInvocation {
    ModelInvocation {
        request_id: request.request_id.clone(),
        phase,
        task: request.task,
        owner_goal: request.owner_goal.clone(),
        system_identity: request.system_identity.clone(),
        context: request.context.clone(),
        tools: request.tools.clone(),
        internal_expert_advice,
    }
}

fn response_from_primary(
    config: &IntelligenceConfig,
    primary: ModelResponse,
    expert: ExpertReceipt,
) -> IntelligenceResponse {
    IntelligenceResponse {
        text: primary.text,
        tool_calls: primary.tool_calls,
        primary_model: config.primary.logical_name.clone(),
        primary_usage: primary.usage,
        expert,
    }
}

struct ExpertContext {
    items: Vec<ContextItem>,
    bytes: usize,
}

fn expert_context(items: &[ContextItem], maximum_bytes: usize) -> ExpertContext {
    let mut eligible = items
        .iter()
        .enumerate()
        .filter(|(_, item)| item.expert_eligible())
        .collect::<Vec<_>>();
    eligible.sort_by_key(|(index, item)| (Reverse(item.priority), *index));

    let mut selected = Vec::new();
    let mut bytes = 0_usize;
    let mut provenance = BTreeSet::new();
    for (_, item) in eligible {
        let item_bytes = item.content.len().saturating_add(item.provenance.len());
        if bytes.saturating_add(item_bytes) > maximum_bytes {
            continue;
        }
        // Repeated copies of the same observation are not useful expert
        // context and can otherwise crowd out contradictory evidence.
        let fingerprint = (item.provenance.clone(), item.content.clone());
        if !provenance.insert(fingerprint) {
            continue;
        }
        bytes = bytes.saturating_add(item_bytes);
        selected.push(item.clone());
    }
    ExpertContext {
        items: selected,
        bytes,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use std::sync::{Arc, Mutex};
    use tokio::sync::Notify;

    struct FakeBackend {
        replies: Mutex<VecDeque<Result<ModelResponse, BackendError>>>,
        calls: Mutex<Vec<ModelInvocation>>,
    }

    impl FakeBackend {
        fn new(replies: Vec<Result<ModelResponse, BackendError>>) -> Self {
            Self {
                replies: Mutex::new(replies.into()),
                calls: Mutex::new(Vec::new()),
            }
        }

        fn call_count(&self) -> usize {
            self.calls.lock().unwrap().len()
        }

        fn calls(&self) -> Vec<ModelInvocation> {
            self.calls.lock().unwrap().clone()
        }
    }

    #[async_trait]
    impl CognitionBackend for FakeBackend {
        async fn invoke(
            &self,
            _model: &FoundationModel,
            request: ModelInvocation,
        ) -> Result<ModelResponse, BackendError> {
            self.calls.lock().unwrap().push(request);
            self.replies
                .lock()
                .unwrap()
                .pop_front()
                .expect("fake backend ran out of replies")
        }
    }

    struct ConcurrentPrimary;

    #[async_trait]
    impl CognitionBackend for ConcurrentPrimary {
        async fn invoke(
            &self,
            _model: &FoundationModel,
            request: ModelInvocation,
        ) -> Result<ModelResponse, BackendError> {
            if request.request_id == "local-turn" {
                return answer("Your first meeting is at nine.", 9_000);
            }
            if request.phase == InvocationPhase::PrimarySynthesis {
                answer("The incident fix is ready for verification.", 9_000)
            } else {
                answer("The incident needs deeper investigation.", 5_000)
            }
        }
    }

    struct BlockingDeepCapability {
        entered: Arc<Notify>,
        release: Arc<Notify>,
    }

    #[async_trait]
    impl CognitionBackend for BlockingDeepCapability {
        async fn invoke(
            &self,
            _model: &FoundationModel,
            _request: ModelInvocation,
        ) -> Result<ModelResponse, BackendError> {
            self.entered.notify_one();
            self.release.notified().await;
            answer("Use the verified retry-path patch.", 9_000)
        }
    }

    fn answer(text: &str, confidence: u16) -> Result<ModelResponse, BackendError> {
        Ok(ModelResponse {
            text: text.into(),
            confidence_basis_points: Some(confidence),
            tool_calls: Vec::new(),
            usage: ModelUsage::default(),
        })
    }

    fn request() -> CognitionRequest {
        CognitionRequest {
            request_id: "turn-1".into(),
            task: CognitiveTask::Conversation,
            owner_goal: "Answer Connor".into(),
            system_identity: "You are E.E.V.E.E.".into(),
            context: Vec::new(),
            tools: Vec::new(),
            signals: ReasoningSignals::default(),
        }
    }

    #[tokio::test]
    async fn ordinary_work_stays_on_the_local_primary() {
        let primary = FakeBackend::new(vec![answer("Done.", 9_000)]);
        let expert = FakeBackend::new(vec![answer("unused", 9_000)]);
        let intelligence =
            UnifiedEeveeIntelligence::new(IntelligenceConfig::default(), primary, Some(expert))
                .unwrap();

        let response = intelligence.generate(request()).await.unwrap();
        assert_eq!(response.text, "Done.");
        assert!(!response.expert.invoked);
        assert_eq!(intelligence.primary.call_count(), 1);
        assert_eq!(intelligence.expert.as_ref().unwrap().call_count(), 0);
    }

    #[tokio::test]
    async fn moderate_work_does_not_unnecessarily_invoke_deep_capability() {
        let primary = FakeBackend::new(vec![answer("I can handle that.", 8_000)]);
        let expert = FakeBackend::new(vec![answer("unused", 9_000)]);
        let intelligence =
            UnifiedEeveeIntelligence::new(IntelligenceConfig::default(), primary, Some(expert))
                .unwrap();
        let mut request = request();
        request.task = CognitiveTask::Planning;
        request.signals.complexity = Some(Complexity::Moderate);
        request.signals.consequence = Some(Consequence::Normal);
        let response = intelligence.generate(request).await.unwrap();
        assert_eq!(response.text, "I can handle that.");
        assert!(!response.expert.invoked);
        assert_eq!(intelligence.expert.as_ref().unwrap().call_count(), 0);
    }

    #[tokio::test]
    async fn expert_advises_but_the_primary_still_speaks() {
        let primary = FakeBackend::new(vec![
            answer("Initial local view", 5_000),
            answer("Eevee's final answer", 9_000),
        ]);
        let expert = FakeBackend::new(vec![answer("Hidden architecture advice", 9_500)]);
        let intelligence =
            UnifiedEeveeIntelligence::new(IntelligenceConfig::default(), primary, Some(expert))
                .unwrap();

        let mut request = request();
        request.signals.failed_attempts = 2;
        let response = intelligence.generate(request).await.unwrap();
        assert_eq!(response.text, "Eevee's final answer");
        assert!(response.expert.invoked);
        assert_eq!(intelligence.primary.call_count(), 2);
        assert_eq!(intelligence.expert.as_ref().unwrap().call_count(), 1);
        let primary_calls = intelligence.primary.calls();
        assert_eq!(primary_calls[1].phase, InvocationPhase::PrimarySynthesis);
        assert_eq!(
            primary_calls[1].internal_expert_advice.as_deref(),
            Some("Hidden architecture advice")
        );
    }

    #[tokio::test]
    async fn low_primary_confidence_can_trigger_escalation_after_the_first_pass() {
        let primary = FakeBackend::new(vec![answer("uncertain", 2_000), answer("final", 9_000)]);
        let expert = FakeBackend::new(vec![answer("advice", 9_000)]);
        let mut config = IntelligenceConfig::default();
        config.escalation.score_threshold = 3;
        let intelligence = UnifiedEeveeIntelligence::new(config, primary, Some(expert)).unwrap();

        let response = intelligence.generate(request()).await.unwrap();
        assert!(response.expert.invoked);
        assert_eq!(response.text, "final");
    }

    #[tokio::test]
    async fn a_long_deep_capability_turn_does_not_block_local_conversation() {
        let entered = Arc::new(Notify::new());
        let release = Arc::new(Notify::new());
        let intelligence = Arc::new(
            UnifiedEeveeIntelligence::new(
                IntelligenceConfig::default(),
                ConcurrentPrimary,
                Some(BlockingDeepCapability {
                    entered: Arc::clone(&entered),
                    release: Arc::clone(&release),
                }),
            )
            .unwrap(),
        );
        let mut difficult = request();
        difficult.request_id = "incident-turn".into();
        difficult.signals.failed_attempts = 2;
        let running = {
            let intelligence = Arc::clone(&intelligence);
            tokio::spawn(async move { intelligence.generate(difficult).await })
        };
        entered.notified().await;

        let mut local = request();
        local.request_id = "local-turn".into();
        let response = tokio::time::timeout(
            std::time::Duration::from_millis(100),
            intelligence.generate(local),
        )
        .await
        .expect("local conversation stayed responsive")
        .unwrap();
        assert_eq!(response.text, "Your first meeting is at nine.");
        assert!(!response.expert.invoked);

        release.notify_one();
        assert_eq!(
            running.await.unwrap().unwrap().text,
            "The incident fix is ready for verification."
        );
    }

    #[tokio::test]
    async fn expert_failure_degrades_to_the_valid_primary_answer() {
        let primary = FakeBackend::new(vec![answer("Local answer", 5_000)]);
        let expert = FakeBackend::new(vec![Err(BackendError::Unavailable("offline".into()))]);
        let intelligence =
            UnifiedEeveeIntelligence::new(IntelligenceConfig::default(), primary, Some(expert))
                .unwrap();

        let mut request = request();
        request.signals.failed_attempts = 2;
        let response = intelligence.generate(request).await.unwrap();
        assert_eq!(response.text, "Local answer");
        assert!(response.expert.invoked);
        assert!(
            response
                .expert
                .failure
                .as_deref()
                .unwrap()
                .contains("offline")
        );
    }

    #[tokio::test]
    async fn secrets_and_local_only_context_never_reach_the_remote_expert() {
        let primary = FakeBackend::new(vec![answer("initial", 5_000), answer("final", 9_000)]);
        let expert = FakeBackend::new(vec![answer("advice", 9_000)]);
        let intelligence =
            UnifiedEeveeIntelligence::new(IntelligenceConfig::default(), primary, Some(expert))
                .unwrap();
        let mut request = request();
        request.signals.failed_attempts = 2;
        request.context = vec![
            ContextItem {
                kind: ContextKind::RepositoryEvidence,
                sensitivity: ContextSensitivity::OwnerPrivate,
                provenance: "repo:test".into(),
                content: "safe evidence".into(),
                priority: 10,
                allow_internal_expert: true,
            },
            ContextItem {
                kind: ContextKind::Memory,
                sensitivity: ContextSensitivity::Secret,
                provenance: "keychain".into(),
                content: "never send this".into(),
                priority: 255,
                allow_internal_expert: true,
            },
            ContextItem {
                kind: ContextKind::CurrentScreen,
                sensitivity: ContextSensitivity::LocalOnly,
                provenance: "screen".into(),
                content: "local pixels".into(),
                priority: 255,
                allow_internal_expert: true,
            },
        ];

        intelligence.generate(request).await.unwrap();
        let calls = intelligence.expert.as_ref().unwrap().calls();
        assert_eq!(calls[0].context.len(), 1);
        assert_eq!(calls[0].context[0].content, "safe evidence");
    }

    #[test]
    fn primary_identity_is_not_a_model_loader_setting() {
        let config = IntelligenceConfig::default();
        assert_eq!(config.primary.logical_name, DEFAULT_PRIMARY_MODEL);
        assert_eq!(config.primary.role, ModelRole::PrimaryLocal);
        assert_eq!(config.primary.location, ModelLocation::Local);
        assert!(config.validate().is_ok());
    }

    #[test]
    fn default_configuration_uses_the_verified_provider_model_ids() {
        let config = IntelligenceConfig::default();
        assert_eq!(
            config.primary.provider_model,
            "LiquidAI/LFM2.5-1.2B-Instruct-MLX-4bit"
        );
        assert_eq!(
            config
                .expert
                .as_ref()
                .map(|model| model.provider_model.as_str()),
            Some("gpt-5.6-sol")
        );
    }

    #[test]
    fn active_architecture_requires_no_qwen_max_backend() {
        let config = IntelligenceConfig::default();
        let deep = config.expert.as_ref().unwrap();
        assert_eq!(deep.logical_name, "GPT-5.6 Sol");
        assert_eq!(deep.provider_model, "gpt-5.6-sol");
        for value in [
            DEFAULT_DEEP_CAPABILITY_MODEL,
            DEFAULT_DEEP_CAPABILITY_PROVIDER_MODEL,
            DEFAULT_EXPERT_MODEL,
            DEFAULT_EXPERT_PROVIDER_MODEL,
        ] {
            let lowered = value.to_ascii_lowercase();
            assert!(!lowered.contains("qwen3.8"));
            assert!(!lowered.contains("qwen max"));
        }
    }

    #[test]
    fn escalation_requires_evidence_not_a_task_name() {
        let ordinary = EscalationPolicy::default().decide(&ReasoningSignals {
            complexity: Some(Complexity::Moderate),
            consequence: Some(Consequence::Normal),
            ..ReasoningSignals::default()
        });
        assert!(!ordinary.escalate);

        let difficult = EscalationPolicy::default().decide(&ReasoningSignals {
            failed_attempts: 2,
            contradictory_evidence: 1,
            ..ReasoningSignals::default()
        });
        assert!(difficult.escalate);
    }
}
