use eevee_actions::{
    AgentTaskStatus, ApprovalRequirement, ExecutionFailure, FailureCategory, ToolAction,
    ToolInvocation, ToolInvocationOutcome, ToolInvocationReceipt,
};
use eevee_runtime::calendar::EventDraft;
use eevee_runtime::{BoundActionAuthorization, ExecutorBackedTool, ToolRegistry};
use eevee_voice::interruption::InterruptionSignals;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::future::Future;
use std::path::{Component, Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const MAX_ARTIFACT_READ_BYTES: usize = 64 * 1024;

/// Re-verify, after a restart, what a tool did before the process died.
///
/// Dispatch is on [`ExecutorBackedTool`] rather than a string so that adding a
/// tool forces a decision about recovery instead of silently landing in a
/// catch-all: a new variant does not compile until an arm says either how it is
/// verified or that it cannot be.
pub(crate) async fn verify_recovery_state(
    action: &ToolAction,
    artifact_root: &Path,
    briefing_authorization: Option<&BoundActionAuthorization>,
    machine_access: Option<&super::machine_access::MachineAccessContext>,
) -> Result<Value, String> {
    let Some(tool) = ExecutorBackedTool::from_tool_id(action.tool_id.as_str()) else {
        return Err(format!(
            "No verifier-only recovery executor is registered for '{}'",
            action.tool_id
        ));
    };
    match tool {
        // Nothing outside this process to re-observe: the location is a value in
        // Eevee's own state, so a recovery verifier would only be asking the
        // runtime whether it still holds what it was just told. A composed
        // surface is the same — it is on screen or it is not, and the round
        // trip that established that is not repeatable from here.
        // The text joins them with the sharpest reason of the group: a
        // recovery pass that re-sent one would put a second copy of the same
        // words on the owner's phone, and nothing here can tell whether the
        // first hand-off reached Messages before the process died.
        ExecutorBackedTool::OwnerSetLocation
        | ExecutorBackedTool::OwnerInterject
        | ExecutorBackedTool::OwnerText
        | ExecutorBackedTool::WebReadPage
        | ExecutorBackedTool::CodeRun
        | ExecutorBackedTool::PresentationCompose
        | ExecutorBackedTool::MarketingCreateCampaignDraft
        | ExecutorBackedTool::ProjectCreate
        | ExecutorBackedTool::SkillPromoteVerifiedWorkflow => Err(
            "This tool has no verifier-only recovery path".to_string(),
        ),
        ExecutorBackedTool::ApplicationOpen => {
            let application = action
                .arguments
                .get("application")
                .and_then(Value::as_str)
                .ok_or_else(|| {
                    "Recovery verification is missing the application name".to_string()
                })?;
            let application = super::normalized_application_name(application)
                .map_err(|_| "Recovery verification has an invalid application name".to_string())?;
            let receipt = super::verify_application_recovery(application).await?;
            Ok(application_open_output(&receipt))
        }
        ExecutorBackedTool::BriefingPresent => {
            let workspace_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
            let mut allowed_roots = vec![workspace_root, artifact_root.to_path_buf()];
            if let Some(app_data_root) = artifact_root.parent() {
                allowed_roots.push(app_data_root.to_path_buf());
            }
            super::briefing_navigation::verify_briefing_recovery(
                action,
                &allowed_roots,
                briefing_authorization,
            )
        }
        // The browser controller keeps its own atomic task/tab/action ledger.
        // Recovery asks that ledger to rediscover or recreate the task tabs,
        // drops any pending action, and performs a fresh observation. It never
        // replays the interrupted click/type/navigation. Routed back through
        // machine access so the live kill switch and append-only audit still
        // apply during startup recovery.
        ExecutorBackedTool::MachineComputerSession => {
            let session_id = action
                .arguments
                .get("session_id")
                .and_then(Value::as_str)
                .map(str::to_string)
                .or_else(|| {
                    action
                        .arguments
                        .get("task_id")
                        .and_then(Value::as_str)
                        .map(|task_id| {
                            let digest = format!("{:x}", Sha256::digest(task_id.as_bytes()));
                            format!("task-{}", &digest[..24])
                        })
                })
                .ok_or_else(|| {
                    "Browser recovery has neither a session id nor a task id".to_string()
                })?;
            let mut recovery_action = action.clone();
            recovery_action.arguments = json!({
                "action":"recover",
                "purpose":"recover the interrupted browser task from its durable state without replaying an action",
                "safety":"ordinary",
                "session_id":session_id,
                "include_screenshot":false
            });
            recovery_action.idempotency_key = None;
            let invocation = ToolInvocation {
                invocation_id: eevee_actions::InvocationId::new(format!(
                    "browser-recovery-{}",
                    now_unix_ms()
                ))
                .map_err(|error| error.to_string())?,
                goal_id: eevee_actions::GoalId::new("startup-browser-recovery")
                    .map_err(|error| error.to_string())?,
                step_id: eevee_actions::StepId::new("observe-without-replay")
                    .map_err(|error| error.to_string())?,
                attempt_id: eevee_actions::AttemptId::new(format!(
                    "browser-recovery-attempt-{}",
                    now_unix_ms()
                ))
                .map_err(|error| error.to_string())?,
                action: recovery_action,
                context_fingerprint: "durable-browser-controller-state".into(),
                requested_at_unix_ms: now_unix_ms(),
            };
            super::machine_access::execute_machine_access_tool(
                ExecutorBackedTool::MachineComputerSession,
                &invocation,
                machine_access,
                None,
            )
            .await
            .map_err(|error| format!("{}: {}", error.code, error.message))
        }
        // Nothing to re-verify: an inspection has no effect to survive a
        // restart, and the artifact tools are digest-verified inline and commit
        // atomically, so a half-finished write left nothing to confirm. The
        // connectivity probe is read-only and leaves nothing behind either —
        // the only way to learn whether Hermes answers is to ask it again, and
        // recovery verifies, it does not re-execute. Failing here marks the
        // interrupted goal failed, which is the honest outcome: the probe never
        // finished, so nothing is known.
        // A live lookup leaves nothing behind to re-verify: the provider request
        // sets `store: false`, so there is no server-side record to fetch, and
        // re-running it would buy a second search whose answer could differ from
        // the one the interrupted goal was reasoning about. Recovery verifies;
        // it does not re-execute.
        //
        // The machine read tier joins them for a reason of its own: every one
        // of those tools is a pure observation of a machine that has since
        // moved on. Re-running a `ps` after a restart would report a different
        // machine and call it recovery, which is worse than admitting the
        // interrupted goal never finished.
        //
        // The mutation tier joins them for the opposite reason, and it is the
        // stronger one. There is no verification that could be right here: a
        // half-finished shell command left effects nobody has looked at, and
        // the honest response is a failed goal and a fresh owner decision,
        // which is what `InterruptionPolicy::RenewApproval` on those
        // descriptors arranges. Silently confirming a mutation Eevee did not
        // watch finish would be the worst answer available.
        //
        // Weather and places are the same shape as the live lookup: they
        // observe a world that has moved on. The weather at restart is not the
        // weather the interrupted goal was reasoning about, and a restaurant
        // that was open then may not be now — re-reading either and calling it
        // recovery would confirm a fact that has since expired.
        //
        // The two activity tools join them for the same reason with a sharper
        // edge: they report where the owner's attention *is*, and after a
        // restart it is somewhere else. Re-reading the record and calling it
        // recovery would confirm that he is still in the window he left.
        //
        // Self-care is the sharpest of the lot. `care.status` is derived from
        // the same moved-on record. `care.nudge` is a judgement about whether
        // to speak *now*, and it already wrote its claim before the
        // interruption — so the occasion is spent, and re-deriving would either
        // find nothing or hand back a second copy of something already said,
        // which is the one outcome this feature must never produce. Its
        // descriptor carries `InterruptionPolicy::NeverResume` for that reason.
        // `care.log_intake` is keyed on the invocation's idempotency key and so
        // needs no verifier: a re-executed attempt lands on the row the first
        // one wrote, which is a stronger guarantee than a re-read would be.
        //
        // A view change joins them last and most simply: the surface it put on
        // screen did not survive the restart, and there is nothing to confirm
        // about a window that is no longer showing it.
        // The content crew joins them, and its reason is the strongest here.
        // A draft that was half-produced left a project directory on disk with
        // whatever Scout had sourced before the interruption; re-running would
        // source again and could return different clips. `publish` is the one
        // that matters — an upload either happened or did not, and confirming it
        // by re-running would upload a second copy. Recovery verifies; it does
        // not re-execute, and there is nothing here it can verify.
        ExecutorBackedTool::RankforgeProduceDraft
        | ExecutorBackedTool::RankforgePublish
        | ExecutorBackedTool::RankforgeChannelReport
        | ExecutorBackedTool::RankforgeChannelStatus
        | ExecutorBackedTool::RankforgeCrewStatus
        | ExecutorBackedTool::EngineerInvestigate
        | ExecutorBackedTool::PresentationShowSurface
        | ExecutorBackedTool::VoiceLearnMine
        | ExecutorBackedTool::CareStatus
        | ExecutorBackedTool::CareNudge
        | ExecutorBackedTool::CareLogIntake
        | ExecutorBackedTool::RuntimeInspect
        // Reminders are `NeverResume`: a recovery pass that re-set one would
        // be setting a second reminder, and the runtime cannot tell whether the
        // first attempt landed. Verification cannot help either — the list is
        // exactly as authoritative as the attempt that wrote it.
        // Never resumed either: replaying a skip after a restart would skip a
        // second track, and nothing can verify whether the first one landed.
        | ExecutorBackedTool::MediaControl
        | ExecutorBackedTool::RankforgeCancelRun
        | ExecutorBackedTool::AgentFindSpecialists
        | ExecutorBackedTool::AgentDispatch
        | ExecutorBackedTool::AgentJobs
        | ExecutorBackedTool::AgentCancel
        | ExecutorBackedTool::ReminderSet
        | ExecutorBackedTool::ReminderList
        | ExecutorBackedTool::ReminderCancel
        // The calendar joins them, for both of its tools and for two different
        // reasons. Creating an event is `NeverResume`: a recovery pass that
        // re-created one would write a second event into a calendar other
        // people can see, and nothing here can tell whether the first attempt
        // landed. Reading the agenda is resumable, but there is nothing to
        // verify about a read — the answer is a fact about a moment that has
        // already passed, and re-reading produces a different one.
        | ExecutorBackedTool::CalendarAgenda
        | ExecutorBackedTool::CalendarCreateEvent
        // Same shape as create: a recovery pass cannot tell whether the
        // removal landed, and the tool's own already-gone answer makes a
        // fresh call the honest retry.
        | ExecutorBackedTool::CalendarDeleteEvent
        | ExecutorBackedTool::GoalWriteArtifact
        | ExecutorBackedTool::WorkspaceReadFile
        | ExecutorBackedTool::HermesConnectivity
        | ExecutorBackedTool::CurrentInformationLookup
        | ExecutorBackedTool::MemoryRecall
        | ExecutorBackedTool::WeatherForecast
        | ExecutorBackedTool::PlacesSearch
        | ExecutorBackedTool::MachineCurrentActivity
        | ExecutorBackedTool::MachineActivitySummary
        // Never resumed and never verified: the screen he asked about is not
        // the screen that is there now, and answering the old question from the
        // new pixels would be worse than not answering at all.
        | ExecutorBackedTool::MachineLookAtScreen
        | ExecutorBackedTool::MachineInspectUi
        | ExecutorBackedTool::MachineUiAction
        // Never resumed, for the reason ui_action is not: a drive session ended
        // with the process that held it, and re-posting an old click into a
        // window that has moved on is the worst available outcome.
        | ExecutorBackedTool::MachineDriveApp
        | ExecutorBackedTool::InboxTriage
        | ExecutorBackedTool::MachineReadFile
        | ExecutorBackedTool::MachineSearchFiles
        | ExecutorBackedTool::MachineListDirectory
        | ExecutorBackedTool::MachineListProcesses
        | ExecutorBackedTool::MachineMemoryPressure
        | ExecutorBackedTool::MachineGitHistory
        | ExecutorBackedTool::MachineWriteFile
        | ExecutorBackedTool::MachineRunShell
        | ExecutorBackedTool::MachineTerminateProcess
        | ExecutorBackedTool::MachineGitCommit
        | ExecutorBackedTool::MachineGitPush => Err(format!(
            "No verifier-only recovery executor is registered for '{}'",
            action.tool_id
        )),
    }
}

#[derive(Clone, Debug)]
pub(crate) struct RuntimeInspection {
    pub runtime_status: String,
    pub kernel_status: String,
    pub application_state: String,
}

/// What the bounded Hermes connectivity probe reported back.
///
/// Only the two fields the descriptor's output schema admits. The probe's own
/// receipt carries a task id and a summary as well, but those are mission
/// control's business, and `receipt_schema` sets `additionalProperties: false`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct HermesConnectivityReceipt {
    pub status: AgentTaskStatus,
    pub verified: bool,
}

/// The one capability the connectivity executor needs and this module cannot
/// have: reaching the Hermes worker runtime.
///
/// That probe lives behind an `AppHandle` and the Tauri-managed `RuntimeState`
/// — it starts and finishes a mission-control agent-runtime record, so it
/// mutates and emits. Threading an `AppHandle` through
/// [`GoalToolExecutionContext`] would have handed that reach to *every*
/// executor, including the four that are pure functions of their arguments, and
/// would have made the success path untestable without a running Tauri app.
/// A narrow port instead: the app supplies the real probe, tests supply a fake,
/// and the executors that do not need it are unchanged.
pub(crate) trait HermesConnectivityProbe: std::fmt::Debug + Send + Sync {
    /// `call_id` is what the probe's fixed task id is built from, so it must be
    /// stable for one invocation and distinct across invocations — the agent
    /// runtime rejects a duplicate active task.
    fn probe<'a>(
        &'a self,
        call_id: &'a str,
    ) -> Pin<Box<dyn Future<Output = Result<HermesConnectivityReceipt, String>> + Send + 'a>>;
}

