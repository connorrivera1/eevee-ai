//! The typed contract for one bounded macOS UI input event.
//!
//! This module deliberately contains no Accessibility or CoreGraphics calls.
//! It owns the part that must be identical in the registry, conversational
//! approval path, and desktop executor: input shape and consequence
//! classification. The desktop app owns the actual event posting.

use eevee_actions::reversal::IrreversibleReason;
use eevee_kernel::{ApprovalDetailKind, ApprovalDetailSection, DerivedApproval};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

pub const UI_APPLICATION_MAX_CHARS: usize = 120;
pub const UI_PURPOSE_MAX_CHARS: usize = 240;
pub const UI_TEXT_MAX_CHARS: usize = 2_000;
pub const UI_TARGET_ROLE_MAX_CHARS: usize = 80;
pub const UI_TARGET_TEXT_MAX_CHARS: usize = 240;
pub const UI_COORDINATE_MIN: i64 = -32_768;
pub const UI_COORDINATE_MAX: i64 = 32_768;
pub const UI_SCROLL_MAX_LINES: u64 = 20;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UiSafety {
    Ordinary,
    SpendingMoney,
    TouchingSecrets,
}

impl UiSafety {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ordinary => "ordinary",
            Self::SpendingMoney => "spending_money",
            Self::TouchingSecrets => "touching_secrets",
        }
    }

    fn parse(value: &str) -> Result<Self, String> {
        match value {
            "ordinary" => Ok(Self::Ordinary),
            "spending_money" => Ok(Self::SpendingMoney),
            "touching_secrets" => Ok(Self::TouchingSecrets),
            _ => Err("input.safety must be ordinary, spending_money, or touching_secrets".into()),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UiMouseButton {
    Left,
    Right,
}

impl UiMouseButton {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Right => "right",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UiScrollDirection {
    Up,
    Down,
    Left,
    Right,
}

impl UiScrollDirection {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Up => "up",
            Self::Down => "down",
            Self::Left => "left",
            Self::Right => "right",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum UiModifier {
    Command,
    Control,
    Option,
    Shift,
}

impl UiModifier {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Command => "command",
            Self::Control => "control",
            Self::Option => "option",
            Self::Shift => "shift",
        }
    }

    fn parse(value: &str) -> Result<Self, String> {
        match value {
            "command" => Ok(Self::Command),
            "control" => Ok(Self::Control),
            "option" => Ok(Self::Option),
            "shift" => Ok(Self::Shift),
            _ => Err("input.modifiers contains an unsupported modifier".into()),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UiKey {
    Enter,
    Tab,
    Escape,
    Space,
    Backspace,
    Delete,
    Up,
    Down,
    Left,
    Right,
    PageUp,
    PageDown,
    Home,
    End,
    A,
    C,
    D,
    E,
    F,
    G,
    K,
    L,
    N,
    O,
    P,
    R,
    S,
    T,
    V,
    W,
    X,
    Y,
    Z,
}

impl UiKey {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::C => "c",
            Self::D => "d",
            Self::E => "e",
            Self::G => "g",
            Self::K => "k",
            Self::N => "n",
            Self::O => "o",
            Self::P => "p",
            Self::S => "s",
            Self::T => "t",
            Self::V => "v",
            Self::X => "x",
            Self::Y => "y",
            Self::Enter => "enter",
            Self::Tab => "tab",
            Self::Escape => "escape",
            Self::Space => "space",
            Self::Backspace => "backspace",
            Self::Delete => "delete",
            Self::Up => "up",
            Self::Down => "down",
            Self::Left => "left",
            Self::Right => "right",
            Self::PageUp => "page_up",
            Self::PageDown => "page_down",
            Self::Home => "home",
            Self::End => "end",
            Self::A => "a",
            Self::F => "f",
            Self::L => "l",
            Self::R => "r",
            Self::W => "w",
            Self::Z => "z",
        }
    }

    fn parse(value: &str) -> Result<Self, String> {
        match value {
            "enter" => Ok(Self::Enter),
            "tab" => Ok(Self::Tab),
            "escape" => Ok(Self::Escape),
            "space" => Ok(Self::Space),
            "backspace" => Ok(Self::Backspace),
            "delete" => Ok(Self::Delete),
            "up" => Ok(Self::Up),
            "down" => Ok(Self::Down),
            "left" => Ok(Self::Left),
            "right" => Ok(Self::Right),
            "page_up" => Ok(Self::PageUp),
            "page_down" => Ok(Self::PageDown),
            "home" => Ok(Self::Home),
            "end" => Ok(Self::End),
            "a" => Ok(Self::A),
            "f" => Ok(Self::F),
            "l" => Ok(Self::L),
            "r" => Ok(Self::R),
            "w" => Ok(Self::W),
            "z" => Ok(Self::Z),
            _ => Err("input.key is not one of the bounded supported keys".into()),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum UiAction {
    Click {
        x: i64,
        y: i64,
        button: UiMouseButton,
        clicks: u64,
    },
    TypeText {
        text: String,
    },
    PressKey {
        key: UiKey,
        modifiers: Vec<UiModifier>,
    },
    Scroll {
        direction: UiScrollDirection,
        amount: u64,
    },
}

/// Model-observed Accessibility identity for the one control an event targets.
///
/// The desktop executor independently reads the same bounded metadata and
/// compares it immediately before posting. `value` is permitted only for a
/// small set of controls whose value is not editable text; password and text
/// field values are never requested from Accessibility.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UiSemanticTarget {
    pub role: String,
    pub title: Option<String>,
    pub description: Option<String>,
    pub value: Option<String>,
}

impl UiSemanticTarget {
    fn parse(arguments: &Value) -> Result<Self, String> {
        let object = arguments
            .as_object()
            .ok_or_else(|| "input.target must be an object".to_string())?;
        reject_unknown_fields(
            object.keys().map(String::as_str),
            &["role", "title", "description", "value"],
        )?;
        let target = Self {
            role: required_bounded_text(arguments, "role", UI_TARGET_ROLE_MAX_CHARS)?,
            title: optional_bounded_text(arguments, "title", UI_TARGET_TEXT_MAX_CHARS)?,
            description: optional_bounded_text(arguments, "description", UI_TARGET_TEXT_MAX_CHARS)?,
            value: optional_bounded_text(arguments, "value", UI_TARGET_TEXT_MAX_CHARS)?,
        };
        target.validate(false)?;
        Ok(target)
    }

    /// Validate host-observed metadata without ever putting its content in an
    /// error. This keeps an unexpected secret-shaped Accessibility value out
    /// of receipts and logs.
    pub fn from_observed(
        role: String,
        title: Option<String>,
        description: Option<String>,
        value: Option<String>,
    ) -> Result<Self, String> {
        let target = Self {
            role: role.trim().to_string(),
            title: normalize_optional_text(title),
            description: normalize_optional_text(description),
            value: normalize_optional_text(value),
        };
        target.validate(true)?;
        Ok(target)
    }

    fn validate(&self, observed: bool) -> Result<(), String> {
        let invalid = self.role.is_empty()
            || self.role.chars().count() > UI_TARGET_ROLE_MAX_CHARS
            || [&self.title, &self.description, &self.value]
                .into_iter()
                .flatten()
                .any(|text| text.chars().count() > UI_TARGET_TEXT_MAX_CHARS)
            || self
                .value
                .as_ref()
                .is_some_and(|_| !role_allows_nonsecret_value(&self.role))
            || [&self.title, &self.description, &self.value]
                .into_iter()
                .flatten()
                .any(|text| text_looks_like_secret(text));
        if invalid {
            return Err(if observed {
                "observed Accessibility target metadata was unsafe or outside its bounds".into()
            } else {
                "input.target contains unsafe or unsupported Accessibility metadata".into()
            });
        }
        Ok(())
    }

    pub fn is_unambiguous(&self) -> bool {
        self.title.is_some() || self.description.is_some() || self.value.is_some()
    }

    pub fn confirmation_reason(&self) -> Option<IrreversibleReason> {
        let role = self.role.to_ascii_lowercase();
        let semantics = [&self.title, &self.description, &self.value]
            .into_iter()
            .flatten()
            .map(|text| text.to_ascii_lowercase())
            .collect::<Vec<_>>()
            .join(" ");
        if role.contains("secure")
            || contains_phrase(
                &semantics,
                &[
                    "password",
                    "passcode",
                    "credential",
                    "api key",
                    "access token",
                    "private key",
                    "seed phrase",
                    "2fa code",
                    "verification code",
                ],
            )
        {
            return Some(IrreversibleReason::TouchesSecrets);
        }
        if contains_phrase(
            &semantics,
            &[
                "submit payment",
                "make payment",
                "pay invoice",
                "payment",
                "complete purchase",
                "confirm purchase",
                "purchase",
                "place order",
                "confirm order",
                "send money",
                "transfer money",
                "buy now",
                "checkout",
                "start subscription",
                "confirm subscription",
                "subscribe",
                "submit",
            ],
        ) {
            return Some(IrreversibleReason::Spends);
        }
        None
    }
}

/// Whether Accessibility may expose `AXValue` for this role. Editable and
/// static text are intentionally absent: their values can be credentials or
/// private user content.
pub fn role_allows_nonsecret_value(role: &str) -> bool {
    matches!(
        role.to_ascii_lowercase().as_str(),
        "axcheckbox" | "axradiobutton" | "axswitch" | "axslider" | "axpopupbutton"
    )
}

impl UiAction {
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Click { .. } => "click",
            Self::TypeText { .. } => "type_text",
            Self::PressKey { .. } => "press_key",
            Self::Scroll { .. } => "scroll",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UiActionRequest {
    pub application: String,
    pub purpose: String,
    pub safety: UiSafety,
    pub target: Option<UiSemanticTarget>,
    pub action: UiAction,
}

impl UiActionRequest {
    pub fn parse(arguments: &Value) -> Result<Self, String> {
        let object = arguments
            .as_object()
            .ok_or_else(|| "UI action input must be an object".to_string())?;
        let application =
            required_bounded_text(arguments, "application", UI_APPLICATION_MAX_CHARS)?;
        let purpose = required_bounded_text(arguments, "purpose", UI_PURPOSE_MAX_CHARS)?;
        let safety = UiSafety::parse(required_text(arguments, "safety")?)?;
        let action_name = required_text(arguments, "action")?;
        let target = arguments
            .get("target")
            .map(UiSemanticTarget::parse)
            .transpose()?;

        let action = match action_name {
            "click" => {
                reject_unknown_fields(
                    object.keys().map(String::as_str),
                    &[
                        "application",
                        "purpose",
                        "safety",
                        "action",
                        "target",
                        "x",
                        "y",
                        "button",
                        "clicks",
                    ],
                )?;
                let x = bounded_i64(arguments, "x", UI_COORDINATE_MIN, UI_COORDINATE_MAX)?;
                let y = bounded_i64(arguments, "y", UI_COORDINATE_MIN, UI_COORDINATE_MAX)?;
                let button = match arguments
                    .get("button")
                    .and_then(Value::as_str)
                    .unwrap_or("left")
                {
                    "left" => UiMouseButton::Left,
                    "right" => UiMouseButton::Right,
                    _ => return Err("input.button must be left or right".into()),
                };
                let clicks = optional_bounded_u64(arguments, "clicks", 1, 1, 2)?;
                UiAction::Click {
                    x,
                    y,
                    button,
                    clicks,
                }
            }
            "type_text" => {
                reject_unknown_fields(
                    object.keys().map(String::as_str),
                    &[
                        "application",
                        "purpose",
                        "safety",
                        "action",
                        "target",
                        "text",
                    ],
                )?;
                let text = required_bounded_text(arguments, "text", UI_TEXT_MAX_CHARS)?;
                UiAction::TypeText { text }
            }
            "press_key" => {
                reject_unknown_fields(
                    object.keys().map(String::as_str),
                    &[
                        "application",
                        "purpose",
                        "safety",
                        "action",
                        "target",
                        "key",
                        "modifiers",
                    ],
                )?;
                let key = UiKey::parse(required_text(arguments, "key")?)?;
                let mut modifiers = BTreeSet::new();
                for modifier in arguments
                    .get("modifiers")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    let value = modifier.as_str().ok_or_else(|| {
                        "input.modifiers must contain only modifier names".to_string()
                    })?;
                    modifiers.insert(UiModifier::parse(value)?);
                }
                UiAction::PressKey {
                    key,
                    modifiers: modifiers.into_iter().collect(),
                }
            }
            "scroll" => {
                reject_unknown_fields(
                    object.keys().map(String::as_str),
                    &[
                        "application",
                        "purpose",
                        "safety",
                        "action",
                        "target",
                        "direction",
                        "amount",
                    ],
                )?;
                let direction = match required_text(arguments, "direction")? {
                    "up" => UiScrollDirection::Up,
                    "down" => UiScrollDirection::Down,
                    "left" => UiScrollDirection::Left,
                    "right" => UiScrollDirection::Right,
                    _ => return Err("input.direction must be up, down, left, or right".into()),
                };
                let amount = optional_bounded_u64(arguments, "amount", 3, 1, UI_SCROLL_MAX_LINES)?;
                UiAction::Scroll { direction, amount }
            }
            _ => return Err("input.action must be click, type_text, press_key, or scroll".into()),
        };

        Ok(Self {
            application,
            purpose,
            safety,
            target,
            action,
        })
    }

    /// The consequence class the existing bound-approval path must enforce.
    ///
    /// The explicit safety field is authoritative, but obvious words and token
    /// shapes can only make the result stricter. This is not advertised as a
    /// semantic classifier; it is a fail-closed backstop for a caller that
    /// labels "submit payment" as ordinary.
    pub fn confirmation_reason(&self) -> Option<IrreversibleReason> {
        match self.safety {
            UiSafety::SpendingMoney => return Some(IrreversibleReason::Spends),
            UiSafety::TouchingSecrets => return Some(IrreversibleReason::TouchesSecrets),
            UiSafety::Ordinary => {}
        }
        let purpose = self.purpose.to_ascii_lowercase();
        if contains_phrase(
            &purpose,
            &[
                "submit payment",
                "make payment",
                "pay invoice",
                "complete purchase",
                "confirm purchase",
                "place order",
                "confirm order",
                "send money",
                "transfer money",
                "buy now",
                "checkout",
                "start subscription",
                "confirm subscription",
            ],
        ) {
            return Some(IrreversibleReason::Spends);
        }
        if contains_phrase(
            &purpose,
            &[
                "password",
                "passcode",
                "credential",
                "api key",
                "access token",
                "private key",
                "seed phrase",
                "2fa code",
                "verification code",
            ],
        ) {
            return Some(IrreversibleReason::TouchesSecrets);
        }
        if let Some(reason) = self
            .target
            .as_ref()
            .and_then(UiSemanticTarget::confirmation_reason)
        {
            return Some(reason);
        }
        match &self.action {
            UiAction::TypeText { text } if text_looks_like_secret(text) => {
                Some(IrreversibleReason::TouchesSecrets)
            }
            action
                if action_can_submit(action)
                    && self
                        .target
                        .as_ref()
                        .is_none_or(|target| !target.is_unambiguous()) =>
            {
                Some(IrreversibleReason::Spends)
            }
            _ => None,
        }
    }

    /// Reclassify using metadata read by the host, not metadata supplied by
    /// the model. Observed semantics can only make the request stricter.
    pub fn confirmation_reason_for_observed_target(
        &self,
        observed: &UiSemanticTarget,
    ) -> Option<IrreversibleReason> {
        self.confirmation_reason()
            .or_else(|| observed.confirmation_reason())
    }

    pub fn requires_semantic_target(&self) -> bool {
        !matches!(self.action, UiAction::Scroll { .. })
    }
}

pub fn action_can_submit(action: &UiAction) -> bool {
    matches!(
        action,
        UiAction::Click { .. }
            | UiAction::PressKey {
                key: UiKey::Enter | UiKey::Space,
                ..
            }
    )
}

pub fn confirmation_reason(arguments: &Value) -> Result<Option<IrreversibleReason>, String> {
    Ok(UiActionRequest::parse(arguments)?.confirmation_reason())
}

/// Render a protected UI event without putting typed secret bytes on the card.
///
/// The approval binding still signs the complete typed arguments. The visible
/// detail names the application, event, purpose, consequence class, and for
/// text only its character count plus digest, so the card can identify the
/// exact bytes without becoming another place credentials are copied in clear.
pub fn protected_action_approval(arguments: &Value) -> Result<DerivedApproval, String> {
    let request = UiActionRequest::parse(arguments)?;
    let reason = request
        .confirmation_reason()
        .ok_or_else(|| "ordinary UI actions do not need an approval".to_string())?;
    let consequence = match reason {
        IrreversibleReason::Spends => {
            return Err("spending actions are disabled for E.E.V.E. UI control".into());
        }
        IrreversibleReason::TouchesSecrets => {
            "May read, enter, expose, or change secret material in the frontmost application"
        }
        other => return Err(format!("unsupported UI approval reason: {other:?}")),
    };
    let action_summary = match &request.action {
        UiAction::Click {
            x,
            y,
            button,
            clicks,
        } => format!("{} {} click(s) at ({x}, {y})", button.as_str(), clicks),
        UiAction::TypeText { text } => {
            let digest = format!("{:x}", Sha256::digest(text.as_bytes()));
            format!(
                "type protected text ({} characters, sha256 {})",
                text.chars().count(),
                &digest[..16]
            )
        }
        UiAction::PressKey { key, modifiers } => {
            let modifiers = modifiers
                .iter()
                .map(|modifier| modifier.as_str())
                .collect::<Vec<_>>()
                .join("+");
            if modifiers.is_empty() {
                format!("press {}", key.as_str())
            } else {
                format!("press {modifiers}+{}", key.as_str())
            }
        }
        UiAction::Scroll { direction, amount } => {
            format!("scroll {} {amount} line(s)", direction.as_str())
        }
    };
    let target_summary = request.target.as_ref().map_or_else(
        || "unverified semantic target".to_string(),
        |target| {
            let mut parts = vec![format!("role {}", target.role)];
            if let Some(title) = &target.title {
                parts.push(format!("title {title}"));
            }
            if let Some(description) = &target.description {
                parts.push(format!("description {description}"));
            }
            if let Some(value) = &target.value {
                let digest = format!("{:x}", Sha256::digest(value.as_bytes()));
                parts.push(format!(
                    "non-text value ({} characters, sha256 {})",
                    value.chars().count(),
                    &digest[..16]
                ));
            }
            parts.join(", ")
        },
    );
    Ok(DerivedApproval {
        proposed_action: format!("In {}: {action_summary}", request.application),
        consequence: consequence.into(),
        exact_scope: format!(
            "machine:ui_action:{}:{}",
            request.application,
            request.action.as_str()
        ),
        detail: vec![ApprovalDetailSection {
            heading: "Exact protected UI event".into(),
            kind: ApprovalDetailKind::Plain,
            body: format!(
                "Application: {}\nPurpose: {}\nSafety: {}\nTarget: {}\nEvent: {}",
                request.application,
                request.purpose,
                request.safety.as_str(),
                target_summary,
                action_summary
            ),
        }],
    })
}

pub(crate) fn required_text<'a>(arguments: &'a Value, key: &str) -> Result<&'a str, String> {
    arguments
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| format!("input.{key} is required"))
}

pub(crate) fn required_bounded_text(
    arguments: &Value,
    key: &str,
    maximum: usize,
) -> Result<String, String> {
    let value = required_text(arguments, key)?;
    if value.chars().count() > maximum {
        return Err(format!("input.{key} is longer than allowed"));
    }
    Ok(value.to_string())
}

fn optional_bounded_text(
    arguments: &Value,
    key: &str,
    maximum: usize,
) -> Result<Option<String>, String> {
    let Some(raw) = arguments.get(key) else {
        return Ok(None);
    };
    let value = raw
        .as_str()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| format!("input.target.{key} must be a non-empty string when supplied"))?;
    if value.chars().count() > maximum {
        return Err(format!("input.target.{key} is longer than allowed"));
    }
    Ok(Some(value.to_string()))
}

fn normalize_optional_text(value: Option<String>) -> Option<String> {
    value.and_then(|value| {
        let trimmed = value.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_string())
    })
}

