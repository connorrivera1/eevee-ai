//! Truthful desktop status for the staged unified-cognition migration.
//!
//! The swappable model contract lives in `eevee-intelligence`; this adapter
//! reports which transport the installed desktop would actually use. Merely
//! downloading or training a target model never changes this status to local.

use eevee_intelligence::{
    DEFAULT_EXPERT_PROVIDER_MODEL, DEFAULT_PRIMARY_PROVIDER_MODEL, FoundationModel,
    providers::lfm::DEFAULT_LFM_ENDPOINT,
};
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{BufReader, Read},
    path::{Path, PathBuf},
    time::Duration,
};
use url::Url;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum CognitionRoute {
    LocalTarget,
    LocalTargetStaged,
    LegacyLocalCompatibility,
    LegacyLocalStaged,
    HostedCompatibility,
    Misconfigured,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct IntelligenceRuntimeStatus {
    pub identity: String,
    pub configured_primary: FoundationModel,
    pub configured_expert: FoundationModel,
    pub route: CognitionRoute,
    pub active_provider_model: Option<String>,
    pub foundation_revision: Option<String>,
    pub active_adapter: Option<String>,
    pub served_adapter: Option<String>,
    pub adapter_weights_sha256: Option<String>,
    pub local_endpoint: Option<String>,
    pub target_primary_live: bool,
    pub reason: String,
}

impl IntelligenceRuntimeStatus {
    pub(crate) fn routing_key(&self) -> String {
        format!(
            "{:?}:{}:{}:{}:{}:{}",
            self.route,
            self.active_provider_model.as_deref().unwrap_or("none"),
            self.foundation_revision.as_deref().unwrap_or("none"),
            self.active_adapter.as_deref().unwrap_or("none"),
            self.served_adapter.as_deref().unwrap_or("none"),
            self.adapter_weights_sha256.as_deref().unwrap_or("none")
        )
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
struct ServedIdentity {
    status: String,
    adapter: String,
    foundation_model: String,
    #[serde(default)]
    foundation_revision: Option<String>,
    adapter_weights_sha256: String,
}

#[derive(Clone, Debug)]
pub(crate) struct IntelligencePaths {
    pub pointer: PathBuf,
    pub presence_server: PathBuf,
    pub serving: PathBuf,
    pub adapters_root: PathBuf,
}

impl IntelligencePaths {
    fn from_home(home: &Path) -> Self {
        let brain = home.join("E.E.V.E.E-brain");
        Self {
            pointer: home.join("Library/Application Support/com.eevee.desktop/local_brain_url"),
            presence_server: brain.join("scripts/serve_presence.py"),
            serving: brain.join("SERVING"),
            adapters_root: brain,
        }
    }
}

pub(crate) fn runtime_status() -> IntelligenceRuntimeStatus {
    let Some(home) = std::env::var_os("HOME") else {
        return misconfigured("HOME is unavailable; cognition route cannot be resolved");
    };
    runtime_status_at(&IntelligencePaths::from_home(Path::new(&home)))
}

pub(crate) fn runtime_status_at(paths: &IntelligencePaths) -> IntelligenceRuntimeStatus {
    runtime_status_at_with_probe(paths, probe_served_identity)
}

fn runtime_status_at_with_probe<F>(paths: &IntelligencePaths, probe: F) -> IntelligenceRuntimeStatus
where
    F: FnOnce(&str) -> Result<ServedIdentity, String>,
{
    let configured_primary = FoundationModel::primary(DEFAULT_PRIMARY_PROVIDER_MODEL);
    let configured_expert = FoundationModel::expert(DEFAULT_EXPERT_PROVIDER_MODEL);
    let Ok(pointer) = std::fs::read_to_string(&paths.pointer) else {
        return IntelligenceRuntimeStatus {
            identity: "E.E.V.E.E.".into(),
            configured_primary,
            configured_expert,
            route: CognitionRoute::HostedCompatibility,
            active_provider_model: Some(eevee_models::CONVERSATION.model.into()),
            foundation_revision: None,
            active_adapter: None,
            served_adapter: None,
            adapter_weights_sha256: None,
            local_endpoint: None,
            target_primary_live: false,
            reason: "No promoted local-cognition pointer exists; the desktop will use its bounded hosted fallback chain".into(),
        };
    };
    let endpoint = pointer.trim();
    if !valid_loopback_endpoint(endpoint) {
        return misconfigured(
            "The local-cognition pointer is not a permitted loopback HTTP endpoint",
        );
    }
    if !executable_file(&paths.presence_server) {
        return misconfigured(
            "The local-cognition pointer exists but the guarded Presence server is unavailable",
        );
    }
    let adapter = std::fs::read_to_string(&paths.serving)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| valid_adapter_name(value));
    let Some(adapter) = adapter else {
        return misconfigured(
            "The local-cognition pointer exists but no valid serving adapter is recorded",
        );
    };
    let config_path = paths
        .adapters_root
        .join(&adapter)
        .join("adapter_config.json");
    let adapter_config = std::fs::read_to_string(&config_path)
        .ok()
        .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok());
    let provider_model = adapter_config
        .as_ref()
        .and_then(|config| config.get("model"))
        .and_then(serde_json::Value::as_str)
        .map(str::to_string);
    let Some(provider_model) = provider_model else {
        return misconfigured("The active adapter does not identify its foundation model");
    };
    let foundation_revision = adapter_config
        .as_ref()
        .and_then(|config| config.get("foundation_revision"))
        .and_then(serde_json::Value::as_str)
        .map(str::to_string);
    if foundation_revision
        .as_deref()
        .is_some_and(|revision| !valid_foundation_revision(revision))
    {
        return selected_misconfiguration(
            "The active adapter has an invalid foundation revision",
            endpoint,
            adapter,
            provider_model,
            foundation_revision,
            None,
            None,
        );
    }
    let weights_path = paths
        .adapters_root
        .join(&adapter)
        .join("adapters.safetensors");
    let weights_are_complete = weights_path
        .metadata()
        .is_ok_and(|metadata| metadata.is_file() && metadata.len() > 0);
    if !weights_are_complete {
        return selected_misconfiguration(
            "The selected local adapter has no complete adapter weights",
            endpoint,
            adapter,
            provider_model,
            foundation_revision,
            None,
            None,
        );
    }
    let adapter_weights_sha256 = match sha256_file(&weights_path) {
        Ok(digest) => digest,
        Err(error) => {
            return selected_misconfiguration(
                format!("The selected adapter weights could not be verified: {error}"),
                endpoint,
                adapter,
                provider_model,
                foundation_revision,
                None,
                None,
            );
        }
    };
    let target = supported_lfm_presence_foundation(&provider_model);
    let identity = match probe(endpoint) {
        Ok(identity) => identity,
        Err(error) => {
            return IntelligenceRuntimeStatus {
                identity: "E.E.V.E.E.".into(),
                configured_primary,
                configured_expert,
                route: if target {
                    CognitionRoute::LocalTargetStaged
                } else {
                    CognitionRoute::LegacyLocalStaged
                },
                active_provider_model: Some(provider_model),
                foundation_revision,
                active_adapter: Some(adapter),
                served_adapter: None,
                adapter_weights_sha256: Some(adapter_weights_sha256),
                local_endpoint: Some(endpoint.to_string()),
                target_primary_live: false,
                reason: format!(
                    "The selected local adapter is staged, but its live identity is not verified; Presence will use its bounded fallback chain: {error}"
                ),
            };
        }
    };
    let served_adapter = Some(identity.adapter.clone());
    if identity.status != "ok"
        || identity.adapter != adapter
        || identity.foundation_model != provider_model
        || identity.foundation_revision != foundation_revision
        || identity.adapter_weights_sha256 != adapter_weights_sha256
    {
        return selected_misconfiguration(
            "The loopback server identity does not match the selected adapter, foundation model, and immutable weights",
            endpoint,
            adapter,
            provider_model,
            foundation_revision,
            served_adapter,
            Some(adapter_weights_sha256),
        );
    }
    IntelligenceRuntimeStatus {
        identity: "E.E.V.E.E.".into(),
        configured_primary,
        configured_expert,
        route: if target {
            CognitionRoute::LocalTarget
        } else {
            CognitionRoute::LegacyLocalCompatibility
        },
        active_provider_model: Some(provider_model),
        foundation_revision,
        active_adapter: Some(adapter),
        served_adapter,
        adapter_weights_sha256: Some(adapter_weights_sha256),
        local_endpoint: Some(endpoint.to_string()),
        target_primary_live: target,
        reason: if target {
            "The promoted LFM2.5 conversational adapter, foundation model, and immutable weights are verified on the guarded loopback route".into()
        } else {
            "A local adapter is live and identity-verified, but it is not based on the configured LFM2.5 target".into()
        },
    }
}

fn probe_served_identity(endpoint: &str) -> Result<ServedIdentity, String> {
    let client = Client::builder()
        .no_proxy()
        .connect_timeout(Duration::from_millis(250))
        .timeout(Duration::from_millis(750))
        .build()
        .map_err(|error| format!("health client setup failed: {error}"))?;
    let url = format!("{}/health", endpoint.trim_end_matches('/'));
    client
        .get(url)
        .send()
        .and_then(reqwest::blocking::Response::error_for_status)
        .map_err(|error| format!("health probe failed: {error}"))?
        .json::<ServedIdentity>()
        .map_err(|error| format!("health identity was invalid: {error}"))
}

fn sha256_file(path: &Path) -> Result<String, String> {
    let file = File::open(path).map_err(|error| error.to_string())?;
    let mut reader = BufReader::new(file);
    let mut hasher = Sha256::new();
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        let read = reader
            .read(&mut buffer)
            .map_err(|error| error.to_string())?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

fn selected_misconfiguration(
    reason: impl Into<String>,
    endpoint: &str,
    adapter: String,
    provider_model: String,
    foundation_revision: Option<String>,
    served_adapter: Option<String>,
    adapter_weights_sha256: Option<String>,
) -> IntelligenceRuntimeStatus {
    IntelligenceRuntimeStatus {
        identity: "E.E.V.E.E.".into(),
        configured_primary: FoundationModel::primary(DEFAULT_PRIMARY_PROVIDER_MODEL),
        configured_expert: FoundationModel::expert(DEFAULT_EXPERT_PROVIDER_MODEL),
        route: CognitionRoute::Misconfigured,
        active_provider_model: Some(provider_model),
        foundation_revision,
        active_adapter: Some(adapter),
        served_adapter,
        adapter_weights_sha256,
        local_endpoint: Some(endpoint.to_string()),
        target_primary_live: false,
        reason: reason.into(),
    }
}

fn misconfigured(reason: impl Into<String>) -> IntelligenceRuntimeStatus {
    IntelligenceRuntimeStatus {
        identity: "E.E.V.E.E.".into(),
        configured_primary: FoundationModel::primary(DEFAULT_PRIMARY_PROVIDER_MODEL),
        configured_expert: FoundationModel::expert(DEFAULT_EXPERT_PROVIDER_MODEL),
        route: CognitionRoute::Misconfigured,
        active_provider_model: None,
        foundation_revision: None,
        active_adapter: None,
        served_adapter: None,
        adapter_weights_sha256: None,
        local_endpoint: None,
        target_primary_live: false,
        reason: reason.into(),
    }
}

fn valid_loopback_endpoint(candidate: &str) -> bool {
    let Ok(url) = Url::parse(candidate) else {
        return false;
    };
    url.as_str() == DEFAULT_LFM_ENDPOINT
        && url.scheme() == "http"
        && url.username().is_empty()
        && url.password().is_none()
        && url.host_str() == Some("127.0.0.1")
        && url.port() == Some(8178)
        && url.path() == "/"
        && url.query().is_none()
        && url.fragment().is_none()
}

fn valid_adapter_name(candidate: &str) -> bool {
    !candidate.is_empty()
        && candidate.len() <= 128
        && candidate
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

fn valid_foundation_revision(value: &str) -> bool {
    value.len() == 40 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn supported_lfm_presence_foundation(provider_model: &str) -> bool {
    provider_model.starts_with("LiquidAI/LFM2.5-")
        && provider_model.ends_with("-MLX-4bit")
        && provider_model.len() <= 256
        && provider_model
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b'.' | b'_' | b'-'))
}

#[cfg(unix)]
fn executable_file(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.metadata()
        .is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn executable_file(path: &Path) -> bool {
    path.is_file()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn paths(root: &Path) -> IntelligencePaths {
        IntelligencePaths {
            pointer: root.join("pointer"),
            presence_server: root.join("serve_presence.py"),
            serving: root.join("SERVING"),
            adapters_root: root.to_path_buf(),
        }
    }

    fn stage(root: &Path, model: &str) -> IntelligencePaths {
        let paths = paths(root);
        fs::write(&paths.pointer, format!("{DEFAULT_LFM_ENDPOINT}\n")).unwrap();
        fs::write(&paths.presence_server, "#!/usr/bin/env python3\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&paths.presence_server, fs::Permissions::from_mode(0o700)).unwrap();
        }
        fs::write(&paths.serving, "adapter-one\n").unwrap();
        fs::create_dir(root.join("adapter-one")).unwrap();
        fs::write(
            root.join("adapter-one/adapter_config.json"),
            serde_json::json!({"model": model}).to_string(),
        )
        .unwrap();
        fs::write(
            root.join("adapter-one/adapters.safetensors"),
            b"adapter-one-weights",
        )
        .unwrap();
        paths
    }

    fn served_identity(root: &Path, adapter: &str, model: &str) -> ServedIdentity {
        let foundation_revision =
            fs::read_to_string(root.join(adapter).join("adapter_config.json"))
                .ok()
                .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok())
                .and_then(|config| {
                    config
                        .get("foundation_revision")
                        .and_then(serde_json::Value::as_str)
                        .map(str::to_string)
                });
        ServedIdentity {
            status: "ok".into(),
            adapter: adapter.into(),
            foundation_model: model.into(),
            foundation_revision,
            adapter_weights_sha256: sha256_file(&root.join(adapter).join("adapters.safetensors"))
                .unwrap(),
        }
    }

    #[test]
    fn absent_pointer_reports_hosted_compatibility_not_local_success() {
        let directory = tempfile::tempdir().unwrap();
        let status = runtime_status_at(&paths(directory.path()));
        assert_eq!(status.route, CognitionRoute::HostedCompatibility);
        assert!(!status.target_primary_live);
    }

    #[test]
    fn exact_target_adapter_reports_local_target() {
        let directory = tempfile::tempdir().unwrap();
        let paths = stage(directory.path(), DEFAULT_PRIMARY_PROVIDER_MODEL);
        let identity = served_identity(
            directory.path(),
            "adapter-one",
            DEFAULT_PRIMARY_PROVIDER_MODEL,
        );
        let status = runtime_status_at_with_probe(&paths, |_| Ok(identity));
        assert_eq!(status.route, CognitionRoute::LocalTarget);
        assert!(status.target_primary_live);
        assert_eq!(status.active_adapter.as_deref(), Some("adapter-one"));
        assert_eq!(status.served_adapter.as_deref(), Some("adapter-one"));
    }

    #[test]
    fn preferred_26b_adapter_reports_local_target() {
        let directory = tempfile::tempdir().unwrap();
        let model = eevee_intelligence::PREFERRED_PRIMARY_PROVIDER_MODEL;
        let paths = stage(directory.path(), model);
        let revision = "04efa23776ce61ec34ec95ec34c859854c89542b";
        fs::write(
            directory.path().join("adapter-one/adapter_config.json"),
            serde_json::json!({
                "model": model,
                "foundation_revision": revision,
            })
            .to_string(),
        )
        .unwrap();
        let identity = served_identity(directory.path(), "adapter-one", model);
        let status = runtime_status_at_with_probe(&paths, |_| Ok(identity));
        assert_eq!(status.route, CognitionRoute::LocalTarget);
        assert!(status.target_primary_live);
        assert_eq!(status.active_provider_model.as_deref(), Some(model));
        assert_eq!(status.foundation_revision.as_deref(), Some(revision));
    }

    #[test]
    fn wrong_served_foundation_revision_fails_closed() {
        let directory = tempfile::tempdir().unwrap();
        let model = eevee_intelligence::PREFERRED_PRIMARY_PROVIDER_MODEL;
        let paths = stage(directory.path(), model);
        fs::write(
            directory.path().join("adapter-one/adapter_config.json"),
            serde_json::json!({
                "model": model,
                "foundation_revision": "04efa23776ce61ec34ec95ec34c859854c89542b",
            })
            .to_string(),
        )
        .unwrap();
        let mut identity = served_identity(directory.path(), "adapter-one", model);
        identity.foundation_revision = Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into());
        let status = runtime_status_at_with_probe(&paths, |_| Ok(identity));
        assert_eq!(status.route, CognitionRoute::Misconfigured);
        assert!(!status.target_primary_live);
    }

    #[test]
    fn legacy_adapter_is_named_as_compatibility_not_target() {
        let directory = tempfile::tempdir().unwrap();
        let paths = stage(directory.path(), "mlx-community/Qwen3-8B-4bit");
        let identity = served_identity(
            directory.path(),
            "adapter-one",
            "mlx-community/Qwen3-8B-4bit",
        );
        let status = runtime_status_at_with_probe(&paths, |_| Ok(identity));
        assert_eq!(status.route, CognitionRoute::LegacyLocalCompatibility);
        assert!(!status.target_primary_live);
    }

    #[test]
    fn unavailable_health_identity_reports_target_as_staged_not_live() {
        let directory = tempfile::tempdir().unwrap();
        let paths = stage(directory.path(), DEFAULT_PRIMARY_PROVIDER_MODEL);
        let status = runtime_status_at_with_probe(&paths, |_| Err("connection refused".into()));
        assert_eq!(status.route, CognitionRoute::LocalTargetStaged);
        assert!(!status.target_primary_live);
        assert!(status.served_adapter.is_none());
    }

    #[test]
    fn missing_adapter_weights_fails_closed_before_health_probe() {
        let directory = tempfile::tempdir().unwrap();
        let paths = stage(directory.path(), DEFAULT_PRIMARY_PROVIDER_MODEL);
        fs::remove_file(directory.path().join("adapter-one/adapters.safetensors")).unwrap();
        let status = runtime_status_at_with_probe(&paths, |_| {
            panic!("health must not be consulted for an incomplete adapter")
        });
        assert_eq!(status.route, CognitionRoute::Misconfigured);
        assert!(!status.target_primary_live);
    }

    #[test]
    fn wrong_served_adapter_fails_closed() {
        let directory = tempfile::tempdir().unwrap();
        let paths = stage(directory.path(), DEFAULT_PRIMARY_PROVIDER_MODEL);
        let mut identity = served_identity(
            directory.path(),
            "adapter-one",
            DEFAULT_PRIMARY_PROVIDER_MODEL,
        );
        identity.adapter = "different-adapter".into();
        let status = runtime_status_at_with_probe(&paths, |_| Ok(identity));
        assert_eq!(status.route, CognitionRoute::Misconfigured);
        assert!(!status.target_primary_live);
        assert_eq!(status.served_adapter.as_deref(), Some("different-adapter"));
    }

    #[test]
    fn wrong_served_weights_fail_closed() {
        let directory = tempfile::tempdir().unwrap();
        let paths = stage(directory.path(), DEFAULT_PRIMARY_PROVIDER_MODEL);
        let mut identity = served_identity(
            directory.path(),
            "adapter-one",
            DEFAULT_PRIMARY_PROVIDER_MODEL,
        );
        identity.adapter_weights_sha256 = "0".repeat(64);
        let status = runtime_status_at_with_probe(&paths, |_| Ok(identity));
        assert_eq!(status.route, CognitionRoute::Misconfigured);
        assert!(!status.target_primary_live);
    }

    #[test]
    fn non_loopback_pointer_fails_closed() {
        let directory = tempfile::tempdir().unwrap();
        let paths = paths(directory.path());
        fs::write(&paths.pointer, "https://example.com/v1").unwrap();
        let status = runtime_status_at(&paths);
        assert_eq!(status.route, CognitionRoute::Misconfigured);
    }

    #[test]
    fn routing_key_changes_with_real_adapter_identity() {
        let directory = tempfile::tempdir().unwrap();
        let paths = stage(directory.path(), DEFAULT_PRIMARY_PROVIDER_MODEL);
        let first_identity = served_identity(
            directory.path(),
            "adapter-one",
            DEFAULT_PRIMARY_PROVIDER_MODEL,
        );
        let first = runtime_status_at_with_probe(&paths, |_| Ok(first_identity)).routing_key();
        fs::write(&paths.serving, "adapter-two\n").unwrap();
        fs::create_dir(directory.path().join("adapter-two")).unwrap();
        fs::write(
            directory.path().join("adapter-two/adapter_config.json"),
            serde_json::json!({"model": DEFAULT_PRIMARY_PROVIDER_MODEL}).to_string(),
        )
        .unwrap();
        fs::write(
            directory.path().join("adapter-two/adapters.safetensors"),
            b"adapter-two-weights",
        )
        .unwrap();
        let second_identity = served_identity(
            directory.path(),
            "adapter-two",
            DEFAULT_PRIMARY_PROVIDER_MODEL,
        );
        let second = runtime_status_at_with_probe(&paths, |_| Ok(second_identity)).routing_key();
        assert_ne!(first, second);
    }
}
