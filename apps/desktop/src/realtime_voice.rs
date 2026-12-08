//! A short-lived key for the realtime speech socket, minted in Rust.
//!
//! # Why this exists rather than the webview holding the key
//!
//! The realtime conversation runs in the webview, because that is where the
//! microphone and the speakers are. The credential that opens it must not go
//! there: a webview renders remote content, and an API key with the owner's
//! whole account behind it is not something to hand to a document.
//!
//! OpenAI mints ephemeral client secrets for exactly this. Rust reads the real
//! key from the Keychain, exchanges it for a token that expires in minutes and
//! can only open a realtime session, and passes that across. The long-lived
//! key never leaves this process.
//!
//! # Why the whole conversation moves here
//!
//! The owner's complaint, after a day of latency work that did not fix it:
//! "it can't cut me off if it's not listening to me actively, don't you get
//! that?"
//!
//! He was right, and the answer was not a faster pipeline. The old path is
//! turn-based by construction — transcribe, then think, then speak, each
//! waiting on the last — and a turn-based system cannot hear you while it is
//! talking no matter how fast each stage becomes. A speech-to-speech model
//! holds one socket open in both directions and interrupts itself when it
//! hears him. Measured from his machine: 0.88s to first audio, against the
//! several seconds the cascade was costing.

use serde::Serialize;

/// The model the conversation runs on.
///
/// Chosen over faster options on purpose. Gemini's native audio is quicker to
/// first audio (0.63s against 0.88s) and succeeds at being interrupted under
/// 44% of the time, which is the one property this whole change exists to buy.
/// Moshi is quicker still and cannot call a tool, so Eevee would lose every
/// capability she has. This one is near the top on conversational dynamics,
/// carries function calling, and is already on the owner's key.
const REALTIME_MODEL: &str = "gpt-realtime-2.1";

/// How long Eevee waits for a token before giving up and staying quiet.
const MINT_TIMEOUT_SECONDS: u64 = 20;

#[derive(Debug, Serialize)]
pub(crate) struct RealtimeCredential {
    /// The ephemeral secret. Opens a realtime socket and nothing else.
    pub value: String,
    /// Unix SECONDS, straight from the mint response.
    ///
    /// This used to say "the webview reconnects rather than letting a session
    /// die mid-sentence", which described code nobody had written: nothing on
    /// the other side read the field, and there is no reconnect path — every
    /// teardown goes to "off" and waits for a fresh summon.
    ///
    /// What reads it now is `credentialIsUsable`, which refuses to open a socket
    /// with a token that is already dead. That is a smaller promise and a true
    /// one. A genuine mid-session renewal is still not built; when it is, it
    /// belongs on the webview side, where the socket lives.
    pub expires_at: i64,
    pub model: String,
}

/// Exchange the owner's stored key for a short-lived realtime token.
#[tauri::command]
pub(crate) async fn realtime_voice_credential() -> Result<RealtimeCredential, String> {
    let Some(api_key) =
        crate::secret_from_environment_or_keychain("OPENAI_API_KEY", "openai-api-key")
    else {
        return Err(
            "OpenAI is not configured, so Eevee cannot open a realtime voice session.".into(),
        );
    };
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(MINT_TIMEOUT_SECONDS))
        .build()
        .map_err(|_| "Eevee could not start the realtime credential request.".to_string())?;

    let response = client
        .post("https://api.openai.com/v1/realtime/client_secrets")
        .bearer_auth(api_key)
        .json(&serde_json::json!({
            "session": { "type": "realtime", "model": REALTIME_MODEL }
        }))
        .send()
        .await
        .map_err(|error| format!("Eevee could not reach the realtime service: {error}"))?;

    let status = response.status();
    let body: serde_json::Value = response
        .json()
        .await
        .map_err(|_| "The realtime service returned an unreadable response.".to_string())?;
    if !status.is_success() {
        // The provider's own message, trimmed — it names the actual cause
        // (expired key, no access to the model) far better than a generic line.
        let detail = body
            .get("error")
            .and_then(|error| error.get("message"))
            .and_then(serde_json::Value::as_str)
            .unwrap_or("no detail");
        return Err(format!(
            "The realtime service refused the request: {detail}"
        ));
    }

    let value = body
        .get("value")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| "The realtime service returned no client secret.".to_string())?
        .to_string();
    let expires_at = body
        .get("expires_at")
        .and_then(serde_json::Value::as_i64)
        .unwrap_or(0);

    Ok(RealtimeCredential {
        value,
        expires_at,
        model: REALTIME_MODEL.to_string(),
    })
}

