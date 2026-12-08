use reqwest::header::CONTENT_LENGTH;
use reqwest::{RequestBuilder, StatusCode};
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::process::{Command, Stdio};
use std::time::Duration;

const ELEVENLABS_ACCOUNT: &str = "elevenlabs-api-key";
const ELEVENLABS_ENVIRONMENT_KEY: &str = "ELEVENLABS_API_KEY";
const ELEVENLABS_SERVICE: &str = "com.eevee.desktop";
const ELEVENLABS_VOICE_ID: &str = "gJx1vCzNCD1EQHT212Ls";
const ELEVENLABS_TTS_MODEL: &str = "eleven_flash_v2_5";
const ELEVENLABS_TRANSCRIPTION_MODEL: &str = "scribe_v2_realtime";
const TOKEN_TIMEOUT_SECONDS: u64 = 20;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum RealtimeTokenType {
    RealtimeScribe,
    TtsWebsocket,
}

impl RealtimeTokenType {
    fn parse(value: &str) -> Result<Self, String> {
        match value {
            "realtime_scribe" => Ok(Self::RealtimeScribe),
            "tts_websocket" => Ok(Self::TtsWebsocket),
            _ => Err("Unsupported ElevenLabs realtime token type.".into()),
        }
    }

    fn as_path(self) -> &'static str {
        match self {
            Self::RealtimeScribe => "realtime_scribe",
            Self::TtsWebsocket => "tts_websocket",
        }
    }
}

