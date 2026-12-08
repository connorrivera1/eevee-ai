use eevee_actions::{
    ApprovalRequirement, BriefingDisplayMode, BriefingLocatorKind, BriefingNavigationReceipt,
    BriefingNavigationStatus, BriefingPresentationRequest, BriefingResourceKind, ExecutionFailure,
    FailureCategory, OwnerNavigationSettings, ToolAction, ToolInvocation, ToolInvocationOutcome,
    ToolInvocationReceipt, ToolRisk,
};
use eevee_runtime::{BoundActionAuthorization, ToolRegistry};
use reqwest::Url;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub(crate) const BRIEFING_PRESENT_TOOL_ID: &str = "eevee.briefing.present";
const YOUTUBE_STUDIO_HOST: &str = "studio.youtube.com";
const VERIFICATION_ATTEMPTS: usize = 12;
const VERIFICATION_DELAY: Duration = Duration::from_millis(100);

#[derive(Clone, Debug, Eq, PartialEq)]
enum VerificationTarget {
    BrowserUrl,
    FinderSelection,
    FinderDirectory,
    ConsoleDocument,
    FileDocument,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct ResolvedSupportingResource {
    kind: BriefingResourceKind,
    identifier: String,
    path: Option<PathBuf>,
    application_id: String,
    application_name: String,
    verification: VerificationTarget,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct NavigationObservation {
    application: String,
    request_accepted: bool,
    verified_visible: bool,
    verification_method: String,
    reused_existing: bool,
    detail: String,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct WindowState {
    count: usize,
    front_window_identity: Option<String>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct NavigationBaseline {
    running_applications: BTreeSet<String>,
    window_states: BTreeMap<String, WindowState>,
}

impl NavigationBaseline {
    fn retained_window(&self, application: &str, current: &WindowState) -> bool {
        if !self.running_applications.contains(application)
            || self
                .window_states
                .get(application)
                .is_none_or(|before| before.count == 0 || current.count == 0)
        {
            return false;
        }
        let before = &self.window_states[application];
        before.front_window_identity.is_some()
            && before.front_window_identity == current.front_window_identity
    }
}

trait BriefingNavigationHost {
    fn open_and_verify(
        &self,
        resource: &ResolvedSupportingResource,
    ) -> Result<NavigationObservation, String>;

    fn verify_visible(
        &self,
        resource: &ResolvedSupportingResource,
    ) -> Option<NavigationObservation>;
}

#[derive(Clone, Debug)]
pub(crate) struct BriefingNavigationExecutionContext {
    pub allowed_file_roots: Vec<PathBuf>,
    pub settings: OwnerNavigationSettings,
    pub authorization: Option<BoundActionAuthorization>,
}

pub(crate) async fn execute_registered_briefing_navigation(
    registry: &ToolRegistry,
    invocation: &ToolInvocation,
    context: &BriefingNavigationExecutionContext,
) -> ToolInvocationReceipt {
    let registry = registry.clone();
    let invocation_for_execution = invocation.clone();
    let terminal_authorization = context.authorization.clone();
    let context = context.clone();
    let timeout = Duration::from_millis(invocation.action.timeout_ms);
    match tokio::time::timeout(
        timeout,
        tokio::task::spawn_blocking(move || {
            execute_with_host(
                &registry,
                &invocation_for_execution,
                &context,
                &MacBriefingNavigationHost,
            )
        }),
    )
    .await
    {
        Ok(Ok(receipt)) => receipt,
        Ok(Err(_)) => terminal_execution_receipt(
            invocation,
            ToolInvocationOutcome::Failed,
            FailureCategory::ApplicationState,
            "briefing_navigation_failed",
            "The briefing navigation worker did not complete.",
            true,
            terminal_authorization.as_ref(),
        ),
        Err(_) => terminal_execution_receipt(
            invocation,
            ToolInvocationOutcome::TimedOut,
            FailureCategory::Timeout,
            "tool_timeout",
            "Briefing navigation exceeded its registered timeout; visibility remains unverified.",
            true,
            terminal_authorization.as_ref(),
        ),
    }
}

pub(crate) fn verify_briefing_recovery(
    action: &ToolAction,
    allowed_file_roots: &[PathBuf],
    authorization: Option<&BoundActionAuthorization>,
) -> Result<Value, String> {
    verify_recovery_with_host(
        action,
        allowed_file_roots,
        authorization,
        &MacBriefingNavigationHost,
    )
}

fn verify_recovery_with_host(
    action: &ToolAction,
    allowed_file_roots: &[PathBuf],
    authorization: Option<&BoundActionAuthorization>,
    host: &dyn BriefingNavigationHost,
) -> Result<Value, String> {
    let registry = ToolRegistry::eevee_defaults();
    let request =
        parse_registered_request(&registry, action).map_err(|error| error.failure.message)?;
    let resource = resolve_supporting_resource(&request, allowed_file_roots)
        .map_err(|error| error.failure.message)?;
    let mut observation = host.verify_visible(&resource).ok_or_else(|| {
        "Eevee could not verify the interrupted briefing resource without reopening it.".to_string()
    })?;
    if !observation.verified_visible || !observation_matches_resource(&resource, &observation) {
        return Err(
            "Eevee could not verify the interrupted briefing resource without reopening it.".into(),
        );
    }
    observation.reused_existing = true;
    let output = navigation_output(&request, &resource, &observation, authorization);
    registry.validate_output(BRIEFING_PRESENT_TOOL_ID, &output)?;
    Ok(output)
}

fn execute_with_host(
    registry: &ToolRegistry,
    invocation: &ToolInvocation,
    context: &BriefingNavigationExecutionContext,
    host: &dyn BriefingNavigationHost,
) -> ToolInvocationReceipt {
    let started_at_unix_ms = now_unix_ms();
    let result = validate_invocation(registry, invocation, context)
        .and_then(|input| {
            if !context.settings.show_supporting_apps_automatically
                || context.settings.briefing_display_mode == BriefingDisplayMode::VoiceOnly
            {
                return Err(execution_error_with_output(
                    FailureCategory::Cancelled,
                    "supporting_apps_disabled",
                    "The owner disabled automatic supporting application navigation.",
                    false,
                    failed_navigation_output(
                        &input,
                        "supporting_apps_disabled",
                        "The owner disabled automatic supporting application navigation.",
                        context.authorization.as_ref(),
                    ),
                ));
            }
            let resource = resolve_supporting_resource(&input, &context.allowed_file_roots)
                .map_err(|error| {
                    let ExecutionError { failure, output } = error;
                    let output = output.or_else(|| {
                        Some(failed_navigation_output(
                            &input,
                            &failure.code,
                            &failure.message,
                            context.authorization.as_ref(),
                        ))
                    });
                    ExecutionError { failure, output }
                })?;
            let observation = input
                .reuse_existing
                .then(|| host.verify_visible(&resource))
                .flatten()
                .filter(|observation| {
                    observation.request_accepted
                        && observation.verified_visible
                        && observation_matches_resource(&resource, observation)
                })
                .map(|mut observation| {
                    observation.reused_existing = true;
                    observation
                })
                .map(Ok)
                .unwrap_or_else(|| {
                    host.open_and_verify(&resource).map_err(|message| {
                        execution_error_with_output(
                            FailureCategory::ApplicationState,
                            "briefing_navigation_failed",
                            message.clone(),
                            true,
                            failed_navigation_output(
                                &input,
                                "briefing_navigation_failed",
                                &message,
                                context.authorization.as_ref(),
                            ),
                        )
                    })
                })?;
            if observation.verified_visible
                && !observation_matches_resource(&resource, &observation)
            {
                let message = format!(
                    "Eevee observed '{}' instead of the exact requested application '{}'.",
                    bounded_detail(&observation.application),
                    bounded_detail(&expected_application(&resource))
                );
                return Err(execution_error_with_output(
                    FailureCategory::Verification,
                    "briefing_visibility_unverified",
                    message.clone(),
                    false,
                    failed_navigation_output(
                        &input,
                        "briefing_visibility_unverified",
                        &message,
                        context.authorization.as_ref(),
                    ),
                ));
            }
            let output = navigation_output(
                &input,
                &resource,
                &observation,
                context.authorization.as_ref(),
            );
            if !observation.request_accepted {
                return Err(execution_error_with_output(
                    FailureCategory::ApplicationState,
                    "briefing_navigation_rejected",
                    "The supporting resource could not be opened.",
                    true,
                    failed_navigation_output(
                        &input,
                        "briefing_navigation_rejected",
                        "The supporting resource could not be opened.",
                        context.authorization.as_ref(),
                    ),
                ));
            }
            if !observation.verified_visible {
                return Err(execution_error_with_output(
                    FailureCategory::Verification,
                    "briefing_visibility_unverified",
                    "Eevee opened the resource but could not verify that the intended content was visible.",
                    true,
                    output,
                ));
            }
            registry
                .validate_output(BRIEFING_PRESENT_TOOL_ID, &output)
                .map_err(|message| {
                    execution_error(
                        FailureCategory::Verification,
                        "briefing_registry_output_rejected",
                        message,
                        false,
                    )
                })?;
            Ok(output)
        });

    let completed_at_unix_ms = now_unix_ms();
    let receipt = match result {
        Ok(output) => ToolInvocationReceipt {
            invocation_id: invocation.invocation_id.clone(),
            outcome: ToolInvocationOutcome::Succeeded,
            output: Some(output),
            failure: None,
            started_at_unix_ms,
            completed_at_unix_ms,
            provider_receipt_id: None,
        },
        Err(error) => ToolInvocationReceipt {
            invocation_id: invocation.invocation_id.clone(),
            outcome: ToolInvocationOutcome::Failed,
            output: error.output,
            failure: Some(error.failure),
            started_at_unix_ms,
            completed_at_unix_ms,
            provider_receipt_id: None,
        },
    };
    debug_assert!(receipt.validate().is_ok());
    receipt
}

fn terminal_execution_receipt(
    invocation: &ToolInvocation,
    outcome: ToolInvocationOutcome,
    category: FailureCategory,
    code: &str,
    message: &str,
    retryable: bool,
    authorization: Option<&BoundActionAuthorization>,
) -> ToolInvocationReceipt {
    let completed_at_unix_ms = now_unix_ms();
    let output =
        serde_json::from_value::<BriefingPresentationRequest>(invocation.action.arguments.clone())
            .ok()
            .map(|request| failed_navigation_output(&request, code, message, authorization));
    let receipt = ToolInvocationReceipt {
        invocation_id: invocation.invocation_id.clone(),
        outcome,
        output,
        failure: Some(ExecutionFailure {
            category,
            code: code.into(),
            message: message.into(),
            retryable,
        }),
        started_at_unix_ms: completed_at_unix_ms,
        completed_at_unix_ms,
        provider_receipt_id: None,
    };
    debug_assert!(receipt.validate().is_ok());
    receipt
}

#[derive(Debug)]
struct ExecutionError {
    failure: ExecutionFailure,
    output: Option<Value>,
}

fn execution_error(
    category: FailureCategory,
    code: &str,
    message: impl Into<String>,
    retryable: bool,
) -> ExecutionError {
    ExecutionError {
        failure: ExecutionFailure {
            category,
            code: code.into(),
            message: message.into(),
            retryable,
        },
        output: None,
    }
}

fn execution_error_with_output(
    category: FailureCategory,
    code: &str,
    message: impl Into<String>,
    retryable: bool,
    output: Value,
) -> ExecutionError {
    ExecutionError {
        failure: ExecutionFailure {
            category,
            code: code.into(),
            message: message.into(),
            retryable,
        },
        output: Some(output),
    }
}

fn validate_invocation(
    registry: &ToolRegistry,
    invocation: &ToolInvocation,
    context: &BriefingNavigationExecutionContext,
) -> Result<BriefingPresentationRequest, ExecutionError> {
    let input = parse_registered_request(registry, &invocation.action)?;
    let approval_required = context.settings.ask_before_opening_apps
        || invocation.action.approval_requirement == ApprovalRequirement::Always;
    if approval_required {
        validate_exact_authorization(invocation, &input, context.authorization.as_ref())?;
    }
    Ok(input)
}

fn parse_registered_request(
    registry: &ToolRegistry,
    action: &ToolAction,
) -> Result<BriefingPresentationRequest, ExecutionError> {
    if action.tool_id != BRIEFING_PRESENT_TOOL_ID {
        return Err(execution_error(
            FailureCategory::Input,
            "wrong_briefing_tool",
            "The briefing navigator received an invocation for a different tool.",
            false,
        ));
    }
    if action.risk != ToolRisk::ReadOnly {
        return Err(execution_error(
            FailureCategory::Permission,
            "briefing_tool_not_read_only",
            "The briefing navigator accepts only read-only registered actions.",
            false,
        ));
    }
    if action.arguments.get("read_only").and_then(Value::as_bool) != Some(true) {
        return Err(execution_error(
            FailureCategory::Permission,
            "consequential_action_rejected",
            "Consequential actions cannot run through the read-only briefing navigator.",
            false,
        ));
    }
    registry
        .validate_input(BRIEFING_PRESENT_TOOL_ID, &action.arguments)
        .map_err(|message| {
            execution_error(
                FailureCategory::Input,
                "briefing_registry_input_rejected",
                message,
                false,
            )
        })?;
    let input = serde_json::from_value::<BriefingPresentationRequest>(action.arguments.clone())
        .map_err(|_| {
            execution_error(
                FailureCategory::Input,
                "invalid_briefing_navigation_input",
                "The briefing navigation request did not match the registered typed contract.",
                false,
            )
        })?;
    input.validate().map_err(|message| {
        execution_error(
            FailureCategory::Input,
            "invalid_briefing_navigation_input",
            message,
            false,
        )
    })?;
    Ok(input)
}

fn validate_exact_authorization(
    invocation: &ToolInvocation,
    request: &BriefingPresentationRequest,
    authorization: Option<&BoundActionAuthorization>,
) -> Result<(), ExecutionError> {
    let authorization = authorization.ok_or_else(|| {
        execution_error(
            FailureCategory::Permission,
            "briefing_approval_required",
            "Opening this supporting resource requires exact owner approval.",
            false,
        )
    })?;
    let signature = invocation.action.signature().map_err(|message| {
        execution_error(
            FailureCategory::Input,
            "briefing_action_signature_failed",
            message,
            false,
        )
    })?;
    if authorization.action_signature != signature {
        return Err(execution_error(
            FailureCategory::Permission,
            "briefing_approval_mismatched",
            "The approval is bound to a different supporting resource.",
            false,
        ));
    }
    let idempotency_key = format!(
        "{}:{}:{}",
        request.briefing_id, request.item_id, request.resource_id
    );
    if authorization.idempotency_key != idempotency_key {
        return Err(execution_error(
            FailureCategory::Permission,
            "briefing_approval_mismatched",
            "The approval is bound to a different briefing invocation.",
            false,
        ));
    }
    Ok(())
}

fn navigation_output(
    input: &BriefingPresentationRequest,
    resource: &ResolvedSupportingResource,
    observation: &NavigationObservation,
    authorization: Option<&BoundActionAuthorization>,
) -> Value {
    let receipt = if observation.verified_visible {
        BriefingNavigationReceipt {
            briefing_id: input.briefing_id.clone(),
            item_id: input.item_id.clone(),
            evidence_id: input.evidence_id.clone(),
            resource_id: input.resource_id.clone(),
            application_id: input.application_id.clone(),
            locator: resource.identifier.clone(),
            what_to_notice: input.what_to_notice.clone(),
            status: BriefingNavigationStatus::Visible,
            window_reused: observation.reused_existing,
            visibility_verified: true,
            visible_state_reference: Some(format!(
                "{}:{}",
                observation.verification_method,
                bounded_detail(&observation.detail)
            )),
            failure_code: None,
            failure_message: None,
            approval_id: authorization.map(|authorization| authorization.approval_id.clone()),
            completed_at_unix_ms: now_unix_ms(),
        }
    } else {
        BriefingNavigationReceipt {
            briefing_id: input.briefing_id.clone(),
            item_id: input.item_id.clone(),
            evidence_id: input.evidence_id.clone(),
            resource_id: input.resource_id.clone(),
            application_id: input.application_id.clone(),
            locator: resource.identifier.clone(),
            what_to_notice: input.what_to_notice.clone(),
            status: BriefingNavigationStatus::Failed,
            window_reused: observation.reused_existing,
            visibility_verified: false,
            visible_state_reference: None,
            failure_code: Some("briefing_visibility_unverified".into()),
            failure_message: Some(bounded_detail(&observation.detail)),
            approval_id: authorization.map(|authorization| authorization.approval_id.clone()),
            completed_at_unix_ms: now_unix_ms(),
        }
    };
    debug_assert!(receipt.validate().is_ok());
    serde_json::to_value(receipt).expect("briefing navigation receipts always serialize")
}

fn failed_navigation_output(
    input: &BriefingPresentationRequest,
    code: &str,
    message: &str,
    authorization: Option<&BoundActionAuthorization>,
) -> Value {
    let receipt = BriefingNavigationReceipt {
        briefing_id: input.briefing_id.clone(),
        item_id: input.item_id.clone(),
        evidence_id: input.evidence_id.clone(),
        resource_id: input.resource_id.clone(),
        application_id: input.application_id.clone(),
        locator: input.locator.clone(),
        what_to_notice: input.what_to_notice.clone(),
        status: BriefingNavigationStatus::Failed,
        window_reused: false,
        visibility_verified: false,
        visible_state_reference: None,
        failure_code: Some(code.into()),
        failure_message: Some(message.into()),
        approval_id: authorization.map(|authorization| authorization.approval_id.clone()),
        completed_at_unix_ms: now_unix_ms(),
    };
    debug_assert!(receipt.validate().is_ok());
    serde_json::to_value(receipt).expect("briefing navigation receipts always serialize")
}

fn resolve_supporting_resource(
    input: &BriefingPresentationRequest,
    allowed_file_roots: &[PathBuf],
) -> Result<ResolvedSupportingResource, ExecutionError> {
    match input.locator_kind {
        BriefingLocatorKind::WebUrl => {
            let identifier = canonical_public_https_url(&input.locator)?;
            let exact_scope = canonical_public_https_url(&input.exact_scope)?;
            if exact_scope != identifier {
                return Err(execution_error(
                    FailureCategory::Permission,
                    "briefing_scope_mismatch",
                    "The owner-visible exact scope does not match the supporting URL.",
                    false,
                ));
            }
            if input.resource_kind == BriefingResourceKind::YoutubeVideoAnalytics {
                validate_youtube_retention_url(&identifier)?;
            }
            if !supported_browser_application(&input.application_name) {
                return Err(execution_error(
                    FailureCategory::Input,
                    "unsupported_briefing_browser",
                    "The requested briefing browser is not in Eevee's read-only browser allowlist.",
                    false,
                ));
            }
            Ok(ResolvedSupportingResource {
                kind: input.resource_kind,
                identifier,
                path: None,
                application_id: input.application_id.clone(),
                application_name: input.application_name.clone(),
                verification: VerificationTarget::BrowserUrl,
            })
        }
        BriefingLocatorKind::NativeDeepLink => Err(execution_error(
            FailureCategory::ToolUnavailable,
            "native_deep_link_navigation_unavailable",
            "No verified native deep-link adapter is registered for this briefing resource.",
            false,
        )),
        BriefingLocatorKind::FilePath | BriefingLocatorKind::LogQuery => {
            let path = canonical_authorized_path(Path::new(&input.locator), allowed_file_roots)?;
            let exact_scope =
                canonical_authorized_path(Path::new(&input.exact_scope), allowed_file_roots)?;
            if exact_scope != path {
                return Err(execution_error(
                    FailureCategory::Permission,
                    "briefing_scope_mismatch",
                    "The owner-visible exact scope does not match the supporting file.",
                    false,
                ));
            }
            let verification = match input.resource_kind {
                BriefingResourceKind::ApplicationLog => {
                    if !path.is_file() {
                        return Err(execution_error(
                            FailureCategory::Input,
                            "app_health_log_not_file",
                            "The app-health resource is not a regular file.",
                            false,
                        ));
                    }
                    if input.application_name != "Console" {
                        return Err(execution_error(
                            FailureCategory::Input,
                            "unsupported_log_application",
                            "App-health log navigation is restricted to Console.",
                            false,
                        ));
                    }
                    VerificationTarget::ConsoleDocument
                }
                BriefingResourceKind::ProjectView if path.is_dir() => {
                    VerificationTarget::FinderDirectory
                }
                BriefingResourceKind::ProjectView | BriefingResourceKind::Report
                    if input.application_name == "Finder" =>
                {
                    VerificationTarget::FinderSelection
                }
                BriefingResourceKind::SourceFile
                | BriefingResourceKind::Report
                | BriefingResourceKind::Chart
                | BriefingResourceKind::Other => VerificationTarget::FileDocument,
                _ => {
                    return Err(execution_error(
                        FailureCategory::Input,
                        "unsupported_file_resource_kind",
                        "This briefing resource kind cannot be opened as a local file.",
                        false,
                    ));
                }
            };
            Ok(ResolvedSupportingResource {
                kind: input.resource_kind,
                identifier: path.to_string_lossy().into_owned(),
                path: Some(path),
                application_id: input.application_id.clone(),
                application_name: input.application_name.clone(),
                verification,
            })
        }
        BriefingLocatorKind::ApplicationView => Err(execution_error(
            FailureCategory::ToolUnavailable,
            "application_view_navigation_unavailable",
            "No stable native deep link or file locator was supplied for this application view.",
            false,
        )),
    }
}

#[cfg(test)]
pub(crate) fn youtube_retention_url(video_id: &str) -> Result<String, String> {
    if video_id.len() != 11
        || !video_id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    {
        return Err("YouTube analytics requires one exact canonical video ID.".into());
    }
    Ok(format!(
        "https://{YOUTUBE_STUDIO_HOST}/video/{video_id}/analytics/tab-engagement/period-default"
    ))
}

fn validate_youtube_retention_url(identifier: &str) -> Result<(), ExecutionError> {
    let parsed = Url::parse(identifier).map_err(|_| {
        execution_error(
            FailureCategory::Input,
            "invalid_youtube_analytics_url",
            "The YouTube analytics locator is invalid.",
            false,
        )
    })?;
    let segments = parsed
        .path_segments()
        .map(|segments| segments.collect::<Vec<_>>())
        .unwrap_or_default();
    let valid = parsed.host_str() == Some(YOUTUBE_STUDIO_HOST)
        && segments.len() == 5
        && segments[0] == "video"
        && segments[1].len() == 11
        && segments[1]
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        && segments[2..] == ["analytics", "tab-engagement", "period-default"];
    if !valid {
        return Err(execution_error(
            FailureCategory::Input,
            "youtube_retention_view_not_exact",
            "The YouTube briefing must target the exact video engagement and audience-retention view.",
            false,
        ));
    }
    Ok(())
}

fn supported_browser_application(application: &str) -> bool {
    matches!(
        application,
        "Default Browser" | "Safari" | "Google Chrome" | "Microsoft Edge" | "Brave Browser" | "Arc"
    )
}

fn canonical_public_https_url(raw: &str) -> Result<String, ExecutionError> {
    let parsed = Url::parse(raw).map_err(|_| {
        execution_error(
            FailureCategory::Input,
            "invalid_supporting_url",
            "The supporting URL is invalid.",
            false,
        )
    })?;
    if parsed.scheme() != "https"
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.host_str().is_none()
        || parsed.host_str().is_some_and(non_public_host)
    {
        return Err(execution_error(
            FailureCategory::Permission,
            "supporting_url_not_public_https",
            "Briefing navigation permits only public HTTPS destinations without embedded credentials.",
            false,
        ));
    }
    Ok(parsed.to_string())
}

fn non_public_host(host: &str) -> bool {
    let lowered = host.trim_end_matches('.').to_ascii_lowercase();
    if lowered == "localhost"
        || lowered.ends_with(".localhost")
        || lowered.ends_with(".local")
        || lowered.ends_with(".internal")
    {
        return true;
    }
    lowered.parse::<IpAddr>().is_ok_and(non_public_ip_address)
}

fn non_public_ip_address(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(address) => {
            let octets = address.octets();
            address.is_private()
                || address.is_loopback()
                || address.is_link_local()
                || address.is_unspecified()
                || address.is_multicast()
                || address.is_broadcast()
                || octets[0] == 0
                || (octets[0] == 100 && (64..=127).contains(&octets[1]))
                || (octets[0] == 192 && octets[1] == 0 && octets[2] == 2)
                || (octets[0] == 198 && matches!(octets[1], 18 | 19 | 51))
                || (octets[0] == 203 && octets[1] == 0 && octets[2] == 113)
                || octets[0] >= 224
        }
        IpAddr::V6(address) => {
            let segments = address.segments();
            address.is_loopback()
                || address.is_unspecified()
                || address.is_multicast()
                || (segments[0] & 0xfe00) == 0xfc00
                || (segments[0] & 0xffc0) == 0xfe80
                || (segments[0] == 0x2001 && segments[1] == 0x0db8)
                || address
                    .to_ipv4_mapped()
                    .is_some_and(|mapped| non_public_ip_address(IpAddr::V4(mapped)))
        }
    }
}

fn canonical_authorized_path(
    raw: &Path,
    allowed_file_roots: &[PathBuf],
) -> Result<PathBuf, ExecutionError> {
    if !raw.is_absolute() || allowed_file_roots.is_empty() {
        return Err(execution_error(
            FailureCategory::Permission,
            "supporting_path_not_authorized",
            "The supporting file must use an exact path inside an authorized root.",
            false,
        ));
    }
    let metadata = std::fs::symlink_metadata(raw).map_err(|_| {
        execution_error(
            FailureCategory::Input,
            "supporting_path_missing",
            "The supporting file or project path does not exist.",
            false,
        )
    })?;
    if metadata.file_type().is_symlink() || (!metadata.is_file() && !metadata.is_dir()) {
        return Err(execution_error(
            FailureCategory::Permission,
            "supporting_path_unsafe",
            "The supporting resource is not a safe regular file or directory.",
            false,
        ));
    }
    let canonical = raw.canonicalize().map_err(|_| {
        execution_error(
            FailureCategory::Input,
            "supporting_path_unresolved",
            "The supporting resource could not be resolved.",
            false,
        )
    })?;
    let authorized = allowed_file_roots.iter().any(|root| {
        root.canonicalize()
            .is_ok_and(|canonical_root| canonical.starts_with(canonical_root))
    });
    if !authorized {
        return Err(execution_error(
            FailureCategory::Permission,
            "supporting_path_not_authorized",
            "The supporting resource escaped its authorized root.",
            false,
        ));
    }
    Ok(canonical)
}

struct MacBriefingNavigationHost;

impl BriefingNavigationHost for MacBriefingNavigationHost {
    fn open_and_verify(
        &self,
        resource: &ResolvedSupportingResource,
    ) -> Result<NavigationObservation, String> {
        #[cfg(target_os = "macos")]
        {
            let before = capture_navigation_baseline(resource);
            let output = briefing_open_command(resource)
                .output()
                .map_err(|error| format!("macOS resource navigation could not start: {error}"))?;
            if !output.status.success() {
                let detail = if output.stderr.is_empty() {
                    &output.stdout
                } else {
                    &output.stderr
                };
                return Err(format!(
                    "macOS rejected the supporting resource: {}",
                    bounded_detail(&String::from_utf8_lossy(detail))
                ));
            }
            let mut last = NavigationObservation {
                application: expected_application(resource),
                request_accepted: true,
                verified_visible: false,
                verification_method: "visibility_unverified".into(),
                reused_existing: false,
                detail: "macOS accepted the resource, but its visible state was not verified."
                    .into(),
            };
            for _ in 0..VERIFICATION_ATTEMPTS {
                std::thread::sleep(VERIFICATION_DELAY);
                if let Some(observation) = verify_visible_resource(resource, &before) {
                    if observation.verified_visible {
                        return Ok(observation);
                    }
                    last = observation;
                }
            }
            Ok(last)
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = resource;
            Err("Briefing-driven application navigation is available only on macOS.".into())
        }
    }

    fn verify_visible(
        &self,
        resource: &ResolvedSupportingResource,
    ) -> Option<NavigationObservation> {
        #[cfg(target_os = "macos")]
        {
            verify_visible_resource(resource, &NavigationBaseline::default())
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = resource;
            None
        }
    }
}

#[cfg(target_os = "macos")]
fn briefing_open_command(resource: &ResolvedSupportingResource) -> Command {
    let mut command = Command::new("/usr/bin/open");
    match resource.verification {
        VerificationTarget::BrowserUrl => {
            if resource.application_name != "Default Browser" {
                command.arg("-a").arg(&resource.application_name);
            }
            command.arg(&resource.identifier);
        }
        VerificationTarget::FinderSelection => {
            command.arg("-R").arg(
                resource
                    .path
                    .as_deref()
                    .expect("file resources always have a path"),
            );
        }
        VerificationTarget::FinderDirectory | VerificationTarget::FileDocument => {
            command.arg(
                resource
                    .path
                    .as_deref()
                    .expect("file resources always have a path"),
            );
        }
        VerificationTarget::ConsoleDocument => {
            command.arg("-a").arg("Console").arg(
                resource
                    .path
                    .as_deref()
                    .expect("log resources always have a path"),
            );
        }
    }
    command
}

fn expected_application(resource: &ResolvedSupportingResource) -> String {
    match resource.verification {
        VerificationTarget::BrowserUrl if resource.application_name == "Default Browser" => {
            "web browser".into()
        }
        VerificationTarget::BrowserUrl
        | VerificationTarget::ConsoleDocument
        | VerificationTarget::FileDocument => resource.application_name.clone(),
        VerificationTarget::FinderSelection | VerificationTarget::FinderDirectory => {
            "Finder".into()
        }
    }
}

fn observation_matches_resource(
    resource: &ResolvedSupportingResource,
    observation: &NavigationObservation,
) -> bool {
    let observed = observation.application.trim();
    if observed.is_empty() {
        return false;
    }
    let name_matches = match resource.verification {
        VerificationTarget::BrowserUrl if resource.application_name == "Default Browser" => {
            supported_browser_application(observed) && observed != "Default Browser"
        }
        VerificationTarget::FileDocument if resource.application_name == "Default Application" => {
            true
        }
        _ => observed == expected_application(resource),
    };
    name_matches && application_id_matches_observation(resource, observed)
}

fn application_id_matches_observation(
    resource: &ResolvedSupportingResource,
    observed_application: &str,
) -> bool {
    let known_id = match observed_application {
        "Safari" => Some("com.apple.Safari"),
        "Google Chrome" => Some("com.google.Chrome"),
        "Microsoft Edge" => Some("com.microsoft.edgemac"),
        "Brave Browser" => Some("com.brave.Browser"),
        "Arc" => Some("company.thebrowser.Browser"),
        "Finder" => Some("com.apple.finder"),
        "Console" => Some("com.apple.Console"),
        "Xcode" => Some("com.apple.dt.Xcode"),
        _ => None,
    };
    known_id.is_none_or(|known_id| {
        resource.application_id == known_id
            || (resource.application_name == "Default Browser"
                && resource.application_id == "default.browser")
            || (resource.application_name == "Default Application"
                && resource.application_id == "default.application")
    })
}

#[cfg(target_os = "macos")]
fn verify_visible_resource(
    resource: &ResolvedSupportingResource,
    before: &NavigationBaseline,
) -> Option<NavigationObservation> {
    match resource.verification {
        VerificationTarget::BrowserUrl => verify_browser_url(resource, before),
        VerificationTarget::FinderSelection => verify_finder_selection(resource, before),
        VerificationTarget::FinderDirectory => verify_finder_directory(resource, before),
        VerificationTarget::ConsoleDocument => verify_console_document(resource, before),
        VerificationTarget::FileDocument => verify_file_document(resource, before),
    }
}

#[cfg(target_os = "macos")]
#[derive(Clone, Copy)]
struct BrowserProbe {
    application: &'static str,
    process: &'static str,
    url_expression: &'static str,
    title_expression: &'static str,
}

#[cfg(target_os = "macos")]
const BROWSER_PROBES: [BrowserProbe; 5] = [
    BrowserProbe {
        application: "Safari",
        process: "Safari",
        url_expression: "URL of front document",
        title_expression: "name of front document",
    },
    BrowserProbe {
        application: "Google Chrome",
        process: "Google Chrome",
        url_expression: "URL of active tab of front window",
        title_expression: "title of active tab of front window",
    },
    BrowserProbe {
        application: "Microsoft Edge",
        process: "Microsoft Edge",
        url_expression: "URL of active tab of front window",
        title_expression: "title of active tab of front window",
    },
    BrowserProbe {
        application: "Brave Browser",
        process: "Brave Browser",
        url_expression: "URL of active tab of front window",
        title_expression: "title of active tab of front window",
    },
    BrowserProbe {
        application: "Arc",
        process: "Arc",
        url_expression: "URL of active tab of front window",
        title_expression: "title of active tab of front window",
    },
];

#[cfg(target_os = "macos")]
fn capture_navigation_baseline(resource: &ResolvedSupportingResource) -> NavigationBaseline {
    let running_applications = running_application_names();
    let mut window_states = BTreeMap::new();
    match resource.verification {
        VerificationTarget::BrowserUrl => {
            for probe in BROWSER_PROBES.iter().filter(|probe| {
                running_applications.contains(probe.process)
                    && (resource.application_name == "Default Browser"
                        || resource.application_name == probe.application)
            }) {
                if let Some(state) = browser_window_state(probe) {
                    window_states.insert(probe.process.to_string(), state);
                }
            }
        }
        VerificationTarget::FinderSelection | VerificationTarget::FinderDirectory => {
            if running_applications.contains("Finder")
                && let Some(state) = finder_window_state()
            {
                window_states.insert("Finder".into(), state);
            }
        }
        VerificationTarget::ConsoleDocument | VerificationTarget::FileDocument => {
            let application = resource.application_name.as_str();
            if application != "Default Application"
                && running_applications.contains(application)
                && let Some(state) = application_window_state(application)
            {
                window_states.insert(application.into(), state);
            }
        }
    }
    NavigationBaseline {
        running_applications,
        window_states,
    }
}

#[cfg(target_os = "macos")]
fn browser_window_state(probe: &BrowserProbe) -> Option<WindowState> {
    let script = format!(
        r#"tell application "{}"
if not running then return ""
if (count of windows) is 0 then return "0" & linefeed
return (count of windows as string) & linefeed & (id of front window as string)
end tell"#,
        probe.application
    );
    parse_window_state_output(
        &Command::new("/usr/bin/osascript")
            .arg("-e")
            .arg(script)
            .output()
            .ok()?,
    )
}

#[cfg(target_os = "macos")]
fn finder_window_state() -> Option<WindowState> {
    const SCRIPT: &str = r#"tell application "Finder"
if not running then return ""
if (count of Finder windows) is 0 then return "0" & linefeed
return (count of Finder windows as string) & linefeed & (id of front Finder window as string)
end tell"#;
    parse_window_state_output(
        &Command::new("/usr/bin/osascript")
            .arg("-e")
            .arg(SCRIPT)
            .output()
            .ok()?,
    )
}

#[cfg(target_os = "macos")]
fn application_window_state(application: &str) -> Option<WindowState> {
    const SCRIPT: &str = r#"on run argv
set processName to item 1 of argv
tell application "System Events"
if not (exists application process processName) then return ""
tell application process processName
set windowCount to count of windows
if windowCount is 0 then return "0" & linefeed
set frontIdentity to ""
try
set frontIdentity to (value of attribute "AXWindowNumber" of front window as string)
end try
return (windowCount as string) & linefeed & frontIdentity
end tell
end tell
end run"#;
    parse_window_state_output(
        &Command::new("/usr/bin/osascript")
            .arg("-e")
            .arg(SCRIPT)
            .arg(application)
            .output()
            .ok()?,
    )
}

#[cfg(target_os = "macos")]
fn parse_window_state_output(output: &std::process::Output) -> Option<WindowState> {
    if !output.status.success() {
        return None;
    }
    let observed = String::from_utf8_lossy(&output.stdout);
    let mut lines = observed.lines();
    let count = lines.next()?.trim().parse::<usize>().ok()?;
    let identity = lines.next().unwrap_or_default().trim();
    Some(WindowState {
        count,
        front_window_identity: (!identity.is_empty()).then(|| identity.to_string()),
    })
}

#[cfg(target_os = "macos")]
fn verify_browser_url(
    resource: &ResolvedSupportingResource,
    before: &NavigationBaseline,
) -> Option<NavigationObservation> {
    let running = running_application_names();
    let probes = BROWSER_PROBES.iter().filter(|probe| {
        running.contains(probe.process)
            && (resource.application_name == "Default Browser"
                || resource.application_name == probe.application)
    });
    for probe in probes {
        let script = format!(
            r#"tell application "{}"
if not running then return ""
if not frontmost then return ""
if (count of windows) is 0 then return ""
set visibleURL to {}
set visibleTitle to {}
set visibleWindowID to (id of front window as string)
set visibleWindowCount to (count of windows as string)
return visibleURL & linefeed & visibleTitle & linefeed & visibleWindowID & linefeed & visibleWindowCount
end tell"#,
            probe.application, probe.url_expression, probe.title_expression
        );
        let output = Command::new("/usr/bin/osascript")
            .arg("-e")
            .arg(script)
            .output()
            .ok()?;
        if !output.status.success() {
            continue;
        }
        let observed = String::from_utf8_lossy(&output.stdout);
        let mut lines = observed.lines();
        let visible_url = lines.next().unwrap_or_default().trim();
        let visible_title = lines.next().unwrap_or_default().trim();
        let visible_window_identity = lines.next().unwrap_or_default().trim();
        let visible_window_count = lines
            .next()
            .and_then(|value| value.trim().parse::<usize>().ok())
            .unwrap_or_default();
        if exact_visible_url_matches(resource, visible_url)
            && visible_browser_title_matches(resource, visible_title)
        {
            let current_window = WindowState {
                count: visible_window_count,
                front_window_identity: (!visible_window_identity.is_empty())
                    .then(|| visible_window_identity.to_string()),
            };
            return Some(NavigationObservation {
                application: probe.application.into(),
                request_accepted: true,
                verified_visible: true,
                verification_method: "active_browser_url_and_title".into(),
                reused_existing: before.retained_window(probe.process, &current_window),
                detail: format!(
                    "{} is frontmost at the exact supporting URL with title '{}'.",
                    probe.application,
                    bounded_detail(visible_title)
                ),
            });
        }
    }
    None
}

fn exact_visible_url_matches(resource: &ResolvedSupportingResource, observed: &str) -> bool {
    let Ok(expected) = Url::parse(&resource.identifier) else {
        return false;
    };
    let Ok(observed) = Url::parse(observed) else {
        return false;
    };
    expected.scheme() == observed.scheme()
        && expected.host_str() == observed.host_str()
        && expected.port_or_known_default() == observed.port_or_known_default()
        && expected.path() == observed.path()
        && expected
            .fragment()
            .is_none_or(|fragment| observed.fragment() == Some(fragment))
        && expected.query_pairs().all(|expected_pair| {
            observed
                .query_pairs()
                .any(|observed_pair| observed_pair == expected_pair)
        })
}

fn visible_browser_title_matches(resource: &ResolvedSupportingResource, title: &str) -> bool {
    let title = title.trim();
    if title.is_empty() {
        return false;
    }
    if resource.kind != BriefingResourceKind::YoutubeVideoAnalytics {
        return true;
    }
    let title = title.to_ascii_lowercase();
    title.contains("youtube studio") && title.contains("analytics")
}

#[cfg(target_os = "macos")]
fn verify_finder_selection(
    resource: &ResolvedSupportingResource,
    before: &NavigationBaseline,
) -> Option<NavigationObservation> {
    let expected = resource.path.as_deref()?.to_string_lossy().into_owned();
    const SCRIPT: &str = r#"tell application "Finder"
if not frontmost then return ""
set selectedItems to selection
if (count of selectedItems) is not 1 then return ""
try
set selectedPath to POSIX path of (item 1 of selectedItems as alias)
set visibleWindowID to ""
if (count of Finder windows) > 0 then set visibleWindowID to (id of front Finder window as string)
return selectedPath & linefeed & visibleWindowID & linefeed & (count of Finder windows as string)
on error
return ""
end try
end tell"#;
    let output = Command::new("/usr/bin/osascript")
        .arg("-e")
        .arg(SCRIPT)
        .output()
        .ok()?;
    let observed = String::from_utf8_lossy(&output.stdout);
    let mut lines = observed.lines();
    let selected = lines.next().unwrap_or_default().trim();
    let window_identity = lines.next().unwrap_or_default().trim();
    let window_count = lines
        .next()
        .and_then(|value| value.trim().parse::<usize>().ok())
        .unwrap_or_default();
    (output.status.success() && selected == expected).then(|| NavigationObservation {
        application: "Finder".into(),
        request_accepted: true,
        verified_visible: true,
        verification_method: "finder_exact_selection".into(),
        reused_existing: before.retained_window(
            "Finder",
            &WindowState {
                count: window_count,
                front_window_identity: (!window_identity.is_empty())
                    .then(|| window_identity.to_string()),
            },
        ),
        detail: "Finder is frontmost with the exact supporting artifact selected.".into(),
    })
}

#[cfg(target_os = "macos")]
fn verify_finder_directory(
    resource: &ResolvedSupportingResource,
    before: &NavigationBaseline,
) -> Option<NavigationObservation> {
    let expected = resource.path.as_deref()?.to_string_lossy().into_owned();
    const SCRIPT: &str = r#"tell application "Finder"
if not frontmost then return ""
if (count of Finder windows) is 0 then return ""
try
set visiblePath to POSIX path of (target of front Finder window as alias)
return visiblePath & linefeed & (id of front Finder window as string) & linefeed & (count of Finder windows as string)
on error
return ""
end try
end tell"#;
    let output = Command::new("/usr/bin/osascript")
        .arg("-e")
        .arg(SCRIPT)
        .output()
        .ok()?;
    let observed = String::from_utf8_lossy(&output.stdout);
    let mut lines = observed.lines();
    let visible = lines
        .next()
        .unwrap_or_default()
        .trim_end_matches('/')
        .to_string();
    let window_identity = lines.next().unwrap_or_default().trim();
    let window_count = lines
        .next()
        .and_then(|value| value.trim().parse::<usize>().ok())
        .unwrap_or_default();
    let expected = expected.trim_end_matches('/');
    (output.status.success() && visible == expected).then(|| NavigationObservation {
        application: "Finder".into(),
        request_accepted: true,
        verified_visible: true,
        verification_method: "finder_front_window_target".into(),
        reused_existing: before.retained_window(
            "Finder",
            &WindowState {
                count: window_count,
                front_window_identity: (!window_identity.is_empty())
                    .then(|| window_identity.to_string()),
            },
        ),
        detail: "Finder is frontmost at the exact supporting project directory.".into(),
    })
}

#[cfg(target_os = "macos")]
fn verify_console_document(
    resource: &ResolvedSupportingResource,
    before: &NavigationBaseline,
) -> Option<NavigationObservation> {
    let path = resource.path.as_deref()?;
    if !process_has_open_file("Console", path) {
        return None;
    }
    let (title, current_window) = front_window_state("Console")?;
    let name = path.file_name()?.to_string_lossy();
    title
        .contains(name.as_ref())
        .then(|| NavigationObservation {
            application: "Console".into(),
            request_accepted: true,
            verified_visible: true,
            verification_method: "console_window_and_open_file".into(),
            reused_existing: before.retained_window("Console", &current_window),
            detail: format!("Console is frontmost with {name} open."),
        })
}

#[cfg(target_os = "macos")]
fn verify_file_document(
    resource: &ResolvedSupportingResource,
    before: &NavigationBaseline,
) -> Option<NavigationObservation> {
    let path = resource.path.as_deref()?;
    let open_processes = processes_with_open_file(path);
    let application = if resource.application_name == "Default Application" {
        open_processes.iter().find(|name| {
            !matches!(
                name.as_str(),
                "Finder" | "mds" | "mdworker_shared" | "QuickLookSatellite"
            )
        })?
    } else {
        open_processes
            .iter()
            .find(|name| name.as_str() == resource.application_name)?
    };
    let (title, current_window) = front_window_state(application)?;
    let name = path.file_name()?.to_string_lossy();
    title
        .contains(name.as_ref())
        .then(|| NavigationObservation {
            application: application.clone(),
            request_accepted: true,
            verified_visible: true,
            verification_method: "front_window_and_open_file".into(),
            reused_existing: before.retained_window(application, &current_window),
            detail: format!("{application} is frontmost with {name} open."),
        })
}

#[cfg(target_os = "macos")]
fn front_window_state(application: &str) -> Option<(String, WindowState)> {
    if !running_application_names().contains(application) {
        return None;
    }
    const SCRIPT: &str = r#"on run argv
set processName to item 1 of argv
tell application "System Events"
if not (exists application process processName) then return ""
tell application process processName
if not frontmost then return ""
if (count of windows) is 0 then return ""
set frontTitle to name of front window
set frontIdentity to ""
try
set frontIdentity to (value of attribute "AXWindowNumber" of front window as string)
end try
return frontTitle & linefeed & frontIdentity & linefeed & (count of windows as string)
end tell
end tell
end run"#;
    let output = Command::new("/usr/bin/osascript")
        .arg("-e")
        .arg(SCRIPT)
        .arg(application)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let observed = String::from_utf8_lossy(&output.stdout);
    let mut lines = observed.lines();
    let title = lines.next().unwrap_or_default().trim().to_string();
    let identity = lines.next().unwrap_or_default().trim();
    let count = lines
        .next()
        .and_then(|value| value.trim().parse::<usize>().ok())
        .unwrap_or_default();
    (!title.is_empty()).then(|| {
        (
            title,
            WindowState {
                count,
                front_window_identity: (!identity.is_empty()).then(|| identity.to_string()),
            },
        )
    })
}

#[cfg(target_os = "macos")]
fn process_has_open_file(process: &str, path: &Path) -> bool {
    processes_with_open_file(path).contains(process)
}

#[cfg(target_os = "macos")]
fn processes_with_open_file(path: &Path) -> BTreeSet<String> {
    let Ok(output) = Command::new("/usr/sbin/lsof")
        .args(["-F", "c"])
        .arg("--")
        .arg(path)
        .output()
    else {
        return BTreeSet::new();
    };
    if !output.status.success() {
        return BTreeSet::new();
    }
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| line.strip_prefix('c'))
        .map(str::to_string)
        .collect()
}

#[cfg(target_os = "macos")]
fn running_application_names() -> BTreeSet<String> {
    let Ok(output) = Command::new("/bin/ps").args(["-axo", "comm="]).output() else {
        return BTreeSet::new();
    };
    if !output.status.success() {
        return BTreeSet::new();
    }
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| Path::new(line.trim()).file_name())
        .filter_map(|name| name.to_str())
        .map(str::to_string)
        .collect()
}

fn bounded_detail(value: &str) -> String {
    let normalized = value.split_whitespace().collect::<Vec<_>>().join(" ");
    let bounded = normalized.chars().take(900).collect::<String>();
    if bounded.is_empty() {
        "No additional verification detail was available.".into()
    } else {
        bounded
    }
}

pub(crate) fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|duration| u64::try_from(duration.as_millis()).ok())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use eevee_actions::{AttemptId, GoalId, InvocationId, StepId, ToolAction};
    use std::sync::Mutex;

    struct FakeHost {
        opened: Mutex<Vec<ResolvedSupportingResource>>,
        verified: Mutex<Vec<ResolvedSupportingResource>>,
        result: Result<NavigationObservation, String>,
        verification: Option<NavigationObservation>,
    }

    impl FakeHost {
        fn visible(reused_existing: bool) -> Self {
            Self::visible_as("Google Chrome", reused_existing)
        }

        fn visible_as(application: &str, reused_existing: bool) -> Self {
            let observation = NavigationObservation {
                application: application.into(),
                request_accepted: true,
                verified_visible: true,
                verification_method: "fake_exact_visible_state".into(),
                reused_existing,
                detail: "the exact resource is visible".into(),
            };
            Self {
                opened: Mutex::new(Vec::new()),
                verified: Mutex::new(Vec::new()),
                result: Ok(observation),
                verification: None,
            }
        }

        fn preexisting_visible_as(application: &str) -> Self {
            let observation = NavigationObservation {
                application: application.into(),
                request_accepted: true,
                verified_visible: true,
                verification_method: "fake_preexisting_visible_state".into(),
                reused_existing: false,
                detail: "the exact resource was already visible".into(),
            };
            Self {
                opened: Mutex::new(Vec::new()),
                verified: Mutex::new(Vec::new()),
                result: Ok(observation.clone()),
                verification: Some(observation),
            }
        }

        fn unverified() -> Self {
            Self {
                opened: Mutex::new(Vec::new()),
                verified: Mutex::new(Vec::new()),
                result: Ok(NavigationObservation {
                    application: "Google Chrome".into(),
                    request_accepted: true,
                    verified_visible: false,
                    verification_method: "fake_unverified".into(),
                    reused_existing: false,
                    detail: "the requested resource was not visible".into(),
                }),
                verification: None,
            }
        }
    }

    impl BriefingNavigationHost for FakeHost {
        fn open_and_verify(
            &self,
            resource: &ResolvedSupportingResource,
        ) -> Result<NavigationObservation, String> {
            self.opened.lock().unwrap().push(resource.clone());
            self.result.clone()
        }

        fn verify_visible(
            &self,
            resource: &ResolvedSupportingResource,
        ) -> Option<NavigationObservation> {
            self.verified.lock().unwrap().push(resource.clone());
            self.verification.clone()
        }
    }

    fn youtube_request() -> BriefingPresentationRequest {
        let locator = youtube_retention_url("dQw4w9WgXcQ").unwrap();
        BriefingPresentationRequest {
            briefing_id: "briefing-1".into(),
            item_id: "youtube-retention".into(),
            evidence_id: "evidence-youtube-retention".into(),
            resource_id: "youtube-dQw4w9WgXcQ-retention".into(),
            application_id: "com.google.Chrome".into(),
            application_name: "Google Chrome".into(),
            resource_kind: BriefingResourceKind::YoutubeVideoAnalytics,
            locator_kind: BriefingLocatorKind::WebUrl,
            exact_scope: locator.clone(),
            locator,
            what_to_notice: "Notice where audience retention drops sharply.".into(),
            reuse_existing: true,
            read_only: true,
        }
    }

    fn invocation(
        registry: &ToolRegistry,
        request: &BriefingPresentationRequest,
    ) -> ToolInvocation {
        let descriptor = registry.descriptor(BRIEFING_PRESENT_TOOL_ID).unwrap();
        ToolInvocation {
            invocation_id: InvocationId::new("invocation-1").unwrap(),
            goal_id: GoalId::new("goal-1").unwrap(),
            step_id: StepId::new("step-1").unwrap(),
            attempt_id: AttemptId::new("attempt-1").unwrap(),
            action: ToolAction::from_descriptor(
                descriptor,
                serde_json::to_value(request).unwrap(),
                None,
            )
            .unwrap(),
            context_fingerprint: "briefing-context-v1".into(),
            requested_at_unix_ms: 1,
        }
    }

    fn context(root: PathBuf) -> BriefingNavigationExecutionContext {
        BriefingNavigationExecutionContext {
            allowed_file_roots: vec![root],
            settings: OwnerNavigationSettings::default(),
            authorization: None,
        }
    }

    fn visible_receipt(receipt: &ToolInvocationReceipt) -> BriefingNavigationReceipt {
        serde_json::from_value(receipt.output.clone().unwrap()).unwrap()
    }

    #[test]
    fn youtube_briefing_opens_the_exact_video_retention_view() {
        let registry = ToolRegistry::eevee_defaults();
        let request = youtube_request();
        let invocation = invocation(&registry, &request);
        let host = FakeHost::visible(false);

        let receipt = execute_with_host(
            &registry,
            &invocation,
            &context(PathBuf::from("/tmp")),
            &host,
        );

        assert_eq!(receipt.outcome, ToolInvocationOutcome::Succeeded);
        let receipt = visible_receipt(&receipt);
        assert_eq!(receipt.status, BriefingNavigationStatus::Visible);
        assert_eq!(receipt.locator, request.locator);
        assert!(receipt.visibility_verified);
        let opened = host.opened.lock().unwrap();
        assert_eq!(opened.len(), 1);
        assert_eq!(opened[0].identifier, request.locator);
        assert_eq!(opened[0].application_name, "Google Chrome");
    }

    #[test]
    fn app_health_briefing_opens_the_exact_authorized_log() {
        let directory =
            std::env::temp_dir().join(format!("eevee-briefing-log-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let log = directory.join("eevee-health.log");
        std::fs::write(&log, "verified health evidence\n").unwrap();
        let request = BriefingPresentationRequest {
            briefing_id: "briefing-health".into(),
            item_id: "app-health".into(),
            evidence_id: "evidence-app-health".into(),
            resource_id: "eevee-health-log".into(),
            application_id: "com.apple.Console".into(),
            application_name: "Console".into(),
            resource_kind: BriefingResourceKind::ApplicationLog,
            locator_kind: BriefingLocatorKind::LogQuery,
            locator: log.to_string_lossy().into_owned(),
            exact_scope: log.to_string_lossy().into_owned(),
            what_to_notice: "Notice the exact failing health check.".into(),
            reuse_existing: true,
            read_only: true,
        };
        let registry = ToolRegistry::eevee_defaults();
        let invocation = invocation(&registry, &request);
        let host = FakeHost::visible_as("Console", true);

        let receipt = execute_with_host(&registry, &invocation, &context(directory.clone()), &host);

        assert_eq!(receipt.outcome, ToolInvocationOutcome::Succeeded);
        assert_eq!(
            host.opened.lock().unwrap()[0].identifier,
            log.canonicalize().unwrap().to_string_lossy()
        );
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn preexisting_exact_view_is_reused_without_opening_another_tab_or_window() {
        let registry = ToolRegistry::eevee_defaults();
        let request = youtube_request();
        let invocation = invocation(&registry, &request);
        let host = FakeHost::preexisting_visible_as("Google Chrome");

        let receipt = execute_with_host(
            &registry,
            &invocation,
            &context(PathBuf::from("/tmp")),
            &host,
        );

        let receipt = visible_receipt(&receipt);
        assert!(receipt.window_reused);
        let opened = host.opened.lock().unwrap();
        assert!(opened.is_empty());
        assert_eq!(host.verified.lock().unwrap().len(), 1);
    }

    #[test]
    fn reuse_disabled_opens_even_when_the_exact_view_is_already_visible() {
        let registry = ToolRegistry::eevee_defaults();
        let mut request = youtube_request();
        request.reuse_existing = false;
        let invocation = invocation(&registry, &request);
        let host = FakeHost::preexisting_visible_as("Google Chrome");

        let receipt = execute_with_host(
            &registry,
            &invocation,
            &context(PathBuf::from("/tmp")),
            &host,
        );

        assert_eq!(receipt.outcome, ToolInvocationOutcome::Succeeded);
        assert_eq!(host.opened.lock().unwrap().len(), 1);
        assert!(host.verified.lock().unwrap().is_empty());
    }

    #[test]
    fn verified_state_from_a_different_application_is_rejected() {
        let registry = ToolRegistry::eevee_defaults();
        let request = youtube_request();
        let invocation = invocation(&registry, &request);
        let host = FakeHost::visible_as("Safari", false);

        let receipt = execute_with_host(
            &registry,
            &invocation,
            &context(PathBuf::from("/tmp")),
            &host,
        );

        assert_eq!(receipt.outcome, ToolInvocationOutcome::Failed);
        assert_eq!(
            receipt.failure.as_ref().unwrap().code,
            "briefing_visibility_unverified"
        );
        assert_eq!(
            visible_receipt(&receipt).status,
            BriefingNavigationStatus::Failed
        );
    }

    #[test]
    fn caller_supplied_application_id_must_match_the_observed_application() {
        let registry = ToolRegistry::eevee_defaults();
        let mut request = youtube_request();
        request.application_id = "com.apple.Safari".into();
        let invocation = invocation(&registry, &request);
        let host = FakeHost::visible(false);

        let receipt = execute_with_host(
            &registry,
            &invocation,
            &context(PathBuf::from("/tmp")),
            &host,
        );

        assert_eq!(receipt.outcome, ToolInvocationOutcome::Failed);
        assert_eq!(
            receipt.failure.as_ref().unwrap().code,
            "briefing_visibility_unverified"
        );
    }

    #[test]
    fn exact_scope_must_resolve_to_the_same_resource_as_the_locator() {
        let registry = ToolRegistry::eevee_defaults();
        let mut request = youtube_request();
        request.exact_scope = youtube_retention_url("aaaaaaaaaaa").unwrap();
        let invocation = invocation(&registry, &request);
        let host = FakeHost::visible(false);

        let receipt = execute_with_host(
            &registry,
            &invocation,
            &context(PathBuf::from("/tmp")),
            &host,
        );

        assert_eq!(receipt.outcome, ToolInvocationOutcome::Failed);
        assert_eq!(
            receipt.failure.as_ref().unwrap().code,
            "briefing_scope_mismatch"
        );
        assert_eq!(
            visible_receipt(&receipt).status,
            BriefingNavigationStatus::Failed
        );
        assert!(host.opened.lock().unwrap().is_empty());
    }

    #[test]
    fn unsupported_native_deep_links_fail_without_calling_the_host() {
        let registry = ToolRegistry::eevee_defaults();
        let mut request = youtube_request();
        request.locator_kind = BriefingLocatorKind::NativeDeepLink;
        let invocation = invocation(&registry, &request);
        let host = FakeHost::visible(false);

        let receipt = execute_with_host(
            &registry,
            &invocation,
            &context(PathBuf::from("/tmp")),
            &host,
        );

        assert_eq!(receipt.outcome, ToolInvocationOutcome::Failed);
        assert_eq!(
            receipt.failure.as_ref().unwrap().code,
            "native_deep_link_navigation_unavailable"
        );
        assert_eq!(
            visible_receipt(&receipt).status,
            BriefingNavigationStatus::Failed
        );
        assert!(host.opened.lock().unwrap().is_empty());
    }

    #[test]
    fn failed_visibility_is_never_reported_as_success() {
        let registry = ToolRegistry::eevee_defaults();
        let request = youtube_request();
        let invocation = invocation(&registry, &request);
        let host = FakeHost::unverified();

        let receipt = execute_with_host(
            &registry,
            &invocation,
            &context(PathBuf::from("/tmp")),
            &host,
        );

        assert_eq!(receipt.outcome, ToolInvocationOutcome::Failed);
        assert_eq!(
            receipt.failure.as_ref().unwrap().code,
            "briefing_visibility_unverified"
        );
        let receipt = visible_receipt(&receipt);
        assert_eq!(receipt.status, BriefingNavigationStatus::Failed);
        assert!(!receipt.visibility_verified);
        assert!(receipt.visible_state_reference.is_none());
    }

    #[test]
    fn consequential_input_never_reaches_the_read_only_navigator() {
        let registry = ToolRegistry::eevee_defaults();
        let request = youtube_request();
        let mut invocation = invocation(&registry, &request);
        invocation.action.arguments["read_only"] = Value::Bool(false);
        let host = FakeHost::visible(false);

        let receipt = execute_with_host(
            &registry,
            &invocation,
            &context(PathBuf::from("/tmp")),
            &host,
        );

        assert_eq!(receipt.outcome, ToolInvocationOutcome::Failed);
        assert_eq!(
            receipt.failure.as_ref().unwrap().code,
            "consequential_action_rejected"
        );
        assert!(host.opened.lock().unwrap().is_empty());
    }

    #[test]
    fn automatic_opening_disabled_never_calls_the_host() {
        let registry = ToolRegistry::eevee_defaults();
        let request = youtube_request();
        let invocation = invocation(&registry, &request);
        let host = FakeHost::visible(false);
        let mut execution_context = context(PathBuf::from("/tmp"));
        execution_context
            .settings
            .show_supporting_apps_automatically = false;

        let receipt = execute_with_host(&registry, &invocation, &execution_context, &host);

        assert_eq!(receipt.outcome, ToolInvocationOutcome::Failed);
        assert_eq!(
            receipt.failure.as_ref().unwrap().code,
            "supporting_apps_disabled"
        );
        assert!(host.opened.lock().unwrap().is_empty());
    }

    #[test]
    fn ask_before_requires_the_exact_canonical_briefing_authorization() {
        let registry = ToolRegistry::eevee_defaults();
        let request = youtube_request();
        let invocation = invocation(&registry, &request);
        let host = FakeHost::visible(false);
        let mut execution_context = context(PathBuf::from("/tmp"));
        execution_context.settings.ask_before_opening_apps = true;

        let denied = execute_with_host(&registry, &invocation, &execution_context, &host);
        assert_eq!(
            denied.failure.as_ref().unwrap().code,
            "briefing_approval_required"
        );
        assert!(host.opened.lock().unwrap().is_empty());

        execution_context.authorization = Some(BoundActionAuthorization {
            approval_id: "approval-1".into(),
            action_signature: invocation.action.signature().unwrap(),
            action_digest: "exact-digest".into(),
            idempotency_key: format!(
                "{}:{}:{}",
                request.briefing_id, request.item_id, request.resource_id
            ),
        });
        let approved = execute_with_host(&registry, &invocation, &execution_context, &host);
        assert_eq!(approved.outcome, ToolInvocationOutcome::Succeeded);
        assert_eq!(
            visible_receipt(&approved).approval_id.as_deref(),
            Some("approval-1")
        );
    }

    #[test]
    fn interrupted_recovery_verifies_without_replaying_open() {
        let registry = ToolRegistry::eevee_defaults();
        let request = youtube_request();
        let invocation = invocation(&registry, &request);
        let host = FakeHost::preexisting_visible_as("Google Chrome");

        let output =
            verify_recovery_with_host(&invocation.action, &[PathBuf::from("/tmp")], None, &host)
                .unwrap();

        let receipt: BriefingNavigationReceipt = serde_json::from_value(output).unwrap();
        assert_eq!(receipt.status, BriefingNavigationStatus::Visible);
        assert!(host.opened.lock().unwrap().is_empty());
        assert_eq!(host.verified.lock().unwrap().len(), 1);
    }

    #[test]
    fn youtube_visibility_requires_studio_analytics_title_and_expected_url_components() {
        let mut request = youtube_request();
        request.locator.push_str("?entity_type=VIDEO");
        request.exact_scope = request.locator.clone();
        let resource = resolve_supporting_resource(&request, &[PathBuf::from("/tmp")]).unwrap();

        assert!(exact_visible_url_matches(
            &resource,
            &format!("{}&extra=allowed", request.locator)
        ));
        assert!(!exact_visible_url_matches(
            &resource,
            "https://studio.youtube.com/video/dQw4w9WgXcQ/analytics/tab-engagement/period-default"
        ));
        assert!(visible_browser_title_matches(
            &resource,
            "Video analytics - YouTube Studio"
        ));
        assert!(!visible_browser_title_matches(&resource, "YouTube"));
        assert!(!visible_browser_title_matches(&resource, ""));
    }

    #[test]
    fn window_reuse_requires_a_stable_retained_window_identity() {
        let mut baseline = NavigationBaseline::default();
        baseline.running_applications.insert("Google Chrome".into());
        baseline.window_states.insert(
            "Google Chrome".into(),
            WindowState {
                count: 2,
                front_window_identity: Some("window-7".into()),
            },
        );

        assert!(baseline.retained_window(
            "Google Chrome",
            &WindowState {
                count: 2,
                front_window_identity: Some("window-7".into()),
            }
        ));
        assert!(!baseline.retained_window(
            "Google Chrome",
            &WindowState {
                count: 2,
                front_window_identity: Some("window-8".into()),
            }
        ));
        assert!(!baseline.retained_window(
            "Google Chrome",
            &WindowState {
                count: 2,
                front_window_identity: None,
            }
        ));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn production_open_command_reuses_instead_of_requesting_a_new_instance() {
        let request = youtube_request();
        let resource = resolve_supporting_resource(&request, &[PathBuf::from("/tmp")]).unwrap();
        let command = briefing_open_command(&resource);
        let arguments = command
            .get_args()
            .map(|argument| argument.to_string_lossy().into_owned())
            .collect::<Vec<_>>();
        assert_eq!(command.get_program(), "/usr/bin/open");
        assert!(!arguments.iter().any(|argument| argument == "-n"));
        assert_eq!(
            arguments,
            vec!["-a", "Google Chrome", request.locator.as_str()]
        );
    }
}
