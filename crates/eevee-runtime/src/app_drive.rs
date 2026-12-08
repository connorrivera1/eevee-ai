//! The typed contract for driving one application with addressed events.
//!
//! `ui_control` posts to the system HID stream, which is why it demands the
//! target be frontmost: an HID event lands wherever the cursor happens to be,
//! and frontmost-plus-reverify is the only way to prove it landed where Eevee
//! thought. This contract is for the other delivery mechanism — events posted
//! to one application's process — where the addressing itself is the proof.
//! A click delivered to Safari's PID cannot land in Mail, whatever the owner's
//! own cursor is doing, and the owner's cursor is exactly what this feature
//! never touches.
//!
//! This module deliberately contains no CoreGraphics or window-server calls.
//! It owns the parts that must be identical in the registry, the approval
//! path, and the desktop executor: action shape, coordinate bounds, session
//! discipline, and consequence classification. The desktop app owns the
//! attach, the capture, and the posting.
//!
//! # Coordinates are window points
//!
//! Every coordinate in this contract is a point offset from the driven
//! window's own top-left corner, because that is the coordinate space of the
//! screenshot Eevee is looking at when she chooses one. The executor owns the
//! translation to global screen points, using window bounds it reads itself
//! at post time — never bounds the model remembered from an earlier look.
//!
//! # A session, not a stream
//!
//! Driving starts with an explicit attach and ends with an explicit release,
//! an owner stop, or the session bounds below — whichever comes first. The
//! bounds are not a rate limit on usefulness; they are what makes "she can
//! drive an app" different from "she is always driving the machine". Every
//! attach names one application, and everything posted before the release is
//! addressed to that application alone.

use crate::ui_control::{
    UiKey, UiModifier, UiMouseButton, UiSafety, UiScrollDirection, bounded_i64, contains_phrase,
    optional_bounded_u64, reject_unknown_fields, required_bounded_text, required_text,
    text_looks_like_secret,
};
use eevee_actions::reversal::IrreversibleReason;
use eevee_kernel::{ApprovalDetailKind, ApprovalDetailSection, DerivedApproval};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

pub const DRIVE_APPLICATION_MAX_CHARS: usize = 120;
pub const DRIVE_PURPOSE_MAX_CHARS: usize = 240;
pub const DRIVE_TEXT_MAX_CHARS: usize = 2_000;
/// Window-local, so never negative and never past any real window's far edge.
pub const DRIVE_COORDINATE_MAX: i64 = 16_384;
pub const DRIVE_SCROLL_MAX_LINES: u64 = 20;

/// One attach may post this many events before it must release and re-attach.
///
/// Generous for any errand — filling a form is a dozen events, not two
/// hundred — and each re-attach is a fresh audit row, so a long possession is
/// a visible sequence of deliberate ones rather than one open-ended grant.
pub const DRIVE_MAX_ACTIONS_PER_SESSION: u64 = 200;

/// A session that has outlived this is released whether or not she asked.
pub const DRIVE_SESSION_MAX_SECONDS: i64 = 900;

/// The floor between posted events.
///
/// Not pacing for politeness: a bound on how fast a driving loop can run away
/// from the owner watching it. The visible cursor glide spends most of this
/// anyway, so a well-behaved session never notices the floor exists.
pub const DRIVE_MIN_ACTION_INTERVAL_MS: i64 = 250;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DriveAction {
    /// Begin a session: name the application whose window she will drive.
    Attach {
        application: String,
    },
    /// A fresh screenshot of the driven window, nothing posted.
    Look,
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
        /// Where in the window the wheel event is addressed. Defaults to the
        /// window's centre when she does not say.
        x: Option<i64>,
        y: Option<i64>,
    },
    Drag {
        from_x: i64,
        from_y: i64,
        to_x: i64,
        to_y: i64,
    },
    /// End the session and take the overlays down.
    Release,
}