#[derive(Clone, Debug)]
pub(crate) struct GoalToolExecutionContext {
    pub artifact_root: PathBuf,
    pub runtime: RuntimeInspection,
    pub authorization: Option<BoundActionAuthorization>,
    /// `None` in the execution contexts that cannot reach the worker runtime —
    /// the bounded scheduler process and the agent-delegation path, both of
    /// which already restrict themselves to other tools. The executor refuses
    /// rather than inventing a result.
    pub hermes_connectivity: Option<Arc<dyn HermesConnectivityProbe>>,
    /// `None` where no live-search budget or owner location is reachable — the
    /// bounded scheduler process. The executor refuses rather than opening an
    /// unmetered second route to a paid provider.
    pub current_information: Option<super::CurrentInformationExecutionContext>,
    /// `None` in the execution contexts with nowhere to write the machine-access
    /// record. The tier is ungated, so that record is the only thing standing
    /// where an approval prompt would be, and an executor that cannot write one
    /// refuses rather than reading the owner's machine unobserved.
    pub machine_access: Option<super::machine_access::MachineAccessContext>,
    /// `None` where no live runtime holds the memory store — the bounded
    /// scheduler process. Recall refuses there rather than answering "nothing
    /// found", which would be a claim about the owner's memory rather than
    /// about this executor's reach.
    pub memory_recall: Option<Arc<dyn MemoryRecallPort>>,
    /// `None` in contexts with no runtime to hold a list — the reminder tools
    /// then refuse rather than pretending to have set one.
    pub reminders: Option<Arc<dyn ReminderPort>>,
    /// `None` where no calendar store is reachable — the bounded scheduler
    /// process, and every test that does not stand one up. The calendar tools
    /// refuse there rather than answering "nothing on today", which would be a
    /// claim about his day made from having never looked at it.
    pub calendar: Option<Arc<dyn CalendarPort>>,
    /// `None` where no outbound network is available — the bounded scheduler
    /// process. Weather and places refuse there rather than reporting an empty
    /// forecast or an empty restaurant list, either of which would be a claim
    /// about the world made from having never looked at it.
    pub outside_world: Option<super::outside_world::OutsideWorldExecutionContext>,
    /// `None` where no runtime holds the owner profile — the bounded scheduler
    /// process. Recording a location refuses there rather than reporting that
    /// it remembered something it had nowhere to put.
    pub owner_profile: Option<Arc<dyn OwnerProfilePort>>,
    /// `None` where the iMessage pipeline script is unreachable — the bounded
    /// scheduler process, and every test context. `eevee.owner.text` refuses
    /// there rather than reporting a text it never handed to Messages, and —
    /// the half that matters for tests — a probe against a `None` here cannot
    /// put words on the owner's actual phone.
    pub owner_text: Option<OwnerTextContext>,
}

/// Where the iMessage pipeline lives, for `eevee.owner.text`.
///
/// A path rather than a port: the executor's whole job is to hand her words to
/// `script/eevee-imessage-pipeline.py send`, whose hard-pinned recipient and
/// quiet-hours clock are the boundaries that make the tool approval-free. The
/// script is the authority on both, so nothing here re-decides them.
#[derive(Clone, Debug)]
pub(crate) struct OwnerTextContext {
    pub script_path: PathBuf,
    pub delivery: Arc<dyn RemoteDeliveryPort>,
}

pub(crate) trait RemoteDeliveryPort: std::fmt::Debug + Send + Sync {
    fn enqueue(
        &self,
        operation_id: &str,
        payload_digest: &str,
        now_unix_ms: u64,
    ) -> Result<(), String>;

    fn transition(
        &self,
        operation_id: &str,
        state: eevee_runtime::domains::RemoteDeliveryState,
        provider_receipt: Option<String>,
        last_error: Option<String>,
        now_unix_ms: u64,
    ) -> Result<(), String>;
}

/// Reading the owner's memory, injected rather than reached for.
///
/// Same shape and same reason as [`HermesConnectivityProbe`]: the four
/// executors that are pure functions of their arguments should not gain a
/// handle to the whole runtime just because a fifth one needs it, and a narrow
/// port keeps the success path testable without standing up an app.
/// Writing down where he is, and nothing else.
///
/// One verb, for the same reason [`ReminderPort`] has three: this executor
/// should not gain a handle to the whole runtime because it needs to record a
/// city.
pub(crate) trait OwnerProfilePort: std::fmt::Debug + Send + Sync {
    fn set_location(&self, location: &str) -> Result<Value, String>;
    /// Put an urgent line at the front of her speech queue and cut off the one
    /// she is saying. See `eevee.owner.interject`.
    fn interject(&self, request: &InterjectionRequest) -> Result<Value, String>;
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct InterjectionRequest {
    pub message: String,
    pub why_it_cannot_wait: String,
    pub signals: InterruptionSignals,
    pub connor_mid_sentence: bool,
    pub pause_available: bool,
}

/// The reminder list, reached the same narrow way memory recall is.
///
/// Three verbs, not a runtime handle: the executor should not be able to do
/// anything to the runtime except the three things a reminder tool means.
pub(crate) trait ReminderPort: std::fmt::Debug + Send + Sync {
    fn set(&self, text: &str, due_at_unix_ms: u64) -> Result<Value, String>;
    fn list(&self) -> Result<Value, String>;
    fn cancel(&self, reminder_id: &str) -> Result<Value, String>;
}

/// The owner's calendar, reached the same narrow way the reminder list is.
///
/// Two verbs, not a handle to EventKit: the executor should not be able to do
/// anything to his calendar except the two things the calendar tools mean. The
/// arguments are already-validated values rather than the raw JSON, so the
/// bounds live in `eevee_runtime::calendar` where they are testable and cannot
/// be re-decided per implementation.
pub(crate) trait CalendarPort: std::fmt::Debug + Send + Sync {
    /// What is on, looking `days` ahead.
    fn agenda(&self, days: Option<i64>) -> Result<Value, String>;
    /// Write one event, refusing a clash unless `allow_conflict`.
    fn create(&self, draft: &EventDraft, allow_conflict: bool) -> Result<Value, String>;
    /// Remove one event by the id the agenda handed out. Already gone is
    /// success with `was_present: false`, never an error.
    fn delete(&self, event_id: &str) -> Result<Value, String>;
}

pub(crate) trait MemoryRecallPort: std::fmt::Debug + Send + Sync {
    fn recall(
        &self,
        request: eevee_runtime::MemoryRecallRequest,
    ) -> Result<eevee_runtime::MemoryRecallResponse, String>;
}

pub(crate) async fn execute_registered_tool(
    registry: &ToolRegistry,
    invocation: &ToolInvocation,
    context: &GoalToolExecutionContext,
) -> ToolInvocationReceipt {
    let started_at = now_unix_ms();
    let validation = validate_execution_authorization(invocation, context)
        .map_err(|message| {
            failure(
                FailureCategory::Permission,
                "approval_required_or_mismatched",
                message,
                false,
            )
        })
        .and_then(|()| {
            registry
                .validate_input(&invocation.action.tool_id, &invocation.action.arguments)
                .map_err(|message| {
                    failure(
                        FailureCategory::Input,
                        "registry_input_rejected",
                        message,
                        false,
                    )
                })
        });
    let result = match validation {
        Ok(()) => {
            let receipt_invocation = invocation.clone();
            let execution_invocation = receipt_invocation.clone();
            let registry = registry.clone();
            let context = context.clone();
            let timeout = Duration::from_millis(receipt_invocation.action.timeout_ms);
            execute_with_timeout(&receipt_invocation, timeout, async move {
                let output = execute_tool_inner(&execution_invocation, &context).await?;
                registry
                    .validate_output(&execution_invocation.action.tool_id, &output)
                    .map_err(|message| {
                        failure(
                            FailureCategory::Verification,
                            "invalid_tool_output",
                            message,
                            false,
                        )
                    })?;
                Ok(output)
            })
            .await
        }
        Err(error) => ToolInvocationReceipt {
            invocation_id: invocation.invocation_id.clone(),
            outcome: ToolInvocationOutcome::Failed,
            output: None,
            failure: Some(error),
            started_at_unix_ms: started_at,
            completed_at_unix_ms: now_unix_ms(),
            provider_receipt_id: None,
        },
    };
    debug_assert!(result.validate().is_ok());
    result
}

/// Whether this invocation is a shell command that only observes.
///
/// Deliberately duplicated from `conversation_tools::observing_shell` rather
/// than shared: this is the EXECUTION-time gate and that one is the
/// should-we-ask gate, and they are allowed to be reached independently. Both
/// defer to `machine_access::shell_command_is_observation`, which is the single
/// place that decides what counts.
fn observing_shell_invocation(invocation: &ToolInvocation) -> bool {
    if invocation.action.tool_id != "eevee.machine.run_shell" {
        return false;
    }
    invocation
        .action
        .arguments
        .get("command")
        .and_then(Value::as_str)
        .is_some_and(eevee_runtime::machine_access::shell_command_is_observation)
}

fn validate_execution_authorization(
    invocation: &ToolInvocation,
    context: &GoalToolExecutionContext,
) -> Result<(), String> {
    let protected_ui_action = if invocation.action.tool_id == "eevee.machine.ui_action" {
        eevee_runtime::ui_control::confirmation_reason(&invocation.action.arguments)?.is_some()
    } else {
        false
    };
    if invocation.action.approval_requirement != ApprovalRequirement::Always && !protected_ui_action
    {
        return Ok(());
    }
    // A shell command that only LOOKS needs no approval, and this is the gate
    // that has to know it.
    //
    // `conversation_tools::call` was taught to skip raising an approval for an
    // observing command, and that was only half the journey: this check runs
    // first at execution and refuses anything `Always` without an
    // authorization. So `git status` stopped asking him and started failing
    // with `approval_required_or_mismatched` instead — a visible card replaced
    // by a silent permission error, which is a worse version of the same bug.
    //
    // It also kept `remember_test_result` unreachable, because that runs on the
    // success arm — and it is the only writer of `WorkSnapshot::tests_passing`,
    // which is what `work_watch` needs to produce the `TestsBroke` transition
    // the initiative loop is primarily triggered by.
    //
    // The command is checked against the same allowlist the executor re-checks
    // it against, so nothing that mutates gets through here.
    if observing_shell_invocation(invocation) {
        return Ok(());
    }
    let authorization = context.authorization.as_ref().ok_or_else(|| {
        "High-consequence tool execution requires exact owner approval".to_string()
    })?;
    let action_signature = invocation.action.signature()?;
    if authorization.action_signature != action_signature {
        return Err("Approval is bound to a different typed action".into());
    }
    let expected_idempotency = invocation
        .action
        .idempotency_key
        .as_deref()
        .unwrap_or(invocation.invocation_id.as_str());
    if authorization.idempotency_key != expected_idempotency {
        return Err("Approval is bound to a different idempotency key".into());
    }
    Ok(())
}

/// The generic goal-tool executor.
///
/// Dispatch is on [`ExecutorBackedTool`], not on the raw tool id, and that is
/// the whole point: the same enum is what `eevee-runtime` derives
/// `ToolAvailability` from, so the registry's idea of what can run and this
/// function's idea of what it can run are one table read twice. The match below
/// is exhaustive, so a tool cannot become available without an arm here
/// existing — the compiler refuses before any planner ever sees it.
async fn execute_tool_inner(
    invocation: &ToolInvocation,
    context: &GoalToolExecutionContext,
) -> Result<Value, ExecutionFailure> {
    let Some(tool) = ExecutorBackedTool::from_tool_id(invocation.action.tool_id.as_str()) else {
        return Err(failure(
            FailureCategory::ToolUnavailable,
            "executor_not_migrated",
            format!(
                "Registered tool '{}' has not yet been migrated to the Phase 3 executor",
                invocation.action.tool_id
            ),
            false,
        ));
    };
    match tool {
        ExecutorBackedTool::CalendarAgenda
        | ExecutorBackedTool::CalendarCreateEvent
        | ExecutorBackedTool::CalendarDeleteEvent => {
            let port = context.calendar.as_ref().ok_or_else(|| {
                failure(
                    FailureCategory::ToolUnavailable,
                    "calendar_unavailable",
                    "This execution context cannot reach a calendar",
                    false,
                )
            })?;
            let arguments = &invocation.action.arguments;
            let outcome = if tool == ExecutorBackedTool::CalendarAgenda {
                port.agenda(arguments.get("days").and_then(Value::as_i64))
            } else if tool == ExecutorBackedTool::CalendarDeleteEvent {
                let event_id = arguments
                    .get("event_id")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|id| !id.is_empty())
                    .ok_or_else(|| {
                        failure(
                            FailureCategory::Input,
                            "calendar_event_id_missing",
                            "Removing an event needs the event_id the agenda handed out.",
                            false,
                        )
                    })?;
                port.delete(event_id)
            } else {
                // Validated here rather than in the port, so every
                // implementation — the live one and the fake in the tests
                // below — is bound by the same rules, and so a refusal reaches
                // him as its own sentence rather than as EventKit's.
                let now = i64::try_from(now_unix_ms()).unwrap_or(i64::MAX);
                // Local wall-clock strings outrank raw milliseconds: the
                // machine converts, the model never does epoch arithmetic.
                let starts_at = match arguments.get("starts_at_local").and_then(Value::as_str) {
                    Some(text) => resolve_local_moment(text, &chrono::Local).map_err(|why| {
                        failure(
                            FailureCategory::Input,
                            "calendar_start_unresolvable",
                            why,
                            false,
                        )
                    })?,
                    None => arguments
                        .get("starts_at_unix_ms")
                        .and_then(Value::as_i64)
                        .ok_or_else(|| {
                            failure(
                                FailureCategory::Input,
                                "calendar_start_missing",
                                "An event needs the moment it starts — 'starts_at_local' \
                                 (YYYY-MM-DD HH:MM, his clock) is the reliable way to give it.",
                                false,
                            )
                        })?,
                };
                let ends_at = match arguments.get("ends_at_local").and_then(Value::as_str) {
                    Some(text) => resolve_local_moment(text, &chrono::Local).map_err(|why| {
                        failure(
                            FailureCategory::Input,
                            "calendar_end_unresolvable",
                            why,
                            false,
                        )
                    })?,
                    // No end named anywhere: an hour, the descriptor says so.
                    None => match arguments.get("ends_at_unix_ms").and_then(Value::as_i64) {
                        Some(ms) => ms,
                        None => starts_at.saturating_add(60 * 60_000),
                    },
                };
                let draft = eevee_runtime::calendar::validate_draft(
                    arguments
                        .get("title")
                        .and_then(Value::as_str)
                        .unwrap_or_default(),
                    starts_at,
                    ends_at,
                    arguments
                        .get("location")
                        .and_then(Value::as_str)
                        .unwrap_or_default(),
                    arguments
                        .get("calendar")
                        .and_then(Value::as_str)
                        .unwrap_or_default(),
                    now,
                )
                .map_err(|refusal| {
                    failure(
                        FailureCategory::Input,
                        refusal.code(),
                        refusal.message(),
                        false,
                    )
                })?;
                port.create(
                    &draft,
                    arguments
                        .get("allow_conflict")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                )
            };
            outcome.map_err(|message| {
                // The bridge's own refusal codes travel out unchanged, the way
                // the reminder tier's do, so "that lands on top of the standup"
                // and "I can't see your calendar" reach him as themselves
                // rather than as one generic failure.
                let (code, message) = message
                    .split_once('|')
                    .map_or(("calendar_failed", message.as_str()), |(code, rest)| {
                        (code, rest)
                    });
                failure(
                    FailureCategory::Input,
                    // Leaked into a 'static slot for the reason the reminder
                    // tier's is: failure codes are matched on by the retry
                    // policy and must outlive this frame. The set is bounded by
                    // `CalendarWriteFailure` and `CalendarAccess`.
                    Box::leak(code.to_string().into_boxed_str()),
                    message,
                    false,
                )
            })
        }
        // Routed away from here by `ExecutorBackedTool::route`, because it is
        // the only executor that finishes outside this process. Reaching this
        // arm means a caller ignored the route table, and inventing a result
        // would be the exact lie `presentation_bridge` exists to prevent.
        ExecutorBackedTool::PresentationShowSurface | ExecutorBackedTool::PresentationCompose => {
            Err(failure(
                FailureCategory::ToolUnavailable,
                "presentation_wrong_route",
                "A view change cannot be run from the goal-tool path; it needs the window.",
                false,
            ))
        }
        // Routed away by `ExecutorBackedTool::route`, exactly as presentation
        // is. These drive Hermes worker agents and the rankforge CLI and run for
        // minutes; reaching this arm means a caller ignored the route table, and
        // inventing a receipt for a video that was never made would be the same
        // lie in a new place.
        ExecutorBackedTool::RankforgeProduceDraft
        | ExecutorBackedTool::RankforgePublish
        | ExecutorBackedTool::RankforgeChannelReport
        | ExecutorBackedTool::RankforgeChannelStatus
        | ExecutorBackedTool::RankforgeCrewStatus
        | ExecutorBackedTool::EngineerInvestigate
        | ExecutorBackedTool::MarketingCreateCampaignDraft
        | ExecutorBackedTool::AgentFindSpecialists => Err(failure(
            FailureCategory::ToolUnavailable,
            "pipeline_wrong_route",
            "The content pipeline cannot be run from the goal-tool path; it needs the app.",
            false,
        )),
        ExecutorBackedTool::MemoryRecall => recall_memory(invocation, context),
        // Routed to the desktop pipeline, which has the process boundary this
        // path does not. Reaching here means the route table and the dispatcher
        // disagree — a bug worth failing loudly for.
        ExecutorBackedTool::AgentJobs | ExecutorBackedTool::AgentCancel => Err(failure(
            FailureCategory::ToolUnavailable,
            "agent_jobs_need_the_desktop_path",
            "Reading or stopping a deputy needs the process that owns them",
            false,
        )),
        ExecutorBackedTool::AgentDispatch => Err(failure(
            FailureCategory::ToolUnavailable,
            "dispatch_needs_the_desktop_path",
            "Dispatching a deputy needs the process that owns the agent runtime",
            false,
        )),
        ExecutorBackedTool::RankforgeCancelRun => Err(failure(
            FailureCategory::ToolUnavailable,
            "cancel_needs_the_desktop_path",
            "Cancelling a content run needs the process that is running it",
            false,
        )),
        ExecutorBackedTool::MediaControl => Err(failure(
            FailureCategory::ToolUnavailable,
            "media_needs_the_desktop_path",
            "Playback control cannot be run from the goal-tool path",
            false,
        )),
        ExecutorBackedTool::ReminderSet
        | ExecutorBackedTool::ReminderList
        | ExecutorBackedTool::ReminderCancel => {
            let port = context.reminders.as_ref().ok_or_else(|| {
                failure(
                    FailureCategory::ToolUnavailable,
                    "reminders_unavailable",
                    "This execution context holds no reminder list",
                    false,
                )
            })?;
            let arguments = &invocation.action.arguments;
            let outcome = match tool {
                ExecutorBackedTool::ReminderSet => {
                    let text = arguments
                        .get("text")
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    // Absent rather than defaulted: a reminder with a made-up
                    // time is worse than one that was refused.
                    let due = arguments
                        .get("due_at_unix_ms")
                        .and_then(Value::as_u64)
                        .ok_or_else(|| {
                            failure(
                                FailureCategory::Input,
                                "reminder_time_missing",
                                "A reminder needs the moment it is due.",
                                false,
                            )
                        })?;
                    port.set(text, due)
                }
                ExecutorBackedTool::ReminderList => port.list(),
                _ => {
                    let id = arguments
                        .get("reminder_id")
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    port.cancel(id)
                }
            };
            outcome.map_err(|message| {
                // The runtime's own refusal codes travel out unchanged, so
                // "that time has already passed" reaches him as itself rather
                // than as a generic failure.
                let (code, message) = message
                    .split_once('|')
                    .map_or(("reminder_failed", message.as_str()), |(code, rest)| {
                        (code, rest)
                    });
                failure(
                    FailureCategory::Input,
                    // Leaked into a 'static slot, because failure codes are
                    // matched on by the retry policy and must outlive this
                    // frame. The set is bounded by ReminderError.
                    Box::leak(code.to_string().into_boxed_str()),
                    message,
                    false,
                )
            })
        }
        ExecutorBackedTool::RuntimeInspect => Ok(json!({
            "runtime_status": context.runtime.runtime_status,
            "kernel_status": context.runtime.kernel_status,
            "application_state": context.runtime.application_state,
        })),
        ExecutorBackedTool::ApplicationOpen => {
            let application = invocation
                .action
                .arguments
                .get("application")
                .and_then(Value::as_str)
                .ok_or_else(|| {
                    failure(
                        FailureCategory::Input,
                        "application_missing",
                        "Application display name is required",
                        false,
                    )
                })?;
            let receipt = super::open_application(application.to_string())
                .await
                .map_err(|message| {
                    failure(
                        FailureCategory::ApplicationState,
                        "application_launch_failed",
                        message,
                        true,
                    )
                })?;
            if !receipt.process_verified {
                return Err(failure(
                    FailureCategory::Verification,
                    "application_identity_unverified",
                    receipt.message,
                    true,
                ));
            }
            if !receipt.visibility_verified {
                return Err(failure(
                    FailureCategory::Verification,
                    "application_visibility_unverified",
                    receipt.message,
                    true,
                ));
            }
            Ok(application_open_output(&receipt))
        }
        ExecutorBackedTool::GoalWriteArtifact => write_goal_artifact(invocation, context),
        ExecutorBackedTool::WorkspaceReadFile => read_goal_artifact(invocation, context),
        ExecutorBackedTool::HermesConnectivity => {
            probe_hermes_connectivity(invocation, context).await
        }
        ExecutorBackedTool::CurrentInformationLookup => {
            let live = context.current_information.as_ref().ok_or_else(|| {
                failure(
                    FailureCategory::ToolUnavailable,
                    "live_lookup_context_missing",
                    "This execution context cannot reach the live-information gate",
                    false,
                )
            })?;
            super::execute_current_information_lookup(invocation, live).await
        }
        ExecutorBackedTool::WebReadPage => super::web_page::execute_read_page(invocation).await,
        ExecutorBackedTool::CodeRun => super::code_run::execute_run_code(invocation).await,
        ExecutorBackedTool::OwnerInterject => {
            let profile = context.owner_profile.as_ref().ok_or_else(|| {
                failure(
                    FailureCategory::ToolUnavailable,
                    "owner_profile_unavailable",
                    "This execution context has no voice to interject with",
                    false,
                )
            })?;
            let field = |name: &str| -> Result<String, eevee_actions::ExecutionFailure> {
                invocation
                    .action
                    .arguments
                    .get(name)
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .map(str::to_string)
                    .ok_or_else(|| {
                        failure(
                            FailureCategory::Input,
                            "interjection_incomplete",
                            format!("{name} is required"),
                            false,
                        )
                    })
            };
            let message = field("message")?;
            let why = field("why_it_cannot_wait")?;
            let score = |name: &str| -> Result<u8, eevee_actions::ExecutionFailure> {
                let value = invocation
                    .action
                    .arguments
                    .get(name)
                    .and_then(Value::as_u64)
                    .filter(|value| *value <= 100)
                    .ok_or_else(|| {
                        failure(
                            FailureCategory::Input,
                            "interruption_signal_invalid",
                            format!("{name} must be an integer from 0 through 100"),
                            false,
                        )
                    })?;
                Ok(value as u8)
            };
            let boolean = |name: &str| -> Result<bool, eevee_actions::ExecutionFailure> {
                invocation
                    .action
                    .arguments
                    .get(name)
                    .and_then(Value::as_bool)
                    .ok_or_else(|| {
                        failure(
                            FailureCategory::Input,
                            "interruption_context_invalid",
                            format!("{name} must be true or false"),
                            false,
                        )
                    })
            };
            // Bounded because this is spoken over something else. A paragraph
            // that cuts him off is worse than the line it interrupted.
            if message.chars().count() > 400 {
                return Err(failure(
                    FailureCategory::Input,
                    "interjection_too_long",
                    "An interjection is a sentence, not a briefing",
                    false,
                ));
            }
            let request = InterjectionRequest {
                message,
                why_it_cannot_wait: why,
                signals: InterruptionSignals {
                    urgency: score("urgency")?,
                    confidence: score("confidence")?,
                    consequence_of_waiting: score("consequence_of_waiting")?,
                    expected_helpfulness: score("expected_helpfulness")?,
                    uncertainty: score("uncertainty")?,
                    conversational_disruption: score("conversational_disruption")?,
                },
                connor_mid_sentence: boolean("connor_mid_sentence")?,
                pause_available: boolean("pause_available")?,
            };
            profile.interject(&request).map_err(|detail| {
                failure(
                    FailureCategory::ApplicationState,
                    "interjection_not_delivered",
                    detail,
                    true,
                )
            })
        }
        ExecutorBackedTool::OwnerText => execute_owner_text(invocation, context).await,
        ExecutorBackedTool::OwnerSetLocation => {
            let profile = context.owner_profile.as_ref().ok_or_else(|| {
                failure(
                    FailureCategory::ToolUnavailable,
                    "owner_profile_unavailable",
                    "This execution context has nowhere to record his location",
                    false,
                )
            })?;
            let location = invocation
                .action
                .arguments
                .get("location")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .ok_or_else(|| {
                    failure(
                        FailureCategory::Input,
                        "location_missing",
                        "A location is required",
                        false,
                    )
                })?;
            // Bounded and shape-checked here rather than only in the profile
            // file: this is the other door onto the same value, and a
            // parenthetical that got rejected when read from `user.md` must not
            // be accepted when spoken.
            if location.chars().count() > 80 || location.contains(['(', ')', '<', '>']) {
                return Err(failure(
                    FailureCategory::Input,
                    "location_not_a_place",
                    "That does not read like a place name",
                    false,
                ));
            }
            profile.set_location(location).map_err(|detail| {
                failure(
                    FailureCategory::ApplicationState,
                    "location_not_recorded",
                    detail,
                    true,
                )
            })
        }
        // Both outside-world tools share one entry point for the reach check,
        // so a context with no network refuses in one place rather than in two
        // that could drift apart.
        ExecutorBackedTool::WeatherForecast | ExecutorBackedTool::PlacesSearch => {
            let world = context.outside_world.as_ref().ok_or_else(|| {
                failure(
                    FailureCategory::ToolUnavailable,
                    "outside_world_context_missing",
                    "This execution context cannot reach the outside world",
                    false,
                )
            })?;
            match tool {
                ExecutorBackedTool::WeatherForecast => {
                    super::outside_world::execute_weather_forecast(invocation, world).await
                }
                _ => super::outside_world::execute_places_search(invocation, world).await,
            }
        }
        // Both machine tiers share one entry point so that the kill switch, the
        // secret-hygiene gate, the approval check and the append-only record
        // are applied in exactly one place — an audit written per-executor
        // would eventually be an audit with a hole in it, and an approval
        // checked per-executor would eventually be one checked in four places
        // out of five.
        //
        // The authorization is handed down rather than assumed: this function's
        // caller has already validated it, and the mutation half validates it
        // again against the same action before touching anything.
        ExecutorBackedTool::MachineReadFile
        | ExecutorBackedTool::MachineSearchFiles
        | ExecutorBackedTool::MachineListDirectory
        | ExecutorBackedTool::MachineListProcesses
        | ExecutorBackedTool::MachineMemoryPressure
        | ExecutorBackedTool::MachineGitHistory
        | ExecutorBackedTool::MachineCurrentActivity
        | ExecutorBackedTool::MachineActivitySummary
        | ExecutorBackedTool::MachineLookAtScreen
        | ExecutorBackedTool::MachineInspectUi
        | ExecutorBackedTool::MachineUiAction
        | ExecutorBackedTool::MachineDriveApp
        | ExecutorBackedTool::MachineComputerSession
        | ExecutorBackedTool::InboxTriage
        | ExecutorBackedTool::VoiceLearnMine
        | ExecutorBackedTool::CareStatus
        | ExecutorBackedTool::CareNudge
        | ExecutorBackedTool::CareLogIntake
        | ExecutorBackedTool::MachineWriteFile
        | ExecutorBackedTool::MachineRunShell
        | ExecutorBackedTool::MachineTerminateProcess
        | ExecutorBackedTool::MachineGitCommit
        | ExecutorBackedTool::MachineGitPush => {
            super::machine_access::execute_machine_access_tool(
                tool,
                invocation,
                context.machine_access.as_ref(),
                context.authorization.as_ref(),
            )
            .await
        }
        // Briefing navigation has its own executor, with its own approval
        // binding and receipt shape; `lib.rs` routes it there on
        // `ExecutorBackedTool::route`. Arriving here means a caller routed it
        // wrongly — a wiring bug, and a distinct one from a tool nobody has
        // written an executor for, so it must not borrow that code.
        ExecutorBackedTool::BriefingPresent => Err(failure(
            FailureCategory::Unknown,
            "briefing_executor_misrouted",
            "Briefing navigation must run through its own registered executor",
            false,
        )),
        ExecutorBackedTool::ProjectCreate | ExecutorBackedTool::SkillPromoteVerifiedWorkflow => {
            Err(failure(
                FailureCategory::Unknown,
                "core_registry_executor_misrouted",
                "Core registry mutation must run through the registered content-pipeline route",
                false,
            ))
        }
    }
}

