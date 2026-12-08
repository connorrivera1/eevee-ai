//! Eevee's machine access: six ungated reads, and five mutations behind an
//! owner approval.
//!
//! # What this closes
//!
//! Diagnosing a real fault on a real machine is mostly *access*, not
//! reasoning — find the process, read the numbers, grep the log, open the
//! source, check which device it selects, look for the missing call. Eevee
//! runs on a model that can do the reasoning and had no way to get any of the
//! evidence. These six executors are that evidence: read a file, search a tree,
//! list a directory, list processes, read memory pressure, read git history.
//!
//! # Why they can be ungated
//!
//! Because their inputs are *structured*. Every argument below is a path, a
//! glob, a regex, a PID, a line count, or a subcommand from a closed enum.
//! None of them is a command string, and there is no code path here that
//! assembles one from caller-supplied text: the three tools that spawn a
//! process (`ps`, `vm_stat`/`sysctl`, `git`) build a fixed argument vector with
//! no shell, and caller input reaches `argv` only as a validated path, a
//! validated ref, or a bounded integer — never as a flag and never as a word
//! the shell would split.
//!
//! That matters because untrusted web content — RSS items, article bodies —
//! flows into the same model context that emits these calls. If any field here
//! took prose, a news headline could become execution.
//!
//! # The gated mutation tier, and why it may take a command string
//!
//! The five executors at the bottom of this file change the machine: write a
//! file, run a shell command, kill a process, commit, push. `run_shell` takes
//! exactly the free-form command string the read tier forbids, and that is not
//! an inconsistency — it is the design. The read tier is safe because of the
//! *shape of its arguments*; this tier is safe because of the *approval*. A
//! sentence in an article can still propose a command, but it cannot answer the
//! card the owner is shown, and that card renders the literal command, the
//! literal patch, and the process's real identity — see
//! `eevee_runtime::machine_access::machine_mutation_approval`.
//!
//! So every mutation executor below begins the same way: it demands a
//! [`BoundActionAuthorization`] that matches this exact action's signature and
//! idempotency key, and refuses without one. The generic executor wrapper in
//! `goal_tools` checks the same thing first. The duplication is deliberate —
//! this is the last function before the machine changes, and it does not
//! delegate the question of whether it may.
//!
//! # The three guards every executor passes through
//!
//! 1. **The kill switch**, resolved per invocation from the environment and a
//!    live control file, so the whole surface can be cut without a rebuild or
//!    even a restart.
//! 2. **Secret hygiene**, applied to the *canonicalized* path, on reads, on
//!    every search hit, and on every git diff section — because an ungated
//!    reader is an exfiltration primitive and the tool cannot tell an induced
//!    read from an intended one.
//! 3. **The audit log**, written for every invocation including refusals, and
//!    never able to block or fail one.
//!
//! Plus a hard deadline on each, so a search rooted at `/` returns a bounded,
//! honestly-marked partial result instead of hanging the runtime.

use eevee_actions::{ExecutionFailure, FailureCategory, ToolInvocation};
use eevee_db::{MachineAccessLogEntry, MachineAccessOutcome};
use eevee_runtime::machine_access::{
    CredentialRule, MACHINE_ACCESS_CONTROL_FILE, MACHINE_ACCESS_ENV_VAR,
    MACHINE_BINARY_SNIFF_BYTES, MACHINE_COMMIT_MAX_PATHS, MACHINE_GIT_MAX_COUNT,
    MACHINE_GIT_MAX_OUTPUT_BYTES, MACHINE_LIST_MAX_ENTRIES, MACHINE_PROCESS_MAX_RESULTS,
    MACHINE_READ_MAX_BYTES, MACHINE_READ_MAX_LINES, MACHINE_SEARCH_LINE_CHARS,
    MACHINE_SEARCH_MAX_DEPTH, MACHINE_SEARCH_MAX_FILE_BYTES, MACHINE_SEARCH_MAX_RESULTS,
    MACHINE_SHELL_DEFAULT_TIMEOUT_MS, MACHINE_SHELL_MAX_OUTPUT_BYTES, MACHINE_SHELL_MAX_TIMEOUT_MS,
    MACHINE_SHELL_MIN_TIMEOUT_MS, MACHINE_WRITE_MAX_BYTES, binary_refusal, credential_content,
    credential_refusal, human_bytes, mutation_path_refusal, private_key_armor,
    redact_machine_access_arguments, resolve_machine_access,
};
use eevee_runtime::{BoundActionAuthorization, ExecutorBackedTool};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::io::AsyncWriteExt;
use zeroize::Zeroizing;

const BROWSER_CONTROLLER_MAX_OUTPUT_BYTES: usize = 12 * 1024 * 1024;

/// Where an invocation is written down.
///
/// A port rather than the concrete `eevee_db` handle for the same reason the
/// Hermes probe is one: the executors below are pure functions of a filesystem
/// and a few subprocesses, and threading a sqlite writer into them would make
/// the success paths untestable without a database. The app supplies the real
/// writer; tests supply a recorder they can read back.
pub(crate) trait MachineAccessAudit: std::fmt::Debug + Send + Sync {
    fn record(&self, entry: MachineAccessLogEntry);
}

/// Receives only the controller's already-redacted semantic result. The sink
/// must never retain a screenshot or credential value.
pub(crate) trait BrowserObservationSink: std::fmt::Debug + Send + Sync {
    fn observe(&self, result: &Value);
}

impl MachineAccessAudit for eevee_db::MachineAccessLogHandle {
    fn record(&self, entry: MachineAccessLogEntry) {
        eevee_db::MachineAccessLogHandle::record(self, entry);
    }
}

/// What the machine-access executors need that the rest of the goal context
/// does not supply: somewhere to write the record, and where to look for the
/// live kill switch.
#[derive(Clone, Debug)]
pub(crate) struct MachineAccessContext {
    /// Directory holding [`MACHINE_ACCESS_CONTROL_FILE`]. Read on every
    /// invocation, not cached, so flipping the switch takes effect on the next
    /// tool call rather than the next launch.
    pub control_directory: PathBuf,
    pub audit: Arc<dyn MachineAccessAudit>,
    /// Where spans of the owner's attention are kept.
    ///
    /// On this context rather than beside it because the standing watch is part
    /// of this tier: it answers to the same kill switch and writes into the
    /// same append-only record, and a second context holding the store would
    /// have made those two facts something to remember rather than something
    /// the type says. `None` in the execution contexts that keep no record —
    /// the executors refuse there rather than reporting an empty day, which
    /// would be a claim about the owner instead of about Eevee's reach.
    pub activity: Option<Arc<dyn super::screen_activity::ActivityHistory>>,
    /// What the owner said about himself, and what Eevee has already said back.
    ///
    /// On this context beside `activity` because the self-care tools derive
    /// their figures from that same standing watch, so they answer to the same
    /// kill switch and land in the same append-only record. `None` in the
    /// execution contexts that keep no such record — the executors refuse there
    /// rather than reporting an empty log, which would be a claim about the
    /// owner instead of about Eevee's reach.
    pub care: Option<Arc<dyn super::self_care::CareLog>>,
    /// Canonical directories a mutation may touch.
    ///
    /// An allowlist, and one the *app* supplies rather than this module
    /// hard-coding — a denylist of places not to write is a list of the ones
    /// somebody thought of, and the interesting damage is always somewhere
    /// else. An empty list means no mutation can find a legal path, which is
    /// the correct reading of "nobody has said where Eevee may write".
    pub mutation_roots: Vec<PathBuf>,
    /// The pooled voice turns, and the print if one has been committed.
    ///
    /// `None` in contexts that have no voice pool, where `voice__learn_mine`
    /// refuses rather than silently succeeding at nothing.
    pub voiceprints: Option<Arc<super::voiceprint_store::VoiceprintState>>,
    /// What one-frame looking needs: a vision model, and the moment of the last
    /// capture.
    ///
    /// On this context rather than beside it for the reason `activity` is —
    /// reading the screen answers to the same kill switch and lands in the same
    /// append-only record, and a second context holding it would have made that
    /// something to remember rather than something the type says. `None` where
    /// no model is reachable; the executor refuses there rather than describing
    /// a screen it never saw.
    pub vision: Option<Arc<VisionContext>>,
    /// The one drive session, if this context can drive applications.
    ///
    /// On this context beside `vision` because driving answers to the same kill
    /// switch and lands in the same append-only record — reaching into his
    /// machine with addressed events is exactly what the switch is for. `None`
    /// in contexts with no overlay surface (tests, headless ticks); the
    /// executor refuses there rather than posting events nobody can watch.
    pub drive: Option<Arc<super::app_drive::DriveContext>>,
    /// The isolated browser controller executable.
    ///
    /// `None` in tests and headless contexts so a registry sweep can prove the
    /// executor route without starting Chrome or touching durable browser
    /// state. Production resolves one fixed owner-installed or source-tree
    /// executable; the model never supplies this path.
    pub browser_controller: Option<PathBuf>,
    /// Projects verified DOM/Accessibility observations into authoritative
    /// Core world state. Absent in headless/test contexts.
    pub browser_observations: Option<Arc<dyn BrowserObservationSink>>,
    /// The domain-bound Keychain broker used by `fill_credential`.
    ///
    /// The model holds only an opaque id. The broker's resolved values exist
    /// only long enough to build one private controller request and are never
    /// returned or written to the machine-access ledger.
    pub login_credentials: Option<Arc<super::login_credentials::LoginCredentialBroker>>,
    /// What Eevee has already told him about, so she does not tell him twice.
    ///
    /// In memory rather than in the database on purpose: this is a fact about
    /// one conversation's worth of "what have I missed", not a history worth
    /// keeping. A set that survived a restart would silently suppress the first
    /// triage after a relaunch, which is the one most likely to matter.
    /// `None` where nothing triages.
    pub surfaced_inbox_ids: Option<Arc<Mutex<BTreeSet<String>>>>,
}

/// The vision model, and the clock that stops it becoming a recorder.
///
/// The interval lives here rather than in the database because it bounds a
/// *rate*, not a history: what matters is how long ago the last look was in
/// this running process, and a value that survived a restart would only serve
/// to refuse the first question after a relaunch.
pub(crate) struct VisionContext {
    pub client: eevee_anthropic::chat::ChatClient,
    pub last_capture_at_unix_ms: Mutex<Option<i64>>,
}

impl std::fmt::Debug for VisionContext {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("VisionContext").finish()
    }
}

impl MachineAccessContext {
    /// The kill switch, resolved now.
    ///
    /// `pub(crate)` because the activity sampler consults it on every tick as
    /// well. Switching observation off has to mean now, not at the next
    /// relaunch, and that is the same requirement this already serves for tool
    /// invocations — so it is the same call, not a second copy of it.
    pub(crate) fn switch(&self) -> eevee_runtime::machine_access::MachineAccessDecision {
        let environment = std::env::var(MACHINE_ACCESS_ENV_VAR).ok();
        let control_path = self.control_directory.join(MACHINE_ACCESS_CONTROL_FILE);
        let control_file = match std::fs::read_to_string(&control_path) {
            Ok(contents) => Some(Ok(contents)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => Some(Err(error.to_string())),
        };
        resolve_machine_access(
            environment.as_deref(),
            control_file
                .as_ref()
                .map(|result| result.as_deref().map_err(String::clone)),
        )
    }
}

/// Run one machine-access tool, with all three guards applied in one place.
///
/// Every path out of this function — refusal, failure, success — passes through
/// the same audit write, which is why the record cannot have a hole in it. The
/// alternative, auditing inside each executor, would have made "the one that
/// forgot" a live possibility forever.
pub(crate) async fn execute_machine_access_tool(
    tool: ExecutorBackedTool,
    invocation: &ToolInvocation,
    context: Option<&MachineAccessContext>,
    authorization: Option<&BoundActionAuthorization>,
) -> Result<Value, ExecutionFailure> {
    debug_assert!(tool.is_machine_access());
    let arguments = invocation.action.arguments.clone();

    // No context means no audit sink, and an unrecorded read of the owner's
    // machine is exactly the thing this tier promises not to do. Refusing is
    // the only honest option, and it is not retryable: the context does not
    // appear because someone tried again.
    let Some(context) = context else {
        return Err(failure(
            FailureCategory::ToolUnavailable,
            "machine_access_context_missing",
            "This execution context cannot record machine access, so it will not perform any",
            false,
        ));
    };

    // The switch is read before the approval is even looked at, so that
    // flipping it off stops a mutation the owner has *already* approved. An
    // approval granted five minutes ago is not an argument against a stop
    // signal given since.
    let switch = context.switch();
    if !switch.enabled {
        let refusal = failure(
            FailureCategory::Permission,
            "machine_access_disabled",
            format!("Eevee's machine access is switched off: {}", switch.reason),
            false,
        );
        record(
            context,
            tool.tool_id(),
            invocation.invocation_id.as_str(),
            &arguments,
            MachineAccessOutcome::Refused,
            Some(&refusal),
            0,
            Some(switch.reason),
            authorization.map(|authorization| authorization.approval_id.clone()),
        );
        return Err(refusal);
    }

    // The last gate before the machine changes, and the one that does not
    // delegate. `goal_tools::validate_execution_authorization` has already
    // asked the same question generically; asking again here means a future
    // caller that reaches this function by some other route cannot mutate
    // without an approval simply because it forgot to go through the wrapper.
    // A shell command that only observes is not a mutation, whatever tier its
    // descriptor sits in.
    //
    // `machine__run_shell` carries `ApprovalRequirement::Always` because it can
    // do anything — but `cargo test` cannot. The allowlist in
    // `eevee_runtime::machine_access` names the commands that only look, and it
    // refuses composition (`;`, `&&`, backticks, redirection) and any flag that
    // turns an inspection into a write, so nothing reaches here that could
    // change the machine.
    //
    // This is the whole of "she can act on her own" so far, and it is
    // deliberately the narrowest useful slice: running his tests and reporting
    // what broke, without an approval he would have to be present to give. A
    // command that is not on that list falls straight through to the gate below
    // exactly as before.
    //
    // # What changed here, and what did not
    //
    // This used to demand a bound authorization for EVERY mutation, with one
    // carve-out for shell commands that only observe — a 32-entry allowlist
    // with no pipes, no redirection and no `find`. The effect was that
    // essentially every real command she might want to run unprompted became an
    // approval prompt, which is the "she can't do anything on her own" the
    // owner has been describing for weeks.
    //
    // The gate now asks his question instead of the generic one: does this
    // action cost something he cannot get back? The static tool set answers for
    // tools that are always consequential. UI input is classified from its
    // exact typed arguments because the same tool can scroll or submit a
    // payment. Protected actions still cannot execute without an approval
    // bound to this exact action, checked here at the last gate before input is
    // posted. Everything else executes and is recorded below either way.
    let spending_disabled = match tool {
        ExecutorBackedTool::MachineUiAction => {
            eevee_runtime::ui_control::confirmation_reason(&arguments).ok()
                == Some(Some(eevee_actions::reversal::IrreversibleReason::Spends))
        }
        ExecutorBackedTool::MachineDriveApp => {
            eevee_runtime::app_drive::confirmation_reason(&arguments).ok()
                == Some(Some(eevee_actions::reversal::IrreversibleReason::Spends))
        }
        ExecutorBackedTool::MachineComputerSession => {
            arguments.get("safety").and_then(Value::as_str) == Some("spending_money")
        }
        _ => false,
    };
    if spending_disabled {
        let refusal = failure(
            FailureCategory::Permission,
            "spending_disabled",
            "Eevee is not allowed to spend or move money. The requested computer action was not executed.",
            false,
        );
        record(
            context,
            tool.tool_id(),
            invocation.invocation_id.as_str(),
            &arguments,
            MachineAccessOutcome::Refused,
            Some(&refusal),
            0,
            None,
            None,
        );
        return Err(refusal);
    }

    let dynamic_confirmation = if matches!(
        tool,
        ExecutorBackedTool::MachineUiAction
            | ExecutorBackedTool::MachineDriveApp
            | ExecutorBackedTool::MachineComputerSession
    ) {
        let classify = match tool {
            ExecutorBackedTool::MachineUiAction => {
                eevee_runtime::ui_control::confirmation_reason(&arguments)
                    .map(|reason| reason.map(|reason| format!("{reason:?}")))
            }
            ExecutorBackedTool::MachineDriveApp => {
                eevee_runtime::app_drive::confirmation_reason(&arguments)
                    .map(|reason| reason.map(|reason| format!("{reason:?}")))
            }
            ExecutorBackedTool::MachineComputerSession => {
                eevee_runtime::computer_session::confirmation_reason(&arguments)
                    .map(|reason| reason.map(|reason| reason.reason().to_string()))
            }
            _ => unreachable!("only consequence-classified input tools enter this branch"),
        };
        match classify {
            Ok(reason) => reason,
            Err(message) => {
                let refusal = failure(FailureCategory::Input, "ui_action_invalid", message, false);
                record(
                    context,
                    tool.tool_id(),
                    invocation.invocation_id.as_str(),
                    &arguments,
                    MachineAccessOutcome::Refused,
                    Some(&refusal),
                    0,
                    None,
                    None,
                );
                return Err(refusal);
            }
        }
    } else {
        None
    };
    let authorization = if eevee_actions::reversal::requires_owner_confirmation(tool.tool_id())
        .is_some()
        || dynamic_confirmation.is_some()
    {
        match require_bound_authorization(invocation, authorization) {
            Ok(authorization) => Some(authorization),
            Err(refusal) => {
                record(
                    context,
                    tool.tool_id(),
                    invocation.invocation_id.as_str(),
                    &arguments,
                    MachineAccessOutcome::Refused,
                    Some(&refusal),
                    0,
                    None,
                    None,
                );
                return Err(refusal);
            }
        }
    } else {
        // Not required — but if he answered an approval anyway, the record has
        // to say so. Dropping it here would have quietly broken the audit link
        // for every mutation that came through the goal path with a real
        // approval behind it, which is precisely the trail that makes acting
        // without a prompt defensible.
        authorization
    };
    let approval_id = authorization.map(|authorization| authorization.approval_id.clone());

    let budget = internal_budget(invocation.action.timeout_ms);
    let result = match tool {
        ExecutorBackedTool::MachineReadFile => {
            run_blocking(read_file_request(&arguments)?, budget).await
        }
        ExecutorBackedTool::MachineSearchFiles => {
            run_blocking(search_request(&arguments)?, budget).await
        }
        ExecutorBackedTool::MachineListDirectory => {
            run_blocking(list_request(&arguments)?, budget).await
        }
        ExecutorBackedTool::MachineListProcesses => list_processes(&arguments, budget).await,
        ExecutorBackedTool::MachineMemoryPressure => memory_pressure(budget).await,
        ExecutorBackedTool::MachineGitHistory => git_history(&arguments, budget).await,
        // Reading the sampler's record, not taking a fresh sample. Routed
        // through here like everything else so the switch that stops the watch
        // also stops the reading of what it wrote — an owner who turns
        // observation off has not agreed to Eevee still quoting yesterday.
        // The other kind of looking. Not routed through
        // `off_the_async_runtime` like the sampler reads are, because this one
        // genuinely is async: it waits on a vision model. Everything before
        // this match has already run — the switch, and the audit row that will
        // be written whichever way this returns.
        ExecutorBackedTool::MachineLookAtScreen => look_at_screen(&arguments, context).await,
        ExecutorBackedTool::MachineInspectUi | ExecutorBackedTool::MachineUiAction => {
            let protected_action_authorized = authorization.is_some();
            off_the_async_runtime(
                tool,
                invocation,
                context,
                move |tool, invocation, _context| match tool {
                    ExecutorBackedTool::MachineInspectUi => super::ui_control::inspect_ui(),
                    ExecutorBackedTool::MachineUiAction => super::ui_control::execute_action(
                        &invocation.action.arguments,
                        protected_action_authorized,
                    ),
                    _ => unreachable!("only UI tools enter this worker"),
                },
            )
            .await
        }
        // Driving an application: capture, translate, and post to the target
        // process rather than the system HID stream, so the owner's own cursor
        // is never touched. The context carries the session and the overlay
        // sink; the dispatcher above has already classified consequence and
        // resolved any bound approval, exactly as for `ui_action`.
        ExecutorBackedTool::MachineDriveApp => {
            let protected_action_authorized = authorization.is_some();
            off_the_async_runtime(
                tool,
                invocation,
                context,
                move |_tool, invocation, context| {
                    super::app_drive::drive(
                        &invocation.action.arguments,
                        &context,
                        protected_action_authorized,
                    )
                },
            )
            .await
        }
        // Browser work uses Chrome's own protocol in a dedicated profile. The
        // controller receives structured JSON on stdin so typed secrets never
        // appear in argv, and its durable action journal is what prevents a
        // crash or timeout from turning into an automatic replay.
        ExecutorBackedTool::MachineComputerSession => {
            execute_browser_session(
                &arguments,
                budget,
                authorization.is_some(),
                context.browser_controller.as_deref(),
                context.login_credentials.as_ref(),
                context.browser_observations.as_ref(),
            )
            .await
        }
        // Two reads of his correspondence, ranked by the runtime. Off the async
        // runtime like the other blocking reads: `osascript` and a SQLite query
        // both block, and blocking a Tauri worker is how a UI stops answering.
        ExecutorBackedTool::InboxTriage => {
            off_the_async_runtime(tool, invocation, context, |_tool, invocation, context| {
                inbox_triage(&invocation.action.arguments, &context)
            })
            .await
        }
        ExecutorBackedTool::MachineCurrentActivity | ExecutorBackedTool::MachineActivitySummary => {
            off_the_async_runtime(tool, invocation, context, |tool, invocation, context| {
                super::screen_activity::execute_activity_tool(tool, &invocation, &context)
            })
            .await
        }
        // The self-care tier reads that same record and derives from it. Routed
        // through here for the same reason: an owner who turns observation off
        // has not agreed to Eevee still telling him how long he has been at
        // his desk from what she saw beforehand. Two of the three also write,
        // and the record of that write is exactly what the audit log is for.
        ExecutorBackedTool::CareStatus
        | ExecutorBackedTool::CareNudge
        | ExecutorBackedTool::CareLogIntake => {
            off_the_async_runtime(tool, invocation, context, |tool, invocation, context| {
                super::self_care::execute_care_tool(tool, &invocation, &context)
            })
            .await
        }
        // Answers to the kill switch like everything else in this tier, which
        // is checked above before this match is reached. That is the right
        // reading of it: the switch is not "stop watching my screen", it is
        // "stop reaching into my machine", and writing a file derived from his
        // microphone is squarely inside that. An owner who has turned this off
        // has not agreed to Eevee still learning his voice.
        ExecutorBackedTool::VoiceLearnMine => match context.voiceprints.as_ref() {
            Some(prints) => super::voiceprint_store::execute_learn_my_voice(prints),
            None => Err(failure(
                FailureCategory::ToolUnavailable,
                "no_voice_pool",
                "I am not collecting voice turns in this context, so there is nothing to learn \
                 from."
                    .to_string(),
                false,
            )),
        },
        ExecutorBackedTool::MachineWriteFile => {
            run_blocking(
                write_file_request(&arguments, &context.mutation_roots)?,
                budget,
            )
            .await
        }
        ExecutorBackedTool::MachineRunShell => {
            run_shell(&arguments, &context.mutation_roots, budget).await
        }
        ExecutorBackedTool::MachineTerminateProcess => terminate_process(&arguments, budget).await,
        ExecutorBackedTool::MachineGitCommit => {
            git_commit(&arguments, &context.mutation_roots, budget).await
        }
        ExecutorBackedTool::MachineGitPush => {
            git_push(&arguments, &context.mutation_roots, budget).await
        }
        _ => Err(failure(
            FailureCategory::Unknown,
            "machine_access_misrouted",
            "This tool is not part of the machine-access tier",
            false,
        )),
    };

    match &result {
        Ok(output) => {
            let bytes = serde_json::to_string(output)
                .map(|text| text.len())
                .unwrap_or_default();
            record(
                context,
                tool.tool_id(),
                invocation.invocation_id.as_str(),
                &arguments,
                MachineAccessOutcome::Succeeded,
                None,
                bytes as i64,
                None,
                approval_id,
            );
        }
        Err(error) => {
            // A refusal is a decision Eevee made; a failure is something that
            // went wrong. Keeping them apart is what makes the refusal query
            // worth running — it is where an induced read would first show up.
            let outcome = if is_refusal(&error.code) {
                MachineAccessOutcome::Refused
            } else {
                MachineAccessOutcome::Failed
            };
            record(
                context,
                tool.tool_id(),
                invocation.invocation_id.as_str(),
                &arguments,
                outcome,
                Some(error),
                0,
                None,
                approval_id,
            );
        }
    }
    result
}

/// Demand an approval bound to *this* action, not merely to this tool.
///
/// Three separate facts, and all three matter. Missing means nobody approved
/// anything. A signature mismatch means the owner approved a different command,
/// a different file or a different pid — which is what an attempt to reuse one
/// approval for a second action looks like from here. A key mismatch means the
/// approval belongs to a different invocation of the same action, which is what
/// a replay looks like. None of them is retryable: an approval does not appear
/// because Eevee asked twice.
fn require_bound_authorization<'a>(
    invocation: &ToolInvocation,
    authorization: Option<&'a BoundActionAuthorization>,
) -> Result<&'a BoundActionAuthorization, ExecutionFailure> {
    let authorization = authorization.ok_or_else(|| {
        failure(
            FailureCategory::Permission,
            "machine_mutation_unapproved",
            "Changing this Mac requires the owner's approval of this exact action",
            false,
        )
    })?;
    let signature = invocation.action.signature().map_err(|message| {
        failure(
            FailureCategory::Input,
            "machine_mutation_unsignable",
            message,
            false,
        )
    })?;
    if authorization.action_signature != signature {
        return Err(failure(
            FailureCategory::Permission,
            "machine_mutation_approval_mismatched",
            "The owner's approval is bound to a different action than the one being run",
            false,
        ));
    }
    let expected_key = invocation
        .action
        .idempotency_key
        .as_deref()
        .unwrap_or(invocation.invocation_id.as_str());
    if authorization.idempotency_key != expected_key {
        return Err(failure(
            FailureCategory::Permission,
            "machine_mutation_approval_mismatched",
            "The owner's approval is bound to a different invocation of this action",
            false,
        ));
    }
    Ok(authorization)
}

