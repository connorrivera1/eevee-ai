//! Permission-aware, receipt-producing macOS UI inspection and input.
//!
//! Accessibility establishes the exact frontmost application and semantic
//! identity of the targeted control. `AXValue` is requested only for a tiny
//! allowlist of non-text roles and is never returned in a receipt. CoreGraphics
//! posts one bounded input event; the receipt says exactly that and never
//! claims the application acted on it.

use eevee_actions::reversal::IrreversibleReason;
use eevee_actions::{ExecutionFailure, FailureCategory};
use eevee_runtime::ui_control::{
    UiAction, UiActionRequest, UiKey, UiModifier, UiMouseButton, UiScrollDirection,
    UiSemanticTarget, action_can_submit, role_allows_nonsecret_value,
};
use objc2_app_kit::NSWorkspace;
use objc2_application_services::{AXError, AXIsProcessTrusted, AXUIElement};
use objc2_core_foundation::{CFHash, CFRetained, CFString, CFType, CGPoint};
use objc2_core_graphics::{
    CGEvent, CGEventField, CGEventFlags, CGEventTapLocation, CGEventType, CGMouseButton,
    CGScrollEventUnit,
};
use serde_json::{Value, json};
use std::ptr::NonNull;
use std::thread;
use std::time::Duration;

#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct UiSnapshot {
    application: String,
    application_pid: i32,
    window_identity: Option<usize>,
    window_title: Option<String>,
    focused_role: Option<String>,
    focused_subrole: Option<String>,
    focused_title: Option<String>,
    focused_description: Option<String>,
    focused_identity: Option<usize>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct ResolvedUiTarget {
    semantic: UiSemanticTarget,
    identity: usize,
}

trait UiAutomationBackend {
    fn accessibility_granted(&self) -> bool;
    fn snapshot(&mut self) -> Result<UiSnapshot, ExecutionFailure>;
    fn resolve_action_target(
        &mut self,
        action: &UiAction,
        expected_snapshot: &UiSnapshot,
        expected_semantic: Option<&UiSemanticTarget>,
    ) -> Result<Option<ResolvedUiTarget>, ExecutionFailure>;
    fn post_to_verified_target(
        &mut self,
        action: &UiAction,
        expected: &UiSnapshot,
        resolved_target: Option<&ResolvedUiTarget>,
        expected_semantic: Option<&UiSemanticTarget>,
    ) -> Result<(), ExecutionFailure>;
}

struct SystemUiAutomation;

pub(crate) fn inspect_ui() -> Result<Value, ExecutionFailure> {
    inspect_with_backend(&mut SystemUiAutomation)
}

pub(crate) fn execute_action(
    arguments: &Value,
    protected_action_authorized: bool,
) -> Result<Value, ExecutionFailure> {
    let request = UiActionRequest::parse(arguments)
        .map_err(|message| failure(FailureCategory::Input, "ui_action_invalid", message, false))?;
    execute_with_backend(
        &mut SystemUiAutomation,
        &request,
        protected_action_authorized,
    )
}

fn inspect_with_backend(backend: &mut dyn UiAutomationBackend) -> Result<Value, ExecutionFailure> {
    require_accessibility(backend)?;
    let snapshot = backend.snapshot()?;
    Ok(json!({
        "status": "inspected",
        "application": snapshot.application,
        "window_title": snapshot.window_title,
        "focused_role": snapshot.focused_role,
        "focused_subrole": snapshot.focused_subrole,
        "focused_title": snapshot.focused_title,
        "focused_description": snapshot.focused_description,
        "accessibility_granted": true,
        "field_values_read": false,
    }))
}