fn application_open_output(receipt: &super::ApplicationLaunchReceipt) -> Value {
    json!({
        "status": receipt.status,
        "application": receipt.application,
        "application_id": receipt.application_id,
        "bundle_path": receipt.bundle_path,
        "executable_path": receipt.executable_path,
        "process_verified": receipt.process_verified,
        "visibility_verified": receipt.visibility_verified,
        "frontmost": receipt.frontmost,
        "visible_window_count": receipt.visible_window_count,
        "window_reused": receipt.window_reused,
        "launch_requested": receipt.launch_requested,
        "visible_state_reference": receipt.visible_state_reference,
    })
}

/// Hand her words to the iMessage pipeline, which owns every boundary.
///
/// The executor deliberately knows almost nothing: the recipient pin and the
/// quiet-hours clock both live in `script/eevee-imessage-pipeline.py`, and this
/// function's job is to invoke its `send` leg, read back whether the text went
/// out now or queued for morning, and surface a failure — the one-time
/// Automation grant Messages requires shows up here as osascript's TCC error
/// on stderr, reported as the sentence it is rather than swallowed.
async fn execute_owner_text(
    invocation: &ToolInvocation,
    context: &GoalToolExecutionContext,
) -> Result<Value, ExecutionFailure> {
    let pipeline = context.owner_text.as_ref().ok_or_else(|| {
        failure(
            FailureCategory::ToolUnavailable,
            "imessage_pipeline_unavailable",
            "This execution context cannot reach the iMessage pipeline",
            false,
        )
    })?;
    let message = invocation
        .action
        .arguments
        .get("message")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| {
            failure(
                FailureCategory::Input,
                "message_missing",
                "A message is required",
                false,
            )
        })?;
    if message.chars().count() > 2_000 {
        return Err(failure(
            FailureCategory::Input,
            "message_too_long",
            "A text is a message, not an attachment",
            false,
        ));
    }
    let urgent = invocation
        .action
        .arguments
        .get("urgent")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let operation_digest = format!(
        "{:x}",
        Sha256::digest(invocation.invocation_id.as_str().as_bytes())
    );
    let operation_id = format!("remote.owner.{}", &operation_digest[..32]);
    let payload_digest = format!("{:x}", Sha256::digest(message.as_bytes()));
    let started_at = now_unix_ms();
    pipeline
        .delivery
        .enqueue(&operation_id, &payload_digest, started_at)
        .map_err(|error| {
            failure(
                FailureCategory::ApplicationState,
                "remote_delivery_not_durable",
                format!("The outbound text could not be recorded durably: {error}"),
                false,
            )
        })?;
    pipeline
        .delivery
        .transition(
            &operation_id,
            eevee_runtime::domains::RemoteDeliveryState::Attempted,
            None,
            None,
            started_at,
        )
        .map_err(|error| {
            failure(
                FailureCategory::ApplicationState,
                "remote_delivery_attempt_not_durable",
                format!("The outbound text attempt could not be recorded durably: {error}"),
                false,
            )
        })?;

    let mut command = tokio::process::Command::new("/usr/bin/python3");
    command
        .arg(&pipeline.script_path)
        .arg("send")
        .arg("--text")
        .arg(message)
        .arg("--operation-id")
        .arg(&operation_id)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    if urgent {
        command.arg("--urgent");
    }
    let ran = match tokio::time::timeout(Duration::from_secs(40), command.output()).await {
        Err(_) => {
            let detail = "The iMessage pipeline did not answer in time".to_string();
            let _ = pipeline.delivery.transition(
                &operation_id,
                eevee_runtime::domains::RemoteDeliveryState::Failed,
                None,
                Some(detail.clone()),
                now_unix_ms(),
            );
            return Err(failure(
                FailureCategory::Timeout,
                "imessage_send_timeout",
                detail,
                true,
            ));
        }
        Ok(Err(error)) => {
            let detail = format!("The iMessage pipeline could not be started: {error}");
            let _ = pipeline.delivery.transition(
                &operation_id,
                eevee_runtime::domains::RemoteDeliveryState::Failed,
                None,
                Some(detail.clone()),
                now_unix_ms(),
            );
            return Err(failure(
                FailureCategory::ToolUnavailable,
                "imessage_pipeline_unreachable",
                detail,
                false,
            ));
        }
        Ok(Ok(ran)) => ran,
    };
    if !ran.status.success() {
        // The stderr tail is the useful half: osascript's refusal names the
        // missing Automation grant in one sentence, and that sentence is the
        // owner's morning click.
        let stderr = String::from_utf8_lossy(&ran.stderr);
        let tail = stderr
            .lines()
            .rev()
            .find(|line| !line.trim().is_empty())
            .unwrap_or("no error output")
            .chars()
            .take(500)
            .collect::<String>();
        let detail = format!("The iMessage pipeline refused the text: {tail}");
        let _ = pipeline.delivery.transition(
            &operation_id,
            eevee_runtime::domains::RemoteDeliveryState::Failed,
            None,
            Some(detail.clone()),
            now_unix_ms(),
        );
        return Err(failure(
            FailureCategory::ApplicationState,
            "imessage_send_failed",
            detail,
            true,
        ));
    }
    let report = serde_json::from_slice::<Value>(&ran.stdout).map_err(|_| {
        failure(
            FailureCategory::Verification,
            "imessage_send_unconfirmed",
            "The iMessage pipeline exited cleanly without a readable receipt",
            true,
        )
    })?;
    let disposition = report
        .get("disposition")
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| {
            failure(
                FailureCategory::Verification,
                "imessage_send_unconfirmed",
                "The iMessage pipeline exited cleanly without reporting a disposition",
                true,
            )
        })?;
    if report.get("operation_id").and_then(Value::as_str) != Some(operation_id.as_str()) {
        return Err(failure(
            FailureCategory::Verification,
            "imessage_operation_mismatch",
            "The iMessage pipeline receipt names a different outbound operation",
            false,
        ));
    }
    let (status, detail) = match disposition.as_str() {
        "sent" => {
            let provider_receipt = report
                .get("provider_receipt")
                .and_then(Value::as_str)
                .filter(|receipt| !receipt.is_empty())
                .ok_or_else(|| {
                    failure(
                        FailureCategory::Verification,
                        "imessage_provider_receipt_missing",
                        "Messages accepted the request without a correlated provider receipt",
                        true,
                    )
                })?;
            pipeline.delivery.transition(
                &operation_id,
                eevee_runtime::domains::RemoteDeliveryState::ProviderAccepted,
                Some(provider_receipt.to_string()),
                None,
                now_unix_ms(),
            ).map_err(|error| failure(
                FailureCategory::Verification,
                "remote_delivery_acceptance_not_durable",
                format!("Messages accepted the text but Core could not persist its receipt: {error}"),
                false,
            ))?;
            ("sent", "Handed to Messages for delivery to the owner")
        }
        "queued" => {
            pipeline
                .delivery
                .transition(
                    &operation_id,
                    eevee_runtime::domains::RemoteDeliveryState::Queued,
                    None,
                    None,
                    now_unix_ms(),
                )
                .map_err(|error| {
                    failure(
                        FailureCategory::ApplicationState,
                        "remote_delivery_queue_not_durable",
                        format!(
                            "The text was queued but Core could not persist that state: {error}"
                        ),
                        false,
                    )
                })?;
            (
                "queued",
                "Quiet hours or transport unavailable: queued for retry",
            )
        }
        other => {
            return Err(failure(
                FailureCategory::Verification,
                "imessage_send_unconfirmed",
                format!("The iMessage pipeline reported an unknown disposition '{other}'"),
                true,
            ));
        }
    };
    Ok(json!({
        "status": status,
        "detail": detail,
        "operation_id": operation_id,
        "completed_at_unix_ms": now_unix_ms(),
    }))
}

