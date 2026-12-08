//! A non-readable login broker backed by the macOS Keychain.
//!
//! The model handles only `credential_id`. The username and password move from
//! Keychain memory directly into one private controller request on stdin; they
//! never enter a prompt, tool argument, approval card, audit row, or receipt.

use std::collections::BTreeSet;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tauri::State;
use zeroize::Zeroizing;

const METADATA_SERVICE: &str = "com.eevee.desktop.login.metadata.v1";
const SECRET_SERVICE: &str = "com.eevee.desktop.login.secret.v1";
const CREDENTIAL_SCHEMA_VERSION: u16 = 1;
const MAX_USERNAME_CHARS: usize = 320;
const MAX_PASSWORD_BYTES: usize = 8 * 1024;
const MAX_ALIASES: usize = 12;

#[derive(Clone, Debug, Deserialize, Serialize)]
struct LoginCredentialMetadata {
    schema_version: u16,
    credential_id: String,
    domain: String,
    username: String,
    aliases: Vec<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub(crate) struct LoginCredentialStatus {
    pub configured: bool,
    pub credential_id: String,
    pub domain: Option<String>,
    pub username: Option<String>,
    pub aliases: Vec<String>,
    pub plaintext_exposed_to_model: bool,
    pub spending_allowed: bool,
}

pub(crate) struct ResolvedLoginCredential {
    pub domain: String,
    pub username: Zeroizing<String>,
    pub password: Zeroizing<String>,
}

impl std::fmt::Debug for ResolvedLoginCredential {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ResolvedLoginCredential")
            .field("domain", &self.domain)
            .field("username", &"<redacted>")
            .field("password", &"<redacted>")
            .finish()
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct LoginCredentialBroker;

impl LoginCredentialBroker {
    pub(crate) fn enroll(
        &self,
        credential_id: &str,
        domain: &str,
        username: &str,
        aliases: Vec<String>,
        password: &str,
    ) -> Result<LoginCredentialStatus, String> {
        let credential_id = validated_credential_id(credential_id)?;
        let domain = validated_domain(domain)?;
        let username = validated_identity(username, "username")?;
        if password.is_empty() || password.len() > MAX_PASSWORD_BYTES || password.contains('\0') {
            return Err(format!(
                "Password must contain 1 to {MAX_PASSWORD_BYTES} bytes and no NUL character."
            ));
        }
        let aliases = validated_aliases(aliases)?;
        let metadata = LoginCredentialMetadata {
            schema_version: CREDENTIAL_SCHEMA_VERSION,
            credential_id: credential_id.clone(),
            domain: domain.clone(),
            username: username.clone(),
            aliases: aliases.clone(),
        };
        let encoded = serde_json::to_vec(&metadata)
            .map_err(|error| format!("Could not encode login metadata: {error}"))?;

        // Secret first, metadata second. A reader requires both, so a failure
        // can leave only an unreachable secret rather than metadata that
        // claims a usable login exists.
        set_keychain(SECRET_SERVICE, &credential_id, password.as_bytes())?;
        if let Err(error) = set_keychain(METADATA_SERVICE, &credential_id, &encoded) {
            let _ = delete_keychain(SECRET_SERVICE, &credential_id);
            return Err(error);
        }
        Ok(LoginCredentialStatus {
            configured: true,
            credential_id,
            domain: Some(domain),
            username: Some(username),
            aliases,
            plaintext_exposed_to_model: false,
            spending_allowed: false,
        })
    }