fn execute_with_backend(
    backend: &mut dyn UiAutomationBackend,
    request: &UiActionRequest,
    protected_action_authorized: bool,
) -> Result<Value, ExecutionFailure> {
    require_accessibility(backend)?;
    if request.confirmation_reason() == Some(IrreversibleReason::Spends) {
        return Err(failure(
            FailureCategory::Permission,
            "spending_disabled",
            "Eevee is not allowed to spend or move money. No UI event was posted.",
            false,
        ));
    }
    if request.confirmation_reason().is_some() && !protected_action_authorized {
        return Err(failure(
            FailureCategory::Permission,
            "ui_confirmation_required",
            "This UI action may spend money or touch a secret and needs the owner's approval bound to this exact event.",
            false,
        ));
    }

    let snapshot = backend.snapshot()?;
    if !snapshot
        .application
        .trim()
        .eq_ignore_ascii_case(request.application.trim())
    {
        return Err(failure(
            FailureCategory::Environment,
            "ui_target_not_frontmost",
            format!(
                "The exact target application '{}' is not frontmost; '{}' is frontmost.",
                request.application, snapshot.application
            ),
            false,
        ));
    }

    let resolved_target =
        backend.resolve_action_target(&request.action, &snapshot, request.target.as_ref())?;

    if let Some(observed) = resolved_target.as_ref() {
        let observed_reason = request.confirmation_reason_for_observed_target(&observed.semantic);
        if observed_reason == Some(IrreversibleReason::Spends) {
            return Err(failure(
                FailureCategory::Permission,
                "spending_disabled",
                "The verified UI target may spend or move money, so Eevee did not activate it.",
                false,
            ));
        }
        if observed_reason.is_some() && !protected_action_authorized {
            return Err(confirmation_required_failure());
        }
    } else if action_can_submit(&request.action) && !protected_action_authorized {
        return Err(confirmation_required_failure());
    }

    if request.requires_semantic_target() {
        let expected = request
            .target
            .as_ref()
            .filter(|target| target.is_unambiguous());
        let Some(expected) = expected else {
            return Err(failure(
                FailureCategory::Environment,
                "ui_semantic_target_unverified",
                "The event has no unambiguous bounded Accessibility target identity. No event was posted.",
                false,
            ));
        };
        let Some(observed) = resolved_target.as_ref() else {
            return Err(failure(
                FailureCategory::Environment,
                "ui_semantic_target_unverified",
                "Accessibility could not resolve the event's exact semantic target. No event was posted.",
                false,
            ));
        };
        if &observed.semantic != expected {
            return Err(semantic_target_changed_failure());
        }
    }

    if matches!(request.action, UiAction::TypeText { .. }) {
        let role = snapshot.focused_role.as_deref().unwrap_or_default();
        let subrole = snapshot.focused_subrole.as_deref().unwrap_or_default();
        if is_secure_control(role, subrole) && !protected_action_authorized {
            return Err(failure(
                FailureCategory::Permission,
                "ui_confirmation_required",
                "The focused control is a secure field. Retry with safety 'touching_secrets' so the owner can approve the exact event.",
                false,
            ));
        }
        if !is_text_control(role, subrole) {
            return Err(failure(
                FailureCategory::Environment,
                "ui_text_target_unverified",
                format!(
                    "The focused control is not a verified text input (role '{}', subrole '{}').",
                    role, subrole
                ),
                false,
            ));
        }
    }

    // The backend re-resolves the target immediately before posting. For a
    // click it also proves the element under the global point belongs to the
    // focused application's PID; a frontmost-window snapshot alone cannot.
    backend.post_to_verified_target(
        &request.action,
        &snapshot,
        resolved_target.as_ref(),
        request.target.as_ref(),
    )?;
    Ok(json!({
        "status": "input_posted",
        "action": request.action.as_str(),
        "application": snapshot.application,
        "window_title": snapshot.window_title,
        "accessibility_granted": true,
        "input_posted": true,
        "resulting_state_verified": false,
        "verification_note": "The input event was posted. Inspect the UI again to verify the resulting application state.",
    }))
}

fn confirmation_required_failure() -> ExecutionFailure {
    failure(
        FailureCategory::Permission,
        "ui_confirmation_required",
        "This UI action may spend money or touch a secret and needs the owner's approval bound to this exact event.",
        false,
    )
}

fn semantic_target_changed_failure() -> ExecutionFailure {
    failure(
        FailureCategory::Environment,
        "ui_semantic_target_changed_before_post",
        "The bounded Accessibility role, title, description, or approved non-text value did not exactly match. No event was posted.",
        false,
    )
}

fn require_accessibility(backend: &dyn UiAutomationBackend) -> Result<(), ExecutionFailure> {
    if backend.accessibility_granted() {
        Ok(())
    } else {
        Err(failure(
            FailureCategory::Permission,
            "ui_accessibility_not_granted",
            "macOS Accessibility permission is not granted to this exact Eevee app identity. No input was posted.",
            false,
        ))
    }
}

fn is_secure_control(role: &str, subrole: &str) -> bool {
    role.to_ascii_lowercase().contains("secure") || subrole.to_ascii_lowercase().contains("secure")
}

fn is_text_control(role: &str, subrole: &str) -> bool {
    [role, subrole].iter().any(|value| {
        matches!(
            value.to_ascii_lowercase().as_str(),
            "axtextfield" | "axtextarea" | "axcombobox" | "axsearchfield" | "axsecuretextfield"
        )
    })
}

impl UiAutomationBackend for SystemUiAutomation {
    fn accessibility_granted(&self) -> bool {
        // Non-prompting on purpose. A tool invocation must not summon a TCC
        // dialog and then pretend the requested event is merely delayed.
        unsafe { AXIsProcessTrusted() }
    }

    fn snapshot(&mut self) -> Result<UiSnapshot, ExecutionFailure> {
        let system = unsafe { AXUIElement::new_system_wide() };
        let (application, application_pid, workspace_name) = match copy_focus_element(
            &system,
            "AXFocusedApplication",
        )? {
            Some(application) => {
                let pid = element_pid(&application)?;
                (application, pid, None)
            }
            None => {
                let front = frontmost_application().ok_or_else(|| {
                        failure(
                            FailureCategory::Environment,
                            "ui_focus_unavailable",
                            "macOS reported no focused application through Accessibility and no frontmost application through LaunchServices.",
                            true,
                        )
                    })?;
                (front.element, front.pid, Some(front.name))
            }
        };
        let application_name = copy_string_attribute(&application, "AXTitle")?
            .or(workspace_name)
            .ok_or_else(|| {
                failure(
                    FailureCategory::Environment,
                    "ui_application_name_unavailable",
                    "The focused application did not expose its name through Accessibility.",
                    true,
                )
            })?;
        let window = copy_element_attribute(&application, "AXFocusedWindow")?;
        let focused = focused_ui_element(&system, application_pid)?;

        Ok(UiSnapshot {
            application: application_name,
            application_pid,
            window_identity: window.as_deref().map(element_identity),
            window_title: window
                .as_deref()
                .map(|element| copy_string_attribute(element, "AXTitle"))
                .transpose()?
                .flatten(),
            focused_role: focused
                .as_deref()
                .map(|element| copy_string_attribute(element, "AXRole"))
                .transpose()?
                .flatten(),
            focused_subrole: focused
                .as_deref()
                .map(|element| copy_string_attribute(element, "AXSubrole"))
                .transpose()?
                .flatten(),
            focused_title: focused
                .as_deref()
                .map(|element| copy_string_attribute(element, "AXTitle"))
                .transpose()?
                .flatten(),
            focused_description: focused
                .as_deref()
                .map(|element| copy_string_attribute(element, "AXDescription"))
                .transpose()?
                .flatten(),
            focused_identity: focused.as_deref().map(element_identity),
        })
    }