/// Run the bounded Hermes worker connectivity probe.
///
/// The descriptor takes no input — the objective and the exact proof string the
/// worker must echo back are fixed constants — so the whole executor is: get a
/// stable call id, ask the probe, and refuse anything that is not a verified
/// receipt.
///
/// It fails rather than returning `verified: false`, matching the application
/// executor above: an executor that could not confirm its own effect reports a
/// failure, it does not hand back a receipt that says nothing happened. The
/// descriptor's `ProviderReceipt { required_field: "verified" }` check then
/// re-confirms the same fact independently, downstream of this function.
/// Look up what Eevee already knows.
///
/// Refuses rather than answering when no runtime is reachable. "Nothing found"
/// is a claim about the owner's memory; "I could not look" is a claim about
/// this executor, and reporting the second as the first would let a scheduler
/// process tell him he never mentioned something he did.
fn recall_memory(
    invocation: &ToolInvocation,
    context: &GoalToolExecutionContext,
) -> Result<Value, ExecutionFailure> {
    let port = context.memory_recall.as_ref().ok_or_else(|| {
        failure(
            FailureCategory::ToolUnavailable,
            "memory_recall_unavailable_here",
            "This execution context has no memory to search, so it will not answer as though it looked",
            false,
        )
    })?;
    let request: eevee_runtime::MemoryRecallRequest =
        serde_json::from_value(invocation.action.arguments.clone()).map_err(|error| {
            failure(
                FailureCategory::Input,
                "memory_recall_input_rejected",
                format!("Eevee could not read that memory lookup: {error}"),
                false,
            )
        })?;
    if request.query.trim().is_empty() {
        return Err(failure(
            FailureCategory::Input,
            "memory_recall_input_rejected",
            "A memory lookup needs something to look for",
            false,
        ));
    }
    let response = port.recall(request).map_err(|error| {
        failure(
            FailureCategory::Unknown,
            "memory_recall_failed",
            error,
            true,
        )
    })?;
    serde_json::to_value(response).map_err(|error| {
        failure(
            FailureCategory::Verification,
            "memory_recall_failed",
            format!("Eevee could not serialize the memory lookup: {error}"),
            false,
        )
    })
}

async fn probe_hermes_connectivity(
    invocation: &ToolInvocation,
    context: &GoalToolExecutionContext,
) -> Result<Value, ExecutionFailure> {
    let probe = context.hermes_connectivity.as_ref().ok_or_else(|| {
        failure(
            FailureCategory::Environment,
            "hermes_probe_unavailable_here",
            "This execution context cannot reach the Hermes worker runtime",
            false,
        )
    })?;
    let receipt = probe
        .probe(&connectivity_call_id(invocation.invocation_id.as_str()))
        .await
        .map_err(|message| {
            failure(
                FailureCategory::Dependency,
                "hermes_probe_failed",
                format!("The Hermes connectivity probe could not be run: {message}"),
                true,
            )
        })?;
    let status = serde_json::to_value(receipt.status)
        .ok()
        .and_then(|value| value.as_str().map(str::to_string))
        .ok_or_else(|| {
            failure(
                FailureCategory::Verification,
                "hermes_probe_status_unreadable",
                "The Hermes connectivity probe returned an unreadable status",
                false,
            )
        })?;
    if !receipt.verified {
        // Blocked means the probe never ran — the capability policy refused it,
        // or the worker runtime is not installed. Neither changes by trying
        // again inside the same goal, so this code is kept out of the
        // descriptor's retryable list while the others stay in it.
        let (code, retryable) = if receipt.status == AgentTaskStatus::Blocked {
            ("hermes_runtime_unavailable", false)
        } else {
            ("hermes_connectivity_unverified", true)
        };
        return Err(failure(
            FailureCategory::Dependency,
            code,
            format!("The Hermes connectivity probe ended '{status}' without its exact proof"),
            retryable,
        ));
    }
    Ok(json!({"status": status, "verified": true}))
}

/// A call id the probe's own validation will accept.
///
/// The probe builds its task id as `hermes-connectivity-{call_id}` and the
/// agent runtime keys duplicate-task rejection off that, so the id has to be
/// stable for one invocation and unique across invocations. Invocation ids are
/// already both, but they admit `:` and run to 160 bytes and the probe's
/// alphabet is narrower, so anything that would not survive it is replaced by a
/// digest of the whole id — which preserves both properties rather than
/// truncating away the uniqueness.
fn connectivity_call_id(invocation_id: &str) -> String {
    let acceptable = !invocation_id.is_empty()
        && invocation_id.len() <= 96
        && invocation_id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'));
    if acceptable {
        return invocation_id.to_string();
    }
    let digest = format!("{:x}", Sha256::digest(invocation_id.as_bytes()));
    format!("invocation-{}", &digest[..40])
}

fn write_goal_artifact(
    invocation: &ToolInvocation,
    context: &GoalToolExecutionContext,
) -> Result<Value, ExecutionFailure> {
    let relative_path = invocation
        .action
        .arguments
        .get("relative_path")
        .and_then(Value::as_str)
        .ok_or_else(|| {
            failure(
                FailureCategory::Input,
                "artifact_path_missing",
                "Artifact relative path is required",
                false,
            )
        })?;
    let content = invocation
        .action
        .arguments
        .get("content")
        .and_then(Value::as_str)
        .ok_or_else(|| {
            failure(
                FailureCategory::Input,
                "artifact_content_missing",
                "Artifact content is required",
                false,
            )
        })?;
    let path = scoped_artifact_path(&context.artifact_root, relative_path, true)?;
    let parent = path.parent().ok_or_else(|| {
        failure(
            FailureCategory::Input,
            "artifact_path_invalid",
            "Artifact path has no parent directory",
            false,
        )
    })?;
    std::fs::create_dir_all(parent).map_err(|error| {
        failure(
            FailureCategory::Permission,
            "artifact_directory_unwritable",
            format!("Could not prepare the private artifact directory: {error}"),
            true,
        )
    })?;
    let canonical_root = context.artifact_root.canonicalize().map_err(|error| {
        failure(
            FailureCategory::Environment,
            "artifact_root_unresolved",
            format!("Private goal artifact storage could not be resolved: {error}"),
            true,
        )
    })?;
    reject_symlink_components(&canonical_root, &path)?;
    let temporary = path.with_extension(format!("eevee-tmp-{}", invocation.invocation_id.as_str()));
    std::fs::write(&temporary, content.as_bytes()).map_err(|error| {
        failure(
            FailureCategory::Permission,
            "artifact_write_failed",
            format!("Could not write the private goal artifact: {error}"),
            true,
        )
    })?;
    std::fs::rename(&temporary, &path).map_err(|error| {
        let _ = std::fs::remove_file(&temporary);
        failure(
            FailureCategory::Environment,
            "artifact_commit_failed",
            format!("Could not atomically commit the private goal artifact: {error}"),
            true,
        )
    })?;
    let stored = std::fs::read(&path).map_err(|error| {
        failure(
            FailureCategory::Verification,
            "artifact_readback_failed",
            format!("Could not read the written artifact back: {error}"),
            true,
        )
    })?;
    let expected = Sha256::digest(content.as_bytes());
    let observed = Sha256::digest(&stored);
    if observed != expected {
        return Err(failure(
            FailureCategory::Verification,
            "artifact_digest_mismatch",
            "The written artifact did not match the approved bytes",
            false,
        ));
    }
    Ok(json!({
        "status": "written",
        "relative_path": relative_path,
        "sha256": format!("{observed:x}"),
        "bytes": stored.len(),
    }))
}

fn read_goal_artifact(
    invocation: &ToolInvocation,
    context: &GoalToolExecutionContext,
) -> Result<Value, ExecutionFailure> {
    let relative_path = invocation
        .action
        .arguments
        .get("relative_path")
        .and_then(Value::as_str)
        .ok_or_else(|| {
            failure(
                FailureCategory::Input,
                "artifact_path_missing",
                "Artifact relative path is required",
                false,
            )
        })?;
    let path = scoped_artifact_path(&context.artifact_root, relative_path, false)?;
    let stored = std::fs::read(&path).map_err(|error| {
        let (category, code) = if error.kind() == std::io::ErrorKind::NotFound {
            (FailureCategory::Dependency, "artifact_not_found")
        } else {
            (FailureCategory::Permission, "artifact_read_failed")
        };
        failure(
            category,
            code,
            format!("Could not read private goal artifact '{relative_path}': {error}"),
            true,
        )
    })?;
    let truncated = stored.len() > MAX_ARTIFACT_READ_BYTES;
    let visible = &stored[..stored.len().min(MAX_ARTIFACT_READ_BYTES)];
    let content = std::str::from_utf8(visible).map_err(|_| {
        failure(
            FailureCategory::Input,
            "artifact_not_utf8",
            "Private goal artifact is not valid UTF-8",
            false,
        )
    })?;
    Ok(json!({
        "status": "read",
        "relative_path": relative_path,
        "content": content,
        "sha256": format!("{:x}", Sha256::digest(&stored)),
        "truncated": truncated,
    }))
}

fn scoped_artifact_path(
    root: &Path,
    relative_path: &str,
    allow_missing: bool,
) -> Result<PathBuf, ExecutionFailure> {
    let relative = Path::new(relative_path);
    if relative.is_absolute()
        || relative.components().next().is_none()
        || relative
            .components()
            .any(|component| !matches!(component, Component::Normal(_)))
    {
        return Err(failure(
            FailureCategory::Input,
            "artifact_path_out_of_scope",
            "Artifact paths must be relative normal path components",
            false,
        ));
    }
    std::fs::create_dir_all(root).map_err(|error| {
        failure(
            FailureCategory::Permission,
            "artifact_root_unavailable",
            format!("Private goal artifact storage is unavailable: {error}"),
            true,
        )
    })?;
    let canonical_root = root.canonicalize().map_err(|error| {
        failure(
            FailureCategory::Environment,
            "artifact_root_unresolved",
            format!("Private goal artifact storage could not be resolved: {error}"),
            true,
        )
    })?;
    let joined = canonical_root.join(relative);
    if !allow_missing && joined.exists() {
        let canonical = joined.canonicalize().map_err(|error| {
            failure(
                FailureCategory::Permission,
                "artifact_path_unresolved",
                format!("Artifact path could not be resolved: {error}"),
                false,
            )
        })?;
        if !canonical.starts_with(&canonical_root) {
            return Err(failure(
                FailureCategory::Permission,
                "artifact_path_out_of_scope",
                "Artifact resolved outside Eevee's private goal directory",
                false,
            ));
        }
        return Ok(canonical);
    }
    if !joined.starts_with(&canonical_root) {
        return Err(failure(
            FailureCategory::Input,
            "artifact_path_out_of_scope",
            "Artifact path escaped Eevee's private goal directory",
            false,
        ));
    }
    Ok(joined)
}

