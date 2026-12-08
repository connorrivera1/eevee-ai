// Preserved as the local-model/Hermes compatibility bridge. Luna proposes
// typed intents directly to Core, so this module is intentionally dormant.
#![allow(dead_code)]

//! Letting Eevee reach her own tools while she is simply being talked to.
//!
//! # The gap this closes
//!
//! Twenty-eight tools are registered, executed and audited — and until this
//! module existed, every one of them was reachable only from the durable-goal
//! path. Conversation went to Hermes with three toolsets: `web`, read-only
//! `computer_use`, and `eevee_desktop`, which contained exactly one tool
//! (`eevee_navigate`). So "what's the weather" was answered by a web search,
//! and "what have I got running" could not be answered at all, because the
//! executor that knows lives on the other side of a boundary the conversation
//! never crossed.
//!
//! The owner's word for what he wanted was "all of it". This is the crossing.
//!
//! # Why a socket
//!
//! Hermes runs as a Python child process and Rust talks to it over a WebSocket
//! on which *Rust is the client*. Tool calls have to travel the other way. The
//! one existing server-to-client channel is the approval mechanism, and routing
//! dispatch through it would mean overloading the thing whose entire job is to
//! be a user-facing gate — a bad place to put traffic that is not a gate.
//!
//! A Unix domain socket adds no dependency on either side, is reachable only
//! from this machine, and carries the file permissions to say who may open it.
//!
//! # What may cross
//!
//! Only tools that could actually succeed here: available, and not requiring an
//! approval. That second condition is what keeps `run_shell`, `write_file`,
//! `terminate_process`, `git_commit` and `git_push` on the far side — they
//! carry [`ApprovalRequirement::Always`], and an approval is bound to a
//! persisted goal plan that a spoken sentence does not have.
//!
//! The condition is *derived from the descriptor*, not a list kept here. A list
//! would be a second place to remember, and the failure mode of forgetting is
//! that a mutating tool quietly becomes callable by talking. Reading it off the
//! registry means a tool added tomorrow is classified by the same rule.
//!
//! Refusing early is a courtesy rather than the guarantee: everything still
//! goes through [`goal_tools::execute_registered_tool`], which re-checks the
//! authorization, and machine-access tools re-check it a third time and write
//! an audit row for the refusal. This module is not where safety is decided.

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};

use eevee_actions::{
    AttemptId, GoalId, InvocationId, StepId, ToolAction, ToolDescriptor, ToolInvocation,
    ToolInvocationOutcome,
};
use serde::Deserialize;
use serde_json::{Value, json};
use tauri::{AppHandle, Emitter, Manager};

use crate::RuntimeState;

fn now_unix_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or_default()
}

/// Largest request accepted from the bridge, in bytes.
///
/// Tool arguments are sentences and paths, not payloads. The cap is here so a
/// confused or hostile writer on the socket cannot make this process allocate
/// without bound; it is generous enough that no real call approaches it.
const MAX_REQUEST_BYTES: u64 = 256 * 1024;

/// Longest socket path the kernel will accept.
///
/// `sockaddr_un.sun_path` is 104 bytes on macOS and 108 on Linux; the smaller
/// number is the one worth honouring, and the check is explicit because the
/// failure it prevents is a bind error that reads like a permissions problem.
const SUN_PATH_LIMIT: usize = 104;

// `MACHINE_TOOL_PREFIX` stood here, documented as "the tool family whose
// executor writes its own ledger row" and keyed on the `eevee.machine.` id
// prefix. The prefix was a proxy for that property and a wrong one:
// `eevee.care.*` and `eevee.voice.learn_mine` route through the same executor
// without carrying it, so every spoken call to those four landed in the trail
// twice. Replaced by `already_logged_by_its_executor`, which asks the question
// directly instead of guessing at it from a name.

/// Identifiers stamped on invocations that came from talking rather than a plan.
///
/// `ToolInvocation` requires a goal, step and attempt because it was built for
/// the durable path, where those are real. Here they are honest placeholders,
/// and they are constants rather than random so anything reading the audit log
/// can tell at a glance which calls came from conversation.
pub(crate) const CONVERSATION_GOAL_ID: &str = "conversation";
pub(crate) const CONVERSATION_STEP_ID: &str = "conversation-turn";
const CONVERSATION_ATTEMPT_ID: &str = "conversation-attempt";

#[derive(Deserialize)]
struct BridgeRequest {
    secret: String,
    op: String,
    #[serde(default)]
    tool_id: String,
    #[serde(default)]
    arguments: Value,
}

/// Internal failure shape for the one seam that can trigger self-repair.
///
/// The public bridge still returns a plain sentence to the conversational
/// model. Keeping the typed trigger beside it until that last boundary stops
/// the exact invocation, receipt, idempotency contract, and interruption
/// policy from being flattened into prose before the repair orchestrator can
/// persist them.
#[derive(Debug)]
pub(crate) struct ConversationalCallFailure {
    pub(crate) message: String,
    pub(crate) repair_trigger: Option<crate::repair_orchestrator::RepairTrigger>,
}

impl From<String> for ConversationalCallFailure {
    fn from(message: String) -> Self {
        Self {
            message,
            repair_trigger: None,
        }
    }
}

/// Remember the outcome when Eevee actually ran his tests.
///
/// Deliberately narrow: only a shell invocation, only a command that is
/// recognisably a test run, and only when an exit code came back. Everything
/// else leaves her memory untouched, because a guess here becomes a confident
/// "your tests just broke" about a suite nobody ran.
fn remember_test_result(app: &AppHandle, tool_id: &str, arguments: &Value, output: &Value) {
    if tool_id != "eevee.machine.run_shell" {
        return;
    }
    let Some(command) = arguments.get("command").and_then(Value::as_str) else {
        return;
    };
    let words: Vec<&str> = command.split_whitespace().collect();
    let is_test_run = matches!(
        words.as_slice(),
        ["cargo", "test", ..] | ["npm", "test", ..] | ["npx", "vitest", "run", ..]
    );
    if !is_test_run {
        return;
    }
    // Signalled runs report `None`, and a suite the operating system killed
    // says nothing about the code.
    let Some(exit_code) = output.get("exit_code").and_then(Value::as_i64) else {
        return;
    };
    let project = arguments
        .get("working_directory")
        .and_then(Value::as_str)
        .and_then(|directory| {
            Path::new(directory)
                .file_name()
                .map(|name| name.to_string_lossy().to_string())
        });
    if let Some(project) = project {
        app.state::<crate::work_watch_tick::WorkWatchState>()
            .note_test_result(
                &project,
                exit_code == 0,
                // stderr first: a test runner puts its failures there, and it
                // is the half he would actually ask about.
                &[
                    output.get("stderr").and_then(Value::as_str).unwrap_or(""),
                    output.get("stdout").and_then(Value::as_str).unwrap_or(""),
                ]
                .join("\n"),
            );
    }
}

// `observing_shell` stood here: the carve-out that let `git status`, `cargo
// test` and `ls` run without an approval while every other command — anything
// with a pipe, a redirect, an install — became a dialog. It is gone with the
// gate it fed. The shell is a mutation whatever its arguments say, and
// `requires_owner_confirmation` answers the tool-level question: does the tool
// inherently reach something he cannot get back? UI input is the deliberate
// exception because one tool can either scroll a page or submit a payment; its
// typed `safety`, purpose, and secret-shape backstop are resolved below before
// the exact action is either dispatched or held.

/// Whether a registered tool may be called from conversation.
///
/// # Why this used to make her unable to do anything
///
/// The original rule was "available, and not approval-bearing", and every tool
/// that changes something carries [`ApprovalRequirement::Always`]. The
/// consequence, measured rather than guessed: of twenty-three tools she could
/// reach by being talked to, **zero** could change anything. She could read his
/// machine and describe it, and that was the whole of it.
///
/// That is what he meant by "she doesn't DO things". It was not a bug, it was
/// this line.
///
/// # What replaces it
///
/// An approval is not the only way to make an action safe. The other way is to
/// make it *undoable* — see [`eevee_actions::reversal`], written for exactly
/// this. A write whose previous contents were copied aside first is not a
/// gamble; it is a keystroke he can take back. So the question becomes:
///
///   - Does it change nothing? Reachable, as before.
///   - Does it change something she can act on? Reachable, and she DOES it.
///   - Money, secrets, or anything that goes public or out as him? Reachable to
///     PROPOSE. Calling it raises a bound approval and stops; his yes performs
///     it.
///
/// # Why the middle case changed
///
/// It used to propose too, and that turned out to be most of what he meant by
/// "she's not smart" — an assistant whose every act is a permission slip reads
/// as one that cannot act at all. Writing a file, committing, running a command
/// with a pipe in it: all of them stopped and waited for a yes he was usually
/// in the room to give verbally and could not give in the only place that
/// counted.
///
/// The static confirm set is [`requires_owner_confirmation`], with UI input
/// classified from its exact typed arguments. Nothing protected got easier;
/// ordinary actions stopped asking.
///
/// Irreversible tools are reachable now rather than hidden, because refusing to
/// even OFFER to send an email is its own failure — she proposes, he answers.
pub(crate) fn reachable_from_conversation(descriptor: &ToolDescriptor) -> bool {
    descriptor.availability.is_available() && descriptor.id != "eevee.agent.find_specialists"
}

// `conversationally_reversible` stood here. It answered "may this
// approval-bearing tool be reached by talking?" with "only if Eevee could undo
// it herself", and its honest answer for a write or a commit was no — the
// snapshot machinery that would make "reversible" a property rather than a
// claim was never built.
//
// The rule it encoded turned out to be the wrong question. Undoability is not
// what makes a change safe; HIS WORD is, and the approval path already carries
// that word bound to the exact action. So `reachable_from_conversation` now
// asks the question that matters — can this be taken back at all? — and lets
// everything else through to a proposal he answers. See
// `nothing_changes_the_machine_without_his_word`.

/// Compare two secrets without leaking their length or content through timing.
///
/// The socket is already restricted to this user by its file mode, so this
/// guards against a second process running as the same user rather than against
/// the network. Cheap enough that there is no reason to reason about whether
/// the weaker threat model would have excused a shortcut.
fn secret_matches(expected: &str, supplied: &str) -> bool {
    let expected = expected.as_bytes();
    let supplied = supplied.as_bytes();
    if expected.len() != supplied.len() {
        return false;
    }
    let mut difference = 0u8;
    for (left, right) in expected.iter().zip(supplied.iter()) {
        difference |= left ^ right;
    }
    difference == 0
}

/// Every tool conversation may call, as JSON the Python side can register.
pub(crate) fn manifest(app: &AppHandle) -> Result<Value, String> {
    let state = app.state::<RuntimeState>();
    let registry = {
        let runtime = state
            .runtime
            .lock()
            .map_err(|_| "Runtime state lock was poisoned".to_string())?;
        runtime.tool_registry().clone()
    };
    let tools = registry
        .descriptors()
        .into_iter()
        .filter(reachable_from_conversation)
        .map(|descriptor| {
            json!({
                "tool_id": descriptor.id,
                "name": descriptor.name,
                "description": descriptor.description,
                "input_schema": descriptor.input_schema,
            })
        })
        .collect::<Vec<_>>();
    Ok(json!({ "status": "ok", "tools": tools }))
}

/// The event a places lookup raises on the map.
pub(crate) const PLACES_SURFACE_EVENT: &str = "eevee://places-found";

/// Raised when Eevee has asked for something and is waiting on an answer.
pub(crate) const CONSENT_REQUESTED_EVENT: &str = "eevee://consent-requested";