    fn resolve_action_target(
        &mut self,
        action: &UiAction,
        expected_snapshot: &UiSnapshot,
        expected_semantic: Option<&UiSemanticTarget>,
    ) -> Result<Option<ResolvedUiTarget>, ExecutionFailure> {
        resolve_system_action_target(action, expected_snapshot, expected_semantic)
    }

    fn post_to_verified_target(
        &mut self,
        action: &UiAction,
        expected: &UiSnapshot,
        resolved_target: Option<&ResolvedUiTarget>,
        expected_semantic: Option<&UiSemanticTarget>,
    ) -> Result<(), ExecutionFailure> {
        let current = self.snapshot()?;
        if current.application_pid != expected.application_pid
            || !current
                .application
                .eq_ignore_ascii_case(expected.application.as_str())
        {
            return Err(target_changed_failure(&current.application));
        }
        if current.window_identity != expected.window_identity {
            return Err(failure(
                FailureCategory::Environment,
                "ui_window_changed_before_post",
                "The focused window changed after inspection. No event was posted.",
                false,
            ));
        }
        if matches!(
            action,
            UiAction::TypeText { .. } | UiAction::PressKey { .. }
        ) && !same_focused_control(&current, expected)
        {
            return Err(failure(
                FailureCategory::Environment,
                "ui_focused_control_changed_before_post",
                "The focused control changed after inspection. No keyboard event was posted.",
                false,
            ));
        }
        let current_target = resolve_system_action_target(action, &current, expected_semantic)?;
        if current_target.as_ref() != resolved_target {
            return Err(semantic_target_changed_failure());
        }
        if matches!(action, UiAction::Scroll { .. }) {
            let cursor_event = CGEvent::new(None).ok_or_else(event_creation_failure)?;
            let point = CGEvent::location(Some(&cursor_event));
            let system = unsafe { AXUIElement::new_system_wide() };
            let element = element_at_position(&system, point.x as f32, point.y as f32)?;
            if element_pid(&element)? != current.application_pid {
                return Err(failure(
                    FailureCategory::Environment,
                    "ui_scroll_target_wrong_application",
                    "The UI element under the current pointer does not belong to the exact frontmost application. No scroll event was posted.",
                    false,
                ));
            }
        }
        post_core_graphics(action)
    }
}

fn resolve_system_action_target(
    action: &UiAction,
    expected_snapshot: &UiSnapshot,
    expected_semantic: Option<&UiSemanticTarget>,
) -> Result<Option<ResolvedUiTarget>, ExecutionFailure> {
    let element = match action {
        UiAction::Click { x, y, .. } => {
            let system = unsafe { AXUIElement::new_system_wide() };
            Some(element_at_position(&system, *x as f32, *y as f32)?)
        }
        UiAction::TypeText { .. } | UiAction::PressKey { .. } => {
            let system = unsafe { AXUIElement::new_system_wide() };
            focused_ui_element(&system, expected_snapshot.application_pid)?
        }
        UiAction::Scroll { .. } => None,
    };
    let Some(element) = element else {
        return Ok(None);
    };
    if element_pid(&element)? != expected_snapshot.application_pid {
        let (code, message) = if matches!(action, UiAction::Click { .. }) {
            (
                "ui_click_target_wrong_application",
                "The element under the requested global point does not belong to the exact frontmost application. No event was posted.",
            )
        } else {
            (
                "ui_keyboard_target_wrong_application",
                "The focused keyboard control does not belong to the exact frontmost application. No event was posted.",
            )
        };
        return Err(failure(FailureCategory::Environment, code, message, false));
    }
    let role = copy_string_attribute(&element, "AXRole")?.ok_or_else(|| {
        failure(
            FailureCategory::Environment,
            "ui_semantic_target_unverified",
            "The target did not expose a bounded Accessibility role. No event was posted.",
            false,
        )
    })?;
    let title = copy_string_attribute(&element, "AXTitle")?;
    let description = copy_string_attribute(&element, "AXDescription")?;
    let read_value = expected_semantic
        .and_then(|target| target.value.as_ref())
        .is_some();
    let value = if read_value && role_allows_nonsecret_value(&role) {
        copy_string_attribute(&element, "AXValue")?
    } else {
        None
    };
    let semantic =
        UiSemanticTarget::from_observed(role, title, description, value).map_err(|message| {
            failure(
                FailureCategory::Environment,
                "ui_semantic_target_unverified",
                message,
                false,
            )
        })?;
    Ok(Some(ResolvedUiTarget {
        semantic,
        identity: element_identity(&element),
    }))
}

fn element_identity(element: &AXUIElement) -> usize {
    let value: &CFType = element;
    CFHash(Some(value))
}

