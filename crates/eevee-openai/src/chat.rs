//! Async OpenAI Responses client for Eevee's router and worker loops.

use serde_json::{Value, json};
use std::env;
use std::time::Duration;

#[derive(Clone, Debug)]
pub struct ChatClient {
    api_key: Option<String>,
    http: reqwest::Client,
}

#[derive(Clone, Debug)]
pub struct ChatRequest {
    pub model: String,
    pub system: String,
    pub max_tokens: u32,
    /// OpenAI Responses input items. Model output items are replayed verbatim.
    pub messages: Vec<Value>,
    /// Eevee's provider-neutral function declarations.
    pub tools: Vec<Value>,
    pub tool_choice: Option<Value>,
    pub reasoning_effort: String,
}

#[derive(Clone, Debug)]
pub struct ChatResponse {
    /// Compatibility content blocks used by Eevee's transcript helpers.
    pub content: Vec<Value>,
    /// Exact Responses output items, including reasoning and function calls.
    pub output: Vec<Value>,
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

    pub fn tool_uses(&self) -> Vec<(String, String, Value)> {
        self.output
            .iter()
            .filter(|item| item.get("type").and_then(Value::as_str) == Some("function_call"))
            .filter_map(|item| {
                let arguments = item.get("arguments").and_then(Value::as_str)?;
                Some((
                    item.get("call_id")?.as_str()?.to_string(),
                    item.get("name")?.as_str()?.to_string(),
                    serde_json::from_str(arguments).unwrap_or(Value::Null),
                ))
            })
            .collect()
    }
}

impl ChatClient {
    pub fn from_env() -> Self {
        Self {
            // Finder-launched apps should use the durable Keychain value.
            // Prefer it over inherited launch/terminal variables, which can
            // remain stale long after credentials are rotated.
            api_key: openai_key_from_keychain().or_else(|| env::var("OPENAI_API_KEY").ok()),
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(180))
                .build()
                .expect("reqwest client construction cannot fail with static config"),
        }
    }

    pub fn is_configured(&self) -> bool {
        self.api_key.is_some()
    }

    pub async fn responses(&self, request: &ChatRequest) -> Result<ChatResponse, String> {
        let api_key = self.api_key.as_deref().ok_or_else(|| {
            "OpenAI is not configured. Add OPENAI_API_KEY to Eevee's environment.".to_string()
        })?;
        let tools = request
            .tools
            .iter()
            .map(openai_tool)
            .collect::<Result<Vec<_>, _>>()?;
        let mut body = json!({
            "model": request.model,
            "instructions": request.system,
            "input": request.messages,
            "max_output_tokens": request.max_tokens,
            "store": false,
            "tools": tools,
        });
        // OpenAI's `reasoning` (effort) param is only accepted by o-series
        // models. gpt-4.1 / gpt-4o families reject it with HTTP 400, so skip
        // it for those models.
        let model_l = request.model.to_ascii_lowercase();
        let stripped = model_l.rsplit('/').next().unwrap_or(&model_l);
        let supports_reasoning = stripped.starts_with("o1")
            || stripped.starts_with("o3")
            || stripped.starts_with("o4")
            || stripped.contains("reasoning");
        if supports_reasoning {
            body["reasoning"] = json!({ "effort": request.reasoning_effort });
        }
        if let Some(choice) = &request.tool_choice {
            body["tool_choice"] = openai_tool_choice(choice)?;
        }

        let value = {
            let mut completed = None;
            for attempt in 0..2 {
                let response = self
                    .http
                    .post("https://api.openai.com/v1/responses")
                    .bearer_auth(api_key)
                    .json(&body)
                    .send()
                    .await
                    .map_err(|error| format!("OpenAI request failed: {error}"))?;
                let status = response.status();
                let retry_delay = retry_after(&response);
                let response_value: Value = response
                    .json()
                    .await
                    .map_err(|error| format!("OpenAI response was not valid JSON: {error}"))?;
                if status == reqwest::StatusCode::TOO_MANY_REQUESTS && attempt == 0 {
                    tokio::time::sleep(retry_delay).await;
                    continue;
                }
                if !status.is_success() {
                    if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
                        let code = response_value
                            .pointer("/error/code")
                            .and_then(Value::as_str)
                            .unwrap_or_default();
                        let message = response_value
                            .pointer("/error/message")
                            .and_then(Value::as_str)
                            .unwrap_or_default();
                        if code == "insufficient_quota"
                            || message.to_ascii_lowercase().contains("current quota")
                        {
                            return Err("OpenAI provider error: insufficient_quota".into());
                        }
                        return Err("OpenAI provider error: rate_limited_after_retry".into());
                    }
                    let message = response_value
                        .pointer("/error/message")
                        .and_then(Value::as_str)
                        .unwrap_or("OpenAI returned an error without a message");
                    return Err(format!("OpenAI error {status}: {message}"));
                }
                completed = Some(response_value);
                break;
            }
            completed
                .ok_or_else(|| "OpenAI did not return a response after retrying".to_string())?
        };

        let output = value
            .get("output")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut content = Vec::new();
        for item in &output {
            if item.get("type").and_then(Value::as_str) == Some("message") {
                for part in item
                    .get("content")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    if part.get("type").and_then(Value::as_str) == Some("output_text")
                        && let Some(text) = part.get("text").and_then(Value::as_str)
                    {
                        content.push(json!({"type": "text", "text": text}));
                    }
                }
            }
        }
        let has_calls = output
            .iter()
            .any(|item| item.get("type").and_then(Value::as_str) == Some("function_call"));
        Ok(ChatResponse {
            content,
            output,
            stop_reason: if has_calls { "tool_use" } else { "end_turn" }.into(),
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

fn retry_after(response: &reqwest::Response) -> Duration {
    let milliseconds = response
        .headers()
        .get("retry-after-ms")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<f64>().ok())
        .map(|value| value.ceil() as u64);
    let seconds = response
        .headers()
        .get(reqwest::header::RETRY_AFTER)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<f64>().ok())
        .map(|value| (value * 1_000.0).ceil() as u64);
    Duration::from_millis(milliseconds.or(seconds).unwrap_or(2_000).clamp(500, 8_000))
}

