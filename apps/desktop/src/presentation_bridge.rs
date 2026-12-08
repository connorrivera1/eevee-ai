//! Asking the webview to show something, and waiting to be told whether it did.
//!
//! # Why this exists at all
//!
//! `eevee.presentation.show_surface` was registered and permanently
//! unavailable, and the comment in the registry explained why with unusual
//! precision: the half that puts a surface on screen is the webview, there was
//! no path from a registered invocation to the UI and back, and so an executor
//! "could emit a request but could never satisfy this descriptor's
//! `RuntimeState { status: "shown" }` verification. Returning "shown" without
//! having observed it would be the same lie in a new place."
//!
//! That was the correct call, and it is why this module is a *round trip*
//! rather than an emit. The executor sends a request carrying an id, the UI
//! applies the view change and calls back with that id, and only that callback
//! turns into "shown". A request nobody answered reports that it went
//! unanswered, which is a different sentence and a true one.
//!
//! # Why a timeout rather than waiting
//!
//! The webview can be gone — mid-reload, crashed, or simply not up yet during
//! start-up. A tool invocation that blocked forever on a window that is never
//! coming back would hang the turn, and the owner would experience Eevee
//! going silent rather than Eevee saying she could not show him something.
//! So the wait is bounded and expiry is a reportable outcome.
//!
//! # What this module does not decide
//!
//! Whether the action is allowed or coherent. That is
//! [`eevee_runtime::presentation_actions::parse`], the single gate every one
//! of the three view changes passes through, and it runs before anything here.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

use eevee_actions::{FailureCategory, ToolInvocation};
use eevee_runtime::presentation_actions::{
    PresentationAction, PresentationContext, WorkspaceSurface, parse,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tauri::{AppHandle, Emitter};
use tokio::sync::oneshot;
use uuid::Uuid;

/// The event the webview listens for.
pub(crate) const PRESENTATION_REQUEST_EVENT: &str = "eevee://presentation-request";

/// How long the executor waits to hear back.
///
/// A view change is a state update and a crossfade, not a computation — if the
/// window is alive it answers in milliseconds. This is sized for "the window is
/// alive but busy", not for "the window might come back", because a window that
/// might come back is exactly the case that should report unanswered.
/// How long the window has to confirm a surface.
///
/// Three seconds was too tight, and it failed in the one place it mattered.
/// `showMap` geocodes the place name over the network before it can honestly
/// say the map is up — a cold lookup routinely costs more than three seconds —
/// so asking for the map returned `presentation_timed_out` while the geocode
/// was still in flight, and the map often appeared *after* Eevee had already
/// reported that she could not show it.
///
/// Twelve covers a real lookup with room to spare. It is still a bound rather
/// than a wait: the surfaces are expected to answer, and a window that has
/// genuinely gone away must not hold a spoken turn open indefinitely.
const ACK_TIMEOUT: Duration = Duration::from_secs(12);

/// The deadline for a coverage wall, which does far more work than a map.
///
/// # Why this is not the twelve seconds above
///
/// The comment above records this bug happening once already, at three seconds,
/// and the shape is worth repeating because `show_coverage` walks straight back
/// into it: raising a wall fetches topic news, then per subject a geocode AND a
/// video search, then possibly a second geocode for a place the owner named.
/// That is several network round trips where a map is one.
///
/// Twelve seconds is a plausible cold-start total for that, which means the
/// executor would report "the window did not confirm in time" while the wall
/// was still assembling — and Eevee would tell him it failed a moment before
/// it appeared in front of him. Exactly the earlier failure, one action along.
///
/// Thirty is still a bound and not a wait. A window that has genuinely gone away
/// must not hold a spoken turn open indefinitely.
const COVERAGE_ACK_TIMEOUT: Duration = Duration::from_secs(30);

/// How long this particular request may take to be confirmed.
fn ack_timeout(action: &PresentationAction) -> Duration {
    match action {
        PresentationAction::ShowCoverage { .. } => COVERAGE_ACK_TIMEOUT,
        _ => ACK_TIMEOUT,
    }
}

/// What the webview says once it has tried.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(crate) struct PresentationAck {
    /// True only if the surface is actually on screen.
    pub shown: bool,
    /// Why not, when it is not. Reported rather than swallowed: "the map engine
    /// failed to load" is a much better thing for Eevee to be able to say than
    /// a generic refusal.
    #[serde(default)]
    pub reason: Option<String>,
}

/// The waiting executors, by request id.
///
/// A `Mutex<HashMap<..>>` rather than a channel per surface because requests
/// are rare, short-lived, and independent — and because an entry that is
/// removed on every exit path is easier to prove leak-free than a set of
/// long-lived channels.
#[derive(Default)]
pub(crate) struct PresentationBridge {
    waiting: Mutex<HashMap<String, oneshot::Sender<PresentationAck>>>,
}