    pub(crate) fn resolve(&self, credential_id: &str) -> Result<ResolvedLoginCredential, String> {
        let credential_id = validated_credential_id(credential_id)?;
        let metadata_bytes = get_keychain(METADATA_SERVICE, &credential_id).map_err(|_| {
            format!("No enrolled login is stored for credential_id '{credential_id}'.")
        })?;
        let metadata: LoginCredentialMetadata = serde_json::from_slice(&metadata_bytes)
            .map_err(|_| "The enrolled login metadata is unreadable.".to_string())?;
        if metadata.schema_version != CREDENTIAL_SCHEMA_VERSION
            || metadata.credential_id != credential_id
            || validated_domain(&metadata.domain)? != metadata.domain
        {
            return Err("The enrolled login metadata failed its identity check.".into());
        }
        let secret = get_keychain(SECRET_SERVICE, &credential_id)
            .map_err(|_| "The enrolled login has no retrievable Keychain secret.".to_string())?;
        let password = String::from_utf8(secret)
            .map_err(|_| "The enrolled login secret is not valid UTF-8.".to_string())?;
        if password.is_empty() || password.len() > MAX_PASSWORD_BYTES {
            return Err("The enrolled login secret is empty or oversized.".into());
        }
        Ok(ResolvedLoginCredential {
            domain: metadata.domain,
            username: Zeroizing::new(metadata.username),
            password: Zeroizing::new(password),
        })
    }

    pub(crate) fn status(&self, credential_id: &str) -> Result<LoginCredentialStatus, String> {
        let credential_id = validated_credential_id(credential_id)?;
        let metadata = get_keychain(METADATA_SERVICE, &credential_id)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<LoginCredentialMetadata>(&bytes).ok());
        let secret_present =
            get_keychain(SECRET_SERVICE, &credential_id).is_ok_and(|value| !value.is_empty());
        Ok(LoginCredentialStatus {
            configured: metadata.is_some() && secret_present,
            credential_id,
            domain: metadata.as_ref().map(|value| value.domain.clone()),
            username: metadata.as_ref().map(|value| value.username.clone()),
            aliases: metadata.map(|value| value.aliases).unwrap_or_default(),
            plaintext_exposed_to_model: false,
            spending_allowed: false,
        })
    }