impl DriveAction {
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Attach { .. } => "attach",
            Self::Look => "look",
            Self::Click { .. } => "click",
            Self::TypeText { .. } => "type_text",
            Self::PressKey { .. } => "press_key",
            Self::Scroll { .. } => "scroll",
            Self::Drag { .. } => "drag",
            Self::Release => "release",
        }
    }

    /// The actions that post an input event into the driven application.
    pub const fn posts_input(&self) -> bool {
        !matches!(self, Self::Attach { .. } | Self::Look | Self::Release)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DriveRequest {
    pub purpose: String,
    pub safety: UiSafety,
    pub action: DriveAction,
}

impl DriveRequest {
    pub fn parse(arguments: &Value) -> Result<Self, String> {
        let object = arguments
            .as_object()
            .ok_or_else(|| "drive input must be an object".to_string())?;
        let purpose = required_bounded_text(arguments, "purpose", DRIVE_PURPOSE_MAX_CHARS)?;
        let safety = match required_text(arguments, "safety")? {
            "ordinary" => UiSafety::Ordinary,
            "spending_money" => UiSafety::SpendingMoney,
            "touching_secrets" => UiSafety::TouchingSecrets,
            _ => {
                return Err(
                    "input.safety must be ordinary, spending_money, or touching_secrets".into(),
                );
            }
        };
        let action_name = required_text(arguments, "action")?;

        let action = match action_name {
            "attach" => {
                reject_unknown_fields(
                    object.keys().map(String::as_str),
                    &allowed_with(&["application"]),
                )?;
                DriveAction::Attach {
                    application: required_bounded_text(
                        arguments,
                        "application",
                        DRIVE_APPLICATION_MAX_CHARS,
                    )?,
                }
            }
            "look" => {
                reject_unknown_fields(object.keys().map(String::as_str), &allowed_with(&[]))?;
                DriveAction::Look
            }
            "click" => {
                reject_unknown_fields(
                    object.keys().map(String::as_str),
                    &allowed_with(&["x", "y", "button", "clicks"]),
                )?;
                let x = bounded_i64(arguments, "x", 0, DRIVE_COORDINATE_MAX)?;
                let y = bounded_i64(arguments, "y", 0, DRIVE_COORDINATE_MAX)?;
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
                DriveAction::Click {
                    x,
                    y,
                    button,
                    clicks,
                }
            }
            "type_text" => {
                reject_unknown_fields(object.keys().map(String::as_str), &allowed_with(&["text"]))?;
                DriveAction::TypeText {
                    text: required_bounded_text(arguments, "text", DRIVE_TEXT_MAX_CHARS)?,
                }
            }
            "press_key" => {
                reject_unknown_fields(
                    object.keys().map(String::as_str),
                    &allowed_with(&["key", "modifiers"]),
                )?;
                let key = parse_key(required_text(arguments, "key")?)?;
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
                    modifiers.insert(parse_modifier(value)?);
                }
                DriveAction::PressKey {
                    key,
                    modifiers: modifiers.into_iter().collect(),
                }
            }
            "scroll" => {
                reject_unknown_fields(
                    object.keys().map(String::as_str),
                    &allowed_with(&["direction", "amount", "x", "y"]),
                )?;
                let direction = match required_text(arguments, "direction")? {
                    "up" => UiScrollDirection::Up,
                    "down" => UiScrollDirection::Down,
                    "left" => UiScrollDirection::Left,
                    "right" => UiScrollDirection::Right,
                    _ => return Err("input.direction must be up, down, left, or right".into()),
                };
                let amount =
                    optional_bounded_u64(arguments, "amount", 3, 1, DRIVE_SCROLL_MAX_LINES)?;
                let x = optional_coordinate(arguments, "x")?;
                let y = optional_coordinate(arguments, "y")?;
                DriveAction::Scroll {
                    direction,
                    amount,
                    x,
                    y,
                }
            }
            "drag" => {
                reject_unknown_fields(
                    object.keys().map(String::as_str),
                    &allowed_with(&["from_x", "from_y", "to_x", "to_y"]),
                )?;
                DriveAction::Drag {
                    from_x: bounded_i64(arguments, "from_x", 0, DRIVE_COORDINATE_MAX)?,
                    from_y: bounded_i64(arguments, "from_y", 0, DRIVE_COORDINATE_MAX)?,
                    to_x: bounded_i64(arguments, "to_x", 0, DRIVE_COORDINATE_MAX)?,
                    to_y: bounded_i64(arguments, "to_y", 0, DRIVE_COORDINATE_MAX)?,
                }
            }
            "release" => {
                reject_unknown_fields(object.keys().map(String::as_str), &allowed_with(&[]))?;
                DriveAction::Release
            }
            _ => {
                return Err(
                    "input.action must be attach, look, click, type_text, press_key, scroll, \
                     drag, or release"
                        .into(),
                );
            }
        };

        Ok(Self {
            purpose,
            safety,
            action,
        })
    }

    /// The consequence class the bound-approval path must enforce.
    ///
    /// Same philosophy as `ui_control`: the explicit safety field is
    /// authoritative, and obvious words and token shapes only make the result
    /// stricter. Pixel-driven clicking cannot always name the control it is
    /// about to press the way the frontmost path can, so the executor adds one
    /// more check this contract cannot: a scoped Accessibility read of the
    /// control under the point, inside the driven application, whose observed
    /// title feeds `UiSemanticTarget::confirmation_reason`.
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
        match &self.action {
            DriveAction::TypeText { text } if text_looks_like_secret(text) => {
                Some(IrreversibleReason::TouchesSecrets)
            }
            _ => None,
        }
    }
}

