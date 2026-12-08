//! Async Anthropic Messages client for agent work loops.
//!
//! The advisory planner keeps its blocking one-shot client; this async client
//! exists for multi-turn tool-use loops (eevee-agents). Message content and
//! tool schemas stay `serde_json::Value` so MCP tool schemas pass through to
//! the API verbatim.

use serde_json::{Value, json};
use std::env;
use std::time::Duration;

#[derive(Clone, Debug)]
pub struct ChatClient {
    api_key: Option<String>,
    http: reqwest::Client,
}

/// Every identity the app has shipped under, newest first.
///
/// Deliberately a list rather than one name: a key stored under an older bundle
/// id is still the owner's key, and a missing key and a wrong service name are
/// indistinguishable at the call site. `eevee-openai` carries the same list for
/// the same reason.
#[cfg(target_os = "macos")]
const KEYCHAIN_SERVICES: [&str; 3] = [
    "com.eevee.desktop",
    "com.friday.desktop",
    "com.monday.desktop",
];

#[cfg(target_os = "macos")]
fn anthropic_key_from_keychain() -> Option<String> {
    for service in KEYCHAIN_SERVICES {
        let Ok(output) = std::process::Command::new("/usr/bin/security")
            .args([
                "find-generic-password",
                "-a",
                "anthropic-api-key",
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
fn anthropic_key_from_keychain() -> Option<String> {
    None
}

#[derive(Clone, Debug)]
pub struct ChatRequest {
    pub model: String,
    pub system: String,
    pub max_tokens: u32,
    /// Full `messages` array in Anthropic wire format.
    pub messages: Vec<Value>,
    /// Tool definitions in Anthropic wire format (empty = no tools).
    pub tools: Vec<Value>,
    /// Optional Anthropic tool_choice object. Routers use a forced tool;
    /// ordinary workers leave this as None and choose tools naturally.
    pub tool_choice: Option<Value>,
}

#[derive(Clone, Debug)]
pub struct ChatResponse {
    /// The assistant message's content blocks (text / tool_use).
    pub content: Vec<Value>,
    /// "end_turn", "tool_use", "max_tokens", ...
    pub stop_reason: String,
    pub input_tokens: u64,
    pub output_tokens: u64,
}

impl ChatResponse {
    pub fn text(&self) -> String {
        self.content
            .iter()
            .filter(|block| block.get("type").and_then(Value::as_str) == Some("text"))
            .filter_map(|block| block.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// All tool_use blocks as (id, name, input) triples.
    pub fn tool_uses(&self) -> Vec<(String, String, Value)> {
        self.content
            .iter()
            .filter(|block| block.get("type").and_then(Value::as_str) == Some("tool_use"))
            .filter_map(|block| {
                Some((
                    block.get("id")?.as_str()?.to_string(),
                    block.get("name")?.as_str()?.to_string(),
                    block.get("input").cloned().unwrap_or(Value::Null),
                ))
            })
            .collect()
    }
}

impl ChatClient {
    /// The key, from the environment or the keychain.
    ///
    /// The keychain half is not a nicety. The only caller of this constructor is
    /// the desktop app's vision context, and that app is launched from Finder,
    /// which does not inherit a shell's environment — so `ANTHROPIC_API_KEY` is
    /// reliably absent in the one process that needs it. An env-only lookup
    /// there does not fail loudly; it makes `is_configured` false and
    /// `look_at_screen` answer "no vision model is configured" forever, which
    /// reads as a missing feature rather than a missing variable.
    ///
    /// `eevee-openai` and `eevee-agents::claude` both already resolve their keys
    /// this way, for this exact reason. This one did not, because the crate was
    /// documented as having no dependents at the time vision was wired into it.
    pub fn from_env() -> Self {
        let api_key = env::var("ANTHROPIC_API_KEY")
            .ok()
            .filter(|key| !key.trim().is_empty())
            .or_else(anthropic_key_from_keychain);
        Self {
            api_key,
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(120))
                .build()
                .expect("reqwest client construction cannot fail with static config"),
        }
    }

    pub fn is_configured(&self) -> bool {
        self.api_key.is_some()
    }

    pub async fn messages(&self, request: &ChatRequest) -> Result<ChatResponse, String> {
        let api_key = self.api_key.as_deref().ok_or_else(|| {
            "Anthropic is not configured. Set ANTHROPIC_API_KEY outside source code.".to_string()
        })?;

        let mut body = json!({
            "model": request.model,
            "max_tokens": request.max_tokens,
            "system": request.system,
            "messages": request.messages,
        });
        if !request.tools.is_empty() {
            body["tools"] = Value::Array(request.tools.clone());
        }
        if let Some(tool_choice) = &request.tool_choice {
            body["tool_choice"] = tool_choice.clone();
        }

        let response = self
            .http
            .post("https://api.anthropic.com/v1/messages")
            .header("x-api-key", api_key)
            .header("anthropic-version", "2023-06-01")
            .header("content-type", "application/json")
            .json(&body)
            .send()
            .await
            .map_err(|error| format!("Anthropic request failed: {error}"))?;

        let status = response.status();
        let value: Value = response
            .json()
            .await
            .map_err(|error| format!("Anthropic response was not valid JSON: {error}"))?;

        if !status.is_success() {
            let message = value
                .pointer("/error/message")
                .and_then(Value::as_str)
                .unwrap_or("Anthropic returned an error without a message");
            return Err(format!("Anthropic error {status}: {message}"));
        }

        Ok(ChatResponse {
            content: value
                .get("content")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default(),
            stop_reason: value
                .get("stop_reason")
                .and_then(Value::as_str)
                .unwrap_or("unknown")
                .to_string(),
            input_tokens: value
                .pointer("/usage/input_tokens")
                .and_then(Value::as_u64)
                .unwrap_or(0),
            output_tokens: value
                .pointer("/usage/output_tokens")
                .and_then(Value::as_u64)
                .unwrap_or(0),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn response_helpers_extract_text_and_tool_uses() {
        let response = ChatResponse {
            content: vec![
                json!({"type": "text", "text": "Looking that up."}),
                json!({"type": "tool_use", "id": "tu_1", "name": "fetch__fetch", "input": {"url": "https://a.example"}}),
            ],
            stop_reason: "tool_use".into(),
            input_tokens: 10,
            output_tokens: 20,
        };
        assert_eq!(response.text(), "Looking that up.");
        let uses = response.tool_uses();
        assert_eq!(uses.len(), 1);
        assert_eq!(uses[0].1, "fetch__fetch");
    }
}
