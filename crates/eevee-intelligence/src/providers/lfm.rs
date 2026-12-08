use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use url::Url;

use crate::DEFAULT_PRIMARY_PROVIDER_MODEL;
use crate::conversation::{
    ConversationError, ConversationTurn, ConversationalProvider, ConversationalProviderStatus,
    IntentDraft, PresenceResponse, RoutingHint,
};

pub const DEFAULT_LFM_ENDPOINT: &str = "http://127.0.0.1:8178/";

pub const PRESENCE_SYSTEM_PROMPT: &str = include_str!("presence_system_prompt.txt");

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LfmHealthIdentity {
    pub status: String,
    #[serde(alias = "foundation_model")]
    pub model: String,
    #[serde(alias = "adapter_weights_sha256")]
    pub weights_sha256: String,
    #[serde(default)]
    pub adapter: Option<String>,
    #[serde(default)]
    pub foundation_revision: Option<String>,
}

#[derive(Clone, Debug)]
pub struct LfmProviderConfig {
    pub endpoint: Url,
    pub expected_model: String,
    pub expected_foundation_revision: Option<String>,
    pub expected_weights_sha256: String,
    pub timeout: Duration,
}

impl LfmProviderConfig {
    pub fn local(
        endpoint: &str,
        expected_weights_sha256: impl Into<String>,
    ) -> Result<Self, ConversationError> {
        Self::local_for_model(
            endpoint,
            DEFAULT_PRIMARY_PROVIDER_MODEL,
            expected_weights_sha256,
        )
    }

    pub fn local_for_model(
        endpoint: &str,
        expected_model: impl Into<String>,
        expected_weights_sha256: impl Into<String>,
    ) -> Result<Self, ConversationError> {
        Self::local_for_identity(endpoint, expected_model, None, expected_weights_sha256)
    }

    pub fn local_for_identity(
        endpoint: &str,
        expected_model: impl Into<String>,
        expected_foundation_revision: Option<String>,
        expected_weights_sha256: impl Into<String>,
    ) -> Result<Self, ConversationError> {
        let endpoint = Url::parse(endpoint)
            .map_err(|error| ConversationError::Unavailable(error.to_string()))?;
        validate_loopback_endpoint(&endpoint)?;
        let expected_model = expected_model.into();
        if !valid_provider_model_id(&expected_model) {
            return Err(ConversationError::Unavailable(
                "LFM startup requires a safe provider/repository model id".into(),
            ));
        }
        if expected_foundation_revision
            .as_deref()
            .is_some_and(|revision| !valid_foundation_revision(revision))
        {
            return Err(ConversationError::Unavailable(
                "LFM startup requires a full immutable foundation revision".into(),
            ));
        }
        let expected_weights_sha256 = expected_weights_sha256.into();
        if !valid_sha256(&expected_weights_sha256) {
            return Err(ConversationError::Unavailable(
                "LFM startup requires an immutable 64-character weights digest".into(),
            ));
        }
        Ok(Self {
            endpoint,
            expected_model,
            expected_foundation_revision,
            expected_weights_sha256,
            timeout: Duration::from_secs(30),
        })
    }
}