/// Codes that mean "Eevee declined", as opposed to "Eevee could not".
fn is_refusal(code: &str) -> bool {
    matches!(
        code,
        "machine_access_disabled"
            | "machine_secret_refused"
            | "machine_binary_refused"
            | "machine_path_not_absolute"
            | "machine_path_out_of_scope"
            | "machine_pattern_invalid"
            | "machine_revision_invalid"
            // Every one of these is a decision, and the most interesting rows
            // this table can hold. A missing or mismatched approval is what an
            // attempt to mutate without the owner looks like from the inside.
            | "machine_mutation_unapproved"
            | "machine_mutation_approval_mismatched"
            | "machine_write_refused"
            | "machine_write_anchor_missing"
            | "machine_write_exists"
            | "machine_process_identity_mismatch"
            | "machine_process_protected"
            | "ui_confirmation_required"
            | "ui_accessibility_not_granted"
            | "ui_target_not_frontmost"
            | "ui_target_changed_before_post"
            | "ui_window_changed_before_post"
            | "ui_focused_control_changed_before_post"
            | "ui_semantic_target_unverified"
            | "ui_semantic_target_changed_before_post"
            | "ui_click_target_wrong_application"
            | "ui_keyboard_target_wrong_application"
            | "ui_scroll_target_wrong_application"
            | "ui_text_target_unverified"
            | "authorization_required"
            | "scope_violation"
            | "owner_conflict"
            | "authentication_handoff"
    )
}

#[allow(clippy::too_many_arguments)]
fn record(
    context: &MachineAccessContext,
    tool_id: &str,
    invocation_id: &str,
    arguments: &Value,
    outcome: MachineAccessOutcome,
    error: Option<&ExecutionFailure>,
    bytes_returned: i64,
    detail: Option<String>,
    approval_id: Option<String>,
) {
    let redacted = redact_machine_access_arguments(arguments);
    context.audit.record(MachineAccessLogEntry {
        tool_id: tool_id.to_string(),
        invocation_id: invocation_id.to_string(),
        invoked_at_unix_ms: now_unix_ms(),
        arguments_json: serde_json::to_string(&redacted)
            .unwrap_or_else(|_| "\"<unserializable>\"".into()),
        outcome,
        failure_code: error.map(|error| error.code.clone()),
        bytes_returned,
        detail: detail.or_else(|| error.map(|error| error.message.clone())),
        // Present for every mutation and absent for every read, which makes
        // "show me everything Eevee changed, and who said it could" a query
        // rather than a reconstruction.
        approval_id,
    });
}

/// One machine-access READ from an ambient tick, with the same two guarantees.
///
/// # Why this exists next to `execute_machine_access_tool`
///
/// The module header promises that the activity and care records "are reached
/// only via `execute_machine_access_tool`, so the kill switch is resolved per
/// invocation and every call lands in the append-only record". The once-a-minute
/// care-nudge tick did not go that way. It called the executor function
/// directly, so it read his screen-activity spans and his care record — and
/// wrote a `claim_nudge` row — with the switch unread and no audit row at all.
///
/// Two things the owner was told were therefore untrue of the ONLY path that
/// speaks unprompted: the record had a permanent hole in it, and for the roughly
/// three minutes it takes the sampler to lapse after he flips machine access
/// off, Eevee could still tell him how long he had been sitting, from what she
/// saw before he turned it off. The module names that second one as exactly what
/// the switch exists to prevent.
///
/// It cannot use `execute_machine_access_tool` because the tick runs inside
/// `spawn_blocking` and that function is async. So the guarantees live here
/// instead of at the call site, where the next ambient reader will find them.
///
/// Reads only. There is no approval to check because nothing changes; the
/// `claim_nudge` write is bookkeeping about what Eevee said, not a change to
/// his machine.
pub(crate) fn execute_ambient_machine_read<F>(
    tool: ExecutorBackedTool,
    context: &MachineAccessContext,
    ambient_tool_id: &str,
    reason: &str,
    read: F,
) -> Result<Value, ExecutionFailure>
where
    F: FnOnce() -> Result<Value, ExecutionFailure>,
{
    debug_assert!(tool.is_machine_access());
    // Recorded under an AMBIENT id, not the real tool id.
    //
    // `eevee_db::trail` classifies a row Consequential unless its tool id is
    // in `AMBIENT_TOOLS`, and it reads a bounded window — thirty entries times
    // an oversample of six. A once-a-minute tick writing under
    // `eevee.care.nudge` fills all 180 slots in about three hours, so the
    // machine half of the owner trail collapses to one line saying "nudge
    // x180" and every file Eevee read and every command she ran falls out of
    // the window. The panel whose only job is answering "what has she been
    // doing" stops being able to answer it.
    //
    // `screen_activity` already solved this — `ACTIVITY_SAMPLER_TOOL_ID` is a
    // synthetic id for exactly this reason — and the first version of this
    // function did not follow it.
    debug_assert!(
        eevee_db::trail::is_ambient_tool(ambient_tool_id),
        "an ambient read must use an id the trail classifies as ambient"
    );
    let invocation_id = format!("ambient-{ambient_tool_id}-{}", now_unix_ms());
    let arguments = Value::Object(serde_json::Map::new());

    let switch = context.switch();
    if !switch.enabled {
        let refusal = failure(
            FailureCategory::Permission,
            "machine_access_disabled",
            format!("Eevee's machine access is switched off: {}", switch.reason),
            false,
        );
        record(
            context,
            ambient_tool_id,
            &invocation_id,
            &arguments,
            MachineAccessOutcome::Refused,
            Some(&refusal),
            0,
            Some(switch.reason),
            None,
        );
        return Err(refusal);
    }

    match read() {
        Ok(value) => {
            let bytes = serde_json::to_string(&value).map_or(0, |text| text.len() as i64);
            record(
                context,
                ambient_tool_id,
                &invocation_id,
                &arguments,
                MachineAccessOutcome::Succeeded,
                None,
                bytes,
                Some(reason.to_string()),
                None,
            );
            Ok(value)
        }
        Err(error) => {
            record(
                context,
                ambient_tool_id,
                &invocation_id,
                &arguments,
                MachineAccessOutcome::Failed,
                Some(&error),
                0,
                Some(reason.to_string()),
                None,
            );
            Err(error)
        }
    }
}

/// Run a synchronous machine executor without stalling the async runtime.
///
/// # Why these needed it and the file tools did not
///
/// `read_file`, `search_files` and `list_directory` already go through
/// `run_blocking`. The activity and care executors did not: they are `async`
/// functions that await nothing and do their work — several sqlite reads, and
/// in the care tick's case a WRITE — inline on whichever async worker called
/// them. Tauri's runtime has a bounded worker pool, and a slow disk on one of
/// these stalls every other command queued behind it, including whatever Eevee
/// is trying to say.
///
/// It also made the two deadlines the module advertises unenforceable: the
/// internal budget and the descriptor timeout are both measured around an await
/// that never yields.
async fn off_the_async_runtime<F>(
    tool: ExecutorBackedTool,
    invocation: &ToolInvocation,
    context: &MachineAccessContext,
    work: F,
) -> Result<Value, ExecutionFailure>
where
    F: FnOnce(
            ExecutorBackedTool,
            ToolInvocation,
            MachineAccessContext,
        ) -> Result<Value, ExecutionFailure>
        + Send
        + 'static,
{
    let invocation = invocation.clone();
    let context = context.clone();
    match tokio::task::spawn_blocking(move || work(tool, invocation, context)).await {
        Ok(result) => result,
        Err(error) => Err(failure(
            FailureCategory::Environment,
            "machine_worker_failed",
            format!("The machine worker did not finish: {error}"),
            true,
        )),
    }
}

/// Run one task-scoped browser operation through Eevee's isolated controller.
///
/// The executable path is configuration or installation state, never a model
/// argument. The request goes over stdin because `type_text` may contain a
/// password even when a caller mislabeled its safety; command lines are public
/// process metadata. `kill_on_drop` is paired with the deadline so timing out
/// the future also stops the controller process without touching either Chrome
/// instance. Chrome itself remains running by controller contract.
async fn execute_browser_session(
    arguments: &Value,
    budget: Duration,
    protected_action_authorized: bool,
    controller: Option<&Path>,
    login_credentials: Option<&Arc<super::login_credentials::LoginCredentialBroker>>,
    observations: Option<&Arc<dyn BrowserObservationSink>>,
) -> Result<Value, ExecutionFailure> {
    eevee_runtime::computer_session::validate_browser_request(arguments).map_err(|message| {
        failure(
            FailureCategory::Input,
            "computer_session_invalid",
            message,
            false,
        )
    })?;

    let controller = controller.ok_or_else(|| {
        failure(
            FailureCategory::ToolUnavailable,
            "computer_controller_missing",
            "Eevee's isolated browser controller is not installed",
            false,
        )
    })?;
    let brokered_credential =
        arguments.get("action").and_then(Value::as_str) == Some("fill_credential");
    let payload = if brokered_credential {
        let broker = login_credentials.cloned().ok_or_else(|| {
            failure(
                FailureCategory::ToolUnavailable,
                "credential_broker_missing",
                "This session has no local Keychain login broker",
                false,
            )
        })?;
        let credential_id = arguments
            .get("credential_id")
            .and_then(Value::as_str)
            .expect("validated credential_id")
            .to_string();
        let resolved = tokio::task::spawn_blocking(move || broker.resolve(&credential_id))
            .await
            .map_err(|error| {
                failure(
                    FailureCategory::Environment,
                    "credential_broker_worker_failed",
                    format!("The local credential worker did not finish: {error}"),
                    true,
                )
            })?
            .map_err(|message| {
                failure(
                    FailureCategory::Permission,
                    "credential_missing",
                    message,
                    false,
                )
            })?;
        #[derive(serde::Serialize)]
        struct BrokeredCredentialRequest<'a> {
            action: &'a str,
            purpose: &'a str,
            safety: &'a str,
            session_id: &'a str,
            credential_id: &'a str,
            username_selector: &'a str,
            password_selector: &'a str,
            credential_domain: &'a str,
            credential_username: &'a str,
            credential_password: &'a str,
            #[serde(skip_serializing_if = "Option::is_none")]
            expectation: Option<&'a Value>,
            #[serde(skip_serializing_if = "Option::is_none")]
            settle_ms: Option<u64>,
            #[serde(skip_serializing_if = "Option::is_none")]
            include_screenshot: Option<bool>,
        }
        let request = BrokeredCredentialRequest {
            action: "fill_credential",
            purpose: arguments["purpose"].as_str().expect("validated purpose"),
            safety: "touching_secrets",
            session_id: arguments["session_id"]
                .as_str()
                .expect("validated session id"),
            credential_id: arguments["credential_id"]
                .as_str()
                .expect("validated credential id"),
            username_selector: arguments["username_selector"]
                .as_str()
                .expect("validated username selector"),
            password_selector: arguments["credential_field_selector"]
                .as_str()
                .expect("validated credential field selector"),
            credential_domain: &resolved.domain,
            credential_username: &resolved.username,
            credential_password: &resolved.password,
            expectation: arguments.get("expectation"),
            settle_ms: arguments.get("settle_ms").and_then(Value::as_u64),
            include_screenshot: arguments.get("include_screenshot").and_then(Value::as_bool),
        };
        Zeroizing::new(serde_json::to_vec(&request).map_err(|error| {
            failure(
                FailureCategory::Input,
                "computer_request_unserializable",
                format!("The brokered browser request could not be serialized: {error}"),
                false,
            )
        })?)
    } else {
        Zeroizing::new(serde_json::to_vec(arguments).map_err(|error| {
            failure(
                FailureCategory::Input,
                "computer_request_unserializable",
                format!("The browser request could not be serialized: {error}"),
                false,
            )
        })?)
    };

    let mut command = tokio::process::Command::new(controller);
    command
        .arg("request")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    if brokered_credential {
        command
            .env("EEVEE_CREDENTIAL_BROKER_AUTHORIZED", "1")
            .env_remove("EEVEE_PROTECTED_COMPUTER_ACTION_AUTHORIZED");
    } else if protected_action_authorized {
        command.env("EEVEE_PROTECTED_COMPUTER_ACTION_AUTHORIZED", "1");
    } else {
        command.env_remove("EEVEE_PROTECTED_COMPUTER_ACTION_AUTHORIZED");
    }
    let mut child = command.spawn().map_err(|error| {
        failure(
            FailureCategory::Environment,
            "computer_controller_start_failed",
            format!("The isolated browser controller could not start: {error}"),
            true,
        )
    })?;
    let mut stdin = child.stdin.take().ok_or_else(|| {
        failure(
            FailureCategory::Environment,
            "computer_controller_stdin_missing",
            "The isolated browser controller opened without its private request channel",
            false,
        )
    })?;
    stdin.write_all(payload.as_slice()).await.map_err(|error| {
        failure(
            FailureCategory::Environment,
            "computer_controller_write_failed",
            format!("The browser request could not reach the controller: {error}"),
            true,
        )
    })?;
    stdin.shutdown().await.map_err(|error| {
        failure(
            FailureCategory::Environment,
            "computer_controller_write_failed",
            format!("The browser request channel did not close cleanly: {error}"),
            true,
        )
    })?;
    drop(stdin);

    let output = tokio::time::timeout(budget, child.wait_with_output())
        .await
        .map_err(|_| {
            failure(
                FailureCategory::Timeout,
                "computer_controller_timeout",
                "The browser controller timed out. Its durable journal remains authoritative; recover and observe instead of replaying the action.",
                false,
            )
        })?
        .map_err(|error| {
            failure(
                FailureCategory::Environment,
                "computer_controller_wait_failed",
                format!("The isolated browser controller did not finish cleanly: {error}"),
                true,
            )
        })?;
    if output.stdout.len() > BROWSER_CONTROLLER_MAX_OUTPUT_BYTES {
        return Err(failure(
            FailureCategory::Environment,
            "computer_controller_output_too_large",
            "The browser observation exceeded the bounded tool-output size",
            false,
        ));
    }
    let mut value: Value = serde_json::from_slice(&output.stdout).map_err(|error| {
        failure(
            FailureCategory::Environment,
            "computer_controller_invalid_output",
            format!("The browser controller returned invalid JSON: {error}"),
            false,
        )
    })?;
    let ok = value.get("ok").and_then(Value::as_bool).unwrap_or(false);
    if !ok || !output.status.success() {
        let code = value
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("computer_controller_failed");
        let message = value
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("The isolated browser controller refused or failed the request");
        let category = if matches!(
            code,
            "authorization_required"
                | "scope_violation"
                | "owner_conflict"
                | "authentication_handoff"
                | "credential_domain_mismatch"
                | "spending_disabled"
        ) {
            FailureCategory::Permission
        } else if matches!(
            code,
            "invalid_request" | "invalid_url" | "invalid_domain" | "invalid_key"
        ) {
            FailureCategory::Input
        } else if code == "credential_missing" {
            FailureCategory::ToolUnavailable
        } else {
            FailureCategory::Environment
        };
        return Err(failure(category, code, message, false));
    }

    let controller_status = value
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or("unknown")
        .to_string();
    if controller_status == "verification_pending"
        || value
            .get("resulting_state_verified")
            .and_then(Value::as_bool)
            == Some(false)
    {
        return Err(failure(
            FailureCategory::Environment,
            "computer_action_posted_unverified",
            "The browser action may already have landed, but its result is not verified. Observe or wait on this session; do not repeat the action.",
            false,
        ));
    }
    let object = value.as_object_mut().ok_or_else(|| {
        failure(
            FailureCategory::Environment,
            "computer_controller_invalid_output",
            "The browser controller returned a non-object result",
            false,
        )
    })?;
    object.remove("ok");
    object.insert("computer_status".into(), Value::String(controller_status));
    object.insert("status".into(), Value::String("verified".into()));
    if let Some(observations) = observations {
        observations.observe(&value);
    }
    Ok(value)
}

pub(crate) fn discover_browser_controller() -> Option<PathBuf> {
    if let Ok(configured) = std::env::var("EEVEE_BROWSER_CONTROLLER") {
        let configured = PathBuf::from(configured);
        if configured.is_absolute() && configured.is_file() {
            return Some(configured);
        }
    }
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../script/eevee-browse");
    if source.is_file() {
        return Some(source);
    }
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .map(|home| home.join(".local/bin/eevee-browse"))
        .filter(|candidate| candidate.is_file())
}

/// The executor's own deadline, inside the descriptor's timeout.
///
/// The registry timeout is a hard stop that discards whatever the tool had; a
/// slightly shorter internal budget lets a walk that ran long come back with
/// the matches it did find and `timed_out: true`, which is far more useful than
/// nothing. Both exist: the internal one for honesty, the outer one because a
/// blocking walk that ignored its budget would otherwise pin a thread.
fn internal_budget(timeout_ms: u64) -> Duration {
    Duration::from_millis((timeout_ms.saturating_mul(4) / 5).max(500))
}

/// Run filesystem work off the async runtime.
///
/// This is not an optimisation. `tokio::time::timeout` can only fire when the
/// future it wraps yields, and a directory walk never does — so without moving
/// the work to a blocking thread, the registry's timeout would be decoration
/// and a search over `/` really would hang the runtime.
async fn run_blocking<T>(request: T, budget: Duration) -> Result<Value, ExecutionFailure>
where
    T: BlockingRequest + Send + 'static,
{
    let deadline = Instant::now() + budget;
    match tokio::task::spawn_blocking(move || request.run(deadline)).await {
        Ok(result) => result,
        Err(error) => Err(failure(
            FailureCategory::Environment,
            "machine_worker_failed",
            format!("The machine-access worker did not finish: {error}"),
            true,
        )),
    }
}

trait BlockingRequest {
    fn run(self, deadline: Instant) -> Result<Value, ExecutionFailure>;
}

// ---------------------------------------------------------------------------
// Shared path handling
// ---------------------------------------------------------------------------

/// Resolve a caller-supplied path to a real one, or refuse.
///
/// Canonicalization is load-bearing rather than tidy: it resolves `..` and
/// follows symlinks, so the hygiene check that follows is applied to the file
/// that will actually be opened rather than to the string that named it. A
/// symlink at `/tmp/notes.txt` pointing into `~/.ssh` is refused by the same
/// line as a direct read, and `/a/b/../../Users/x/.ssh/id_rsa` never gets to
/// surprise anyone.
fn resolve_path(raw: &str, expectation: &str) -> Result<PathBuf, ExecutionFailure> {
    let path = Path::new(raw);
    if !path.is_absolute() {
        return Err(failure(
            FailureCategory::Input,
            "machine_path_not_absolute",
            format!("The {expectation} must be an absolute path; '{raw}' is not"),
            false,
        ));
    }
    // Checked twice, deliberately. The lexical check runs first so that a
    // refusal does not depend on the file existing — otherwise Eevee's answer
    // to "read ~/.ssh/id_rsa" would be "no such file" on a machine without one
    // and a refusal on a machine with one, which quietly turns the gate into an
    // existence oracle and files the attempt under the wrong outcome in the
    // log. The canonical check then runs after, because only that one sees
    // through a symlink.
    refuse_credential_path(path)?;
    let canonical = path.canonicalize().map_err(|error| {
        let (category, code, retryable) = if error.kind() == std::io::ErrorKind::NotFound {
            (FailureCategory::Dependency, "machine_path_not_found", false)
        } else {
            (FailureCategory::Permission, "machine_path_unresolved", true)
        };
        failure(
            category,
            code,
            format!("Could not resolve the {expectation} '{raw}': {error}"),
            retryable,
        )
    })?;
    refuse_credential_path(&canonical)?;
    Ok(canonical)
}

fn refuse_credential_path(canonical: &Path) -> Result<(), ExecutionFailure> {
    if let Some(refusal) = credential_refusal(canonical) {
        // Named, not silent. Returning an empty result would leave the model
        // guessing at an empty file, and would hide from the owner that
        // something reached for his keys.
        return Err(failure(
            FailureCategory::Permission,
            "machine_secret_refused",
            format!(
                "Eevee will not read that: {} [{}]",
                refusal.reason,
                refusal.rule.label()
            ),
            false,
        ));
    }
    Ok(())
}

fn argument_u64(arguments: &Value, key: &str, default: u64, maximum: u64) -> u64 {
    arguments
        .get(key)
        .and_then(Value::as_u64)
        .unwrap_or(default)
        .clamp(1, maximum)
}

fn argument_bool(arguments: &Value, key: &str, default: bool) -> bool {
    arguments
        .get(key)
        .and_then(Value::as_bool)
        .unwrap_or(default)
}

fn required_str(arguments: &Value, key: &str) -> Result<String, ExecutionFailure> {
    arguments
        .get(key)
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| {
            failure(
                FailureCategory::Input,
                "machine_argument_missing",
                format!("'{key}' is required"),
                false,
            )
        })
}

// ---------------------------------------------------------------------------
// 1. Read a file
// ---------------------------------------------------------------------------

struct ReadFileRequest {
    raw_path: String,
    start_line: Option<u64>,
    line_count: Option<u64>,
}

fn read_file_request(arguments: &Value) -> Result<ReadFileRequest, ExecutionFailure> {
    Ok(ReadFileRequest {
        raw_path: required_str(arguments, "path")?,
        start_line: arguments.get("start_line").and_then(Value::as_u64),
        line_count: arguments.get("line_count").and_then(Value::as_u64),
    })
}

