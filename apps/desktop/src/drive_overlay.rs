//! The windows that show Eevee driving: the blue edge hue, her drawn cursor,
//! and the "Eevee is using your computer" pill.
//!
//! These are separate top-level windows, not elements inside the main webview,
//! for one reason: while she drives, the app she is driving is frontmost and
//! covers Eevee's own window. An overlay that lived inside the main window would
//! be hidden behind exactly the thing it is meant to annotate. So the hue and
//! the cursor live in their own borderless, transparent, always-on-top window
//! that floats above every other app — and, because it is click-through, never
//! intercepts a single one of the owner's own clicks. The pill is a second such
//! window that *does* take clicks, because its whole job is to give him the one
//! that hands the wheel back.
//!
//! Lifecycle is driven from the overlay events the executor emits: `attached`
//! raises the windows, `released` lowers them. The windows are built lazily the
//! first time they are needed and then reused, hidden between sessions.

use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindowBuilder};

pub(crate) const HUD_LABEL: &str = "drive-hud";
pub(crate) const PILL_LABEL: &str = "drive-pill";

// Sized for the light centred capsule, with room for the stop affordance that
// appears on hover. The window is bigger than the pill so the glow and the
// hover growth are not clipped.
const PILL_WIDTH: f64 = 520.0;
const PILL_HEIGHT: f64 = 120.0;

/// React to one overlay phase. Anything but `attached`/`released` is a
/// per-action cursor update the windows themselves handle; this only owns the
/// coarse show/hide.
pub(crate) fn handle_overlay_phase(app: &AppHandle, phase: &str) {
    match phase {
        "attached" => raise(app),
        "released" => lower(app),
        // Any other phase is a live action: prove the session is still moving
        // so the deadman below does not fire, and re-check where he is looking
        // so the layer follows him without waiting for the next tick.
        _ => {
            touch(app);
            sync_hud_visibility(app);
        }
    }
}

/// When the overlays were last told anything, as unix millis.
///
/// `0` means "no session". Read by the deadman timer.
static LAST_OVERLAY_ACTIVITY_MS: AtomicI64 = AtomicI64::new(0);

/// How long the overlays may stay up with nothing happening.
///
/// Comfortably longer than the executor's own per-action floor and any single
/// screenshot, and far shorter than a person's patience with a layer they
/// cannot dismiss.
const OVERLAY_DEADMAN_SECONDS: i64 = 45;

fn now_ms() -> i64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as i64)
        .unwrap_or(0)
}

fn touch(app: &AppHandle) {
    if LAST_OVERLAY_ACTIVITY_MS.load(Ordering::SeqCst) != 0 {
        LAST_OVERLAY_ACTIVITY_MS.store(now_ms(), Ordering::SeqCst);
        return;
    }
    // An action arrived with no session open — raise, so the owner still sees
    // that something is driving rather than being driven invisibly.
    raise(app);
}

/// Take the overlays down if nothing has happened for a while.
///
/// # Why a deadman exists at all
///
/// The full-screen layer is the one piece of this feature that can, if it
/// misbehaves, cover the owner's entire display. It did exactly that: an
/// opaque sheet with no visible controls, which cost him a hard restart of the
/// machine. The cause is fixed in `main.tsx`, but "the cause is fixed" is not a
/// safety property. Anything that can cover his screen must also be unable to
/// STAY there — a crashed executor, a panicked worker, an event that never
/// arrives, none of them may leave that window up.
///
/// So the overlays are on a lease. Every action renews it; silence ends it.
fn start_deadman(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(std::time::Duration::from_secs(5));
            let last = LAST_OVERLAY_ACTIVITY_MS.load(Ordering::SeqCst);
            if last == 0 {
                continue;
            }
            if now_ms().saturating_sub(last) > OVERLAY_DEADMAN_SECONDS * 1_000 {
                crate::note(
                    "[drive] overlay lease expired with no activity; taking the layer down",
                );
                lower(&app);
                continue;
            }
            // He can switch away from the driven app without her doing
            // anything, and no overlay event fires when he does. Re-checking
            // on the same tick is what keeps her layer off his foreground.
            sync_hud_visibility(&app);
        }
    });
}