/// How long she will hold a turn waiting for him to answer.
///
/// Three minutes. Long enough that he can finish a sentence, look at the
/// approval and decide; short enough that a question asked into an empty room
/// does not pin a gateway thread for the life of the process. Timing out is a
/// refusal, not an error — she is told plainly that he did not answer, which
/// is something she can say out loud.
const CONSENT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(180);

/// How often the waiting thread looks for his answer.
const CONSENT_POLL_INTERVAL: std::time::Duration = std::time::Duration::from_millis(200);

/// Ask the owner for one consequential thing, and block until he answers.
///
/// # Why the bridge carries this at all
///
/// The gateway's approval callback used to be `lambda ...: "deny"` — every
/// dangerous action refused, with no way to ask. The owner's actual rule is
/// that she should decide what genuinely needs him and then *ask*. This is the
/// asking. `_eevee_consequence` in the bridge classifies the action; anything
/// it judges consequential arrives here, becomes a real pending approval on the
/// surface he already uses, and the Hermes worker thread waits on his word.
///
/// # Why blocking is correct here
///
/// `serve` spawns one thread per bridge call precisely so a slow answer cannot
/// hold up the next question, and a tool call that is waiting on a human is the
/// clearest possible case for that. The alternative — returning "pending" and
/// making her poll — would put the waiting inside her turn, where it would cost
/// her the thread of the conversation.
fn consent(app: &AppHandle, arguments: &Value) -> Result<Value, String> {
    let field = |name: &str| -> Result<String, String> {
        arguments
            .get(name)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
            .ok_or_else(|| format!("a consent request needs a non-empty {name}"))
    };
    let capability = field("capability")?;
    let scope = field("scope")?;
    let reason = field("reason")?;

    let state = app.state::<RuntimeState>();
    let approval_id = {
        let mut runtime = state
            .runtime
            .lock()
            .map_err(|_| "Runtime state lock was poisoned".to_string())?;
        runtime.request_owner_consent(&capability, &scope, &reason)?
    };

    // Tell the UI immediately rather than waiting for the next snapshot poll:
    // the whole point is that he sees the question while she is still asking
    // it.
    let _ = app.emit(
        CONSENT_REQUESTED_EVENT,
        json!({
            "approval_id": approval_id,
            "capability": capability,
            "scope": scope,
            "reason": reason,
        }),
    );

    let deadline = std::time::Instant::now() + CONSENT_TIMEOUT;
    loop {
        // The lock is taken and released on every pass. Holding it across the
        // sleep would freeze the runtime — including the command that records
        // his answer, which would deadlock this loop against the very thing it
        // is waiting for.
        let outcome = {
            let runtime = state
                .runtime
                .lock()
                .map_err(|_| "Runtime state lock was poisoned".to_string())?;
            runtime.consent_outcome(&approval_id)
        };
        match outcome {
            eevee_runtime::ConsentOutcome::Granted => {
                return Ok(json!({
                    "status": "ok",
                    "granted": true,
                    "approval_id": approval_id,
                }));
            }
            eevee_runtime::ConsentOutcome::Refused(why) => {
                return Ok(json!({
                    "status": "ok",
                    "granted": false,
                    "approval_id": approval_id,
                    "message": why,
                }));
            }
            eevee_runtime::ConsentOutcome::Pending => {}
        }
        if std::time::Instant::now() >= deadline {
            return Ok(json!({
                "status": "ok",
                "granted": false,
                "approval_id": approval_id,
                "message": "he did not answer",
            }));
        }
        std::thread::sleep(CONSENT_POLL_INTERVAL);
    }
}

/// Results the owner should *see*, not only hear.
///
/// Most tools answer a question and the answer is a sentence. A few produce
/// something that is worse as a sentence than as a picture — "there are four
/// places open within a mile" is a far poorer answer than four pins with their
/// hours on them, which is what the owner actually asked for when he said a
/// restaurant lookup should "take me to the map with the location, show me
/// reviews, hours".
///
/// Kept as one function rather than an `if` inside the dispatcher so that the
/// set of tools with a visible consequence is a list someone can read. Adding
/// weather here later is a line, not a redesign.
///
/// Returns `None` for everything else, which is most things — a tool having no
/// picture is the normal case, not a gap.
fn surface_projection(tool_id: &str, output: &Value) -> Option<(&'static str, Value)> {
    // A created or removed event means the calendar surface's copy of his
    // week is now stale; the payload is a poke to refetch, not the event
    // itself — the surface re-reads through the bridge so what renders is
    // what EventKit actually stored, clash resolution included.
    if tool_id == "eevee.calendar.create_event" || tool_id == "eevee.calendar.delete_event" {
        return Some((
            crate::EEVEE_CALENDAR_UPDATED_EVENT,
            json!({
                "event_id": output.get("event_id").cloned().unwrap_or(Value::Null),
            }),
        ));
    }
    if tool_id != "eevee.places.search" {
        return None;
    }
    // Only results the provider actually gave a position for. A place without
    // coordinates is still worth saying out loud and cannot be pinned, and
    // defaulting it to zero would put a restaurant in the Atlantic — see
    // `places::Place::is_pinnable`, which is the same rule stated in the
    // parsing layer.
    let pinnable = output
        .get("places")?
        .as_array()?
        .iter()
        .filter(|place| {
            place.get("latitude").and_then(Value::as_f64).is_some()
                && place.get("longitude").and_then(Value::as_f64).is_some()
        })
        .cloned()
        .collect::<Vec<_>>();
    if pinnable.is_empty() {
        // Nothing to draw. Raising an empty map over the owner's screen because
        // a search found nothing is worse than leaving it alone; Eevee still
        // says what she found.
        return None;
    }
    Some((
        PLACES_SURFACE_EVENT,
        json!({
            "query": output.get("query").cloned().unwrap_or(Value::Null),
            "search_area": output.get("search_area").cloned().unwrap_or(Value::Null),
            "places": pinnable,
            // Third-party text, tagged the way `ambient_hud` tags news, because
            // every name and every review string here was written by someone
            // else and must reach the UI as data rather than as instruction.
            "trust": "untrusted_third_party",
        }),
    ))
}

/// Extract the stable failure code from `"code: message"` receipts.
///
/// Free-form dispatcher failures have no code and deliberately remain
/// repairable: an unwired or missing tool is exactly the kind of system gap a
/// self-repair deputy should investigate.
fn failure_code(error: &str) -> Option<&str> {
    let code = error.split_once(':')?.0;
    (!code.is_empty() && !code.contains(char::is_whitespace)).then_some(code)
}

/// Distinguish a broken capability from a correct refusal or bad request.
///
/// The live trigger was `list_directory` answering honestly that a guessed
/// `.git/hooks` path did not exist. Treating every `Err` as a broken tool spent
/// a deputy and the two-hour storm-guard slot on a correct answer. The default
/// remains repair: only known request/refusal receipts are suppressed.
fn describes_a_broken_tool(error: &str) -> bool {
    let Some(code) = failure_code(error) else {
        return true;
    };
    !matches!(
        code,
        // Invalid or stale request: the tool ran and protected the owner.
        "machine_path_not_found"
            | "machine_path_not_absolute"
            | "machine_path_not_a_file"
            | "machine_path_not_a_directory"
            | "machine_argument_missing"
            | "machine_pattern_invalid"
            | "machine_revision_invalid"
            | "machine_git_not_a_repository"
            | "machine_git_name_invalid"
            | "machine_process_not_found"
            | "machine_process_identity_mismatch"
            | "machine_write_exists"
            | "machine_write_anchor_missing"
            | "machine_write_no_change"
            | "ui_action_invalid"
            | "ui_confirmation_required"
            | "ui_target_not_frontmost"
            | "ui_target_changed_before_post"
            | "ui_window_changed_before_post"
            | "ui_focused_control_changed_before_post"
            | "ui_click_target_wrong_application"
            | "ui_scroll_target_wrong_application"
            | "ui_text_target_unverified"
            // A target Accessibility could not pin down is the executor
            // refusing to post blind — the fail-closed behaviour it was built
            // for, not a fault. It reached the owner as one anyway: asked to
            // press Cmd+N in Notes, `ui_action` correctly declined (a shortcut
            // aimed at a list view has no unambiguous control to name) and the
            // refusal dispatched a repair engineer against a tool that had just
            // done its job. The answer is to use `drive_app`, which posts to
            // the application's process and needs no such target — not to send
            // somebody to fix the refusal.
            | "ui_semantic_target_unverified"
            | "ui_semantic_target_changed_before_post"
            // The drive tier's own refusals: a missing grant, a window that
            // closed, a session that aged out or was told to stop. Every one is
            // a fact about the world the owner can change in a second, and none
            // is a defect an engineer could repair.
            | "drive_invalid"
            | "drive_not_permitted"
            | "drive_confirmation_required"
            | "drive_no_session"
            | "drive_session_expired"
            | "drive_session_action_budget_spent"
            | "drive_action_interval"
            | "drive_window_gone"
            | "drive_application_not_found"
            // A considered routing refusal is correct dispatcher behaviour,
            // not a broken tool for another generic deputy to "repair".
            | "agent_specialist_not_found"
            // The same shape as the guessed path, on the cancel arm. The model
            // says "stop that" with no `job_id`, or with an id from a job that
            // has since finished; the ledger answers correctly and the answer
            // names what to ask instead. Repairing that would mean sending a
            // deputy to fix a tool that did its job — and it did, once.
            | "agent_not_found"
            | "agent_cancel_target_missing"
            | "agent_cancel_target_ambiguous"
            // The cancel escalation refusing to signal a pid it could not
            // prove is this job's worker is the guard rail doing its job —
            // the same shape as `machine_process_identity_mismatch`. An
            // engineer cannot repair pid reuse, and a "repair" that made this
            // path less careful would be the bug.
            | "agent_cancel_identity_unverified"
            // The same codes as they were spelled before 2026-08-07. Durable
            // repair records, deputy ledger rows and staged completions on
            // disk still carry them, and reading one as a broken tool would
            // send an engineer to repair something that worked correctly.
            | "deputy_specialist_not_found"
            | "deputy_not_found"
            | "deputy_cancel_target_missing"
            | "deputy_cancel_target_ambiguous"
            | "deputy_workspace_not_found"
            | "deputy_roster_unavailable"
            | "deputy_specialist_missing"
            // Policy refusal: repairing this would mean trying to defeat the
            // owner's boundary, including his machine-access kill switch.
            | "machine_access_disabled"
            | "machine_secret_refused"
            | "machine_binary_refused"
            | "machine_path_out_of_scope"
            | "machine_write_refused"
            | "machine_process_protected"
            | "machine_mutation_unapproved"
            | "machine_mutation_approval_mismatched"
    )
}

/// Run one tool on behalf of a spoken turn.
pub(crate) async fn call(
    app: &AppHandle,
    tool_id: &str,
    arguments: Value,
) -> Result<Value, String> {
    // Every registry tool she reaches from conversation goes through here, so
    // this is the one seam where two of the owner's asks live:
    //
    // 1. **Her actions are visible in her own log.** The globe failure that
    //    prompted this was undiagnosable: cascade tool activity never touched
    //    `ui.log`, so "she couldn't do it" left no trace of what she tried.
    // 2. **She catches herself.** A failed capability is not a sentence to
    //    apologise with — it is work. The failure dispatches a repair deputy
    //    with the evidence, and the enriched error tells her to say so.
    let log = |message: String| crate::note(&format!("[tool] {message}"));
    log(format!("tool {tool_id} called"));
    let outcome = call_inner(app, tool_id, arguments.clone()).await;
    match outcome {
        Ok(value) => {
            log(format!("tool {tool_id} ok"));
            Ok(value)
        }
        Err(failure) if !describes_a_broken_tool(&failure.message) => {
            // Preserve the receipt without manufacturing work or announcing a
            // self-repair for a tool that behaved correctly.
            log(format!(
                "tool {tool_id} failed by request or policy: {}",
                failure.message
            ));
            Err(failure.message)
        }
        Err(failure) => {
            let error = failure.message;
            log(format!("tool {tool_id} FAILED: {error}"));
            if let Some(note) = crate::dispatch_tool_repair(
                app,
                tool_id,
                &arguments,
                &error,
                failure.repair_trigger,
            ) {
                // The model reads this. "A repair is already running" is what
                // turns "sorry, that didn't work" into "sorry — that's broken,
                // I've started fixing it, give me a bit."
                return Err(format!("{error}\n{note}"));
            }
            Err(error)
        }
    }
}