/// The consequence class of a drive call, for the dispatcher's dynamic gate.
///
/// The mirror of `ui_control::confirmation_reason`, so the machine-access
/// dispatcher classifies a drive event the same way it classifies a UI event
/// before deciding whether a bound approval is required.
pub fn confirmation_reason(arguments: &Value) -> Result<Option<IrreversibleReason>, String> {
    Ok(DriveRequest::parse(arguments)?.confirmation_reason())
}

/// Render a protected drive event without putting typed secret bytes on the
/// card. Same rule as `ui_control::protected_action_approval`: the binding
/// signs the complete typed arguments; the visible card identifies exact
/// bytes by count and digest rather than copying them somewhere legible.
pub fn protected_drive_approval(arguments: &Value) -> Result<DerivedApproval, String> {
    let request = DriveRequest::parse(arguments)?;
    let reason = request
        .confirmation_reason()
        .ok_or_else(|| "ordinary drive actions do not need an approval".to_string())?;
    let consequence = match reason {
        IrreversibleReason::Spends => {
            return Err("spending actions are disabled for E.E.V.E. application control".into());
        }
        IrreversibleReason::TouchesSecrets => {
            "May read, enter, expose, or change secret material in the driven application"
        }
        other => return Err(format!("unsupported drive approval reason: {other:?}")),
    };
    let action_summary = match &request.action {
        DriveAction::Attach { application } => format!("attach to {application}"),
        DriveAction::Look => "look at the driven window".into(),
        DriveAction::Click {
            x,
            y,
            button,
            clicks,
        } => format!(
            "{} {clicks} click(s) at window point ({x}, {y})",
            button.as_str()
        ),
        DriveAction::TypeText { text } => {
            let digest = format!("{:x}", Sha256::digest(text.as_bytes()));
            format!(
                "type protected text ({} characters, sha256 {})",
                text.chars().count(),
                &digest[..16]
            )
        }
        DriveAction::PressKey { key, modifiers } => {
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
        DriveAction::Scroll {
            direction, amount, ..
        } => format!("scroll {} {amount} line(s)", direction.as_str()),
        DriveAction::Drag {
            from_x,
            from_y,
            to_x,
            to_y,
        } => format!("drag from ({from_x}, {from_y}) to ({to_x}, {to_y})"),
        DriveAction::Release => "release the driven application".into(),
    };
    Ok(DerivedApproval {
        proposed_action: format!("While driving an app: {action_summary}"),
        consequence: consequence.into(),
        exact_scope: format!("machine:drive_app:{}", request.action.as_str()),
        detail: vec![ApprovalDetailSection {
            heading: "Exact protected drive event".into(),
            kind: ApprovalDetailKind::Plain,
            body: format!(
                "Purpose: {}\nSafety: {}\nEvent: {}",
                request.purpose,
                request.safety.as_str(),
                action_summary
            ),
        }],
    })
}

/// The fields every action tolerates, plus that action's own.
///
/// `application` is in the common set even though only `attach` reads it. It
/// was action-specific at first and the strictness bought nothing: naming the
/// app you are driving is the natural thing to include on every call, so she
/// did, and got `input.application is not allowed for this UI action` back on a
/// perfectly sensible request. Rejecting a redundant but TRUE statement of what
/// is being driven is pedantry, not safety — the executor drives whatever the
/// session attached to regardless, so an extra mention cannot mislead it.
fn allowed_with<'a>(extra: &[&'a str]) -> Vec<&'a str> {
    let mut fields: Vec<&str> = vec!["purpose", "safety", "action", "application"];
    fields.extend_from_slice(extra);
    fields
}

fn optional_coordinate(arguments: &Value, key: &str) -> Result<Option<i64>, String> {
    match arguments.get(key) {
        Some(_) => bounded_i64(arguments, key, 0, DRIVE_COORDINATE_MAX).map(Some),
        None => Ok(None),
    }
}

