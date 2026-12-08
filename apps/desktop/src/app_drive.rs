//! Driving one macOS application with events addressed to its process.
//!
//! # How this differs from `ui_control`, and why it is a separate module
//!
//! `ui_control` posts to `CGEventTapLocation::HIDEventTap` — the same stream
//! the owner's physical mouse and keyboard feed. An event there lands wherever
//! the system cursor is and in whatever app is frontmost, which is why that
//! module spends most of its length proving the target is frontmost and
//! re-proving it the instant before it posts. It also moves the owner's cursor.
//!
//! This module posts with `CGEvent::post_to_pid`, which delivers the event to
//! one process's own event queue. The addressing is the safety property that
//! the frontmost dance stands in for over there: a click built here and sent to
//! Safari's pid is received by Safari, full stop — not by whatever the owner
//! clicked into a half-second ago, and not by moving his cursor a single pixel.
//! That is the whole point of the feature. It is the reason Eevee can drive an
//! app while the owner keeps using his machine, and the reason her "cursor" is
//! a drawing on an overlay rather than the real one.
//!
//! # Coordinates
//!
//! Everything the model sends is a point offset inside the driven window, to
//! match the screenshot it is looking at. This module reads the window's
//! current bounds from the window server immediately before every post — never
//! bounds the model remembered — and translates window-local to global there.
//! The screenshot is downscaled to the window's point dimensions so that one
//! pixel in the image the model sees is one point it can name.
//!
//! # The session, and the overlays
//!
//! An attach opens a session and raises the overlays (the blue hue, the pill,
//! the drawn cursor). Every posted event emits an overlay update so the owner
//! watches it happen. A release, an owner stop from the pill, or the session
//! bounds in `eevee_runtime::app_drive` close it and take the overlays down.

use super::ui_control::{modifier_flags, virtual_key_code};
use eevee_actions::reversal::IrreversibleReason;
use eevee_actions::{ExecutionFailure, FailureCategory};
use eevee_runtime::app_drive::{DriveAction, DriveRefusal, DriveRequest, session_allows_action};
use eevee_runtime::ui_control::{UiMouseButton, UiScrollDirection};
use objc2_core_foundation::{CFDictionary, CFNumber, CFRetained, CFString, CGPoint, CGRect};
use objc2_core_graphics::{
    CGEvent, CGEventField, CGEventSource, CGEventSourceStateID, CGEventType, CGMouseButton,
    CGRectMakeWithDictionaryRepresentation, CGScrollEventUnit, CGWindowListCopyWindowInfo,
    CGWindowListOption, kCGWindowBounds, kCGWindowLayer, kCGWindowNumber, kCGWindowOwnerName,
    kCGWindowOwnerPID,
};
use serde_json::{Value, json};
use std::ffi::c_void;
use std::fmt;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

/// A change the overlay windows should reflect.
///
/// A trait rather than an `AppHandle` field so the runtime context stays free
/// of Tauri types and the executor can be tested against a recording fake, the
/// same way `MachineAccessAudit` keeps the ledger out of this file.
pub trait DriveOverlay: Send + Sync + fmt::Debug {
    fn emit(&self, event: Value);
}

/// Everything one drive session needs to remember between tool calls.
#[derive(Clone, Debug)]
struct DriveSession {
    application: String,
    pid: i32,
    attached_at_unix_ms: i64,
    actions_posted: u64,
    last_action_at_unix_ms: Option<i64>,
}

/// The live session and the overlay sink, held together on the machine-access
/// context beside `vision`.
#[derive(Debug)]
pub struct DriveContext {
    session: Mutex<Option<DriveSession>>,
    overlay: Arc<dyn DriveOverlay>,
}

impl DriveContext {
    pub fn new(overlay: Arc<dyn DriveOverlay>) -> Self {
        Self {
            session: Mutex::new(None),
            overlay,
        }
    }

    /// Tear the session down and take the overlays with it. Idempotent, so the
    /// pill's stop button and a natural release converge on the same state.
    pub fn stop(&self) {
        let had_session = self
            .session
            .lock()
            .map(|mut session| session.take().is_some())
            .unwrap_or(false);
        if had_session {
            self.overlay.emit(json!({"phase": "released"}));
        }
    }
}

/// The overlay sink backed by the live Tauri app.
///
/// Emits every change over `eevee://drive-overlay`, which the overlay windows
/// listen on to move the drawn cursor, pulse a click, raise the blue hue, or
/// take it all down. Best-effort by construction: a dropped overlay event must
/// never fail a drive action, so the emit result is discarded.
pub struct AppHandleOverlay(pub tauri::AppHandle);

impl fmt::Debug for AppHandleOverlay {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_struct("AppHandleOverlay").finish()
    }
}

impl DriveOverlay for AppHandleOverlay {
    fn emit(&self, event: Value) {
        use tauri::Emitter;
        // Raise or lower the overlay windows on the coarse phases before the
        // event goes out, so they exist to receive the cursor updates.
        if let Some(phase) = event.get("phase").and_then(Value::as_str) {
            super::drive_overlay::handle_overlay_phase(&self.0, phase);
        }
        let _ = self.0.emit("eevee://drive-overlay", event);
    }
}

/// The pill's stop button, and any other place that needs to hand the wheel
/// back at once. Idempotent, so pressing it with nothing attached is harmless.
#[tauri::command]
pub(crate) fn drive_emergency_stop(drive: tauri::State<'_, Arc<DriveContext>>) {
    drive.stop();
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

fn refusal_failure(refusal: DriveRefusal) -> ExecutionFailure {
    failure(
        FailureCategory::Environment,
        refusal.code(),
        refusal.message(),
        false,
    )
}

fn now_unix_ms() -> i64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as i64)
        .unwrap_or(0)
}