impl PresentationBridge {
    /// Hand an acknowledgement to whoever is waiting for it.
    ///
    /// Unknown ids are ignored rather than reported as an error: the honest
    /// causes are a late answer to a request that already timed out, or a
    /// duplicate, and neither is worth failing a UI callback over. The waiting
    /// executor has already reported the timeout truthfully.
    pub(crate) fn acknowledge(&self, request_id: &str, ack: PresentationAck) {
        let sender = self
            .waiting
            .lock()
            .ok()
            .and_then(|mut waiting| waiting.remove(request_id));
        if let Some(sender) = sender {
            // The receiver is gone if the executor stopped waiting first, which
            // is the timeout case and needs no handling here.
            let _ = sender.send(ack);
        }
    }

    fn register(&self, request_id: String) -> Result<oneshot::Receiver<PresentationAck>, String> {
        let (sender, receiver) = oneshot::channel();
        self.waiting
            .lock()
            .map_err(|_| "The presentation bridge lock was poisoned".to_string())?
            .insert(request_id, sender);
        Ok(receiver)
    }

    fn forget(&self, request_id: &str) {
        if let Ok(mut waiting) = self.waiting.lock() {
            waiting.remove(request_id);
        }
    }
}

/// What the runtime actually holds right now, so a reference can be checked.
///
/// Built from the ambient HUD's own snapshot rather than from anything the
/// model said, which is the entire point of `PresentationContext`: the model
/// names a story id, and the URL it resolves to is the one Eevee fetched
/// herself. A model that invents an id gets a rejection, and a model that
/// invents a URL has nowhere to put it.
pub(crate) fn presentation_context(app: &AppHandle) -> PresentationContext {
    use tauri::Manager;
    let Some(state) = app.try_state::<crate::ambient_hud::AmbientHudState>() else {
        // No HUD, so nothing is on screen to refer to. An empty context is a
        // context in which every reference fails to resolve, which is the
        // correct answer rather than a degraded one.
        return PresentationContext::default();
    };
    let Ok(snapshot) = crate::ambient_hud::ambient_hud_snapshot(state) else {
        return PresentationContext::default();
    };
    PresentationContext {
        rundown: snapshot
            .news
            .items
            .iter()
            // Only stories that actually carry a link. A story id whose article
            // URL is absent must not resolve, or "open that one" would open
            // nothing and report success.
            .filter_map(|item| {
                item.article_url
                    .as_ref()
                    .map(|url| (item.story_id.clone(), url.clone()))
            })
            .collect(),
        instruments: snapshot
            .market
            .instruments
            .iter()
            // The serde name, because that is the identifier the model sees
            // in the HUD payload and therefore the only one it can name back.
            .filter_map(|instrument| {
                serde_json::to_value(instrument.instrument_id)
                    .ok()
                    .and_then(|value| value.as_str().map(str::to_string))
            })
            .collect(),
    }
}

fn failure(
    category: FailureCategory,
    code: &str,
    message: impl Into<String>,
    retryable: bool,
) -> eevee_actions::ExecutionFailure {
    eevee_actions::ExecutionFailure {
        category,
        code: code.into(),
        message: message.into(),
        retryable,
    }
}

/// The gate, before anything is emitted.
///
/// Split from the round trip below so it can be reached without a window —
/// which is what lets the registry's executor-reachability probe prove this
/// route arrives at presentation code, the same way the briefing probe relies
/// on a refusal that happens before a window is touched.
pub(crate) fn resolve_presentation_request(
    invocation: &ToolInvocation,
    context: &PresentationContext,
) -> Result<PresentationAction, eevee_actions::ExecutionFailure> {
    // `compose` is its own tool rather than an action name on `show_surface`,
    // because its arguments are a whole surface — title, subtitle, widgets —
    // and `show_surface`'s schema forbids properties it does not name. So the
    // action tag is supplied here rather than being a field she has to
    // remember to send on every single composition.
    let arguments = if invocation.action.tool_id == "eevee.presentation.compose" {
        let mut tagged = invocation.action.arguments.clone();
        if let Some(object) = tagged.as_object_mut() {
            object.insert("action".into(), Value::String("compose".into()));
        }
        tagged
    } else {
        invocation.action.arguments.clone()
    };
    parse(&arguments, context).map_err(|error| {
        failure(
            FailureCategory::Input,
            "presentation_action_rejected",
            error.to_string(),
            false,
        )
    })
}