fn parse_key(value: &str) -> Result<UiKey, String> {
    Ok(match value {
        "enter" => UiKey::Enter,
        "tab" => UiKey::Tab,
        "escape" => UiKey::Escape,
        "space" => UiKey::Space,
        "backspace" => UiKey::Backspace,
        "delete" => UiKey::Delete,
        "up" => UiKey::Up,
        "down" => UiKey::Down,
        "left" => UiKey::Left,
        "right" => UiKey::Right,
        "page_up" => UiKey::PageUp,
        "page_down" => UiKey::PageDown,
        "home" => UiKey::Home,
        "end" => UiKey::End,
        "a" => UiKey::A,
        "c" => UiKey::C,
        "d" => UiKey::D,
        "e" => UiKey::E,
        "g" => UiKey::G,
        "k" => UiKey::K,
        "n" => UiKey::N,
        "o" => UiKey::O,
        "p" => UiKey::P,
        "s" => UiKey::S,
        "t" => UiKey::T,
        "v" => UiKey::V,
        "x" => UiKey::X,
        "y" => UiKey::Y,
        "f" => UiKey::F,
        "l" => UiKey::L,
        "r" => UiKey::R,
        "w" => UiKey::W,
        "z" => UiKey::Z,
        _ => return Err("input.key is not one of the bounded supported keys".into()),
    })
}

fn parse_modifier(value: &str) -> Result<UiModifier, String> {
    Ok(match value {
        "command" => UiModifier::Command,
        "control" => UiModifier::Control,
        "option" => UiModifier::Option,
        "shift" => UiModifier::Shift,
        _ => return Err("input.modifiers contains an unsupported modifier".into()),
    })
}

/// Why the session refused to go on.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DriveRefusal {
    NoSession,
    SessionExpired,
    TooManyActions,
    TooFast,
}

impl DriveRefusal {
    pub const fn code(self) -> &'static str {
        match self {
            Self::NoSession => "drive_no_session",
            Self::SessionExpired => "drive_session_expired",
            Self::TooManyActions => "drive_session_action_budget_spent",
            Self::TooFast => "drive_action_interval",
        }
    }

    pub fn message(self) -> String {
        match self {
            Self::NoSession => {
                "No application is attached. Attach one first — driving without naming what is \
                 being driven is exactly what this refuses."
                    .into()
            }
            Self::SessionExpired => format!(
                "This drive session is older than {DRIVE_SESSION_MAX_SECONDS} seconds and has \
                 been released. Attach again to continue; the new attach is its own audit entry."
            ),
            Self::TooManyActions => format!(
                "This drive session has posted its {DRIVE_MAX_ACTIONS_PER_SESSION}-action \
                 budget. Release and attach again; the new attach is its own audit entry."
            ),
            Self::TooFast => {
                "Events are being posted faster than the drive floor allows. Look at the result \
                 of the last one before posting the next."
                    .into()
            }
        }
    }
}