fn same_focused_control(current: &UiSnapshot, expected: &UiSnapshot) -> bool {
    current.focused_identity == expected.focused_identity
        && current.focused_role == expected.focused_role
        && current.focused_subrole == expected.focused_subrole
        && current.focused_title == expected.focused_title
        && current.focused_description == expected.focused_description
}

fn target_changed_failure(frontmost: &str) -> ExecutionFailure {
    failure(
        FailureCategory::Environment,
        "ui_target_changed_before_post",
        format!(
            "The frontmost application changed to '{frontmost}' after inspection. No event was posted."
        ),
        false,
    )
}

struct FrontmostApplication {
    element: CFRetained<AXUIElement>,
    pid: i32,
    name: String,
}

/// The active application as LaunchServices itself records it.
///
/// The system-wide element's `AXFocusedApplication` is the answer whenever it
/// has one, and it is the better answer because it is the same tree every
/// later check reads. It does not always have one. It reports `kAXErrorNoValue`
/// while keyboard focus is between applications, and `kAXErrorCannotComplete`
/// when the active application's own Accessibility server does not answer the
/// system-wide element in time — an Electron or Catalyst app that has not
/// published its tree yet does exactly that, indefinitely, while sitting in
/// front of the owner.
///
/// On 2026-08-09 at 00:33 a bounded Command-A aimed at TextEdit came back
/// "macOS did not report a focused application" for that reason. The sentence
/// was true about the system-wide element and useless about the machine: an
/// application was in front of the owner, and the receipt named neither which
/// one nor whether it was the one asked for.
///
/// `NSWorkspace` reads LaunchServices' record of the active application, so it
/// does not depend on any application answering. Nothing downstream is
/// loosened: the name must still equal the requested application, `element_pid`
/// still proves the target belongs to that process, and the whole snapshot is
/// still taken again and compared immediately before any event is posted.
fn frontmost_application() -> Option<FrontmostApplication> {
    let application = NSWorkspace::sharedWorkspace().frontmostApplication()?;
    let pid = application.processIdentifier();
    if pid <= 0 {
        return None;
    }
    let name = application.localizedName()?.to_string();
    Some(FrontmostApplication {
        element: unsafe { AXUIElement::new_application(pid) },
        pid,
        name,
    })
}

/// The focused control, asking the frontmost application directly when the
/// system-wide element has no answer.
///
/// Both elements describe the same control; the application element is simply
/// reachable when the system-wide one is not. The caller proves the returned
/// element's process id against the snapshot, so this cannot widen the reach of
/// an event past the one application.
fn focused_ui_element(
    system: &AXUIElement,
    application_pid: i32,
) -> Result<Option<CFRetained<AXUIElement>>, ExecutionFailure> {
    if let Some(element) = copy_focus_element(system, "AXFocusedUIElement")? {
        return Ok(Some(element));
    }
    let application = unsafe { AXUIElement::new_application(application_pid) };
    copy_focus_element(&application, "AXFocusedUIElement")
}

fn element_pid(element: &AXUIElement) -> Result<i32, ExecutionFailure> {
    let mut pid = 0_i32;
    let status = unsafe { element.pid(NonNull::from(&mut pid)) };
    if status == AXError::Success && pid > 0 {
        Ok(pid)
    } else {
        Err(failure(
            FailureCategory::Environment,
            "ui_target_pid_unavailable",
            format!(
                "Accessibility could not resolve the UI target process (error {}).",
                status.0
            ),
            status == AXError::CannotComplete,
        ))
    }
}

fn element_at_position(
    system: &AXUIElement,
    x: f32,
    y: f32,
) -> Result<CFRetained<AXUIElement>, ExecutionFailure> {
    let mut raw: *const AXUIElement = std::ptr::null();
    let status = unsafe { system.copy_element_at_position(x, y, NonNull::from(&mut raw)) };
    if status != AXError::Success {
        return Err(failure(
            FailureCategory::Environment,
            "ui_click_target_unavailable",
            format!(
                "Accessibility found no UI element at ({x}, {y}) (error {}).",
                status.0
            ),
            status == AXError::CannotComplete,
        ));
    }
    let raw = NonNull::new(raw.cast_mut()).ok_or_else(|| {
        failure(
            FailureCategory::Environment,
            "ui_click_target_unavailable",
            format!("Accessibility returned no UI element at ({x}, {y})."),
            false,
        )
    })?;
    Ok(unsafe { CFRetained::from_raw(raw) })
}

fn copy_element_attribute(
    element: &AXUIElement,
    attribute: &'static str,
) -> Result<Option<CFRetained<AXUIElement>>, ExecutionFailure> {
    element_attribute(copy_attribute(element, attribute), attribute)
}

/// A focus attribute, where "the Accessibility server did not answer" is
/// absence rather than failure.
///
/// `kAXErrorNoValue` and `kAXErrorAttributeUnsupported` already mean absence.
/// For focus specifically, `kAXErrorCannotComplete` means the same thing to a
/// caller that has a second way to find the application: no focus was reported,
/// so ask elsewhere. Every other error still fails the read.
fn copy_focus_element(
    element: &AXUIElement,
    attribute: &'static str,
) -> Result<Option<CFRetained<AXUIElement>>, ExecutionFailure> {
    element_attribute(
        copy_attribute_tolerating_no_answer(element, attribute, true),
        attribute,
    )
}

