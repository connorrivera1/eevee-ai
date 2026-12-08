//! Project-neutral MCP capability catalog.
//!
//! # NOT LINKED BY ANYTHING
//!
//! A workspace member with no dependents: the descriptors it builds never reach
//! `ToolRegistry::eevee_defaults`, so no MCP server is reachable from Eevee
//! today. Anything she can run comes from the registry in
//! `eevee_runtime::tool_registry`.
//!
//! Kept because the shape is right if MCP is wired in later, and documented so
//! its presence is not read as evidence that it already is.

use eevee_actions::{
    ApprovalRequirement, IdempotencyBehavior, InterruptionPolicy, ToolAuditBehavior,
    ToolAvailability, ToolCall, ToolDescriptor, ToolResult, ToolRetryPolicy, ToolRisk,
    ToolVerificationMethod,
};
use serde::Deserialize;

#[derive(Clone, Debug, Deserialize)]
pub struct ServerConfig {
    pub name: String,
    pub transport: ServerTransport,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServerTransport {
    Stdio {
        command: String,
        args: Vec<String>,
    },
    Http {
        url: String,
        bearer_token_env: Option<String>,
    },
}

pub fn default_servers() -> Vec<ServerConfig> {
    let mut servers = vec![ServerConfig {
        name: "playwright".into(),
        transport: ServerTransport::Stdio {
            command: if cfg!(windows) {
                "npx.cmd".into()
            } else {
                "npx".into()
            },
            args: vec![
                "-y".into(),
                "@playwright/mcp@latest".into(),
                "--headless".into(),
            ],
        },
    }];
    // Buffer was mounted here until 2026-08-11 and is DEPRECATED — deliberately
    // not replaced by a commented-out line to be flipped back on.
    //
    // It was the only delivery path the channel had, and it was retired for
    // cause: a 15-minute poll spent its rate limit (roughly 1,500-2,400 API
    // requests a day to publish eight videos), it answered with a 429 carrying
    // an 8.5-hour `Retry-After`, and it had silently failed to deliver three
    // posts in three days while reporting them published. Both channels now
    // publish direct — YouTube through the YouTube Data API (`rf/publish.py`,
    // token at `apps/rankforge/credentials/token.json`) and TikTok through its
    // own connector.
    //
    // Leaving it mounted would hand every agent a tool that still authenticates
    // and still accepts posts, which is the shape of mistake that puts a video
    // on a channel twice. `BUFFER_API_KEY` remains in the Keychain under the
    // retired `com.friday.desktop` name; nothing reads it any more.
    for (name, url, token) in [
        ("github", "https://api.githubcopilot.com/mcp/", "GITHUB_PAT"),
        (
            "cloudflare",
            "https://mcp.cloudflare.com/mcp",
            "CLOUDFLARE_API_TOKEN",
        ),
        (
            "stripe",
            "https://mcp.stripe.com/",
            "STRIPE_RESTRICTED_API_KEY",
        ),
    ] {
        if std::env::var(token).is_ok() {
            servers.push(ServerConfig {
                name: name.into(),
                transport: ServerTransport::Http {
                    url: url.into(),
                    bearer_token_env: Some(token.into()),
                },
            });
        }
    }
    if let Ok(raw) = std::env::var("EEVEE_MCP_SERVERS_JSON") {
        match serde_json::from_str::<Vec<ServerConfig>>(&raw) {
            Ok(custom) => servers.extend(custom),
            Err(error) => eprintln!("[mcp] invalid custom server configuration: {error}"),
        }
    }
    servers
}

pub struct McpHost {
    configs: Vec<ServerConfig>,
    client: reqwest::Client,
}

impl McpHost {
    pub async fn start(configs: Vec<ServerConfig>) -> Self {
        Self {
            configs,
            client: reqwest::Client::new(),
        }
    }
    pub async fn server_status(&self) -> Vec<(String, bool)> {
        let mut status = vec![("fetch".into(), true)];
        status.extend(
            self.configs
                .iter()
                .map(|config| (config.name.clone(), false)),
        );
        status
    }
    pub async fn list_tools(&self) -> Vec<ToolDescriptor> {
        vec![ToolDescriptor {
            id: "eevee.web.fetch".into(),
            version: "1.0.0".into(),
            name: "fetch__get".into(),
            description: "Read one public HTTP or HTTPS resource without changing it".into(),
            input_schema: serde_json::json!({
                "type": "object", "additionalProperties": false,
                "properties": { "url": { "type": "string" } }, "required": ["url"]
            }),
            output_schema: serde_json::json!({
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "status": {"type": "integer"},
                    "body": {"type": "string"}
                },
                "required": ["status", "body"]
            }),
            server: "fetch".into(),
            permission_scope: "public_web:read".into(),
            risk: ToolRisk::ReadOnly,
            approval_requirement: ApprovalRequirement::Never,
            idempotency: IdempotencyBehavior::Natural,
            timeout_ms: 20_000,
            retry_policy: ToolRetryPolicy {
                max_attempts: 2,
                backoff_ms: 500,
                requires_material_change: true,
                retryable_failure_codes: vec!["network_changed".into()],
            },
            verification: ToolVerificationMethod::ProviderReceipt {
                required_field: "status".into(),
                // Any non-empty value. An MCP receipt field is an identifier,
                // not a report of which outcome occurred.
                confirming_values: Vec::new(),
            },
            audit_behavior: ToolAuditBehavior::MetadataOnly,
            availability: ToolAvailability::Available,
            required_credentials: Vec::new(),
            required_dependencies: Vec::new(),
            interruption_policy: InterruptionPolicy::VerifyBeforeResume,
        }]
    }
    pub async fn call_tool(&self, call: &ToolCall) -> ToolResult {
        if call.name != "fetch__get" {
            return ToolResult::error(&call.id, format!("MCP tool '{}' is not active", call.name));
        }
        let Some(url) = call
            .arguments
            .get("url")
            .and_then(serde_json::Value::as_str)
        else {
            return ToolResult::error(&call.id, "fetch__get requires url");
        };
        if !(url.starts_with("https://") || url.starts_with("http://")) {
            return ToolResult::error(&call.id, "Only HTTP and HTTPS URLs are allowed");
        }
        match self
            .client
            .get(url)
            .timeout(std::time::Duration::from_secs(20))
            .send()
            .await
        {
            Ok(response) => match response.text().await {
                Ok(text) => {
                    ToolResult::ok(&call.id, text.chars().take(100_000).collect::<String>())
                }
                Err(error) => ToolResult::error(&call.id, error.to_string()),
            },
            Err(error) => ToolResult::error(&call.id, error.to_string()),
        }
    }
    pub async fn shutdown(&self) {}
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn exposes_only_project_neutral_builtin_tool() {
        let host = McpHost::start(Vec::new()).await;
        assert_eq!(host.list_tools().await[0].name, "fetch__get");
    }
}