/// Whether he is actually looking at the window she is driving.
///
/// The module header above was written when driving meant the target app was
/// frontmost, so the layer floated over everything on purpose. That stopped
/// being true: she drives a window behind him while he works in front, and a
/// drawn cursor skating across the app he is typing in reads as his machine
/// being taken over. His words, 2026-08-09: "I shouldn't even be seeing her
/// cursor or anything unless I click on the app she's working on."
fn hud_should_be_visible(app: &AppHandle) -> bool {
    let driven = app
        .try_state::<std::sync::Arc<crate::app_drive::DriveContext>>()
        .and_then(|state| crate::app_drive::driven_pid(&state));
    match driven {
        Some(pid) => crate::app_drive::frontmost_owner_pid() == Some(pid),
        None => false,
    }
}

/// Bring the layer in or out of view for where he is looking right now.
fn sync_hud_visibility(app: &AppHandle) {
    let visible = hud_should_be_visible(app);
    let app = app.clone();
    let _ = app.clone().run_on_main_thread(move || {
        if let Some(window) = app.get_webview_window(HUD_LABEL) {
            let _ = if visible {
                window.show()
            } else {
                window.hide()
            };
        }
    });
}

fn raise(app: &AppHandle) {
    LAST_OVERLAY_ACTIVITY_MS.store(now_ms(), Ordering::SeqCst);
    if !DEADMAN_STARTED.swap(true, Ordering::SeqCst) {
        start_deadman(app);
    }
    schedule_pill_dismissal(app);
    let app = app.clone();
    // Window creation and AppKit configuration must happen on the main thread.
    let _ = app.clone().run_on_main_thread(move || {
        ensure_windows(&app);
        // The pill still announces the session once, wherever he is looking —
        // it is how he learns she has started and how he stops her — and takes
        // itself away after three seconds. The HUD follows his eyes.
        if let Some(window) = app.get_webview_window(PILL_LABEL) {
            let _ = window.show();
        }
        if let Some(window) = app.get_webview_window(HUD_LABEL) {
            // Re-asserted on every raise rather than only at creation: a
            // full-screen layer that stopped being click-through would take
            // the owner's whole desktop with it.
            let _ = window.set_ignore_cursor_events(true);
        }
        sync_hud_visibility(&app);
    });
}

static DEADMAN_STARTED: AtomicBool = AtomicBool::new(false);

/// How long the pill announces the session before it gets out of the way.
const PILL_VISIBLE_MS: u64 = 3_000;

/// Hide the pill shortly after it appears, leaving the hue as the live state.
///
/// The webview drops its own contents on the same timer, but that is not
/// enough on its own: the pill window is the one overlay that ACCEPTS clicks —
/// it has to, it is the stop control — so an emptied but still-present window
/// would sit in the middle of the display swallowing the owner's clicks. The
/// native window goes away too.
fn schedule_pill_dismissal(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(PILL_VISIBLE_MS));
        let _ = app.clone().run_on_main_thread(move || {
            if let Some(pill) = app.get_webview_window(PILL_LABEL) {
                let _ = pill.hide();
            }
        });
    });
}

fn lower(app: &AppHandle) {
    LAST_OVERLAY_ACTIVITY_MS.store(0, Ordering::SeqCst);
    let app = app.clone();
    let _ = app.clone().run_on_main_thread(move || {
        for label in [HUD_LABEL, PILL_LABEL] {
            if let Some(window) = app.get_webview_window(label) {
                let _ = window.hide();
            }
        }
    });
}