fn element_attribute(
    read: Result<Option<CFRetained<CFType>>, ExecutionFailure>,
    attribute: &'static str,
) -> Result<Option<CFRetained<AXUIElement>>, ExecutionFailure> {
    read.and_then(|value| match value {
        Some(value) => value.downcast::<AXUIElement>().map(Some).map_err(|_| {
            failure(
                FailureCategory::Environment,
                "ui_accessibility_type_mismatch",
                format!("Accessibility attribute '{attribute}' had an unexpected type."),
                true,
            )
        }),
        None => Ok(None),
    })
}

fn copy_string_attribute(
    element: &AXUIElement,
    attribute: &'static str,
) -> Result<Option<String>, ExecutionFailure> {
    copy_attribute(element, attribute).and_then(|value| match value {
        Some(value) => value
            .downcast::<CFString>()
            .map(|value| Some(value.to_string()))
            .map_err(|_| {
                failure(
                    FailureCategory::Environment,
                    "ui_accessibility_type_mismatch",
                    format!("Accessibility attribute '{attribute}' had an unexpected type."),
                    true,
                )
            }),
        None => Ok(None),
    })
}

fn copy_attribute(
    element: &AXUIElement,
    attribute: &'static str,
) -> Result<Option<CFRetained<CFType>>, ExecutionFailure> {
    copy_attribute_tolerating_no_answer(element, attribute, false)
}

fn copy_attribute_tolerating_no_answer(
    element: &AXUIElement,
    attribute: &'static str,
    no_answer_is_absence: bool,
) -> Result<Option<CFRetained<CFType>>, ExecutionFailure> {
    let attribute = CFString::from_static_str(attribute);
    let mut raw: *const CFType = std::ptr::null();
    let output = NonNull::from(&mut raw);
    let status = unsafe { element.copy_attribute_value(&attribute, output) };
    if matches!(status, AXError::NoValue | AXError::AttributeUnsupported)
        || (no_answer_is_absence && status == AXError::CannotComplete)
    {
        return Ok(None);
    }
    if status != AXError::Success {
        return Err(failure(
            FailureCategory::Environment,
            "ui_accessibility_read_failed",
            format!(
                "Accessibility could not read '{attribute}' (error {}).",
                status.0
            ),
            status == AXError::CannotComplete,
        ));
    }
    let raw = NonNull::new(raw.cast_mut()).ok_or_else(|| {
        failure(
            FailureCategory::Environment,
            "ui_accessibility_empty_value",
            format!("Accessibility returned an empty value for '{attribute}'."),
            true,
        )
    })?;
    Ok(Some(unsafe { CFRetained::from_raw(raw) }))
}

fn post_core_graphics(action: &UiAction) -> Result<(), ExecutionFailure> {
    match action {
        UiAction::Click {
            x,
            y,
            button,
            clicks,
        } => {
            let point = CGPoint::new(*x as f64, *y as f64);
            let (button, down_type, up_type) = match button {
                UiMouseButton::Left => (
                    CGMouseButton::Left,
                    CGEventType::LeftMouseDown,
                    CGEventType::LeftMouseUp,
                ),
                UiMouseButton::Right => (
                    CGMouseButton::Right,
                    CGEventType::RightMouseDown,
                    CGEventType::RightMouseUp,
                ),
            };
            for click in 1..=*clicks {
                let down = CGEvent::new_mouse_event(None, down_type, point, button)
                    .ok_or_else(event_creation_failure)?;
                let up = CGEvent::new_mouse_event(None, up_type, point, button)
                    .ok_or_else(event_creation_failure)?;
                CGEvent::set_integer_value_field(
                    Some(&down),
                    CGEventField::MouseEventClickState,
                    click as i64,
                );
                CGEvent::set_integer_value_field(
                    Some(&up),
                    CGEventField::MouseEventClickState,
                    click as i64,
                );
                CGEvent::post(CGEventTapLocation::HIDEventTap, Some(&down));
                CGEvent::post(CGEventTapLocation::HIDEventTap, Some(&up));
                if click < *clicks {
                    thread::sleep(Duration::from_millis(40));
                }
            }
        }
        UiAction::TypeText { text } => {
            let utf16 = text.encode_utf16().collect::<Vec<_>>();
            let down =
                CGEvent::new_keyboard_event(None, 0, true).ok_or_else(event_creation_failure)?;
            let up =
                CGEvent::new_keyboard_event(None, 0, false).ok_or_else(event_creation_failure)?;
            unsafe {
                CGEvent::keyboard_set_unicode_string(Some(&down), utf16.len() as _, utf16.as_ptr());
                CGEvent::keyboard_set_unicode_string(Some(&up), utf16.len() as _, utf16.as_ptr());
            }
            CGEvent::post(CGEventTapLocation::HIDEventTap, Some(&down));
            CGEvent::post(CGEventTapLocation::HIDEventTap, Some(&up));
        }
        UiAction::PressKey { key, modifiers } => {
            let down = CGEvent::new_keyboard_event(None, virtual_key_code(*key), true)
                .ok_or_else(event_creation_failure)?;
            let up = CGEvent::new_keyboard_event(None, virtual_key_code(*key), false)
                .ok_or_else(event_creation_failure)?;
            let flags = modifier_flags(modifiers);
            CGEvent::set_flags(Some(&down), flags);
            CGEvent::set_flags(Some(&up), flags);
            CGEvent::post(CGEventTapLocation::HIDEventTap, Some(&down));
            CGEvent::post(CGEventTapLocation::HIDEventTap, Some(&up));
        }
        UiAction::Scroll { direction, amount } => {
            let amount = i32::try_from(*amount).unwrap_or(i32::MAX);
            let (vertical, horizontal) = match direction {
                UiScrollDirection::Up => (amount, 0),
                UiScrollDirection::Down => (-amount, 0),
                UiScrollDirection::Left => (0, amount),
                UiScrollDirection::Right => (0, -amount),
            };
            let event = CGEvent::new_scroll_wheel_event2(
                None,
                CGScrollEventUnit::Line,
                2,
                vertical,
                horizontal,
                0,
            )
            .ok_or_else(event_creation_failure)?;
            CGEvent::post(CGEventTapLocation::HIDEventTap, Some(&event));
        }
    }
    Ok(())
}

