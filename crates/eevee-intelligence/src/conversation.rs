use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use thiserror::Error;

use crate::ContextItem;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ConversationChannel {
    Text,
    Voice,
    IMessage,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ConversationTurn {
    pub session_id: String,
    pub turn_id: String,
    pub channel: ConversationChannel,
    pub utterance: String,
    #[serde(default)]
    pub context: Vec<ContextItem>,
    #[serde(default)]
    pub available_capability_ids: Vec<String>,
}

impl ConversationTurn {
    pub fn validate(&self) -> Result<(), ConversationError> {
        validate_id("session id", &self.session_id)?;
        validate_id("turn id", &self.turn_id)?;
        if self.utterance.trim().is_empty() || self.utterance.len() > 32_768 {
            return Err(ConversationError::InvalidTurn(
                "utterance must be 1-32768 characters".into(),
            ));
        }
        if self.context.len() > 256 || self.available_capability_ids.len() > 256 {
            return Err(ConversationError::InvalidTurn(
                "conversation context and capability exposure are bounded to 256 items".into(),
            ));
        }
        for capability_id in &self.available_capability_ids {
            validate_id("capability id", capability_id)?;
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct IntentDraft {
    pub name: String,
    #[serde(default)]
    pub object_reference: Option<String>,
    #[serde(default)]
    pub inputs: BTreeMap<String, Value>,
    pub confidence_basis_points: u16,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RoutingHint {
    StayLocal,
    ResolveCapability,
    NeedClarification,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PresenceResponse {
    pub session_id: String,
    pub turn_id: String,
    pub speak: String,
    pub display: String,
    #[serde(default)]
    pub intent: Option<IntentDraft>,
    pub routing_hint: RoutingHint,
    pub confidence_basis_points: u16,
}

impl PresenceResponse {
    pub fn validate(&self) -> Result<(), ConversationError> {
        validate_id("session id", &self.session_id)?;
        validate_id("turn id", &self.turn_id)?;
        if self.speak.trim().is_empty() && self.display.trim().is_empty() {
            return Err(ConversationError::InvalidResponse(
                "presence response must speak or display something".into(),
            ));
        }
        if self.speak.len() > 16_384 || self.display.len() > 65_536 {
            return Err(ConversationError::InvalidResponse(
                "presence output exceeds its bounded contract".into(),
            ));
        }
        if self.confidence_basis_points > 10_000 {
            return Err(ConversationError::InvalidResponse(
                "presence confidence cannot exceed 10000 basis points".into(),
            ));
        }
        if let Some(intent) = &self.intent {
            validate_id("intent", &intent.name)?;
            if intent.confidence_basis_points > 10_000 {
                return Err(ConversationError::InvalidResponse(
                    "intent confidence cannot exceed 10000 basis points".into(),
                ));
            }
            if intent.inputs.len() > 64
                || intent
                    .inputs
                    .keys()
                    .any(|key| validate_id("intent input", key).is_err())
            {
                return Err(ConversationError::InvalidResponse(
                    "intent inputs must contain at most 64 typed identifier keys".into(),
                ));
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum ConversationalProviderStatus {
    Ready {
        model: String,
        weights_sha256: String,
    },
    Unavailable {
        reason: String,
    },
}

#[derive(Debug, Error)]
pub enum ConversationError {
    #[error("invalid conversation turn: {0}")]
    InvalidTurn(String),
    #[error("invalid presence response: {0}")]
    InvalidResponse(String),
    #[error("conversational provider unavailable: {0}")]
    Unavailable(String),
    #[error("conversation interrupted")]
    Interrupted,
    #[error("conversational provider request failed: {0}")]
    Request(String),
}

#[async_trait]
pub trait ConversationalProvider: Send + Sync {
    fn status(&self) -> ConversationalProviderStatus;

    async fn respond(&self, turn: ConversationTurn) -> Result<PresenceResponse, ConversationError>;

    async fn interrupt(&self, session_id: &str) -> Result<(), ConversationError>;

    async fn close(&self, session_id: &str) -> Result<(), ConversationError> {
        self.interrupt(session_id).await
    }
}

fn validate_id(label: &str, value: &str) -> Result<(), ConversationError> {
    if value.is_empty()
        || value.len() > 160
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_' | b':'))
    {
        return Err(ConversationError::InvalidTurn(format!(
            "{label} must be a 1-160 character identifier"
        )));
    }
    Ok(())
}