/// Run one view change and report only what actually happened.
/// One surface request, retried once when the window simply ran out of time.
///
/// A cold geocode behind his LAN's dead IPv6 route routinely blows the ack
/// budget, and the retry then lands in seconds — his log holds five map
/// timeouts whose retry succeeded moments later. Reporting "I could not show
/// that" on the first slow lookup is what pushed her to open a BROWSER for a
/// map she owns, which is precisely what he does not want. A timeout is the
/// only retried failure: an abandoned window or a rejected action is a real
/// answer and stays one.
pub(crate) async fn execute_registered_presentation(
    app: &AppHandle,
    bridge: &PresentationBridge,
    invocation: &ToolInvocation,
    context: &PresentationContext,
) -> Result<Value, eevee_actions::ExecutionFailure> {
    match execute_presentation_once(app, bridge, invocation, context).await {
        Err(first) if first.code == "presentation_timed_out" => {
            crate::note("[presentation] ack timed out; asking the window once more");
            execute_presentation_once(app, bridge, invocation, context).await
        }
        outcome => outcome,
    }
}

async fn execute_presentation_once(
    app: &AppHandle,
    bridge: &PresentationBridge,
    invocation: &ToolInvocation,
    context: &PresentationContext,
) -> Result<Value, eevee_actions::ExecutionFailure> {
    // An action that does not resolve against what the runtime actually holds
    // never reaches the screen.
    let action = resolve_presentation_request(invocation, context)?;

    let request_id = Uuid::new_v4().to_string();
    let receiver = bridge.register(request_id.clone()).map_err(|error| {
        failure(
            FailureCategory::ApplicationState,
            "presentation_bridge_unavailable",
            error,
            false,
        )
    })?;

    if app
        .emit(
            PRESENTATION_REQUEST_EVENT,
            json!({ "request_id": request_id, "action": action }),
        )
        .is_err()
    {
        bridge.forget(&request_id);
        return Err(failure(
            FailureCategory::ApplicationState,
            "presentation_request_undeliverable",
            "Eevee could not reach the window to show that.",
            true,
        ));
    }

    match tokio::time::timeout(ack_timeout(&action), receiver).await {
        Ok(Ok(ack)) if ack.shown => Ok(json!({
            "status": "shown",
            "action": action.action_name(),
            "surface": surface_name(&action),
            // Required by this tool's own output schema, and it was absent.
            // The schema also forbids additional properties, so a successful
            // presentation produced a value its own contract rejected — the
            // same defect that made `memory.recall` unable to return anything
            // valid, one tool along.
            "completed_at_unix_ms": super::briefing_navigation::now_unix_ms(),
        })),
        Ok(Ok(ack)) => Err(failure(
            FailureCategory::ApplicationState,
            "presentation_not_shown",
            ack.reason
                .unwrap_or_else(|| "The window did not show that surface.".into()),
            true,
        )),
        // The sender was dropped without answering — the window went away
        // between the request and the reply.
        Ok(Err(_)) => {
            bridge.forget(&request_id);
            Err(failure(
                FailureCategory::ApplicationState,
                "presentation_abandoned",
                "The window closed before it could show that.",
                true,
            ))
        }
        Err(_) => {
            // Nobody answered in time. Remove the entry so a late reply cannot
            // resolve a request that has already been reported as failed.
            bridge.forget(&request_id);
            Err(failure(
                FailureCategory::ApplicationState,
                "presentation_timed_out",
                "The window did not confirm that surface in time.",
                true,
            ))
        }
    }
}