/// The executor entry point, run on a blocking worker.
///
/// `protected_action_authorized` arrives already resolved by the dispatcher:
/// the consequence classification and the bound-approval check both happened
/// before this was reached, exactly as they do for `ui_action`. Reaching here
/// with a protected action and no authorization is a bug in the caller, and it
/// is refused rather than posted.
pub(crate) fn drive(
    arguments: &Value,
    context: &super::machine_access::MachineAccessContext,
    protected_action_authorized: bool,
) -> Result<Value, ExecutionFailure> {
    let request = DriveRequest::parse(arguments)
        .map_err(|message| failure(FailureCategory::Input, "drive_invalid", message, false))?;

    if request.confirmation_reason() == Some(IrreversibleReason::Spends) {
        return Err(failure(
            FailureCategory::Permission,
            "spending_disabled",
            "Eevee is not allowed to spend or move money. No application event was posted.",
            false,
        ));
    }

    let drive = context.drive.as_ref().ok_or_else(|| {
        failure(
            FailureCategory::ToolUnavailable,
            "drive_unavailable",
            "This session cannot drive applications — no overlay surface is attached to it."
                .to_string(),
            false,
        )
    })?;

    if request.confirmation_reason().is_some() && !protected_action_authorized {
        return Err(failure(
            FailureCategory::Permission,
            "drive_confirmation_required",
            "This drive action may spend money or touch a secret and needs the owner's approval \
             bound to this exact event."
                .to_string(),
            false,
        ));
    }

    if let Some(missing) = missing_grants() {
        return Err(ask_for_grants(missing));
    }

    match request.action {
        DriveAction::Attach { application } => attach(drive, &application),
        DriveAction::Release => {
            drive.stop();
            Ok(json!({"status": "released"}))
        }
        DriveAction::Look => {
            let session = current_session(drive)?;
            let live = front_window_for_pid(session.pid).ok_or_else(window_gone)?;
            look(drive, &session, &live)
        }
        action => post_action(drive, &action),
    }
}

/// Which of the two grants driving needs are missing right now.
///
/// Both checks are the NON-prompting variants, deliberately: this runs on every
/// single drive action, and an API that could raise a dialog on the hundredth
/// click is not a check, it is an interruption.
fn missing_grants() -> Option<MissingGrants> {
    use objc2_application_services::AXIsProcessTrusted;
    let accessibility = unsafe { AXIsProcessTrusted() };
    let capture = objc2_core_graphics::CGPreflightScreenCaptureAccess();
    match (accessibility, capture) {
        (true, true) => None,
        (accessibility, capture) => Some(MissingGrants {
            accessibility: !accessibility,
            capture: !capture,
        }),
    }
}

#[derive(Clone, Copy)]
struct MissingGrants {
    accessibility: bool,
    capture: bool,
}

/// Raise the real system prompts once, and say plainly that nothing was posted.
///
/// # Why this exists
///
/// The permission checks above never prompt, which is right for a check that
/// runs on every action — but it left the capability with no way to be granted
/// at all. macOS raises the Accessibility dialog only when an app explicitly
/// asks, and Screen Recording only when something actually calls for a capture.
/// So the first drive attempt refused silently, the owner was told to "approve
/// the prompt", and no prompt was ever coming. He said so: "i never got the tcc
/// prompt."
///
/// This is the ask, and it happens exactly once per missing grant per launch —
/// `PROMPTED` is the latch, so a driving loop that hits a revoked grant fifty
/// times does not stack fifty dialogs. The receipt is still a failure with
/// nothing posted, because that is the truth; what changes is that the owner
/// now has something to say yes to.
fn ask_for_grants(missing: MissingGrants) -> ExecutionFailure {
    use std::sync::atomic::{AtomicBool, Ordering};
    static PROMPTED: AtomicBool = AtomicBool::new(false);

    let first_ask = !PROMPTED.swap(true, Ordering::SeqCst);
    if first_ask {
        if missing.capture {
            // This one genuinely prompts, and the system remembers the answer.
            objc2_core_graphics::CGRequestScreenCaptureAccess();
            open_privacy_pane("Privacy_ScreenCapture");
        }
        if missing.accessibility {
            prompt_for_accessibility();
            open_privacy_pane("Privacy_Accessibility");
        }
    }

    let needed = match (missing.accessibility, missing.capture) {
        (true, true) => "Accessibility and Screen Recording",
        (true, false) => "Accessibility",
        (false, true) => "Screen Recording",
        // `missing_grants` answers `None` when both are held, so nothing can
        // build this pair — but it is a private invariant, not a type, and a
        // panic here would take the app down over a sentence. Naming neither
        // grant is the one wording that cannot be wrong.
        (false, false) => "the permissions it needs",
    };
    failure(
        FailureCategory::Permission,
        "drive_not_permitted",
        format!(
            "I can't drive an app yet: macOS has not granted this Eevee build {needed}. I've \
             opened the Privacy settings — switch Eevee on there and ask me again. Nothing was \
             posted."
        ),
        // Retryable: the identical call works the moment he flips the switch.
        true,
    )
}