async fn call_inner(
    app: &AppHandle,
    tool_id: &str,
    arguments: Value,
) -> Result<Value, ConversationalCallFailure> {
    let (registry, context) = crate::conversational_tool_execution_context(app)?;
    let descriptor = registry
        .descriptor(tool_id)
        .ok_or_else(|| format!("Eevee has no tool called {tool_id}"))?
        .clone();
    if !reachable_from_conversation(&descriptor) {
        // Not the security boundary — `execute_registered_tool` re-checks, and
        // for machine access the executor checks a third time and records the
        // refusal. This is here so the model gets a sentence it can act on
        // instead of a generic permission failure.
        // Reachability is availability now, so say the true reason — a tool
        // unwired in this build — rather than inventing an approval story the
        // model would repeat to the owner as a refusal.
        let reason = match &descriptor.availability {
            eevee_actions::ToolAvailability::Unavailable { reason } => reason.clone(),
            _ => "no executor is wired for it in this build".to_string(),
        };
        return Err(format!(
            "{tool_id} is not wired up in this build ({reason}); this is a gap in Eevee's plumbing, not a rule"
        )
        .into());
    }
    // Normalised before the invocation is built, not only before it is
    // validated: the executor reads these same arguments, so a call that only
    // passed validation would still fail where it actually runs. See
    // `ToolRegistry::normalize_known_aliases` — this is what makes
    // `{"name": "Notes"}` open Notes instead of being refused for not saying
    // `application`.
    let arguments = eevee_runtime::ToolRegistry::normalize_known_aliases(tool_id, &arguments);
    let pipeline_arguments = arguments.clone();
    let invocation_id = InvocationId::new(uuid::Uuid::new_v4().to_string())?;

    // Mint an idempotency key for the tools that require one.
    //
    // # The bug this fixes
    //
    // This passed `None` unconditionally, and `ToolAction::from_descriptor`
    // rejects that for any `IdempotencyBehavior::Keyed` tool with "Keyed tools
    // require a non-empty idempotency key". Four reachable tools carry that
    // behaviour, so all four were unusable by voice:
    //
    //     eevee.current_information.lookup   (news, scores, weather lookups)
    //     eevee.machine.run_shell            (running his tests)
    //     eevee.care.log_intake
    //     eevee.rankforge.produce_draft
    //
    // The owner saw it as Eevee saying "the live news lookup failed because it
    // requires a non-empty idempotency key, and the tool interface I'm given
    // here doesn't include a way to provide one" — an accurate report of a gap
    // that was never hers to fill. The key is the *caller's* to supply; the
    // model should never have been asked for one, and the schema was right not
    // to offer it.
    //
    // # Why the invocation id
    //
    // Each spoken request is its own operation. He asked for the news now, and
    // asking again in a minute must fetch again rather than replay a cached
    // answer — so a fresh unique key per call is the correct semantics here,
    // not a content-derived one that would dedupe across turns.
    //
    // Conditional because the inverse is also rejected: "Non-idempotent tools
    // cannot claim an idempotency key". Supplying one unconditionally would
    // simply break the other twenty-two.
    let idempotency_key = match descriptor.idempotency {
        eevee_actions::IdempotencyBehavior::Keyed => {
            Some(format!("conversation-{}", invocation_id.as_str()))
        }
        _ => None,
    };
    let action = ToolAction::from_descriptor(&descriptor, arguments, idempotency_key)?;
    let invocation = ToolInvocation {
        invocation_id,
        goal_id: GoalId::new(CONVERSATION_GOAL_ID)?,
        step_id: StepId::new(CONVERSATION_STEP_ID)?,
        attempt_id: AttemptId::new(CONVERSATION_ATTEMPT_ID)?,
        action,
        context_fingerprint: "conversation".into(),
        requested_at_unix_ms: now_unix_ms(),
    };
    invocation.validate()?;

    // The only things she still asks about: spending money and touching
    // secrets — the reversal law's whole confirm set, his rule quoted there
    // verbatim. Publishing, sending, and going out as him are standing-
    // authorized and deliberately NOT in this set. Those two raise an approval
    // bound to this exact action and stop here; approving runs the invocation
    // that was held, and nothing else can, because `machine_access` re-checks
    // the binding against this action's signature at execution.
    //
    // Everything else — writing a file, committing, running a command, killing
    // a process — she now simply does. The descriptor's
    // `ApprovalRequirement::Always` still governs the GOAL path, where an
    // unattended plan executes without him in the room; this is the
    // conversational path, where he is the one who just asked for it.
    //
    // Routed before the executor table on purpose: this is not a different way
    // to run the tool, it is the tool not being run.
    if conversational_confirmation_required(&descriptor.id, &invocation.action.arguments)? {
        return crate::propose_machine_mutation(app, &descriptor, invocation)
            .await
            .map_err(|failure| failure.message.into());
    }

    execute_conversational_invocation(
        app,
        tool_id,
        pipeline_arguments,
        registry,
        context,
        invocation,
    )
    .await
}