    pub(crate) fn remove(&self, credential_id: &str) -> Result<LoginCredentialStatus, String> {
        let credential_id = validated_credential_id(credential_id)?;
        let _ = delete_keychain(METADATA_SERVICE, &credential_id);
        let _ = delete_keychain(SECRET_SERVICE, &credential_id);
        Ok(LoginCredentialStatus {
            configured: false,
            credential_id,
            domain: None,
            username: None,
            aliases: Vec::new(),
            plaintext_exposed_to_model: false,
            spending_allowed: false,
        })
    }
}

#[tauri::command]
pub(crate) async fn enroll_login_credential(
    broker: State<'_, Arc<LoginCredentialBroker>>,
    credential_id: String,
    domain: String,
    username: String,
    aliases: Vec<String>,
    password: String,
) -> Result<LoginCredentialStatus, String> {
    let broker = Arc::clone(&broker);
    tauri::async_runtime::spawn_blocking(move || {
        let password = Zeroizing::new(password);
        broker.enroll(&credential_id, &domain, &username, aliases, &password)
    })
    .await
    .map_err(|error| format!("The secure login worker failed: {error}"))?
}

#[tauri::command]
pub(crate) async fn login_credential_status(
    broker: State<'_, Arc<LoginCredentialBroker>>,
    credential_id: String,
) -> Result<LoginCredentialStatus, String> {
    let broker = Arc::clone(&broker);
    tauri::async_runtime::spawn_blocking(move || broker.status(&credential_id))
        .await
        .map_err(|error| format!("The secure login worker failed: {error}"))?
}

#[tauri::command]
pub(crate) async fn remove_login_credential(
    broker: State<'_, Arc<LoginCredentialBroker>>,
    credential_id: String,
) -> Result<LoginCredentialStatus, String> {
    let broker = Arc::clone(&broker);
    tauri::async_runtime::spawn_blocking(move || broker.remove(&credential_id))
        .await
        .map_err(|error| format!("The secure login worker failed: {error}"))?
}

fn validated_credential_id(raw: &str) -> Result<String, String> {
    let value = raw.trim();
    if value.is_empty()
        || value.chars().count() > eevee_runtime::computer_session::COMPUTER_CREDENTIAL_ID_MAX_CHARS
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
    {
        return Err("Credential id may contain only letters, numbers, '.', '_' and '-'.".into());
    }
    Ok(value.to_string())
}

fn validated_domain(raw: &str) -> Result<String, String> {
    let candidate = raw
        .trim()
        .trim_start_matches("https://")
        .trim_end_matches('/');
    if candidate.contains(['/', '?', '#', '*', '@']) {
        return Err("Enter one exact HTTPS login domain, without a path.".into());
    }
    eevee_runtime::computer_session::url_domain(&format!("https://{candidate}/"))
        .map_err(|_| "Enter one valid HTTPS login domain.".to_string())
}

fn validated_identity(raw: &str, label: &str) -> Result<String, String> {
    let value = raw.trim();
    if value.is_empty()
        || value.chars().count() > MAX_USERNAME_CHARS
        || value.chars().any(char::is_control)
    {
        return Err(format!(
            "{label} must contain 1 to {MAX_USERNAME_CHARS} visible characters."
        ));
    }
    Ok(value.to_string())
}

fn validated_aliases(aliases: Vec<String>) -> Result<Vec<String>, String> {
    if aliases.len() > MAX_ALIASES {
        return Err(format!(
            "At most {MAX_ALIASES} aliases may share one login."
        ));
    }
    let mut unique = BTreeSet::new();
    for alias in aliases {
        unique.insert(validated_identity(&alias, "alias")?);
    }
    Ok(unique.into_iter().collect())
}

#[cfg(target_os = "macos")]
fn set_keychain(service: &str, account: &str, value: &[u8]) -> Result<(), String> {
    security_framework::passwords::set_generic_password(service, account, value)
        .map_err(|error| format!("macOS Keychain rejected the login: {error}"))
}

#[cfg(not(target_os = "macos"))]
fn set_keychain(_service: &str, _account: &str, _value: &[u8]) -> Result<(), String> {
    Err("Login enrollment requires the macOS Keychain.".into())
}

#[cfg(target_os = "macos")]
fn get_keychain(service: &str, account: &str) -> Result<Vec<u8>, String> {
    security_framework::passwords::get_generic_password(service, account)
        .map_err(|error| error.to_string())
}

#[cfg(not(target_os = "macos"))]
fn get_keychain(_service: &str, _account: &str) -> Result<Vec<u8>, String> {
    Err("Login retrieval requires the macOS Keychain.".into())
}

#[cfg(target_os = "macos")]
fn delete_keychain(service: &str, account: &str) -> Result<(), String> {
    security_framework::passwords::delete_generic_password(service, account)
        .map_err(|error| error.to_string())
}

#[cfg(not(target_os = "macos"))]
fn delete_keychain(_service: &str, _account: &str) -> Result<(), String> {
    Err("Login removal requires the macOS Keychain.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_domains_and_aliases_are_bounded_before_keychain_access() {
        assert_eq!(
            validated_credential_id("meridian-business").unwrap(),
            "meridian-business"
        );
        assert!(validated_credential_id("../../secret").is_err());
        assert_eq!(
            validated_domain("accounts.google.com").unwrap(),
            "accounts.google.com"
        );
        assert!(validated_domain("https://example.com/login").is_err());
        assert_eq!(
            validated_aliases(vec!["ops@example.com".into(), "ops@example.com".into()]).unwrap(),
            vec!["ops@example.com"]
        );
    }

    #[test]
    fn resolved_credentials_never_debug_plaintext() {
        let resolved = ResolvedLoginCredential {
            domain: "accounts.example.com".into(),
            username: Zeroizing::new("owner@example.com".into()),
            password: Zeroizing::new("correct horse battery staple".into()),
        };
        let debug = format!("{resolved:?}");
        assert!(!debug.contains("owner@example.com"));
        assert!(!debug.contains("correct horse"));
        assert!(debug.contains("<redacted>"));
    }
}
