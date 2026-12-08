//! An Anthropic planner provider, and the async chat client vision reads with.
//!
//! # What in here is live, and what is not
//!
//! [`AnthropicPlanner`] below has no constructor call anywhere in the
//! workspace: conversational and agent work reaches Anthropic models through
//! the Hermes CLI on the owner's subscription, not through this crate.
//!
//! [`chat::ChatClient`] is a different matter and the distinction is worth
//! keeping straight, because getting it wrong has already cost one feature.
//! `apps/desktop` depends on this crate and builds one in its vision context —
//! reading a screenshot is the single path that cannot go through the CLI,
//! because it needs to put image bytes in a request. A blanket "nothing links
//! this" note here is what let that client keep an environment-only key lookup
//! long after it was being constructed inside an app launched from Finder,
//! where the environment is empty. See [`chat::ChatClient::from_env`].

pub mod chat;

pub use chat::{ChatClient, ChatRequest, ChatResponse};

use eevee_runtime::{PlannerDecision, PlannerProvider, PlannerRequest, PlannerResponse};
use serde_json::{Value, json};
use std::env;
use std::time::Duration;

#[derive(Clone, Debug)]
pub struct AnthropicPlanner {
    api_key: Option<String>,
    model: String,
}

impl AnthropicPlanner {
    pub fn from_env() -> Self {
        Self {
            api_key: env::var("ANTHROPIC_API_KEY").ok(),
            model: env::var("EEVEE_ANTHROPIC_MODEL")
                .unwrap_or_else(|_| "claude-sonnet-4-6".to_string()),
        }
    }

    pub fn is_configured(&self) -> bool {
        self.api_key.is_some()
    }
}

impl PlannerProvider for AnthropicPlanner {
    fn plan(&self, request: PlannerRequest) -> Result<PlannerResponse, String> {
        let api_key = self.api_key.as_deref().ok_or_else(|| {
            "Anthropic planner is not configured. Set ANTHROPIC_API_KEY outside source code."
                .to_string()
        })?;

        let client = reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(30))
            .build()
            .map_err(|error| format!("Failed to initialize Anthropic client: {}", error))?;

        let body = json!({
            "model": self.model,
            "max_tokens": 1024,
            "system": "You are Eevee's planner v0.2. Return only a structured planner decision via the record_decision tool. You are advisory only. You may not execute tools, grant permissions, call agents, or claim that actions were performed.",
            "messages": [
                {
                    "role": "user",
                    "content": request.prompt
                }
            ],
            "tools": [planner_tool()],
            "tool_choice": {
                "type": "tool",
                "name": "record_decision"
            }
        });

        let response = client
            .post("https://api.anthropic.com/v1/messages")
            .header("x-api-key", api_key)
            .header("anthropic-version", "2023-06-01")
            .header("content-type", "application/json")
            .json(&body)
            .send()
            .map_err(|error| format!("Anthropic request failed: {}", error))?;

        let status = response.status();
        let value: Value = response
            .json()
            .map_err(|error| format!("Anthropic response was not valid JSON: {}", error))?;

        if !status.is_success() {
            let message = value
                .pointer("/error/message")
                .and_then(Value::as_str)
                .unwrap_or("Anthropic returned an error without a message");
            return Err(format!("Anthropic planner error {}: {}", status, message));
        }

        let tool_input = extract_tool_input(&value).ok_or_else(|| {
            "Anthropic response did not include a tool_use block for record_decision".to_string()
        })?;

        let decision = parse_planner_decision(&tool_input)?;

        Ok(PlannerResponse {
            provider: format!("anthropic:{}", self.model),
            decision,
        })
    }
}

fn planner_tool() -> Value {
    json!({
        "name": "record_decision",
        "description": "Record the planner decision for the user's request.",
        "input_schema": {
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
        }
    })
}

fn extract_tool_input(value: &Value) -> Option<Value> {
    let content = value.get("content")?.as_array()?;
    for block in content {
        if block.get("type").and_then(Value::as_str) == Some("tool_use")
            && block.get("name").and_then(Value::as_str) == Some("record_decision")
        {
            return block.get("input").cloned();
        }
    }
    None
}

fn parse_planner_decision(input: &Value) -> Result<PlannerDecision, String> {
    let kind = input
        .get("kind")
        .and_then(Value::as_str)
        .ok_or_else(|| "Planner decision did not include a kind".to_string())?;
    let message = input
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();

    match kind {
        "advisory_response" => Ok(PlannerDecision::AdvisoryResponse { message }),
        "local_command_suggestion" => {
            let suggested_command = input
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
            let question = input
                .get("question")
                .and_then(Value::as_str)
                .filter(|q| !q.trim().is_empty())
                .map(str::to_string)
                .unwrap_or(message);

            Ok(PlannerDecision::ClarificationNeeded { question })
        }
        "blocked_by_missing_permission" => {
            let missing_permission = input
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
            let task = input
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_tool_input_from_response() {
        let value = json!({
            "content": [
                {
                    "type": "tool_use",
                    "name": "record_decision",
                    "input": {
                        "kind": "advisory_response",
                        "message": "Hello",
                        "suggested_command": null,
                        "question": null,
                        "missing_permission": null,
                        "future_agent_task": null
                    }
                }
            ]
        });

        let input = extract_tool_input(&value).unwrap();
        assert_eq!(input["kind"], "advisory_response");
    }

    #[test]
    fn parses_advisory_response() {
        let input = json!({
            "kind": "advisory_response",
            "message": "Here is some advice.",
            "suggested_command": null,
            "question": null,
            "missing_permission": null,
            "future_agent_task": null
        });

        assert_eq!(
            parse_planner_decision(&input).unwrap(),
            PlannerDecision::AdvisoryResponse {
                message: "Here is some advice.".to_string()
            }
        );
    }

    #[test]
    fn parses_local_command_suggestion() {
        let input = json!({
            "kind": "local_command_suggestion",
            "message": "You can create a local test task.",
            "suggested_command": "create test task",
            "question": null,
            "missing_permission": null,
            "future_agent_task": null
        });

        assert_eq!(
            parse_planner_decision(&input).unwrap(),
            PlannerDecision::LocalCommandSuggestion {
                message: "You can create a local test task.".to_string(),
                suggested_command: "create test task".to_string()
            }
        );
    }
}