pub(crate) fn modifier_flags(modifiers: &[UiModifier]) -> CGEventFlags {
    modifiers
        .iter()
        .fold(CGEventFlags::empty(), |flags, modifier| {
            flags
                | match modifier {
                    UiModifier::Command => CGEventFlags::MaskCommand,
                    UiModifier::Control => CGEventFlags::MaskControl,
                    UiModifier::Option => CGEventFlags::MaskAlternate,
                    UiModifier::Shift => CGEventFlags::MaskShift,
                }
        })
}

pub(crate) fn virtual_key_code(key: UiKey) -> u16 {
    match key {
        UiKey::A => 0,
        UiKey::C => 8,
        UiKey::D => 2,
        UiKey::E => 14,
        UiKey::G => 5,
        UiKey::K => 40,
        UiKey::N => 45,
        UiKey::O => 31,
        UiKey::P => 35,
        UiKey::S => 1,
        UiKey::T => 17,
        UiKey::V => 9,
        UiKey::X => 7,
        UiKey::Y => 16,
        UiKey::F => 3,
        UiKey::L => 37,
        UiKey::R => 15,
        UiKey::W => 13,
        UiKey::Z => 6,
        UiKey::Enter => 36,
        UiKey::Tab => 48,
        UiKey::Space => 49,
        UiKey::Backspace => 51,
        UiKey::Escape => 53,
        UiKey::Home => 115,
        UiKey::PageUp => 116,
        UiKey::Delete => 117,
        UiKey::End => 119,
        UiKey::PageDown => 121,
        UiKey::Left => 123,
        UiKey::Right => 124,
        UiKey::Down => 125,
        UiKey::Up => 126,
    }
}

fn event_creation_failure() -> ExecutionFailure {
    failure(
        FailureCategory::Environment,
        "ui_event_creation_failed",
        "CoreGraphics could not create the requested input event. No event was posted.",
        true,
    )
}