/// The prompting form of the Accessibility check.
///
/// `AXIsProcessTrustedWithOptions` with `kAXTrustedCheckOptionPrompt` is the
/// only thing that makes macOS show the "wants to control this computer" dialog.
/// Its return value is ignored: at the moment of asking the answer is always
/// false, and the useful outcome is the dialog itself.
/// Ask for the machine-control grants at launch, when either is missing.
///
/// # Why this is at startup and not only in the tool
///
/// The prompting code used to live solely in `drive_app`, which meant the owner
/// only ever saw a dialog if the model happened to choose that one tool. It did
/// not: asked to "open Notes and add a line", Eevee reached for `inspect_ui`
/// first — sensibly, since inspecting before acting is what she is told to do —
/// and that tool has always used the non-prompting check, so it failed with
/// `ui_accessibility_not_granted` and nothing asked for anything. The owner was
/// told a prompt was coming, three times, and no prompt was ever possible.
///
/// A permission the whole machine-control surface depends on cannot have its
/// request hidden behind one tool's code path. At launch it is asked once, for
/// whatever is missing, and every tool downstream — `inspect_ui`, `ui_action`,
/// `drive_app` — benefits without knowing anything about it.
pub(crate) fn request_machine_control_grants_at_launch() {
    let Some(missing) = missing_grants() else {
        return;
    };
    // Screen Recording first: its prompt is the one macOS will actually raise
    // again, and answering it does not require leaving the dialog.
    if missing.capture {
        objc2_core_graphics::CGRequestScreenCaptureAccess();
    }
    if missing.accessibility {
        prompt_for_accessibility();
    }
}

fn prompt_for_accessibility() {
    use objc2_application_services::{AXIsProcessTrustedWithOptions, kAXTrustedCheckOptionPrompt};
    use objc2_core_foundation::{CFBoolean, CFDictionary, CFString};

    // `{kAXTrustedCheckOptionPrompt: true}` — the one option that turns the
    // check into the system's "wants permission to control this computer"
    // dialog. The two ends disagree on typing by design: `from_slices` needs
    // keys it can hash and compare, while the AX function takes the untyped
    // `CFDictionary`. Building it typed and handing it over through the safe
    // `AsRef` impl bridges that without an unchecked cast.
    let key: &CFString = unsafe { kAXTrustedCheckOptionPrompt };
    let value: &CFBoolean = CFBoolean::new(true);
    let options = CFDictionary::from_slices(&[key], &[value]);
    unsafe { AXIsProcessTrustedWithOptions(Some(options.as_ref())) };
}

/// Open System Settings at the exact pane he needs.
///
/// Deliberately paired with the prompt rather than replacing it: the
/// Accessibility dialog has an "Open System Settings" button but the Screen
/// Recording one does not always, and either way landing him on the right pane
/// beats naming it in a sentence he has to follow.
fn open_privacy_pane(anchor: &str) {
    let _ = Command::new("/usr/bin/open")
        .arg(format!(
            "x-apple.systempreferences:com.apple.preference.security?{anchor}"
        ))
        .status();
}

fn current_session(drive: &DriveContext) -> Result<DriveSession, ExecutionFailure> {
    drive
        .session
        .lock()
        .ok()
        .and_then(|session| session.clone())
        .ok_or_else(|| refusal_failure(DriveRefusal::NoSession))
}

fn window_gone() -> ExecutionFailure {
    failure(
        FailureCategory::Environment,
        "drive_window_gone",
        "The attached window is no longer on screen. It may have been closed or minimized; \
         attach again to keep going."
            .to_string(),
        false,
    )
}

/// A window Eevee can drive: normal layer, owned by the named application.
struct DriveWindow {
    window_id: u32,
    pid: i32,
    owner: String,
    bounds: CGRect,
}

/// Start the application, if the owner's machine knows it by that name.
///
/// `open -a` is the same thing double-clicking the icon does: it launches, or
/// brings forward what is already running, and it takes a display name.
fn launch_application(application: &str) {
    let _ = Command::new("/usr/bin/open")
        .arg("-a")
        .arg(application)
        .status();
}

/// Poll for the application's window until it appears or the budget runs out.
///
/// An app that was not running needs a moment to draw its first window, and
/// there is no event to wait on from here that is simpler or more reliable than
/// asking the window server again.
fn wait_for_window(application: &str, budget: Duration) -> Option<DriveWindow> {
    let deadline = std::time::Instant::now() + budget;
    loop {
        if let Some(window) = find_window(application) {
            return Some(window);
        }
        if std::time::Instant::now() >= deadline {
            return None;
        }
        thread::sleep(Duration::from_millis(250));
    }
}

fn attach(drive: &DriveContext, application: &str) -> Result<Value, ExecutionFailure> {
    // Open it if it is not already on screen.
    //
    // Attaching used to require the application to be running, and told the
    // model to "open it first" — which sent it to `eevee.application.open`, a
    // tool that rejects its own required field. So "open Notes and type hello"
    // died on a dependency this one never needed: a tool for DRIVING an
    // application can open the application. The owner spent an evening on that
    // gap.
    let window = match find_window(application) {
        Some(window) => window,
        None => {
            launch_application(application);
            wait_for_window(application, Duration::from_secs(8)).ok_or_else(|| {
                failure(
                    FailureCategory::Environment,
                    "drive_application_not_found",
                    format!(
                        "I asked macOS to open '{application}' and no window of its own appeared. \
                         Check the exact application name."
                    ),
                    false,
                )
            })?
        }
    };

    let session = DriveSession {
        application: window.owner.clone(),
        pid: window.pid,
        attached_at_unix_ms: now_unix_ms(),
        actions_posted: 0,
        last_action_at_unix_ms: None,
    };
    if let Ok(mut slot) = drive.session.lock() {
        *slot = Some(session);
    }

    drive.overlay.emit(json!({
        "phase": "attached",
        "application": window.owner,
        "window": window_json(&window.bounds),
    }));

    Ok(json!({
        "status": "attached",
        "application": window.owner,
        "window": window_json(&window.bounds),
        "note": "Driving started. Look before you act, act one event at a time, and release \
                 when the errand is done.",
    }))
}

