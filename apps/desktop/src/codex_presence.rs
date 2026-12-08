//! GPT-5.6 Luna conversational provider reached through the owner's authenticated
//! Codex CLI. Core owns identity, context, permissions, capability execution,
//! and verification; Luna returns only a bounded conversational draft.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Mutex;
use std::time::Duration;

use async_trait::async_trait;
use eevee_agents::CodexAgentRuntime;
use eevee_intelligence::conversation::{
    ConversationError, ConversationTurn, ConversationalProvider, ConversationalProviderStatus,
    IntentDraft, PresenceResponse, RoutingHint,
};
use eevee_intelligence::providers::lfm::PRESENCE_SYSTEM_PROMPT;
use serde::Deserialize;
use serde_json::json;

const CONVERSATION_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PresenceDraft {
    speak: String,
    display: String,
    intent: Option<CodexIntentDraft>,
    routing_hint: RoutingHint,
    confidence_basis_points: u16,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CodexIntentDraft {
    name: String,
    object_reference: Option<String>,
    /// Strict OpenAI schemas cannot admit arbitrary object properties. Luna
    /// therefore returns the typed input object as a JSON string; this adapter
    /// parses it before Core sees the provider-neutral IntentDraft.
    inputs_json: String,
    confidence_basis_points: u16,
}

#[derive(Debug)]
pub(crate) struct CodexLunaPresence {
    executable: Option<PathBuf>,
    active_process_groups: Mutex<BTreeMap<String, u32>>,
    session_epochs: Mutex<BTreeMap<String, u64>>,
}

impl CodexLunaPresence {
    pub(crate) fn discover() -> Self {
        Self {
            executable: CodexAgentRuntime::discover(),
            active_process_groups: Mutex::new(BTreeMap::new()),
            session_epochs: Mutex::new(BTreeMap::new()),
        }
    }

    #[cfg(test)]
    fn with_executable(executable: impl Into<PathBuf>) -> Self {
        Self {
            executable: Some(executable.into()),
            active_process_groups: Mutex::new(BTreeMap::new()),
            session_epochs: Mutex::new(BTreeMap::new()),
        }
    }

    fn epoch(&self, session_id: &str) -> u64 {
        *self
            .session_epochs
            .lock()
            .expect("Codex Presence session epoch lock")
            .entry(session_id.into())
            .or_default()
    }

    fn response_schema() -> serde_json::Value {
        json!({
            "$schema": "https://json-schema.org/draft/2020-12/schema",
            "type": "object",
            "additionalProperties": false,
            "properties": {
                "speak": {"type": "string"},
                "display": {"type": "string"},
                "intent": {
                    "anyOf": [
                        {"type": "null"},
                        {
                            "type": "object",
                            "additionalProperties": false,
                            "properties": {
                                "name": {"type": "string"},
                                "object_reference": {"type": ["string", "null"]},
                                "inputs_json": {"type": "string"},
                                "confidence_basis_points": {
                                    "type": "integer", "minimum": 0, "maximum": 10000
                                }
                            },
                            "required": [
                                "name", "object_reference", "inputs_json", "confidence_basis_points"
                            ]
                        }
                    ]
                },
                "routing_hint": {
                    "type": "string",
                    "enum": ["stay_local", "resolve_capability", "need_clarification"]
                },
                "confidence_basis_points": {
                    "type": "integer", "minimum": 0, "maximum": 10000
                }
            },
            "required": [
                "speak", "display", "intent", "routing_hint", "confidence_basis_points"
            ]
        })
    }

    fn prompt(turn: &ConversationTurn) -> Result<String, ConversationError> {
        let turn = serde_json::to_string(turn)
            .map_err(|error| ConversationError::Request(error.to_string()))?;
        let instructions = PRESENCE_SYSTEM_PROMPT.trim().replace(
            "intent is null or {name, object_reference, inputs, confidence_basis_points}.",
            "intent is null or {name, object_reference, inputs_json, confidence_basis_points}. inputs_json must be a JSON-object string containing the typed capability inputs.",
        );
        Ok(format!(
            "{}\n\nYou are the conversational provider inside Eevee. Do not inspect the filesystem, call tools, or perform actions. Core has already supplied the only authorized context below. Return only the required JSON draft. You may propose one exposed capability intent; Core alone resolves, authorizes, executes, and verifies it.\n\nCONVERSATION TURN JSON:\n{}",
            instructions, turn
        ))
    }

    fn clear_active(&self, session_id: &str, process_group: u32) {
        let mut active = self
            .active_process_groups
            .lock()
            .expect("Codex Presence active process lock");
        if active.get(session_id) == Some(&process_group) {
            active.remove(session_id);
        }
    }

    fn terminate_process_group(process_group: u32, signal: i32) {
        #[cfg(unix)]
        unsafe {
            libc::kill(-(process_group as libc::pid_t), signal);
        }
        #[cfg(not(unix))]
        let _ = (process_group, signal);
    }
}

#[async_trait]
impl ConversationalProvider for CodexLunaPresence {
    fn status(&self) -> ConversationalProviderStatus {
        match &self.executable {
            Some(executable) if executable.is_file() => ConversationalProviderStatus::Ready {
                model: eevee_models::CONVERSATION.model.into(),
                weights_sha256: "codex-cli-subscription-route".into(),
            },
            _ => ConversationalProviderStatus::Unavailable {
                reason: "the authenticated Codex CLI required for Luna was not found".into(),
            },
        }
    }

    async fn respond(&self, turn: ConversationTurn) -> Result<PresenceResponse, ConversationError> {
        turn.validate()?;
        let executable = self.executable.as_ref().ok_or_else(|| {
            ConversationError::Unavailable(
                "the authenticated Codex CLI required for Luna was not found".into(),
            )
        })?;
        if !executable.is_file() {
            return Err(ConversationError::Unavailable(format!(
                "the Codex CLI is no longer available at {}",
                executable.display()
            )));
        }

        let epoch = self.epoch(&turn.session_id);
        let temporary =
            tempfile::tempdir().map_err(|error| ConversationError::Request(error.to_string()))?;
        let schema_path = temporary.path().join("presence-response.schema.json");
        let output_path = temporary.path().join("presence-response.json");
        std::fs::write(
            &schema_path,
            serde_json::to_vec_pretty(&Self::response_schema())
                .map_err(|error| ConversationError::Request(error.to_string()))?,
        )
        .map_err(|error| ConversationError::Request(error.to_string()))?;

        let prompt = Self::prompt(&turn)?;
        let mut command = tokio::process::Command::new(executable);
        command
            .args([
                "exec",
                "--ignore-user-config",
                "--ignore-rules",
                "--ephemeral",
                "--skip-git-repo-check",
                "--model",
                eevee_models::CONVERSATION.model,
                "--sandbox",
                "read-only",
                "--config",
                "model_reasoning_effort=\"medium\"",
                "--config",
                "features.chronicle=false",
                "--config",
                "suppress_unstable_features_warning=true",
                "--output-schema",
            ])
            .arg(&schema_path)
            .arg("--output-last-message")
            .arg(&output_path)
            .arg("--cd")
            .arg(temporary.path())
            .arg(prompt)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        #[cfg(unix)]
        unsafe {
            command.pre_exec(|| {
                if libc::setpgid(0, 0) == 0 {
                    Ok(())
                } else {
                    Err(std::io::Error::last_os_error())
                }
            });
        }

        let child = command
            .spawn()
            .map_err(|error| ConversationError::Unavailable(error.to_string()))?;
        let process_group = child.id().ok_or_else(|| {
            ConversationError::Request("Codex Presence process had no process id".into())
        })?;
        if let Some(previous) = self
            .active_process_groups
            .lock()
            .expect("Codex Presence active process lock")
            .insert(turn.session_id.clone(), process_group)
        {
            Self::terminate_process_group(previous, libc::SIGTERM);
        }

        let output = match tokio::time::timeout(CONVERSATION_TIMEOUT, child.wait_with_output())
            .await
        {
            Ok(result) => result.map_err(|error| ConversationError::Request(error.to_string()))?,
            Err(_) => {
                Self::terminate_process_group(process_group, libc::SIGTERM);
                tokio::time::sleep(Duration::from_millis(150)).await;
                Self::terminate_process_group(process_group, libc::SIGKILL);
                self.clear_active(&turn.session_id, process_group);
                return Err(ConversationError::Request(
                    "Luna did not answer within 60 seconds".into(),
                ));
            }
        };
        self.clear_active(&turn.session_id, process_group);

        if self.epoch(&turn.session_id) != epoch {
            return Err(ConversationError::Interrupted);
        }
        if !output.status.success() {
            // Codex diagnostics may echo the prompt. Never carry them into the
            // UI error event or durable conversation archive.
            super::note(&format!(
                "[presence] Luna CLI exited without a response: {}",
                output.status
            ));
            return Err(ConversationError::Request(
                "the conversational service could not complete this turn".into(),
            ));
        }

        let body = std::fs::read_to_string(&output_path).map_err(|error| {
            ConversationError::InvalidResponse(format!(
                "Luna did not write its structured response: {error}"
            ))
        })?;
        let draft: PresenceDraft = serde_json::from_str(&body)
            .map_err(|error| ConversationError::InvalidResponse(error.to_string()))?;
        let intent = draft
            .intent
            .map(|intent| {
                let inputs = serde_json::from_str(&intent.inputs_json).map_err(|error| {
                    ConversationError::InvalidResponse(format!(
                        "Luna returned invalid intent inputs: {error}"
                    ))
                })?;
                Ok(IntentDraft {
                    name: intent.name,
                    object_reference: intent.object_reference,
                    inputs,
                    confidence_basis_points: intent.confidence_basis_points,
                })
            })
            .transpose()?;
        let response = PresenceResponse {
            session_id: turn.session_id,
            turn_id: turn.turn_id,
            speak: draft.speak,
            display: draft.display,
            intent,
            routing_hint: draft.routing_hint,
            confidence_basis_points: draft.confidence_basis_points,
        };
        response.validate()?;
        Ok(response)
    }

    async fn interrupt(&self, session_id: &str) -> Result<(), ConversationError> {
        if session_id.trim().is_empty() {
            return Err(ConversationError::InvalidTurn(
                "session id cannot be empty".into(),
            ));
        }
        *self
            .session_epochs
            .lock()
            .expect("Codex Presence session epoch lock")
            .entry(session_id.into())
            .or_default() += 1;
        if let Some(process_group) = self
            .active_process_groups
            .lock()
            .expect("Codex Presence active process lock")
            .remove(session_id)
        {
            Self::terminate_process_group(process_group, libc::SIGTERM);
        }
        Ok(())
    }

    async fn close(&self, session_id: &str) -> Result<(), ConversationError> {
        self.interrupt(session_id).await?;
        self.session_epochs
            .lock()
            .expect("Codex Presence session epoch lock")
            .remove(session_id);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eevee_intelligence::conversation::ConversationChannel;
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;

    fn fake_codex(directory: &Path, body: &str) -> PathBuf {
        let path = directory.join("codex");
        std::fs::write(&path, format!("#!/bin/sh\nset -eu\n{body}\n")).unwrap();
        let mut permissions = std::fs::metadata(&path).unwrap().permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&path, permissions).unwrap();
        path
    }

    fn turn() -> ConversationTurn {
        ConversationTurn {
            session_id: "presence-test".into(),
            turn_id: "turn-1".into(),
            channel: ConversationChannel::Text,
            utterance: "How are you?".into(),
            context: Vec::new(),
            available_capability_ids: Vec::new(),
        }
    }

    #[test]
    fn canonical_conversation_model_is_luna() {
        assert_eq!(eevee_models::CONVERSATION.model, "gpt-5.6-luna");
        assert_eq!(
            eevee_models::CONVERSATION.effort,
            Some(eevee_models::Effort::Low)
        );
    }

    #[tokio::test]
    async fn structured_luna_draft_becomes_an_authoritative_presence_response() {
        let directory = tempfile::tempdir().unwrap();
        let executable = fake_codex(
            directory.path(),
            r#"output=""
while [ "$#" -gt 0 ]; do
  if [ "$1" = "--output-last-message" ]; then output="$2"; shift 2; else shift; fi
done
printf '%s' '{"speak":"Good.","display":"Good.","intent":null,"routing_hint":"stay_local","confidence_basis_points":9000}' > "$output""#,
        );
        let provider = CodexLunaPresence::with_executable(executable);
        let response = provider.respond(turn()).await.unwrap();
        assert_eq!(response.session_id, "presence-test");
        assert_eq!(response.turn_id, "turn-1");
        assert_eq!(response.speak, "Good.");
        assert!(response.intent.is_none());
    }

    #[test]
    fn response_schema_rejects_extra_top_level_fields() {
        let schema = CodexLunaPresence::response_schema();
        assert_eq!(schema["additionalProperties"], false);
        assert_eq!(
            schema["required"].as_array().unwrap().len(),
            schema["properties"].as_object().unwrap().len()
        );
    }

    #[tokio::test]
    #[ignore = "requires the owner's authenticated Codex subscription"]
    async fn live_luna_returns_the_bounded_conversation_contract() {
        let provider = CodexLunaPresence::discover();
        assert!(matches!(
            provider.status(),
            ConversationalProviderStatus::Ready { ref model, .. }
                if model == "gpt-5.6-luna"
        ));
        let mut request = turn();
        request.utterance = "That sounded robotic.".into();
        let response = provider.respond(request).await.unwrap();
        assert!(!response.speak.trim().is_empty());
        let public = format!("{} {}", response.speak, response.display).to_lowercase();
        for forbidden in [
            "owner's request",
            "capability id",
            "gpt-5.6",
            "provider",
            "worker",
        ] {
            assert!(
                !public.contains(forbidden),
                "leaked `{forbidden}`: {public}"
            );
        }
    }
}
