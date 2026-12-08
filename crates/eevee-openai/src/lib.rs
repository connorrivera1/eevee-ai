//! An OpenAI planner provider.
//!
//! # NOT LINKED BY ANYTHING
//!
//! A workspace member with no dependents: it compiles on every build and no
//! crate declares it. The app's only OpenAI traffic is the realtime credential
//! mint and the current-information lookup, both of which read the key straight
//! from the keychain in `apps/desktop/src` — see
//! `crate::secret_from_environment_or_keychain` — and speak to the API
//! directly. Planning is done by Hermes.
//!
//! Documented rather than deleted so that a reader looking for "the thing that
//! talks to OpenAI" does not find this and believe it.

use eevee_runtime::{PlannerDecision, PlannerProvider, PlannerRequest, PlannerResponse};
use serde_json::{Value, json};
use std::env;
use std::time::Duration;

#[derive(Clone, Debug)]
pub struct OpenAiPlanner {
    api_key: Option<String>,
    model: String,
}

impl OpenAiPlanner {
    pub fn from_env() -> Self {
        Self {
            api_key: openai_key_from_keychain().or_else(|| env::var("OPENAI_API_KEY").ok()),
            model: env::var("EEVEE_OPENAI_MODEL").unwrap_or_else(|_| "gpt-4.1-mini".to_string()),
        }
    }

    pub fn is_configured(&self) -> bool {
        self.api_key.is_some()
    }
}

/// Keychain service the credentials live under.
///
/// This is the app's bundle identifier (`apps/desktop/tauri.conf.json`,
/// `EEVEE_BUNDLE_IDENTIFIER`), and it was left behind by the monday→eevee
/// rename in a way that would have been nasty to debug: the *code* still said
/// `com.monday.desktop`, which happened to be correct, because the OpenAI key
/// had only ever been stored under the old name. ElevenLabs had been migrated;
/// OpenAI had not. So the stale string was the sole reason the lookup resolved,
/// and "finishing the rename" by search-and-replace would have silently broken
/// every live web lookup with no error at the call site — just a missing key
/// and a tool that fails closed.
///
/// The key has since been copied to this identifier. The old entry is left in
/// place deliberately as a rollback path; nothing reads it any more.
/// Every identity the app has shipped under, newest first.
///
/// A list rather than a constant because this is the second rename to pass
/// through here and the first one broke it. The entry that actually resolves
/// today is the middle one.
pub(crate) const KEYCHAIN_SERVICES: [&str; 3] = [
    "com.eevee.desktop",
    "com.friday.desktop",
    "com.monday.desktop",
];

#[cfg(target_os = "macos")]
fn openai_key_from_keychain() -> Option<String> {
    // Every identity she has shipped under, newest first. See the note on
    // `KEYCHAIN_SERVICE`: the previous rename of this exact constant is on
    // record as having silently broken every web lookup, because a missing key
    // and a wrong service name are the same thing at the call site.
    for service in KEYCHAIN_SERVICES {
        let Ok(output) = std::process::Command::new("/usr/bin/security")
            .args([
                "find-generic-password",
                "-a",
                "openai-api-key",
                "-s",
                service,
                "-w",
            ])
            .output()
        else {
            continue;
        };
        if !output.status.success() {
            continue;
        }
        let Ok(key) = String::from_utf8(output.stdout) else {
            continue;
        };
        let key = key.trim().to_string();
        if !key.is_empty() {
            return Some(key);
        }
    }
    None
}

#[cfg(not(target_os = "macos"))]
fn openai_key_from_keychain() -> Option<String> {
    None
}

impl PlannerProvider for OpenAiPlanner {
    fn plan(&self, request: PlannerRequest) -> Result<PlannerResponse, String> {
        let api_key = self.api_key.as_deref().ok_or_else(|| {
            "OpenAI planner is not configured. Set OPENAI_API_KEY outside source code.".to_string()
        })?;

        let client = reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(30))
            .build()
            .map_err(|error| format!("Failed to initialize OpenAI client: {}", error))?;

        let body = json!({
            "model": self.model,
            "instructions": "You are Eevee's local fallback planner. Return only a structured planner decision. You are advisory only. You may not execute tools, grant permissions, delegate work, or claim that actions were performed.",
            "input": request.prompt,
            "store": false,
            "text": {
                "format": {
                    "type": "json_schema",
                    "name": "eevee_planner_decision",
                    "strict": true,
                    "schema": planner_decision_schema()
                }
            }
        });

        let response = client
            .post("https://api.openai.com/v1/responses")
            .bearer_auth(api_key)
            .json(&body)
            .send()
            .map_err(|error| format!("OpenAI request failed: {}", error))?;

        let status = response.status();
        let value: Value = response
            .json()
            .map_err(|error| format!("OpenAI response was not valid JSON: {}", error))?;

        if !status.is_success() {
            let message = value
                .pointer("/error/message")
                .and_then(Value::as_str)
                .unwrap_or("OpenAI returned an error without a message");
            return Err(format!("OpenAI planner error {}: {}", status, message));
        }