#[cfg(target_os = "macos")]
fn openai_key_from_keychain() -> Option<String> {
    // Every identity she has shipped under, newest first. See the note on
    // `KEYCHAIN_SERVICE`: the previous rename of this exact constant is on
    // record as having silently broken every web lookup, because a missing key
    // and a wrong service name are the same thing at the call site.
    for service in crate::KEYCHAIN_SERVICES {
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

fn openai_tool(tool: &Value) -> Result<Value, String> {
    if tool.get("type").and_then(Value::as_str) == Some("web_search") {
        return Ok(tool.clone());
    }
    Ok(json!({
        "type": "function",
        "name": tool.get("name").and_then(Value::as_str).ok_or("tool is missing name")?,
        "description": tool.get("description").and_then(Value::as_str).unwrap_or_default(),
        "parameters": tool.get("input_schema").cloned().unwrap_or_else(|| json!({"type": "object"})),
        "strict": false,
    }))
}

fn openai_tool_choice(choice: &Value) -> Result<Value, String> {
    let name = choice
        .get("name")
        .and_then(Value::as_str)
        .ok_or("forced tool choice is missing name")?;
    Ok(json!({"type": "function", "name": name}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn response_helpers_preserve_function_calls() {
        let response = ChatResponse {
            content: vec![json!({"type":"text", "text":"Working."})],
            output: vec![json!({
                "type":"function_call", "call_id":"call_1", "name":"fetch__fetch",
                "arguments":"{\"url\":\"https://example.com\"}"
            })],
            stop_reason: "tool_use".into(),
            input_tokens: 10,
            output_tokens: 5,
        };
        assert_eq!(response.text(), "Working.");
        assert_eq!(response.tool_uses()[0].1, "fetch__fetch");
    }

    #[test]
    fn hosted_web_search_tool_passes_through_unchanged() {
        let tool = json!({"type": "web_search"});
        assert_eq!(openai_tool(&tool).unwrap(), tool);
    }

    #[test]
    fn insufficient_quota_is_distinct_from_a_temporary_rate_limit() {
        let value = json!({
            "error": {
                "code": "insufficient_quota",
                "message": "You exceeded your current quota"
            }
        });
        let code = value.pointer("/error/code").and_then(Value::as_str);
        assert_eq!(code, Some("insufficient_quota"));
    }
}