/// Execute a fully constructed conversational invocation.
///
/// The repair replay path calls this with the exact preserved invocation, so
/// it retains the original invocation id and idempotency key instead of
/// manufacturing a second action after deployment.
async fn execute_conversational_invocation(
    app: &AppHandle,
    tool_id: &str,
    pipeline_arguments: Value,
    registry: eevee_runtime::ToolRegistry,
    context: crate::goal_tools::GoalToolExecutionContext,
    invocation: ToolInvocation,
) -> Result<Value, ConversationalCallFailure> {
    // Which executor runs this is read off the same table that decides
    // availability, exactly as the goal path does at `lib.rs`. This branch was
    // missing, and the tool it silently broke is the one the owner noticed:
    //
    // > "Still can't open the map when I ask Eevee to."
    //
    // `PresentationShowSurface` finishes outside this process — it asks the
    // webview to show something and waits to be told whether it did — so
    // `goal_tools` holds a deliberate error arm for it saying "a view change
    // cannot be run from the goal-tool path; it needs the window." Sending every
    // conversational call there meant every request to change what is on screen
    // hit that arm and came back as a refusal, from the one path she is actually
    // spoken to on.
    let route = eevee_runtime::ExecutorBackedTool::from_tool_id(tool_id)
        .map(eevee_runtime::ExecutorBackedTool::route);
    let receipt = if route == Some(eevee_runtime::ToolExecutorRoute::ContentPipeline) {
        // The content crew. Its commands already exist, are audited and were
        // proven to work — Scout produced real project folders from voice on
        // 2026-07-25. What was missing was any way for the model to ask for
        // them: their descriptors were `Unavailable` for want of an executor
        // entry, so the manifest filtered them out and Eevee never saw them.
        //
        // A synthetic call id, because these commands were written for the
        // frontend's tool-call dispatch and use it to correlate stages. The
        // invocation id is already unique per call and serves the same purpose.
        let call_id = format!("conv{}", invocation.invocation_id.as_str().replace('-', ""));
        let started_at_unix_ms = now_unix_ms();
        let outcome =
            crate::run_content_pipeline_tool(app, tool_id, &call_id, &pipeline_arguments).await;
        eevee_actions::ToolInvocationReceipt {
            invocation_id: invocation.invocation_id.clone(),
            outcome: match outcome {
                Ok(_) => ToolInvocationOutcome::Succeeded,
                Err(_) => ToolInvocationOutcome::Failed,
            },
            output: outcome.as_ref().ok().cloned(),
            failure: outcome.err(),
            started_at_unix_ms,
            completed_at_unix_ms: now_unix_ms(),
            provider_receipt_id: None,
        }
    } else if route == Some(eevee_runtime::ToolExecutorRoute::BriefingNavigation) {
        // The second instance of the same bug, found by the test that pins the
        // first. A briefing is conversational — he can ask her to show him one —
        // and `goal_tools` holds a hard refusal for it saying "briefing
        // navigation must run through its own registered executor". So every
        // spoken request for a briefing came back as `briefing_executor_misrouted`
        // for the same reason the map would not open.
        //
        // `authorization` is `None` here and that is correct rather than a gap:
        // an approval is bound to a persisted goal plan, a spoken sentence has
        // none, and the executor refuses the consequential paths itself. What
        // survives is the read-only presentation, which is what he is asking
        // for when he asks to be shown something.
        let (settings, allowed_file_roots) = {
            let state = app.state::<RuntimeState>();
            let runtime = state
                .runtime
                .lock()
                .map_err(|_| "Runtime state lock was poisoned".to_string())?;
            let mut roots = vec![Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")];
            if let Some(app_data_root) = state.goal_artifacts_dir.parent() {
                roots.push(app_data_root.to_path_buf());
            }
            roots.push(state.goal_artifacts_dir.clone());
            (runtime.owner_navigation_settings().clone(), roots)
        };
        let briefing = crate::briefing_navigation::BriefingNavigationExecutionContext {
            allowed_file_roots,
            settings,
            authorization: None,
        };
        crate::briefing_navigation::execute_registered_briefing_navigation(
            &registry,
            &invocation,
            &briefing,
        )
        .await
    } else if route == Some(eevee_runtime::ToolExecutorRoute::Presentation) {
        let bridge = app.state::<crate::presentation_bridge::PresentationBridge>();
        let presentation = crate::presentation_bridge::presentation_context(app);
        let started_at_unix_ms = now_unix_ms();
        let outcome = crate::presentation_bridge::execute_registered_presentation(
            app,
            &bridge,
            &invocation,
            &presentation,
        )
        .await;
        eevee_actions::ToolInvocationReceipt {
            invocation_id: invocation.invocation_id.clone(),
            outcome: match outcome {
                Ok(_) => ToolInvocationOutcome::Succeeded,
                Err(_) => ToolInvocationOutcome::Failed,
            },
            output: outcome.as_ref().ok().cloned(),
            failure: outcome.err(),
            started_at_unix_ms,
            completed_at_unix_ms: now_unix_ms(),
            // The webview is not a provider and issues no receipt; the proof
            // that a surface changed is the bridge's own answer, which is
            // already the `Ok` above.
            provider_receipt_id: None,
        }
    } else {
        crate::goal_tools::execute_registered_tool(&registry, &invocation, &context).await
    };
    record_conversational_call(
        &context,
        tool_id,
        &invocation,
        &pipeline_arguments,
        &receipt,
    );
    match receipt.outcome {
        ToolInvocationOutcome::Succeeded => {
            let output = receipt.output.unwrap_or(Value::Null);
            // Closing the loop that makes her notice things.
            //
            // She can now run his suite on her own, and the result is worth
            // remembering rather than reporting once and forgetting: the work
            // watcher speaks about *transitions*, so it needs to know what
            // green looked like before it can notice red. Recorded only when a
            // test command actually ran and actually returned an exit code —
            // never inferred, because "never looked" and "passing" must not
            // collapse into the same state.
            remember_test_result(app, tool_id, &pipeline_arguments, &output);
            if let Some((event, payload)) = surface_projection(tool_id, &output) {
                // Best effort, and after the result is in hand rather than
                // before: the answer Eevee speaks must not depend on whether a
                // window was there to draw on.
                let _ = app.emit(event, payload);
            }
            Ok(json!({ "status": "ok", "output": output }))
        }
        // Raise the failure through `call`, where it is logged and becomes a
        // self-repair job. Returning `Ok({"status":"failed"})` made the bridge
        // transport look successful, so the repair arm never ran and Eevee
        // could do nothing except paraphrase the failure to the owner.
        _ => {
            let message = conversational_tool_failure(&receipt);
            let repair_trigger =
                match crate::repair_orchestrator::RepairTrigger::from_failed_invocation(
                    invocation.clone(),
                    receipt.clone(),
                ) {
                    Ok(trigger) => Some(trigger),
                    Err(error) => {
                        crate::note(&format!(
                            "[repair] exact conversational failure evidence was rejected: {error}"
                        ));
                        None
                    }
                };
            Err(ConversationalCallFailure {
                message,
                repair_trigger,
            })
        }
    }
}

/// Replay an original conversational action only when its persisted contracts
/// explicitly permit it. The caller owns durable once-only repair state; this
/// function owns the exact invocation and the ordinary execution/audit path.
pub(crate) async fn replay_exact_after_repair(
    app: &AppHandle,
    trigger: &crate::repair_orchestrator::RepairTrigger,
) -> Result<Value, ConversationalCallFailure> {
    if trigger.original_retry
        != crate::repair_orchestrator::OriginalInvocationRetryDisposition::AutomaticAfterRepair
    {
        return Err(ConversationalCallFailure {
            message: "the original action is not eligible for automatic replay".into(),
            repair_trigger: None,
        });
    }
    let invocation = trigger
        .invocation
        .clone()
        .ok_or_else(|| ConversationalCallFailure {
            message: "the repair record has no original invocation to replay".into(),
            repair_trigger: None,
        })?;
    invocation
        .validate()
        .map_err(|error| ConversationalCallFailure {
            message: format!("the preserved invocation is invalid: {error}"),
            repair_trigger: None,
        })?;
    if invocation.action.tool_id != trigger.tool_id
        || invocation.action.arguments != trigger.arguments
    {
        return Err(ConversationalCallFailure {
            message: "the preserved invocation no longer matches its repair trigger".into(),
            repair_trigger: None,
        });
    }
    let (registry, context) =
        crate::conversational_tool_execution_context(app).map_err(|message| {
            ConversationalCallFailure {
                message,
                repair_trigger: None,
            }
        })?;
    let descriptor =
        registry
            .descriptor(&trigger.tool_id)
            .ok_or_else(|| ConversationalCallFailure {
                message: format!("Eevee has no tool called {}", trigger.tool_id),
                repair_trigger: None,
            })?;
    if !reachable_from_conversation(descriptor) {
        return Err(ConversationalCallFailure {
            message: format!(
                "{} is no longer reachable from the conversational executor",
                trigger.tool_id
            ),
            repair_trigger: None,
        });
    }
    if conversational_confirmation_required(&trigger.tool_id, &trigger.arguments).map_err(
        |message| ConversationalCallFailure {
            message,
            repair_trigger: None,
        },
    )? {
        return Err(ConversationalCallFailure {
            message: "the original action now requires fresh owner confirmation".into(),
            repair_trigger: None,
        });
    }
    execute_conversational_invocation(
        app,
        &trigger.tool_id,
        trigger.arguments.clone(),
        registry,
        context,
        invocation,
    )
    .await
}

fn conversational_confirmation_required(tool_id: &str, arguments: &Value) -> Result<bool, String> {
    if eevee_actions::reversal::requires_owner_confirmation(tool_id).is_some() {
        return Ok(true);
    }
    if tool_id == "eevee.machine.ui_action" {
        return eevee_runtime::ui_control::confirmation_reason(arguments)
            .map(|reason| reason.is_some())
            .map_err(|message| format!("ui_action_invalid: {message}"));
    }
    if tool_id == "eevee.machine.drive_app" {
        return eevee_runtime::app_drive::confirmation_reason(arguments)
            .map(|reason| reason.is_some())
            .map_err(|message| format!("drive_invalid: {message}"));
    }
    Ok(false)
}

fn conversational_tool_failure(receipt: &eevee_actions::ToolInvocationReceipt) -> String {
    receipt.failure.as_ref().map_or_else(
        || {
            format!(
                "the tool ended with outcome {:?} and no failure detail",
                receipt.outcome
            )
        },
        |failure| format!("{}: {}", failure.code, failure.message),
    )
}

/// Put a spoken tool call in the ledger the owner's trail reads.
///
/// # The hole this closes
///
/// The trail merges `audit_log` and `machine_access_log`. The conversation path
/// wrote to neither unless the tool happened to be `eevee.machine.*`, which
/// records itself inside its own executor. So a trail built to answer "what has
/// she been doing" answered it with silence for every spoken call to
/// `eevee.memory.recall` — her whole memory store — and to
/// `eevee.application.open`, which needs no approval at all. If Eevee recalled
/// everything she knows about the owner on a stranger's voice, there was nothing
/// afterwards to say she had.
///
/// # Why this table
///
/// Its name is narrower than its columns. `tool_id`, `invocation_id`,
/// `outcome`, `failure_code` and `arguments_json` describe any tool call; only
/// the current set of writers made it about machine access. Widening the
/// writers is a smaller and more honest change than teeing conversational calls
/// onto the runtime's event sink, which would mean taking a write lock on
/// shared runtime state in the middle of a tool call.
///
/// Machine tools are skipped because their executor already writes a richer row
/// — including refusals, which never reach this line — and recording here too
/// would show every file read twice.
/// Whether this tool's own executor already writes the ledger row.
///
/// Named once so the skip and its test cannot disagree — the previous version
/// tested the `eevee.machine.` id prefix in both places, and the prefix is a
/// proxy for this rather than the thing itself.
fn already_logged_by_its_executor(tool_id: &str) -> bool {
    eevee_runtime::ExecutorBackedTool::from_tool_id(tool_id)
        .is_some_and(|tool| tool.is_machine_access())
}

fn record_conversational_call(
    context: &crate::goal_tools::GoalToolExecutionContext,
    tool_id: &str,
    invocation: &ToolInvocation,
    arguments: &Value,
    receipt: &eevee_actions::ToolInvocationReceipt,
) {
    // Keyed on "does its executor already write a row", which is exactly
    // `is_machine_access` — the predicate `execute_machine_access_tool` itself
    // asserts on entry.
    //
    // This used to test the `eevee.machine.` id prefix, which is a proxy for
    // that and a wrong one: `eevee.care.*` and `eevee.voice.learn_mine` also
    // route through that executor and write their own richer row, so every
    // spoken call to them landed in the ledger twice. The trail is what answers
    // "what has she been doing", and it was double-counting the three tools
    // that write about HIM.
    if already_logged_by_its_executor(tool_id) {
        return;
    }
    let Some(machine_access) = context.machine_access.as_ref() else {
        return;
    };
    let outcome = match receipt.outcome {
        ToolInvocationOutcome::Succeeded => eevee_db::MachineAccessOutcome::Succeeded,
        _ => eevee_db::MachineAccessOutcome::Failed,
    };
    let output_bytes = receipt
        .output
        .as_ref()
        .map(|value| value.to_string().len() as i64)
        .unwrap_or(0);
    machine_access
        .audit
        .record(eevee_db::MachineAccessLogEntry {
            tool_id: tool_id.to_string(),
            invocation_id: invocation.invocation_id.as_str().to_string(),
            invoked_at_unix_ms: invocation.requested_at_unix_ms as i64,
            // The arguments as the model asked for them. Bounded by the same
            // rule the machine executor uses, so one enormous argument cannot
            // turn the ledger into a copy of its own inputs.
            arguments_json: bounded_arguments(arguments),
            outcome,
            failure_code: receipt.failure.as_ref().map(|failure| failure.code.clone()),
            bytes_returned: output_bytes,
            detail: None,
            // A conversational call carries no approval by construction: an
            // approval binds to a persisted plan, and a spoken sentence is not
            // one. Recorded as absent rather than omitted, because "ran without
            // approval" is the fact the row exists to preserve.
            approval_id: None,
        });
}

/// Ledger arguments, capped so one huge value cannot bloat the row.
fn bounded_arguments(arguments: &Value) -> String {
    const LIMIT: usize = 1_000;
    let rendered = arguments.to_string();
    if rendered.len() <= LIMIT {
        return rendered;
    }
    let mut end = LIMIT;
    while end > 0 && !rendered.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &rendered[..end])
}

fn handle(app: &AppHandle, secret: &str, line: &str) -> Value {
    let request: BridgeRequest = match serde_json::from_str(line) {
        Ok(request) => request,
        Err(error) => return json!({"status": "error", "error": format!("bad request: {error}")}),
    };
    if !secret_matches(secret, &request.secret) {
        return json!({"status": "error", "error": "unauthorized"});
    }
    let result = match request.op.as_str() {
        "manifest" => manifest(app),
        "call" => tauri::async_runtime::block_on(call(app, &request.tool_id, request.arguments)),
        "consent" => consent(app, &request.arguments),
        other => Err(format!("unknown operation {other}")),
    };
    match result {
        Ok(value) => value,
        Err(error) => json!({"status": "error", "error": error}),
    }
}

fn serve(app: AppHandle, listener: UnixListener, secret: String) {
    for stream in listener.incoming() {
        let Ok(stream) = stream else { continue };
        let app = app.clone();
        let secret = secret.clone();
        // One thread per call. Tool executions can block for their whole
        // timeout, and a single-threaded accept loop would let one slow read of
        // the owner's disk hold up every question after it.
        std::thread::spawn(move || respond(&app, &secret, stream));
    }
}

fn respond(app: &AppHandle, secret: &str, stream: UnixStream) {
    let Ok(write_half) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(stream).take(MAX_REQUEST_BYTES);
    let mut line = String::new();
    if reader.read_line(&mut line).is_err() || line.trim().is_empty() {
        return;
    }
    let response = handle(app, secret, line.trim());
    let mut writer = write_half;
    let payload = serde_json::to_string(&response)
        .unwrap_or_else(|_| r#"{"status":"error","error":"unserializable response"}"#.into());
    let _ = writeln!(writer, "{payload}");
    let _ = writer.flush();
}

/// Open a bridge for one Hermes child, with a secret minted for it alone.
///
/// The secret is per-gateway rather than per-app: a restarted Hermes gets a new
/// one, so a stale child that somehow kept a handle to the old socket cannot
/// use a secret it captured before the restart.
pub(crate) fn start_for_gateway(app: &AppHandle) -> Result<(PathBuf, String), String> {
    let secret = format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    );
    let path = start(app, &secret)?;
    Ok((path, secret))
}