/// Whether one more event may be posted into an open session.
///
/// Pure so it is testable to the millisecond. The executor supplies the clock
/// and the session's own record; this owns the decision.
pub fn session_allows_action(
    attached_at_unix_ms: i64,
    actions_posted: u64,
    last_action_at_unix_ms: Option<i64>,
    now_unix_ms: i64,
) -> Result<(), DriveRefusal> {
    if now_unix_ms.saturating_sub(attached_at_unix_ms) > DRIVE_SESSION_MAX_SECONDS * 1_000 {
        return Err(DriveRefusal::SessionExpired);
    }
    if actions_posted >= DRIVE_MAX_ACTIONS_PER_SESSION {
        return Err(DriveRefusal::TooManyActions);
    }
    if let Some(last) = last_action_at_unix_ms
        && now_unix_ms.saturating_sub(last) < DRIVE_MIN_ACTION_INTERVAL_MS
    {
        return Err(DriveRefusal::TooFast);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn attach() -> Value {
        json!({
            "purpose": "open his notes app to add the grocery item he asked for",
            "safety": "ordinary",
            "action": "attach",
            "application": "Notes"
        })
    }

    #[test]
    fn parses_each_bounded_action_shape() {
        assert!(matches!(
            DriveRequest::parse(&attach()).unwrap().action,
            DriveAction::Attach { .. }
        ));
        assert!(matches!(
            DriveRequest::parse(&json!({
                "purpose":"check the result of the last click","safety":"ordinary","action":"look"
            }))
            .unwrap()
            .action,
            DriveAction::Look
        ));
        assert!(matches!(
            DriveRequest::parse(&json!({
                "purpose":"press the visible new-note button","safety":"ordinary",
                "action":"click","x":320,"y":56
            }))
            .unwrap()
            .action,
            DriveAction::Click { x: 320, y: 56, .. }
        ));
        assert!(matches!(
            DriveRequest::parse(&json!({
                "purpose":"write the item into the open note","safety":"ordinary",
                "action":"type_text","text":"oat milk"
            }))
            .unwrap()
            .action,
            DriveAction::TypeText { .. }
        ));
        assert!(matches!(
            DriveRequest::parse(&json!({
                "purpose":"move focus to the search field","safety":"ordinary",
                "action":"press_key","key":"f","modifiers":["command"]
            }))
            .unwrap()
            .action,
            DriveAction::PressKey { .. }
        ));
        assert!(matches!(
            DriveRequest::parse(&json!({
                "purpose":"read further down the list","safety":"ordinary",
                "action":"scroll","direction":"down"
            }))
            .unwrap()
            .action,
            DriveAction::Scroll {
                amount: 3,
                x: None,
                y: None,
                ..
            }
        ));
        assert!(matches!(
            DriveRequest::parse(&json!({
                "purpose":"reorder the item to the top","safety":"ordinary",
                "action":"drag","from_x":100,"from_y":400,"to_x":100,"to_y":80
            }))
            .unwrap()
            .action,
            DriveAction::Drag { to_y: 80, .. }
        ));
        assert!(matches!(
            DriveRequest::parse(&json!({
                "purpose":"done with the errand","safety":"ordinary","action":"release"
            }))
            .unwrap()
            .action,
            DriveAction::Release
        ));
    }

    #[test]
    fn action_specific_fields_fail_closed() {
        let mut smuggled = attach();
        smuggled["text"] = json!("this must not be silently ignored");
        assert!(
            DriveRequest::parse(&smuggled)
                .unwrap_err()
                .contains("not allowed")
        );

        let negative = json!({
            "purpose":"click","safety":"ordinary","action":"click","x":-4,"y":10
        });
        assert!(
            DriveRequest::parse(&negative)
                .unwrap_err()
                .contains("outside the allowed range")
        );

        let missing_app = json!({
            "purpose":"start driving","safety":"ordinary","action":"attach"
        });
        assert!(
            DriveRequest::parse(&missing_app)
                .unwrap_err()
                .contains("application")
        );
    }

    #[test]
    fn money_and_secrets_are_never_classified_as_ordinary() {
        let mut payment = attach();
        payment["purpose"] = json!("complete purchase for the cart");
        assert_eq!(
            DriveRequest::parse(&payment).unwrap().confirmation_reason(),
            Some(IrreversibleReason::Spends)
        );

        let secret = json!({
            "purpose":"fill the field he pointed at","safety":"ordinary",
            "action":"type_text","text":"ghp_1234567890"
        });
        assert_eq!(
            DriveRequest::parse(&secret).unwrap().confirmation_reason(),
            Some(IrreversibleReason::TouchesSecrets)
        );

        let declared = json!({
            "purpose":"as he approved","safety":"spending_money","action":"click","x":10,"y":10
        });
        assert_eq!(
            DriveRequest::parse(&declared)
                .unwrap()
                .confirmation_reason(),
            Some(IrreversibleReason::Spends)
        );
    }

    #[test]
    fn ordinary_driving_needs_no_confirmation() {
        assert_eq!(
            DriveRequest::parse(&attach())
                .unwrap()
                .confirmation_reason(),
            None
        );
    }

    #[test]
    fn the_session_bounds_hold_to_the_millisecond() {
        // Fresh session, first action: allowed.
        assert_eq!(session_allows_action(1_000, 0, None, 2_000), Ok(()));
        // One millisecond under the interval floor: refused.
        assert_eq!(
            session_allows_action(
                1_000,
                1,
                Some(2_000),
                2_000 + DRIVE_MIN_ACTION_INTERVAL_MS - 1
            ),
            Err(DriveRefusal::TooFast)
        );
        // Exactly at the floor: allowed.
        assert_eq!(
            session_allows_action(1_000, 1, Some(2_000), 2_000 + DRIVE_MIN_ACTION_INTERVAL_MS),
            Ok(())
        );
        // The action budget is a hard stop.
        assert_eq!(
            session_allows_action(1_000, DRIVE_MAX_ACTIONS_PER_SESSION, None, 2_000),
            Err(DriveRefusal::TooManyActions)
        );
        // A session past its lifetime refuses even a first action.
        assert_eq!(
            session_allows_action(0, 0, None, DRIVE_SESSION_MAX_SECONDS * 1_000 + 1),
            Err(DriveRefusal::SessionExpired)
        );
    }
}