fn bounded_u64(arguments: &Value, key: &str, minimum: u64, maximum: u64) -> Result<u64, String> {
    let value = arguments
        .get(key)
        .and_then(Value::as_u64)
        .ok_or_else(|| format!("input.{key} is required and must be an integer"))?;
    if !(minimum..=maximum).contains(&value) {
        return Err(format!("input.{key} is outside the allowed range"));
    }
    Ok(value)
}

pub(crate) fn bounded_i64(
    arguments: &Value,
    key: &str,
    minimum: i64,
    maximum: i64,
) -> Result<i64, String> {
    let value = arguments
        .get(key)
        .and_then(Value::as_i64)
        .ok_or_else(|| format!("input.{key} is required and must be an integer"))?;
    if !(minimum..=maximum).contains(&value) {
        return Err(format!("input.{key} is outside the allowed range"));
    }
    Ok(value)
}

pub(crate) fn optional_bounded_u64(
    arguments: &Value,
    key: &str,
    default: u64,
    minimum: u64,
    maximum: u64,
) -> Result<u64, String> {
    match arguments.get(key) {
        Some(_) => bounded_u64(arguments, key, minimum, maximum),
        None => Ok(default),
    }
}

pub(crate) fn reject_unknown_fields<'a>(
    fields: impl Iterator<Item = &'a str>,
    allowed: &[&str],
) -> Result<(), String> {
    for field in fields {
        if !allowed.contains(&field) {
            return Err(format!("input.{field} is not allowed for this UI action"));
        }
    }
    Ok(())
}