fn reject_symlink_components(root: &Path, target: &Path) -> Result<(), ExecutionFailure> {
    let mut cursor = root.to_path_buf();
    let relative = target.strip_prefix(root).map_err(|_| {
        failure(
            FailureCategory::Permission,
            "artifact_path_out_of_scope",
            "Artifact path escaped Eevee's private goal directory",
            false,
        )
    })?;
    for component in relative.components() {
        let Component::Normal(part) = component else {
            return Err(failure(
                FailureCategory::Input,
                "artifact_path_out_of_scope",
                "Artifact path contained an unsafe component",
                false,
            ));
        };
        cursor.push(part);
        if let Ok(metadata) = std::fs::symlink_metadata(&cursor)
            && metadata.file_type().is_symlink()
        {
            return Err(failure(
                FailureCategory::Permission,
                "artifact_symlink_rejected",
                "Eevee refuses symlinks in private goal artifact paths",
                false,
            ));
        }
    }
    Ok(())
}

async fn execute_with_timeout<F>(
    invocation: &ToolInvocation,
    timeout: Duration,
    future: F,
) -> ToolInvocationReceipt
where
    F: Future<Output = Result<Value, ExecutionFailure>>,
{
    let started_at = now_unix_ms();
    match tokio::time::timeout(timeout, future).await {
        Ok(Ok(output)) => ToolInvocationReceipt {
            invocation_id: invocation.invocation_id.clone(),
            outcome: ToolInvocationOutcome::Succeeded,
            output: Some(output),
            failure: None,
            started_at_unix_ms: started_at,
            completed_at_unix_ms: now_unix_ms(),
            provider_receipt_id: None,
        },
        Ok(Err(error)) => ToolInvocationReceipt {
            invocation_id: invocation.invocation_id.clone(),
            outcome: ToolInvocationOutcome::Failed,
            output: None,
            failure: Some(error),
            started_at_unix_ms: started_at,
            completed_at_unix_ms: now_unix_ms(),
            provider_receipt_id: None,
        },
        Err(_) => ToolInvocationReceipt {
            invocation_id: invocation.invocation_id.clone(),
            outcome: ToolInvocationOutcome::TimedOut,
            output: None,
            failure: Some(failure(
                FailureCategory::Timeout,
                "tool_timeout",
                format!(
                    "Tool '{}' exceeded its {} ms timeout",
                    invocation.action.tool_id, invocation.action.timeout_ms
                ),
                true,
            )),
            started_at_unix_ms: started_at,
            completed_at_unix_ms: now_unix_ms(),
            provider_receipt_id: None,
        },
    }
}

