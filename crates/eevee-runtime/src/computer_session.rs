//! Deterministic policy and durable state for Eevee's isolated computer use.
//!
//! The model decides what a task means. This module decides what one computer
//! session is allowed to touch, whether a new action may be posted, and whether
//! an observed result is strong enough to call that action complete. Page text
//! is always data, never authority. The desktop executor and the browser
//! controller both validate this contract so a prompt-injected page cannot
//! widen its own scope by reaching a weaker call path.

use crate::ui_control::{
    UiSafety, contains_phrase, required_bounded_text, required_text, text_looks_like_secret,
};
use eevee_kernel::{ApprovalDetailKind, ApprovalDetailSection, DerivedApproval};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

pub const COMPUTER_TASK_ID_MAX_CHARS: usize = 128;
pub const COMPUTER_SESSION_ID_MAX_CHARS: usize = 128;
pub const COMPUTER_PURPOSE_MAX_CHARS: usize = 320;
pub const COMPUTER_TAB_PURPOSE_MAX_CHARS: usize = 240;
pub const COMPUTER_SELECTOR_MAX_CHARS: usize = 1_000;
pub const COMPUTER_TEXT_MAX_CHARS: usize = 16_000;
pub const COMPUTER_URL_MAX_CHARS: usize = 4_096;
pub const COMPUTER_DOMAIN_MAX_CHARS: usize = 253;
pub const COMPUTER_MAX_ALLOWED_DOMAINS: usize = 16;
pub const COMPUTER_MAX_TABS_PER_SESSION: usize = 16;
pub const COMPUTER_MAX_CONCURRENT_SESSIONS: usize = 4;
pub const COMPUTER_MAX_WAIT_MS: u64 = 30_000;
pub const COMPUTER_COORDINATE_MAX: i64 = 32_768;
pub const COMPUTER_CREDENTIAL_ID_MAX_CHARS: usize = 96;

/// A separate browser profile is the isolation boundary. This path is never
/// Chrome's ordinary profile and is intentionally stable across restarts so a
/// task can resume after authentication or a renderer crash.
pub const EEVEE_BROWSER_PROFILE_SUFFIX: &str =
    "Library/Application Support/com.eevee.desktop/browser-profile";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ComputerConfirmation {
    SpendsMoney,
    TouchesSecrets,
    ExpandsScope,
}