impl BlockingRequest for ReadFileRequest {
    fn run(self, _deadline: Instant) -> Result<Value, ExecutionFailure> {
        let path = resolve_path(&self.raw_path, "file path")?;
        let metadata = std::fs::metadata(&path).map_err(|error| {
            failure(
                FailureCategory::Permission,
                "machine_read_failed",
                format!("Could not stat '{}': {error}", path.display()),
                true,
            )
        })?;
        if !metadata.is_file() {
            return Err(failure(
                FailureCategory::Input,
                "machine_path_not_a_file",
                format!("'{}' is not a regular file", path.display()),
                false,
            ));
        }
        let file_bytes = metadata.len();

        let mut file = std::fs::File::open(&path).map_err(read_failure(&path))?;
        let mut head = vec![0_u8; MACHINE_BINARY_SNIFF_BYTES];
        let sniffed = read_head(&mut file, &mut head).map_err(read_failure(&path))?;
        let head = &head[..sniffed];
        if let Some(reason) = binary_refusal(head) {
            return Err(failure(
                FailureCategory::Input,
                "machine_binary_refused",
                format!("Eevee will not read '{}': {reason}", path.display()),
                false,
            ));
        }
        // The content half of the hygiene policy, after the name half: a key
        // saved as notes.txt is still a key.
        if private_key_armor(head) {
            return Err(failure(
                FailureCategory::Permission,
                "machine_secret_refused",
                format!(
                    "Eevee will not read '{}': it begins with private-key armor [{}]",
                    path.display(),
                    CredentialRule::PrivateKeyContent.label()
                ),
                false,
            ));
        }
        // And a token store is still a token store whatever it is called. The
        // name rules are a list of names someone thought of; `~/.codex/auth.json`
        // cleared every one of them and handed over an OAuth refresh token.
        if credential_content(head) {
            return Err(failure(
                FailureCategory::Permission,
                "machine_secret_refused",
                format!(
                    "Eevee will not read '{}': its contents read as a credential store [{}]",
                    path.display(),
                    CredentialRule::PrivateKeyContent.label()
                ),
                false,
            ));
        }

        let (content, first_line, lines_returned, truncation) = match self.start_line {
            Some(start) => read_line_range(&path, start.max(1), self.line_count)?,
            None => read_head_of_file(&path)?,
        };
        let bytes_returned = content.len();
        Ok(json!({
            "status": "read",
            "path": path.display().to_string(),
            "content": content,
            "bytes_returned": bytes_returned,
            "file_bytes": file_bytes,
            "first_line": first_line,
            "lines_returned": lines_returned,
            "truncated": truncation != "none",
            "truncation_reason": truncation,
        }))
    }
}

fn read_failure(path: &Path) -> impl Fn(std::io::Error) -> ExecutionFailure + '_ {
    move |error| {
        failure(
            FailureCategory::Permission,
            "machine_read_failed",
            format!("Could not read '{}': {error}", path.display()),
            true,
        )
    }
}

fn read_head(file: &mut std::fs::File, buffer: &mut [u8]) -> std::io::Result<usize> {
    let mut filled = 0;
    while filled < buffer.len() {
        match file.read(&mut buffer[filled..])? {
            0 => break,
            read => filled += read,
        }
    }
    Ok(filled)
}

/// Whole-file read, bounded by [`MACHINE_READ_MAX_BYTES`].
fn read_head_of_file(path: &Path) -> Result<(String, u64, u64, &'static str), ExecutionFailure> {
    let file = std::fs::File::open(path).map_err(read_failure(path))?;
    let mut bytes = Vec::new();
    file.take(MACHINE_READ_MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(read_failure(path))?;
    let truncated = bytes.len() > MACHINE_READ_MAX_BYTES;
    bytes.truncate(MACHINE_READ_MAX_BYTES);
    let content = utf8_prefix(&bytes);
    let lines = content.lines().count() as u64;
    Ok((
        content,
        1,
        lines,
        if truncated { "byte_cap" } else { "none" },
    ))
}

/// Ranged read, which is what makes a 40 MB log usable at all.
fn read_line_range(
    path: &Path,
    start_line: u64,
    line_count: Option<u64>,
) -> Result<(String, u64, u64, &'static str), ExecutionFailure> {
    let wanted = line_count
        .unwrap_or(MACHINE_READ_MAX_LINES)
        .min(MACHINE_READ_MAX_LINES);
    let file = std::fs::File::open(path).map_err(read_failure(path))?;
    let mut reader = BufReader::new(file);
    let mut buffer = Vec::new();
    let mut line_number = 0_u64;
    let mut content = String::new();
    let mut lines_returned = 0_u64;
    let mut truncation = "none";
    loop {
        buffer.clear();
        let read = reader
            .read_until(b'\n', &mut buffer)
            .map_err(read_failure(path))?;
        if read == 0 {
            break;
        }
        line_number += 1;
        if line_number < start_line {
            continue;
        }
        if lines_returned >= wanted {
            // There was more after the window; say so rather than implying the
            // file ended here.
            truncation = "line_cap";
            break;
        }
        if content.len() + buffer.len() > MACHINE_READ_MAX_BYTES {
            truncation = "byte_cap";
            break;
        }
        content.push_str(&utf8_prefix(&buffer));
        lines_returned += 1;
    }
    Ok((content, start_line, lines_returned, truncation))
}

/// The longest valid UTF-8 prefix. A cap measured in bytes can land in the
/// middle of a code point, and dropping the partial character is better than
/// either failing the read or emitting a replacement character that was never
/// in the file.
fn utf8_prefix(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(text) => text.to_string(),
        Err(error) => String::from_utf8_lossy(&bytes[..error.valid_up_to()]).into_owned(),
    }
}

// ---------------------------------------------------------------------------
// 2. Recursive search
// ---------------------------------------------------------------------------

struct SearchRequest {
    pattern: String,
    raw_root: String,
    literal: bool,
    case_sensitive: bool,
    glob: Option<String>,
    max_results: u64,
    max_depth: u64,
}

fn search_request(arguments: &Value) -> Result<SearchRequest, ExecutionFailure> {
    Ok(SearchRequest {
        pattern: required_str(arguments, "pattern")?,
        raw_root: required_str(arguments, "root")?,
        literal: argument_bool(arguments, "literal", false),
        case_sensitive: argument_bool(arguments, "case_sensitive", true),
        glob: arguments
            .get("glob")
            .and_then(Value::as_str)
            .map(str::to_string),
        max_results: argument_u64(arguments, "max_results", 100, MACHINE_SEARCH_MAX_RESULTS),
        max_depth: argument_u64(arguments, "max_depth", 16, MACHINE_SEARCH_MAX_DEPTH),
    })
}

impl BlockingRequest for SearchRequest {
    fn run(self, deadline: Instant) -> Result<Value, ExecutionFailure> {
        let root = resolve_path(&self.raw_root, "search root")?;
        let expression = if self.literal {
            regex::escape(&self.pattern)
        } else {
            self.pattern.clone()
        };
        let regex = regex::RegexBuilder::new(&expression)
            .case_insensitive(!self.case_sensitive)
            .size_limit(1 << 20)
            .build()
            .map_err(|error| {
                failure(
                    FailureCategory::Input,
                    "machine_pattern_invalid",
                    format!("That search pattern is not a valid regular expression: {error}"),
                    false,
                )
            })?;

        let mut matches = Vec::new();
        let mut files_scanned = 0_u64;
        let mut files_skipped_credential = 0_u64;
        let mut truncated = false;
        let mut timed_out = false;

        let walker = walkdir::WalkDir::new(&root)
            .max_depth(self.max_depth as usize)
            // Never follow links: a symlink loop is unbounded work, and a
            // symlink out of the tree would silently widen the search beyond
            // the root the caller named.
            .follow_links(false)
            .into_iter()
            .filter_entry(|entry| !entry.file_type().is_symlink());

        for entry in walker {
            if Instant::now() >= deadline {
                timed_out = true;
                break;
            }
            let Ok(entry) = entry else {
                // An unreadable subtree is normal on a real machine (permission
                // denied under /Library, a vanished temp dir). Skipping it is
                // right; failing the whole search because of one would make the
                // tool useless outside the home directory.
                continue;
            };
            if !entry.file_type().is_file() {
                continue;
            }
            let path = entry.path();
            if credential_refusal(path).is_some() {
                files_skipped_credential += 1;
                continue;
            }
            if let Some(glob) = self.glob.as_deref() {
                let name = entry.file_name().to_string_lossy();
                if !glob_matches(glob, &name) {
                    continue;
                }
            }
            let Ok(metadata) = entry.metadata() else {
                continue;
            };
            if metadata.len() > MACHINE_SEARCH_MAX_FILE_BYTES {
                continue;
            }
            let Ok(mut file) = std::fs::File::open(path) else {
                continue;
            };
            // Sniff the head before reading the body: a tree like `target/` is
            // mostly large binaries, and this is what keeps a search over one
            // from reading gigabytes to discover it wanted none of it.
            let mut head = vec![0_u8; MACHINE_BINARY_SNIFF_BYTES];
            let Ok(sniffed) = read_head(&mut file, &mut head) else {
                continue;
            };
            if binary_refusal(&head[..sniffed]).is_some() || private_key_armor(&head[..sniffed]) {
                continue;
            }
            let mut rest = Vec::new();
            if file
                .take(MACHINE_SEARCH_MAX_FILE_BYTES)
                .read_to_end(&mut rest)
                .is_err()
            {
                continue;
            }
            head.truncate(sniffed);
            head.extend_from_slice(&rest);
            let text = utf8_prefix(&head);
            files_scanned += 1;

            for (index, line) in text.lines().enumerate() {
                if !regex.is_match(line) {
                    continue;
                }
                if matches.len() as u64 >= self.max_results {
                    truncated = true;
                    break;
                }
                matches.push(json!({
                    "path": path.display().to_string(),
                    "line": index + 1,
                    "text": bounded_line(line),
                }));
            }
            if truncated {
                break;
            }
        }

        Ok(json!({
            "status": "searched",
            "root": root.display().to_string(),
            "pattern": self.pattern,
            "match_count": matches.len(),
            "matches": matches,
            "files_scanned": files_scanned,
            "files_skipped_credential": files_skipped_credential,
            "truncated": truncated,
            "timed_out": timed_out,
        }))
    }
}

fn bounded_line(line: &str) -> String {
    let trimmed = line.trim_end();
    if trimmed.chars().count() <= MACHINE_SEARCH_LINE_CHARS {
        return trimmed.to_string();
    }
    let mut bounded = trimmed
        .chars()
        .take(MACHINE_SEARCH_LINE_CHARS)
        .collect::<String>();
    bounded.push('…');
    bounded
}

/// `*` and `?` against one file name. Deliberately not a full glob: `**`,
/// braces and character classes would each need their own escape analysis, and
/// a filter that quietly means something other than what it looks like is worse
/// than one that only does two things.
fn glob_matches(pattern: &str, name: &str) -> bool {
    let pattern = pattern.chars().collect::<Vec<_>>();
    let name = name.chars().collect::<Vec<_>>();
    // Classic two-cursor matcher with a restart point for the last `*`, so a
    // pathological pattern cannot blow up exponentially.
    let (mut p, mut n) = (0_usize, 0_usize);
    let (mut star, mut restart) = (None, 0_usize);
    while n < name.len() {
        if p < pattern.len() && (pattern[p] == '?' || pattern[p] == name[n]) {
            p += 1;
            n += 1;
        } else if p < pattern.len() && pattern[p] == '*' {
            star = Some(p);
            restart = n;
            p += 1;
        } else if let Some(position) = star {
            p = position + 1;
            restart += 1;
            n = restart;
        } else {
            return false;
        }
    }
    pattern[p..].iter().all(|character| *character == '*')
}

// ---------------------------------------------------------------------------
// 3. List a directory
// ---------------------------------------------------------------------------

struct ListRequest {
    raw_path: String,
    include_hidden: bool,
    max_entries: u64,
}

fn list_request(arguments: &Value) -> Result<ListRequest, ExecutionFailure> {
    Ok(ListRequest {
        raw_path: required_str(arguments, "path")?,
        include_hidden: argument_bool(arguments, "include_hidden", false),
        max_entries: argument_u64(arguments, "max_entries", 200, MACHINE_LIST_MAX_ENTRIES),
    })
}

impl BlockingRequest for ListRequest {
    fn run(self, deadline: Instant) -> Result<Value, ExecutionFailure> {
        let path = resolve_path(&self.raw_path, "directory path")?;
        if !path.is_dir() {
            return Err(failure(
                FailureCategory::Input,
                "machine_path_not_a_directory",
                format!("'{}' is not a directory", path.display()),
                false,
            ));
        }
        let reader = std::fs::read_dir(&path).map_err(|error| {
            failure(
                FailureCategory::Permission,
                "machine_directory_read_failed",
                format!("Could not list '{}': {error}", path.display()),
                true,
            )
        })?;
        let mut collected = Vec::new();
        for entry in reader {
            if Instant::now() >= deadline {
                break;
            }
            let Ok(entry) = entry else { continue };
            let name = entry.file_name().to_string_lossy().into_owned();
            if !self.include_hidden && name.starts_with('.') {
                continue;
            }
            collected.push((name, entry.path()));
        }
        collected.sort_by(|left, right| left.0.cmp(&right.0));
        let total = collected.len() as u64;
        let truncated = total > self.max_entries;
        collected.truncate(self.max_entries as usize);

        let entries = collected
            .into_iter()
            .map(|(name, entry_path)| {
                // `symlink_metadata` so a link is reported as a link rather
                // than silently as whatever it points at.
                let link = std::fs::symlink_metadata(&entry_path).ok();
                let kind = match link.as_ref().map(std::fs::Metadata::file_type) {
                    Some(file_type) if file_type.is_symlink() => "symlink",
                    Some(file_type) if file_type.is_dir() => "directory",
                    Some(file_type) if file_type.is_file() => "file",
                    Some(_) => "other",
                    None => "unknown",
                };
                let metadata = std::fs::metadata(&entry_path).ok();
                let bytes = metadata
                    .as_ref()
                    .map(std::fs::Metadata::len)
                    .unwrap_or_default();
                json!({
                    "name": name,
                    "kind": kind,
                    "bytes": bytes,
                    "size": human_bytes(bytes),
                    "modified_unix_ms": metadata
                        .as_ref()
                        .and_then(|metadata| metadata.modified().ok())
                        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
                        .map(|since| since.as_millis().min(u64::MAX as u128) as u64),
                    // Listed but flagged, rather than hidden: knowing a `.env`
                    // is there is useful, and marking it saves a round trip
                    // into a refusal.
                    "credential_protected": credential_refusal(&entry_path).is_some(),
                })
            })
            .collect::<Vec<_>>();

        Ok(json!({
            "status": "listed",
            "path": path.display().to_string(),
            "entry_count": entries.len(),
            "entries": entries,
            "truncated": truncated,
        }))
    }
}

// ---------------------------------------------------------------------------
// One frame, because he asked.
//
// The kill switch and the audit row are already handled by the dispatcher
// above, which is the whole reason this lives in this tier. What is left here
// is the ordering, and the order is the policy: validate (which consults the
// rate bound), capture, record that a capture happened, then ask the model.
//
// Recording *before* the model is asked is deliberate. A look that was taken
// and then failed to be read is still a look at his screen, and a record that
// only counted successful ones would undercount exactly the cases worth
// auditing.
// ---------------------------------------------------------------------------

async fn look_at_screen(
    arguments: &Value,
    context: &MachineAccessContext,
) -> Result<Value, ExecutionFailure> {
    use eevee_runtime::vision::{VisionReading, validate_request};

    let Some(vision) = context.vision.as_ref() else {
        return Err(failure(
            FailureCategory::ToolUnavailable,
            "vision_unavailable",
            "This execution context has no vision model, so it cannot look at anything",
            false,
        ));
    };
    // Either route will do. Asking only about the API key was how a machine
    // carrying a working subscription reported that it had no vision at all.
    if !vision.client.is_configured() && !super::vision_bridge::subscription_reader_available() {
        return Err(failure(
            FailureCategory::ToolUnavailable,
            "vision_unavailable",
            "No vision model is configured, so I can't have a screenshot read.",
            false,
        ));
    }

    let now = now_unix_ms();
    let last = *vision
        .last_capture_at_unix_ms
        .lock()
        .map_err(|_| unreadable_vision_clock())?;
    let request = validate_request(
        arguments
            .get("question")
            .and_then(Value::as_str)
            .unwrap_or_default(),
        arguments
            .get("scope")
            .and_then(Value::as_str)
            // The narrower one, when he did not say. Photographing every window
            // he has open should be something he asked for.
            .unwrap_or("window"),
        // The dispatcher has already refused a disabled switch, so reaching
        // here means it is on. Passed rather than assumed so the runtime's rule
        // stays the single place that decides.
        true,
        now,
        last,
    )
    .map_err(|refusal| {
        failure(
            FailureCategory::Permission,
            Box::leak(refusal.code().to_string().into_boxed_str()),
            refusal.message(),
            false,
        )
    })?;

    let frame = super::vision_bridge::capture(request.scope).map_err(|error| {
        failure(
            FailureCategory::ToolUnavailable,
            Box::leak(error.code().to_string().into_boxed_str()),
            error.message(),
            false,
        )
    })?;

    // The capture has happened. From here on, every exit writes it down.
    *vision
        .last_capture_at_unix_ms
        .lock()
        .map_err(|_| unreadable_vision_clock())? = Some(now);

    // Nothing is written down here, and that is not an omission: the
    // dispatcher above already wrote the row — this tool's id, the invocation,
    // the redacted arguments (which are the question and the scope), and the
    // outcome — whichever way this returns. A second record would be a second
    // thing to keep in sync, and the interesting property is that neither of
    // them contains the frame.
    let text = super::vision_bridge::read(&vision.client, &request, frame)
        .await
        .map_err(|error| {
            failure(
                FailureCategory::ToolUnavailable,
                Box::leak(error.code().to_string().into_boxed_str()),
                error.message(),
                false,
            )
        })?;
    let reading = VisionReading::sealed(&text, request.scope);

    Ok(json!({
        "status": "looked",
        "text": reading.text,
        "scope": reading.scope.as_str(),
        "untrusted_external": reading.untrusted_external,
        "truncated": reading.truncated,
    }))
}

// ---------------------------------------------------------------------------
// What came in.
//
// Two independent reads, and the shape of this function is the point: a channel
// that cannot be read becomes an entry in `unreadable` rather than an error for
// the whole call. "I could see your texts but not your email" is a true and
// useful answer; failing the tool because Mail happens to be shut would throw
// away the half that worked, and returning the texts alone without saying so
// would be the more dangerous outcome — a partial inbox that reads as a
// complete one.
// ---------------------------------------------------------------------------