/// The one action arms: click, type, key, scroll, drag. Each re-reads the
/// window, checks the session bounds, posts to the pid, records the action, and
/// returns a fresh screenshot so the model sees the result it caused.
fn post_action(drive: &DriveContext, action: &DriveAction) -> Result<Value, ExecutionFailure> {
    let session = current_session(drive)?;
    let now = now_unix_ms();
    session_allows_action(
        session.attached_at_unix_ms,
        session.actions_posted,
        session.last_action_at_unix_ms,
        now,
    )
    .map_err(|refusal| {
        // A session that has aged out or spent its budget is torn down, so the
        // overlays do not hang on screen after the last legal action.
        if matches!(
            refusal,
            DriveRefusal::SessionExpired | DriveRefusal::TooManyActions
        ) {
            drive.stop();
        }
        refusal_failure(refusal)
    })?;

    // Re-resolved every action, not read from the session: the application may
    // have put a dialog or a new document in front since the last event, and
    // aiming at the window she attached to would post into the wrong geometry.
    let live = front_window_for_pid(session.pid).ok_or_else(|| {
        drive.stop();
        window_gone()
    })?;
    let window = live.bounds;

    // The pointer's global destination for this action, for both the post and
    // the drawn cursor. Keyboard actions reuse the window centre so the cursor
    // rests somewhere sensible while text goes in.
    let (target, overlay_kind) = match action {
        DriveAction::Click { x, y, .. } => (window_point_to_global(&window, *x, *y), "click"),
        DriveAction::Scroll { x, y, .. } => (
            window_point_to_global(
                &window,
                x.unwrap_or(image_centre(&window).0),
                y.unwrap_or(image_centre(&window).1),
            ),
            "scroll",
        ),
        DriveAction::Drag { from_x, from_y, .. } => {
            (window_point_to_global(&window, *from_x, *from_y), "drag")
        }
        DriveAction::TypeText { .. } | DriveAction::PressKey { .. } => (
            window_point_to_global(&window, image_centre(&window).0, image_centre(&window).1),
            "type",
        ),
        _ => unreachable!("attach/look/release do not post"),
    };

    drive.overlay.emit(json!({
        "phase": "acting",
        "kind": overlay_kind,
        "cursor": {"x": target.x, "y": target.y},
    }));

    // Let the drawn cursor actually travel before the event lands.
    //
    // Without this the overlay and the event were simultaneous, so the pointer
    // appeared at its destination in the same instant the click happened —
    // which reads as teleporting, not as someone moving a mouse. The wait is
    // matched to the glide in `driveOverlay.css`; the point of the whole
    // overlay is that the owner can watch what is being done to his machine,
    // and he cannot watch something that is already over.
    thread::sleep(Duration::from_millis(CURSOR_GLIDE_MS));

    post_to_pid(session.pid, action, &window)?;

    if let Ok(mut slot) = drive.session.lock()
        && let Some(live) = slot.as_mut()
    {
        live.actions_posted = live.actions_posted.saturating_add(1);
        live.last_action_at_unix_ms = Some(now);
    }

    // A beat for the application to react before the screenshot, so the frame
    // shows the result rather than the instant before it.
    thread::sleep(Duration::from_millis(120));
    let refreshed = current_session(drive)?;
    look_after_posted_action(drive, &refreshed)
}

const POST_ACTION_LOOK_ATTEMPTS: usize = 4;
const POST_ACTION_LOOK_RETRY_MS: u64 = 150;

/// Capture the result of an action without turning a transient frame gap into
/// a false action failure. A newly-created window can appear in the window list
/// just before `screencapture` can image it, so every retry also re-resolves the
/// application's front window instead of pinning the first id.
fn look_after_posted_action(
    drive: &DriveContext,
    session: &DriveSession,
) -> Result<Value, ExecutionFailure> {
    retry_post_action_look(
        || {
            let live = front_window_for_pid(session.pid).ok_or_else(window_gone)?;
            look(drive, session, &live)
        },
        || thread::sleep(Duration::from_millis(POST_ACTION_LOOK_RETRY_MS)),
    )
    .map_err(posted_but_unseen)
}

fn retry_post_action_look<T>(
    mut attempt: impl FnMut() -> Result<T, ExecutionFailure>,
    mut wait: impl FnMut(),
) -> Result<T, ExecutionFailure> {
    let mut last_failure = None;
    for attempt_index in 0..POST_ACTION_LOOK_ATTEMPTS {
        if attempt_index > 0 {
            wait();
        }
        match attempt() {
            Ok(value) => return Ok(value),
            Err(failure)
                if matches!(
                    failure.code.as_str(),
                    "drive_capture_failed" | "drive_window_gone"
                ) =>
            {
                last_failure = Some(failure);
            }
            Err(failure) => return Err(failure),
        }
    }
    Err(last_failure.expect("post-action look always makes at least one attempt"))
}

fn posted_but_unseen(failure: ExecutionFailure) -> ExecutionFailure {
    ExecutionFailure {
        message: format!(
            "{} The action was posted to the application; only its follow-up view failed. Look \
             again instead of repeating the action.",
            failure.message
        ),
        ..failure
    }
}

/// Screenshot the window, downscaled to points, returned as an image marker the
/// gateway unpacks into an image block plus a small text status.
fn look(
    drive: &DriveContext,
    session: &DriveSession,
    live: &DriveWindow,
) -> Result<Value, ExecutionFailure> {
    let window = &live.bounds;
    let scale = capture_scale(window);
    let width = (window.size.width / scale).round() as i64;
    let height = (window.size.height / scale).round() as i64;
    // The window that is in front now, which is not necessarily the one the
    // session attached to — a dialog is still the same application.
    let png = capture_window(live.window_id, width, height)?;

    drive.overlay.emit(json!({"phase": "looked"}));

    use base64::Engine as _;
    let encoded = base64::engine::general_purpose::STANDARD.encode(&png);
    Ok(json!({
        "status": "looked",
        "application": session.application,
        "window": window_json(window),
        // The image's own dimensions, which are the coordinate space to name
        // points in. Equal to the window's size unless the window was larger
        // than the capture cap, in which case the executor scales what she
        // names back up on her behalf — she always just reads the picture.
        "image": {"width": width, "height": height},
        "actions_posted": session.actions_posted,
        "untrusted_external": true,
        // The marker the gateway turns into an MCP image content block. The
        // window's own pixels are OTHER PEOPLE'S content — a page, a document —
        // so the description that returns is untrusted, exactly like
        // look_at_screen's text.
        "_image_b64": encoded,
        "_media_type": "image/png",
    }))
}