fn surface_name(action: &PresentationAction) -> &'static str {
    match action {
        PresentationAction::SetChatWidget { .. } => "chat_widget",
        PresentationAction::SetMusicWidget { .. } => "music_widget",
        PresentationAction::ShowCamera { .. } => "camera",
        PresentationAction::ShowMap { .. } => "map",
        PresentationAction::ShowChart { .. } => "chart",
        PresentationAction::OpenArticle { .. } => "article",
        PresentationAction::ShowNews { .. } => "news",
        PresentationAction::ShowRoute { .. } => "route",
        PresentationAction::ShowMoreCoverage => "coverage",
        PresentationAction::Compose { .. } => "composed",
        PresentationAction::ShowCoverage { .. } => "coverage",
        PresentationAction::ShowMediaWall { .. } => "media_wall",
        PresentationAction::ShowSchedule => "schedule",
        PresentationAction::ShowProjectStatus => "project_status",
        PresentationAction::ShowArchitecture { .. } => "architecture",
        PresentationAction::ShowWorkspace { workspace } => match workspace {
            WorkspaceSurface::Projects => "projects_workspace",
            WorkspaceSurface::CodeDiff => "code_diff_workspace",
            WorkspaceSurface::Research => "research_workspace",
            WorkspaceSurface::Meridian => "meridian_workspace",
            WorkspaceSurface::Rankforge => "rankforge_workspace",
            WorkspaceSurface::Marketing => "marketing_workspace",
            WorkspaceSurface::Health => "health_workspace",
            WorkspaceSurface::Status => "status_workspace",
        },
        PresentationAction::Dismiss => "hub",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_acknowledgement_reaches_the_executor_waiting_for_it() {
        let bridge = PresentationBridge::default();
        let receiver = bridge.register("abc".into()).unwrap();
        bridge.acknowledge(
            "abc",
            PresentationAck {
                shown: true,
                reason: None,
            },
        );
        let ack = receiver.blocking_recv().expect("the ack should arrive");
        assert!(ack.shown);
    }

    #[test]
    fn an_acknowledgement_for_an_unknown_request_is_ignored() {
        // The honest causes are a late answer to a request that already timed
        // out, or a duplicate. Neither should fail a UI callback.
        let bridge = PresentationBridge::default();
        bridge.acknowledge(
            "never-registered",
            PresentationAck {
                shown: true,
                reason: None,
            },
        );
    }

    #[test]
    fn a_forgotten_request_can_no_longer_be_acknowledged() {
        // The timeout path. Once the executor has reported "did not confirm in
        // time", a late reply must not be able to resolve anything — otherwise
        // the same invocation would have two answers.
        let bridge = PresentationBridge::default();
        let mut receiver = bridge.register("abc".into()).unwrap();
        bridge.forget("abc");
        bridge.acknowledge(
            "abc",
            PresentationAck {
                shown: true,
                reason: None,
            },
        );
        assert!(receiver.try_recv().is_err());
    }

    #[test]
    fn two_requests_do_not_collide() {
        let bridge = PresentationBridge::default();
        let first = bridge.register("one".into()).unwrap();
        let second = bridge.register("two".into()).unwrap();
        bridge.acknowledge(
            "two",
            PresentationAck {
                shown: false,
                reason: Some("map engine failed".into()),
            },
        );
        let ack = second.blocking_recv().unwrap();
        assert!(!ack.shown);
        assert_eq!(ack.reason.as_deref(), Some("map engine failed"));
        // The other one is still waiting, not resolved by its neighbour.
        let mut first = first;
        assert!(first.try_recv().is_err());
    }

    #[test]
    fn a_coverage_wall_gets_longer_than_a_map_to_confirm() {
        // The bug this file already recorded once, at three seconds, arriving
        // again one action along. A map is a single geocode; a wall is topic
        // news plus a geocode and a video search per subject. Sharing a deadline
        // means the executor reports failure while the wall is still assembling
        // — and Eevee says she could not show it a moment before it appears.
        let wall = PresentationAction::ShowCoverage {
            subject: "the wildfires".into(),
            angle: None,
        };
        let map = PresentationAction::ShowMap {
            place: "Los Angeles".into(),
        };
        assert!(ack_timeout(&wall) > ack_timeout(&map));
        assert_eq!(ack_timeout(&map), ACK_TIMEOUT);
    }

    #[test]
    fn every_deadline_is_a_bound_rather_than_a_wait() {
        // Both must stay finite and short enough that a window which has gone
        // away cannot hold a spoken turn open. A minute of silence mid-sentence
        // is indistinguishable from Eevee having died.
        for action in [
            PresentationAction::ShowNews {
                place: None,
                section: None,
                subject: None,
            },
            PresentationAction::ShowCoverage {
                subject: "x y z".into(),
                angle: None,
            },
        ] {
            assert!(ack_timeout(&action) <= Duration::from_secs(30));
        }
    }

    #[test]
    fn a_shown_surface_satisfies_the_tool_s_own_output_schema() {
        // The same defect as `memory.recall`, one tool along: the executor
        // returned a `surface` key the schema never declared, and omitted
        // `completed_at_unix_ms`, which the schema requires. `object_schema`
        // forbids additional properties, so a presentation that genuinely
        // appeared on screen produced a value its own contract rejected.
        //
        // Validated against the registry rather than against a copy of the
        // shape kept here — a copy is a third contract to drift from the other
        // two.
        let registry = eevee_runtime::EeveeRuntime::default()
            .tool_registry()
            .clone();
        let shown = json!({
            "status": "shown",
            "action": "show_coverage",
            "surface": "coverage",
            "completed_at_unix_ms": 1_700_000_000_000i64,
        });
        registry
            .validate_output("eevee.presentation.show_surface", &shown)
            .expect("a surface that actually appeared must satisfy its own schema");
    }
}