fn valid_foundation_revision(value: &str) -> bool {
    value.len() == 40 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn valid_provider_model_id(value: &str) -> bool {
    let Some((provider, repository)) = value.split_once('/') else {
        return false;
    };
    !provider.is_empty()
        && !repository.is_empty()
        && value.len() <= 256
        && !repository.contains('/')
        && provider
            .bytes()
            .chain(repository.bytes())
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

#[async_trait]
pub trait LfmTransport: Send + Sync {
    async fn health(&self) -> Result<LfmHealthIdentity, String>;
    async fn complete(&self, request: Value) -> Result<Value, String>;
    async fn cancel(&self, session_id: &str) -> Result<(), String>;
}

pub struct HttpLfmTransport {
    endpoint: Url,
    client: Client,
}

impl HttpLfmTransport {
    pub fn new(config: &LfmProviderConfig) -> Result<Self, ConversationError> {
        validate_loopback_endpoint(&config.endpoint)?;
        let client = Client::builder()
            .no_proxy()
            .connect_timeout(Duration::from_millis(500))
            .timeout(config.timeout)
            .build()
            .map_err(|error| ConversationError::Unavailable(error.to_string()))?;
        Ok(Self {
            endpoint: config.endpoint.clone(),
            client,
        })
    }

    fn url(&self, path: &str) -> Result<Url, String> {
        self.endpoint.join(path).map_err(|error| error.to_string())
    }
}

#[async_trait]
impl LfmTransport for HttpLfmTransport {
    async fn health(&self) -> Result<LfmHealthIdentity, String> {
        self.client
            .get(self.url("health")?)
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(|error| error.to_string())?
            .json()
            .await
            .map_err(|error| error.to_string())
    }

    async fn complete(&self, request: Value) -> Result<Value, String> {
        let response = self
            .client
            .post(self.url("v1/chat/completions")?)
            .json(&request)
            .send()
            .await
            .map_err(|error| error.to_string())?;
        let status = response.status();
        let body = response.text().await.map_err(|error| error.to_string())?;
        if !status.is_success() {
            let detail = body.chars().take(1_000).collect::<String>();
            return Err(format!("HTTP {status}: {detail}"));
        }
        serde_json::from_str(&body).map_err(|error| error.to_string())
    }

    async fn cancel(&self, session_id: &str) -> Result<(), String> {
        self.client
            .post(self.url("v1/cancel")?)
            .json(&json!({"session_id": session_id}))
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(|error| error.to_string())?;
        Ok(())
    }
}

pub struct LfmConversationalProvider<T> {
    config: LfmProviderConfig,
    transport: T,
    identity: LfmHealthIdentity,
    session_epochs: Arc<Mutex<BTreeMap<String, u64>>>,
}

impl LfmConversationalProvider<HttpLfmTransport> {
    pub async fn connect(config: LfmProviderConfig) -> Result<Self, ConversationError> {
        let transport = HttpLfmTransport::new(&config)?;
        Self::connect_with_transport(config, transport).await
    }
}

impl<T: LfmTransport> LfmConversationalProvider<T> {
    pub async fn connect_with_transport(
        config: LfmProviderConfig,
        transport: T,
    ) -> Result<Self, ConversationError> {
        validate_loopback_endpoint(&config.endpoint)?;
        let identity = transport
            .health()
            .await
            .map_err(ConversationError::Unavailable)?;
        if identity.status != "ok"
            || identity.model != config.expected_model
            || identity.foundation_revision != config.expected_foundation_revision
            || identity.weights_sha256 != config.expected_weights_sha256
        {
            return Err(ConversationError::Unavailable(
                "LFM process identity does not match the configured model and immutable weights"
                    .into(),
            ));
        }
        Ok(Self {
            config,
            transport,
            identity,
            session_epochs: Arc::new(Mutex::new(BTreeMap::new())),
        })
    }

    fn epoch(&self, session_id: &str) -> u64 {
        *self
            .session_epochs
            .lock()
            .expect("LFM session epoch lock")
            .entry(session_id.into())
            .or_default()
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PresenceDraft {
    speak: String,
    display: String,
    intent: Option<IntentDraft>,
    routing_hint: RoutingHint,
    confidence_basis_points: u16,
}

#[async_trait]
impl<T: LfmTransport> ConversationalProvider for LfmConversationalProvider<T> {
    fn status(&self) -> ConversationalProviderStatus {
        ConversationalProviderStatus::Ready {
            model: self.identity.model.clone(),
            weights_sha256: self.identity.weights_sha256.clone(),
        }
    }

    async fn respond(&self, turn: ConversationTurn) -> Result<PresenceResponse, ConversationError> {
        turn.validate()?;
        let epoch = self.epoch(&turn.session_id);
        let request = json!({
            "model": self.config.expected_model,
            "temperature": 0.4,
            "response_format": {"type": "json_object"},
            "metadata": {"session_id": turn.session_id, "turn_id": turn.turn_id, "channel": turn.channel},
            "messages": [
                {"role": "system", "content": PRESENCE_SYSTEM_PROMPT.trim()},
                {"role": "user", "content": serde_json::to_string(&turn).map_err(|error| ConversationError::Request(error.to_string()))?}
            ]
        });
        let response = self
            .transport
            .complete(request)
            .await
            .map_err(ConversationError::Request)?;
        if self.epoch(&turn.session_id) != epoch {
            return Err(ConversationError::Interrupted);
        }
        let content = response
            .pointer("/choices/0/message/content")
            .and_then(Value::as_str)
            .ok_or_else(|| {
                ConversationError::InvalidResponse(
                    "LFM response omitted choices[0].message.content".into(),
                )
            })?;
        let draft: PresenceDraft = serde_json::from_str(content)
            .map_err(|error| ConversationError::InvalidResponse(error.to_string()))?;
        let response = PresenceResponse {
            session_id: turn.session_id,
            turn_id: turn.turn_id,
            speak: draft.speak,
            display: draft.display,
            intent: draft.intent,
            routing_hint: draft.routing_hint,
            confidence_basis_points: draft.confidence_basis_points,
        };
        response.validate()?;
        Ok(response)
    }

    async fn interrupt(&self, session_id: &str) -> Result<(), ConversationError> {
        if session_id.is_empty() {
            return Err(ConversationError::InvalidTurn(
                "session id cannot be empty".into(),
            ));
        }
        {
            let mut epochs = self.session_epochs.lock().expect("LFM session epoch lock");
            let epoch = epochs.entry(session_id.into()).or_default();
            *epoch = epoch.saturating_add(1);
        }
        self.transport
            .cancel(session_id)
            .await
            .map_err(ConversationError::Request)
    }
}

fn validate_loopback_endpoint(endpoint: &Url) -> Result<(), ConversationError> {
    if endpoint.scheme() != "http"
        || endpoint.host_str() != Some("127.0.0.1")
        || endpoint.port().is_none()
        || endpoint.username() != ""
        || endpoint.password().is_some()
        || endpoint.query().is_some()
        || endpoint.fragment().is_some()
    {
        return Err(ConversationError::Unavailable(
            "LFM endpoint must be an explicit 127.0.0.1 HTTP port".into(),
        ));
    }
    Ok(())
}

fn valid_sha256(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    struct FakeTransport {
        identity: LfmHealthIdentity,
        replies: Mutex<VecDeque<Value>>,
        cancelled: Mutex<Vec<String>>,
    }

    #[async_trait]
    impl LfmTransport for FakeTransport {
        async fn health(&self) -> Result<LfmHealthIdentity, String> {
            Ok(self.identity.clone())
        }

        async fn complete(&self, _request: Value) -> Result<Value, String> {
            self.replies
                .lock()
                .unwrap()
                .pop_front()
                .ok_or_else(|| "no fake response".into())
        }

        async fn cancel(&self, session_id: &str) -> Result<(), String> {
            self.cancelled.lock().unwrap().push(session_id.into());
            Ok(())
        }
    }

    fn config() -> LfmProviderConfig {
        LfmProviderConfig::local(DEFAULT_LFM_ENDPOINT, "a".repeat(64)).unwrap()
    }

    fn transport(content: Value) -> FakeTransport {
        FakeTransport {
            identity: LfmHealthIdentity {
                status: "ok".into(),
                model: DEFAULT_PRIMARY_PROVIDER_MODEL.into(),
                weights_sha256: "a".repeat(64),
                adapter: None,
                foundation_revision: None,
            },
            replies: Mutex::new(VecDeque::from([json!({
                "choices": [{"message": {"content": content.to_string()}}]
            })])),
            cancelled: Mutex::new(Vec::new()),
        }
    }

    fn turn(channel: crate::conversation::ConversationChannel) -> ConversationTurn {
        ConversationTurn {
            session_id: "session-1".into(),
            turn_id: "turn-1".into(),
            channel,
            utterance: "Open the architecture view".into(),
            context: Vec::new(),
            available_capability_ids: vec!["architecture.show".into()],
        }
    }

    #[tokio::test]
    async fn exact_model_identity_is_required_before_presence_is_ready() {
        let mut bad = transport(json!({}));
        bad.identity.model = "some-other-model".into();
        let result = LfmConversationalProvider::connect_with_transport(config(), bad).await;
        assert!(matches!(result, Err(ConversationError::Unavailable(_))));
    }

    #[tokio::test]
    async fn promoted_foundation_identity_is_selected_from_the_active_adapter() {
        let model = crate::PREFERRED_PRIMARY_PROVIDER_MODEL;
        let revision = "04efa23776ce61ec34ec95ec34c859854c89542b";
        let config = LfmProviderConfig::local_for_identity(
            DEFAULT_LFM_ENDPOINT,
            model,
            Some(revision.into()),
            "a".repeat(64),
        )
        .unwrap();
        let mut candidate = transport(json!({}));
        candidate.identity.model = model.into();
        candidate.identity.foundation_revision = Some(revision.into());
        let provider = LfmConversationalProvider::connect_with_transport(config, candidate)
            .await
            .unwrap();
        assert_eq!(
            provider.status(),
            ConversationalProviderStatus::Ready {
                model: model.into(),
                weights_sha256: "a".repeat(64),
            }
        );
    }

    #[tokio::test]
    async fn text_and_voice_keep_the_same_session_contract() {
        for channel in [
            crate::conversation::ConversationChannel::Text,
            crate::conversation::ConversationChannel::Voice,
        ] {
            let provider = LfmConversationalProvider::connect_with_transport(
                config(),
                transport(json!({
                    "speak": "I've opened it.",
                    "display": "Architecture",
                    "intent": {"name": "architecture.show", "object_reference": null, "confidence_basis_points": 9400},
                    "routing_hint": "resolve_capability",
                    "confidence_basis_points": 9300
                })),
            )
            .await
            .unwrap();
            let response = provider.respond(turn(channel)).await.unwrap();
            assert_eq!(response.session_id, "session-1");
            assert_eq!(response.intent.unwrap().name, "architecture.show");
        }
    }

    #[tokio::test]
    async fn interruption_advances_the_session_epoch_and_calls_transport() {
        let provider = LfmConversationalProvider::connect_with_transport(
            config(),
            transport(json!({
                "speak": "Ready.", "display": "", "intent": null,
                "routing_hint": "stay_local", "confidence_basis_points": 9000
            })),
        )
        .await
        .unwrap();
        let before = provider.epoch("session-1");
        provider.interrupt("session-1").await.unwrap();
        assert_eq!(provider.epoch("session-1"), before + 1);
        assert_eq!(
            provider.transport.cancelled.lock().unwrap().as_slice(),
            ["session-1"]
        );
    }

    #[test]
    fn non_loopback_and_missing_digest_fail_closed() {
        assert!(LfmProviderConfig::local("https://example.com/", "a".repeat(64)).is_err());
        assert!(LfmProviderConfig::local(DEFAULT_LFM_ENDPOINT, "missing").is_err());
        assert!(
            LfmProviderConfig::local_for_model(
                DEFAULT_LFM_ENDPOINT,
                "/tmp/local-model",
                "a".repeat(64)
            )
            .is_err()
        );
        assert!(
            LfmProviderConfig::local_for_identity(
                DEFAULT_LFM_ENDPOINT,
                crate::PREFERRED_PRIMARY_PROVIDER_MODEL,
                Some("main".into()),
                "a".repeat(64)
            )
            .is_err()
        );
    }
}