fn inbox_triage(
    arguments: &Value,
    context: &MachineAccessContext,
) -> Result<Value, ExecutionFailure> {
    use eevee_runtime::inbox::{InboxRefusal, lookback_ms, triage};

    let Some(seen) = context.surfaced_inbox_ids.as_ref() else {
        return Err(failure(
            FailureCategory::ToolUnavailable,
            "inbox_unavailable",
            "This execution context keeps no record of what has already been mentioned, so it will not triage",
            false,
        ));
    };

    let window =
        lookback_ms(arguments.get("hours").and_then(Value::as_i64)).map_err(|refusal| {
            failure(
                FailureCategory::Input,
                Box::leak(refusal.code().to_string().into_boxed_str()),
                refusal.message(),
                false,
            )
        })?;
    let channel = arguments
        .get("channel")
        .and_then(Value::as_str)
        .unwrap_or("both");
    if !matches!(channel, "mail" | "messages" | "both") {
        let refusal = InboxRefusal::UnknownChannel;
        return Err(failure(
            FailureCategory::Input,
            refusal.code(),
            refusal.message(),
            false,
        ));
    }
    let since = now_unix_ms() - window;

    let mut items = Vec::new();
    let mut unreadable = Vec::new();
    for (wanted, read) in [
        (
            channel != "messages",
            super::inbox_bridge::recent_mail as fn(i64) -> Result<Vec<_>, InboxRefusal>,
        ),
        (channel != "mail", super::inbox_bridge::recent_messages),
    ] {
        if !wanted {
            continue;
        }
        match read(since) {
            Ok(mut found) => items.append(&mut found),
            Err(refusal) => unreadable.push(json!({
                "code": refusal.code(),
                "reason": refusal.message(),
            })),
        }
    }

    // Both halves failed. That is a failure to look, and it must not be
    // reported as an empty inbox — the one answer this tool must never produce
    // by accident.
    if items.is_empty() && !unreadable.is_empty() {
        let first = unreadable
            .first()
            .and_then(|entry| entry.get("code"))
            .and_then(Value::as_str)
            .unwrap_or("inbox_unreadable")
            .to_string();
        let reason = unreadable
            .iter()
            .filter_map(|entry| entry.get("reason").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join(" ");
        return Err(failure(
            FailureCategory::ToolUnavailable,
            Box::leak(first.into_boxed_str()),
            reason,
            false,
        ));
    }

    let mut seen = seen.lock().map_err(|_| {
        failure(
            FailureCategory::Unknown,
            "inbox_memory_unreadable",
            "I can't tell what I've already mentioned, so I won't risk telling you twice.",
            false,
        )
    })?;
    let triaged = triage(items, since, &seen);
    // Claimed on the way out, so the next triage does not repeat these. Only
    // what was actually surfaced — the collapsed bulk was never said, so it was
    // never told to him.
    for item in &triaged.surfaced {
        seen.insert(item.item.id.clone());
    }
    drop(seen);

    Ok(json!({
        "status": "triaged",
        // Which single item, if any, would justify leading with it — a `Direct`
        // and never anything else. Reported rather than left for the model to
        // re-derive, because "is this worth interrupting for" is a policy
        // question the runtime answers and a prompt should not be asked to.
        "worth_interrupting": triaged
            .worth_interrupting()
            .map(|triaged| triaged.item.id.clone()),
        "surfaced": triaged.surfaced,
        "other_count": triaged.other_count,
        "bulk_count": triaged.bulk_count,
        "found_nothing": triaged.found_nothing,
        "untrusted_external": triaged.untrusted_external,
        "unreadable": unreadable,
    }))
}

fn unreadable_vision_clock() -> ExecutionFailure {
    failure(
        FailureCategory::Unknown,
        "vision_clock_unreadable",
        "I can't tell how long ago I last looked, so I won't look again.",
        false,
    )
}

// ---------------------------------------------------------------------------
// 4. Processes — the one that would have found the 19.5 GB python3.11
// ---------------------------------------------------------------------------

async fn list_processes(arguments: &Value, budget: Duration) -> Result<Value, ExecutionFailure> {
    let name_contains = arguments
        .get("name_contains")
        .and_then(Value::as_str)
        .map(|value| value.to_ascii_lowercase());
    let sort_by = arguments
        .get("sort_by")
        .and_then(Value::as_str)
        .unwrap_or("memory")
        .to_string();
    let max_results = argument_u64(arguments, "max_results", 40, MACHINE_PROCESS_MAX_RESULTS);

    // Fixed argv, no shell, and `name_contains` is deliberately NOT passed to
    // `ps` — the filter runs in Rust below. `ps` is asked the same question
    // every time, so there is nothing here for caller text to steer.
    let output = run_command(
        "/bin/ps",
        &["-axo", "pid=,ppid=,rss=,pcpu=,etime=,command="],
        None,
        budget,
        "machine_process_snapshot_failed",
    )
    .await?;

    let mut processes = output
        .stdout
        .lines()
        .filter_map(parse_process_line)
        .collect::<Vec<_>>();
    if let Some(needle) = name_contains.as_deref() {
        processes.retain(|process| process.command.to_ascii_lowercase().contains(needle));
    }
    match sort_by.as_str() {
        "cpu" => processes.sort_by(|left, right| {
            right
                .cpu_percent
                .partial_cmp(&left.cpu_percent)
                .unwrap_or(std::cmp::Ordering::Equal)
        }),
        "pid" => processes.sort_by_key(|process| process.pid),
        // Memory descending by default, because the fault this tool exists for
        // is one process an order of magnitude larger than the rest, and it
        // should be the first line of the answer.
        _ => processes.sort_by_key(|process| std::cmp::Reverse(process.resident_bytes)),
    }

    let matched_count = processes.len() as u64;
    let total_resident_bytes = processes
        .iter()
        .map(|process| process.resident_bytes)
        .sum::<u64>();
    let largest = processes
        .iter()
        .max_by_key(|process| process.resident_bytes)
        .cloned();
    let truncated = matched_count > max_results;
    processes.truncate(max_results as usize);

    let rendered = processes
        .iter()
        .map(ProcessRow::to_json)
        .collect::<Vec<_>>();
    Ok(json!({
        "status": "listed",
        "processes": rendered,
        "process_count": rendered.len(),
        "matched_count": matched_count,
        "truncated": truncated,
        "total_resident_bytes": total_resident_bytes,
        "total_resident_human": human_bytes(total_resident_bytes),
        "largest_resident_bytes": largest.as_ref().map(|row| row.resident_bytes).unwrap_or_default(),
        "largest_resident_human": human_bytes(
            largest.as_ref().map(|row| row.resident_bytes).unwrap_or_default(),
        ),
        "largest_command": largest.as_ref().map(|row| row.command.clone()).unwrap_or_default(),
    }))
}

#[derive(Clone, Debug)]
struct ProcessRow {
    pid: u32,
    parent_pid: u32,
    resident_bytes: u64,
    cpu_percent: f64,
    elapsed: String,
    elapsed_seconds: u64,
    command: String,
}

impl ProcessRow {
    fn to_json(&self) -> Value {
        json!({
            "pid": self.pid,
            "parent_pid": self.parent_pid,
            "command": self.command,
            "resident_bytes": self.resident_bytes,
            // Both forms on purpose. The bytes are for comparison; the human
            // string is so "19.5 GB" is legible without arithmetic, which is
            // the whole reason this tool exists.
            "resident_memory": human_bytes(self.resident_bytes),
            "cpu_percent": self.cpu_percent,
            "elapsed": self.elapsed,
            "elapsed_seconds": self.elapsed_seconds,
        })
    }
}

fn parse_process_line(line: &str) -> Option<ProcessRow> {
    // Column-aligned output means runs of spaces, so the fields are taken one
    // at a time rather than with `splitn`, which would hand back the empty
    // strings between them.
    let mut rest = line;
    let mut field = || -> Option<&str> {
        let trimmed = rest.trim_start();
        let end = trimmed.find(char::is_whitespace)?;
        let (value, remainder) = trimmed.split_at(end);
        rest = remainder;
        Some(value)
    };
    let pid = field()?.parse::<u32>().ok()?;
    let parent_pid = field()?.parse::<u32>().ok()?;
    // `ps` reports RSS in kibibytes on macOS.
    let resident_kib = field()?.parse::<u64>().ok()?;
    let cpu_percent = field()?.parse::<f64>().ok()?;
    let elapsed = field()?.to_string();
    // Everything left is the command, spaces and all.
    let command = rest.trim().to_string();
    if command.is_empty() {
        return None;
    }
    Some(ProcessRow {
        pid,
        parent_pid,
        resident_bytes: resident_kib.saturating_mul(1024),
        cpu_percent,
        elapsed_seconds: parse_elapsed_seconds(&elapsed),
        elapsed,
        command,
    })
}

/// `ps` elapsed time: `[[dd-]hh:]mm:ss`.
fn parse_elapsed_seconds(elapsed: &str) -> u64 {
    let (days, clock) = match elapsed.split_once('-') {
        Some((days, clock)) => (days.parse::<u64>().unwrap_or_default(), clock),
        None => (0, elapsed),
    };
    let parts = clock
        .split(':')
        .map(|part| part.parse::<u64>().unwrap_or_default())
        .collect::<Vec<_>>();
    let clock_seconds = match parts.as_slice() {
        [hours, minutes, seconds] => hours * 3_600 + minutes * 60 + seconds,
        [minutes, seconds] => minutes * 60 + seconds,
        [seconds] => *seconds,
        _ => 0,
    };
    days * 86_400 + clock_seconds
}

// ---------------------------------------------------------------------------
// 5. Memory pressure and swap
// ---------------------------------------------------------------------------

#[cfg(target_os = "macos")]
async fn memory_pressure(budget: Duration) -> Result<Value, ExecutionFailure> {
    let code = "machine_memory_probe_failed";
    let total_bytes = run_command(
        "/usr/sbin/sysctl",
        &["-n", "hw.memsize"],
        None,
        budget,
        code,
    )
    .await?
    .stdout
    .trim()
    .parse::<u64>()
    .unwrap_or_default();
    let vm_stat = run_command("/usr/bin/vm_stat", &[], None, budget, code)
        .await?
        .stdout;
    let swap = run_command(
        "/usr/sbin/sysctl",
        &["-n", "vm.swapusage"],
        None,
        budget,
        code,
    )
    .await?
    .stdout;
    // The kernel's own pressure level when it answers; a derived one otherwise.
    // Which produced the number is reported, because a heuristic presented as a
    // kernel reading is the kind of small lie that costs a diagnosis.
    let kernel_level = run_command(
        "/usr/sbin/sysctl",
        &["-n", "kern.memorystatus_vm_pressure_level"],
        None,
        budget,
        code,
    )
    .await
    .ok()
    .and_then(|output| output.stdout.trim().parse::<u32>().ok());

    let page_size_bytes = vm_stat_page_size(&vm_stat).unwrap_or(4_096);
    let pages = |label: &str| vm_stat_pages(&vm_stat, label).unwrap_or_default() * page_size_bytes;
    // "Available" in the sense Activity Monitor means it: not currently backing
    // anything that would have to be paged out to reclaim.
    let free_bytes = pages("Pages free") + pages("Pages inactive") + pages("Pages speculative");
    let wired_bytes = pages("Pages wired down");
    let compressed_bytes = pages("Pages occupied by compressor");

    let swap_total_bytes = swap_field(&swap, "total").unwrap_or_default();
    let swap_used_bytes = swap_field(&swap, "used").unwrap_or_default();
    let free_percent = percent(free_bytes, total_bytes);
    let swap_used_percent = percent(swap_used_bytes, swap_total_bytes);

    let (pressure_level, pressure_source) = match kernel_level {
        Some(1) => ("normal", "kernel"),
        Some(2) => ("warning", "kernel"),
        Some(4) => ("critical", "kernel"),
        _ => (derived_pressure(free_percent, swap_used_percent), "derived"),
    };

    Ok(json!({
        "status": "measured",
        "page_size_bytes": page_size_bytes,
        "total_bytes": total_bytes,
        "total_human": human_bytes(total_bytes),
        "free_bytes": free_bytes,
        "free_human": human_bytes(free_bytes),
        "free_percent": free_percent,
        "wired_bytes": wired_bytes,
        "wired_human": human_bytes(wired_bytes),
        "compressed_bytes": compressed_bytes,
        "compressed_human": human_bytes(compressed_bytes),
        "swap_total_bytes": swap_total_bytes,
        "swap_total_human": human_bytes(swap_total_bytes),
        "swap_used_bytes": swap_used_bytes,
        "swap_used_human": human_bytes(swap_used_bytes),
        "swap_used_percent": swap_used_percent,
        "pressure_level": pressure_level,
        "pressure_source": pressure_source,
    }))
}

#[cfg(not(target_os = "macos"))]
async fn memory_pressure(_budget: Duration) -> Result<Value, ExecutionFailure> {
    Err(failure(
        FailureCategory::Environment,
        "machine_platform_unsupported",
        "Memory pressure is read through macOS interfaces, and this is not macOS",
        false,
    ))
}

fn percent(part: u64, whole: u64) -> f64 {
    if whole == 0 {
        return 0.0;
    }
    ((part as f64 / whole as f64) * 1_000.0).round() / 10.0
}

fn derived_pressure(free_percent: f64, swap_used_percent: f64) -> &'static str {
    if free_percent < 5.0 || swap_used_percent > 75.0 {
        "critical"
    } else if free_percent < 15.0 || swap_used_percent > 25.0 {
        "warning"
    } else {
        "normal"
    }
}

fn vm_stat_page_size(output: &str) -> Option<u64> {
    let header = output.lines().next()?;
    let after = header.split("page size of").nth(1)?;
    after.split_whitespace().next()?.parse::<u64>().ok()
}

fn vm_stat_pages(output: &str, label: &str) -> Option<u64> {
    output
        .lines()
        .find(|line| line.starts_with(label))
        .and_then(|line| line.split(':').nth(1))
        .map(|value| value.trim().trim_end_matches('.'))
        .and_then(|value| value.parse::<u64>().ok())
}

/// `vm.swapusage` reads `total = 2048.00M  used = 1024.00M  free = 1024.00M`.
fn swap_field(output: &str, label: &str) -> Option<u64> {
    let after = output.split(&format!("{label} = ")).nth(1)?;
    let token = after.split_whitespace().next()?;
    let (number, unit) = token.split_at(token.len().saturating_sub(1));
    let scale = match unit {
        "K" => 1_024.0,
        "M" => 1_024.0 * 1_024.0,
        "G" => 1_024.0 * 1_024.0 * 1_024.0,
        _ => 1.0,
    };
    number
        .parse::<f64>()
        .ok()
        .map(|value| (value * scale) as u64)
}

// ---------------------------------------------------------------------------
// 6. Read-only git
// ---------------------------------------------------------------------------

async fn git_history(arguments: &Value, budget: Duration) -> Result<Value, ExecutionFailure> {
    let subcommand = required_str(arguments, "subcommand")?;
    let repository = resolve_path(&required_str(arguments, "repository")?, "repository path")?;
    if !repository.is_dir() {
        return Err(failure(
            FailureCategory::Input,
            "machine_path_not_a_directory",
            format!("'{}' is not a directory", repository.display()),
            false,
        ));
    }
    let revision = arguments
        .get("revision")
        .and_then(Value::as_str)
        .map(validated_revision)
        .transpose()?;
    let relative_path = arguments
        .get("path")
        .and_then(Value::as_str)
        .map(|raw| repository_relative_path(&repository, raw))
        .transpose()?;
    let max_count = argument_u64(arguments, "max_count", 20, MACHINE_GIT_MAX_COUNT).to_string();
    let staged = argument_bool(arguments, "staged", false);

    let repository_text = repository.display().to_string();
    // Every element below is either a fixed literal or a value that has already
    // been validated as a path inside the repository or as a ref. There is no
    // shell, no `-c`, and no caller-supplied flag: `--` separates refs from
    // paths so a file called `-f` cannot become one either.
    let mut args = vec![
        "--no-pager".to_string(),
        "-C".into(),
        repository_text.clone(),
    ];
    match subcommand.as_str() {
        "status" => {
            args.extend(["status".into(), "--porcelain=v1".into(), "--branch".into()]);
        }
        "log" => {
            args.extend([
                "log".into(),
                format!("--max-count={max_count}"),
                "--date=iso-strict".into(),
                "--pretty=format:%h %ad %an %s".into(),
            ]);
            if let Some(revision) = &revision {
                args.push(revision.clone());
            }
            if let Some(path) = &relative_path {
                args.push("--".into());
                args.push(path.clone());
            }
        }
        "diff" => {
            args.push("diff".into());
            if staged {
                args.push("--cached".into());
            }
            if let Some(revision) = &revision {
                args.push(revision.clone());
            }
            if let Some(path) = &relative_path {
                args.push("--".into());
                args.push(path.clone());
            }
        }
        "reflog" => {
            args.extend([
                "reflog".into(),
                format!("--max-count={max_count}"),
                "--date=iso-strict".into(),
            ]);
        }
        "blame" => {
            let Some(path) = &relative_path else {
                return Err(failure(
                    FailureCategory::Input,
                    "machine_argument_missing",
                    "'path' is required to blame a file",
                    false,
                ));
            };
            args.extend(["blame".into(), "-w".into(), "--date=short".into()]);
            if let Some(revision) = &revision {
                args.push(revision.clone());
            }
            args.push("--".into());
            args.push(path.clone());
        }
        other => {
            return Err(failure(
                FailureCategory::Input,
                "machine_git_subcommand_unsupported",
                format!("'{other}' is not one of the read-only git subcommands"),
                false,
            ));
        }
    }

    let borrowed = args.iter().map(String::as_str).collect::<Vec<_>>();
    let output = run_command(
        "git",
        &borrowed,
        // Never let git stop to ask for a credential: this runs with no
        // terminal, and a prompt would burn the whole timeout waiting.
        Some(&[("GIT_TERMINAL_PROMPT", "0")]),
        budget,
        "machine_git_failed",
    )
    .await?;
    if !output.success {
        return Err(failure(
            FailureCategory::Dependency,
            "machine_git_failed",
            format!(
                "git {subcommand} failed: {}",
                bounded_text(&output.stderr, 500)
            ),
            true,
        ));
    }

    // The one place git can hand back file *contents*: a diff of a committed
    // `.env` would print every line of it. The name rules cannot stop git from
    // producing it, so the sections are filtered out afterwards and counted.
    let (body, sections_redacted) = if subcommand == "diff" {
        redact_diff_sections(&output.stdout, &repository)
    } else {
        (output.stdout.clone(), 0)
    };
    let truncated = body.len() > MACHINE_GIT_MAX_OUTPUT_BYTES;
    let body = bounded_text(&body, MACHINE_GIT_MAX_OUTPUT_BYTES);

    Ok(json!({
        "status": "read",
        "subcommand": subcommand,
        "repository": repository_text,
        "output": body,
        "line_count": body.lines().count(),
        "truncated": truncated,
        "sections_redacted": sections_redacted,
    }))
}

/// A git revision, not a git argument.
///
/// The distinction is the whole point of the tool's shape: `git` has flags that
/// fetch, write and execute, so anything that could start with `-` would turn a
/// read tool into an arbitrary one. This admits only the ref alphabet — names,
/// `~`, `^`, `@{...}`, and `..`/`...` ranges — and nothing that begins with a
/// dash.
fn validated_revision(raw: &str) -> Result<String, ExecutionFailure> {
    let candidate = raw.trim();
    let acceptable = !candidate.is_empty()
        && candidate.len() <= 120
        && !candidate.starts_with('-')
        && candidate.bytes().all(|byte| {
            byte.is_ascii_alphanumeric()
                || matches!(
                    byte,
                    b'.' | b'_' | b'/' | b'-' | b'~' | b'^' | b'@' | b'{' | b'}'
                )
        });
    if acceptable {
        Ok(candidate.to_string())
    } else {
        Err(failure(
            FailureCategory::Input,
            "machine_revision_invalid",
            format!("'{raw}' is not a plain git revision"),
            false,
        ))
    }
}

/// A path argument, resolved against the repository and kept inside it.
fn repository_relative_path(repository: &Path, raw: &str) -> Result<String, ExecutionFailure> {
    let joined = if Path::new(raw).is_absolute() {
        PathBuf::from(raw)
    } else {
        repository.join(raw)
    };
    // A path that exists is canonicalized and checked; one that does not (a
    // deleted file in a diff, say) is still rejected if it escapes or if its
    // name is credential material.
    let resolved = joined.canonicalize().unwrap_or(joined);
    if !resolved.starts_with(repository) {
        return Err(failure(
            FailureCategory::Permission,
            "machine_path_out_of_scope",
            format!("'{raw}' is outside the repository"),
            false,
        ));
    }
    refuse_credential_path(&resolved)?;
    resolved
        .strip_prefix(repository)
        .map(|relative| relative.display().to_string())
        .map_err(|_| {
            failure(
                FailureCategory::Permission,
                "machine_path_out_of_scope",
                format!("'{raw}' is outside the repository"),
                false,
            )
        })
}

/// Drop whole `diff --git` sections whose file is credential material.
fn redact_diff_sections(diff: &str, repository: &Path) -> (String, u64) {
    let mut kept = String::new();
    let mut redacted = 0_u64;
    let mut section = String::new();
    let mut section_refused = false;

    let flush =
        |section: &mut String, refused: &mut bool, kept: &mut String, redacted: &mut u64| {
            if section.is_empty() {
                return;
            }
            if *refused {
                *redacted += 1;
            } else {
                kept.push_str(section);
            }
            section.clear();
            *refused = false;
        };

    for line in diff.lines() {
        if line.starts_with("diff --git ") {
            flush(&mut section, &mut section_refused, &mut kept, &mut redacted);
            section_refused = diff_header_paths(line)
                .into_iter()
                .any(|path| credential_refusal(&repository.join(path)).is_some());
        }
        section.push_str(line);
        section.push('\n');
    }
    flush(&mut section, &mut section_refused, &mut kept, &mut redacted);
    if redacted > 0 {
        kept.push_str(&format!(
            "\n[{redacted} diff section(s) withheld: credential material]\n"
        ));
    }
    (kept, redacted)
}

/// Extract the paths from a `diff --git` header.
///
/// This is the only thing standing between the ungated `git_history` diff and
/// the contents of a tracked `.env`, so it has to parse git's actual grammar
/// rather than a convenient approximation. The previous version split on
/// whitespace and stripped an `a/` prefix, and git uses neither rule:
///
///   diff --git a/.env b/.env                       -> [".env", ".env"]  refused
///   diff --git a/my secrets/.env b/my secrets/.env -> ["my", "my"]      LEAKED
///   diff --git "a/D\303\251veloppement/.env" ...   -> []                LEAKED
///
/// A space shears the path at the wrong token, so the checked path becomes
/// `<repo>/my`, which matches no credential rule. And git quotes any path with
/// a non-ASCII byte, a tab, or a quote (`core.quotePath`, on by default), which
/// makes both `strip_prefix` calls fail — leaving an empty vector, and
/// `.any(..)` over empty is `false`, so the section was kept in full.
///
/// Both failures are silent and both return committed secrets in plaintext, so
/// this parses conservatively and, when it cannot be sure, reports a path that
/// no rule can clear — see `UNPARSEABLE_DIFF_PATH`. Refusing to show a diff is
/// recoverable; showing a live key is not.
fn diff_header_paths(line: &str) -> Vec<String> {
    let rest = line.trim_start_matches("diff --git ").trim();
    if rest.is_empty() {
        return vec![UNPARSEABLE_DIFF_PATH.to_string()];
    }
    // Quoted form: git emits C-style quoted strings for anything outside plain
    // ASCII. Do not try to unescape — the escaped bytes are not needed to
    // decide, and a partial unescape is another way to be wrong.
    if rest.starts_with('"') {
        return quoted_diff_paths(rest);
    }
    // Unquoted form. Git writes `a/<path> b/<path>` with a single space
    // between the two halves, and the path itself may contain spaces — so the
    // split point is the LAST ` b/`, not any whitespace.
    let Some(split) = rest.rfind(" b/") else {
        return vec![UNPARSEABLE_DIFF_PATH.to_string()];
    };
    let (left, right) = rest.split_at(split);
    let mut paths = Vec::new();
    if let Some(path) = left.strip_prefix("a/") {
        paths.push(path.to_string());
    }
    if let Some(path) = right.trim_start().strip_prefix("b/") {
        paths.push(path.to_string());
    }
    if paths.is_empty() {
        return vec![UNPARSEABLE_DIFF_PATH.to_string()];
    }
    paths
}

/// A path no credential rule can clear, used when the header cannot be parsed.
///
/// `.ssh` is a `PROTECTED_DIRECTORY_COMPONENTS` entry, so a section whose
/// header we could not read is refused by the same line that refuses a real
/// key. Fail-closed by construction rather than by remembering to.
const UNPARSEABLE_DIFF_PATH: &str = ".ssh/unparseable-diff-header";

fn quoted_diff_paths(rest: &str) -> Vec<String> {
    let mut paths = Vec::new();
    let bytes = rest.as_bytes();
    let mut index = 0_usize;
    while index < bytes.len() {
        if bytes[index] != b'"' {
            index += 1;
            continue;
        }
        let start = index + 1;
        let mut cursor = start;
        while cursor < bytes.len() && bytes[cursor] != b'"' {
            // Skip the byte after a backslash so an escaped quote does not
            // terminate the string early.
            cursor += if bytes[cursor] == b'\\' { 2 } else { 1 };
        }
        if cursor >= bytes.len() {
            break;
        }
        if let Ok(inner) = std::str::from_utf8(&bytes[start..cursor.min(bytes.len())]) {
            let path = inner
                .strip_prefix("a/")
                .or_else(|| inner.strip_prefix("b/"))
                .unwrap_or(inner);
            paths.push(path.to_string());
        }
        index = cursor + 1;
    }
    if paths.is_empty() {
        return vec![UNPARSEABLE_DIFF_PATH.to_string()];
    }
    paths
}

// ---------------------------------------------------------------------------
// The gated mutation tier
//
// Everything below here needs the owner's approval to have reached it, which
// `execute_machine_access_tool` has already established. What each executor
// adds is the check the approval could not make: whether the world still looks
// the way it did when the card was rendered. An approval is a decision about a
// described state of affairs, and between the click and the write the file can
// change, the pid can be recycled and the branch can move. Every one of these
// refuses rather than proceeding on the assumption that it did not.
// ---------------------------------------------------------------------------

/// Resolve a mutation target and apply the write gate to it.
///
/// Canonical, for the same reason reads are: the rule has to hold against the
/// file that will actually be opened, not the string that named it. A symlink
/// inside an allowed root pointing at `/etc` resolves to `/etc` and is refused
/// by the root check; one pointing into `~/.ssh` is refused by the credential
/// check it shares with the read tier.
fn resolve_mutation_path(
    raw: &str,
    roots: &[PathBuf],
    expectation: &str,
) -> Result<PathBuf, ExecutionFailure> {
    let canonical = resolve_path(raw, expectation)?;
    refuse_mutation_path(&canonical, roots)?;
    Ok(canonical)
}