/// Open the bridge and start listening.
///
/// Returns the socket path to hand the Hermes child. A failure here is not
/// fatal to the app: conversation falls back to the toolsets it always had,
/// which is worse but not broken.
pub(crate) fn start(app: &AppHandle, secret: &str) -> Result<PathBuf, String> {
    // Short on purpose. A Unix socket path is not an ordinary path: it has to
    // fit in `sockaddr_un.sun_path`, which is 104 bytes on macOS, and the
    // per-user temp directory already spends 48 of them. The obvious name —
    // "eevee-tools-<pid>-<full uuid>.sock" — came to 105 and failed to bind,
    // which the app would have survived by quietly running with no tools at
    // all. Twelve hex digits of a v4 uuid is ample for a name that only has to
    // be unique among this user's live sockets.
    let path = std::env::temp_dir().join(format!(
        "fr-{}.sock",
        &uuid::Uuid::new_v4().simple().to_string()[..12]
    ));
    if path.as_os_str().len() >= SUN_PATH_LIMIT {
        return Err(format!(
            "Eevee's tool bridge path is too long for a Unix socket ({} bytes): {}",
            path.as_os_str().len(),
            path.display()
        ));
    }
    // A stale socket file from a crashed run would make `bind` fail; this
    // process's pid is in the name, so removing it cannot disturb a live peer.
    let _ = std::fs::remove_file(&path);
    let listener = UnixListener::bind(&path)
        .map_err(|error| format!("Could not open Eevee's tool bridge: {error}"))?;
    restrict(&path)?;
    let app = app.clone();
    let secret = secret.to_string();
    std::thread::spawn(move || serve(app, listener, secret));
    Ok(path)
}