pub(crate) fn contains_phrase(text: &str, phrases: &[&str]) -> bool {
    phrases.iter().any(|phrase| text.contains(phrase))
}

pub(crate) fn text_looks_like_secret(text: &str) -> bool {
    let trimmed = text.trim();
    let lowered = trimmed.to_ascii_lowercase();
    lowered.contains("-----begin private key-----")
        || lowered.contains("-----begin rsa private key-----")
        || lowered.starts_with("sk-")
        || lowered.starts_with("sk_live_")
        || lowered.starts_with("rk_live_")
        || lowered.starts_with("ghp_")
        || lowered.starts_with("github_pat_")
        || lowered.starts_with("xoxb-")
        || lowered.starts_with("xoxp-")
        || lowered.starts_with("npm_")
        || lowered.starts_with("pypi-")
        || lowered.starts_with("akia")
        || lowered.starts_with("aiza")
        || (lowered.starts_with("eyj") && trimmed.matches('.').count() == 2)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn ordinary_click() -> Value {
        json!({
            "application": "Safari",
            "purpose": "open the visible settings button",
            "safety": "ordinary",
            "action": "click",
            "target": {"role":"AXButton","title":"Settings"},
            "x": 300,
            "y": 240
        })
    }

    #[test]
    fn parses_each_bounded_action_shape() {
        assert!(matches!(
            UiActionRequest::parse(&ordinary_click()).unwrap().action,
            UiAction::Click { x: 300, y: 240, .. }
        ));
        let mut secondary_display = ordinary_click();
        secondary_display["x"] = json!(-300);
        assert!(matches!(
            UiActionRequest::parse(&secondary_display).unwrap().action,
            UiAction::Click { x: -300, .. }
        ));
        assert!(matches!(
            UiActionRequest::parse(&json!({
                "application":"TextEdit","purpose":"write the requested note",
                "safety":"ordinary","action":"type_text","text":"hello",
                "target":{"role":"AXTextArea","description":"document body"}
            }))
            .unwrap()
            .action,
            UiAction::TypeText { .. }
        ));
        assert!(matches!(
            UiActionRequest::parse(&json!({
                "application":"Safari","purpose":"select the address bar",
                "safety":"ordinary","action":"press_key","key":"l",
                "modifiers":["command"],
                "target":{"role":"AXWebArea","title":"Example"}
            }))
            .unwrap()
            .action,
            UiAction::PressKey { .. }
        ));
        assert!(matches!(
            UiActionRequest::parse(&json!({
                "application":"Safari","purpose":"read the next visible section",
                "safety":"ordinary","action":"scroll","direction":"down"
            }))
            .unwrap()
            .action,
            UiAction::Scroll { amount: 3, .. }
        ));
    }

    #[test]
    fn action_specific_fields_fail_closed() {
        let mut invalid = ordinary_click();
        invalid["text"] = json!("this must not be silently ignored");
        assert!(
            UiActionRequest::parse(&invalid)
                .unwrap_err()
                .contains("not allowed")
        );
        let mut off_screen = ordinary_click();
        off_screen["x"] = json!(UI_COORDINATE_MAX + 1);
        assert!(
            UiActionRequest::parse(&off_screen)
                .unwrap_err()
                .contains("outside the allowed range")
        );
    }

    #[test]
    fn money_and_secrets_are_never_classified_as_ordinary() {
        let mut payment = ordinary_click();
        payment["purpose"] = json!("submit payment");
        assert_eq!(
            confirmation_reason(&payment).unwrap(),
            Some(IrreversibleReason::Spends)
        );

        let secret = json!({
            "application":"Safari","purpose":"fill the selected field",
            "safety":"ordinary","action":"type_text","text":"ghp_1234567890"
        });
        assert_eq!(
            confirmation_reason(&secret).unwrap(),
            Some(IrreversibleReason::TouchesSecrets)
        );

        let semantic_payment = json!({
            "application":"Safari","purpose":"continue",
            "safety":"ordinary","action":"click","x":300,"y":240,
            "target":{"role":"AXButton","title":"Place order"}
        });
        assert_eq!(
            confirmation_reason(&semantic_payment).unwrap(),
            Some(IrreversibleReason::Spends)
        );
    }

    #[test]
    fn ordinary_navigation_needs_no_confirmation() {
        assert_eq!(confirmation_reason(&ordinary_click()).unwrap(), None);
    }

    #[test]
    fn submit_capable_events_without_unambiguous_semantics_fail_closed() {
        let mut missing = ordinary_click();
        missing.as_object_mut().unwrap().remove("target");
        assert_eq!(
            confirmation_reason(&missing).unwrap(),
            Some(IrreversibleReason::Spends)
        );

        let enter = json!({
            "application":"Safari","purpose":"continue","safety":"ordinary",
            "action":"press_key","key":"enter",
            "target":{"role":"AXButton"}
        });
        assert_eq!(
            confirmation_reason(&enter).unwrap(),
            Some(IrreversibleReason::Spends)
        );
    }

    #[test]
    fn target_values_are_bounded_to_non_text_controls() {
        let text_value = json!({
            "application":"Safari","purpose":"continue","safety":"ordinary",
            "action":"press_key","key":"tab",
            "target":{"role":"AXTextField","title":"Email","value":"owner@example.com"}
        });
        assert!(UiActionRequest::parse(&text_value).is_err());

        let checkbox = json!({
            "application":"Safari","purpose":"toggle notifications","safety":"ordinary",
            "action":"press_key","key":"space",
            "target":{"role":"AXCheckBox","title":"Notifications","value":"0"}
        });
        assert!(UiActionRequest::parse(&checkbox).is_ok());
    }

    #[test]
    fn protected_approval_is_exact_without_echoing_secret_text() {
        let arguments = json!({
            "application":"Safari",
            "purpose":"enter the requested API key",
            "safety":"touching_secrets",
            "action":"type_text",
            "text":"sk-do-not-echo"
        });
        let approval = protected_action_approval(&arguments).unwrap();
        let rendered = format!("{approval:?}");
        assert!(approval.proposed_action.contains("Safari"));
        assert!(approval.proposed_action.contains("sha256"));
        assert!(!rendered.contains("sk-do-not-echo"));
    }
}