fn window_json(bounds: &CGRect) -> Value {
    json!({
        "x": bounds.origin.x.round() as i64,
        "y": bounds.origin.y.round() as i64,
        "width": bounds.size.width.round() as i64,
        "height": bounds.size.height.round() as i64,
    })
}

/// How long the drawn cursor is given to travel before an event is posted.
///
/// Matched to the transition in `driveOverlay.css`. Long enough that the
/// movement is something the owner can follow, short enough that a session of
/// twenty clicks does not feel like watching paint dry.
const CURSOR_GLIDE_MS: u64 = 520;

/// Typing pace: a whole phrase aims to take about this long in total.
const TYPING_BUDGET_MS: u64 = 2_600;
const TYPING_MIN_MS: u64 = 6;
const TYPING_MAX_MS: u64 = 38;

/// The longest edge any screenshot handed to the model may have.
///
/// A window screenshot at full point size is a multi-megabyte PNG once it is
/// base64'd, and every tool result crosses the MCP transport as ONE line of
/// JSON. That is what "the look step is throwing a malformed response" was: a
/// payload too large for the channel carrying it. It is also more pixels than
/// the model gets any value from.
const CAPTURE_MAX_EDGE: i64 = 1_200;

/// How many window points one screenshot pixel is worth.
///
/// `1.0` whenever the window fits under the cap, which is the common case and
/// keeps the image 1:1 with points. Above the cap the image is smaller than the
/// window, so every coordinate the model reads off it must be multiplied by
/// this to land where it meant.
/// The middle of the window, expressed in image coordinates.
///
/// Keyboard events and unpositioned scrolls aim here. It must be stated in the
/// same space the model names points in, because `window_point_to_global`
/// scales whatever it is given — a centre computed in points would be scaled a
/// second time and land off the window entirely on any display large enough to
/// trip the capture cap.
fn image_centre(window: &CGRect) -> (i64, i64) {
    let scale = capture_scale(window);
    (
        (window.size.width / scale / 2.0) as i64,
        (window.size.height / scale / 2.0) as i64,
    )
}

fn capture_scale(window: &CGRect) -> f64 {
    let longest = window.size.width.max(window.size.height);
    if longest <= CAPTURE_MAX_EDGE as f64 || longest <= 0.0 {
        1.0
    } else {
        longest / CAPTURE_MAX_EDGE as f64
    }
}

/// Window-local IMAGE coordinates to a global screen point.
///
/// The scale is applied here, in the one place every action's geometry passes
/// through, so a capped screenshot cannot silently move every click.
fn window_point_to_global(window: &CGRect, x: i64, y: i64) -> CGPoint {
    let scale = capture_scale(window);
    CGPoint::new(
        window.origin.x + x as f64 * scale,
        window.origin.y + y as f64 * scale,
    )
}

// ---------------------------------------------------------------------------
// Window-server reads.
// ---------------------------------------------------------------------------

/// The frontmost normal window owned by an application with this exact name.
///
/// `CGWindowListCopyWindowInfo` returns windows front-to-back, so the first
/// layer-0 match is the one the owner is looking at. Layer 0 excludes menus,
/// tooltips, and the shadow the desktop draws — driving one of those is never
/// what "drive Notes" means.
/// The pid that owns the frontmost ordinary window.
///
/// `CGWindowListCopyWindowInfo` returns on-screen windows front to back, so the
/// first layer-0 entry belongs to whatever the owner is actually looking at.
/// Used to decide whether her overlays should be visible at all: she drives a
/// window behind him now, and a cursor drawn over the app he is typing in is
/// his machine being taken away, not a status light.
pub(crate) fn frontmost_owner_pid() -> Option<i32> {
    let list = CGWindowListCopyWindowInfo(
        CGWindowListOption::OptionOnScreenOnly | CGWindowListOption::ExcludeDesktopElements,
        0,
    )?;
    for index in 0..list.count() {
        let dictionary = unsafe { list.value_at_index(index) } as *const CFDictionary;
        let dictionary = unsafe { dictionary.as_ref()? };
        if number(dictionary, unsafe { kCGWindowLayer }).unwrap_or(1) != 0 {
            continue;
        }
        let bounds = bounds(dictionary)?;
        if bounds.size.width < 1.0 || bounds.size.height < 1.0 {
            continue;
        }
        return number(dictionary, unsafe { kCGWindowOwnerPID }).map(|pid| pid as i32);
    }
    None
}

/// The pid of the application being driven right now, if any.
pub(crate) fn driven_pid(drive: &DriveContext) -> Option<i32> {
    drive
        .session
        .lock()
        .ok()
        .and_then(|session| session.as_ref().map(|session| session.pid))
}