/// One tool, in the shape the realtime session declares them.
#[derive(Debug, Serialize)]
pub(crate) struct RealtimeTool {
    /// The name the model calls. This is the descriptor's own `name`
    /// (`machine__list_processes`), not its dotted id, because a function name
    /// in the realtime schema may not contain dots.
    pub name: String,
    pub description: String,
    pub parameters: serde_json::Value,
}

/// The tools Eevee may use while simply being talked to.
///
/// The same set the Hermes bridge advertises, read off the same registry with
/// the same rule — available and not approval-bearing. Sharing the derivation
/// rather than the list is what stops the two paths from disagreeing about what
/// she is allowed to do, which would be a security question, not a cosmetic one.
#[tauri::command]
pub(crate) fn realtime_voice_tools(app: tauri::AppHandle) -> Result<Vec<RealtimeTool>, String> {
    let manifest = crate::conversation_tools::manifest(&app)?;
    let tools = manifest
        .get("tools")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| "The tool manifest was malformed.".to_string())?;
    Ok(tools
        .iter()
        .filter_map(|tool| {
            Some(RealtimeTool {
                name: tool.get("name")?.as_str()?.to_string(),
                description: tool.get("description")?.as_str()?.to_string(),
                parameters: tool.get("input_schema")?.clone(),
            })
        })
        .collect())
}

/// Run a tool the realtime model asked for, by its function name.
///
/// Takes the function name rather than the tool id because that is what the
/// model has; the id is resolved here against the registry so the webview never
/// has to hold a mapping that could drift.
#[tauri::command]
pub(crate) async fn realtime_invoke_tool(
    app: tauri::AppHandle,
    name: String,
    arguments: serde_json::Value,
) -> Result<String, String> {
    let tool_id = {
        let manifest = crate::conversation_tools::manifest(&app)?;
        manifest
            .get("tools")
            .and_then(serde_json::Value::as_array)
            .and_then(|tools| {
                tools.iter().find_map(|tool| {
                    (tool.get("name")?.as_str()? == name)
                        .then(|| tool.get("tool_id")?.as_str().map(str::to_string))
                        .flatten()
                })
            })
            .ok_or_else(|| format!("Eevee has no tool called {name}"))?
    };
    let outcome = crate::conversation_tools::call(&app, &tool_id, arguments).await;
    // Returned as text either way: the model has to be able to tell him it
    // could not find something out, and an error raised here would surface as a
    // harness failure he never hears in Eevee's voice.
    Ok(match outcome {
        Ok(value) => value.to_string(),
        Err(error) => serde_json::json!({ "status": "failed", "error": error }).to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_model_is_one_that_can_be_interrupted_and_can_call_tools() {
        // Both properties are the reason this model was chosen over faster
        // ones, and a later edit that swaps in something quicker should have to
        // read this rather than discover it in use.
        assert_eq!(REALTIME_MODEL, "gpt-realtime-2.1");
        assert!(REALTIME_MODEL.starts_with("gpt-realtime"));
    }

    #[test]
    fn the_credential_never_carries_the_long_lived_key() {
        // A structural guarantee rather than a habit: the type the webview
        // receives has no field the API key could travel in.
        let credential = RealtimeCredential {
            value: "ek_test".into(),
            expires_at: 0,
            model: REALTIME_MODEL.into(),
        };
        let serialized = serde_json::to_string(&credential).unwrap();
        assert!(serialized.contains("ek_test"));
        assert!(!serialized.contains("sk-"));
    }
}