fn failure(
    category: FailureCategory,
    code: impl Into<String>,
    message: impl Into<String>,
    retryable: bool,
) -> ExecutionFailure {
    ExecutionFailure {
        category,
        code: code.into(),
        message: message.into(),
        retryable,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eevee_runtime::ui_control::UiSafety;

    #[derive(Default)]
    struct FakeBackend {
        granted: bool,
        snapshot: UiSnapshot,
        action_target: Option<ResolvedUiTarget>,
        final_action_target: Option<ResolvedUiTarget>,
        post_error: Option<ExecutionFailure>,
        posts: usize,
        target_changed_to: Option<String>,
        click_target_matches: bool,
        scroll_target_matches: bool,
        focused_control_changed: bool,
    }

    impl UiAutomationBackend for FakeBackend {
        fn accessibility_granted(&self) -> bool {
            self.granted
        }

        fn snapshot(&mut self) -> Result<UiSnapshot, ExecutionFailure> {
            Ok(self.snapshot.clone())
        }

        fn resolve_action_target(
            &mut self,
            action: &UiAction,
            _expected_snapshot: &UiSnapshot,
            _expected_semantic: Option<&UiSemanticTarget>,
        ) -> Result<Option<ResolvedUiTarget>, ExecutionFailure> {
            if matches!(action, UiAction::Click { .. }) && !self.click_target_matches {
                return Err(failure(
                    FailureCategory::Environment,
                    "ui_click_target_wrong_application",
                    "wrong application",
                    false,
                ));
            }
            Ok(self.action_target.clone())
        }

        fn post_to_verified_target(
            &mut self,
            action: &UiAction,
            _expected: &UiSnapshot,
            resolved_target: Option<&ResolvedUiTarget>,
            _expected_semantic: Option<&UiSemanticTarget>,
        ) -> Result<(), ExecutionFailure> {
            if let Some(application) = &self.target_changed_to {
                return Err(target_changed_failure(application));
            }
            if matches!(
                action,
                UiAction::TypeText { .. } | UiAction::PressKey { .. }
            ) && self.focused_control_changed
            {
                return Err(failure(
                    FailureCategory::Environment,
                    "ui_focused_control_changed_before_post",
                    "focused control changed",
                    false,
                ));
            }
            if matches!(action, UiAction::Scroll { .. }) && !self.scroll_target_matches {
                return Err(failure(
                    FailureCategory::Environment,
                    "ui_scroll_target_wrong_application",
                    "wrong application under pointer",
                    false,
                ));
            }
            let final_target = self
                .final_action_target
                .as_ref()
                .or(self.action_target.as_ref());
            if final_target != resolved_target {
                return Err(semantic_target_changed_failure());
            }
            if let Some(error) = self.post_error.clone() {
                return Err(error);
            }
            self.posts += 1;
            Ok(())
        }
    }

    fn click_request() -> UiActionRequest {
        UiActionRequest {
            application: "Safari".into(),
            purpose: "open the visible settings button".into(),
            safety: UiSafety::Ordinary,
            target: Some(UiSemanticTarget {
                role: "AXButton".into(),
                title: Some("Settings".into()),
                description: None,
                value: None,
            }),
            action: UiAction::Click {
                x: 120,
                y: 80,
                button: UiMouseButton::Left,
                clicks: 1,
            },
        }
    }

    fn safari_backend() -> FakeBackend {
        let semantic = UiSemanticTarget {
            role: "AXButton".into(),
            title: Some("Settings".into()),
            description: None,
            value: None,
        };
        FakeBackend {
            granted: true,
            snapshot: UiSnapshot {
                application: "Safari".into(),
                application_pid: 42,
                window_title: Some("Settings".into()),
                window_identity: Some(7),
                focused_role: Some("AXButton".into()),
                focused_identity: Some(9),
                ..UiSnapshot::default()
            },
            action_target: Some(ResolvedUiTarget {
                semantic,
                identity: 9,
            }),
            click_target_matches: true,
            scroll_target_matches: true,
            ..FakeBackend::default()
        }
    }

    fn semantic_target(role: &str, title: &str, identity: usize) -> ResolvedUiTarget {
        ResolvedUiTarget {
            semantic: UiSemanticTarget {
                role: role.into(),
                title: Some(title.into()),
                description: None,
                value: None,
            },
            identity,
        }
    }

    /// The real window server, not a reconstruction of it.
    ///
    /// This is the exact call that returned "macOS did not report a focused
    /// application" on 2026-08-09; the fake backend above cannot fail that way
    /// because it never touches Accessibility. Ignored by default: it asserts
    /// about whichever application is active on a logged-in console session,
    /// which a build machine does not have. Run it on the owner's Mac with
    /// `cargo test -p eevee-desktop --lib ui_control -- --ignored --nocapture`.
    #[test]
    #[ignore = "needs a logged-in Mac session and Accessibility permission"]
    fn a_live_snapshot_names_the_active_application() {
        assert!(
            SystemUiAutomation.accessibility_granted(),
            "grant this test runner Accessibility permission first"
        );
        let front = frontmost_application().expect("LaunchServices knows the active application");
        assert!(front.pid > 0, "the active application has a real process");
        assert!(!front.name.trim().is_empty(), "and a name to compare");
        assert_eq!(
            element_pid(&front.element).unwrap(),
            front.pid,
            "the element built from that pid answers for that process"
        );

        // Printed, not asserted: on a healthy session the system-wide element
        // answers and the fallback never runs, and both are a pass. What must
        // hold either way is that a snapshot comes back naming a real process.
        let system = unsafe { AXUIElement::new_system_wide() };
        match copy_element_attribute(&system, "AXFocusedApplication") {
            Ok(Some(_)) => println!("system-wide AXFocusedApplication: answered"),
            Ok(None) => {
                println!("system-wide AXFocusedApplication: no value; using LaunchServices")
            }
            Err(error) => println!(
                "system-wide AXFocusedApplication: {}; using LaunchServices",
                error.message
            ),
        }

        let snapshot = SystemUiAutomation
            .snapshot()
            .expect("a snapshot, not a dead end");
        println!(
            "frontmost {} (pid {}) window {:?} focused role {:?}",
            snapshot.application,
            snapshot.application_pid,
            snapshot.window_title,
            snapshot.focused_role
        );
        assert_eq!(snapshot.application_pid, front.pid);
        assert!(!snapshot.application.trim().is_empty());
    }

    #[test]
    fn inspection_never_reads_field_values() {
        let mut backend = safari_backend();
        let output = inspect_with_backend(&mut backend).unwrap();
        assert_eq!(output["field_values_read"], json!(false));
        assert_eq!(output["application"], json!("Safari"));
        assert_eq!(backend.posts, 0);
    }

    #[test]
    fn missing_permission_or_wrong_frontmost_app_posts_nothing() {
        let mut denied = safari_backend();
        denied.granted = false;
        assert_eq!(
            execute_with_backend(&mut denied, &click_request(), false)
                .unwrap_err()
                .code,
            "ui_accessibility_not_granted"
        );
        assert_eq!(denied.posts, 0);

        let mut wrong = safari_backend();
        wrong.snapshot.application = "Mail".into();
        assert_eq!(
            execute_with_backend(&mut wrong, &click_request(), false)
                .unwrap_err()
                .code,
            "ui_target_not_frontmost"
        );
        assert_eq!(wrong.posts, 0);
    }

    #[test]
    fn money_is_disabled_and_secure_fields_remain_bound_to_owner_approval() {
        let mut payment = click_request();
        payment.purpose = "submit payment".into();
        let mut backend = safari_backend();
        assert_eq!(
            execute_with_backend(&mut backend, &payment, false)
                .unwrap_err()
                .code,
            "spending_disabled"
        );
        assert_eq!(backend.posts, 0);

        let mut secure = safari_backend();
        secure.snapshot.focused_role = Some("AXSecureTextField".into());
        let typing = UiActionRequest {
            action: UiAction::TypeText {
                text: "not logged".into(),
            },
            ..click_request()
        };
        assert_eq!(
            execute_with_backend(&mut secure, &typing, false)
                .unwrap_err()
                .code,
            "ui_confirmation_required"
        );
        assert_eq!(secure.posts, 0);
    }

    #[test]
    fn model_labeled_ordinary_place_order_click_posts_nothing() {
        let mut request = click_request();
        request.purpose = "continue".into();
        request.target = Some(semantic_target("AXButton", "Place order", 9).semantic);
        let mut backend = safari_backend();
        backend.action_target = Some(semantic_target("AXButton", "Place order", 9));

        let error = execute_with_backend(&mut backend, &request, false).unwrap_err();
        assert_eq!(error.code, "spending_disabled");
        assert_eq!(backend.posts, 0);
    }

    #[test]
    fn independently_observed_purchase_semantics_override_model_claim() {
        let mut request = click_request();
        request.purpose = "continue".into();
        let mut backend = safari_backend();
        backend.action_target = Some(semantic_target("AXButton", "Place order", 9));

        let error = execute_with_backend(&mut backend, &request, false).unwrap_err();
        assert_eq!(error.code, "spending_disabled");
        assert_eq!(backend.posts, 0);
    }

    #[test]
    fn ordinary_enter_on_purchase_control_posts_nothing() {
        let purchase = semantic_target("AXButton", "Complete purchase", 9);
        let request = UiActionRequest {
            application: "Safari".into(),
            purpose: "continue".into(),
            safety: UiSafety::Ordinary,
            target: Some(purchase.semantic.clone()),
            action: UiAction::PressKey {
                key: UiKey::Enter,
                modifiers: Vec::new(),
            },
        };
        let mut backend = safari_backend();
        backend.action_target = Some(purchase);

        let error = execute_with_backend(&mut backend, &request, false).unwrap_err();
        assert_eq!(error.code, "spending_disabled");
        assert_eq!(backend.posts, 0);
    }

    #[test]
    fn missing_submit_semantics_are_disabled_and_post_nothing() {
        let mut request = click_request();
        request.target = None;
        let mut backend = safari_backend();

        let error = execute_with_backend(&mut backend, &request, false).unwrap_err();
        assert_eq!(error.code, "spending_disabled");
        assert_eq!(backend.posts, 0);
    }

    #[test]
    fn success_reports_only_event_posting_and_sink_failures_propagate() {
        let mut backend = safari_backend();
        let output = execute_with_backend(&mut backend, &click_request(), false).unwrap();
        assert_eq!(output["input_posted"], json!(true));
        assert_eq!(output["resulting_state_verified"], json!(false));
        assert_eq!(backend.posts, 1);

        let mut failed = safari_backend();
        failed.post_error = Some(failure(
            FailureCategory::Environment,
            "event_sink_failed",
            "event sink failed",
            true,
        ));
        assert_eq!(
            execute_with_backend(&mut failed, &click_request(), false)
                .unwrap_err()
                .code,
            "event_sink_failed"
        );
        assert_eq!(failed.posts, 0);
    }

    #[test]
    fn click_ownership_and_last_moment_focus_change_fail_closed() {
        let mut wrong_point = safari_backend();
        wrong_point.click_target_matches = false;
        assert_eq!(
            execute_with_backend(&mut wrong_point, &click_request(), false)
                .unwrap_err()
                .code,
            "ui_click_target_wrong_application"
        );
        assert_eq!(wrong_point.posts, 0);

        let mut changed = safari_backend();
        changed.target_changed_to = Some("Mail".into());
        assert_eq!(
            execute_with_backend(&mut changed, &click_request(), false)
                .unwrap_err()
                .code,
            "ui_target_changed_before_post"
        );
        assert_eq!(changed.posts, 0);

        let mut stale_semantics = safari_backend();
        stale_semantics.final_action_target = Some(semantic_target("AXButton", "Place order", 10));
        assert_eq!(
            execute_with_backend(&mut stale_semantics, &click_request(), false)
                .unwrap_err()
                .code,
            "ui_semantic_target_changed_before_post"
        );
        assert_eq!(stale_semantics.posts, 0);
    }

    #[test]
    fn scroll_refuses_when_pointer_is_over_another_application() {
        let request = UiActionRequest {
            action: UiAction::Scroll {
                direction: UiScrollDirection::Down,
                amount: 3,
            },
            ..click_request()
        };
        let mut backend = safari_backend();
        backend.scroll_target_matches = false;
        assert_eq!(
            execute_with_backend(&mut backend, &request, false)
                .unwrap_err()
                .code,
            "ui_scroll_target_wrong_application"
        );
        assert_eq!(backend.posts, 0);
    }

    #[test]
    fn typing_refuses_when_focus_moves_inside_the_same_application() {
        let request = UiActionRequest {
            action: UiAction::TypeText {
                text: "must not move".into(),
            },
            ..click_request()
        };
        let mut backend = safari_backend();
        backend.snapshot.focused_role = Some("AXTextField".into());
        backend.focused_control_changed = true;
        assert_eq!(
            execute_with_backend(&mut backend, &request, false)
                .unwrap_err()
                .code,
            "ui_focused_control_changed_before_post"
        );
        assert_eq!(backend.posts, 0);
    }
}