fn ensure_windows(app: &AppHandle) {
    if app.get_webview_window(HUD_LABEL).is_none()
        && let Ok(window) = WebviewWindowBuilder::new(
            app,
            HUD_LABEL,
            WebviewUrl::App("index.html?surface=drive-hud".into()),
        )
        .title("Eevee")
        .transparent(true)
        .decorations(false)
        .shadow(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .focused(false)
        .resizable(false)
        .visible(false)
        .build()
    {
        // Click-through: the hue and the drawn cursor annotate what is
        // underneath without ever eating one of his clicks.
        let _ = window.set_ignore_cursor_events(true);
        cover_primary_display(&window);
        float_above_everything(&window);
    }
    if app.get_webview_window(PILL_LABEL).is_none()
        && let Ok(window) = WebviewWindowBuilder::new(
            app,
            PILL_LABEL,
            WebviewUrl::App("index.html?surface=drive-pill".into()),
        )
        .title("Eevee")
        .inner_size(PILL_WIDTH, PILL_HEIGHT)
        .transparent(true)
        .decorations(false)
        .shadow(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .focused(false)
        .resizable(false)
        .visible(false)
        .build()
    {
        // The pill takes clicks — it is the take-back button — so it is not
        // click-through.
        position_pill(&window);
        float_above_everything(&window);
    }
}

fn cover_primary_display(window: &tauri::WebviewWindow) {
    if let Ok(Some(monitor)) = window.primary_monitor() {
        let scale = monitor.scale_factor();
        let size = monitor.size();
        let logical =
            tauri::LogicalSize::new(size.width as f64 / scale, size.height as f64 / scale);
        let _ = window.set_position(tauri::LogicalPosition::new(0.0, 0.0));
        let _ = window.set_size(logical);
    }
}

/// Centred on the display, both axes.
///
/// It used to sit at the top of the screen, which read as a system banner
/// rather than as the thing the owner recognises. The agent that does this in
/// orange floats its capsule in the middle of the display, and that placement
/// is most of why it reads the way it does.
fn position_pill(window: &tauri::WebviewWindow) {
    if let Ok(Some(monitor)) = window.primary_monitor() {
        let scale = monitor.scale_factor();
        let screen_width = monitor.size().width as f64 / scale;
        let screen_height = monitor.size().height as f64 / scale;
        let x = ((screen_width - PILL_WIDTH) / 2.0).max(0.0);
        let y = ((screen_height - PILL_HEIGHT) / 2.0).max(0.0);
        let _ = window.set_position(tauri::LogicalPosition::new(x, y));
    }
}

/// Lift the window above ordinary and even full-screen apps, and let it show on
/// every Space, so the overlay is present whatever the owner is looking at.
///
/// AppKit only, and mirrored on the map's own `msg_send!` pattern. The
/// collection-behaviour bits are `CanJoinAllSpaces | Stationary |
/// FullScreenAuxiliary` (1 | 16 | 256); the level is the status level, above
/// normal and floating windows.
fn float_above_everything(window: &tauri::WebviewWindow) {
    use objc2::runtime::AnyObject;
    use objc2::{msg_send, sel};

    let Ok(ns_window) = window.ns_window() else {
        return;
    };
    let ns_window = ns_window as *mut AnyObject;
    if ns_window.is_null() {
        return;
    }
    // CanJoinAllSpaces(1) | Stationary(16) | FullScreenAuxiliary(256).
    const COLLECTION_BEHAVIOR: u64 = 1 | 16 | 256;
    // NSStatusWindowLevel.
    const STATUS_LEVEL: i64 = 25;
    unsafe {
        let _: () = msg_send![ns_window, setCollectionBehavior: COLLECTION_BEHAVIOR];
        let _: () = msg_send![ns_window, setLevel: STATUS_LEVEL];
        // Never steal the key/main role from the app being driven.
        let responds: bool = msg_send![ns_window, respondsToSelector: sel!(setHidesOnDeactivate:)];
        if responds {
            let _: () = msg_send![ns_window, setHidesOnDeactivate: false];
        }
    }
}