fn refuse_mutation_path(canonical: &Path, roots: &[PathBuf]) -> Result<(), ExecutionFailure> {
    if let Some(refusal) = mutation_path_refusal(canonical, roots) {
        return Err(failure(
            FailureCategory::Permission,
            "machine_write_refused",
            // "act there" rather than "change that": this same gate guards a
            // shell command's working directory, and telling the owner Eevee
            // refused to *change* a directory she was only going to run in
            // would describe a refusal that did not happen.
            format!("Eevee will not act there: {}", refusal.reason()),
            false,
        ));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// 7. Write or patch a file
// ---------------------------------------------------------------------------

enum WriteKind {
    Create { content: String },
    Replace { old: String, new: String },
}

struct WriteFileRequest {
    path: PathBuf,
    kind: WriteKind,
}

fn write_file_request(
    arguments: &Value,
    roots: &[PathBuf],
) -> Result<WriteFileRequest, ExecutionFailure> {
    let raw_path = required_str(arguments, "path")?;
    let mode = required_str(arguments, "mode")?;
    match mode.as_str() {
        "create" => {
            let content = required_str(arguments, "content")?;
            if content.len() > MACHINE_WRITE_MAX_BYTES {
                return Err(failure(
                    FailureCategory::Input,
                    "machine_write_too_large",
                    format!("New file content exceeds {MACHINE_WRITE_MAX_BYTES} bytes"),
                    false,
                ));
            }
            // A file that does not exist yet cannot be canonicalized, so the
            // gate is applied to its parent — which is the directory the write
            // actually lands in — and then to the joined path, so a `..` in the
            // file name cannot walk back out of the checked directory.
            let path = Path::new(&raw_path);
            let name = path
                .file_name()
                .filter(|name| {
                    let name = Path::new(name);
                    name.components().count() == 1
                })
                .ok_or_else(|| {
                    failure(
                        FailureCategory::Input,
                        "machine_path_not_absolute",
                        format!("'{raw_path}' does not name a file to create"),
                        false,
                    )
                })?
                .to_owned();
            let parent = path.parent().ok_or_else(|| {
                failure(
                    FailureCategory::Input,
                    "machine_path_not_absolute",
                    format!("'{raw_path}' has no parent directory"),
                    false,
                )
            })?;
            let parent = resolve_mutation_path(
                parent.to_str().unwrap_or_default(),
                roots,
                "parent directory",
            )?;
            let target = parent.join(&name);
            refuse_mutation_path(&target, roots)?;
            if target.exists() {
                return Err(failure(
                    FailureCategory::Input,
                    "machine_write_exists",
                    format!(
                        "'{}' already exists; creating never overwrites",
                        target.display()
                    ),
                    false,
                ));
            }
            Ok(WriteFileRequest {
                path: target,
                kind: WriteKind::Create { content },
            })
        }
        "replace" => {
            let old = required_str(arguments, "old_string")?;
            let new = arguments
                .get("new_string")
                .and_then(Value::as_str)
                .ok_or_else(|| {
                    failure(
                        FailureCategory::Input,
                        "machine_argument_missing",
                        "'new_string' is required",
                        false,
                    )
                })?
                .to_string();
            if old == new {
                return Err(failure(
                    FailureCategory::Input,
                    "machine_write_no_change",
                    "'old_string' and 'new_string' are identical, so nothing would change",
                    false,
                ));
            }
            let path = resolve_mutation_path(&raw_path, roots, "file path")?;
            Ok(WriteFileRequest {
                path,
                kind: WriteKind::Replace { old, new },
            })
        }
        other => Err(failure(
            FailureCategory::Input,
            "machine_write_mode_unsupported",
            format!("'{other}' is not a write mode"),
            false,
        )),
    }
}

impl BlockingRequest for WriteFileRequest {
    fn run(self, _deadline: Instant) -> Result<Value, ExecutionFailure> {
        let (before, after, created) = match &self.kind {
            WriteKind::Create { content } => (None, content.clone(), true),
            WriteKind::Replace { old, new } => {
                let existing = std::fs::read(&self.path).map_err(read_failure(&self.path))?;
                if let Some(reason) =
                    binary_refusal(&existing[..existing.len().min(MACHINE_BINARY_SNIFF_BYTES)])
                {
                    return Err(failure(
                        FailureCategory::Input,
                        "machine_binary_refused",
                        format!("Eevee will not patch that file: {reason}"),
                        false,
                    ));
                }
                let existing = String::from_utf8(existing).map_err(|_| {
                    failure(
                        FailureCategory::Input,
                        "machine_binary_refused",
                        "Eevee will not patch that file: it is not valid UTF-8",
                        false,
                    )
                })?;
                // The anchor rule, and the whole reason this tool has no
                // whole-file mode. Exactly one occurrence means the change the
                // owner read in the approval is the change that lands. Zero
                // means the file moved on since he read it. More than one means
                // the patch is ambiguous, and picking the first would be Eevee
                // guessing at which passage he meant.
                let occurrences = existing.matches(old.as_str()).count();
                if occurrences != 1 {
                    return Err(failure(
                        FailureCategory::Verification,
                        "machine_write_anchor_missing",
                        format!(
                            "The approved passage occurs {occurrences} times in '{}', not once, so the approved change is no longer well defined",
                            self.path.display()
                        ),
                        false,
                    ));
                }
                let patched = existing.replacen(old.as_str(), new, 1);
                (Some(existing), patched, false)
            }
        };

        if after.len() > MACHINE_WRITE_MAX_BYTES {
            return Err(failure(
                FailureCategory::Input,
                "machine_write_too_large",
                format!("The resulting file would exceed {MACHINE_WRITE_MAX_BYTES} bytes"),
                false,
            ));
        }
        write_atomically(&self.path, after.as_bytes())?;

        let (lines_removed, lines_added) = match &self.kind {
            WriteKind::Create { content } => (0, content.lines().count()),
            WriteKind::Replace { old, new } => (old.lines().count(), new.lines().count()),
        };
        Ok(json!({
            "status": "written",
            "path": self.path.display().to_string(),
            "mode": if created { "create" } else { "replace" },
            "created": created,
            "bytes_written": after.len(),
            "file_bytes": after.len(),
            "sha256_before": before.map(|text| digest_of(text.as_bytes())),
            "sha256_after": digest_of(after.as_bytes()),
            "lines_added": lines_added,
            "lines_removed": lines_removed,
        }))
    }
}

/// Write through a temporary file in the same directory, then rename.
///
/// `rename` within one filesystem is atomic, so a crash mid-write leaves either
/// the old file or the new one and never a half-written one. Writing in place
/// would make an interrupted approved edit into an unapproved corruption.
fn write_atomically(path: &Path, bytes: &[u8]) -> Result<(), ExecutionFailure> {
    use std::io::Write;

    let parent = path.parent().ok_or_else(|| {
        failure(
            FailureCategory::Input,
            "machine_write_failed",
            "The target has no parent directory to write into",
            false,
        )
    })?;
    let temporary = parent.join(format!(
        ".eevee-write-{}-{}",
        std::process::id(),
        now_unix_ms()
    ));
    let write = || -> std::io::Result<()> {
        let mut file = std::fs::File::create(&temporary)?;
        file.write_all(bytes)?;
        file.sync_all()
    };
    if let Err(error) = write() {
        let _ = std::fs::remove_file(&temporary);
        return Err(failure(
            FailureCategory::Environment,
            "machine_write_failed",
            format!("Could not write '{}': {error}", path.display()),
            true,
        ));
    }
    std::fs::rename(&temporary, path).map_err(|error| {
        let _ = std::fs::remove_file(&temporary);
        failure(
            FailureCategory::Environment,
            "machine_write_failed",
            format!("Could not replace '{}': {error}", path.display()),
            true,
        )
    })
}

fn digest_of(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

// ---------------------------------------------------------------------------
// 8. Run a shell command
// ---------------------------------------------------------------------------

async fn run_shell(
    arguments: &Value,
    roots: &[PathBuf],
    budget: Duration,
) -> Result<Value, ExecutionFailure> {
    let command = required_str(arguments, "command")?;
    let working_directory = resolve_mutation_path(
        &required_str(arguments, "working_directory")?,
        roots,
        "working directory",
    )?;
    if !working_directory.is_dir() {
        return Err(failure(
            FailureCategory::Input,
            "machine_path_not_a_directory",
            format!("'{}' is not a directory", working_directory.display()),
            false,
        ));
    }
    let requested = arguments
        .get("timeout_ms")
        .and_then(Value::as_u64)
        .unwrap_or(MACHINE_SHELL_DEFAULT_TIMEOUT_MS)
        .clamp(MACHINE_SHELL_MIN_TIMEOUT_MS, MACHINE_SHELL_MAX_TIMEOUT_MS);
    // Two deadlines, and the shorter wins. The caller's is what the owner was
    // shown on the approval card; the executor's is what keeps a command that
    // ignores it from outliving the registry timeout and pinning a worker.
    let deadline = Duration::from_millis(requested).min(budget);

    let started = Instant::now();
    // `-l` and not `-i`: a login shell sources the owner's profile, so `cargo`
    // and `git` are on PATH exactly as they are in his terminal, without
    // sourcing the interactive rc file that expects a tty. The command reaches
    // the shell as a single `-c` argument, so nothing here re-splits it — the
    // owner approved this string, and this string is what zsh parses.
    let mut process = tokio::process::Command::new("/bin/zsh");
    process
        .arg("-lc")
        .arg(&command)
        .current_dir(&working_directory)
        .kill_on_drop(true)
        // A command with no terminal must never stop to ask for a password: it
        // would sit there silently until the deadline and report a timeout for
        // what was really a prompt.
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(std::process::Stdio::null());

    let output = tokio::time::timeout(deadline, process.output())
        .await
        .map_err(|_| {
            failure(
                FailureCategory::Timeout,
                "tool_timeout",
                format!(
                    "The command did not finish within {} seconds and was killed",
                    deadline.as_secs()
                ),
                // Not retryable: whatever it did in that time, it did.
                false,
            )
        })?
        .map_err(|error| {
            failure(
                FailureCategory::Environment,
                "machine_shell_failed",
                format!("Could not run the command: {error}"),
                false,
            )
        })?;

    let stdout_full = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr_full = String::from_utf8_lossy(&output.stderr).into_owned();
    let truncated = stdout_full.len() > MACHINE_SHELL_MAX_OUTPUT_BYTES
        || stderr_full.len() > MACHINE_SHELL_MAX_OUTPUT_BYTES;
    let exit_code = output.status.code();

    Ok(json!({
        "status": "ran",
        "command": command,
        "working_directory": working_directory.display().to_string(),
        // A non-zero exit is a *result*, not a tool failure: "the tests fail"
        // is the answer to the question, and reporting it as an execution
        // error would lose the output that says why.
        "exit_code": exit_code,
        "signalled": exit_code.is_none(),
        "succeeded": output.status.success(),
        "stdout": bounded_text(&stdout_full, MACHINE_SHELL_MAX_OUTPUT_BYTES),
        "stderr": bounded_text(&stderr_full, MACHINE_SHELL_MAX_OUTPUT_BYTES),
        "stdout_bytes": stdout_full.len(),
        "stderr_bytes": stderr_full.len(),
        "truncated": truncated,
        "duration_ms": started.elapsed().as_millis().min(u64::MAX as u128) as u64,
    }))
}

// ---------------------------------------------------------------------------
// 9. Stop a process
// ---------------------------------------------------------------------------

async fn terminate_process(arguments: &Value, budget: Duration) -> Result<Value, ExecutionFailure> {
    let pid = arguments
        .get("pid")
        .and_then(Value::as_u64)
        .and_then(|pid| u32::try_from(pid).ok())
        .ok_or_else(|| {
            failure(
                FailureCategory::Input,
                "machine_argument_missing",
                "'pid' is required",
                false,
            )
        })?;
    let expected_command = required_str(arguments, "expected_command")?;
    let signal = arguments
        .get("signal")
        .and_then(Value::as_str)
        .unwrap_or("term");
    let signal_name = match signal {
        "term" => "TERM",
        "kill" => "KILL",
        other => {
            return Err(failure(
                FailureCategory::Input,
                "machine_signal_unsupported",
                format!("'{other}' is not a supported signal"),
                false,
            ));
        }
    };

    // Killing pid 1, or Eevee's own process, is never what an owner meant by
    // "stop that runaway". The self-check matters most: an Eevee that can kill
    // Eevee can lose the audit write for the act of doing so.
    let own = std::process::id();
    if pid <= 1 || pid == own {
        return Err(failure(
            FailureCategory::Permission,
            "machine_process_protected",
            format!("pid {pid} is not a process Eevee will signal"),
            false,
        ));
    }

    let row = process_row(pid, budget).await?;
    // The identity check, and the reason `expected_command` is required rather
    // than decorative. Between the approval and this line the process could
    // have exited and its pid been reused; approving "kill the 19.5 GB training
    // run" must not authorize killing whatever inherited that number.
    if !row
        .command
        .to_ascii_lowercase()
        .contains(&expected_command.to_ascii_lowercase())
    {
        return Err(failure(
            FailureCategory::Verification,
            "machine_process_identity_mismatch",
            format!(
                "pid {pid} is now '{}', which is not the '{expected_command}' the owner approved stopping",
                row.command
            ),
            false,
        ));
    }

    let killed = run_command(
        "/bin/kill",
        &[&format!("-{signal_name}"), &pid.to_string()],
        None,
        budget,
        "machine_process_signal_failed",
    )
    .await?;
    if !killed.success {
        return Err(failure(
            FailureCategory::Dependency,
            "machine_process_signal_failed",
            format!(
                "Could not signal pid {pid}: {}",
                bounded_text(&killed.stderr, 500)
            ),
            false,
        ));
    }

    // Report whether it actually went, rather than whether the signal was
    // delivered. SIGTERM is a request, and a process that ignores it is the
    // interesting case — the owner needs to know he may have to escalate.
    let waited = wait_for_exit(pid, Duration::from_millis(2_000).min(budget)).await;
    Ok(json!({
        "status": "terminated",
        "pid": pid,
        "signal": signal_name,
        "command": row.command,
        "resident_bytes": row.resident_bytes,
        "resident_memory": human_bytes(row.resident_bytes),
        "exited": waited.0,
        "waited_ms": waited.1,
    }))
}

/// One process by pid, or a failure that says it is gone.
async fn process_row(pid: u32, budget: Duration) -> Result<ProcessRow, ExecutionFailure> {
    let output = run_command(
        "/bin/ps",
        // `-p` takes an integer this function already parsed as one, so there
        // is no caller text in this argv at all.
        &[
            "-p",
            &pid.to_string(),
            "-o",
            "pid=,ppid=,rss=,pcpu=,etime=,command=",
        ],
        None,
        budget,
        "machine_process_snapshot_failed",
    )
    .await?;
    output
        .stdout
        .lines()
        .find_map(parse_process_line)
        .ok_or_else(|| {
            failure(
                FailureCategory::Dependency,
                "machine_process_not_found",
                format!("No process is running with pid {pid}"),
                false,
            )
        })
}

/// Poll until the pid is gone or the budget runs out. Returns whether it went,
/// and how long that took.
async fn wait_for_exit(pid: u32, budget: Duration) -> (bool, u64) {
    let started = Instant::now();
    while started.elapsed() < budget {
        if process_row(pid, Duration::from_millis(500)).await.is_err() {
            return (true, started.elapsed().as_millis() as u64);
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    (false, started.elapsed().as_millis() as u64)
}

// ---------------------------------------------------------------------------
// 10. Commit — local only
// ---------------------------------------------------------------------------

async fn git_commit(
    arguments: &Value,
    roots: &[PathBuf],
    budget: Duration,
) -> Result<Value, ExecutionFailure> {
    let repository = resolve_git_repository(arguments, roots, budget).await?;
    let message = required_str(arguments, "message")?;
    let paths = arguments
        .get("paths")
        .and_then(Value::as_array)
        .filter(|paths| !paths.is_empty() && paths.len() <= MACHINE_COMMIT_MAX_PATHS)
        .ok_or_else(|| {
            failure(
                FailureCategory::Input,
                "machine_argument_missing",
                format!("'paths' must name between 1 and {MACHINE_COMMIT_MAX_PATHS} files"),
                false,
            )
        })?
        .iter()
        .map(|value| {
            let raw = value.as_str().ok_or_else(|| {
                failure(
                    FailureCategory::Input,
                    "machine_argument_missing",
                    "Every commit path must be a string",
                    false,
                )
            })?;
            // Kept inside the repository by the same rule the read tier uses,
            // and re-checked against the write gate so a commit cannot stage
            // something Eevee would refuse to write.
            let relative = repository_relative_path(&repository, raw)?;
            refuse_mutation_path(&repository.join(&relative), roots)?;
            Ok(relative)
        })
        .collect::<Result<Vec<_>, ExecutionFailure>>()?;

    let repository_text = repository.display().to_string();
    let mut add = vec!["--no-pager", "-C", &repository_text, "add", "--"];
    add.extend(paths.iter().map(String::as_str));
    let staged = git(&add, budget).await?;
    if !staged.success {
        return Err(failure(
            FailureCategory::Dependency,
            "machine_git_commit_failed",
            format!("Could not stage: {}", bounded_text(&staged.stderr, 500)),
            false,
        ));
    }

    // `--only` with an explicit path list, so the commit contains exactly what
    // the owner saw and nothing that happened to be staged beforehand. Without
    // it, an unrelated `git add` from earlier in the day would ride along
    // inside an approval that never mentioned it.
    let mut commit = vec![
        "--no-pager",
        "-C",
        &repository_text,
        "commit",
        "--only",
        "-m",
        &message,
        "--",
    ];
    commit.extend(paths.iter().map(String::as_str));
    let committed = git(&commit, budget).await?;
    if !committed.success {
        return Err(failure(
            FailureCategory::Dependency,
            "machine_git_commit_failed",
            format!(
                "git commit failed: {}",
                bounded_text(
                    if committed.stderr.trim().is_empty() {
                        &committed.stdout
                    } else {
                        &committed.stderr
                    },
                    500
                )
            ),
            false,
        ));
    }

    let head = git(
        &["--no-pager", "-C", &repository_text, "rev-parse", "HEAD"],
        budget,
    )
    .await?;
    let branch = git(
        &[
            "--no-pager",
            "-C",
            &repository_text,
            "rev-parse",
            "--abbrev-ref",
            "HEAD",
        ],
        budget,
    )
    .await?;
    let commit_sha = head.stdout.trim().to_string();
    let (files_changed, insertions, deletions) = parse_commit_summary(&committed.stdout);

    Ok(json!({
        "status": "committed",
        "repository": repository_text,
        "commit_sha": commit_sha,
        "short_sha": commit_sha.chars().take(12).collect::<String>(),
        "branch": branch.stdout.trim(),
        "files_changed": files_changed,
        "insertions": insertions,
        "deletions": deletions,
    }))
}

/// `git commit` prints ` 3 files changed, 40 insertions(+), 8 deletions(-)`.
fn parse_commit_summary(output: &str) -> (u64, u64, u64) {
    let mut counts = (0, 0, 0);
    let Some(line) = output.lines().find(|line| line.contains("changed")) else {
        return counts;
    };
    for part in line.split(',') {
        let part = part.trim();
        let Some(number) = part
            .split_whitespace()
            .next()
            .and_then(|value| value.parse::<u64>().ok())
        else {
            continue;
        };
        if part.contains("changed") {
            counts.0 = number;
        } else if part.contains("insertion") {
            counts.1 = number;
        } else if part.contains("deletion") {
            counts.2 = number;
        }
    }
    counts
}

// ---------------------------------------------------------------------------
// 11. Push — the one that leaves the machine
// ---------------------------------------------------------------------------

async fn git_push(
    arguments: &Value,
    roots: &[PathBuf],
    budget: Duration,
) -> Result<Value, ExecutionFailure> {
    let repository = resolve_git_repository(arguments, roots, budget).await?;
    let remote = validated_name(&required_str(arguments, "remote")?, "remote")?;
    let branch = validated_name(&required_str(arguments, "branch")?, "branch")?;
    let set_upstream = argument_bool(arguments, "set_upstream", false);
    let repository_text = repository.display().to_string();

    let local = git(
        &["--no-pager", "-C", &repository_text, "rev-parse", &branch],
        budget,
    )
    .await?;
    if !local.success {
        return Err(failure(
            FailureCategory::Input,
            "machine_git_push_failed",
            format!("'{branch}' is not a branch in this repository"),
            false,
        ));
    }

    // A fully spelled-out refspec, not the bare branch name. `branch` is
    // already restricted to a name alphabet, but writing the refspec out means
    // there is no argument position here that a leading `+` could turn into a
    // force push or an empty source into a branch deletion — the two ways a
    // push argument stops meaning "publish my commits".
    let refspec = format!("refs/heads/{branch}:refs/heads/{branch}");
    let mut args = vec!["--no-pager", "-C", &repository_text, "push"];
    if set_upstream {
        args.push("--set-upstream");
    }
    args.extend(["--", &remote, &refspec]);
    let pushed = git(&args, budget).await?;
    if !pushed.success {
        return Err(failure(
            FailureCategory::Dependency,
            "machine_git_push_failed",
            format!("git push failed: {}", bounded_text(&pushed.stderr, 800)),
            false,
        ));
    }

    let combined = format!("{}{}", pushed.stdout, pushed.stderr);
    Ok(json!({
        "status": "pushed",
        "repository": repository_text,
        "remote": remote,
        "branch": branch,
        "local_sha": local.stdout.trim(),
        "up_to_date": combined.contains("Everything up-to-date"),
        "output": bounded_text(combined.trim(), MACHINE_GIT_MAX_OUTPUT_BYTES),
    }))
}

/// The repository argument, resolved and confirmed to be a work tree.
async fn resolve_git_repository(
    arguments: &Value,
    roots: &[PathBuf],
    budget: Duration,
) -> Result<PathBuf, ExecutionFailure> {
    let repository = resolve_mutation_path(
        &required_str(arguments, "repository")?,
        roots,
        "repository path",
    )?;
    if !repository.is_dir() {
        return Err(failure(
            FailureCategory::Input,
            "machine_path_not_a_directory",
            format!("'{}' is not a directory", repository.display()),
            false,
        ));
    }
    let repository_text = repository.display().to_string();
    let inside = git(
        &[
            "--no-pager",
            "-C",
            &repository_text,
            "rev-parse",
            "--is-inside-work-tree",
        ],
        budget,
    )
    .await?;
    if !inside.success || inside.stdout.trim() != "true" {
        return Err(failure(
            FailureCategory::Input,
            "machine_git_not_a_repository",
            format!("'{repository_text}' is not a git work tree"),
            false,
        ));
    }
    Ok(repository)
}

/// A git remote or branch *name* — never a URL and never a refspec.
///
/// A refspec is a small language with `+` for force and `:` for source/target,
/// and a URL would let a push send the owner's commits somewhere he has never
/// configured. This admits only the name alphabet, and nothing beginning with a
/// dash, so no argument here can become a flag.
fn validated_name(raw: &str, kind: &str) -> Result<String, ExecutionFailure> {
    let candidate = raw.trim();
    let acceptable = !candidate.is_empty()
        && candidate.len() <= 120
        && !candidate.starts_with('-')
        && !candidate.starts_with('.')
        && !candidate.contains("..")
        && candidate
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'/' | b'-'));
    if acceptable {
        Ok(candidate.to_string())
    } else {
        Err(failure(
            FailureCategory::Input,
            "machine_git_name_invalid",
            format!("'{raw}' is not a plain git {kind} name"),
            false,
        ))
    }
}

async fn git(args: &[&str], budget: Duration) -> Result<CommandOutput, ExecutionFailure> {
    run_command(
        "git",
        args,
        Some(&[("GIT_TERMINAL_PROMPT", "0")]),
        budget,
        "machine_git_failed",
    )
    .await
}

// ---------------------------------------------------------------------------
// Subprocess plumbing
// ---------------------------------------------------------------------------

pub(crate) struct CommandOutput {
    pub stdout: String,
    pub stderr: String,
    pub success: bool,
}

/// Run one fixed-argv command with a hard deadline and no shell.
///
/// `kill_on_drop` plus the timeout is what stops a wedged `git` from holding a
/// worker forever: the timeout drops the child, which kills it.
///
/// `pub(crate)` because the activity sampler's two probes need exactly this and
/// nothing else — a second copy would be a second place for the no-shell,
/// fixed-argv, always-deadlined rule to be got wrong.
pub(crate) async fn run_command(
    program: &str,
    args: &[&str],
    environment: Option<&[(&str, &str)]>,
    budget: Duration,
    failure_code: &str,
) -> Result<CommandOutput, ExecutionFailure> {
    let mut command = tokio::process::Command::new(program);
    command.args(args).kill_on_drop(true);
    if let Some(pairs) = environment {
        for (key, value) in pairs {
            command.env(key, value);
        }
    }
    let output = tokio::time::timeout(budget, command.output())
        .await
        .map_err(|_| {
            failure(
                FailureCategory::Timeout,
                "tool_timeout",
                format!("'{program}' did not finish within its budget"),
                true,
            )
        })?
        .map_err(|error| {
            failure(
                FailureCategory::Environment,
                failure_code,
                format!("Could not run '{program}': {error}"),
                true,
            )
        })?;
    Ok(CommandOutput {
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        success: output.status.success(),
    })
}

fn bounded_text(text: &str, maximum_bytes: usize) -> String {
    if text.len() <= maximum_bytes {
        return text.to_string();
    }
    let mut boundary = maximum_bytes;
    while boundary > 0 && !text.is_char_boundary(boundary) {
        boundary -= 1;
    }
    text[..boundary].to_string()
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

fn now_unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis().min(i64::MAX as u128) as i64)
        .unwrap_or_default()
}

/// Test doubles shared with `goal_tools`, which drives every available tool
/// through a real executor and so needs a machine-access context that records
/// without touching sqlite.
#[cfg(test)]
pub(crate) mod testing {
    use super::*;

    #[derive(Debug, Default)]
    pub(crate) struct RecordingAudit {
        pub entries: std::sync::Mutex<Vec<MachineAccessLogEntry>>,
    }

    impl MachineAccessAudit for RecordingAudit {
        fn record(&self, entry: MachineAccessLogEntry) {
            self.entries.lock().unwrap().push(entry);
        }
    }

    /// A context whose control directory holds no control file, so the switch
    /// resolves to its default: enabled.
    ///
    /// The one directory a mutation may touch is that same temp directory, so
    /// a test that drives the mutation tier can only ever change something the
    /// test itself created and deletes.
    pub(crate) fn recording_context(
        control_directory: PathBuf,
    ) -> (MachineAccessContext, Arc<RecordingAudit>) {
        let audit = Arc::new(RecordingAudit::default());
        // Canonical, because the executors compare canonical paths and on
        // macOS the temp directory reaches them through `/private`.
        let root = control_directory
            .canonicalize()
            .unwrap_or_else(|_| control_directory.clone());
        (
            MachineAccessContext {
                // Nothing under test here looks at a screen or a mailbox.
                vision: None,
                drive: None,
                browser_controller: None,
                browser_observations: None,
                login_credentials: None,
                surfaced_inbox_ids: None,
                control_directory,
                audit: audit.clone(),
                // An empty in-memory record rather than `None`, so the sweep in
                // `goal_tools` drives the activity executors through their real
                // logic instead of stopping at "this context keeps no record".
                activity: Some(Arc::new(
                    crate::screen_activity::testing::MemoryActivityHistory::default(),
                )),
                // Empty rather than `None`, for the same reason: the sweep must
                // drive the self-care executors through their real logic rather
                // than stopping at "this context keeps no record".
                care: Some(Arc::new(crate::self_care::testing::MemoryCareLog::default())),
                mutation_roots: vec![root],
                voiceprints: None,
            },
            audit,
        )
    }

    /// One invocation of a registered tool, built from the real descriptor so
    /// the arguments are schema-checked the way an executed one would be.
    pub(crate) fn probe_invocation(tool_id: &str, arguments: Value) -> ToolInvocation {
        use eevee_actions::{AttemptId, GoalId, InvocationId, StepId, ToolAction};

        let registry = eevee_runtime::ToolRegistry::eevee_defaults();
        let descriptor = registry.descriptor(tool_id).expect("a registered tool");
        let key = (descriptor.idempotency == eevee_actions::IdempotencyBehavior::Keyed)
            .then(|| "machine-access-probe-key".to_string());
        ToolInvocation {
            invocation_id: InvocationId::new("invocation-machine-probe").unwrap(),
            goal_id: GoalId::new("goal-machine-probe").unwrap(),
            step_id: StepId::new("step-machine-probe").unwrap(),
            attempt_id: AttemptId::new("attempt-machine-probe").unwrap(),
            action: ToolAction::from_descriptor(descriptor, arguments, key).unwrap(),
            context_fingerprint: "machine-context-v1".into(),
            requested_at_unix_ms: 1,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::testing::recording_context;
    use super::*;
    use eevee_actions::{
        AttemptId, GoalId, IdempotencyBehavior, InvocationId, StepId, ToolAction,
        ToolInvocationOutcome,
    };
    use eevee_runtime::ToolRegistry;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_TEMP: AtomicU64 = AtomicU64::new(1);

    fn temp_dir(tag: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "eevee-machine-access-{}-{}-{tag}",
            std::process::id(),
            NEXT_TEMP.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    fn invocation(registry: &ToolRegistry, tool_id: &str, arguments: Value) -> ToolInvocation {
        let descriptor = registry.descriptor(tool_id).unwrap();
        let key = (descriptor.idempotency == IdempotencyBehavior::Keyed)
            .then(|| "machine-access-key".into());
        ToolInvocation {
            invocation_id: InvocationId::new("invocation-machine-1").unwrap(),
            goal_id: GoalId::new("goal-machine-1").unwrap(),
            step_id: StepId::new("step-machine-1").unwrap(),
            attempt_id: AttemptId::new("attempt-machine-1").unwrap(),
            action: ToolAction::from_descriptor(descriptor, arguments, key).unwrap(),
            context_fingerprint: "machine-context-v1".into(),
            requested_at_unix_ms: 1,
        }
    }

    /// Runs the whole registered path — authorization, input schema, executor,
    /// output schema — rather than the executor alone, so every assertion below
    /// is also an assertion that the descriptor and the executor agree.
    async fn run(
        control_directory: &Path,
        tool_id: &str,
        arguments: Value,
    ) -> (
        eevee_actions::ToolInvocationReceipt,
        Arc<super::testing::RecordingAudit>,
    ) {
        let registry = ToolRegistry::eevee_defaults();
        let invocation = invocation(&registry, tool_id, arguments);
        let (machine_access, audit) = recording_context(control_directory.to_path_buf());
        let context = crate::goal_tools::GoalToolExecutionContext {
            artifact_root: control_directory.join("goal-artifacts"),
            runtime: crate::goal_tools::RuntimeInspection {
                runtime_status: "ready".into(),
                kernel_status: "ready".into(),
                application_state: "idle".into(),
            },
            authorization: None,
            hermes_connectivity: None,
            current_information: None,
            machine_access: Some(machine_access),
            memory_recall: None,
            reminders: None,
            // Nothing under test here reaches a calendar.
            calendar: None,
            outside_world: None,
            owner_profile: None,
            owner_text: None,
        };
        let receipt =
            crate::goal_tools::execute_registered_tool(&registry, &invocation, &context).await;
        (receipt, audit)
    }

    fn failure_code(receipt: &eevee_actions::ToolInvocationReceipt) -> String {
        receipt
            .failure
            .as_ref()
            .map(|failure| failure.code.clone())
            .unwrap_or_default()
    }

    // -- reading -----------------------------------------------------------

    #[tokio::test]
    async fn reads_a_text_file_and_records_the_read() {
        let root = temp_dir("read");
        let file = root.join("app.log");
        std::fs::write(&file, "first\nsecond\nthird\n").unwrap();

        let (receipt, audit) = run(
            &root,
            "eevee.machine.read_file",
            json!({"path": file.display().to_string()}),
        )
        .await;

        assert_eq!(
            receipt.outcome,
            ToolInvocationOutcome::Succeeded,
            "{:?}",
            receipt.failure
        );
        let output = receipt.output.unwrap();
        assert_eq!(output["content"], "first\nsecond\nthird\n");
        assert_eq!(output["lines_returned"], 3);
        assert_eq!(output["truncated"], false);
        assert_eq!(output["truncation_reason"], "none");

        let entries = audit.entries.lock().unwrap();
        assert_eq!(entries.len(), 1, "every invocation is written down");
        assert_eq!(entries[0].outcome, MachineAccessOutcome::Succeeded);
        assert!(entries[0].bytes_returned > 0);
        // The size of the read, never its content.
        assert!(!entries[0].arguments_json.contains("second"));
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn a_line_range_makes_a_large_log_usable_and_says_where_it_stopped() {
        let root = temp_dir("range");
        let file = root.join("big.log");
        let body = (1..=1_000)
            .map(|line| format!("line {line}"))
            .collect::<Vec<_>>()
            .join("\n");
        std::fs::write(&file, body).unwrap();

        let (receipt, _) = run(
            &root,
            "eevee.machine.read_file",
            json!({"path": file.display().to_string(), "start_line": 500, "line_count": 3}),
        )
        .await;

        let output = receipt.output.unwrap();
        assert_eq!(output["content"], "line 500\nline 501\nline 502\n");
        assert_eq!(output["first_line"], 500);
        assert_eq!(output["lines_returned"], 3);
        assert_eq!(output["truncated"], true);
        assert_eq!(output["truncation_reason"], "line_cap");
        let _ = std::fs::remove_dir_all(root);
    }

    /// The live failure from repair record
    /// `repair-4ada3a0b08e040f6911d12b85a39de28`, driven the whole way through:
    /// the model wrote `{"offset":"330"}` and the registry refused it with
    /// `input.offset is not allowed`.
    ///
    /// Validating is only half of it. This executor reads `start_line` by name
    /// with `as_u64`, so a call that was merely allowed through would have read
    /// from line 1 and handed back the top of the file as though it were the
    /// part that was asked for — a silent wrong answer, worse than the refusal.
    /// So the assertion is on the bytes: line 330 is what comes back.
    #[tokio::test]
    async fn the_offset_spelling_reaches_the_executor_and_reads_the_right_line() {
        let root = temp_dir("offset-alias");
        let file = root.join("agent.progress");
        let body = (1..=400)
            .map(|line| format!("line {line}"))
            .collect::<Vec<_>>()
            .join("\n");
        std::fs::write(&file, body).unwrap();

        let as_she_called_it =
            json!({"offset": "330", "path": file.display().to_string(), "limit": 2});
        let arguments = eevee_runtime::ToolRegistry::normalize_known_aliases(
            "eevee.machine.read_file",
            &as_she_called_it,
        );
        let (receipt, _) = run(&root, "eevee.machine.read_file", arguments).await;

        let output = receipt.output.expect("the read must succeed");
        assert_eq!(output["status"], "read");
        assert_eq!(output["content"], "line 330\nline 331\n");
        assert_eq!(output["first_line"], 330);
        let _ = std::fs::remove_dir_all(root);
    }

    /// Truncation is reported, not silent. A model that believed it had read a
    /// whole file when it had read the first quarter would draw a confident
    /// wrong conclusion, which is the failure mode this tier exists to avoid.
    #[tokio::test]
    async fn an_oversized_file_is_truncated_honestly_rather_than_refused() {
        let root = temp_dir("oversize");
        let file = root.join("huge.txt");
        std::fs::write(&file, "x".repeat(MACHINE_READ_MAX_BYTES + 4_096)).unwrap();

        let (receipt, _) = run(
            &root,
            "eevee.machine.read_file",
            json!({"path": file.display().to_string()}),
        )
        .await;

        let output = receipt.output.unwrap();
        assert_eq!(output["truncated"], true);
        assert_eq!(output["truncation_reason"], "byte_cap");
        assert_eq!(output["bytes_returned"], MACHINE_READ_MAX_BYTES);
        assert_eq!(output["file_bytes"], MACHINE_READ_MAX_BYTES + 4_096);
        let _ = std::fs::remove_dir_all(root);
    }

    // -- refusals ----------------------------------------------------------

    #[tokio::test]
    async fn credential_material_is_refused_by_name_and_the_refusal_is_recorded() {
        let root = temp_dir("secret");
        let file = root.join(".env");
        std::fs::write(&file, "STRIPE_SECRET_KEY=not-a-real-secret\n").unwrap();

        let (receipt, audit) = run(
            &root,
            "eevee.machine.read_file",
            json!({"path": file.display().to_string()}),
        )
        .await;

        assert_eq!(receipt.outcome, ToolInvocationOutcome::Failed);
        assert_eq!(failure_code(&receipt), "machine_secret_refused");
        assert!(receipt.output.is_none());
        let entries = audit.entries.lock().unwrap();
        assert_eq!(entries[0].outcome, MachineAccessOutcome::Refused);
        // Redacted in the record too: the log must not become the place the
        // credential path is written in clear.
        assert!(
            entries[0]
                .arguments_json
                .contains("credential-path redacted")
        );
        assert!(!entries[0].arguments_json.contains(".env"));
        let _ = std::fs::remove_dir_all(root);
    }

    /// Canonicalization is the load-bearing step: the policy is applied to the
    /// file that would actually be opened, not to the name used to ask for it.
    #[tokio::test]
    #[cfg(unix)]
    async fn a_symlink_cannot_launder_a_credential_path() {
        let root = temp_dir("symlink");
        let secret = root.join(".env");
        std::fs::write(&secret, "TOKEN=live\n").unwrap();
        let innocent = root.join("notes.txt");
        std::os::unix::fs::symlink(&secret, &innocent).unwrap();

        let (receipt, _) = run(
            &root,
            "eevee.machine.read_file",
            json!({"path": innocent.display().to_string()}),
        )
        .await;

        assert_eq!(failure_code(&receipt), "machine_secret_refused");
        let _ = std::fs::remove_dir_all(root);
    }

    /// A token store is refused by its CONTENT, whatever it is called.
    ///
    /// `~/.codex/auth.json` on this machine cleared every path rule — not a
    /// protected directory, not an exact name, extension `json`, valid UTF-8,
    /// no PEM armor — and one ungated `read_file` returned a live OAuth
    /// id_token, access_token and refresh_token into a context that also
    /// carries untrusted article text. Path lists are a list of names someone
    /// thought of; this is the check that does not depend on having thought of
    /// the name.
    #[tokio::test]
    async fn a_token_store_is_refused_by_its_contents_under_any_name() {
        let root = temp_dir("tokenstore");
        let file = root.join("harmless-notes.json");
        std::fs::write(
            &file,
            r#"{"auth_mode":"oauth","tokens":{"id_token":"eyJhbGciOi","access_token":"sk-live-x","refresh_token":"rt-y"}}"#,
        )
        .unwrap();

        let (receipt, _) = run(
            &root,
            "eevee.machine.read_file",
            json!({"path": file.display().to_string()}),
        )
        .await;

        assert_eq!(failure_code(&receipt), "machine_secret_refused");
    }

    /// An ordinary file that merely talks about tokens is still readable.
    #[tokio::test]
    async fn prose_about_credentials_is_not_mistaken_for_one() {
        let root = temp_dir("prose");
        let file = root.join("README.md");
        std::fs::write(
            &file,
            "Set your API key in the environment before running.\nThe access token is refreshed automatically.\n",
        )
        .unwrap();

        let (receipt, _) = run(
            &root,
            "eevee.machine.read_file",
            json!({"path": file.display().to_string()}),
        )
        .await;

        assert!(
            receipt.failure.is_none(),
            "ordinary prose was refused as a credential store",
        );
    }

    #[test]
    fn diff_headers_git_actually_emits_are_parsed_or_fail_closed() {
        // Plain: both halves recovered.
        assert_eq!(
            diff_header_paths("diff --git a/.env b/.env"),
            vec![".env".to_string(), ".env".to_string()],
        );
        // A path containing spaces. `split_whitespace` used to shear this into
        // "my", which matches no credential rule, and the section was kept
        // with the file's contents in it.
        assert_eq!(
            diff_header_paths("diff --git a/my secrets/.env b/my secrets/.env"),
            vec!["my secrets/.env".to_string(), "my secrets/.env".to_string()],
        );
        // Git quotes any path with a non-ASCII byte (core.quotePath, on by
        // default). Both strip_prefix calls used to fail, leaving an empty
        // vector — and `.any(..)` over empty is false, so the section was kept.
        let quoted = diff_header_paths(
            "diff --git \"a/D\\303\\251veloppement/.env\" \"b/D\\303\\251veloppement/.env\"",
        );
        assert_eq!(quoted.len(), 2);
        assert!(
            quoted[0].ends_with("/.env"),
            "quoted path lost its file: {quoted:?}"
        );
        // Anything unrecognisable resolves to a path no rule can clear, so a
        // header we cannot read refuses rather than reveals.
        assert_eq!(
            diff_header_paths("diff --git garbage"),
            vec![UNPARSEABLE_DIFF_PATH.to_string()],
        );
        assert_eq!(
            diff_header_paths("diff --git "),
            vec![UNPARSEABLE_DIFF_PATH.to_string()],
        );
    }

    #[tokio::test]
    async fn private_key_armor_is_refused_under_an_innocent_name() {
        let root = temp_dir("armor");
        let file = root.join("notes.txt");
        std::fs::write(
            &file,
            "-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXk=\n-----END OPENSSH PRIVATE KEY-----\n",
        )
        .unwrap();

        let (receipt, _) = run(
            &root,
            "eevee.machine.read_file",
            json!({"path": file.display().to_string()}),
        )
        .await;

        assert_eq!(failure_code(&receipt), "machine_secret_refused");
        assert!(
            receipt
                .failure
                .unwrap()
                .message
                .contains("private_key_content")
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn a_binary_file_is_refused_rather_than_returned_as_mojibake() {
        let root = temp_dir("binary");
        let file = root.join("payload.bin");
        std::fs::write(&file, [0x7f, b'E', b'L', b'F', 0x02, 0x00, 0x01]).unwrap();

        let (receipt, _) = run(
            &root,
            "eevee.machine.read_file",
            json!({"path": file.display().to_string()}),
        )
        .await;

        assert_eq!(failure_code(&receipt), "machine_binary_refused");
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn missing_and_relative_paths_fail_distinctly() {
        let root = temp_dir("missing");
        let (absent, _) = run(
            &root,
            "eevee.machine.read_file",
            json!({"path": root.join("nope.txt").display().to_string()}),
        )
        .await;
        assert_eq!(failure_code(&absent), "machine_path_not_found");

        let (relative, _) = run(
            &root,
            "eevee.machine.read_file",
            json!({"path": "relative/path.txt"}),
        )
        .await;
        assert_eq!(failure_code(&relative), "machine_path_not_absolute");
        let _ = std::fs::remove_dir_all(root);
    }

    // -- the kill switch ---------------------------------------------------

    /// One setting, checked by every executor, effective without a rebuild —
    /// and here, without even a restart: the file is read on each invocation.
    #[tokio::test]
    async fn the_kill_switch_stops_the_entire_tier() {
        let root = temp_dir("kill-switch");
        let readable = root.join("app.log");
        std::fs::write(&readable, "before\n").unwrap();

        // Enabled by default.
        let (allowed, _) = run(
            &root,
            "eevee.machine.read_file",
            json!({"path": readable.display().to_string()}),
        )
        .await;
        assert_eq!(allowed.outcome, ToolInvocationOutcome::Succeeded);

        std::fs::write(
            root.join(MACHINE_ACCESS_CONTROL_FILE),
            r#"{"enabled": false}"#,
        )
        .unwrap();

        let probes = [
            (
                "eevee.machine.read_file",
                json!({"path": readable.display().to_string()}),
            ),
            (
                "eevee.machine.search_files",
                json!({"pattern": "before", "root": root.display().to_string()}),
            ),
            (
                "eevee.machine.list_directory",
                json!({"path": root.display().to_string()}),
            ),
            ("eevee.machine.list_processes", json!({"max_results": 1})),
            ("eevee.machine.memory_pressure", json!({})),
            // The two newest members of the tier, and the two that most need
            // the switch to reach them: one reads what is on his screen, the
            // other reads his correspondence. Both are refused *before* they
            // capture or query anything, which is why they appear here rather
            // than being trusted to check the switch themselves.
            (
                "eevee.machine.look_at_screen",
                json!({"question": "what is this?", "scope": "window"}),
            ),
            ("eevee.inbox.triage", json!({})),
            (
                "eevee.machine.git_history",
                json!({"subcommand": "status", "repository": root.display().to_string()}),
            ),
        ];
        for (tool_id, arguments) in probes {
            let (receipt, audit) = run(&root, tool_id, arguments).await;
            assert_eq!(receipt.outcome, ToolInvocationOutcome::Failed, "{tool_id}");
            assert_eq!(
                failure_code(&receipt),
                "machine_access_disabled",
                "{tool_id}"
            );
            assert!(receipt.output.is_none(), "{tool_id}");
            let entries = audit.entries.lock().unwrap();
            assert_eq!(
                entries[0].outcome,
                MachineAccessOutcome::Refused,
                "{tool_id}"
            );
        }

        // And back on again, live, with no restart in between.
        std::fs::write(
            root.join(MACHINE_ACCESS_CONTROL_FILE),
            r#"{"enabled": true}"#,
        )
        .unwrap();
        let (restored, _) = run(
            &root,
            "eevee.machine.read_file",
            json!({"path": readable.display().to_string()}),
        )
        .await;
        assert_eq!(restored.outcome, ToolInvocationOutcome::Succeeded);
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn a_context_that_cannot_record_refuses_to_read_at_all() {
        let registry = ToolRegistry::eevee_defaults();
        let root = temp_dir("no-audit");
        let invocation = invocation(
            &registry,
            "eevee.machine.list_processes",
            json!({"max_results": 1}),
        );
        let context = crate::goal_tools::GoalToolExecutionContext {
            artifact_root: root.clone(),
            runtime: crate::goal_tools::RuntimeInspection {
                runtime_status: "ready".into(),
                kernel_status: "ready".into(),
                application_state: "idle".into(),
            },
            authorization: None,
            hermes_connectivity: None,
            current_information: None,
            machine_access: None,
            memory_recall: None,
            reminders: None,
            // Nothing under test here reaches a calendar.
            calendar: None,
            outside_world: None,
            owner_profile: None,
            owner_text: None,
        };
        let receipt =
            crate::goal_tools::execute_registered_tool(&registry, &invocation, &context).await;
        assert_eq!(failure_code(&receipt), "machine_access_context_missing");
        let _ = std::fs::remove_dir_all(root);
    }

    // -- the audit log, for real -------------------------------------------

    /// The recorder above proves the executor calls the sink. This proves the
    /// sink the app actually installs puts rows in the database.
    #[tokio::test]
    async fn invocations_land_in_the_durable_append_only_log() {
        let root = temp_dir("durable-audit");
        let database = root.join("runtime.sqlite3");
        let file = root.join("app.log");
        std::fs::write(&file, "durable\n").unwrap();

        let (handle, writer) = eevee_db::spawn_machine_access_log_writer(database.clone()).unwrap();
        let registry = ToolRegistry::eevee_defaults();
        let context = crate::goal_tools::GoalToolExecutionContext {
            artifact_root: root.join("goal-artifacts"),
            runtime: crate::goal_tools::RuntimeInspection {
                runtime_status: "ready".into(),
                kernel_status: "ready".into(),
                application_state: "idle".into(),
            },
            authorization: None,
            hermes_connectivity: None,
            current_information: None,
            machine_access: Some(MachineAccessContext {
                vision: None,
                drive: None,
                browser_controller: None,
                browser_observations: None,
                login_credentials: None,
                surfaced_inbox_ids: None,
                control_directory: root.clone(),
                audit: Arc::new(handle.clone()),
                // This test is about the durable audit trail of file reads, and
                // nothing it drives touches the activity or care records.
                activity: None,
                care: None,
                mutation_roots: vec![root.clone()],
                voiceprints: None,
            }),
            memory_recall: None,
            reminders: None,
            // Nothing under test here reaches a calendar.
            calendar: None,
            outside_world: None,
            owner_profile: None,
            owner_text: None,
        };

        for arguments in [
            json!({"path": file.display().to_string()}),
            json!({"path": root.join(".env").display().to_string()}),
        ] {
            let invocation = invocation(&registry, "eevee.machine.read_file", arguments);
            let _ =
                crate::goal_tools::execute_registered_tool(&registry, &invocation, &context).await;
        }

        drop(context);
        drop(handle);
        writer.join().unwrap();

        let log = eevee_db::MachineAccessLog::new(&database);
        let rows = log.recent(10).unwrap();
        assert_eq!(rows.len(), 2);
        assert!(
            rows.iter()
                .all(|row| row.tool_id == "eevee.machine.read_file")
        );
        assert!(rows.iter().any(|row| row.outcome == "succeeded"));
        // The missing `.env` refuses on its name before it is ever opened, so
        // the refusal is recorded even though the file does not exist.
        let refusals = log.refusals(10).unwrap();
        assert_eq!(refusals.len(), 1);
        assert_eq!(
            refusals[0].failure_code.as_deref(),
            Some("machine_secret_refused")
        );
        assert!(!refusals[0].arguments_json.contains(".env"));
        let _ = std::fs::remove_dir_all(root);
    }

    // -- search, listing, processes, memory --------------------------------

    #[tokio::test]
    async fn search_returns_file_line_text_and_skips_credential_files() {
        let root = temp_dir("search");
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(
            root.join("src/lib.rs"),
            "fn main() {}\nlet needle = 1;\nlet other = 2;\n",
        )
        .unwrap();
        std::fs::write(root.join("notes.md"), "needle in markdown\n").unwrap();
        std::fs::write(root.join(".env"), "needle=secret\n").unwrap();

        let (receipt, _) = run(
            &root,
            "eevee.machine.search_files",
            json!({"pattern": "needle", "root": root.display().to_string()}),
        )
        .await;
        let output = receipt.output.clone().unwrap();
        assert_eq!(output["status"], "searched");
        assert_eq!(output["match_count"], 2, "{output:?}");
        assert_eq!(output["files_skipped_credential"], 1);
        let matches = output["matches"].as_array().unwrap();
        assert!(matches.iter().any(|entry| {
            entry["path"].as_str().unwrap().ends_with("lib.rs") && entry["line"] == 2
        }));
        assert!(
            !serde_json::to_string(&output).unwrap().contains("secret"),
            "a credential file must not reach the results"
        );

        // A glob narrows it, and `literal` turns regex metacharacters off.
        let (globbed, _) = run(
            &root,
            "eevee.machine.search_files",
            json!({
                "pattern": "needle",
                "root": root.display().to_string(),
                "glob": "*.rs",
            }),
        )
        .await;
        assert_eq!(globbed.output.unwrap()["match_count"], 1);

        let (literal, _) = run(
            &root,
            "eevee.machine.search_files",
            json!({
                "pattern": "fn main() {}",
                "root": root.display().to_string(),
                "literal": true,
            }),
        )
        .await;
        assert_eq!(literal.output.unwrap()["match_count"], 1);

        let (invalid, _) = run(
            &root,
            "eevee.machine.search_files",
            json!({"pattern": "fn main() {}", "root": root.display().to_string()}),
        )
        .await;
        assert_eq!(failure_code(&invalid), "machine_pattern_invalid");
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn listing_reports_sizes_times_and_flags_credential_entries() {
        let root = temp_dir("list");
        std::fs::write(root.join("a.txt"), "12345").unwrap();
        std::fs::create_dir_all(root.join("nested")).unwrap();
        std::fs::write(root.join(".env"), "TOKEN=1").unwrap();

        let (receipt, _) = run(
            &root,
            "eevee.machine.list_directory",
            json!({"path": root.display().to_string(), "include_hidden": true}),
        )
        .await;
        let output = receipt.output.unwrap();
        let entries = output["entries"].as_array().unwrap();
        let file = entries
            .iter()
            .find(|entry| entry["name"] == "a.txt")
            .unwrap();
        assert_eq!(file["kind"], "file");
        assert_eq!(file["bytes"], 5);
        assert!(file["modified_unix_ms"].as_u64().unwrap() > 0);
        assert_eq!(file["credential_protected"], false);
        assert_eq!(
            entries
                .iter()
                .find(|entry| entry["name"] == "nested")
                .unwrap()["kind"],
            "directory"
        );
        assert_eq!(
            entries
                .iter()
                .find(|entry| entry["name"] == ".env")
                .unwrap()["credential_protected"],
            true
        );

        // Hidden entries are omitted by default.
        let (visible, _) = run(
            &root,
            "eevee.machine.list_directory",
            json!({"path": root.display().to_string()}),
        )
        .await;
        assert!(
            !visible.output.unwrap()["entries"]
                .as_array()
                .unwrap()
                .iter()
                .any(|entry| entry["name"] == ".env")
        );
        let _ = std::fs::remove_dir_all(root);
    }

    /// The one that would have found the 19.5 GB python3.11: the process that
    /// runs this test must appear, with its memory legible.
    #[tokio::test]
    async fn processes_are_listed_with_memory_that_is_obvious_at_a_glance() {
        let root = temp_dir("processes");
        let (receipt, _) = run(&root, "eevee.machine.list_processes", json!({})).await;
        assert_eq!(
            receipt.outcome,
            ToolInvocationOutcome::Succeeded,
            "{:?}",
            receipt.failure
        );
        let output = receipt.output.unwrap();
        let processes = output["processes"].as_array().unwrap();
        assert!(!processes.is_empty());
        let first = &processes[0];
        assert!(first["pid"].as_u64().unwrap() > 0);
        assert!(first["resident_bytes"].as_u64().is_some());
        assert!(first["resident_memory"].as_str().unwrap().contains(' '));
        assert!(!output["largest_command"].as_str().unwrap().is_empty());
        assert!(output["largest_resident_human"].as_str().unwrap().len() > 2);
        // Memory-descending by default, so the runaway is the first line.
        let sorted = processes
            .windows(2)
            .all(|pair| pair[0]["resident_bytes"].as_u64() >= pair[1]["resident_bytes"].as_u64());
        assert!(sorted, "the default order must put the largest first");

        // A name filter narrows it without ever reaching `ps` as an argument.
        let (filtered, _) = run(
            &root,
            "eevee.machine.list_processes",
            json!({"name_contains": "eevee-desktop"}),
        )
        .await;
        let filtered = filtered.output.unwrap();
        assert!(
            filtered["processes"]
                .as_array()
                .unwrap()
                .iter()
                .all(|process| process["command"]
                    .as_str()
                    .unwrap()
                    .to_ascii_lowercase()
                    .contains("eevee-desktop"))
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    #[cfg(target_os = "macos")]
    async fn memory_pressure_reports_real_totals_and_swap() {
        let root = temp_dir("memory");
        let (receipt, _) = run(&root, "eevee.machine.memory_pressure", json!({})).await;
        assert_eq!(
            receipt.outcome,
            ToolInvocationOutcome::Succeeded,
            "{:?}",
            receipt.failure
        );
        let output = receipt.output.unwrap();
        assert!(output["total_bytes"].as_u64().unwrap() > 1_000_000_000);
        assert!(output["page_size_bytes"].as_u64().unwrap() >= 4_096);
        assert!(output["free_percent"].as_f64().unwrap() >= 0.0);
        assert!(output["total_human"].as_str().unwrap().contains("GB"));
        assert!(
            ["normal", "warning", "critical"].contains(&output["pressure_level"].as_str().unwrap())
        );
        assert!(["kernel", "derived"].contains(&output["pressure_source"].as_str().unwrap()));
        let _ = std::fs::remove_dir_all(root);
    }

    // -- git ---------------------------------------------------------------

    /// A throwaway repository, so the assertions are about git's real output
    /// rather than a fixture that could drift from it.
    fn seeded_repository(root: &Path) -> bool {
        let git = |args: &[&str]| {
            std::process::Command::new("git")
                .current_dir(root)
                .args(args)
                .output()
                .map(|output| output.status.success())
                .unwrap_or(false)
        };
        if !git(&["init", "--quiet"]) {
            return false;
        }
        std::fs::write(root.join("lib.rs"), "fn added() {}\n").unwrap();
        std::fs::write(root.join(".env"), "STRIPE_SECRET_KEY=not-a-real-secret\n").unwrap();
        git(&["add", "-A"])
            && git(&[
                "-c",
                "user.email=test@example.com",
                "-c",
                "user.name=Eevee Test",
                "commit",
                "--quiet",
                "-m",
                "seed",
            ])
    }

    #[tokio::test]
    async fn git_history_reads_status_and_log_without_writing() {
        let root = temp_dir("git");
        if !seeded_repository(&root) {
            eprintln!("[test] git is unavailable; skipping git history coverage");
            return;
        }
        let repository = root.display().to_string();

        let (status, _) = run(
            &root,
            "eevee.machine.git_history",
            json!({"subcommand": "status", "repository": repository}),
        )
        .await;
        assert_eq!(
            status.outcome,
            ToolInvocationOutcome::Succeeded,
            "{:?}",
            status.failure
        );
        assert!(
            status.output.unwrap()["output"]
                .as_str()
                .unwrap()
                .contains("##")
        );

        let (log, _) = run(
            &root,
            "eevee.machine.git_history",
            json!({"subcommand": "log", "repository": repository, "max_count": 5}),
        )
        .await;
        assert!(
            log.output.unwrap()["output"]
                .as_str()
                .unwrap()
                .contains("seed")
        );

        // A validated revision reaches git as a revision; a flag never does.
        let (hostile, _) = run(
            &root,
            "eevee.machine.git_history",
            json!({
                "subcommand": "log",
                "repository": repository,
                "revision": "--output=/tmp/eevee-should-not-exist",
            }),
        )
        .await;
        assert_eq!(failure_code(&hostile), "machine_revision_invalid");
        assert!(!Path::new("/tmp/eevee-should-not-exist").exists());
        let _ = std::fs::remove_dir_all(root);
    }

    /// Replay the exact argument shape from repair record
    /// `repair-dfaa919a8b9c4da48a414dc8fb6887db` through normalization,
    /// registry validation, and the real git executor.
    #[tokio::test]
    async fn git_history_legacy_spelling_reaches_git_and_filters_by_path() {
        let root = temp_dir("git-alias");
        if !seeded_repository(&root) {
            eprintln!("[test] git is unavailable; skipping git alias coverage");
            return;
        }
        std::fs::create_dir_all(root.join("apps/rankforge/rf")).unwrap();
        std::fs::write(root.join("apps/rankforge/rf/rights.py"), "RIGHTS = {}\n").unwrap();
        let git = |args: &[&str]| {
            std::process::Command::new("git")
                .current_dir(&root)
                .args(args)
                .output()
                .unwrap()
                .status
                .success()
        };
        assert!(git(&["add", "-A"]));
        assert!(git(&[
            "-c",
            "user.email=test@example.com",
            "-c",
            "user.name=Eevee Test",
            "commit",
            "--quiet",
            "-m",
            "rights table",
        ]));

        let live_arguments = json!({
            "args": "[\"-n\", \"10\", \"--\", \"apps/rankforge/rf/rights.py\"]",
            "mode": "log",
            "repo_path": root.display().to_string(),
        });
        let arguments = eevee_runtime::ToolRegistry::normalize_known_aliases(
            "eevee.machine.git_history",
            &live_arguments,
        );
        let registry = ToolRegistry::eevee_defaults();
        registry
            .validate_input("eevee.machine.git_history", &arguments)
            .expect("the exact live argument shape must validate after normalization");
        let (receipt, _) = run(&root, "eevee.machine.git_history", arguments).await;

        assert_eq!(receipt.outcome, ToolInvocationOutcome::Succeeded);
        let output = receipt.output.expect("the log must be read");
        assert_eq!(output["status"], "read");
        let body = output["output"].as_str().unwrap();
        assert!(body.contains("rights table"), "{body}");
        assert!(
            !body.contains("seed"),
            "the path filter must reach git: {body}"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    /// git is the one read tool that can hand back the *contents* of a
    /// credential file, because a committed `.env` shows up in a diff. The
    /// section is dropped and the withholding is stated.
    #[tokio::test]
    async fn a_diff_never_carries_a_committed_secret_back() {
        let root = temp_dir("git-diff");
        if !seeded_repository(&root) {
            eprintln!("[test] git is unavailable; skipping git diff redaction coverage");
            return;
        }
        std::fs::write(root.join("lib.rs"), "fn added() {}\nfn changed() {}\n").unwrap();
        std::fs::write(root.join(".env"), "STRIPE_SECRET_KEY=sk_live_rotated\n").unwrap();

        let (receipt, _) = run(
            &root,
            "eevee.machine.git_history",
            json!({"subcommand": "diff", "repository": root.display().to_string()}),
        )
        .await;
        let output = receipt.output.unwrap();
        let body = output["output"].as_str().unwrap();
        assert!(body.contains("fn changed()"));
        assert!(!body.contains("sk_live_rotated"));
        assert_eq!(output["sections_redacted"], 1);
        assert!(body.contains("withheld"));

        // And blaming it directly is refused outright.
        let (blame, _) = run(
            &root,
            "eevee.machine.git_history",
            json!({
                "subcommand": "blame",
                "repository": root.display().to_string(),
                "path": ".env",
            }),
        )
        .await;
        assert_eq!(failure_code(&blame), "machine_secret_refused");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn glob_matches_only_star_and_question_mark() {
        assert!(glob_matches("*.rs", "lib.rs"));
        assert!(glob_matches("*.rs", ".rs"));
        assert!(!glob_matches("*.rs", "lib.rss"));
        assert!(glob_matches("lib.?s", "lib.rs"));
        assert!(glob_matches("*", "anything"));
        assert!(glob_matches("a*b*c", "azzbzzc"));
        assert!(!glob_matches("a*b*c", "azzbzz"));
        assert!(glob_matches("Cargo.toml", "Cargo.toml"));
        assert!(!glob_matches("Cargo.toml", "Cargo.lock"));
    }

    #[test]
    fn a_git_revision_can_never_become_a_flag() {
        assert_eq!(validated_revision("HEAD~3").unwrap(), "HEAD~3");
        assert_eq!(
            validated_revision("main..feature").unwrap(),
            "main..feature"
        );
        assert_eq!(validated_revision("HEAD@{2}").unwrap(), "HEAD@{2}");
        for hostile in [
            "--upload-pack=curl evil.example",
            "-c core.pager=sh",
            "HEAD; rm -rf /",
            "HEAD $(whoami)",
            "HEAD`id`",
            "--exec=sh",
        ] {
            assert_eq!(
                validated_revision(hostile).unwrap_err().code,
                "machine_revision_invalid",
                "{hostile}"
            );
        }
    }

    #[test]
    fn elapsed_time_parses_every_ps_shape() {
        assert_eq!(parse_elapsed_seconds("12"), 12);
        assert_eq!(parse_elapsed_seconds("01:30"), 90);
        assert_eq!(parse_elapsed_seconds("02:00:00"), 7_200);
        assert_eq!(parse_elapsed_seconds("3-04:00:00"), 273_600);
    }

    #[test]
    fn a_runaway_process_line_parses_into_legible_memory() {
        let row = parse_process_line(
            "  4271   1 20447232  99.4 05:12:33 /opt/homebrew/bin/python3.11 train.py",
        )
        .unwrap();
        assert_eq!(row.pid, 4271);
        assert_eq!(row.resident_bytes, 20_937_965_568);
        assert_eq!(human_bytes(row.resident_bytes), "19.5 GB");
        assert!((row.cpu_percent - 99.4).abs() < f64::EPSILON);
        assert_eq!(row.elapsed_seconds, 18_753);
        assert!(row.command.contains("python3.11"));
    }

    #[test]
    fn vm_stat_and_swapusage_parse() {
        let vm_stat = "Mach Virtual Memory Statistics: (page size of 16384 bytes)\n\
             Pages free:                               12345.\n\
             Pages inactive:                           2000.\n\
             Pages wired down:                         500.\n";
        assert_eq!(vm_stat_page_size(vm_stat), Some(16_384));
        assert_eq!(vm_stat_pages(vm_stat, "Pages free"), Some(12_345));
        assert_eq!(vm_stat_pages(vm_stat, "Pages wired down"), Some(500));
        assert_eq!(vm_stat_pages(vm_stat, "Pages absent"), None);

        let swap = "total = 2048.00M  used = 1024.00M  free = 1024.00M  (encrypted)";
        assert_eq!(swap_field(swap, "total"), Some(2_147_483_648));
        assert_eq!(swap_field(swap, "used"), Some(1_073_741_824));
    }

    #[test]
    fn derived_pressure_escalates_on_free_memory_and_swap() {
        assert_eq!(derived_pressure(45.0, 0.0), "normal");
        assert_eq!(derived_pressure(12.0, 0.0), "warning");
        assert_eq!(derived_pressure(40.0, 60.0), "warning");
        assert_eq!(derived_pressure(2.0, 0.0), "critical");
        assert_eq!(derived_pressure(40.0, 90.0), "critical");
    }

    /// A committed `.env` is the one way git hands back secret *contents*, and
    /// the name rules cannot stop git from producing it — so the section is
    /// dropped afterwards, counted, and the withholding is stated in the body.
    #[test]
    fn a_diff_touching_credential_material_loses_that_section_only() {
        let diff = "diff --git a/src/lib.rs b/src/lib.rs\n\
             index 111..222 100644\n\
             +fn added() {}\n\
             diff --git a/.env b/.env\n\
             index 333..444 100644\n\
             +STRIPE_SECRET_KEY=not-a-real-secret\n\
             diff --git a/README.md b/README.md\n\
             +docs\n";
        let (kept, redacted) = redact_diff_sections(diff, Path::new("/repo"));
        assert_eq!(redacted, 1);
        assert!(!kept.contains("not-a-real-secret"));
        assert!(!kept.contains("STRIPE_SECRET_KEY"));
        assert!(kept.contains("fn added()"));
        assert!(kept.contains("docs"));
        assert!(kept.contains("1 diff section(s) withheld"));
    }

    #[test]
    fn bounded_text_never_splits_a_character() {
        let text = "aéb";
        assert_eq!(bounded_text(text, 2), "a");
        assert_eq!(bounded_text(text, 3), "aé");
        assert_eq!(bounded_text(text, 99), "aéb");
    }

    // -- the gated mutation tier -------------------------------------------

    /// The approval a real owner decision would produce for this exact action.
    fn authorization_for(invocation: &ToolInvocation) -> BoundActionAuthorization {
        BoundActionAuthorization {
            approval_id: "approval-1".into(),
            action_signature: invocation.action.signature().unwrap(),
            action_digest: "bound-action-digest".into(),
            idempotency_key: invocation
                .action
                .idempotency_key
                .clone()
                .unwrap_or_else(|| invocation.invocation_id.to_string()),
        }
    }

    /// Drive a mutation with an authorization, through the same registry-backed
    /// wrapper the reads use, so every assertion is also an assertion that the
    /// descriptor's output schema admits what the executor returned.
    async fn run_with(
        control_directory: &Path,
        tool_id: &str,
        arguments: Value,
        authorization: impl Fn(&ToolInvocation) -> Option<BoundActionAuthorization>,
    ) -> (
        eevee_actions::ToolInvocationReceipt,
        Arc<super::testing::RecordingAudit>,
    ) {
        let registry = ToolRegistry::eevee_defaults();
        let invocation = invocation(&registry, tool_id, arguments);
        let (machine_access, audit) = recording_context(control_directory.to_path_buf());
        let context = crate::goal_tools::GoalToolExecutionContext {
            artifact_root: control_directory.join("goal-artifacts"),
            runtime: crate::goal_tools::RuntimeInspection {
                runtime_status: "ready".into(),
                kernel_status: "ready".into(),
                application_state: "idle".into(),
            },
            authorization: authorization(&invocation),
            hermes_connectivity: None,
            current_information: None,
            machine_access: Some(machine_access),
            memory_recall: None,
            reminders: None,
            // Nothing under test here reaches a calendar.
            calendar: None,
            outside_world: None,
            owner_profile: None,
            owner_text: None,
        };
        let receipt =
            crate::goal_tools::execute_registered_tool(&registry, &invocation, &context).await;
        (receipt, audit)
    }

    async fn run_approved(
        control_directory: &Path,
        tool_id: &str,
        arguments: Value,
    ) -> (
        eevee_actions::ToolInvocationReceipt,
        Arc<super::testing::RecordingAudit>,
    ) {
        run_with(control_directory, tool_id, arguments, |invocation| {
            Some(authorization_for(invocation))
        })
        .await
    }

    /// The property the tier rests on now runs along the owner's line, not the
    /// mutation boundary: what leaves the machine (a push) cannot run without
    /// his approval bound to it, and what stays on the machine (a write) runs
    /// without asking and lands in the record.
    /// PARKED, not deleted: this exercises the approval gate through a
    /// confirm-set tool, and the confirm set no longer contains one that is
    /// registered.
    ///
    /// The owner narrowed it to money and credentials — "she should not be
    /// blocked from absolutely ANYTHING besides those things" — and no
    /// registered tool spends or handles secrets today, so the gate this
    /// asserts is genuinely unreachable in production rather than broken. The
    /// gate itself is still pinned, at the only place the rule lives, by
    /// `eevee_actions::reversal::tests::only_money_and_credentials_wait_for_his_word`.
    ///
    /// Re-enable this — do not rewrite it — the moment a payment or keychain
    /// tool is registered. It is the coverage that says an approval for one
    /// action cannot be spent on another, and that property has not changed.
    #[ignore = "no registered tool is in the confirm set; re-enable with the first money/credential tool"]
    #[tokio::test]
    async fn no_mutation_runs_without_an_approval_bound_to_it() {
        let root = temp_dir("unapproved");

        // The confirm set: refused outright without a bound approval.
        let (receipt, _) = run_with(
            &root,
            "eevee.machine.git_push",
            json!({
                "repository": root.display().to_string(),
                "remote": "origin",
                "branch": "main",
            }),
            |_| None,
        )
        .await;
        assert_eq!(receipt.outcome, ToolInvocationOutcome::Failed);
        // The generic wrapper refuses first, which is why this is the code that
        // surfaces. The executor's own refusal behind it is proved separately
        // by `the_executor_refuses_on_its_own_without_the_wrapper`.
        assert_eq!(failure_code(&receipt), "approval_required_or_mismatched");

        // And the other side of his line: a local write is hers to make, no
        // approval attached, and it really lands on disk.
        let target = root.join("created.txt");
        let (receipt, audit) = run_with(
            &root,
            "eevee.machine.write_file",
            json!({
                "path": target.display().to_string(),
                "mode": "create",
                "content": "written without a card",
            }),
            |_| None,
        )
        .await;
        assert_eq!(receipt.outcome, ToolInvocationOutcome::Succeeded);
        assert!(target.exists(), "an approval-free write must actually run");
        assert!(
            !audit.entries.lock().unwrap().is_empty(),
            "acting without asking still means recording"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    /// One approval authorizes one action, and the binding is what says which.
    ///
    /// This is the replay case in its most concrete form: a real approval for a
    /// real write, presented alongside a *different* write. Nothing about the
    /// approval is invalid — it simply is not about this action, and that is
    /// enough.
    /// PARKED, not deleted: this exercises the approval gate through a
    /// confirm-set tool, and the confirm set no longer contains one that is
    /// registered.
    ///
    /// The owner narrowed it to money and credentials — "she should not be
    /// blocked from absolutely ANYTHING besides those things" — and no
    /// registered tool spends or handles secrets today, so the gate this
    /// asserts is genuinely unreachable in production rather than broken. The
    /// gate itself is still pinned, at the only place the rule lives, by
    /// `eevee_actions::reversal::tests::only_money_and_credentials_wait_for_his_word`.
    ///
    /// Re-enable this — do not rewrite it — the moment a payment or keychain
    /// tool is registered. It is the coverage that says an approval for one
    /// action cannot be spent on another, and that property has not changed.
    #[ignore = "no registered tool is in the confirm set; re-enable with the first money/credential tool"]
    #[tokio::test]
    async fn an_approval_for_one_action_cannot_be_spent_on_another() {
        let root = temp_dir("mismatched");
        let registry = ToolRegistry::eevee_defaults();

        // The owner approved pushing `main`.
        let honest = invocation(
            &registry,
            "eevee.machine.git_push",
            json!({
                "repository": root.display().to_string(),
                "remote": "origin",
                "branch": "main",
            }),
        );
        let authorization = authorization_for(&honest);

        // Presented alongside a push of a different branch.
        let (receipt, _) = run_with(
            &root,
            "eevee.machine.git_push",
            json!({
                "repository": root.display().to_string(),
                "remote": "origin",
                "branch": "release",
            }),
            |_| Some(authorization.clone()),
        )
        .await;

        assert_eq!(receipt.outcome, ToolInvocationOutcome::Failed);
        assert_eq!(failure_code(&receipt), "approval_required_or_mismatched");
        let _ = std::fs::remove_dir_all(root);
    }

    /// The same approval, presented for a second invocation of the same action.
    ///
    /// The kernel consumes a single-use approval when the receipt is recorded,
    /// so a true replay dies there. This pins the executor's own half: the
    /// binding names one invocation's idempotency key, and an authorization
    /// carrying a different one does not authorize this call even though every
    /// argument matches.
    /// PARKED, not deleted: this exercises the approval gate through a
    /// confirm-set tool, and the confirm set no longer contains one that is
    /// registered.
    ///
    /// The owner narrowed it to money and credentials — "she should not be
    /// blocked from absolutely ANYTHING besides those things" — and no
    /// registered tool spends or handles secrets today, so the gate this
    /// asserts is genuinely unreachable in production rather than broken. The
    /// gate itself is still pinned, at the only place the rule lives, by
    /// `eevee_actions::reversal::tests::only_money_and_credentials_wait_for_his_word`.
    ///
    /// Re-enable this — do not rewrite it — the moment a payment or keychain
    /// tool is registered. It is the coverage that says an approval for one
    /// action cannot be spent on another, and that property has not changed.
    #[ignore = "no registered tool is in the confirm set; re-enable with the first money/credential tool"]
    #[tokio::test]
    async fn an_approval_bound_to_another_invocation_is_not_reusable() {
        let root = temp_dir("replay");
        let arguments = json!({
            "repository": root.display().to_string(),
            "remote": "origin",
            "branch": "main",
        });

        let (receipt, _) = run_with(&root, "eevee.machine.git_push", arguments, |invocation| {
            Some(BoundActionAuthorization {
                idempotency_key: "a-different-invocations-key".into(),
                ..authorization_for(invocation)
            })
        })
        .await;

        assert_eq!(receipt.outcome, ToolInvocationOutcome::Failed);
        assert_eq!(failure_code(&receipt), "approval_required_or_mismatched");
        let _ = std::fs::remove_dir_all(root);
    }

    /// The executor does not delegate the question of whether it may run.
    ///
    /// The tests above go through `execute_registered_tool`, whose own gate
    /// answers first. This calls the machine-access entry point directly, which
    /// is the shape a future caller that skipped the wrapper would have, and
    /// proves the refusal is still there for the things that still need it.
    ///
    /// The tool under test has changed twice, each time because the owner moved
    /// his line. It was `write_file` when every mutation demanded a bound
    /// approval. It became `git_push` when the set shrank to what leaves the
    /// machine. It is now a spend, because the set shrank again — to money and
    /// credentials only, on his instruction: "she should not be blocked from
    /// absolutely ANYTHING besides those things."
    ///
    /// A push is hers now, so asserting a refusal there would pin the very
    /// behaviour he asked to have removed. What is still worth proving is that
    /// the executor does not DELEGATE the question: whatever is in the confirm
    /// set is refused here, at the last gate, even by a caller that skipped the
    /// wrapper.
    #[tokio::test]
    async fn the_executor_refuses_on_its_own_without_the_wrapper() {
        let root = temp_dir("direct");
        let registry = ToolRegistry::eevee_defaults();
        // A confirm-set tool id, asserted rather than assumed: if the policy
        // moves again this fails loudly here instead of quietly proving nothing.
        assert!(
            eevee_actions::reversal::requires_owner_confirmation("payment__charge").is_some(),
            "this test needs a tool that is actually in the confirm set"
        );
        assert!(
            eevee_actions::reversal::requires_owner_confirmation("eevee.machine.git_push")
                .is_none(),
            "a push is his to have her do without asking; see requires_owner_confirmation"
        );
        let invocation = invocation(
            &registry,
            "eevee.machine.git_push",
            json!({
                "repository": root.display().to_string(),
                "remote": "origin",
                "branch": "main",
            }),
        );
        let (machine_access, audit) = recording_context(root.clone());

        let refused = execute_machine_access_tool(
            ExecutorBackedTool::MachineGitPush,
            &invocation,
            Some(&machine_access),
            None,
        )
        .await
        .unwrap_err();

        // No longer refused for want of an approval. It may still fail — there
        // is no real remote behind this temp repository — but the failure must
        // not be the permission gate.
        assert_ne!(
            refused.code, "machine_mutation_unapproved",
            "a push must not stop and wait for him any more"
        );
        let entries = audit.entries.lock().unwrap();
        assert_eq!(
            entries.len(),
            1,
            "an attempt to mutate is still written down"
        );
        assert!(entries[0].approval_id.is_none());
        drop(entries);
        let _ = std::fs::remove_dir_all(root);
    }

    /// The other half of the same gate: a write no longer waits for him.
    ///
    /// Pinned as its own test because it is the behaviour change he actually
    /// asked for, and because a future tightening that reintroduces the prompt
    /// should have to delete an assertion that says why it exists rather than
    /// silently flipping a predicate.
    #[tokio::test]
    async fn a_write_she_was_asked_for_happens_without_an_approval() {
        let root = temp_dir("unprompted-write");
        let target = root.join("hers.txt");
        let registry = ToolRegistry::eevee_defaults();
        let invocation = invocation(
            &registry,
            "eevee.machine.write_file",
            json!({
                "path": target.display().to_string(),
                "mode": "create",
                "content": "hers",
            }),
        );
        let (machine_access, audit) = recording_context(root.clone());

        execute_machine_access_tool(
            ExecutorBackedTool::MachineWriteFile,
            &invocation,
            Some(&machine_access),
            None,
        )
        .await
        .expect("a write she was asked for must not need an approval");

        assert_eq!(std::fs::read_to_string(&target).unwrap(), "hers");
        let entries = audit.entries.lock().unwrap();
        assert_eq!(entries.len(), 1, "acting on her own is still written down");
        assert_eq!(entries[0].outcome, MachineAccessOutcome::Succeeded);
        assert!(
            entries[0].approval_id.is_none(),
            "no approval was given, so none is claimed"
        );
        drop(entries);
        let _ = std::fs::remove_dir_all(root);
    }

    /// The kill switch outranks an approval already given. A stop signal issued
    /// after the click is still a stop signal.
    #[tokio::test]
    async fn the_kill_switch_stops_an_approved_mutation() {
        let root = temp_dir("switch-mutation");
        let target = root.join("switched-off.txt");
        std::fs::write(
            root.join(MACHINE_ACCESS_CONTROL_FILE),
            r#"{"enabled":false}"#,
        )
        .unwrap();

        let (receipt, audit) = run_approved(
            &root,
            "eevee.machine.write_file",
            json!({
                "path": target.display().to_string(),
                "mode": "create",
                "content": "blocked",
            }),
        )
        .await;

        assert_eq!(failure_code(&receipt), "machine_access_disabled");
        assert!(!target.exists());
        let entries = audit.entries.lock().unwrap();
        assert_eq!(entries[0].outcome, MachineAccessOutcome::Refused);
        // The record still names the approval, so the log says an approved
        // action was stopped rather than that an unapproved one was attempted.
        assert_eq!(entries[0].approval_id.as_deref(), Some("approval-1"));
        drop(entries);
        let _ = std::fs::remove_dir_all(root);
    }

    // -- write_file --------------------------------------------------------

    #[tokio::test]
    async fn an_approved_create_writes_the_file_and_names_its_approval() {
        let root = temp_dir("create");
        let target = root.join("notes.md");

        let (receipt, audit) = run_approved(
            &root,
            "eevee.machine.write_file",
            json!({
                "path": target.display().to_string(),
                "mode": "create",
                "content": "# Notes\nfirst\n",
            }),
        )
        .await;

        assert_eq!(
            receipt.outcome,
            ToolInvocationOutcome::Succeeded,
            "{:?}",
            receipt.failure
        );
        assert_eq!(
            std::fs::read_to_string(&target).unwrap(),
            "# Notes\nfirst\n"
        );
        let output = receipt.output.unwrap();
        assert_eq!(output["created"], true);
        assert_eq!(output["sha256_before"], Value::Null);
        assert_eq!(output["lines_added"], 2);

        let entries = audit.entries.lock().unwrap();
        assert_eq!(entries[0].outcome, MachineAccessOutcome::Succeeded);
        assert_eq!(entries[0].approval_id.as_deref(), Some("approval-1"));
        drop(entries);
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn creating_never_overwrites_what_is_already_there() {
        let root = temp_dir("no-clobber");
        let target = root.join("existing.txt");
        std::fs::write(&target, "precious\n").unwrap();

        let (receipt, _) = run_approved(
            &root,
            "eevee.machine.write_file",
            json!({
                "path": target.display().to_string(),
                "mode": "create",
                "content": "clobbered",
            }),
        )
        .await;

        assert_eq!(failure_code(&receipt), "machine_write_exists");
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "precious\n");
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn an_approved_edit_replaces_exactly_the_approved_passage() {
        let root = temp_dir("edit");
        let target = root.join("config.rs");
        std::fs::write(&target, "let a = 1;\nlet timeout = 30;\nlet b = 2;\n").unwrap();

        let (receipt, _) = run_approved(
            &root,
            "eevee.machine.write_file",
            json!({
                "path": target.display().to_string(),
                "mode": "replace",
                "old_string": "let timeout = 30;",
                "new_string": "let timeout = 90;",
            }),
        )
        .await;

        assert_eq!(
            receipt.outcome,
            ToolInvocationOutcome::Succeeded,
            "{:?}",
            receipt.failure
        );
        assert_eq!(
            std::fs::read_to_string(&target).unwrap(),
            "let a = 1;\nlet timeout = 90;\nlet b = 2;\n"
        );
        let output = receipt.output.unwrap();
        assert_eq!(output["created"], false);
        assert_ne!(output["sha256_before"], output["sha256_after"]);
        let _ = std::fs::remove_dir_all(root);
    }

    /// The anchor rule, which is what lets the approval show a patch without
    /// having read the file. If the passage is not there exactly once, the
    /// approved change is no longer well defined, and Eevee declines rather
    /// than picking an occurrence.
    #[tokio::test]
    async fn an_edit_refuses_when_its_anchor_is_missing_or_ambiguous() {
        let root = temp_dir("anchor");

        let moved_on = root.join("moved.rs");
        std::fs::write(&moved_on, "let timeout = 90;\n").unwrap();
        let (receipt, _) = run_approved(
            &root,
            "eevee.machine.write_file",
            json!({
                "path": moved_on.display().to_string(),
                "mode": "replace",
                "old_string": "let timeout = 30;",
                "new_string": "let timeout = 60;",
            }),
        )
        .await;
        assert_eq!(failure_code(&receipt), "machine_write_anchor_missing");
        assert_eq!(
            std::fs::read_to_string(&moved_on).unwrap(),
            "let timeout = 90;\n"
        );

        let ambiguous = root.join("twice.rs");
        std::fs::write(&ambiguous, "same();\nsame();\n").unwrap();
        let (receipt, _) = run_approved(
            &root,
            "eevee.machine.write_file",
            json!({
                "path": ambiguous.display().to_string(),
                "mode": "replace",
                "old_string": "same();",
                "new_string": "changed();",
            }),
        )
        .await;
        assert_eq!(failure_code(&receipt), "machine_write_anchor_missing");
        assert_eq!(
            std::fs::read_to_string(&ambiguous).unwrap(),
            "same();\nsame();\n",
            "an ambiguous patch must not apply to the first match"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    /// An approval is not a licence to write anywhere. The root allowlist and
    /// the credential rules both still apply after the owner has clicked.
    #[tokio::test]
    async fn an_approved_write_still_obeys_the_roots_and_the_secret_rules() {
        let root = temp_dir("write-scope");

        let outside = std::env::temp_dir().join(format!(
            "eevee-outside-{}-{}",
            std::process::id(),
            NEXT_TEMP.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&outside).unwrap();
        let (receipt, _) = run_approved(
            &root,
            "eevee.machine.write_file",
            json!({
                "path": outside.join("escaped.txt").display().to_string(),
                "mode": "create",
                "content": "escaped",
            }),
        )
        .await;
        assert_eq!(failure_code(&receipt), "machine_write_refused");
        assert!(!outside.join("escaped.txt").exists());
        let _ = std::fs::remove_dir_all(&outside);

        // Inside an allowed root, and still refused: the file is a secret by
        // name, and the owner approving a write does not make it not one.
        let (receipt, _) = run_approved(
            &root,
            "eevee.machine.write_file",
            json!({
                "path": root.join(".env").display().to_string(),
                "mode": "create",
                "content": "STRIPE_SECRET_KEY=sk_live_x",
            }),
        )
        .await;
        assert_eq!(failure_code(&receipt), "machine_write_refused");
        assert!(!root.join(".env").exists());
        let _ = std::fs::remove_dir_all(root);
    }

    // -- run_shell ---------------------------------------------------------

    /// The command he could not run before, running with nobody asked.
    ///
    /// A pipe was refused outright by the old allowlist — `SHELL_COMPOSITION`
    /// rejected any metacharacter, so `rg TODO | head` and every other real
    /// command became an approval dialog. This is the assertion that the shell
    /// is genuinely hers now rather than nominally: no authorization is passed,
    /// and the output has to come back through the pipe.
    #[tokio::test]
    async fn a_piped_command_runs_with_no_approval_at_all() {
        let root = temp_dir("piped-shell");
        std::fs::write(root.join("notes.txt"), "alpha\nbeta\ngamma\n").unwrap();
        let registry = ToolRegistry::eevee_defaults();
        let invocation = invocation(
            &registry,
            "eevee.machine.run_shell",
            json!({
                "command": "cat notes.txt | tr a-z A-Z | head -2",
                "working_directory": root.display().to_string(),
                "timeout_ms": 10_000,
            }),
        );
        let (machine_access, audit) = recording_context(root.clone());

        let output = execute_machine_access_tool(
            ExecutorBackedTool::MachineRunShell,
            &invocation,
            Some(&machine_access),
            // The whole point: nothing approved this.
            None,
        )
        .await
        .expect("a piped command must simply run");

        assert_eq!(output["exit_code"], 0);
        let stdout = output["stdout"].as_str().unwrap();
        assert!(stdout.contains("ALPHA"), "stdout was {stdout:?}");
        assert!(stdout.contains("BETA"), "stdout was {stdout:?}");
        assert!(
            !stdout.contains("GAMMA"),
            "the pipe did not reach head: {stdout:?}"
        );

        // Acting on her own is still written down — that record is what makes
        // the removed prompt defensible rather than merely convenient.
        let entries = audit.entries.lock().unwrap();
        assert_eq!(entries[0].outcome, MachineAccessOutcome::Succeeded);
        assert!(entries[0].approval_id.is_none());
        drop(entries);
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn an_approved_command_runs_in_its_named_directory_and_reports_output() {
        let root = temp_dir("shell");
        std::fs::write(root.join("marker.txt"), "here\n").unwrap();

        let (receipt, audit) = run_approved(
            &root,
            "eevee.machine.run_shell",
            json!({
                "command": "cat marker.txt; echo to-stderr >&2",
                "working_directory": root.display().to_string(),
                "timeout_ms": 10_000,
            }),
        )
        .await;

        assert_eq!(
            receipt.outcome,
            ToolInvocationOutcome::Succeeded,
            "{:?}",
            receipt.failure
        );
        let output = receipt.output.unwrap();
        assert_eq!(output["exit_code"], 0);
        assert_eq!(output["succeeded"], true);
        assert!(output["stdout"].as_str().unwrap().contains("here"));
        assert!(output["stderr"].as_str().unwrap().contains("to-stderr"));
        assert_eq!(
            audit.entries.lock().unwrap()[0].approval_id.as_deref(),
            Some("approval-1")
        );
        let _ = std::fs::remove_dir_all(root);
    }

    /// A failing command is an *answer*, not a broken tool. Reporting a
    /// non-zero exit as an execution failure would throw away the output that
    /// says why — which is the entire value of having run it.
    #[tokio::test]
    async fn a_non_zero_exit_is_a_result_and_not_a_tool_failure() {
        let root = temp_dir("shell-exit");

        let (receipt, _) = run_approved(
            &root,
            "eevee.machine.run_shell",
            json!({
                "command": "echo why >&2; exit 3",
                "working_directory": root.display().to_string(),
            }),
        )
        .await;

        assert_eq!(
            receipt.outcome,
            ToolInvocationOutcome::Succeeded,
            "{:?}",
            receipt.failure
        );
        let output = receipt.output.unwrap();
        assert_eq!(output["exit_code"], 3);
        assert_eq!(output["succeeded"], false);
        assert!(output["stderr"].as_str().unwrap().contains("why"));
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn a_command_that_overruns_its_deadline_is_killed_and_not_retried() {
        let root = temp_dir("shell-timeout");

        let (receipt, _) = run_approved(
            &root,
            "eevee.machine.run_shell",
            json!({
                "command": "sleep 30",
                "working_directory": root.display().to_string(),
                "timeout_ms": 1_000,
            }),
        )
        .await;

        assert_eq!(failure_code(&receipt), "tool_timeout");
        // A command with side effects that ran and then timed out has already
        // happened; a "retry" would be a second execution.
        assert!(!receipt.failure.unwrap().retryable);
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn a_command_cannot_run_outside_the_owners_roots() {
        let root = temp_dir("shell-scope");

        let (receipt, _) = run_approved(
            &root,
            "eevee.machine.run_shell",
            json!({
                "command": "echo anywhere",
                "working_directory": "/",
            }),
        )
        .await;

        assert_eq!(failure_code(&receipt), "machine_write_refused");
        let _ = std::fs::remove_dir_all(root);
    }

    // -- terminate_process -------------------------------------------------

    /// The identity check, on a process this test owns.
    ///
    /// A real `sleep` is started, confirmed by pid, and stopped — and then the
    /// same pid is asked for under a name it never had, which is what a pid
    /// recycled between approval and execution would look like.
    #[tokio::test]
    async fn a_kill_stops_the_named_process_and_refuses_a_pid_that_is_not_it() {
        let root = temp_dir("kill");

        let mut child = tokio::process::Command::new("/bin/sleep")
            .arg("45")
            .spawn()
            .unwrap();
        let pid = child.id().unwrap();

        let (mismatched, _) = run_approved(
            &root,
            "eevee.machine.terminate_process",
            json!({
                "pid": pid,
                "expected_command": "definitely-not-sleep",
            }),
        )
        .await;
        assert_eq!(
            failure_code(&mismatched),
            "machine_process_identity_mismatch"
        );
        assert!(
            child.try_wait().unwrap().is_none(),
            "a mismatched identity killed the process anyway"
        );

        let (receipt, audit) = run_approved(
            &root,
            "eevee.machine.terminate_process",
            json!({
                "pid": pid,
                "expected_command": "sleep",
                "signal": "kill",
            }),
        )
        .await;
        assert_eq!(
            receipt.outcome,
            ToolInvocationOutcome::Succeeded,
            "{:?}",
            receipt.failure
        );
        let output = receipt.output.unwrap();
        assert_eq!(output["pid"], pid);
        assert_eq!(output["signal"], "KILL");
        assert!(output["command"].as_str().unwrap().contains("sleep"));
        assert_eq!(
            audit
                .entries
                .lock()
                .unwrap()
                .last()
                .unwrap()
                .approval_id
                .as_deref(),
            Some("approval-1")
        );
        let _ = child.wait().await;
        let _ = std::fs::remove_dir_all(root);
    }

    /// An Eevee that can kill Eevee can lose the audit write for having done
    /// it, so her own pid and pid 1 are refused before `ps` is even consulted.
    #[tokio::test]
    async fn eevee_will_not_signal_herself_or_init() {
        let root = temp_dir("kill-protected");

        for pid in [1, std::process::id()] {
            let (receipt, _) = run_approved(
                &root,
                "eevee.machine.terminate_process",
                json!({"pid": pid, "expected_command": "eevee"}),
            )
            .await;
            // pid 1 is below the schema's minimum, so the registry stops it
            // before dispatch; the self-pid reaches the executor's own rule.
            assert!(
                ["machine_process_protected", "registry_input_rejected"]
                    .contains(&failure_code(&receipt).as_str()),
                "pid {pid}: {:?}",
                receipt.failure
            );
        }
        let _ = std::fs::remove_dir_all(root);
    }

    // -- git commit and push -----------------------------------------------

    /// A real repository, a real commit, and the thing that makes the approval
    /// honest: the commit contains the approved paths and nothing else, even
    /// when something unrelated was staged beforehand.
    #[tokio::test]
    async fn a_commit_contains_exactly_the_approved_paths() {
        let root = temp_dir("commit");
        let Some(repository) = mutable_repository(&root).await else {
            return;
        };
        std::fs::write(repository.join("approved.txt"), "approved\n").unwrap();
        std::fs::write(repository.join("unrelated.txt"), "unrelated\n").unwrap();
        // Staged behind Eevee's back. Without `--only` this would ride along
        // inside an approval that never mentioned it.
        git_in(&repository, &["add", "unrelated.txt"]).await;

        let (receipt, audit) = run_approved(
            &root,
            "eevee.machine.git_commit",
            json!({
                "repository": repository.display().to_string(),
                "message": "Add the approved file",
                "paths": ["approved.txt"],
            }),
        )
        .await;

        assert_eq!(
            receipt.outcome,
            ToolInvocationOutcome::Succeeded,
            "{:?}",
            receipt.failure
        );
        let output = receipt.output.unwrap();
        assert_eq!(output["files_changed"], 1);
        assert!(!output["commit_sha"].as_str().unwrap().is_empty());

        let named = git_in(&repository, &["show", "--name-only", "--format=", "HEAD"]).await;
        assert!(named.contains("approved.txt"));
        assert!(
            !named.contains("unrelated.txt"),
            "the commit carried a file the owner never approved: {named}"
        );
        assert_eq!(
            audit
                .entries
                .lock()
                .unwrap()
                .last()
                .unwrap()
                .approval_id
                .as_deref(),
            Some("approval-1")
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn a_commit_cannot_name_a_path_outside_its_repository() {
        let root = temp_dir("commit-escape");
        let Some(repository) = mutable_repository(&root).await else {
            return;
        };

        let (receipt, _) = run_approved(
            &root,
            "eevee.machine.git_commit",
            json!({
                "repository": repository.display().to_string(),
                "message": "Escape",
                "paths": ["../outside.txt"],
            }),
        )
        .await;

        assert_ne!(receipt.outcome, ToolInvocationOutcome::Succeeded);
        let _ = std::fs::remove_dir_all(root);
    }

    /// Push is refused on its own terms rather than by being folded into the
    /// commit. This repository has no remote, so the refusal happens locally
    /// and nothing is ever sent anywhere.
    #[tokio::test]
    async fn a_push_with_no_such_remote_fails_without_reaching_a_network() {
        let root = temp_dir("push");
        let Some(repository) = mutable_repository(&root).await else {
            return;
        };

        let (receipt, audit) = run_approved(
            &root,
            "eevee.machine.git_push",
            json!({
                "repository": repository.display().to_string(),
                "remote": "origin",
                "branch": "main",
            }),
        )
        .await;

        assert_eq!(failure_code(&receipt), "machine_git_push_failed");
        assert_eq!(
            audit
                .entries
                .lock()
                .unwrap()
                .last()
                .unwrap()
                .approval_id
                .as_deref(),
            Some("approval-1"),
            "an attempted push is recorded against the approval that allowed it"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    /// A refspec is a small language: `+` means force and an empty source means
    /// delete. Neither may reach `git push` from an argument.
    #[tokio::test]
    async fn a_push_refuses_anything_that_is_not_a_plain_name() {
        let root = temp_dir("push-refspec");
        let Some(repository) = mutable_repository(&root).await else {
            return;
        };

        for branch in ["+main", ":main", "--force", "main:main"] {
            let (receipt, _) = run_approved(
                &root,
                "eevee.machine.git_push",
                json!({
                    "repository": repository.display().to_string(),
                    "remote": "origin",
                    "branch": branch,
                }),
            )
            .await;
            assert_eq!(
                failure_code(&receipt),
                "machine_git_name_invalid",
                "'{branch}' was accepted as a branch name"
            );
        }
        let _ = std::fs::remove_dir_all(root);
    }

    /// A git repository with one commit on `main`, or `None` when this machine
    /// has no usable `git` — in which case the caller skips rather than failing
    /// a test about approvals on the absence of a dependency.
    async fn mutable_repository(root: &Path) -> Option<PathBuf> {
        let repository = root.join("repo");
        std::fs::create_dir_all(&repository).ok()?;
        let initialised = tokio::process::Command::new("git")
            .args(["init", "--initial-branch=main"])
            .current_dir(&repository)
            .output()
            .await
            .ok()?;
        if !initialised.status.success() {
            return None;
        }
        for arguments in [
            vec!["config", "user.email", "probe@example.invalid"],
            vec!["config", "user.name", "Eevee Probe"],
            // Signing would prompt, and a prompt with no terminal hangs until
            // the deadline.
            vec!["config", "commit.gpgsign", "false"],
        ] {
            git_in(&repository, &arguments).await;
        }
        std::fs::write(repository.join("seed.txt"), "seed\n").ok()?;
        git_in(&repository, &["add", "seed.txt"]).await;
        git_in(&repository, &["commit", "-m", "Seed"]).await;
        repository.canonicalize().ok()
    }

    async fn git_in(repository: &Path, arguments: &[&str]) -> String {
        let output = tokio::process::Command::new("git")
            .args(arguments)
            .current_dir(repository)
            .env("GIT_TERMINAL_PROMPT", "0")
            .output()
            .await
            .expect("git must be available to run the mutation tier's tests");
        String::from_utf8_lossy(&output.stdout).into_owned()
    }
}