#[derive(Debug, Deserialize)]
struct SingleUseTokenResponse {
    token: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ElevenLabsRealtimeToken {
    token: String,
    token_type: String,
    voice_id: &'static str,
    tts_model: &'static str,
    transcription_model: &'static str,
}

/// The service she was filed under before the rename.
///
/// Keychain items do not follow a bundle id. Her ElevenLabs key was written
/// while she was still Friday and it is still there, valid, under
/// `com.friday.desktop` — the rename simply stopped anything from looking at
/// it. The symptom was not "no key": every spoken reply failed with
/// `invalid_token`, because an absent key is sent as an empty one, so this
/// read as a bad credential rather than a missing lookup and cost a day of
/// silence. The Buffer key had already taught us this and the lesson did not
/// get applied here.
const ELEVENLABS_LEGACY_SERVICE: &str = "com.friday.desktop";

fn configured_api_key() -> Option<String> {
    super::secret_from_environment_or_keychain(ELEVENLABS_ENVIRONMENT_KEY, ELEVENLABS_ACCOUNT)
        .or_else(|| {
            super::keychain_secret_in_service(ELEVENLABS_LEGACY_SERVICE, ELEVENLABS_ACCOUNT)
        })
}

fn validate_api_key(api_key: &str) -> Result<&str, String> {
    let trimmed = api_key.trim();
    if trimmed.len() < 20 || trimmed.chars().any(char::is_whitespace) {
        return Err("Enter a valid ElevenLabs API key.".into());
    }
    Ok(trimmed)
}

#[tauri::command]
pub(crate) fn elevenlabs_api_key_configured() -> bool {
    configured_api_key().is_some()
}

#[tauri::command]
pub(crate) fn save_elevenlabs_api_key(api_key: String) -> Result<(), String> {
    let api_key = validate_api_key(&api_key)?;
    #[cfg(target_os = "macos")]
    {
        let mut child = Command::new("/usr/bin/security")
            .args([
                "add-generic-password",
                "-U",
                "-a",
                ELEVENLABS_ACCOUNT,
                "-s",
                ELEVENLABS_SERVICE,
                "-w",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| format!("Could not access the macOS Keychain: {error}"))?;
        child
            .stdin
            .as_mut()
            .ok_or_else(|| "Could not open the Keychain input channel.".to_string())?
            .write_all(api_key.as_bytes())
            .map_err(|error| format!("Could not save the API key: {error}"))?;
        let status = child.wait().map_err(|error| error.to_string())?;
        if !status.success() {
            return Err("macOS Keychain rejected the ElevenLabs API key.".into());
        }
        Ok(())
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = api_key;
        Err("Secure ElevenLabs setup is available only on macOS.".into())
    }
}

fn single_use_token_request(
    client: &reqwest::Client,
    api_key: &str,
    token_type: RealtimeTokenType,
) -> RequestBuilder {
    client
        .post(format!(
            "https://api.elevenlabs.io/v1/single-use-token/{}",
            token_type.as_path()
        ))
        // ElevenLabs' token endpoint has no request payload, but its edge
        // rejects POSTs that omit an explicit request length with HTTP 411.
        .header(CONTENT_LENGTH, "0")
        .header("xi-api-key", api_key)
}

#[tauri::command]
pub(crate) async fn elevenlabs_realtime_token(
    token_type: String,
) -> Result<ElevenLabsRealtimeToken, String> {
    let token_type = RealtimeTokenType::parse(token_type.trim())?;
    let api_key = configured_api_key().ok_or_else(|| {
        "ElevenLabs API key is not configured in this Mac's Keychain.".to_string()
    })?;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(TOKEN_TIMEOUT_SECONDS))
        .build()
        .map_err(|_| "Eevee could not initialize ElevenLabs authentication.".to_string())?;
    let response = single_use_token_request(&client, &api_key, token_type)
        .send()
        .await
        .map_err(|_| "Eevee could not reach ElevenLabs authentication.".to_string())?;
    let status = response.status();
    if !status.is_success() {
        return Err(token_error(status));
    }
    let response: SingleUseTokenResponse = response
        .json()
        .await
        .map_err(|_| "ElevenLabs returned an invalid authentication response.".to_string())?;
    if response.token.trim().is_empty() {
        return Err("ElevenLabs returned an empty authentication token.".into());
    }
    Ok(ElevenLabsRealtimeToken {
        token: response.token,
        token_type: token_type.as_path().into(),
        voice_id: ELEVENLABS_VOICE_ID,
        tts_model: ELEVENLABS_TTS_MODEL,
        transcription_model: ELEVENLABS_TRANSCRIPTION_MODEL,
    })
}

fn token_error(status: StatusCode) -> String {
    match status {
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => {
            "ElevenLabs rejected the configured API key.".into()
        }
        StatusCode::TOO_MANY_REQUESTS => {
            "ElevenLabs is rate limiting realtime authentication. Try again shortly.".into()
        }
        _ => format!(
            "ElevenLabs authentication failed with HTTP status {}.",
            status.as_u16()
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_only_supported_single_use_token_types() {
        assert_eq!(
            RealtimeTokenType::parse("realtime_scribe").unwrap(),
            RealtimeTokenType::RealtimeScribe
        );
        assert_eq!(
            RealtimeTokenType::parse("tts_websocket").unwrap(),
            RealtimeTokenType::TtsWebsocket
        );
        assert!(RealtimeTokenType::parse("batch_scribe").is_err());
    }

    #[test]
    fn voice_pipeline_configuration_is_pinned() {
        assert_eq!(ELEVENLABS_TRANSCRIPTION_MODEL, "scribe_v2_realtime");
        assert_eq!(ELEVENLABS_VOICE_ID, "gJx1vCzNCD1EQHT212Ls");
        assert_eq!(ELEVENLABS_TTS_MODEL, "eleven_flash_v2_5");
    }

    #[test]
    fn single_use_token_post_declares_an_empty_body() {
        let client = reqwest::Client::new();
        let request =
            single_use_token_request(&client, "test-api-key", RealtimeTokenType::RealtimeScribe)
                .build()
                .unwrap();

        assert_eq!(request.headers().get(CONTENT_LENGTH).unwrap(), "0");
        assert!(request.body().is_none());
    }

    #[test]
    fn key_validation_rejects_short_or_whitespace_values() {
        assert!(validate_api_key("short").is_err());
        assert!(validate_api_key("12345678901234567890 with-space").is_err());
        assert!(validate_api_key("123456789012345678901234").is_ok());
    }

    #[tokio::test]
    #[ignore = "requires the owner's configured ElevenLabs Keychain credential and network"]
    async fn live_single_use_token_posts_are_accepted() {
        for token_type in ["realtime_scribe", "tts_websocket"] {
            let token = elevenlabs_realtime_token(token_type.into())
                .await
                .expect("ElevenLabs should accept the explicit zero-length token request");
            assert_eq!(token.token_type, token_type);
            assert!(!token.token.trim().is_empty());
        }
    }
}