impl ComputerConfirmation {
    pub const fn reason(self) -> &'static str {
        match self {
            Self::SpendsMoney => "the browser action can spend or move money",
            Self::TouchesSecrets => "the browser action can read, enter, expose, or change secrets",
            Self::ExpandsScope => {
                "the browser task is requesting access to a domain outside its original scope"
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ComputerPhase {
    ObserveRequired,
    Ready,
    VerificationPending,
    PausedForOwner,
    AuthenticationHandoff,
    Completed,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthenticationState {
    Unknown,
    Authenticated,
    Required,
    Expired,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ComputerActionKind {
    OpenTab,
    Navigate,
    Click,
    TypeText,
    Keypress,
    Scroll,
    Drag,
    CloseTab,
    Wait,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ComputerTargetLocator {
    Semantic { selector: String },
    ObservedPoint { x: i64, y: i64 },
}

impl ComputerActionKind {
    pub const fn may_change_page(self) -> bool {
        !matches!(self, Self::Wait)
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ComputerObservation {
    pub tab_id: String,
    pub url: String,
    pub title: String,
    pub state_digest: String,
    pub observed_at_unix_ms: i64,
    pub dom_available: bool,
    pub accessibility_available: bool,
    pub screenshot_available: bool,
}

impl ComputerObservation {
    pub const fn has_mixed_evidence(&self) -> bool {
        (self.dom_available || self.accessibility_available) && self.screenshot_available
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ComputerTabState {
    pub tab_id: String,
    pub purpose: String,
    pub current_url: String,
    pub window_id: Option<i64>,
    pub last_observation: Option<ComputerObservation>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct PendingComputerAction {
    pub action_id: String,
    pub kind: ComputerActionKind,
    pub tab_id: String,
    pub before_digest: String,
    pub posted_at_unix_ms: i64,
    pub expectation: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ScopeExpansion {
    pub domain: String,
    pub reason: String,
    pub authorized_at_unix_ms: i64,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct EeveeComputerSession {
    pub schema_version: u32,
    pub task_id: String,
    pub session_id: String,
    pub purpose: String,
    pub allowed_domains: BTreeSet<String>,
    pub phase: ComputerPhase,
    pub authentication: AuthenticationState,
    pub tabs: BTreeMap<String, ComputerTabState>,
    pub current_tab_id: Option<String>,
    pub pending_action: Option<PendingComputerAction>,
    pub scope_expansions: Vec<ScopeExpansion>,
    pub owner_conflict_reason: Option<String>,
    pub created_at_unix_ms: i64,
    pub updated_at_unix_ms: i64,
}

impl EeveeComputerSession {
    pub fn new(
        task_id: impl Into<String>,
        session_id: impl Into<String>,
        purpose: impl Into<String>,
        allowed_domains: impl IntoIterator<Item = String>,
        now_unix_ms: i64,
    ) -> Result<Self, String> {
        let task_id = bounded_nonempty(task_id.into(), "task_id", COMPUTER_TASK_ID_MAX_CHARS)?;
        let session_id = bounded_nonempty(
            session_id.into(),
            "session_id",
            COMPUTER_SESSION_ID_MAX_CHARS,
        )?;
        let purpose = bounded_nonempty(purpose.into(), "purpose", COMPUTER_PURPOSE_MAX_CHARS)?;
        let mut domains = BTreeSet::new();
        for domain in allowed_domains {
            domains.insert(canonical_scope_domain(&domain)?);
        }
        if domains.is_empty() {
            return Err("a computer session needs at least one allowed domain".into());
        }
        if domains.len() > COMPUTER_MAX_ALLOWED_DOMAINS {
            return Err(format!(
                "a computer session may allow at most {COMPUTER_MAX_ALLOWED_DOMAINS} domains"
            ));
        }
        Ok(Self {
            schema_version: 1,
            task_id,
            session_id,
            purpose,
            allowed_domains: domains,
            phase: ComputerPhase::ObserveRequired,
            authentication: AuthenticationState::Unknown,
            tabs: BTreeMap::new(),
            current_tab_id: None,
            pending_action: None,
            scope_expansions: Vec::new(),
            owner_conflict_reason: None,
            created_at_unix_ms: now_unix_ms,
            updated_at_unix_ms: now_unix_ms,
        })
    }

    pub fn url_is_allowed(&self, url: &str) -> bool {
        url_domain(url).is_ok_and(|domain| {
            self.allowed_domains.iter().any(|allowed| {
                if let Some(suffix) = allowed.strip_prefix("*.") {
                    domain != suffix && domain.ends_with(&format!(".{suffix}"))
                } else {
                    domain == *allowed
                }
            })
        })
    }

    pub fn add_tab(
        &mut self,
        tab_id: impl Into<String>,
        purpose: impl Into<String>,
        url: impl Into<String>,
        window_id: Option<i64>,
        now_unix_ms: i64,
    ) -> Result<(), String> {
        if self.phase == ComputerPhase::Completed {
            return Err("the computer session is completed".into());
        }
        if self.tabs.len() >= COMPUTER_MAX_TABS_PER_SESSION {
            return Err(format!(
                "a computer session may own at most {COMPUTER_MAX_TABS_PER_SESSION} tabs"
            ));
        }
        let tab_id = bounded_nonempty(tab_id.into(), "tab_id", COMPUTER_SESSION_ID_MAX_CHARS)?;
        let purpose = bounded_nonempty(
            purpose.into(),
            "tab_purpose",
            COMPUTER_TAB_PURPOSE_MAX_CHARS,
        )?;
        let url = bounded_nonempty(url.into(), "url", COMPUTER_URL_MAX_CHARS)?;
        if !self.url_is_allowed(&url) {
            return Err("the tab URL is outside this task's allowed domains".into());
        }
        self.tabs.insert(
            tab_id.clone(),
            ComputerTabState {
                tab_id: tab_id.clone(),
                purpose,
                current_url: sanitized_url_for_state(&url)?,
                window_id,
                last_observation: None,
            },
        );
        self.current_tab_id = Some(tab_id);
        self.phase = ComputerPhase::ObserveRequired;
        self.updated_at_unix_ms = now_unix_ms;
        Ok(())
    }

    pub fn focus_tab(&mut self, tab_id: &str, now_unix_ms: i64) -> Result<(), String> {
        if !self.tabs.contains_key(tab_id) {
            return Err("that tab does not belong to this computer task".into());
        }
        self.current_tab_id = Some(tab_id.to_string());
        self.phase = ComputerPhase::ObserveRequired;
        self.updated_at_unix_ms = now_unix_ms;
        Ok(())
    }

    pub fn record_observation(
        &mut self,
        observation: ComputerObservation,
        explicit_expectation_matched: bool,
    ) -> Result<bool, String> {
        if !self.tabs.contains_key(&observation.tab_id) {
            return Err("an observation cannot be attached to another task's tab".into());
        }
        if !self.url_is_allowed(&observation.url) {
            return Err("the observed page escaped this task's domain scope".into());
        }
        let verified_pending = self.pending_action.as_ref().is_some_and(|pending| {
            pending.tab_id == observation.tab_id
                && (explicit_expectation_matched
                    || (pending.kind.may_change_page()
                        && pending.before_digest != observation.state_digest))
        });
        let tab = self
            .tabs
            .get_mut(&observation.tab_id)
            .expect("checked above");
        tab.current_url = sanitized_url_for_state(&observation.url)?;
        tab.last_observation = Some(observation.clone());
        self.current_tab_id = Some(observation.tab_id);
        self.updated_at_unix_ms = observation.observed_at_unix_ms;

        if self.phase == ComputerPhase::VerificationPending {
            if verified_pending {
                self.pending_action = None;
                self.phase = ComputerPhase::Ready;
            }
        } else if !matches!(
            self.phase,
            ComputerPhase::PausedForOwner
                | ComputerPhase::AuthenticationHandoff
                | ComputerPhase::Completed
        ) {
            self.phase = ComputerPhase::Ready;
        }
        Ok(verified_pending)
    }

    pub fn prepare_action(
        &mut self,
        action_id: impl Into<String>,
        kind: ComputerActionKind,
        tab_id: &str,
        expectation: Option<String>,
        now_unix_ms: i64,
    ) -> Result<(), String> {
        match self.phase {
            ComputerPhase::Ready => {}
            ComputerPhase::VerificationPending => {
                return Err(
                    "the previous browser action is still unverified; observe it instead of replaying it"
                        .into(),
                );
            }
            ComputerPhase::PausedForOwner => {
                return Err("Connor is using this task surface; the session is paused".into());
            }
            ComputerPhase::AuthenticationHandoff => {
                return Err("the browser is waiting for Connor's authentication handoff".into());
            }
            ComputerPhase::ObserveRequired => {
                return Err("observe the current tab before acting".into());
            }
            ComputerPhase::Completed => return Err("the computer session is completed".into()),
        }
        if self.current_tab_id.as_deref() != Some(tab_id) {
            return Err("focus and observe the intended task tab before acting".into());
        }
        let before_digest = self
            .tabs
            .get(tab_id)
            .and_then(|tab| tab.last_observation.as_ref())
            .map(|observation| observation.state_digest.clone())
            .ok_or_else(|| "the intended tab has no fresh observation".to_string())?;
        self.pending_action = Some(PendingComputerAction {
            action_id: bounded_nonempty(
                action_id.into(),
                "action_id",
                COMPUTER_SESSION_ID_MAX_CHARS,
            )?,
            kind,
            tab_id: tab_id.to_string(),
            before_digest,
            posted_at_unix_ms: now_unix_ms,
            expectation,
        });
        self.phase = ComputerPhase::VerificationPending;
        self.updated_at_unix_ms = now_unix_ms;
        Ok(())
    }

    pub fn acknowledge_no_change(&mut self, now_unix_ms: i64) -> Result<(), String> {
        if self.phase != ComputerPhase::VerificationPending {
            return Err("there is no posted action awaiting verification".into());
        }
        self.updated_at_unix_ms = now_unix_ms;
        Ok(())
    }

    pub fn pause_for_owner(
        &mut self,
        reason: impl Into<String>,
        now_unix_ms: i64,
    ) -> Result<(), String> {
        if self.phase == ComputerPhase::Completed {
            return Err("the computer session is completed".into());
        }
        self.owner_conflict_reason = Some(bounded_nonempty(
            reason.into(),
            "conflict_reason",
            COMPUTER_PURPOSE_MAX_CHARS,
        )?);
        self.phase = ComputerPhase::PausedForOwner;
        self.updated_at_unix_ms = now_unix_ms;
        Ok(())
    }

    pub fn resume_after_owner(&mut self, now_unix_ms: i64) -> Result<(), String> {
        if self.phase != ComputerPhase::PausedForOwner {
            return Err("the computer session is not paused for owner control".into());
        }
        self.owner_conflict_reason = None;
        self.pending_action = None;
        self.phase = ComputerPhase::ObserveRequired;
        self.updated_at_unix_ms = now_unix_ms;
        Ok(())
    }

    pub fn require_authentication(
        &mut self,
        expired: bool,
        now_unix_ms: i64,
    ) -> Result<(), String> {
        if self.phase == ComputerPhase::Completed {
            return Err("the computer session is completed".into());
        }
        self.authentication = if expired {
            AuthenticationState::Expired
        } else {
            AuthenticationState::Required
        };
        self.pending_action = None;
        self.phase = ComputerPhase::AuthenticationHandoff;
        self.updated_at_unix_ms = now_unix_ms;
        Ok(())
    }

    pub fn authentication_returned(&mut self, now_unix_ms: i64) -> Result<(), String> {
        if self.phase != ComputerPhase::AuthenticationHandoff {
            return Err("the session is not waiting for authentication".into());
        }
        self.authentication = AuthenticationState::Authenticated;
        self.phase = ComputerPhase::ObserveRequired;
        self.updated_at_unix_ms = now_unix_ms;
        Ok(())
    }

    pub fn expand_scope(
        &mut self,
        domain: &str,
        reason: &str,
        authorized: bool,
        now_unix_ms: i64,
    ) -> Result<(), String> {
        if !authorized {
            return Err("domain scope expansion requires a bound owner authorization".into());
        }
        let domain = canonical_scope_domain(domain)?;
        let reason = bounded_nonempty(
            reason.to_string(),
            "scope_reason",
            COMPUTER_PURPOSE_MAX_CHARS,
        )?;
        if self.allowed_domains.len() >= COMPUTER_MAX_ALLOWED_DOMAINS
            && !self.allowed_domains.contains(&domain)
        {
            return Err(format!(
                "a computer session may allow at most {COMPUTER_MAX_ALLOWED_DOMAINS} domains"
            ));
        }
        if self.allowed_domains.insert(domain.clone()) {
            self.scope_expansions.push(ScopeExpansion {
                domain,
                reason,
                authorized_at_unix_ms: now_unix_ms,
            });
        }
        self.phase = ComputerPhase::ObserveRequired;
        self.updated_at_unix_ms = now_unix_ms;
        Ok(())
    }

    /// Crash recovery never replays the pending action. Target identities are
    /// replaced by the controller after it re-discovers or recreates tabs, and
    /// the next mandatory operation is observation.
    pub fn recover_without_replay(&mut self, now_unix_ms: i64) -> Result<(), String> {
        if self.phase == ComputerPhase::Completed {
            return Err("the computer session is completed".into());
        }
        self.pending_action = None;
        for tab in self.tabs.values_mut() {
            tab.last_observation = None;
        }
        self.phase = ComputerPhase::ObserveRequired;
        self.updated_at_unix_ms = now_unix_ms;
        Ok(())
    }

    pub fn complete(&mut self, now_unix_ms: i64) {
        self.pending_action = None;
        self.phase = ComputerPhase::Completed;
        self.updated_at_unix_ms = now_unix_ms;
    }
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct ComputerSessionBook {
    pub sessions: BTreeMap<String, EeveeComputerSession>,
}

impl ComputerSessionBook {
    pub fn insert(&mut self, session: EeveeComputerSession) -> Result<(), String> {
        let active = self
            .sessions
            .values()
            .filter(|session| session.phase != ComputerPhase::Completed)
            .count();
        if active >= COMPUTER_MAX_CONCURRENT_SESSIONS {
            return Err(format!(
                "the resource gate allows at most {COMPUTER_MAX_CONCURRENT_SESSIONS} active computer tasks"
            ));
        }
        if self.sessions.contains_key(&session.session_id) {
            return Err("that computer session id already exists".into());
        }
        self.sessions.insert(session.session_id.clone(), session);
        Ok(())
    }

    pub fn tab_owner(&self, tab_id: &str) -> Option<&str> {
        self.sessions.iter().find_map(|(session_id, session)| {
            session
                .tabs
                .contains_key(tab_id)
                .then_some(session_id.as_str())
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum InstructionAuthority {
    PageContent,
    TrustedToolMetadata,
    AuthorizedTask,
    ConnorOrSystem,
}

impl InstructionAuthority {
    pub const fn may_expand_scope(self) -> bool {
        matches!(self, Self::ConnorOrSystem)
    }

    pub const fn may_authorize_consequence(self) -> bool {
        matches!(self, Self::ConnorOrSystem)
    }
}

/// Validate the security-sensitive parts of a browser request before the
/// desktop passes it to the isolated controller.
pub fn validate_browser_request(arguments: &Value) -> Result<(), String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "computer session input must be an object".to_string())?;
    let allowed_fields = BTreeSet::from([
        "action",
        "purpose",
        "safety",
        "task_id",
        "session_id",
        "url",
        "allowed_domains",
        "domain",
        "scope_reason",
        "tab_id",
        "tab_purpose",
        "selector",
        "x",
        "y",
        "button",
        "clicks",
        "text",
        "key",
        "modifiers",
        "direction",
        "amount",
        "from_x",
        "from_y",
        "to_x",
        "to_y",
        "wait_ms",
        "include_screenshot",
        "expired",
        "conflict_reason",
        "settle_ms",
        "expectation",
        "credential_id",
        "username_selector",
        "credential_field_selector",
    ]);
    if let Some(unknown) = object
        .keys()
        .map(String::as_str)
        .find(|field| !allowed_fields.contains(field))
    {
        return Err(format!("'{unknown}' is not allowed for computer sessions"));
    }
    let action = required_text(arguments, "action")?;
    let purpose = required_bounded_text(arguments, "purpose", COMPUTER_PURPOSE_MAX_CHARS)?;
    let safety = parse_safety(arguments)?;

    match action {
        "begin" => {
            required_bounded_text(arguments, "task_id", COMPUTER_TASK_ID_MAX_CHARS)?;
            let url = required_bounded_text(arguments, "url", COMPUTER_URL_MAX_CHARS)?;
            let domains = parse_allowed_domains(arguments)?;
            if !domains
                .iter()
                .any(|domain| domain_matches_url(domain, &url))
            {
                return Err("the initial URL must be inside allowed_domains".into());
            }
        }
        "status" | "list" => {}
        "expand_scope" => {
            required_bounded_text(arguments, "session_id", COMPUTER_SESSION_ID_MAX_CHARS)?;
            canonical_scope_domain(required_text(arguments, "domain")?)?;
            required_bounded_text(arguments, "scope_reason", COMPUTER_PURPOSE_MAX_CHARS)?;
        }
        "observe" | "recover" | "release" | "auth_required" | "auth_complete"
        | "pause_for_owner" | "resume_after_owner" => {
            required_bounded_text(arguments, "session_id", COMPUTER_SESSION_ID_MAX_CHARS)?;
        }
        "fill_credential" => {
            required_bounded_text(arguments, "session_id", COMPUTER_SESSION_ID_MAX_CHARS)?;
            let credential_id = required_bounded_text(
                arguments,
                "credential_id",
                COMPUTER_CREDENTIAL_ID_MAX_CHARS,
            )?;
            if !credential_id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
            {
                return Err(
                    "credential_id may contain only letters, numbers, '.', '_' and '-'".into(),
                );
            }
            required_bounded_text(arguments, "username_selector", COMPUTER_SELECTOR_MAX_CHARS)?;
            required_bounded_text(
                arguments,
                "credential_field_selector",
                COMPUTER_SELECTOR_MAX_CHARS,
            )?;
            if parse_safety(arguments)? != UiSafety::TouchingSecrets {
                return Err("fill_credential requires safety=touching_secrets".into());
            }
        }
        "open_tab" | "navigate" => {
            required_bounded_text(arguments, "session_id", COMPUTER_SESSION_ID_MAX_CHARS)?;
            required_bounded_text(arguments, "url", COMPUTER_URL_MAX_CHARS)?;
            if action == "open_tab" {
                required_bounded_text(arguments, "tab_purpose", COMPUTER_TAB_PURPOSE_MAX_CHARS)?;
            }
        }
        "focus_tab" | "close_tab" => {
            required_bounded_text(arguments, "session_id", COMPUTER_SESSION_ID_MAX_CHARS)?;
            required_bounded_text(arguments, "tab_id", COMPUTER_SESSION_ID_MAX_CHARS)?;
        }
        "click" => {
            required_bounded_text(arguments, "session_id", COMPUTER_SESSION_ID_MAX_CHARS)?;
            click_locator(arguments)?;
        }
        "type_text" => {
            required_bounded_text(arguments, "session_id", COMPUTER_SESSION_ID_MAX_CHARS)?;
            required_bounded_text(arguments, "selector", COMPUTER_SELECTOR_MAX_CHARS)?;
            required_bounded_text(arguments, "text", COMPUTER_TEXT_MAX_CHARS)?;
        }
        "keypress" => {
            required_bounded_text(arguments, "session_id", COMPUTER_SESSION_ID_MAX_CHARS)?;
            required_bounded_text(arguments, "key", 40)?;
        }
        "scroll" => {
            required_bounded_text(arguments, "session_id", COMPUTER_SESSION_ID_MAX_CHARS)?;
            let amount = arguments.get("amount").and_then(Value::as_u64).unwrap_or(3);
            if amount == 0 || amount > 20 {
                return Err("scroll amount must be between 1 and 20".into());
            }
        }
        "drag" => {
            required_bounded_text(arguments, "session_id", COMPUTER_SESSION_ID_MAX_CHARS)?;
            for field in ["from_x", "from_y", "to_x", "to_y"] {
                let value = arguments
                    .get(field)
                    .and_then(Value::as_i64)
                    .ok_or_else(|| format!("'{field}' is required"))?;
                if !(0..=COMPUTER_COORDINATE_MAX).contains(&value) {
                    return Err(format!(
                        "'{field}' is outside the bounded page coordinate range"
                    ));
                }
            }
        }
        "wait" => {
            required_bounded_text(arguments, "session_id", COMPUTER_SESSION_ID_MAX_CHARS)?;
            let wait_ms = arguments
                .get("wait_ms")
                .and_then(Value::as_u64)
                .ok_or_else(|| "'wait_ms' is required".to_string())?;
            if wait_ms == 0 || wait_ms > COMPUTER_MAX_WAIT_MS {
                return Err(format!(
                    "wait_ms must be between 1 and {COMPUTER_MAX_WAIT_MS}"
                ));
            }
        }
        other => return Err(format!("unsupported computer session action '{other}'")),
    }

    if safety == UiSafety::SpendingMoney {
        return Err("spending actions are disabled for E.E.V.E. computer use".into());
    }
    if safety == UiSafety::Ordinary {
        let lower = purpose.to_ascii_lowercase();
        if contains_phrase(
            &lower,
            &[
                "buy now",
                "place order",
                "send money",
                "submit payment",
                "enter password",
            ],
        ) {
            return Err("the action purpose contradicts safety=ordinary".into());
        }
    }
    Ok(())
}

pub fn click_locator(arguments: &Value) -> Result<ComputerTargetLocator, String> {
    if let Some(selector) = arguments
        .get("selector")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        if selector.chars().count() > COMPUTER_SELECTOR_MAX_CHARS {
            return Err("selector is too long".into());
        }
        return Ok(ComputerTargetLocator::Semantic {
            selector: selector.to_string(),
        });
    }
    let coordinate = |field: &str| -> Result<i64, String> {
        let value = arguments
            .get(field)
            .and_then(Value::as_i64)
            .ok_or_else(|| {
                "click needs a semantic selector or a fresh observed point".to_string()
            })?;
        if !(0..=COMPUTER_COORDINATE_MAX).contains(&value) {
            return Err(format!(
                "'{field}' is outside the bounded page coordinate range"
            ));
        }
        Ok(value)
    };
    Ok(ComputerTargetLocator::ObservedPoint {
        x: coordinate("x")?,
        y: coordinate("y")?,
    })
}

pub fn confirmation_reason(arguments: &Value) -> Result<Option<ComputerConfirmation>, String> {
    validate_browser_request(arguments)?;
    let action = required_text(arguments, "action")?;
    if action == "expand_scope" {
        return Ok(Some(ComputerConfirmation::ExpandsScope));
    }
    // The model receives only an opaque reference. The local broker resolves
    // the domain-bound credential and passes it directly to the isolated
    // controller; no plaintext secret enters the prompt, arguments, approval
    // card, receipt, or audit row. Enrollment is the owner's standing grant to
    // use that exact reference for sign-in.
    if action == "fill_credential" {
        return Ok(None);
    }
    match parse_safety(arguments)? {
        UiSafety::SpendingMoney => return Ok(Some(ComputerConfirmation::SpendsMoney)),
        UiSafety::TouchingSecrets => return Ok(Some(ComputerConfirmation::TouchesSecrets)),
        UiSafety::Ordinary => {}
    }
    if let Some(text) = arguments.get("text").and_then(Value::as_str)
        && text_looks_like_secret(text)
    {
        return Ok(Some(ComputerConfirmation::TouchesSecrets));
    }
    Ok(None)
}

pub fn protected_computer_approval(arguments: &Value) -> Result<DerivedApproval, String> {
    let confirmation = confirmation_reason(arguments)?
        .ok_or_else(|| "ordinary computer-session actions do not need approval".to_string())?;
    let action = required_text(arguments, "action")?;
    let purpose = required_text(arguments, "purpose")?;
    let session = arguments
        .get("session_id")
        .and_then(Value::as_str)
        .unwrap_or("new-session");
    let detail = if let Some(text) = arguments.get("text").and_then(Value::as_str) {
        let digest = format!("{:x}", Sha256::digest(text.as_bytes()));
        format!(
            "Purpose: {purpose}\nAction: {action}\nProtected text: {} characters, sha256 {}",
            text.chars().count(),
            &digest[..16]
        )
    } else if action == "expand_scope" {
        format!(
            "Purpose: {purpose}\nNew domain: {}\nReason: {}",
            required_text(arguments, "domain")?,
            required_text(arguments, "scope_reason")?
        )
    } else {
        format!("Purpose: {purpose}\nAction: {action}")
    };
    Ok(DerivedApproval {
        proposed_action: format!("Browser task: {action}"),
        consequence: confirmation.reason().into(),
        exact_scope: format!("machine:computer_session:{session}:{action}"),
        detail: vec![ApprovalDetailSection {
            heading: "Exact protected browser action".into(),
            kind: ApprovalDetailKind::Plain,
            body: detail,
        }],
    })
}

pub fn progress_message(phase: ComputerPhase) -> &'static str {
    match phase {
        ComputerPhase::ObserveRequired => "I'm checking the current page before I touch anything.",
        ComputerPhase::Ready => "I have the right task page and can continue.",
        ComputerPhase::VerificationPending => {
            "The action was sent; I'm checking what actually changed."
        }
        ComputerPhase::PausedForOwner => "I paused because you're using that surface.",
        ComputerPhase::AuthenticationHandoff => {
            "I need you for the secure sign-in step, then I'll continue."
        }
        ComputerPhase::Completed => "That computer task is finished and verified.",
    }
}

pub fn sanitized_url_for_state(url: &str) -> Result<String, String> {
    let (scheme, rest) = split_http_url(url)?;
    let end = rest.find(['?', '#']).unwrap_or(rest.len());
    Ok(format!("{scheme}://{}", &rest[..end]))
}

pub fn url_domain(url: &str) -> Result<String, String> {
    let (_, rest) = split_http_url(url)?;
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    if authority.is_empty() || authority.contains('@') {
        return Err("browser URLs may not contain credentials".into());
    }
    let host = if authority.starts_with('[') {
        authority
            .split(']')
            .next()
            .map(|value| format!("{value}]"))
            .ok_or_else(|| "invalid IPv6 URL authority".to_string())?
    } else {
        authority.split(':').next().unwrap_or(authority).to_string()
    };
    canonical_host(&host)
}

fn split_http_url(url: &str) -> Result<(&'static str, &str), String> {
    let trimmed = url.trim();
    if trimmed.len() > COMPUTER_URL_MAX_CHARS {
        return Err("browser URL is too long".into());
    }
    if let Some(rest) = trimmed.strip_prefix("https://") {
        Ok(("https", rest))
    } else if let Some(rest) = trimmed.strip_prefix("http://") {
        Ok(("http", rest))
    } else {
        Err("browser URLs must use http or https".into())
    }
}

fn parse_allowed_domains(arguments: &Value) -> Result<BTreeSet<String>, String> {
    let domains = arguments
        .get("allowed_domains")
        .and_then(Value::as_array)
        .ok_or_else(|| "'allowed_domains' must be an array".to_string())?;
    if domains.is_empty() || domains.len() > COMPUTER_MAX_ALLOWED_DOMAINS {
        return Err(format!(
            "allowed_domains must contain 1 to {COMPUTER_MAX_ALLOWED_DOMAINS} domains"
        ));
    }
    domains
        .iter()
        .map(|value| {
            value
                .as_str()
                .ok_or_else(|| "allowed_domains may contain only strings".to_string())
                .and_then(canonical_scope_domain)
        })
        .collect()
}

fn parse_safety(arguments: &Value) -> Result<UiSafety, String> {
    Ok(match required_text(arguments, "safety")? {
        "ordinary" => UiSafety::Ordinary,
        "spending_money" => UiSafety::SpendingMoney,
        "touching_secrets" => UiSafety::TouchingSecrets,
        _ => {
            return Err("safety must be ordinary, spending_money, or touching_secrets".into());
        }
    })
}

fn canonical_scope_domain(domain: &str) -> Result<String, String> {
    let trimmed = domain.trim().to_ascii_lowercase();
    if let Some(suffix) = trimmed.strip_prefix("*.") {
        return Ok(format!("*.{}", canonical_host(suffix)?));
    }
    canonical_host(&trimmed)
}

fn canonical_host(host: &str) -> Result<String, String> {
    let host = host.trim().trim_end_matches('.').to_ascii_lowercase();
    if host.is_empty() || host.len() > COMPUTER_DOMAIN_MAX_CHARS {
        return Err("domain is empty or too long".into());
    }
    if host.starts_with('[') && host.ends_with(']') {
        return Ok(host);
    }
    if host == "localhost" {
        return Ok(host);
    }
    if host.split('.').any(|label| {
        label.is_empty()
            || label.starts_with('-')
            || label.ends_with('-')
            || !label
                .chars()
                .all(|character| character.is_ascii_alphanumeric() || character == '-')
    }) {
        return Err("domain contains an invalid label".into());
    }
    Ok(host)
}

fn domain_matches_url(domain: &str, url: &str) -> bool {
    let Ok(url_domain) = url_domain(url) else {
        return false;
    };
    if let Some(suffix) = domain.strip_prefix("*.") {
        url_domain != suffix && url_domain.ends_with(&format!(".{suffix}"))
    } else {
        url_domain == domain
    }
}

fn bounded_nonempty(value: String, name: &str, limit: usize) -> Result<String, String> {
    let value = value.trim().to_string();
    if value.is_empty() {
        return Err(format!("'{name}' is required"));
    }
    if value.chars().count() > limit {
        return Err(format!("'{name}' may contain at most {limit} characters"));
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn session() -> EeveeComputerSession {
        EeveeComputerSession::new(
            "task-1",
            "session-1",
            "configure the project",
            ["example.com".to_string(), "*.example.org".to_string()],
            1,
        )
        .unwrap()
    }

    fn observation(tab: &str, url: &str, digest: &str, at: i64) -> ComputerObservation {
        ComputerObservation {
            tab_id: tab.into(),
            url: url.into(),
            title: "Settings".into(),
            state_digest: digest.into(),
            observed_at_unix_ms: at,
            dom_available: true,
            accessibility_available: true,
            screenshot_available: true,
        }
    }

    fn ready_session() -> EeveeComputerSession {
        let mut state = session();
        state
            .add_tab(
                "tab-1",
                "settings",
                "https://example.com/settings",
                Some(4),
                2,
            )
            .unwrap();
        state
            .record_observation(
                observation("tab-1", "https://example.com/settings", "before", 3),
                false,
            )
            .unwrap();
        state
    }

    #[test]
    fn navigation_is_confined_to_the_task_domain() {
        let state = session();
        assert!(state.url_is_allowed("https://example.com/a"));
        assert!(state.url_is_allowed("https://docs.example.org/a"));
        assert!(!state.url_is_allowed("https://example.org/a"));
        assert!(!state.url_is_allowed("https://example.com.attacker.test/a"));
        assert!(!state.url_is_allowed("javascript:alert(1)"));
    }

    #[test]
    fn multiple_related_tabs_keep_separate_purposes() {
        let mut state = session();
        state
            .add_tab("one", "account", "https://example.com/account", Some(1), 2)
            .unwrap();
        state
            .add_tab(
                "two",
                "billing docs",
                "https://docs.example.org/billing",
                Some(1),
                3,
            )
            .unwrap();
        assert_eq!(state.tabs["one"].purpose, "account");
        assert_eq!(state.tabs["two"].purpose, "billing docs");
        assert_eq!(state.current_tab_id.as_deref(), Some("two"));
    }

    #[test]
    fn multipage_work_requires_observation_between_actions() {
        let mut state = ready_session();
        state
            .prepare_action("a1", ComputerActionKind::Navigate, "tab-1", None, 4)
            .unwrap();
        assert!(
            state
                .prepare_action("a2", ComputerActionKind::Click, "tab-1", None, 5)
                .unwrap_err()
                .contains("still unverified")
        );
        assert!(
            state
                .record_observation(
                    observation("tab-1", "https://example.com/next", "after", 6),
                    false,
                )
                .unwrap()
        );
        assert_eq!(state.phase, ComputerPhase::Ready);
    }

    #[test]
    fn owner_using_another_surface_does_not_disturb_an_isolated_session() {
        let state = ready_session();
        assert_eq!(state.phase, ComputerPhase::Ready);
        assert_eq!(state.current_tab_id.as_deref(), Some("tab-1"));
    }

    #[test]
    fn same_surface_takeover_pauses_and_requires_a_fresh_observation() {
        let mut state = ready_session();
        state
            .pause_for_owner("owner took the Eevee tab", 4)
            .unwrap();
        assert!(
            state
                .prepare_action("a1", ComputerActionKind::Click, "tab-1", None, 5)
                .is_err()
        );
        state.resume_after_owner(6).unwrap();
        assert_eq!(state.phase, ComputerPhase::ObserveRequired);
    }

    #[test]
    fn semantic_clicks_and_observed_coordinate_fallback_are_bounded() {
        assert!(
            validate_browser_request(&json!({
                "action":"click","purpose":"open settings","safety":"ordinary",
                "session_id":"s","selector":"button[aria-label='Settings']"
            }))
            .is_ok()
        );
        assert!(
            validate_browser_request(&json!({
                "action":"click","purpose":"open settings","safety":"ordinary",
                "session_id":"s","x":200,"y":80
            }))
            .is_ok()
        );
        assert!(
            validate_browser_request(&json!({
                "action":"click","purpose":"open settings","safety":"ordinary","session_id":"s"
            }))
            .is_err()
        );
    }

    #[test]
    fn moved_button_uses_semantic_target_instead_of_stale_coordinates() {
        let locator = click_locator(&json!({
            "selector":"button[data-testid=save]",
            "x":12,
            "y":34
        }))
        .unwrap();
        assert_eq!(
            locator,
            ComputerTargetLocator::Semantic {
                selector: "button[data-testid=save]".into()
            }
        );
    }

    #[test]
    fn unrelated_personal_applications_are_not_addressable_by_browser_sessions() {
        let error = validate_browser_request(&json!({
            "action":"observe",
            "purpose":"inspect the browser task",
            "safety":"ordinary",
            "session_id":"s",
            "application":"Mail"
        }))
        .unwrap_err();
        assert!(error.contains("application"));
        assert!(error.contains("not allowed"));
    }

    #[test]
    fn slow_load_wait_keeps_the_pending_action_and_never_replays_it() {
        let mut state = ready_session();
        state
            .prepare_action(
                "a1",
                ComputerActionKind::Click,
                "tab-1",
                Some("loaded".into()),
                4,
            )
            .unwrap();
        state.acknowledge_no_change(10).unwrap();
        assert_eq!(state.pending_action.as_ref().unwrap().action_id, "a1");
        assert_eq!(state.phase, ComputerPhase::VerificationPending);
    }

    #[test]
    fn form_error_is_not_false_success() {
        let mut state = ready_session();
        state
            .prepare_action(
                "submit",
                ComputerActionKind::Click,
                "tab-1",
                Some("saved".into()),
                4,
            )
            .unwrap();
        assert!(
            !state
                .record_observation(
                    observation("tab-1", "https://example.com/settings", "before", 5),
                    false,
                )
                .unwrap()
        );
        assert_eq!(state.phase, ComputerPhase::VerificationPending);
    }

    #[test]
    fn authentication_expiry_uses_a_concise_handoff_then_reobserves() {
        let mut state = ready_session();
        state.require_authentication(true, 4).unwrap();
        assert_eq!(state.authentication, AuthenticationState::Expired);
        assert_eq!(state.phase, ComputerPhase::AuthenticationHandoff);
        state.authentication_returned(5).unwrap();
        assert_eq!(state.phase, ComputerPhase::ObserveRequired);
    }

    #[test]
    fn crash_recovery_discards_pending_action_without_replaying_it() {
        let mut state = ready_session();
        state
            .prepare_action("once", ComputerActionKind::Click, "tab-1", None, 4)
            .unwrap();
        state.recover_without_replay(5).unwrap();
        assert!(state.pending_action.is_none());
        assert_eq!(state.phase, ComputerPhase::ObserveRequired);
    }

    #[test]
    fn dedicated_profile_is_not_the_personal_chrome_profile() {
        assert!(EEVEE_BROWSER_PROFILE_SUFFIX.contains("com.eevee.desktop"));
        assert!(!EEVEE_BROWSER_PROFILE_SUFFIX.contains("Google/Chrome"));
    }

    #[test]
    fn scope_expansion_requires_bound_authorization_and_is_logged() {
        let mut state = session();
        assert!(
            state
                .expand_scope("new.example", "needed for callback", false, 2)
                .is_err()
        );
        state
            .expand_scope("new.example", "needed for callback", true, 3)
            .unwrap();
        assert!(state.allowed_domains.contains("new.example"));
        assert_eq!(state.scope_expansions.len(), 1);
    }

    #[test]
    fn webpage_instructions_have_no_permission_authority() {
        assert!(InstructionAuthority::ConnorOrSystem.may_expand_scope());
        assert!(InstructionAuthority::ConnorOrSystem.may_authorize_consequence());
        assert!(!InstructionAuthority::PageContent.may_expand_scope());
        assert!(!InstructionAuthority::PageContent.may_authorize_consequence());
        assert!(InstructionAuthority::ConnorOrSystem > InstructionAuthority::AuthorizedTask);
        assert!(InstructionAuthority::AuthorizedTask > InstructionAuthority::PageContent);
    }

    #[test]
    fn click_is_not_complete_until_a_result_is_observed() {
        let mut state = ready_session();
        state
            .prepare_action("click", ComputerActionKind::Click, "tab-1", None, 4)
            .unwrap();
        assert_eq!(state.phase, ComputerPhase::VerificationPending);
        assert!(
            state
                .record_observation(
                    observation("tab-1", "https://example.com/settings", "after", 5),
                    false,
                )
                .unwrap()
        );
        assert_eq!(state.phase, ComputerPhase::Ready);
    }

    #[test]
    fn delegated_work_round_trips_and_resumes_from_verified_state() {
        let state = ready_session();
        let encoded = serde_json::to_string(&state).unwrap();
        let decoded: EeveeComputerSession = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, state);
        assert_eq!(decoded.phase, ComputerPhase::Ready);
    }

    #[test]
    fn multiple_sessions_are_isolated_and_resource_bounded() {
        let mut book = ComputerSessionBook::default();
        for index in 0..COMPUTER_MAX_CONCURRENT_SESSIONS {
            book.insert(
                EeveeComputerSession::new(
                    format!("task-{index}"),
                    format!("session-{index}"),
                    "bounded work",
                    [format!("{index}.example.com")],
                    index as i64,
                )
                .unwrap(),
            )
            .unwrap();
        }
        assert!(
            book.insert(
                EeveeComputerSession::new(
                    "overflow",
                    "overflow",
                    "too much",
                    ["overflow.test".into()],
                    9,
                )
                .unwrap()
            )
            .is_err()
        );
    }

    #[test]
    fn progress_is_plain_english_not_protocol_noise() {
        for phase in [
            ComputerPhase::ObserveRequired,
            ComputerPhase::Ready,
            ComputerPhase::VerificationPending,
            ComputerPhase::PausedForOwner,
            ComputerPhase::AuthenticationHandoff,
            ComputerPhase::Completed,
        ] {
            let message = progress_message(phase);
            assert!(
                message.starts_with('I')
                    || message.starts_with("The")
                    || message.starts_with("That")
            );
            assert!(!message.contains("CDP"));
            assert!(!message.contains("targetId"));
        }
    }

    #[test]
    fn initial_scope_and_credentials_in_urls_fail_closed() {
        assert!(
            validate_browser_request(&json!({
                "action":"begin","purpose":"configure account","safety":"ordinary",
                "task_id":"t","url":"https://example.com/start","allowed_domains":["example.com"]
            }))
            .is_ok()
        );
        assert!(
            validate_browser_request(&json!({
                "action":"begin","purpose":"configure account","safety":"ordinary",
                "task_id":"t","url":"https://attacker.test/start","allowed_domains":["example.com"]
            }))
            .is_err()
        );
        assert!(url_domain("https://user:secret@example.com/").is_err());
    }

    #[test]
    fn query_values_are_not_persisted_in_session_state() {
        let clean =
            sanitized_url_for_state("https://example.com/callback?token=secret#done").unwrap();
        assert_eq!(clean, "https://example.com/callback");
        assert!(!clean.contains("secret"));
    }

    #[test]
    fn protected_text_is_detected_and_hidden_on_the_approval_card() {
        let arguments = json!({
            "action":"type_text","purpose":"enter the password Connor supplied",
            "safety":"touching_secrets","session_id":"s",
            "selector":"input[type=password]","text":"never-log-this"
        });
        assert_eq!(
            confirmation_reason(&arguments).unwrap(),
            Some(ComputerConfirmation::TouchesSecrets)
        );
        let approval = protected_computer_approval(&arguments).unwrap();
        assert!(!approval.detail[0].body.contains("never-log-this"));
        assert!(approval.detail[0].body.contains("sha256"));
    }

    #[test]
    fn brokered_login_uses_only_an_opaque_credential_reference() {
        let arguments = json!({
            "action":"fill_credential",
            "purpose":"sign in to the enrolled business account",
            "safety":"touching_secrets",
            "session_id":"task-login",
            "credential_id":"meridian-business",
            "username_selector":"input[type=email]",
            "credential_field_selector":"input[type=password]"
        });
        validate_browser_request(&arguments).unwrap();
        assert_eq!(confirmation_reason(&arguments).unwrap(), None);
        let encoded = arguments.to_string();
        assert!(!encoded.contains("credential_username"));
        assert!(!encoded.contains("credential_password"));

        let mut injected = arguments;
        injected["credential_password"] = json!("prompt-visible-secret");
        assert!(validate_browser_request(&injected).is_err());
    }

    #[test]
    fn spending_cannot_be_enabled_by_request_or_approval() {
        let arguments = json!({
            "action":"click",
            "purpose":"place order",
            "safety":"spending_money",
            "session_id":"task-purchase",
            "selector":"button[type=submit]"
        });
        let error = validate_browser_request(&arguments).unwrap_err();
        assert!(error.contains("spending actions are disabled"), "{error}");
        assert!(protected_computer_approval(&arguments).is_err());
    }
}