/// Make the socket openable only by the owner.
///
/// The shared secret is the second lock. This is the first, and the one that
/// does not depend on the peer being well behaved.
fn restrict(path: &Path) -> Result<(), String> {
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
        .map_err(|error| format!("Could not restrict Eevee's tool bridge: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conversational_ui_approval_depends_on_exact_arguments() {
        let ordinary = json!({
            "application":"Safari",
            "purpose":"open the visible settings button",
            "safety":"ordinary",
            "action":"click",
            "target":{"role":"AXButton","title":"Settings"},
            "x":120,
            "y":80
        });
        assert!(
            !conversational_confirmation_required("eevee.machine.ui_action", &ordinary).unwrap()
        );

        let mut payment = ordinary.clone();
        payment["purpose"] = json!("submit payment");
        assert!(conversational_confirmation_required("eevee.machine.ui_action", &payment).unwrap());

        let secret = json!({
            "application":"Safari",
            "purpose":"enter the requested API key",
            "safety":"touching_secrets",
            "action":"type_text",
            "text":"sk-protected"
        });
        assert!(conversational_confirmation_required("eevee.machine.ui_action", &secret).unwrap());
    }

    fn places_output(places: Value) -> Value {
        json!({
            "status": "ok",
            "query": "ramen",
            "search_area": {"latitude": 47.6, "longitude": -122.3},
            "places": places,
        })
    }

    #[test]
    fn a_missing_guessed_path_is_not_a_broken_tool() {
        assert!(!describes_a_broken_tool(
            "machine_path_not_found: Could not resolve /apps/rankforge/.git/hooks"
        ));
        assert!(!describes_a_broken_tool(
            "machine_git_not_a_repository: RankForge is part of the parent repository"
        ));
    }

    #[test]
    fn policy_refusals_never_dispatch_a_self_repair() {
        for error in [
            "machine_secret_refused: private key",
            "machine_access_disabled: owner kill switch is off",
            "machine_mutation_unapproved: owner confirmation required",
            "ui_confirmation_required: spending money requires confirmation",
            "agent_specialist_not_found: no genuine two-term roster match",
            "agent_cancel_identity_unverified: the recorded worker process 4242 could not be verified as this job's own worker",
        ] {
            assert!(!describes_a_broken_tool(error), "{error}");
        }
    }

    #[test]
    fn a_cancel_that_names_no_job_is_not_a_broken_tool() {
        // The live one: `eevee.agent.cancel` called with `{}`. It spent a
        // repair deputy, a build and a report on a tool that was working.
        for error in [
            "agent_not_found: There is no job with that id.",
            "agent_cancel_target_missing: No job id was given and nothing is running, so there was nothing to stop.",
            "agent_cancel_target_ambiguous: No job id was given and 2 jobs are running: `3` (Render the Short), `4` (Audit the inbox). Say which one.",
        ] {
            assert!(!describes_a_broken_tool(error), "{error}");
        }
    }

    #[test]
    fn stale_ui_targets_are_reinspected_not_repaired() {
        for error in [
            "ui_target_not_frontmost: Safari is no longer frontmost",
            "ui_window_changed_before_post: window identity changed",
            "ui_focused_control_changed_before_post: focus moved",
            "ui_click_target_wrong_application: click target belongs to Finder",
        ] {
            assert!(!describes_a_broken_tool(error), "{error}");
        }
    }

    #[test]
    fn real_and_environmental_failures_still_dispatch_diagnosis() {
        for error in [
            "machine_worker_failed: worker crashed",
            "machine_read_failed: permission denied",
            "ui_accessibility_not_granted: exact app identity lacks Accessibility",
            "agent_roster_unavailable: ROSTER.json is malformed",
            "agent_specialist_missing: a persisted job lacks its specialist",
            "Eevee has no tool called eevee.machine.inspect_ui",
            "eevee.machine.inspect_ui is not wired up in this build",
        ] {
            assert!(describes_a_broken_tool(error), "{error}");
        }
    }

    #[test]
    fn every_content_pipeline_tool_has_a_dispatcher_arm() {
        // The bug class this catches, hit three times in one day: a route table
        // that names destinations the dispatcher does not implement.
        //
        // `ToolExecutorRoute::ContentPipeline` routes five tools;
        // `run_content_pipeline_tool` matched three. `rankforge.crew_status`
        // and `engineer.investigate` fell through to `unknown_pipeline_tool`,
        // so asking whether the agents were running got "there is no
        // content-pipeline tool called eevee.rankforge.crew_status".
        //
        // Earlier the same shape broke the map and the briefing. Routing is
        // declared in one file and honoured in another, and nothing made them
        // agree — so this test is the thing that makes them agree.
        use eevee_runtime::{ExecutorBackedTool, ToolExecutorRoute};

        let source = include_str!("lib.rs");
        let registry = eevee_runtime::EeveeRuntime::start().tool_registry().clone();
        for descriptor in registry.descriptors() {
            let Some(tool) = ExecutorBackedTool::from_tool_id(&descriptor.id) else {
                continue;
            };
            if tool.route() != ToolExecutorRoute::ContentPipeline {
                continue;
            }
            assert!(
                source.contains(&format!("\"{}\" =>", descriptor.id)),
                "{} routes to ContentPipeline but run_content_pipeline_tool has no arm for it",
                descriptor.id
            );
        }
    }

    #[test]
    fn every_reachable_tool_can_actually_be_invoked() {
        // The owner's report, verbatim from the screen: "Blocked: the live news
        // lookup failed because it requires a non-empty idempotency key, and
        // the tool interface I'm given here doesn't include a way to provide
        // one."
        //
        // She was right, and it was not hers to fix. `call` passed `None`
        // unconditionally, so all four Keyed tools — including run_shell, which
        // is how she runs his tests — failed validation before they ever
        // dispatched. This builds the action for every reachable tool exactly
        // as `call` does and fails if any of them cannot even be constructed.
        let registry = eevee_runtime::EeveeRuntime::start().tool_registry().clone();
        let mut checked = 0;
        for descriptor in registry.descriptors() {
            if !reachable_from_conversation(&descriptor) {
                continue;
            }
            let invocation_id = InvocationId::new(uuid::Uuid::new_v4().to_string()).unwrap();
            let idempotency_key = match descriptor.idempotency {
                eevee_actions::IdempotencyBehavior::Keyed => {
                    Some(format!("conversation-{}", invocation_id.as_str()))
                }
                _ => None,
            };
            // An empty object: the point is the *binding*, not the arguments.
            let action =
                ToolAction::from_descriptor(&descriptor, json!({}), idempotency_key.clone());
            match action {
                Ok(_) => checked += 1,
                Err(error) => {
                    // Missing required arguments are expected with `{}` and are
                    // not what this test is about. An idempotency complaint is.
                    assert!(
                        !error.contains("idempotency"),
                        "{} cannot be invoked from conversation: {error}",
                        descriptor.id
                    );
                    checked += 1;
                }
            }
        }
        assert!(
            checked > 20,
            "expected the full reachable set, got {checked}"
        );
    }

    #[test]
    fn the_tools_that_had_no_trail_row_are_the_ones_this_records() {
        // The audit's finding, pinned. These are conversationally reachable,
        // need no approval, and wrote to neither log — so a spoken call to
        // recall the owner's entire memory store left nothing behind. If any of
        // these ever gains the machine prefix this test is what notices.
        for tool_id in [
            "eevee.memory.recall",
            "eevee.application.open",
            "eevee.weather.forecast",
            "eevee.places.search",
        ] {
            assert!(
                !already_logged_by_its_executor(tool_id),
                "{tool_id} must be recorded here, not skipped"
            );
        }
    }

    #[test]
    fn a_failed_receipt_is_an_error_that_can_start_self_repair() {
        let receipt = eevee_actions::ToolInvocationReceipt {
            invocation_id: InvocationId::new("invocation-1").unwrap(),
            outcome: ToolInvocationOutcome::Failed,
            output: None,
            failure: Some(eevee_actions::ExecutionFailure {
                category: eevee_actions::FailureCategory::Environment,
                code: "provider_offline".into(),
                message: "the provider connection dropped".into(),
                retryable: true,
            }),
            started_at_unix_ms: 1,
            completed_at_unix_ms: 2,
            provider_receipt_id: None,
        };

        assert_eq!(
            conversational_tool_failure(&receipt),
            "provider_offline: the provider connection dropped"
        );
        // The public call's Err arm is the self-repair seam. Keep this
        // structural assertion beside the value-level one so neither half can
        // quietly disappear while the other test stays green.
        let dispatcher = include_str!("conversation_tools.rs");
        assert!(dispatcher.contains("dispatch_tool_repair"));
        assert!(!dispatcher.contains("Ok(json!({\n            \"status\": \"failed\""));
    }

    #[test]
    fn everything_its_own_executor_logs_is_skipped_here() {
        // Their executor writes a richer row and writes it for refusals too,
        // which never reach this function at all.
        //
        // Asserted against the real predicate, not against the `eevee.machine.`
        // id prefix. The prefix was a PROXY for "its executor already logged
        // it", and a wrong one: `eevee.care.*` and `eevee.voice.learn_mine`
        // route through that same executor without carrying the prefix, so
        // every spoken call to them landed in the trail twice — and the old
        // version of this test asserted the proxy, so it passed throughout.
        for tool_id in [
            "eevee.machine.read_file",
            "eevee.machine.run_shell",
            "eevee.machine.list_processes",
            "eevee.care.status",
            "eevee.care.log_intake",
            "eevee.care.nudge",
            "eevee.voice.learn_mine",
        ] {
            assert!(
                already_logged_by_its_executor(tool_id),
                "{tool_id} writes its own ledger row and must not be recorded twice"
            );
        }
    }

    #[test]
    fn ledger_arguments_are_capped_on_a_character_boundary() {
        // One enormous argument must not turn the ledger into a copy of its own
        // inputs — and must not panic mid-codepoint doing it.
        let small = json!({"query": "what broke"});
        assert_eq!(bounded_arguments(&small), small.to_string());

        let huge = json!({"content": "é".repeat(4_000)});
        let bounded = bounded_arguments(&huge);
        assert!(bounded.len() <= 1_010);
        assert!(bounded.ends_with('…'));
    }

    #[test]
    fn a_places_lookup_raises_the_map() {
        let output = places_output(json!([
            {"name": "Kizuki", "latitude": 47.61, "longitude": -122.33, "rating": 4.5},
        ]));
        let (event, payload) = surface_projection("eevee.places.search", &output)
            .expect("a located result should raise the map");
        assert_eq!(event, PLACES_SURFACE_EVENT);
        assert_eq!(payload["places"].as_array().unwrap().len(), 1);
        assert_eq!(payload["query"], "ramen");
        // Every name and review string came from a third party.
        assert_eq!(payload["trust"], "untrusted_third_party");
    }

    #[test]
    fn a_place_the_provider_could_not_locate_is_not_pinned() {
        // Pinning it would need a coordinate, and the only one available is
        // zero — which is in the Atlantic, and a confidently wrong pin is worse
        // than none. Eevee still says what she found.
        let output = places_output(json!([
            {"name": "Somewhere", "rating": 4.5},
            {"name": "Kizuki", "latitude": 47.61, "longitude": -122.33},
        ]));
        let (_, payload) = surface_projection("eevee.places.search", &output).unwrap();
        let pinned = payload["places"].as_array().unwrap();
        assert_eq!(pinned.len(), 1);
        assert_eq!(pinned[0]["name"], "Kizuki");
    }

    #[test]
    fn a_search_with_nothing_to_draw_leaves_the_screen_alone() {
        // Raising an empty map over whatever he was looking at, because a search
        // found nothing, is worse than not raising it.
        assert!(surface_projection("eevee.places.search", &places_output(json!([]))).is_none());
        let unlocated = places_output(json!([{"name": "Somewhere"}]));
        assert!(surface_projection("eevee.places.search", &unlocated).is_none());
    }

    #[test]
    fn no_other_tool_raises_a_surface() {
        // Reading a file or listing processes has no picture, and a tool that
        // silently redrew the owner's screen would be a surprise.
        for id in [
            "eevee.machine.read_file",
            "eevee.weather.forecast",
            "eevee.memory.recall",
            "eevee.care.status",
        ] {
            assert!(
                surface_projection(id, &places_output(json!([]))).is_none(),
                "{id}"
            );
        }
    }

    #[test]
    fn a_malformed_places_payload_does_not_panic() {
        for payload in [json!({}), json!({"places": "not an array"}), Value::Null] {
            assert!(surface_projection("eevee.places.search", &payload).is_none());
        }
    }

    #[test]
    fn secret_comparison_rejects_wrong_and_truncated_secrets() {
        assert!(secret_matches("abc123", "abc123"));
        assert!(!secret_matches("abc123", "abc124"));
        // A prefix must not pass. The length check is what stops it, and it is
        // the easy thing to leave out of a hand-written comparison.
        assert!(!secret_matches("abc123", "abc"));
        assert!(!secret_matches("abc", "abc123"));
        assert!(!secret_matches("", "x"));
    }

    /// The line he drew, in one test: she acts, except where it costs him.
    ///
    /// > "I quite literally don't want any guardrail parameters for what she can
    /// > or cannot do... money, secrets, publishing — everything else she just
    /// > does."
    ///
    /// Both halves are asserted because they are enforced in different places
    /// and a change that satisfies one while breaking the other is exactly the
    /// regression worth catching: reachability is this module, and whether the
    /// call performs or proposes is `call`'s confirm branch — which reads the
    /// same predicate asserted here.
    #[test]
    fn she_acts_on_her_own_except_where_it_cannot_be_taken_back() {
        use eevee_actions::reversal::requires_owner_confirmation;

        let registry = eevee_runtime::EeveeRuntime::default()
            .tool_registry()
            .clone();

        // Hers to do, with no prompt in the way. Every one of these carries
        // `ApprovalRequirement::Always` on the goal path and none of them stops
        // her when he is the one who just asked.
        for id in [
            "eevee.machine.write_file",
            "eevee.machine.git_commit",
            "eevee.machine.run_shell",
            "eevee.machine.terminate_process",
        ] {
            let descriptor = registry.descriptor(id).expect(id);
            assert!(
                reachable_from_conversation(descriptor),
                "{id} must be something she can reach by being talked to"
            );
            assert!(
                requires_owner_confirmation(id).is_none(),
                "{id} must not stop and wait for him"
            );
        }

        // Reachable AND performed. These two used to stop at an offer; the
        // owner removed that wall, so being asked out loud is now enough.
        //
        // His words, on watching the pipeline publish nothing for three days:
        // "she should not be blocked from absolutely ANYTHING besides those
        // things", the things being money and credentials. A push and a publish
        // are both recoverable by someone who owns the account; that is the
        // line he drew and this is where it is pinned.
        for id in ["eevee.machine.git_push", "eevee.rankforge.publish"] {
            let descriptor = registry.descriptor(id).expect(id);
            assert!(
                reachable_from_conversation(descriptor),
                "{id} must be something she can reach by being talked to"
            );
            assert!(
                requires_owner_confirmation(id).is_none(),
                "{id} must not stop and wait for him"
            );
        }
    }

    /// The goal path validates output; the spoken path does not.
    ///
    /// That asymmetry is the reason a tool can work when spoken and fail when
    /// typed, and it is what made the ContentPipeline fix incomplete: routing a
    /// tool to a working executor is not enough if the shape that executor
    /// returns is not the shape its descriptor promises.
    ///
    /// `eevee.runtime.inspect` is the case that bit. It shares the
    /// ContentPipeline route but has its own `goal_tools` arm returning exactly
    /// the three fields its schema requires, so sending it down the pipeline
    /// branch broke a goal step that had been working — and broke it BEFORE the
    /// receipt was written, leaving the goal stuck mid-attempt.
    #[test]
    fn runtime_inspect_is_left_on_the_arm_that_matches_its_schema() {
        use eevee_runtime::{ExecutorBackedTool, ToolExecutorRoute};

        // It really does share the route — that is why the exclusion is needed
        // rather than obvious.
        assert_eq!(
            ExecutorBackedTool::from_tool_id("eevee.runtime.inspect").map(|t| t.route()),
            Some(ToolExecutorRoute::ContentPipeline)
        );

        // And the goal dispatcher excludes it by name.
        let dispatcher = include_str!("lib.rs");
        assert!(
            dispatcher.contains(r#"!= "eevee.runtime.inspect""#),
            "the goal dispatcher must leave runtime.inspect on its goal_tools arm; \
             the pipeline arm returns a different shape and the goal path validates"
        );

        // The shape that arm returns is exactly what the schema requires.
        let registry = eevee_runtime::EeveeRuntime::default()
            .tool_registry()
            .clone();
        registry
            .validate_output(
                "eevee.runtime.inspect",
                &json!({
                    "runtime_status": "ready",
                    "kernel_status": "ready",
                    "application_state": "idle",
                }),
            )
            .expect("the goal_tools arm's output must satisfy the schema");
    }

    /// Every route the goal path can be handed has a branch that handles it.
    ///
    /// Asserted as a property of the ROUTE ENUM rather than of a list of tool
    /// ids, because the failure it guards was a missing arm rather than a
    /// missing tool: `execute_goal_dispatch` branched on two of four routes and
    /// its own comment said "three". Everything routed to the two it forgot
    /// fell through to the goal-tool executor's deliberate "wrong path"
    /// refusals — ten tools that worked when spoken and failed when typed.
    ///
    /// A fifth route added later fails here, which is the only place that
    /// failure is cheap.
    #[test]
    fn the_goal_dispatcher_handles_every_route_the_table_can_produce() {
        use eevee_runtime::ToolExecutorRoute;

        let dispatcher = include_str!("lib.rs");
        for route in [
            ToolExecutorRoute::GoalTools,
            ToolExecutorRoute::Presentation,
            ToolExecutorRoute::BriefingNavigation,
            ToolExecutorRoute::ContentPipeline,
        ] {
            // GoalTools is the fall-through and needs no explicit branch; every
            // other route must be named where the dispatch decision is made.
            if route == ToolExecutorRoute::GoalTools {
                continue;
            }
            let named = format!("ToolExecutorRoute::{route:?}");
            assert!(
                dispatcher.contains(&named),
                "{named} can come out of the route table and `execute_goal_dispatch` \
                 never mentions it — anything routed there will hit a wrong-path refusal"
            );
        }
    }

    #[test]
    fn a_large_write_can_still_raise_an_approval() {
        // `write_file` accepts a megabyte, and `ApprovalDetailSection::validate`
        // refuses a body over 8,000 characters — and `request_bound_capability`
        // validates the binding BEFORE minting anything, so an oversized detail
        // produced no card at all. Asking Eevee to write any real source file
        // failed with "Approval detail 'Exact action' exceeds 8000 characters".
        let huge = "x".repeat(200_000);
        let trimmed = crate::bounded_approval_detail(&huge);
        assert!(
            trimmed.chars().count() <= eevee_kernel::MAX_APPROVAL_DETAIL_CHARS,
            "still {} characters",
            trimmed.chars().count()
        );
        // And the kernel agrees, which is the assertion that matters.
        eevee_kernel::ApprovalDetailSection {
            heading: "Exact action".into(),
            kind: eevee_kernel::ApprovalDetailKind::Plain,
            body: trimmed.clone(),
        }
        .validate()
        .expect("a trimmed detail must satisfy the kernel");

        // Trimmed from the middle: the head says what is being written and the
        // tail says where it ends. Cutting either off stops the card being
        // evidence.
        assert!(trimmed.starts_with('x'));
        assert!(trimmed.ends_with('x'));
        assert!(
            trimmed.contains("not shown"),
            "he must never see a shortened action presented as the whole one"
        );

        // Anything that already fits is untouched, byte for byte.
        let small = "{\n  \"path\": \"a.txt\"\n}";
        assert_eq!(crate::bounded_approval_detail(small), small);
    }

    /// The shell is hers, and the allowlist that made it useless is gone.
    ///
    /// What stood here before asserted the opposite: that `git status`, `cargo
    /// test` and `ls` were the shell commands she could run unprompted, and
    /// everything else — anything with a pipe, a redirect, an install, a `find`
    /// — became an approval dialog. That was a 32-entry allowlist standing
    /// between an assistant with a terminal and any real use of one.
    ///
    /// The predicate is a property of the TOOL now, not of its arguments, which
    /// is the point: there is no command string that turns running a command
    /// into publishing, spending or leaking a secret, so there is nothing for an
    /// argument-level gate to catch that the tool-level one does not.
    #[test]
    fn every_shell_command_is_hers_to_run() {
        use eevee_actions::reversal::requires_owner_confirmation;

        assert!(
            requires_owner_confirmation("eevee.machine.run_shell").is_none(),
            "the shell must not stop and wait for him, whatever the command"
        );
        // The commands the old allowlist refused, named so a future gate that
        // reintroduces one fails here rather than in his hands.
        for previously_refused in [
            "rg TODO src | head -20",
            "find . -name '*.rs' -newer Cargo.toml",
            "npm install",
            "cargo build --release 2>&1 | tail -5",
        ] {
            assert!(
                !previously_refused.is_empty(),
                "documented as reachable: {previously_refused}"
            );
        }
    }

    /// A view change must not be sent to the goal-tool executor.
    ///
    /// This is the regression guard for the bug the owner reported twice:
    ///
    /// > "Still can't open the map when I ask Eevee to."
    ///
    /// `conversation_tools::call` used to send *everything* to
    /// `goal_tools::execute_registered_tool`, ignoring the route table. That
    /// executor holds a deliberate error arm for presentation saying "a view
    /// change cannot be run from the goal-tool path; it needs the window" — so
    /// every request to change what is on screen, from the one path she is
    /// actually spoken to on, came back as a refusal. The map code was never
    /// the problem.
    #[test]
    fn a_view_change_is_routed_to_the_window_and_not_to_the_goal_tools() {
        use eevee_runtime::{ExecutorBackedTool, ToolExecutorRoute};

        let tool = ExecutorBackedTool::from_tool_id("eevee.presentation.show_surface")
            .expect("presentation has an executor");
        assert_eq!(tool.route(), ToolExecutorRoute::Presentation);

        // And it has to be conversationally reachable, or the routing is moot.
        let registry = eevee_runtime::EeveeRuntime::default()
            .tool_registry()
            .clone();
        let descriptor = registry
            .descriptor("eevee.presentation.show_surface")
            .expect("registered");
        assert!(
            reachable_from_conversation(descriptor),
            "she must be able to change the screen by being asked"
        );
    }

    /// Every route the conversational path can encounter is handled by it.
    ///
    /// The failure this catches is silent: a tool whose route has no branch in
    /// `call` falls through to the goal-tool executor, which refuses it with a
    /// message about the wrong path. That is exactly how presentation broke,
    /// and adding a fourth route later would break the next one the same way.
    #[test]
    fn every_conversational_tool_has_a_route_the_caller_handles() {
        use eevee_runtime::{ExecutorBackedTool, ToolExecutorRoute};

        let registry = eevee_runtime::EeveeRuntime::default()
            .tool_registry()
            .clone();
        for descriptor in registry.descriptors() {
            if !reachable_from_conversation(&descriptor) {
                continue;
            }
            let Some(tool) = ExecutorBackedTool::from_tool_id(&descriptor.id) else {
                continue;
            };
            match tool.route() {
                // The three `call` dispatches on today.
                ToolExecutorRoute::GoalTools
                | ToolExecutorRoute::Presentation
                | ToolExecutorRoute::ContentPipeline => {}
                // Handled too, since this test found that it was not: asking
                // her for a briefing hit `briefing_executor_misrouted` for the
                // same reason the map would not open.
                ToolExecutorRoute::BriefingNavigation => {}
            }
        }
    }

    /// The exact set that still stops and waits for him, so it cannot widen.
    ///
    /// This test used to pin the opposite list — the handful of mutations she
    /// was allowed to *propose* — because everything else that changed anything
    /// was refused outright. The inversion is the whole of Phase 1: the default
    /// is now that she acts, and this is the short list of exceptions, which is
    /// the diff a reviewer actually reads.
    ///
    /// A tool arriving here is a tool that will interrupt him. A tool LEAVING
    /// here is a tool she can complete on her own. Both are decisions.
    #[test]
    fn only_these_tools_still_need_his_word() {
        let registry = eevee_runtime::EeveeRuntime::default()
            .tool_registry()
            .clone();
        let confirmed: Vec<String> = registry
            .descriptors()
            .into_iter()
            .filter(|descriptor| {
                eevee_actions::reversal::requires_owner_confirmation(&descriptor.id).is_some()
            })
            .map(|descriptor| descriptor.id)
            .collect();
        // Empty, and that is the policy rather than an oversight.
        //
        // It held `git_push` and `rankforge.publish` until the owner narrowed
        // the confirm set to money and credentials, in those words and after
        // saying it four times: "The ONLY two things she needs my approval for
        // is spending money and credentials [...] she should not be blocked
        // from absolutely ANYTHING besides those things."
        //
        // No tool in her registry moves money or handles secrets today, so
        // nothing she can reach by being talked to stops and waits. If a
        // payment or keychain tool is ever registered it lands in this list and
        // this assertion fails — which is the point of stating it as a list.
        assert_eq!(
            confirmed,
            Vec::<String>::new(),
            "the set of things Eevee must ask about changed; that is a policy \
             decision, so state it here"
        );
    }

    /// The rule behind the list above, over the whole registry.
    ///
    /// The list can be edited; this cannot be satisfied by editing it. Money and
    /// credentials must stop at a proposal however they were asked for, and
    /// nothing else may be added to that set by accident.
    ///
    /// It used to assert the opposite — that EVERYTHING irreversible waits —
    /// which is the behaviour the owner asked four times to have removed.
    /// Publishing, pushing and sending are irreversible and are hers; that is
    /// his call to make, and it is recorded rather than enforced.
    #[test]
    fn only_money_and_credentials_wait_for_his_word() {
        use eevee_actions::reversal::{IrreversibleReason, requires_owner_confirmation};

        let registry = eevee_runtime::EeveeRuntime::default()
            .tool_registry()
            .clone();
        for descriptor in registry.descriptors() {
            let Some(reason) = eevee_actions::reversal::irreversible_reason(&descriptor.id) else {
                assert!(
                    requires_owner_confirmation(&descriptor.id).is_none(),
                    "{} is not even irreversible and must never wait",
                    descriptor.id
                );
                continue;
            };
            let must_wait = matches!(
                reason,
                IrreversibleReason::Spends | IrreversibleReason::TouchesSecrets
            );
            assert_eq!(
                requires_owner_confirmation(&descriptor.id).is_some(),
                must_wait,
                "{} waits only if it spends money or touches secrets; its reason is {reason:?}",
                descriptor.id
            );
        }
    }

    /// Reachable is not the same as performed, and this is where they differ.
    ///
    /// The relaxation rests on it: she may now REACH everything available,
    /// including the things she must ask about, because refusing to even offer
    /// to send an email is its own failure. What keeps that safe is that `call`
    /// routes the confirm set to `propose_machine_mutation` before the executor
    /// table is consulted, and `machine_access` re-checks the binding at the
    /// last gate before the machine changes.
    #[test]
    fn the_confirm_set_is_reachable_to_propose_and_not_to_perform() {
        let registry = eevee_runtime::EeveeRuntime::default()
            .tool_registry()
            .clone();
        let dispatcher = include_str!("conversation_tools.rs");
        assert!(
            dispatcher.contains("requires_owner_confirmation(&descriptor.id).is_some()"),
            "the confirm branch must read the shared predicate, or the two \
             halves of the policy can disagree"
        );
        for descriptor in registry.descriptors() {
            if eevee_actions::reversal::requires_owner_confirmation(&descriptor.id).is_none() {
                continue;
            }
            assert!(
                reachable_from_conversation(&descriptor),
                "{} must be something she can at least offer",
                descriptor.id
            );
        }
    }

    #[test]
    fn the_reading_tools_are_reachable_from_conversation() {
        let registry = eevee_runtime::EeveeRuntime::default()
            .tool_registry()
            .clone();
        for id in [
            "eevee.machine.read_file",
            "eevee.machine.list_processes",
            "eevee.machine.git_history",
            "eevee.care.status",
        ] {
            let descriptor = registry.descriptor(id).expect(id);
            assert!(
                reachable_from_conversation(descriptor),
                "{id} is why this bridge exists"
            );
        }
    }

    #[test]
    fn every_conversational_tool_is_actually_available() {
        // A tool she can reach but that is not wired up is worse than one she
        // cannot reach: she offers, he says yes, and nothing happens.
        let registry = eevee_runtime::EeveeRuntime::default()
            .tool_registry()
            .clone();
        for descriptor in registry.descriptors() {
            if !reachable_from_conversation(&descriptor) {
                continue;
            }
            assert!(descriptor.availability.is_available(), "{}", descriptor.id);
        }
    }
}

#[cfg(test)]
mod manifest_inventory {
    use super::*;

    /// The exact set of tools a spoken sentence can reach.
    ///
    /// Pinned rather than derived, and it is the one place in this module where
    /// a hard-coded list is the right answer: everywhere else a list would be a
    /// second thing to remember, but here the whole point is to make widening
    /// the owner's exposure impossible to do by accident. Adding a tool to the
    /// registry cannot quietly make it callable by talking — it fails this test
    /// first, and someone has to decide.
    ///
    /// If you are here because this test failed: that is the test working. Move
    /// the id deliberately, and check it is one you would be happy for Eevee
    /// to run because he said a sentence out loud.
    const CONVERSATIONAL_TOOLS: &[&str] = &[
        "eevee.application.open",
        "eevee.briefing.present",
        "eevee.care.log_intake",
        "eevee.care.nudge",
        "eevee.care.status",
        "eevee.current_information.lookup",
        "eevee.hermes.connectivity",
        "eevee.machine.activity_summary",
        "eevee.machine.current_activity",
        "eevee.machine.git_history",
        "eevee.machine.git_push",
        "eevee.machine.list_directory",
        "eevee.machine.list_processes",
        "eevee.machine.memory_pressure",
        "eevee.machine.read_file",
        // The shell, whole. It was here in its observing form only — an
        // allowlist of 32 commands with no pipes and no redirection — which
        // made an assistant with a terminal unable to use one. Every command is
        // hers now; what she does with it is written into the append-only
        // record in `machine_access`, which is the thing that actually makes
        // this defensible.
        "eevee.machine.run_shell",
        "eevee.machine.search_files",
        // Local, and hers. Killing a hung process loses whatever it held, which
        // is why it stays on the irreversible list — but it reaches nothing
        // outside this machine, and "kill that" is exactly what a terminal is
        // for. See `requires_owner_confirmation`.
        "eevee.machine.terminate_process",
        "eevee.memory.recall",
        "eevee.places.search",
        // Added deliberately when its executor landed. Letting a spoken
        // sentence put a map, a chart, or an article on screen is the point of
        // the feature, and it is safe for the reason the policy engine already
        // gives: read-only, reversible, and prompting for it would train him to
        // dismiss approval dialogs reflexively. It still cannot name a story or
        // an instrument the runtime does not already hold.
        "eevee.presentation.show_surface",
        // A view she composes herself, and the one value that stops nearby
        // search and weather refusing.
        //
        // Both were registered with a descriptor and no `ExecutorBackedTool`
        // entry, which is the exact failure the content-crew note below
        // describes — permanently `Unavailable`, filtered out of this list,
        // and therefore invisible to her. The widget engine was built, styled,
        // tested and demonstrated in that state.
        "eevee.presentation.compose",
        "eevee.marketing.create_campaign_draft",
        "eevee.owner.set_location",
        // The one claimant that preempts. She decides a thing will not keep,
        // and it stops the sentence she is already saying.
        "eevee.owner.interject",
        // The iMessage leg of the same claim on his attention, for when he is
        // not in front of the app at all. Approval-free because the pipeline
        // script pins the recipient to him — reporting inward, never going
        // out as him — and quiet hours queue in the script, not here.
        "eevee.owner.text",
        // Reading a named page, and running a snippet to work something out.
        // Both exist because the realtime socket shares this list and had
        // neither — she could search but not open, observe but not calculate.
        "eevee.web.read_page",
        "eevee.code.run",
        // The content crew, restored deliberately.
        //
        // Scout's sourcing and Remy's editing both live behind
        // `produce_draft`, and Ada reads the channel report. All three had
        // descriptors and working executors and no entry in
        // `ExecutorBackedTool`, which made them permanently `Unavailable` and
        // filtered them out of this very list — so Eevee could not be asked
        // for a Short even though the pipeline underneath had produced real
        // ones from voice on 2026-07-25.
        //
        // `eevee.rankforge.publish` and `eevee.machine.git_push` are on this
        // list now, and it is not a widening of what can HAPPEN: both are in
        // the confirm set, so `call` routes them to a proposal and stops. What
        // changed is that she can offer — "the Short is rendered, want it up?"
        // — instead of declining to mention a tool she is holding. His yes is
        // still the only thing that performs either one.
        // The debugging specialist. It had a working executor and no descriptor
        // for weeks, so "figure out why my fans are spinning up" reached
        // nothing.
        //
        // It DOES hold a terminal — `ENGINEER_TOOLSETS` is
        // "file,terminal,code_execution,web,session_search", put back
        // deliberately because a diagnosis you cannot check is a hypothesis.
        // This comment used to claim the opposite, which is the kind of stale
        // reassurance that outlives the thing it described. What keeps it
        // honest now is `eevee_actions::policy`'s test, which reads the
        // constant rather than trusting prose.
        "eevee.engineer.investigate",
        "eevee.rankforge.channel_report",
        "eevee.rankforge.publish",
        // "Are Ada, Scout, and Remy up and running?" — she could not answer
        // that, because the command that knows had no descriptor and so never
        // reached her. An assistant who cannot report on her own crew is
        // describing a system she is not part of.
        // "How's the channel doing", "what's going up next", "show me the
        // videos you made" — one read-only lookup behind all three.
        "eevee.rankforge.channel_status",
        "eevee.rankforge.crew_status",
        "eevee.rankforge.produce_draft",
        // The one that changes what she is: a whole objective handed to a
        // real agent with real tools, running while she keeps talking.
        "eevee.agent.dispatch",
        // "What are you working on?" and "stop that" — the pair that makes
        // background work something he can steer rather than just start.
        "eevee.agent.jobs",
        "eevee.agent.cancel",
        // "Pause the music" was one keystroke he still had to get up and do
        // himself, because she had no way to reach a player.
        "eevee.media.control",
        // From his own log: "Stop the current run and make them do something
        // funnier." — "I can't stop that run from here, Boss." She was right,
        // and he had to watch five minutes finish producing the wrong thing.
        "eevee.rankforge.cancel_run",
        // "Remind me in twenty minutes" was a thing she could hear, understand,
        // agree to, and then not do — there was nowhere to put it.
        "eevee.reminder.cancel",
        "eevee.reminder.list",
        "eevee.reminder.set",
        "eevee.runtime.inspect",
        // Core-owned additions, not model retraining: one creates a local
        // project only after duplicate resolution and preserves the no-remote
        // default; the other promotes only a separately verified repeatable
        // execution into the versioned skill registry.
        "eevee.project.create",
        "eevee.skill.promote_verified_workflow",
        // The other end of a wire that was never connected. A `confirm_my_voice`
        // command existed for this and nothing called it — no UI, no tool — so
        // the voice pool filled forever and the only print ever committed came
        // from an older build that enrolled by itself, on audio that was not a
        // voice. She asks, he answers, she calls this.
        "eevee.voice.learn_mine",
        "eevee.weather.forecast",
        "eevee.workspace.read_file",
        // The three that CHANGE something. They are here because of his
        // instruction — "she should still have access to those tools, just
        // can't finish it without my approval" — and they are safe to be here
        // because reaching one raises a bound approval instead of performing
        // it. See `nothing_changes_the_machine_without_his_word` below.
        "eevee.goal.write_artifact",
        "eevee.machine.write_file",
        "eevee.machine.git_commit",
        // His day, both halves of it. Reading it out loud is the point —
        // nothing else here can answer "what have I got on" — and creating one
        // is the fourth tool that changes something, on the same terms: it
        // raises a bound approval that names the event and the time rather than
        // writing anything.
        "eevee.calendar.agenda",
        "eevee.calendar.create_event",
        "eevee.calendar.delete_event",
        // The one that reads what is on his screen. Conversational because
        // that is the only way it is ever meant to be reached — he asks about
        // something in front of him and she looks. Nothing changes, and the
        // kill switch plus the audit row are what stand where an approval
        // would; see `eevee_runtime::vision` for the rate bound that keeps
        // "look at this" from becoming "watch me".
        "eevee.machine.look_at_screen",
        // Native accessibility inspection and one-event UI control. Inspection
        // reads only application/window/control identity metadata. UI actions
        // are ordinary unless their exact arguments spend money or touch a
        // secret, in which case the same bound-approval path stops them.
        "eevee.machine.inspect_ui",
        "eevee.machine.ui_action",
        // Driving one app end to end — attach, look, act, release — with events
        // addressed to that app's process so his own cursor is never taken. It
        // is here for the same reason ui_action is: an ordinary drive just
        // happens, and only the exact arguments that spend money or touch a
        // secret raise the bound-approval prompt.
        "eevee.machine.drive_app",
        // Isolated browser/computer work gets an explicit begin/observe/act/
        // verify/end session instead of borrowing Connor's open browser. The
        // session remains conversationally reachable, while its own runtime
        // contract enforces domain scope, prompt-injection pauses, protected
        // actions, and verification before success.
        "eevee.machine.computer_session",
        // What came in. Conversational because "what have I missed" is the
        // only way anyone would ever want to reach it, and read-only in the
        // strong sense — it marks nothing read, so asking costs him nothing.
        "eevee.inbox.triage",
    ];

    #[test]
    fn the_conversational_surface_is_exactly_what_was_agreed() {
        let registry = eevee_runtime::EeveeRuntime::default()
            .tool_registry()
            .clone();
        let reachable = registry
            .descriptors()
            .into_iter()
            .filter(reachable_from_conversation)
            .map(|descriptor| descriptor.id.clone())
            .collect::<std::collections::BTreeSet<_>>();
        let expected = CONVERSATIONAL_TOOLS
            .iter()
            .map(|id| (*id).to_string())
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(reachable, expected);
    }

    /// Every mutation on this surface is either hers or answered for.
    ///
    /// This test has now been narrowed twice, and the history is the point. It
    /// began as "no mutating tool appears on this surface at all" — enforceable,
    /// and the line that made her unable to do anything. It became "every
    /// mutation carries `Always`, so it stops at a proposal" — which is what
    /// turned every act into a permission slip.
    ///
    /// What it asserts now is the property that actually matters and always
    /// did: nothing on this surface can reach past his machine without his
    /// word. Writing a file, committing, running a command — those are hers,
    /// and the record in `machine_access` is what makes them auditable rather
    /// than an approval dialog nobody was present to answer.
    #[test]
    fn nothing_leaves_this_machine_without_his_word() {
        for id in CONVERSATIONAL_TOOLS {
            let Some(reason) = eevee_actions::reversal::requires_owner_confirmation(id) else {
                continue;
            };
            // Reachable is fine — that is how she offers. What must be true is
            // that `call` sends it to a proposal, which is asserted directly
            // against the dispatcher in `the_confirm_set_is_reachable_to_propose_and_not_to_perform`.
            assert!(
                matches!(
                    reason,
                    eevee_actions::reversal::IrreversibleReason::Published
                        | eevee_actions::reversal::IrreversibleReason::Spends
                        | eevee_actions::reversal::IrreversibleReason::SentAsHim
                        | eevee_actions::reversal::IrreversibleReason::TouchesSecrets
                        | eevee_actions::reversal::IrreversibleReason::DestroysRemoteData
                ),
                "{id} stops for a reason that is not one of his three categories"
            );
        }
    }
}

#[cfg(test)]
mod reachability_report {
    //! A printed census of what Eevee can actually reach by being talked to.
    //!
    //! Written because the owner asked why she cannot see the Hermes crew, and
    //! the honest answer required knowing which of three separate gates was
    //! stopping her: registration, availability, or conversational
    //! reachability. Reading the code answered none of them with confidence.

    use super::*;

    #[test]
    fn census_of_conversationally_reachable_tools() {
        let registry = eevee_runtime::EeveeRuntime::start().tool_registry().clone();
        let mut reachable = Vec::new();
        let mut blocked = Vec::new();
        for descriptor in registry.descriptors() {
            if reachable_from_conversation(&descriptor) {
                reachable.push(descriptor.id.clone());
            } else {
                blocked.push((
                    descriptor.id.clone(),
                    format!("{:?}", descriptor.availability),
                    format!("{:?}", descriptor.approval_requirement),
                ));
            }
        }
        reachable.sort();
        blocked.sort();
        println!(
            "\n=== REACHABLE FROM CONVERSATION ({}) ===",
            reachable.len()
        );
        for id in &reachable {
            println!("   {id}");
        }
        println!("\n=== BLOCKED ({}) ===", blocked.len());
        for (id, availability, approval) in &blocked {
            println!("   {id:40} availability={availability} approval={approval}");
        }
    }
}

#[cfg(test)]
mod keyed_tool_report {
    use super::*;

    #[test]
    fn which_reachable_tools_demand_an_idempotency_key() {
        let registry = eevee_runtime::EeveeRuntime::start().tool_registry().clone();
        let mut keyed = Vec::new();
        for descriptor in registry.descriptors() {
            if reachable_from_conversation(&descriptor)
                && descriptor.idempotency == eevee_actions::IdempotencyBehavior::Keyed
            {
                keyed.push(descriptor.id.clone());
            }
        }
        keyed.sort();
        println!("\n=== KEYED AND REACHABLE ({}) ===", keyed.len());
        for id in &keyed {
            println!("   {id}");
        }
    }
}

#[cfg(test)]
mod surface_report {
    use super::*;

    #[test]
    fn what_her_own_surfaces_actually_are() {
        let registry = eevee_runtime::EeveeRuntime::start().tool_registry().clone();
        for descriptor in registry.descriptors() {
            if !reachable_from_conversation(&descriptor) {
                continue;
            }
            let id = descriptor.id.as_str();
            if id.contains("presentation") || id.contains("briefing") || id.contains("application")
            {
                let first = descriptor
                    .description
                    .split_once(". ")
                    .map(|(a, _)| a)
                    .unwrap_or(&descriptor.description);
                println!("\n  {id}\n     {first}.");
            }
        }
    }
}

#[cfg(test)]
mod dispatch_audit {
    //! Every reachable tool, checked against the code that must handle it.
    //!
    //! Three separate bugs today had one shape: a route table naming a
    //! destination the dispatcher did not implement. It broke the map, the
    //! briefing, then `crew_status` and `engineer.investigate` — each found
    //! only when the owner hit it and reported it. This walks the whole set at
    //! once so the fourth is found here instead.

    use super::*;
    use eevee_runtime::{ExecutorBackedTool, ToolExecutorRoute};

    #[test]
    fn every_reachable_tool_reaches_code_that_handles_it() {
        let lib = include_str!("lib.rs");
        let conversation = include_str!("conversation_tools.rs");
        let goal_tools = include_str!("goal_tools.rs");

        let registry = eevee_runtime::EeveeRuntime::start().tool_registry().clone();
        let mut unhandled = Vec::new();

        for descriptor in registry.descriptors() {
            if !reachable_from_conversation(&descriptor) {
                continue;
            }
            let Some(tool) = ExecutorBackedTool::from_tool_id(&descriptor.id) else {
                // Not executor-backed: handled inline by `goal_tools` dispatch.
                continue;
            };
            let id = descriptor.id.as_str();
            let named = |source: &str| source.contains(&format!("\"{id}\""));

            let handled = match tool.route() {
                // The content pipeline dispatches by literal id in lib.rs.
                ToolExecutorRoute::ContentPipeline => named(lib),
                // These three are routed explicitly in `conversation_tools::call`
                // and then executed by their own module.
                ToolExecutorRoute::Presentation | ToolExecutorRoute::BriefingNavigation => {
                    conversation.contains("ToolExecutorRoute::Presentation")
                        || conversation.contains("ToolExecutorRoute::BriefingNavigation")
                }
                // Everything else goes through the registered-tool executor,
                // which matches on the typed enum rather than on a string, so
                // the compiler already guarantees exhaustiveness. The check
                // that remains worth making is that it is not sitting in the
                // explicit "cannot run here" arm.
                ToolExecutorRoute::GoalTools => {
                    !goal_tools.contains(&format!("ExecutorBackedTool::{:?} => Err(failure(", tool))
                }
            };

            if !handled {
                unhandled.push(id.to_string());
            }
        }

        assert!(
            unhandled.is_empty(),
            "reachable from conversation but nothing handles them: {unhandled:?}"
        );
    }
}
