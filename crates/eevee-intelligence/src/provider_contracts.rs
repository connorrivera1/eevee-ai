use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderDataSensitivity {
    Public,
    Internal,
    Private,
    SecretReference,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ProviderTaskRequest {
    pub execution_id: String,
    pub objective: String,
    pub workspace_id: Option<String>,
    pub capability_id: String,
    pub bounded_context: Vec<ProviderContextItem>,
    pub input: Value,
    pub deadline_unix_ms: Option<u64>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ProviderContextItem {
    pub source_reference: String,
    pub summary: String,
    pub sensitivity: ProviderDataSensitivity,
}

impl ProviderTaskRequest {
    pub fn validate(&self) -> Result<(), ProviderError> {
        validate_id("execution id", &self.execution_id)?;
        validate_id("capability id", &self.capability_id)?;
        if self.objective.trim().is_empty() || self.objective.len() > 16_000 {
            return Err(ProviderError::InvalidRequest(
                "objective is empty or too large".into(),
            ));
        }
        if self.bounded_context.len() > 128 {
            return Err(ProviderError::InvalidRequest(
                "provider context exceeds 128 items".into(),
            ));
        }
        for item in &self.bounded_context {
            if item.source_reference.trim().is_empty() || item.summary.len() > 16_000 {
                return Err(ProviderError::InvalidRequest(
                    "invalid provider context item".into(),
                ));
            }
            if item.summary.to_ascii_lowercase().contains("password=")
                || item.summary.to_ascii_lowercase().contains("api_key=")
            {
                return Err(ProviderError::InvalidRequest(
                    "raw credentials are forbidden in provider context".into(),
                ));
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ProviderTaskResult {
    pub execution_id: String,
    pub status: ProviderTaskStatus,
    pub output: Value,
    pub artifact_references: Vec<String>,
    pub evidence_references: Vec<String>,
    pub cost_micros: Option<u64>,
    pub completed_at_unix_ms: u64,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderTaskStatus {
    Completed,
    Partial,
    Blocked,
    Failed,
    Cancelled,
}

#[derive(Debug, Error)]
pub enum ProviderError {
    #[error("invalid provider request: {0}")]
    InvalidRequest(String),
    #[error("provider unavailable: {0}")]
    Unavailable(String),
    #[error("provider task failed: {0}")]
    Failed(String),
    #[error("provider task cancelled")]
    Cancelled,
}

#[async_trait]
pub trait ResearchWorkerProvider: Send + Sync {
    async fn research(
        &self,
        request: ProviderTaskRequest,
    ) -> Result<ProviderTaskResult, ProviderError>;
    async fn cancel_research(&self, execution_id: &str) -> Result<(), ProviderError>;
}

#[async_trait]
pub trait CodingWorkerProvider: Send + Sync {
    async fn code(&self, request: ProviderTaskRequest)
    -> Result<ProviderTaskResult, ProviderError>;
    async fn cancel_code(&self, execution_id: &str) -> Result<(), ProviderError>;
}

#[async_trait]
pub trait ReasoningWorkerProvider: Send + Sync {
    async fn reason(
        &self,
        request: ProviderTaskRequest,
    ) -> Result<ProviderTaskResult, ProviderError>;
    async fn cancel_reasoning(&self, execution_id: &str) -> Result<(), ProviderError>;
}

#[async_trait]
pub trait ComputerUseWorkerProvider: Send + Sync {
    async fn operate(
        &self,
        request: ProviderTaskRequest,
    ) -> Result<ProviderTaskResult, ProviderError>;
    async fn cancel_operation(&self, execution_id: &str) -> Result<(), ProviderError>;
}

#[async_trait]
pub trait VisionProvider: Send + Sync {
    async fn observe(
        &self,
        request: ProviderTaskRequest,
    ) -> Result<ProviderTaskResult, ProviderError>;
}

#[async_trait]
pub trait SttProvider: Send + Sync {
    async fn transcribe(
        &self,
        request: ProviderTaskRequest,
    ) -> Result<ProviderTaskResult, ProviderError>;
}

#[async_trait]
pub trait TtsProvider: Send + Sync {
    async fn synthesize(
        &self,
        request: ProviderTaskRequest,
    ) -> Result<ProviderTaskResult, ProviderError>;
    async fn interrupt_speech(&self, execution_id: &str) -> Result<(), ProviderError>;
}

#[async_trait]
pub trait EmbeddingProvider: Send + Sync {
    async fn embed(
        &self,
        request: ProviderTaskRequest,
    ) -> Result<ProviderTaskResult, ProviderError>;
}

#[async_trait]
pub trait ImageGenerationProvider: Send + Sync {
    async fn generate_image(
        &self,
        request: ProviderTaskRequest,
    ) -> Result<ProviderTaskResult, ProviderError>;
}

#[async_trait]
pub trait VideoGenerationProvider: Send + Sync {
    async fn generate_video(
        &self,
        request: ProviderTaskRequest,
    ) -> Result<ProviderTaskResult, ProviderError>;
}

fn validate_id(label: &str, value: &str) -> Result<(), ProviderError> {
    if value.is_empty()
        || value.len() > 160
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_' | b':'))
    {
        return Err(ProviderError::InvalidRequest(format!(
            "{label} must be a 1-160 character identifier"
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_boundary_is_bounded_and_rejects_raw_credentials() {
        let request = ProviderTaskRequest {
            execution_id: "execution-1".into(),
            objective: "Inspect the issue".into(),
            workspace_id: Some("Meridian".into()),
            capability_id: "meridian.inspect".into(),
            bounded_context: vec![ProviderContextItem {
                source_reference: "secret-reference:keychain:item".into(),
                summary: "api_key=do-not-send".into(),
                sensitivity: ProviderDataSensitivity::SecretReference,
            }],
            input: serde_json::json!({}),
            deadline_unix_ms: None,
        };
        assert!(request.validate().is_err());
    }
}