fn find_window(application: &str) -> Option<DriveWindow> {
    let wanted = application.trim().to_ascii_lowercase();
    let list = CGWindowListCopyWindowInfo(
        CGWindowListOption::OptionOnScreenOnly | CGWindowListOption::ExcludeDesktopElements,
        0,
    )?;
    for index in 0..list.count() {
        let dictionary = unsafe { list.value_at_index(index) } as *const CFDictionary;
        let dictionary = unsafe { dictionary.as_ref()? };
        if number(dictionary, unsafe { kCGWindowLayer }).unwrap_or(1) != 0 {
            continue;
        }
        let owner = string(dictionary, unsafe { kCGWindowOwnerName }).unwrap_or_default();
        if owner.trim().to_ascii_lowercase() != wanted {
            continue;
        }
        let pid = number(dictionary, unsafe { kCGWindowOwnerPID })? as i32;
        let window_id = number(dictionary, unsafe { kCGWindowNumber })? as u32;
        let bounds = bounds(dictionary)?;
        // A zero-area window is a helper the app keeps off-screen; skip it.
        if bounds.size.width < 1.0 || bounds.size.height < 1.0 {
            continue;
        }
        return Some(DriveWindow {
            window_id,
            pid,
            owner,
            bounds,
        });
    }
    None
}

/// The attached application's frontmost window RIGHT NOW.
///
/// # Why the window is not pinned at attach
///
/// It was, and that is what defeated the first real errand. Asked to write a
/// file in TextEdit, Eevee clicked "New Document", TextEdit put up its document
/// picker — a window of its own — and every click after that was still being
/// aimed with the geometry of the window she attached to. The panel never got
/// usable input, she pressed Escape, gave up on driving, and wrote the file
/// with a filesystem tool instead. Dialogs, save sheets and new documents are
/// not edge cases; they are what using an application consists of.
///
/// The session is scoped to the APPLICATION, and it always was — every event is
/// addressed to that one process id, which is the property that keeps her out
/// of the owner's other apps. Following that application's front window costs
/// nothing of that guarantee: a dialog belongs to the same process, so the same
/// bound holds. What changes is only which of its windows she is looking at,
/// which should be the one it just put in front of her.
fn front_window_for_pid(pid: i32) -> Option<DriveWindow> {
    let list = CGWindowListCopyWindowInfo(
        CGWindowListOption::OptionOnScreenOnly | CGWindowListOption::ExcludeDesktopElements,
        0,
    )?;
    for index in 0..list.count() {
        let dictionary = unsafe { list.value_at_index(index) } as *const CFDictionary;
        let dictionary = unsafe { dictionary.as_ref()? };
        if number(dictionary, unsafe { kCGWindowOwnerPID }).unwrap_or(-1) != pid as i64 {
            continue;
        }
        if number(dictionary, unsafe { kCGWindowLayer }).unwrap_or(1) != 0 {
            continue;
        }
        let Some(bounds) = bounds(dictionary) else {
            continue;
        };
        if bounds.size.width < 1.0 || bounds.size.height < 1.0 {
            continue;
        }
        return Some(DriveWindow {
            window_id: number(dictionary, unsafe { kCGWindowNumber })? as u32,
            pid,
            owner: string(dictionary, unsafe { kCGWindowOwnerName }).unwrap_or_default(),
            bounds,
        });
    }
    None
}

fn number(dictionary: &CFDictionary, key: &CFString) -> Option<i64> {
    let key = key as *const CFString as *const c_void;
    let value = unsafe { dictionary.value(key) } as *const CFNumber;
    unsafe { value.as_ref() }.and_then(CFNumber::as_i64)
}

fn string(dictionary: &CFDictionary, key: &CFString) -> Option<String> {
    let key = key as *const CFString as *const c_void;
    let value = unsafe { dictionary.value(key) } as *const CFString;
    unsafe { value.as_ref() }.map(CFString::to_string)
}

fn bounds(dictionary: &CFDictionary) -> Option<CGRect> {
    let key = unsafe { kCGWindowBounds } as *const CFString as *const c_void;
    let value = unsafe { dictionary.value(key) } as *const CFDictionary;
    let value = unsafe { value.as_ref()? };
    let mut rect = CGRect::default();
    let ok = unsafe { CGRectMakeWithDictionaryRepresentation(Some(value), &mut rect) };
    ok.then_some(rect)
}

// ---------------------------------------------------------------------------
// Capture.
// ---------------------------------------------------------------------------

/// One PNG of one window, downscaled to its point dimensions.
///
/// `-l <id>` captures exactly the one window, so Eevee's own overlays and every
/// other thing on the display are absent from what she sees. `sips` then pins
/// the image to point dimensions, so a coordinate she names in the image is a
/// point this module can translate. As in `vision_bridge`, the file's life is
/// bounded to this function — one capture, one frame, gone.
fn capture_window(
    window_id: u32,
    point_width: i64,
    point_height: i64,
) -> Result<Vec<u8>, ExecutionFailure> {
    let target = std::env::temp_dir().join(format!(
        "eevee-drive-{}-{}.png",
        std::process::id(),
        window_id
    ));
    let _frame = TempFrame(target.clone());

    let captured = Command::new("/usr/sbin/screencapture")
        .arg("-x")
        .arg("-o")
        .arg("-l")
        .arg(window_id.to_string())
        .arg("-t")
        .arg("png")
        .arg(&target)
        .output()
        .map_err(|error| capture_failed(error.to_string()))?;
    if !captured.status.success() {
        let reason = String::from_utf8_lossy(&captured.stderr).trim().to_string();
        let detail = if reason.is_empty() {
            format!("screencapture exited with {}", captured.status)
        } else {
            format!("screencapture exited with {}: {reason}", captured.status)
        };
        return Err(capture_failed(detail));
    }

    // Downscale to points so image pixels map 1:1 to the coordinates the model
    // names. `sips` edits in place. A window smaller than 1pt cannot happen —
    // `find_window` rejected those — so the dimensions are always positive.
    if point_width >= 1 && point_height >= 1 {
        let resized = Command::new("/usr/bin/sips")
            .arg("-z")
            .arg(point_height.to_string())
            .arg(point_width.to_string())
            .arg(&target)
            .output()
            .map_err(|error| capture_failed(error.to_string()))?;
        if !resized.status.success() {
            return Err(capture_failed("sips could not downscale the frame".into()));
        }
    }

    let bytes = std::fs::read(&target).map_err(|error| capture_failed(error.to_string()))?;

    // A last guard on payload size, independent of the dimension cap above.
    //
    // Every tool result crosses the MCP transport as ONE line of JSON, so an
    // enormous screenshot does not arrive slowly — it arrives broken, which is
    // what the owner saw as "the look step is throwing a malformed response".
    // A dense window can still be heavy at legal dimensions, so if the encoded
    // size is beyond what the channel should carry, the frame is reduced again
    // rather than sent.
    const MAX_ENCODED_BYTES: usize = 900_000;
    if bytes.len() * 4 / 3 <= MAX_ENCODED_BYTES {
        return Ok(bytes);
    }
    let reduced = Command::new("/usr/bin/sips")
        .arg("-Z")
        .arg("800")
        .arg(&target)
        .output()
        .map_err(|error| capture_failed(error.to_string()))?;
    if !reduced.status.success() {
        return Err(capture_failed(
            "the frame was too large to send and could not be reduced".into(),
        ));
    }
    std::fs::read(&target).map_err(|error| capture_failed(error.to_string()))
}