        let text = extract_response_text(&value).ok_or_else(|| {
            "OpenAI response did not include advisory text in a known Responses API shape"
                .to_string()
        })?;
        let decision = parse_planner_decision(&text)?;

        Ok(PlannerResponse {
            provider: format!("openai:{}", self.model),
            decision,
        })
    }
}

fn planner_decision_schema() -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "properties": {
            "kind": {
                "type": "string",
                "enum": [
                    "advisory_response",
                    "local_command_suggestion",
                    "clarification_needed",
                    "blocked_by_missing_permission",
                    "future_agent_task_placeholder"
                ]
            },
            "message": {
                "type": "string",
                "description": "Primary user-visible advisory text."
            },
            "suggested_command": {
                "type": ["string", "null"],
                "description": "Only set when kind is local_command_suggestion. Must be one of: create test task, request approval, show status."
            },
            "question": {
                "type": ["string", "null"],
                "description": "Only set when kind is clarification_needed."
            },
            "missing_permission": {
                "type": ["string", "null"],
                "description": "Only set when kind is blocked_by_missing_permission."
            },
            "future_agent_task": {
                "type": ["string", "null"],
                "description": "Only set when kind is future_agent_task_placeholder."
            }
        },
        "required": [
            "kind",
            "message",
            "suggested_command",
            "question",
            "missing_permission",
            "future_agent_task"
        ]
    })
}

fn parse_planner_decision(text: &str) -> Result<PlannerDecision, String> {
    let value: Value = serde_json::from_str(text)
        .map_err(|error| format!("Planner decision was not valid JSON: {}", error))?;
    let kind = value
        .get("kind")
        .and_then(Value::as_str)
        .ok_or_else(|| "Planner decision did not include a kind".to_string())?;
    let message = value
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();

    match kind {
        "advisory_response" => Ok(PlannerDecision::AdvisoryResponse { message }),
        "local_command_suggestion" => {
            let suggested_command = value
                .get("suggested_command")
                .and_then(Value::as_str)
                .ok_or_else(|| "local_command_suggestion requires suggested_command".to_string())?
                .to_string();

            Ok(PlannerDecision::LocalCommandSuggestion {
                message,
                suggested_command,
            })
        }
        "clarification_needed" => {
            let question = value
                .get("question")
                .and_then(Value::as_str)
                .filter(|question| !question.trim().is_empty())
                .map(str::to_string)
                .unwrap_or(message);

            Ok(PlannerDecision::ClarificationNeeded { question })
        }
        "blocked_by_missing_permission" => {
            let missing_permission = value
                .get("missing_permission")
                .and_then(Value::as_str)
                .ok_or_else(|| {
                    "blocked_by_missing_permission requires missing_permission".to_string()
                })?
                .to_string();

            Ok(PlannerDecision::BlockedByMissingPermission {
                message,
                missing_permission,
            })
        }
        "future_agent_task_placeholder" => {
            let task = value
                .get("future_agent_task")
                .and_then(Value::as_str)
                .ok_or_else(|| {
                    "future_agent_task_placeholder requires future_agent_task".to_string()
                })?
                .to_string();

            Ok(PlannerDecision::FutureAgentTaskPlaceholder { message, task })
        }
        other => Err(format!("Unknown planner decision kind: {}", other)),
    }
}

fn extract_response_text(value: &Value) -> Option<String> {
    if let Some(text) = value.get("output_text").and_then(Value::as_str) {
        return Some(text.to_string());
    }

    let mut parts = Vec::new();
    let output = value.get("output")?.as_array()?;

    for item in output {
        let Some(content) = item.get("content").and_then(Value::as_array) else {
            continue;
        };

        for content_item in content {
            if let Some(text) = content_item.get("text").and_then(Value::as_str) {
                parts.push(text.to_string());
            }
        }
    }

    if parts.is_empty() {
        None
    } else {
        Some(parts.join("\n"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_output_text_shortcut() {
        let value = json!({ "output_text": "hello" });
        assert_eq!(extract_response_text(&value), Some("hello".to_string()));
    }

    #[test]
    fn extracts_nested_responses_text() {
        let value = json!({
            "output": [
                {
                    "content": [
                        { "type": "output_text", "text": "hello" },
                        { "type": "output_text", "text": "world" }
                    ]
                }
            ]
        });

        assert_eq!(
            extract_response_text(&value),
            Some("hello\nworld".to_string())
        );
    }

    #[test]
    fn parses_local_command_suggestion() {
        let text = r#"{
            "kind": "local_command_suggestion",
            "message": "You can create a local test task.",
            "suggested_command": "create test task",
            "question": null,
            "missing_permission": null,
            "future_agent_task": null
        }"#;

        assert_eq!(
            parse_planner_decision(text).unwrap(),
            PlannerDecision::LocalCommandSuggestion {
                message: "You can create a local test task.".to_string(),
                suggested_command: "create test task".to_string()
            }
        );
    }
}
pub mod chat;

pub use chat::{ChatClient, ChatRequest, ChatResponse};