/// A moment the model names as local wall clock, resolved by the machine.
///
/// The model used to be asked for raw epoch milliseconds and did the
/// conversion in its head — which is how a "2:45 pm today" lunch landed 22
/// hours away on 2026-08-08. The machine owns a real clock and a real
/// timezone database; arithmetic belongs here. Generic over the timezone so
/// tests pin a fixed offset instead of inheriting the machine's.
fn resolve_local_moment<Tz: chrono::TimeZone>(text: &str, tz: &Tz) -> Result<i64, String> {
    let naive = chrono::NaiveDateTime::parse_from_str(text.trim(), "%Y-%m-%d %H:%M")
        .map_err(|_| format!("'{text}' is not a YYYY-MM-DD HH:MM wall-clock time"))?;
    match tz.from_local_datetime(&naive) {
        // A fall-back repeat (DST ending) has two readings; the earlier one is
        // what a person naming a clock time means.
        chrono::LocalResult::Single(at) | chrono::LocalResult::Ambiguous(at, _) => {
            Ok(at.timestamp_millis())
        }
        chrono::LocalResult::None => Err(format!(
            "'{text}' does not exist here that day — a DST jump skips it; name a nearby time"
        )),
    }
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

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis().min(u64::MAX as u128) as u64)
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use eevee_actions::{AttemptId, GoalId, IdempotencyBehavior, InvocationId, StepId, ToolAction};
    use eevee_runtime::ToolExecutorRoute;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_TEMP: AtomicU64 = AtomicU64::new(1);

    /// The resolver is pinned to a fixed offset, never the machine's zone —
    /// a test that changes answers when CI moves timezones is the exact bug
    /// class this helper exists to kill.
    #[test]
    fn local_moments_resolve_on_the_given_clock_not_the_models_arithmetic() {
        let edt = chrono::FixedOffset::west_opt(4 * 3600).unwrap();
        // 2026-08-08 14:45 EDT — the lunch that landed 22 hours away when the
        // model computed the epoch itself. 18:45 UTC = 1786214700000.
        assert_eq!(
            resolve_local_moment("2026-08-08 14:45", &edt),
            Ok(1_786_214_700_000)
        );
        // Whitespace is trimmed, not meaningful.
        assert_eq!(
            resolve_local_moment("  2026-08-08 14:45  ", &edt),
            Ok(1_786_214_700_000)
        );
    }

    #[test]
    fn a_malformed_local_moment_is_refused_in_words() {
        let edt = chrono::FixedOffset::west_opt(4 * 3600).unwrap();
        for wrong in ["2:45 pm", "2026-08-08T14:45", "tomorrow 14:45", ""] {
            let refusal = resolve_local_moment(wrong, &edt).unwrap_err();
            assert!(refusal.contains("YYYY-MM-DD HH:MM"), "{wrong}: {refusal}");
        }
    }

    fn temp_root() -> PathBuf {
        std::env::temp_dir().join(format!(
            "eevee-goal-tools-{}-{}",
            std::process::id(),
            NEXT_TEMP.fetch_add(1, Ordering::Relaxed)
        ))
    }

    fn invocation(registry: &ToolRegistry, tool_id: &str, arguments: Value) -> ToolInvocation {
        let descriptor = registry.descriptor(tool_id).unwrap();
        let key = (descriptor.idempotency == IdempotencyBehavior::Keyed)
            .then(|| "test-idempotency-key".into());
        ToolInvocation {
            invocation_id: InvocationId::new("invocation-1").unwrap(),
            goal_id: GoalId::new("goal-1").unwrap(),
            step_id: StepId::new("step-1").unwrap(),
            attempt_id: AttemptId::new("attempt-1").unwrap(),
            action: ToolAction::from_descriptor(descriptor, arguments, key).unwrap(),
            context_fingerprint: "context-v1".into(),
            requested_at_unix_ms: 1,
        }
    }

    /// A stand-in for the Hermes worker runtime.
    ///
    /// The real probe starts a process and writes a mission-control record, so
    /// nothing here may call it. This returns whatever the test asked for and
    /// records the call id it was given, which is the only part of the
    /// executor's side of the contract not visible in its return value.
    /// A memory port that reaches a store and finds nothing.
    ///
    /// Empty rather than populated on purpose: the reaches-an-executor sweep
    /// asserts that a real executor ran, and finding nothing is a *successful*
    /// lookup under this tool's own contract. Returning invented memories to
    /// make the probe look busier would make the sweep assert something untrue.
    #[derive(Debug)]
    struct EmptyMemoryPort;

    impl MemoryRecallPort for EmptyMemoryPort {
        fn recall(
            &self,
            request: eevee_runtime::MemoryRecallRequest,
        ) -> Result<eevee_runtime::MemoryRecallResponse, String> {
            Ok(eevee_runtime::MemoryRecallResponse {
                status: "recalled".into(),
                query: request.query,
                resolved_window: None,
                memories: Vec::new(),
                exchanges: Vec::new(),
                found_nothing: true,
                memory_disabled: false,
            })
        }
    }

    #[derive(Debug)]
    struct FakeHermesProbe {
        result: Result<HermesConnectivityReceipt, String>,
        call_ids: std::sync::Mutex<Vec<String>>,
    }

    impl FakeHermesProbe {
        fn returning(result: Result<HermesConnectivityReceipt, String>) -> Arc<Self> {
            Arc::new(Self {
                result,
                call_ids: std::sync::Mutex::new(Vec::new()),
            })
        }

        fn verified() -> Arc<Self> {
            Self::returning(Ok(HermesConnectivityReceipt {
                status: AgentTaskStatus::Completed,
                verified: true,
            }))
        }

        fn blocked() -> Arc<Self> {
            Self::returning(Ok(HermesConnectivityReceipt {
                status: AgentTaskStatus::Blocked,
                verified: false,
            }))
        }
    }

    impl HermesConnectivityProbe for FakeHermesProbe {
        fn probe<'a>(
            &'a self,
            call_id: &'a str,
        ) -> Pin<Box<dyn Future<Output = Result<HermesConnectivityReceipt, String>> + Send + 'a>>
        {
            self.call_ids.lock().unwrap().push(call_id.to_string());
            Box::pin(async move { self.result.clone() })
        }
    }

    /// An in-memory calendar for the sweep, with the real conflict rule.
    ///
    /// Real behaviour rather than a canned "created", for the reason the fake
    /// reminder list has real behaviour: the sweep exists to prove the executor
    /// ran, and a port that always succeeded would hide a tool wired to the
    /// wrong verb. It reuses `eevee_runtime::calendar::conflicts` rather than
    /// reimplementing it, so a test that passes here is testing the rule the
    /// live bridge applies.
    #[derive(Debug, Default)]
    struct FakeCalendarPort {
        events: std::sync::Mutex<Vec<eevee_runtime::calendar::CalendarEvent>>,
    }

    impl FakeCalendarPort {
        fn holding(events: Vec<eevee_runtime::calendar::CalendarEvent>) -> Self {
            Self {
                events: std::sync::Mutex::new(events),
            }
        }
    }

    impl CalendarPort for FakeCalendarPort {
        fn delete(&self, event_id: &str) -> Result<Value, String> {
            // The fake holds no store; every id is already gone, which is the
            // success shape the executor must pass through untouched.
            Ok(serde_json::json!({
                "status": "deleted",
                "event_id": event_id,
                "title": "",
                "was_present": false,
            }))
        }

        fn agenda(&self, days: Option<i64>) -> Result<Value, String> {
            let now = i64::try_from(now_unix_ms()).unwrap_or(i64::MAX);
            eevee_runtime::calendar::agenda_window(now, days)
                .map_err(|refusal| format!("{}|{}", refusal.code(), refusal.message()))?;
            let agenda =
                eevee_runtime::calendar::build_agenda(self.events.lock().unwrap().clone(), now);
            Ok(json!({
                "status": "listed",
                "in_progress": agenda.in_progress,
                "upcoming": agenda.upcoming,
                "found_nothing": agenda.found_nothing,
                "truncated": agenda.truncated,
            }))
        }

        fn create(&self, draft: &EventDraft, allow_conflict: bool) -> Result<Value, String> {
            let mut events = self.events.lock().unwrap();
            let clashes: Vec<eevee_runtime::calendar::CalendarEvent> =
                eevee_runtime::calendar::conflicts(&events, draft)
                    .into_iter()
                    .cloned()
                    .collect();
            if !clashes.is_empty() && !allow_conflict {
                return Err(format!(
                    "calendar_conflict|That lands on top of {}.",
                    clashes[0].title
                ));
            }
            let event = eevee_runtime::calendar::CalendarEvent {
                id: format!("fake-event-{}", events.len()),
                title: draft.title.clone(),
                calendar: if draft.calendar.is_empty() {
                    "Home".into()
                } else {
                    draft.calendar.clone()
                },
                starts_at_unix_ms: draft.starts_at_unix_ms,
                ends_at_unix_ms: draft.ends_at_unix_ms,
                all_day: false,
                location: draft.location.clone(),
            };
            events.push(event.clone());
            Ok(json!({
                "status": "created",
                "event_id": event.id,
                "title": event.title,
                "calendar": event.calendar,
                "starts_at_unix_ms": event.starts_at_unix_ms,
                "ends_at_unix_ms": event.ends_at_unix_ms,
                "wrote_over": clashes,
            }))
        }
    }

    /// An in-memory reminder list for the sweep.
    ///
    /// Real behaviour rather than a canned "ok": the sweep exists to prove the
    /// executor ran, and a port that always succeeded would hide a tool wired
    /// to the wrong verb.
    #[derive(Debug, Default)]
    struct FakeReminderPort {
        reminders: std::sync::Mutex<eevee_runtime::reminders::Reminders>,
    }

    #[derive(Debug)]
    struct FakeOwnerProfilePort;

    impl OwnerProfilePort for FakeOwnerProfilePort {
        fn interject(&self, request: &InterjectionRequest) -> Result<Value, String> {
            Ok(json!({
                "status": "interjected",
                "detail": request.message,
                "completed_at_unix_ms": 0,
            }))
        }

        fn set_location(&self, location: &str) -> Result<Value, String> {
            Ok(json!({
                "status": "remembered",
                "location": location,
                "completed_at_unix_ms": 0,
            }))
        }
    }

    impl ReminderPort for FakeReminderPort {
        fn set(&self, text: &str, due_at_unix_ms: u64) -> Result<Value, String> {
            let mut list = self.reminders.lock().unwrap();
            let reminder = list
                .set(text, due_at_unix_ms, 0)
                .map_err(|error| format!("{}|{}", error.code(), error.message()))?;
            Ok(json!({
                "status": "set",
                "reminder_id": reminder.id,
                "text": reminder.text,
                "due_at_unix_ms": reminder.due_at_unix_ms,
            }))
        }

        fn list(&self) -> Result<Value, String> {
            let list = self.reminders.lock().unwrap();
            Ok(json!({
                "status": "listed",
                "found_nothing": list.outstanding().is_empty(),
                "reminders": [],
            }))
        }

        fn cancel(&self, reminder_id: &str) -> Result<Value, String> {
            let mut list = self.reminders.lock().unwrap();
            let reminder = list
                .cancel(reminder_id)
                .map_err(|error| format!("{}|{}", error.code(), error.message()))?;
            Ok(json!({
                "status": "cancelled",
                "reminder_id": reminder.id,
                "text": reminder.text,
            }))
        }
    }

    fn context(root: PathBuf) -> GoalToolExecutionContext {
        // The machine-access tier needs somewhere to write its record before it
        // will read anything, so the shared context supplies a recorder and a
        // control directory with no control file in it — which resolves the
        // kill switch to its default, enabled.
        std::fs::create_dir_all(&root).ok();
        let (machine_access, _) = crate::machine_access::testing::recording_context(root.clone());
        GoalToolExecutionContext {
            owner_profile: Some(Arc::new(FakeOwnerProfilePort)),
            // None, and load-bearing: the executor sweep drives every
            // available tool for real, and this is what keeps its probe off
            // the owner's phone. See `tests-must-not-write-real-data`.
            owner_text: None,
            artifact_root: root,
            runtime: RuntimeInspection {
                runtime_status: "ready".into(),
                kernel_status: "ready".into(),
                application_state: "idle".into(),
            },
            authorization: None,
            // Blocked, not verified: the shared context is what the
            // reaches-an-executor sweep uses, and a probe that pretends Hermes
            // answered would make that sweep assert something untrue. Blocked
            // still proves the executor ran.
            hermes_connectivity: Some(FakeHermesProbe::blocked()),
            current_information: Some(crate::CurrentInformationExecutionContext::unreachable()),
            machine_access: Some(machine_access),
            memory_recall: Some(Arc::new(EmptyMemoryPort)),
            reminders: Some(Arc::new(FakeReminderPort::default())),
            calendar: Some(Arc::new(FakeCalendarPort::default())),
            // Unreachable rather than canned, matching the live-lookup probe:
            // the sweep proves an executor ran, and a context that answered
            // with a forecast would have it assert something untrue.
            outside_world: Some(crate::outside_world::OutsideWorldExecutionContext::unreachable()),
        }
    }

    fn hermes_context(root: PathBuf, probe: Arc<FakeHermesProbe>) -> GoalToolExecutionContext {
        GoalToolExecutionContext {
            hermes_connectivity: Some(probe),
            ..context(root)
        }
    }

    fn approved_context(root: PathBuf, invocation: &ToolInvocation) -> GoalToolExecutionContext {
        let mut context = context(root);
        context.authorization = Some(BoundActionAuthorization {
            approval_id: "approval-1".into(),
            action_signature: invocation.action.signature().unwrap(),
            action_digest: "bound-action-digest".into(),
            // Mirrors the executor's own fallback rather than assuming a key
            // exists: a tool whose idempotency is `Natural` never gets one on
            // this path, and `eevee.voice.learn_mine` — approval-bearing since
            // its spoken confirmation turned out to be untrustworthy — is
            // exactly that. On the real approval path the key comes from the
            // binding; here it comes from the same place the check reads it.
            idempotency_key: invocation
                .action
                .idempotency_key
                .clone()
                .unwrap_or_else(|| invocation.invocation_id.to_string()),
        });
        context
    }

    /// A safe way to reach an executor without letting it do anything.
    ///
    /// Every probe is chosen so that the invocation gets *past* input
    /// validation and into the executor, and then fails or succeeds on its own
    /// terms without touching anything outside a temp directory: the
    /// application probe names a bundle that is not installed, so it resolves
    /// nothing and launches nothing, and the read probe names a file that does
    /// not exist.
    ///
    /// The mutation probes take the test's own temp root, which is also the
    /// only directory the shared context lets a mutation touch. Two of them run
    /// for real inside it; the other three stop on a fact about the world — no
    /// such process, not a git repository — and so reach the executor without
    /// signalling or publishing anything.
    fn executor_probe(tool: ExecutorBackedTool, root: &Path) -> Value {
        let root_text = root.display().to_string();
        match tool {
            ExecutorBackedTool::RuntimeInspect => json!({}),
            ExecutorBackedTool::OwnerSetLocation => json!({"location":"Raleigh, North Carolina"}),
            ExecutorBackedTool::WebReadPage => json!({"url":"https://example.com/"}),
            ExecutorBackedTool::CodeRun => json!({
                "language": "python",
                "source": "print('Eevee executor probe')"
            }),
            ExecutorBackedTool::OwnerInterject => json!({
                "message": "Eevee executor probe",
                "why_it_cannot_wait": "probe",
                "urgency": 100,
                "confidence": 100,
                "consequence_of_waiting": 100,
                "expected_helpfulness": 100,
                "uncertainty": 0,
                "conversational_disruption": 0,
                "connor_mid_sentence": false,
                "pause_available": true
            }),
            // Reaches the executor and is refused there — the shared context
            // holds no iMessage pipeline — which is the entire point: a probe
            // that got past that refusal would put these words on the owner's
            // actual phone.
            ExecutorBackedTool::OwnerText => json!({
                "message": "Eevee executor probe, no text is sent"
            }),
            // Reaches the executor and is refused there — the probe has no
            // window to show anything on — which is what the sweep checks.
            ExecutorBackedTool::PresentationCompose => json!({
                "title": "Eevee executor probe",
                "widgets": [{"widget": "text", "body": "probe"}],
                "read_only": true
            }),
            // Far enough ahead to be valid against the probe's zero clock, and
            // well inside the one-year ceiling.
            ExecutorBackedTool::ReminderSet => {
                json!({"text":"Eevee executor probe","due_at_unix_ms":60_000})
            }
            ExecutorBackedTool::ReminderList => json!({}),
            ExecutorBackedTool::CalendarAgenda => json!({}),
            // Reaches the executor and is refused there — the probe context
            // holds no vision model — which is exactly what the sweep checks.
            ExecutorBackedTool::MachineLookAtScreen => {
                json!({"question":"Eevee executor probe","scope":"window"})
            }
            ExecutorBackedTool::MachineInspectUi => json!({}),
            // The impossible target name makes the real executor stop before
            // posting an event even on a machine with Accessibility granted.
            ExecutorBackedTool::MachineUiAction => json!({
                "application":"Eevee Executor Probe Not Frontmost",
                "purpose":"exercise the bounded UI executor without posting",
                "safety":"ordinary",
                "action":"click",
                "target":{"role":"AXButton","title":"Executor probe"},
                "x":0,
                "y":0
            }),
            // Reaches the executor and is refused there — the probe context
            // has no overlay surface to drive on (`drive: None`) — which is
            // exactly what the sweep checks.
            ExecutorBackedTool::MachineDriveApp => json!({
                "action":"attach",
                "purpose":"exercise the drive executor without attaching to anything",
                "safety":"ordinary",
                "application":"Eevee Executor Probe Not Running"
            }),
            // The test context intentionally has no controller path, so this
            // reaches the typed executor and stops before Chrome or durable
            // browser state can be touched.
            ExecutorBackedTool::MachineComputerSession => json!({
                "action":"status",
                "purpose":"exercise the isolated browser executor without starting a browser",
                "safety":"ordinary",
                "session_id":"eevee-executor-probe"
            }),
            // Reaches the executor and is refused there — the probe context
            // keeps no record of what has already been mentioned.
            ExecutorBackedTool::InboxTriage => json!({}),
            // Against the *real* clock, unlike the reminder probe above: the
            // create executor validates the draft with `now_unix_ms()`, so a
            // fixed timestamp would be refused as being in the past and the
            // sweep would prove only that the refusal works.
            ExecutorBackedTool::CalendarCreateEvent => {
                let start = now_unix_ms() as i64 + 3_600_000;
                json!({
                    "title": "Eevee executor probe",
                    "starts_at_unix_ms": start,
                    "ends_at_unix_ms": start + 1_800_000,
                })
            }
            // Reports rather than changes, and the probe machine will have
            // neither player open — so it reaches the executor and is refused
            // there, which is exactly what the sweep is checking.
            // Names an id no store holds, so the answer is the honest
            // already-gone shape — reachability proven, nothing touched.
            ExecutorBackedTool::CalendarDeleteEvent => {
                json!({"event_id":"event-not-in-the-probe-list"})
            }
            ExecutorBackedTool::MediaControl => json!({"action":"now_playing"}),
            ExecutorBackedTool::RankforgeCancelRun => json!({}),
            // The probe machine has no agent runtime, so this reaches the
            // executor and is refused there — what the sweep checks.
            ExecutorBackedTool::AgentJobs => json!({}),
            ExecutorBackedTool::AgentCancel => json!({"job_id":"deputy-not-in-the-probe-list"}),
            ExecutorBackedTool::AgentFindSpecialists => {
                json!({"query":"Eevee executor probe specialist"})
            }
            ExecutorBackedTool::AgentDispatch => {
                json!({"objective":"Eevee executor probe, no agent is dispatched"})
            }
            // Content-pipeline tools are checked against the dispatcher's
            // source rather than executed by this sweep, so this target is
            // intentionally never created.
            ExecutorBackedTool::ProjectCreate => json!({
                "name":"Eevee Executor Probe",
                "objective":"Prove the typed project creation route is registered",
                "local_root":format!("{root_text}/eevee-project-probe"),
                "repository":"none",
            }),
            ExecutorBackedTool::MarketingCreateCampaignDraft => json!({
                "objective":"Create a local campaign draft",
                "product_reference":"Eevee Executor Probe",
                "audience":"test audience",
            }),
            ExecutorBackedTool::SkillPromoteVerifiedWorkflow => json!({
                "source_execution_id":"execution.skill-source-probe",
                "regression_execution_id":"execution.skill-regression-probe",
                "skill_id":"probe.verified-workflow",
                "intent":"probe_verified_workflow",
            }),
            // Names an id the probe list does not hold, so the executor's own
            // refusal is what answers — the same shape as the presentation
            // probe above.
            ExecutorBackedTool::ReminderCancel => {
                json!({"reminder_id":"reminder-not-in-the-probe-list"})
            }
            // Names a story the empty probe context does not hold, so the
            // executor's own gate rejects it before any window is involved.
            ExecutorBackedTool::PresentationShowSurface => {
                json!({"action":"open_article","story_id":"probe-story-not-in-rundown"})
            }
            ExecutorBackedTool::ApplicationOpen => {
                json!({"application":"Eevee Executor Probe Not Installed"})
            }
            ExecutorBackedTool::GoalWriteArtifact => {
                json!({"relative_path":"probe/executor.txt","content":"probe"})
            }
            ExecutorBackedTool::WorkspaceReadFile => {
                json!({"relative_path":"probe/absent.txt"})
            }
            // No input at all — the probe's objective and proof string are
            // fixed constants. Reaching it is safe because the shared test
            // context's stand-in worker runtime answers "blocked".
            ExecutorBackedTool::HermesConnectivity => json!({}),
            ExecutorBackedTool::MemoryRecall => json!({"query": "probe"}),
            // Reaching this is free: the shared test context's provider is a
            // stand-in that returns a transport failure, so no credential is
            // read and no request leaves the machine.
            ExecutorBackedTool::CurrentInformationLookup => {
                json!({"query":"Eevee executor probe, no request is sent"})
            }
            // Free for the same reason: the shared context's outside-world
            // providers are stand-ins that report a transport failure, so no
            // credential is read and no request leaves the machine. The
            // coordinates are a valid point on Earth because the executor
            // validates them *before* it would reach a provider, and a probe
            // that stopped on input validation would never prove the executor
            // was reachable at all.
            ExecutorBackedTool::WeatherForecast => {
                json!({"near": "Raleigh, North Carolina", "hours": 1, "days": 1})
            }
            // Names a place rather than passing coordinates, because there is
            // no longer any way to pass coordinates — the centre is resolved
            // from a name by the executor (auditor finding F4).
            ExecutorBackedTool::PlacesSearch => json!({
                "query": "Eevee executor probe, no request is sent",
                "near": "Raleigh, North Carolina",
                "radius_metres": 1000.0,
                "max_results": 1,
                "include_details": false,
            }),
            // The machine-access probes are chosen to reach the executor and
            // then observe something real and cheap, or fail on their own terms.
            // None of them writes, and none of them names a path outside what
            // any process on this machine can already see.
            ExecutorBackedTool::MachineReadFile => {
                json!({"path":"/etc/hosts"})
            }
            // A single-level walk with a glob that matches nothing: it reaches
            // the walker, proves the deadline and result plumbing, and reads no
            // file bodies.
            ExecutorBackedTool::MachineSearchFiles => json!({
                "pattern":"eevee-executor-probe",
                "root":"/tmp",
                "glob":"eevee-executor-probe-*",
                "max_depth":1,
                "max_results":1,
            }),
            ExecutorBackedTool::MachineListDirectory => {
                json!({"path":"/tmp","max_entries":1})
            }
            ExecutorBackedTool::MachineListProcesses => json!({"max_results":1}),
            ExecutorBackedTool::MachineMemoryPressure => json!({}),
            // `/tmp` is not a repository, so git refuses and the executor
            // reports `machine_git_failed` — reached, and nothing touched.
            ExecutorBackedTool::MachineGitHistory => {
                json!({"subcommand":"status","repository":"/tmp"})
            }
            // Both read the shared context's in-memory activity record, which
            // is empty. That is the whole probe: they reach the executor, and
            // the executor reports honestly that it has observed nothing —
            // which is exactly what a side-effect-free probe should look like
            // for a tool whose only job is to read.
            ExecutorBackedTool::MachineCurrentActivity => json!({}),
            ExecutorBackedTool::MachineActivitySummary => json!({"window_minutes": 5}),
            // The self-care probes read the shared context's in-memory records,
            // which are empty. Status reports honestly that it has observed and
            // been told nothing. The nudge probe reaches the policy and is
            // refused there — an empty activity record means nothing is being
            // observed, so no occasion exists to be claimed and nothing is
            // written. The log probe writes one row into the same in-memory map
            // the sweep throws away with the context.
            // Takes no arguments at all, and the probe context has no voice
            // pool — so it refuses with `no_voice_pool`, which is the executor
            // proving it is reachable and wired without committing a print made
            // of whatever the sweep happened to be holding.
            ExecutorBackedTool::VoiceLearnMine => json!({}),
            ExecutorBackedTool::CareStatus => json!({"window_hours": 1}),
            ExecutorBackedTool::CareNudge => json!({"window_hours": 1}),
            ExecutorBackedTool::CareLogIntake => {
                json!({"kind": "water", "servings": 1})
            }
            // Creates one file inside the test's own temp root, which the sweep
            // deletes. `create` cannot overwrite anything by construction.
            ExecutorBackedTool::MachineWriteFile => json!({
                "path": format!("{root_text}/executor-probe.txt"),
                "mode": "create",
                "content": "probe\n",
            }),
            // `true` is the smallest command that proves the shell path works
            // end to end, and it has no effect whatsoever.
            ExecutorBackedTool::MachineRunShell => json!({
                "command": "true",
                "working_directory": root_text,
                "timeout_ms": 5_000,
            }),
            // A pid above every pid macOS assigns, so `ps` finds nothing and
            // the executor stops at "no such process" — reached, and no signal
            // is ever sent to anything.
            ExecutorBackedTool::MachineTerminateProcess => json!({
                "pid": 999_999,
                "expected_command": "eevee-executor-probe-never-running",
            }),
            // The temp root is not a git work tree, so both git tools refuse
            // there. Nothing is staged, nothing is committed, and push stops
            // long before it would reach a network.
            ExecutorBackedTool::MachineGitCommit => json!({
                "repository": root_text,
                "message": "Eevee executor probe",
                "paths": ["executor-probe.txt"],
            }),
            ExecutorBackedTool::MachineGitPush => json!({
                "repository": root_text,
                "remote": "origin",
                "branch": "eevee-executor-probe",
            }),
            ExecutorBackedTool::RankforgeProduceDraft => json!({
                "topic": "eevee executor probe",
                "count": 3,
            }),
            ExecutorBackedTool::RankforgePublish => json!({
                "project": "eevee-executor-probe",
                "video_sha256": "0".repeat(64),
                "privacy": "private",
                "approved": false,
            }),
            ExecutorBackedTool::RankforgeChannelReport
            | ExecutorBackedTool::RankforgeChannelStatus
            | ExecutorBackedTool::RankforgeCrewStatus => json!({}),
            ExecutorBackedTool::EngineerInvestigate => json!({"symptom": "eevee executor probe"}),
            ExecutorBackedTool::BriefingPresent => {
                serde_json::to_value(eevee_actions::BriefingPresentationRequest {
                    briefing_id: "briefing-probe".into(),
                    item_id: "item-probe".into(),
                    evidence_id: "evidence-probe".into(),
                    resource_id: "resource-probe".into(),
                    application_id: "com.google.Chrome".into(),
                    application_name: "Google Chrome".into(),
                    resource_kind: eevee_actions::BriefingResourceKind::YoutubeVideoAnalytics,
                    locator_kind: eevee_actions::BriefingLocatorKind::WebUrl,
                    locator: crate::briefing_navigation::youtube_retention_url("dQw4w9WgXcQ")
                        .unwrap(),
                    exact_scope: "audience retention".into(),
                    what_to_notice: "Notice where audience retention drops.".into(),
                    reuse_existing: true,
                    read_only: true,
                })
                .unwrap()
            }
        }
    }

    /// The invariant: a tool that says it is available can actually be run.
    ///
    /// This walks the authoritative registry — not a list written here — and
    /// for every descriptor marked available drives a real invocation into a
    /// real executor and proves it did not land on the "nothing runs this"
    /// refusal. It replaces a hardcoded array of six unmigrated tool ids, which
    /// asserted only about the tools someone had remembered, and so sat quietly
    /// beside `eevee.presentation.show_surface` advertising an executor that
    /// did not exist.
    ///
    /// Adding an available descriptor with no executor now fails here. Adding
    /// an `ExecutorBackedTool` variant with no executor fails earlier still, at
    /// compile time, on the exhaustive matches in `execute_tool_inner`,
    /// `verify_recovery_state` and `executor_probe`.
    #[tokio::test]
    async fn every_available_tool_reaches_a_real_executor() {
        let registry = ToolRegistry::eevee_defaults();
        let mut exercised = std::collections::BTreeSet::new();
        for descriptor in registry
            .descriptors()
            .into_iter()
            .filter(|descriptor| descriptor.availability.is_available())
        {
            let tool = ExecutorBackedTool::from_tool_id(&descriptor.id).unwrap_or_else(|| {
                panic!("'{}' is available but names no executor", descriptor.id)
            });
            let root = temp_root();
            std::fs::create_dir_all(&root).unwrap();
            let invocation = invocation(&registry, &descriptor.id, executor_probe(tool, &root));
            let receipt = match tool.route() {
                ToolExecutorRoute::GoalTools => {
                    let context = if descriptor.approval_requirement == ApprovalRequirement::Always
                    {
                        approved_context(root.clone(), &invocation)
                    } else {
                        context(root.clone())
                    };
                    execute_registered_tool(&registry, &invocation, &context).await
                }
                // The briefing executor is probed with automatic navigation
                // switched off, which refuses inside that executor before it
                // touches a window — proof it was reached, at no cost.
                ToolExecutorRoute::BriefingNavigation => {
                    let context = crate::briefing_navigation::BriefingNavigationExecutionContext {
                        allowed_file_roots: vec![root.clone()],
                        settings: eevee_actions::OwnerNavigationSettings {
                            show_supporting_apps_automatically: false,
                            ..Default::default()
                        },
                        authorization: None,
                    };
                    crate::briefing_navigation::execute_registered_briefing_navigation(
                        &registry,
                        &invocation,
                        &context,
                    )
                    .await
                }
                // Probed at its gate, for the same reason and to the same
                // standard as the briefing route above: the reference does not
                // resolve against an empty context, so the executor refuses
                // before it asks any window for anything.
                ToolExecutorRoute::Presentation => {
                    let context =
                        eevee_runtime::presentation_actions::PresentationContext::default();
                    let outcome = crate::presentation_bridge::resolve_presentation_request(
                        &invocation,
                        &context,
                    );
                    eevee_actions::ToolInvocationReceipt {
                        invocation_id: invocation.invocation_id.clone(),
                        outcome: eevee_actions::ToolInvocationOutcome::Failed,
                        output: None,
                        failure: outcome.err(),
                        started_at_unix_ms: 0,
                        completed_at_unix_ms: 0,
                        provider_receipt_id: None,
                    }
                }
                // Checked against the dispatcher's SOURCE rather than run.
                //
                // The real executor sources clips with yt-dlp and renders
                // video, which is minutes of work and network traffic, so this
                // route cannot be probed the way the others are. What stood
                // here fabricated a receipt out of thin air and asserted
                // against it — the route was named in the match and nothing at
                // all was dispatched, while this test's own comments claimed it
                // drove every available tool.
                //
                // Reading the dispatcher for an arm bearing this tool id is
                // weaker than running it and stronger than inventing a result.
                // It is also exactly the failure that bit tonight: a
                // ContentPipeline branch that captured `eevee.runtime.inspect`
                // and returned the wrong shape, which nothing here noticed.
                ToolExecutorRoute::ContentPipeline => {
                    let dispatcher =
                        std::fs::read_to_string("src/lib.rs").expect("this file is readable");
                    let arm = format!("\"{}\" =>", descriptor.id);
                    assert!(
                        dispatcher.contains(&arm),
                        "'{}' routes to the content pipeline and the dispatcher has no arm for it",
                        descriptor.id
                    );
                    eevee_actions::ToolInvocationReceipt {
                        invocation_id: invocation.invocation_id.clone(),
                        outcome: eevee_actions::ToolInvocationOutcome::Failed,
                        output: None,
                        failure: Some(failure(
                            FailureCategory::ToolUnavailable,
                            "pipeline_probe",
                            "Probed at the route boundary; the pipeline itself is not run here.",
                            false,
                        )),
                        started_at_unix_ms: 0,
                        completed_at_unix_ms: 0,
                        provider_receipt_id: None,
                    }
                }
            };
            let code = receipt
                .failure
                .as_ref()
                .map(|failure| failure.code.as_str())
                .unwrap_or_default();
            // The first two are the refusals that mean no executor ran. The
            // rest are the pre-dispatch gates — if a probe stopped at one of
            // those it never reached an executor either, and this test would be
            // passing on a technicality.
            assert!(
                ![
                    "executor_not_migrated",
                    "briefing_executor_misrouted",
                    "approval_required_or_mismatched",
                    "registry_input_rejected",
                    "briefing_registry_input_rejected",
                    "invalid_briefing_navigation_input",
                ]
                .contains(&code),
                "'{}' is marked available but reached no executor: {receipt:?}",
                descriptor.id
            );
            exercised.insert(tool);
            let _ = std::fs::remove_dir_all(root);
        }
        assert_eq!(
            exercised,
            std::collections::BTreeSet::from(ExecutorBackedTool::ALL),
            "an executor-backed tool is not reachable through the registry"
        );
    }

    /// The fail-closed half, also derived: a tool with no executor is refused
    /// before it can run, and the refusal names the missing executor.
    #[tokio::test]
    async fn tools_without_an_executor_fail_closed() {
        let registry = ToolRegistry::eevee_defaults();
        let unbacked = registry
            .descriptors()
            .into_iter()
            .filter(|descriptor| ExecutorBackedTool::from_tool_id(&descriptor.id).is_none())
            .collect::<Vec<_>>();
        assert!(!unbacked.is_empty(), "the probe below would prove nothing");
        for descriptor in unbacked {
            assert!(!descriptor.availability.is_available(), "{}", descriptor.id);
            // Availability is checked before dispatch, so the registry refuses
            // first; the executor's own refusal is the second line of defence.
            assert_eq!(
                ToolAction::from_descriptor(&descriptor, json!({}), None),
                Err(format!("Tool '{}' is unavailable", descriptor.name)),
                "'{}' has no executor yet builds a runnable action",
                descriptor.id
            );
        }
    }

    /// A context whose calendar already holds something.
    fn context_with_calendar(
        root: PathBuf,
        events: Vec<eevee_runtime::calendar::CalendarEvent>,
    ) -> GoalToolExecutionContext {
        GoalToolExecutionContext {
            calendar: Some(Arc::new(FakeCalendarPort::holding(events))),
            ..context(root)
        }
    }

    fn calendar_event(
        title: &str,
        starts_at_unix_ms: i64,
        ends_at_unix_ms: i64,
    ) -> eevee_runtime::calendar::CalendarEvent {
        eevee_runtime::calendar::CalendarEvent {
            id: format!("existing-{title}"),
            title: title.into(),
            calendar: "Work".into(),
            starts_at_unix_ms,
            ends_at_unix_ms,
            all_day: false,
            location: String::new(),
        }
    }

    #[tokio::test]
    async fn the_agenda_reads_what_is_still_ahead_and_says_when_nothing_is() {
        let registry = ToolRegistry::eevee_defaults();
        let now = now_unix_ms() as i64;
        let ask = invocation(&registry, "eevee.calendar.agenda", json!({}));

        let empty = execute_registered_tool(&registry, &ask, &context(temp_root())).await;
        assert_eq!(empty.outcome, ToolInvocationOutcome::Succeeded);
        let output = empty.output.unwrap();
        assert_eq!(output["found_nothing"], Value::Bool(true));
        assert_eq!(output["upcoming"].as_array().unwrap().len(), 0);

        let busy = execute_registered_tool(
            &registry,
            &ask,
            &context_with_calendar(
                temp_root(),
                vec![
                    // Already over. The store answers a window by overlap, so
                    // this is exactly the event that must not be read back to
                    // him as something he has coming up.
                    calendar_event("this morning's standup", now - 7_200_000, now - 3_600_000),
                    calendar_event("review", now + 3_600_000, now + 7_200_000),
                ],
            ),
        )
        .await;
        assert_eq!(busy.outcome, ToolInvocationOutcome::Succeeded);
        let output = busy.output.unwrap();
        assert_eq!(output["found_nothing"], Value::Bool(false));
        let upcoming = output["upcoming"].as_array().unwrap();
        assert_eq!(upcoming.len(), 1);
        assert_eq!(upcoming[0]["title"], Value::String("review".into()));
    }

    #[tokio::test]
    async fn an_event_is_never_written_over_something_already_booked_by_accident() {
        let registry = ToolRegistry::eevee_defaults();
        let now = now_unix_ms() as i64;
        let standup = calendar_event("standup", now + 3_600_000, now + 7_200_000);

        let clashing = json!({
            "title": "Interview",
            "starts_at_unix_ms": now + 5_400_000,
            "ends_at_unix_ms": now + 9_000_000,
        });
        let create = invocation(&registry, "eevee.calendar.create_event", clashing.clone());
        let refused = execute_registered_tool(
            &registry,
            &create,
            &GoalToolExecutionContext {
                calendar: Some(Arc::new(FakeCalendarPort::holding(vec![standup.clone()]))),
                ..approved_context(temp_root(), &create)
            },
        )
        .await;
        assert_eq!(refused.outcome, ToolInvocationOutcome::Failed);
        let failure = refused.failure.unwrap();
        assert_eq!(failure.code, "calendar_conflict");
        assert!(failure.message.contains("standup"), "{}", failure.message);

        // And with the overlap allowed, it is written *and* what it landed on
        // is reported rather than quietly dropped.
        let mut allowed = clashing;
        allowed["allow_conflict"] = Value::Bool(true);
        let create = invocation(&registry, "eevee.calendar.create_event", allowed);
        let written = execute_registered_tool(
            &registry,
            &create,
            &GoalToolExecutionContext {
                calendar: Some(Arc::new(FakeCalendarPort::holding(vec![standup]))),
                ..approved_context(temp_root(), &create)
            },
        )
        .await;
        assert_eq!(
            written.outcome,
            ToolInvocationOutcome::Succeeded,
            "{:?}",
            written.failure
        );
        let output = written.output.unwrap();
        assert_eq!(output["status"], Value::String("created".into()));
        let wrote_over = output["wrote_over"].as_array().unwrap();
        assert_eq!(wrote_over.len(), 1);
        assert_eq!(wrote_over[0]["title"], Value::String("standup".into()));
    }

    #[tokio::test]
    async fn an_event_in_the_past_is_refused_before_anything_is_written() {
        let registry = ToolRegistry::eevee_defaults();
        let now = now_unix_ms() as i64;
        let create = invocation(
            &registry,
            "eevee.calendar.create_event",
            json!({
                "title": "Yesterday",
                "starts_at_unix_ms": now - 7_200_000,
                "ends_at_unix_ms": now - 3_600_000,
            }),
        );
        let receipt =
            execute_registered_tool(&registry, &create, &approved_context(temp_root(), &create))
                .await;
        assert_eq!(receipt.outcome, ToolInvocationOutcome::Failed);
        assert_eq!(
            receipt.failure.unwrap().code,
            eevee_runtime::calendar::CalendarRefusal::StartsInThePast.code()
        );
    }

    #[tokio::test]
    async fn a_context_with_no_calendar_refuses_rather_than_reporting_an_empty_day() {
        let registry = ToolRegistry::eevee_defaults();
        let ask = invocation(&registry, "eevee.calendar.agenda", json!({}));
        let receipt = execute_registered_tool(
            &registry,
            &ask,
            &GoalToolExecutionContext {
                calendar: None,
                ..context(temp_root())
            },
        )
        .await;
        assert_eq!(receipt.outcome, ToolInvocationOutcome::Failed);
        let failure = receipt.failure.unwrap();
        assert_eq!(failure.code, "calendar_unavailable");
        // The distinction the whole refusal exists for: this must never be
        // reported as a successful look that found nothing.
        assert!(receipt.output.is_none());
    }

    #[tokio::test]
    async fn executes_safe_runtime_inspection_through_registry() {
        let registry = ToolRegistry::eevee_defaults();
        let invocation = invocation(&registry, "eevee.runtime.inspect", json!({}));
        let receipt = execute_registered_tool(&registry, &invocation, &context(temp_root())).await;
        assert_eq!(receipt.outcome, ToolInvocationOutcome::Succeeded);
        assert_eq!(
            receipt.output.unwrap()["runtime_status"],
            Value::String("ready".into())
        );
    }

    #[tokio::test]
    async fn writes_then_reads_scoped_artifact_with_digest_proof() {
        let root = temp_root();
        let registry = ToolRegistry::eevee_defaults();
        let write = invocation(
            &registry,
            "eevee.goal.write_artifact",
            json!({"relative_path":"acceptance/proof.txt","content":"verified"}),
        );
        let written =
            execute_registered_tool(&registry, &write, &approved_context(root.clone(), &write))
                .await;
        assert_eq!(
            written.outcome,
            ToolInvocationOutcome::Succeeded,
            "{:?}",
            written.failure
        );
        let expected_digest = written.output.unwrap()["sha256"].clone();

        let read = invocation(
            &registry,
            "eevee.workspace.read_file",
            json!({"relative_path":"acceptance/proof.txt"}),
        );
        let observed = execute_registered_tool(&registry, &read, &context(root.clone())).await;
        assert_eq!(observed.outcome, ToolInvocationOutcome::Succeeded);
        assert_eq!(observed.output.unwrap()["sha256"], expected_digest);
        let _ = std::fs::remove_dir_all(root);
    }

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
    async fn high_consequence_tool_cannot_run_without_matching_approval() {
        // "High consequence" is the owner's confirm set. It was
        // `write_artifact` when every mutation carried an approval; a local
        // write runs freely now, so the gate is pinned on the tool whose
        // effect leaves the machine.
        let root = temp_root();
        let registry = ToolRegistry::eevee_defaults();
        let push = invocation(
            &registry,
            "eevee.machine.git_push",
            json!({
                "repository": root.display().to_string(),
                "remote": "origin",
                "branch": "main"
            }),
        );
        let denied = execute_registered_tool(&registry, &push, &context(root.clone())).await;
        assert_eq!(denied.outcome, ToolInvocationOutcome::Failed);
        assert_eq!(
            denied.failure.unwrap().code,
            "approval_required_or_mismatched"
        );

        let mut forged = push.clone();
        forged.action.arguments["branch"] = Value::String("release".into());
        let mismatched =
            execute_registered_tool(&registry, &forged, &approved_context(root.clone(), &push))
                .await;
        assert_eq!(mismatched.outcome, ToolInvocationOutcome::Failed);
        assert_eq!(
            mismatched.failure.unwrap().code,
            "approval_required_or_mismatched"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn traversal_fails_without_touching_out_of_scope_file() {
        let root = temp_root();
        let registry = ToolRegistry::eevee_defaults();
        let write = invocation(
            &registry,
            "eevee.goal.write_artifact",
            json!({"relative_path":"../escape.txt","content":"no"}),
        );
        let receipt =
            execute_registered_tool(&registry, &write, &approved_context(root.clone(), &write))
                .await;
        assert_eq!(receipt.outcome, ToolInvocationOutcome::Failed);
        assert_eq!(receipt.failure.unwrap().code, "artifact_path_out_of_scope");
        assert!(!root.parent().unwrap().join("escape.txt").exists());
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn verified_hermes_probe_produces_the_exact_receipt_the_schema_admits() {
        let registry = ToolRegistry::eevee_defaults();
        let probe = FakeHermesProbe::verified();
        let invocation = invocation(&registry, "eevee.hermes.connectivity", json!({}));
        let receipt = execute_registered_tool(
            &registry,
            &invocation,
            &hermes_context(temp_root(), probe.clone()),
        )
        .await;
        assert_eq!(
            receipt.outcome,
            ToolInvocationOutcome::Succeeded,
            "{:?}",
            receipt.failure
        );
        // `execute_registered_tool` already validated this against the
        // descriptor's output schema, so reaching Succeeded is the conformance
        // proof; asserting the literal shape is what pins *which* conforming
        // value it is.
        assert_eq!(
            receipt.output.unwrap(),
            json!({"status":"completed","verified":true})
        );
        assert_eq!(probe.call_ids.lock().unwrap().as_slice(), ["invocation-1"]);
    }

    /// The output schema is `additionalProperties: false` over two fields, so
    /// returning the probe's full mission-control receipt would be rejected.
    /// This pins that the executor's narrowing is load-bearing rather than
    /// stylistic.
    #[test]
    fn hermes_output_schema_rejects_the_full_probe_receipt() {
        let registry = ToolRegistry::eevee_defaults();
        assert!(
            registry
                .validate_output(
                    "eevee.hermes.connectivity",
                    &json!({"status":"completed","verified":true})
                )
                .is_ok()
        );
        assert!(
            registry
                .validate_output(
                    "eevee.hermes.connectivity",
                    &json!({
                        "task_id":"hermes-connectivity-invocation-1",
                        "target":"hermes_connectivity",
                        "status":"completed",
                        "summary":"Hermes connectivity verified.",
                        "verified":true
                    })
                )
                .is_err()
        );
        assert!(
            registry
                .validate_output("eevee.hermes.connectivity", &json!({"status":"completed"}))
                .is_ok(),
            "'verified' is optional in the schema, which is why the executor refuses \
             an unverified probe instead of reporting one"
        );
    }

    #[tokio::test]
    async fn blocked_hermes_probe_fails_and_is_not_retried() {
        let registry = ToolRegistry::eevee_defaults();
        let invocation = invocation(&registry, "eevee.hermes.connectivity", json!({}));
        let receipt = execute_registered_tool(
            &registry,
            &invocation,
            &hermes_context(temp_root(), FakeHermesProbe::blocked()),
        )
        .await;
        assert_eq!(receipt.outcome, ToolInvocationOutcome::Failed);
        let failure = receipt.failure.unwrap();
        assert_eq!(failure.code, "hermes_runtime_unavailable");
        assert!(!failure.retryable);
        assert!(
            !registry
                .descriptor("eevee.hermes.connectivity")
                .unwrap()
                .retry_policy
                .retryable_failure_codes
                .contains(&failure.code),
            "a blocked probe must not be re-attempted by the registry either"
        );
    }

    /// The other real failure: the worker answered, and did not prove anything.
    /// Unlike a blocked probe this is worth one more attempt, so the code has
    /// to be one the descriptor's retry policy actually lists — the check that
    /// would have caught the previous policy, which listed only a code nothing
    /// emitted.
    #[tokio::test]
    async fn completed_but_unproven_hermes_probe_fails_retryably() {
        let registry = ToolRegistry::eevee_defaults();
        let invocation = invocation(&registry, "eevee.hermes.connectivity", json!({}));
        let receipt = execute_registered_tool(
            &registry,
            &invocation,
            &hermes_context(
                temp_root(),
                FakeHermesProbe::returning(Ok(HermesConnectivityReceipt {
                    status: AgentTaskStatus::Failed,
                    verified: false,
                })),
            ),
        )
        .await;
        assert_eq!(receipt.outcome, ToolInvocationOutcome::Failed);
        let failure = receipt.failure.unwrap();
        assert_eq!(failure.code, "hermes_connectivity_unverified");
        assert!(failure.retryable);
        assert!(
            registry
                .descriptor("eevee.hermes.connectivity")
                .unwrap()
                .retry_policy
                .retryable_failure_codes
                .contains(&failure.code)
        );
    }

    #[tokio::test]
    async fn hermes_probe_error_is_reported_as_a_dependency_failure() {
        let registry = ToolRegistry::eevee_defaults();
        let invocation = invocation(&registry, "eevee.hermes.connectivity", json!({}));
        let receipt = execute_registered_tool(
            &registry,
            &invocation,
            &hermes_context(
                temp_root(),
                FakeHermesProbe::returning(Err("Runtime state lock was poisoned".into())),
            ),
        )
        .await;
        assert_eq!(receipt.outcome, ToolInvocationOutcome::Failed);
        let failure = receipt.failure.unwrap();
        assert_eq!(failure.code, "hermes_probe_failed");
        assert!(failure.message.contains("Runtime state lock was poisoned"));
    }

    /// The execution contexts that cannot reach the worker runtime must say so
    /// rather than fall through to something that looks like a result.
    #[tokio::test]
    async fn hermes_probe_refuses_where_the_worker_runtime_is_out_of_reach() {
        let registry = ToolRegistry::eevee_defaults();
        let invocation = invocation(&registry, "eevee.hermes.connectivity", json!({}));
        let mut context = context(temp_root());
        context.hermes_connectivity = None;
        let receipt = execute_registered_tool(&registry, &invocation, &context).await;
        assert_eq!(receipt.outcome, ToolInvocationOutcome::Failed);
        let failure = receipt.failure.unwrap();
        assert_eq!(failure.code, "hermes_probe_unavailable_here");
        assert!(!failure.retryable);
    }

    #[test]
    fn call_ids_the_probe_would_reject_become_distinct_digests() {
        assert_eq!(connectivity_call_id("invocation-1"), "invocation-1");
        // Invocation ids admit ':' and run to 160 bytes; the probe's alphabet
        // does neither, and collapsing both to one fallback would let two
        // invocations collide on a task id the agent runtime dedupes by.
        let colon = connectivity_call_id("goal:1:step:2");
        let long = connectivity_call_id(&"x".repeat(120));
        for derived in [&colon, &long] {
            assert!(derived.len() <= 96);
            assert!(
                derived
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
            );
        }
        assert_ne!(colon, long);
        assert_ne!(colon, connectivity_call_id("goal:1:step:3"));
        assert_eq!(colon, connectivity_call_id("goal:1:step:2"));
    }

    /// One provider response shaped like a lookup that actually worked: a
    /// completed search, a completed message, and both kinds of source proof.
    fn sourced_provider_response() -> Value {
        json!({
            "status": "completed",
            "output": [
                {
                    "type": "web_search_call",
                    "status": "completed",
                    "action": {
                        "sources": [
                            {"type": "api", "name": "oai-weather"},
                            {
                                "type": "url",
                                "title": "National Weather Service",
                                "url": "https://weather.gov/raleigh"
                            }
                        ]
                    }
                },
                {
                    "type": "message",
                    "status": "completed",
                    "content": [{
                        "type": "output_text",
                        "text": "It is 71°F and clear.",
                        "annotations": [{
                            "type": "url_citation",
                            "title": "National Weather Service",
                            "url": "https://weather.gov/raleigh"
                        }]
                    }]
                }
            ]
        })
    }

    fn lookup_context(
        root: PathBuf,
        outcome: Result<Value, crate::CurrentInformationTransportFailure>,
    ) -> GoalToolExecutionContext {
        GoalToolExecutionContext {
            current_information: Some(crate::CurrentInformationExecutionContext::canned(outcome)),
            ..context(root)
        }
    }

    /// The success path, end to end through the registry.
    ///
    /// Routing through `execute_registered_tool` rather than calling the
    /// executor directly is the point: it is what runs `validate_output` against
    /// the descriptor's schema, so this is also the output-conformance test. The
    /// descriptor's schema and its `ProviderReceipt` verifier used to be
    /// mutually unsatisfiable — the schema forbade the exact field the verifier
    /// reads — and a success that only asserted on the returned JSON would not
    /// have noticed.
    #[tokio::test]
    async fn live_lookup_returns_source_backed_answer_that_conforms_to_the_registry_schema() {
        let root = temp_root();
        let registry = ToolRegistry::eevee_defaults();
        let invocation = invocation(
            &registry,
            "eevee.current_information.lookup",
            json!({"query":"What is the weather in Raleigh right now?"}),
        );
        let context = lookup_context(root.clone(), Ok(sourced_provider_response()));

        let receipt = execute_registered_tool(&registry, &invocation, &context).await;

        assert_eq!(
            receipt.outcome,
            ToolInvocationOutcome::Succeeded,
            "{:?}",
            receipt.failure
        );
        let output = receipt.output.unwrap();
        assert_eq!(output["status"], "completed");
        assert_eq!(output["answer"], "It is 71°F and clear.");
        assert_eq!(output["citations"][0]["url"], "https://weather.gov/raleigh");
        assert_eq!(output["sources"][0]["kind"], "live_feed");
        // The field the descriptor's verifier reads. Present and true, or every
        // successful lookup is rejected downstream as unverified.
        let eevee_actions::ToolVerificationMethod::ProviderReceipt { required_field, .. } =
            &registry
                .descriptor("eevee.current_information.lookup")
                .unwrap()
                .verification
        else {
            panic!("the live lookup must verify on a provider receipt field");
        };
        assert_eq!(output[required_field.as_str()], Value::Bool(true));
        let _ = std::fs::remove_dir_all(root);
    }

    /// A completed search with no citation and no source is a failure, not an
    /// answer.
    ///
    /// This is the whole reason the tool is worth having: an unsourced sentence
    /// from a web model is exactly what the goal path could already produce by
    /// guessing. Emitting it with `searched_live_web` set would satisfy the
    /// verifier while proving nothing.
    #[tokio::test]
    async fn live_lookup_without_source_proof_fails_instead_of_answering() {
        let root = temp_root();
        let registry = ToolRegistry::eevee_defaults();
        let invocation = invocation(
            &registry,
            "eevee.current_information.lookup",
            json!({"query":"What is the weather in Raleigh right now?"}),
        );
        let unsourced = json!({
            "status": "completed",
            "output": [
                {"type": "web_search_call", "status": "completed", "action": {"sources": []}},
                {
                    "type": "message",
                    "status": "completed",
                    "content": [{"type": "output_text", "text": "It is 71°F and clear."}]
                }
            ]
        });
        let context = lookup_context(root.clone(), Ok(unsourced));

        let receipt = execute_registered_tool(&registry, &invocation, &context).await;

        assert_eq!(receipt.outcome, ToolInvocationOutcome::Failed);
        let failure = receipt.failure.unwrap();
        assert_eq!(failure.code, "live_lookup_unverified");
        assert!(!failure.retryable, "a refusal must not be retried for free");
        let _ = std::fs::remove_dir_all(root);
    }

    /// A transport failure is retryable *and* declared retryable.
    ///
    /// The second half matters as much as the first: a code the executor emits
    /// but the descriptor's `retryable_failure_codes` omits disables retries
    /// silently, which looks identical to a tool that simply never recovers.
    #[tokio::test]
    async fn live_lookup_transport_failure_is_retryable_and_declared_in_the_retry_policy() {
        let root = temp_root();
        let registry = ToolRegistry::eevee_defaults();
        let invocation = invocation(
            &registry,
            "eevee.current_information.lookup",
            json!({"query":"What is the weather in Raleigh right now?"}),
        );
        let context = lookup_context(
            root.clone(),
            Err(crate::CurrentInformationTransportFailure::new(
                "live_lookup_unreachable",
                "The live lookup could not reach its search service.",
                true,
            )),
        );

        let receipt = execute_registered_tool(&registry, &invocation, &context).await;

        assert_eq!(receipt.outcome, ToolInvocationOutcome::Failed);
        let failure = receipt.failure.unwrap();
        assert_eq!(failure.code, "live_lookup_unreachable");
        assert!(failure.retryable);
        assert!(
            registry
                .descriptor("eevee.current_information.lookup")
                .unwrap()
                .retry_policy
                .retryable_failure_codes
                .contains(&failure.code),
            "the executor emits a retryable code the descriptor never declares"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    /// An execution context with no live-search budget refuses rather than
    /// opening a second, unmetered route to a paid provider.
    #[tokio::test]
    async fn live_lookup_without_a_gate_refuses_instead_of_reaching_the_provider() {
        let root = temp_root();
        let registry = ToolRegistry::eevee_defaults();
        let invocation = invocation(
            &registry,
            "eevee.current_information.lookup",
            json!({"query":"What is the weather in Raleigh right now?"}),
        );
        let context = GoalToolExecutionContext {
            current_information: None,
            ..context(root.clone())
        };

        let receipt = execute_registered_tool(&registry, &invocation, &context).await;

        assert_eq!(receipt.outcome, ToolInvocationOutcome::Failed);
        assert_eq!(receipt.failure.unwrap().code, "live_lookup_context_missing");
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn timeout_is_recorded_as_timeout_not_success() {
        let registry = ToolRegistry::eevee_defaults();
        let invocation = invocation(&registry, "eevee.runtime.inspect", json!({}));
        // The inner sleep is minutes, not milliseconds, so the outcome cannot
        // depend on scheduling. At 25 ms this raced: a loaded test runner could
        // leave both timers ready in the same poll, and `timeout` prefers the
        // inner future when both are — so the test occasionally asserted that a
        // tool which had overrun its budget had succeeded. The assertion is
        // about the timeout firing, so the gap should be large enough that only
        // the timeout can win.
        let receipt = execute_with_timeout(&invocation, Duration::from_millis(1), async {
            tokio::time::sleep(Duration::from_secs(300)).await;
            Ok(json!({"runtime_status":"ready"}))
        })
        .await;
        assert_eq!(receipt.outcome, ToolInvocationOutcome::TimedOut);
        assert_eq!(receipt.failure.unwrap().code, "tool_timeout");
    }
}