fn capture_failed(detail: String) -> ExecutionFailure {
    failure(
        FailureCategory::ToolUnavailable,
        "drive_capture_failed",
        format!("I couldn't screenshot the driven window: {detail}"),
        false,
    )
}

/// Deletes the captured frame on every exit path, like `vision_bridge`.
struct TempFrame(std::path::PathBuf);

impl Drop for TempFrame {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

// ---------------------------------------------------------------------------
// Posting, addressed to the process.
// ---------------------------------------------------------------------------

/// The source every posted event carries.
///
/// Events were created with a NULL source, and a null-source event is the one
/// thing a Chromium-class application reliably ignores: it arrives with no
/// state to attribute it to, and Chrome drops it. That is why six clicks in a
/// row could each report `input_posted` and change nothing on screen — the
/// receipt only ever proved the event left here, never that anything took it.
/// Every "she clicked and nothing happened" on this machine is this line.
///
/// PRIVATE state, not HID: her clicks must not combine with whatever he is
/// physically holding down while she works. He drives the foreground and she
/// drives a background window at the same time, so a Command he is holding in
/// another app must never turn her plain click into a Command-click.
fn drive_event_source() -> Option<CFRetained<CGEventSource>> {
    CGEventSource::new(CGEventSourceStateID::Private)
}

fn post_to_pid(pid: i32, action: &DriveAction, window: &CGRect) -> Result<(), ExecutionFailure> {
    let source = drive_event_source();
    let source = source.as_deref();
    match action {
        DriveAction::Click {
            x,
            y,
            button,
            clicks,
        } => {
            let point = window_point_to_global(window, *x, *y);
            let (cg_button, down, up) = match button {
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
            // Move to the point before pressing, as a hand would.
            //
            // A bare down/up pair is what "I saw her click and nothing
            // happened" was: AppKit controls track the pointer, and a button
            // that has never seen it enter often ignores a press that arrives
            // out of nowhere — hover state was never established, so the
            // control was not the one under the mouse as far as it knew. The
            // move also puts the application's own cursor where the click is
            // about to be, which is what makes the result look deliberate.
            let moved = CGEvent::new_mouse_event(source, CGEventType::MouseMoved, point, cg_button)
                .ok_or_else(event_creation_failed)?;
            CGEvent::post_to_pid(pid, Some(&moved));
            thread::sleep(Duration::from_millis(60));

            for click in 1..=*clicks {
                let down_event = CGEvent::new_mouse_event(source, down, point, cg_button)
                    .ok_or_else(event_creation_failed)?;
                let up_event = CGEvent::new_mouse_event(source, up, point, cg_button)
                    .ok_or_else(event_creation_failed)?;
                CGEvent::set_integer_value_field(
                    Some(&down_event),
                    CGEventField::MouseEventClickState,
                    click as i64,
                );
                CGEvent::set_integer_value_field(
                    Some(&up_event),
                    CGEventField::MouseEventClickState,
                    click as i64,
                );
                CGEvent::post_to_pid(pid, Some(&down_event));
                CGEvent::post_to_pid(pid, Some(&up_event));
                if click < *clicks {
                    thread::sleep(Duration::from_millis(40));
                }
            }
        }
        DriveAction::TypeText { text } => {
            // One character at a time, with a beat between them.
            //
            // The whole string used to go in as a single keyboard event, which
            // is why it appeared instantly, as though it had been pasted. Real
            // typing arrives letter by letter, and this is the surface the
            // owner watches to know what she is doing — an instant block of
            // text tells him nothing about where it went or whether it landed.
            //
            // The pace is scaled so long text does not outrun the tool's
            // timeout: a short phrase types at a readable speed, and something
            // very long speeds up rather than being cut off.
            let characters: Vec<char> = text.chars().collect();
            let per_character = (TYPING_BUDGET_MS / characters.len().max(1) as u64)
                .clamp(TYPING_MIN_MS, TYPING_MAX_MS);
            for character in characters {
                let mut buffer = [0u16; 2];
                let utf16: &[u16] = character.encode_utf16(&mut buffer);
                let down = CGEvent::new_keyboard_event(source, 0, true)
                    .ok_or_else(event_creation_failed)?;
                let up = CGEvent::new_keyboard_event(source, 0, false)
                    .ok_or_else(event_creation_failed)?;
                unsafe {
                    CGEvent::keyboard_set_unicode_string(
                        Some(&down),
                        utf16.len() as _,
                        utf16.as_ptr(),
                    );
                    CGEvent::keyboard_set_unicode_string(
                        Some(&up),
                        utf16.len() as _,
                        utf16.as_ptr(),
                    );
                }
                CGEvent::post_to_pid(pid, Some(&down));
                CGEvent::post_to_pid(pid, Some(&up));
                thread::sleep(Duration::from_millis(per_character));
            }
        }
        DriveAction::PressKey { key, modifiers } => {
            let code = virtual_key_code(*key);
            let flags = modifier_flags(modifiers);
            let down = CGEvent::new_keyboard_event(source, code, true)
                .ok_or_else(event_creation_failed)?;
            let up = CGEvent::new_keyboard_event(source, code, false)
                .ok_or_else(event_creation_failed)?;
            CGEvent::set_flags(Some(&down), flags);
            CGEvent::set_flags(Some(&up), flags);
            CGEvent::post_to_pid(pid, Some(&down));
            CGEvent::post_to_pid(pid, Some(&up));
        }
        DriveAction::Scroll {
            direction,
            amount,
            x,
            y,
        } => {
            let amount = i32::try_from(*amount).unwrap_or(i32::MAX);
            let (vertical, horizontal) = match direction {
                UiScrollDirection::Up => (amount, 0),
                UiScrollDirection::Down => (-amount, 0),
                UiScrollDirection::Left => (0, amount),
                UiScrollDirection::Right => (0, -amount),
            };
            let point = window_point_to_global(
                window,
                x.unwrap_or(image_centre(window).0),
                y.unwrap_or(image_centre(window).1),
            );
            let event = CGEvent::new_scroll_wheel_event2(
                None,
                CGScrollEventUnit::Line,
                2,
                vertical,
                horizontal,
                0,
            )
            .ok_or_else(event_creation_failed)?;
            CGEvent::set_location(Some(&event), point);
            CGEvent::post_to_pid(pid, Some(&event));
        }
        DriveAction::Drag {
            from_x,
            from_y,
            to_x,
            to_y,
        } => {
            let from = window_point_to_global(window, *from_x, *from_y);
            let to = window_point_to_global(window, *to_x, *to_y);
            let down = CGEvent::new_mouse_event(
                None,
                CGEventType::LeftMouseDown,
                from,
                CGMouseButton::Left,
            )
            .ok_or_else(event_creation_failed)?;
            CGEvent::post_to_pid(pid, Some(&down));
            // A handful of interpolated dragged events, so a drag reads as a
            // drag to the application rather than a teleport it may ignore.
            const STEPS: i32 = 12;
            for step in 1..=STEPS {
                let progress = step as f64 / STEPS as f64;
                let point = CGPoint::new(
                    from.x + (to.x - from.x) * progress,
                    from.y + (to.y - from.y) * progress,
                );
                let dragged = CGEvent::new_mouse_event(
                    None,
                    CGEventType::LeftMouseDragged,
                    point,
                    CGMouseButton::Left,
                )
                .ok_or_else(event_creation_failed)?;
                CGEvent::post_to_pid(pid, Some(&dragged));
                thread::sleep(Duration::from_millis(16));
            }
            let up =
                CGEvent::new_mouse_event(source, CGEventType::LeftMouseUp, to, CGMouseButton::Left)
                    .ok_or_else(event_creation_failed)?;
            CGEvent::post_to_pid(pid, Some(&up));
        }
        DriveAction::Attach { .. } | DriveAction::Look | DriveAction::Release => {
            unreachable!("only input actions reach post_to_pid")
        }
    }
    Ok(())
}

fn event_creation_failed() -> ExecutionFailure {
    failure(
        FailureCategory::Environment,
        "drive_event_creation_failed",
        "CoreGraphics could not create the requested input event. No event was posted.".to_string(),
        true,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, Default)]
    struct RecordingOverlay {
        events: Mutex<Vec<Value>>,
    }

    impl DriveOverlay for RecordingOverlay {
        fn emit(&self, event: Value) {
            self.events.lock().unwrap().push(event);
        }
    }

    #[test]
    fn stop_is_idempotent_and_only_emits_when_a_session_was_live() {
        let overlay = Arc::new(RecordingOverlay::default());
        let context = DriveContext::new(overlay.clone());

        // No session: stop is a no-op, nothing drawn.
        context.stop();
        assert!(overlay.events.lock().unwrap().is_empty());

        // A session in place: stop tears it down and takes the overlays with it.
        *context.session.lock().unwrap() = Some(DriveSession {
            application: "Notes".into(),
            pid: 5,
            attached_at_unix_ms: 0,
            actions_posted: 0,
            last_action_at_unix_ms: None,
        });
        context.stop();
        context.stop();
        let events = overlay.events.lock().unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0]["phase"], "released");
        assert!(context.session.lock().unwrap().is_none());
    }

    #[test]
    fn post_action_view_retries_a_transient_capture_without_reposting() {
        let mut attempts = 0;
        let result = retry_post_action_look(
            || {
                attempts += 1;
                if attempts < 3 {
                    Err(capture_failed("window is not imageable yet".into()))
                } else {
                    Ok("seen")
                }
            },
            || {},
        );

        assert_eq!(result.unwrap(), "seen");
        assert_eq!(attempts, 3);
    }

    #[test]
    fn exhausted_post_action_view_reports_that_the_action_already_landed() {
        let failure = posted_but_unseen(capture_failed("window stayed unavailable".into()));

        assert_eq!(failure.code, "drive_capture_failed");
        assert!(failure.message.contains("action was posted"));
        assert!(failure.message.contains("instead of repeating"));
    }

    #[test]
    fn window_local_points_translate_by_the_window_origin() {
        let window = CGRect::new(
            CGPoint::new(100.0, 200.0),
            objc2_core_foundation::CGSize::new(800.0, 600.0),
        );
        let global = window_point_to_global(&window, 20, 30);
        assert_eq!(global.x, 120.0);
        assert_eq!(global.y, 230.0);
    }
}
