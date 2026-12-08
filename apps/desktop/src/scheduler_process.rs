use crate::scheduling_integration::{
    SafeScheduledGoalLaunch, ScheduledGoalPreparation, ScheduledGoalResult,
    ScheduledGoalVerification, prepare_due_scheduled_goal, record_scheduled_goal_result,
};
use eevee_actions::{
    GoalId, GoalStatus, ScheduledFailure, ScheduledJobId, ScheduledJobStatus, ToolInvocationOutcome,
};
use eevee_db::SqliteRuntimeStore;
use eevee_events::CorrelationId;
use eevee_kernel::ApprovalStatus;
use eevee_runtime::{EeveeRuntime, GoalDispatch, SchedulingService};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::env;
use std::ffi::{OsStr, OsString};
use std::fs::{File, OpenOptions, TryLockError};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[cfg(test)]
use serde_json::{Value, json};
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

pub const EEVEE_BUNDLE_IDENTIFIER: &str = "com.eevee.desktop";
pub const EEVEE_RUNTIME_DATABASE_FILENAME: &str = "runtime.sqlite3";
pub const SCHEDULER_TICK_ARGUMENT: &str = "--scheduler-tick";
pub const SCHEDULER_PREFLIGHT_ARGUMENT: &str = "--preflight";

const RUNTIME_LOCK_SUFFIX: &str = ".process.lock";
const MAX_JOBS_PER_TICK: usize = 32;
const RUNTIME_INSPECT_TOOL_ID: &str = "eevee.runtime.inspect";
const PHASE_THREE_VERIFIER_ID: &str = "phase3-evidence-verifier:1";
const GUI_LOCK_WAIT: Duration = Duration::from_secs(2);
const GUI_LOCK_POLL: Duration = Duration::from_millis(25);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SchedulerProcessMode {
    Tick,
    Preflight,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SchedulerProcessDisposition {
    PreflightReady,
    TickCompleted,
    SkippedProcessLock,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct SchedulerProcessReport {
    pub disposition: SchedulerProcessDisposition,
    pub database_path: PathBuf,
    pub database_exists: bool,
    pub recovered_jobs: usize,
    pub created_jobs: usize,
    pub completed_jobs: usize,
    pub awaiting_approval_jobs: usize,
    pub blocked_jobs: usize,
    pub failed_jobs: usize,
    pub deferred_jobs: usize,
    pub deputy_completions_settled: usize,
    pub deputy_completions_deferred: usize,
    pub deputy_worktree_handoffs_deferred: usize,
    pub deputy_malformed_completions: usize,
    pub deputy_workers_reaped: usize,
    pub deputy_retries_dispatched: usize,
    pub standing_route_job_id: Option<String>,
    pub standing_route_worker_pid: Option<u32>,
    pub deputy_held_failures: Vec<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct SchedulerRuntimeTickReport {
    pub recovered_jobs: usize,
    pub created_jobs: usize,
    pub completed_jobs: usize,
    pub awaiting_approval_jobs: usize,
    pub blocked_jobs: usize,
    pub failed_jobs: usize,
    pub deferred_jobs: usize,
}

impl SchedulerProcessReport {
    fn preflight(database_path: PathBuf) -> Self {
        Self {
            disposition: SchedulerProcessDisposition::PreflightReady,
            database_exists: database_path.is_file(),
            database_path,
            recovered_jobs: 0,
            created_jobs: 0,
            completed_jobs: 0,
            awaiting_approval_jobs: 0,
            blocked_jobs: 0,
            failed_jobs: 0,
            deferred_jobs: 0,
            deputy_completions_settled: 0,
            deputy_completions_deferred: 0,
            deputy_worktree_handoffs_deferred: 0,
            deputy_malformed_completions: 0,
            deputy_workers_reaped: 0,
            deputy_retries_dispatched: 0,
            standing_route_job_id: None,
            standing_route_worker_pid: None,
            deputy_held_failures: Vec::new(),
        }
    }

    fn lock_busy(database_path: PathBuf) -> Self {
        Self {
            disposition: SchedulerProcessDisposition::SkippedProcessLock,
            database_exists: database_path.is_file(),
            database_path,
            recovered_jobs: 0,
            created_jobs: 0,
            completed_jobs: 0,
            awaiting_approval_jobs: 0,
            blocked_jobs: 0,
            failed_jobs: 0,
            deferred_jobs: 0,
            deputy_completions_settled: 0,
            deputy_completions_deferred: 0,
            deputy_worktree_handoffs_deferred: 0,
            deputy_malformed_completions: 0,
            deputy_workers_reaped: 0,
            deputy_retries_dispatched: 0,
            standing_route_job_id: None,
            standing_route_worker_pid: None,
            deputy_held_failures: Vec::new(),
        }
    }
}

#[derive(Debug)]
pub enum RuntimeProcessLockAttempt {
    Acquired(RuntimeProcessLock),
    Busy,
}

#[derive(Debug)]
pub struct RuntimeProcessLock {
    file: File,
    path: PathBuf,
}

impl RuntimeProcessLock {
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for RuntimeProcessLock {
    fn drop(&mut self) {
        let _ = File::unlock(&self.file);
    }
}

pub fn default_runtime_database_path() -> Result<PathBuf, String> {
    let home = env::var_os("HOME").ok_or_else(|| {
        "HOME is unavailable; Eevee cannot resolve its application data directory".to_string()
    })?;
    let home = PathBuf::from(home);
    if !home.is_absolute() {
        return Err("HOME must be an absolute path".into());
    }
    runtime_database_path_for_home(&home)
}

fn runtime_database_path_for_home(home: &Path) -> Result<PathBuf, String> {
    if !home.is_absolute() {
        return Err("HOME must be an absolute path".into());
    }
    Ok(home
        .join("Library")
        .join("Application Support")
        .join(EEVEE_BUNDLE_IDENTIFIER)
        .join(EEVEE_RUNTIME_DATABASE_FILENAME))
}

pub fn runtime_process_lock_path(database_path: &Path) -> Result<PathBuf, String> {
    let filename = database_path
        .file_name()
        .and_then(OsStr::to_str)
        .ok_or_else(|| "Runtime database path requires a UTF-8 filename".to_string())?;
    Ok(database_path.with_file_name(format!("{filename}{RUNTIME_LOCK_SUFFIX}")))
}

/// Acquire the one process-wide runtime-store lease shared by the GUI and the
/// bounded headless scheduler. The GUI must retain the returned guard for its
/// entire lifetime; a headless tick treats `Busy` as an honest no-op.
pub fn try_acquire_runtime_process_lock(
    database_path: &Path,
) -> Result<RuntimeProcessLockAttempt, String> {
    require_absolute_database_path(database_path)?;
    let parent = database_path
        .parent()
        .ok_or_else(|| "Runtime database path has no parent directory".to_string())?;
    ensure_private_directory(parent)?;
    reject_symlink(database_path, "runtime database")?;

    let lock_path = runtime_process_lock_path(database_path)?;
    reject_symlink(&lock_path, "runtime process lock")?;
    let file = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(&lock_path)
        .map_err(|error| format!("Could not open runtime process lock: {error}"))?;
    reject_symlink(&lock_path, "runtime process lock")?;
    set_private_file_permissions(&lock_path)?;

    match file.try_lock() {
        Ok(()) => Ok(RuntimeProcessLockAttempt::Acquired(RuntimeProcessLock {
            file,
            path: lock_path,
        })),
        Err(TryLockError::WouldBlock) => Ok(RuntimeProcessLockAttempt::Busy),
        Err(TryLockError::Error(error)) => {
            Err(format!("Could not acquire runtime process lock: {error}"))
        }
    }
}

/// Acquire the same lease for GUI startup, allowing a bounded in-flight
/// launchd tick to finish instead of racing the SQLite restore.
/// What a starting GUI found when it reached for the runtime lease.
///
/// `AlreadyRunning` is a first-class *outcome*, not an error, and that
/// distinction is the whole point of this type. See
/// [`claim_runtime_lease_for_gui`].
#[derive(Debug)]
pub enum GuiRuntimeLease {
    /// The lease is this process's. The GUI must hold it for its entire life.
    Owned(RuntimeProcessLock),
    /// Another instance of Eevee owns it and is still alive. This process is
    /// the second copy and should hand the screen back and leave.
    AlreadyRunning,
}

/// Claim the runtime lease on behalf of a starting GUI.
///
/// # Why a second instance is not an error
///
/// This used to be `acquire_runtime_process_lock_for_gui`, whose `Busy` arm
/// returned `Err` — and the caller was the Tauri `setup()` closure, which used
/// `?`. Tauri turns *any* error out of `setup()` into
/// `panic!("Failed to setup app: {e}")`, and it does that inside tao's
/// `extern "C" did_finish_launching`, which is a nounwind FFI boundary. So the
/// panic could not unwind, `core::panicking::panic_cannot_unwind` called
/// `abort()`, and the owner got a bare SIGABRT with no dialog and no log line
/// he could act on.
///
/// He got it a great deal. Installing a new build over a running Eevee is
/// enough to trigger it: LaunchServices treats the replaced bundle as a new
/// app and starts a second copy, that copy waits [`GUI_LOCK_WAIT`] for a lease
/// the first copy is never going to release, and then the process aborts. On
/// 2026-08-02 that produced a crash every ~30 seconds, each one raising the
/// macOS "reopen windows" modal, until the first instance was quit by hand.
///
/// The bug was never the lock. Two instances is an ordinary thing that happens
/// on a desktop, and the correct response to it is the one every other Mac app
/// has: the second copy bows out and gives the screen to the first. So `Busy`
/// stops being an `Err` and becomes [`GuiRuntimeLease::AlreadyRunning`], which
/// a caller cannot accidentally `?` into an abort.
///
/// The wait is kept, and it is doing real work: an instance that is *quitting*
/// releases the lease in its `Drop`, so the common "relaunch right after quit"
/// case wins the lease within a poll or two instead of being told to go away.
pub fn claim_runtime_lease_for_gui(database_path: &Path) -> Result<GuiRuntimeLease, String> {
    let started = Instant::now();
    loop {
        match try_acquire_runtime_process_lock(database_path)? {
            RuntimeProcessLockAttempt::Acquired(lock) => {
                return Ok(GuiRuntimeLease::Owned(lock));
            }
            RuntimeProcessLockAttempt::Busy if started.elapsed() < GUI_LOCK_WAIT => {
                thread::sleep(GUI_LOCK_POLL);
            }
            RuntimeProcessLockAttempt::Busy => return Ok(GuiRuntimeLease::AlreadyRunning),
        }
    }
}

/// The lease, or an error — for callers that genuinely cannot continue without
/// it and are nowhere near an FFI boundary (the test harness, chiefly).
///
/// Deliberately NOT used on the GUI startup path; see
/// [`claim_runtime_lease_for_gui`] for what happens when an `Err` from here
/// reaches Tauri's `setup()`.
pub fn acquire_runtime_process_lock_for_gui(
    database_path: &Path,
) -> Result<RuntimeProcessLock, String> {
    match claim_runtime_lease_for_gui(database_path)? {
        GuiRuntimeLease::Owned(lock) => Ok(lock),
        GuiRuntimeLease::AlreadyRunning => Err(
            "Eevee's runtime database remained owned by another process during GUI startup".into(),
        ),
    }
}

pub fn parse_scheduler_process_args<I, S>(
    arguments: I,
) -> Result<Option<SchedulerProcessMode>, String>
where
    I: IntoIterator<Item = S>,
    S: Into<OsString>,
{
    let mut arguments = arguments.into_iter().map(Into::into);
    let _executable = arguments.next();
    let Some(first) = arguments.next() else {
        return Ok(None);
    };
    if first != OsStr::new(SCHEDULER_TICK_ARGUMENT) {
        return Ok(None);
    }

    let mode = match arguments.next() {
        None => SchedulerProcessMode::Tick,
        Some(argument) if argument == OsStr::new(SCHEDULER_PREFLIGHT_ARGUMENT) => {
            SchedulerProcessMode::Preflight
        }
        Some(argument) => {
            return Err(format!(
                "Unsupported scheduler argument '{}'",
                argument.to_string_lossy()
            ));
        }
    };
    if let Some(argument) = arguments.next() {
        return Err(format!(
            "Unexpected scheduler argument '{}'",
            argument.to_string_lossy()
        ));
    }
    Ok(Some(mode))
}

/// CLI entrypoint for `eevee-desktop --scheduler-tick [--preflight]`.
///
/// The desktop binary should call this before initializing Tauri and terminate
/// after serializing a returned report. `Ok(None)` means normal GUI startup.
pub fn run_scheduler_process_from_args<I, S>(
    arguments: I,
) -> Result<Option<SchedulerProcessReport>, String>
where
    I: IntoIterator<Item = S>,
    S: Into<OsString>,
{
    match parse_scheduler_process_args(arguments)? {
        None => Ok(None),
        Some(SchedulerProcessMode::Preflight) => run_scheduler_preflight().map(Some),
        Some(SchedulerProcessMode::Tick) => run_scheduler_tick().map(Some),
    }
}

pub fn run_scheduler_preflight() -> Result<SchedulerProcessReport, String> {
    let database_path = default_runtime_database_path()?;
    preflight_database_path(&database_path)?;
    Ok(SchedulerProcessReport::preflight(database_path))
}

pub fn run_scheduler_tick() -> Result<SchedulerProcessReport, String> {
    let database_path = default_runtime_database_path()?;
    run_scheduler_tick_at_path(&database_path, now_unix_ms()?)
}

pub fn run_scheduler_tick_at_path(
    database_path: &Path,
    now_unix_ms: u64,
) -> Result<SchedulerProcessReport, String> {
    if now_unix_ms == 0 {
        return Err("Scheduler tick requires a non-zero timestamp".into());
    }
    require_absolute_database_path(database_path)?;
    let lock = match try_acquire_runtime_process_lock(database_path)? {
        RuntimeProcessLockAttempt::Busy => {
            return Ok(SchedulerProcessReport::lock_busy(
                database_path.to_path_buf(),
            ));
        }
        RuntimeProcessLockAttempt::Acquired(lock) => lock,
    };

    let result = run_locked_scheduler_tick(database_path, now_unix_ms);
    drop(lock);
    result
}

fn run_locked_scheduler_tick(
    database_path: &Path,
    now_unix_ms: u64,
) -> Result<SchedulerProcessReport, String> {
    let store = SqliteRuntimeStore::new(database_path);
    let loaded = store
        .load()
        .map_err(|error| format!("Could not load Eevee runtime state: {error}"))?
        .unwrap_or_default();
    // Runtime boot recovery intentionally marks in-flight scheduler jobs stale.
    // The one-shot scheduler owns their dedicated recovery state machine, so
    // preserve the stored scheduler snapshot exactly as this path did before
    // deputy reconciliation was added.
    let scheduling = loaded.scheduling.clone();
    let data_dir = database_path
        .parent()
        .ok_or_else(|| "Runtime database path has no parent directory".to_string())?;
    let completion_dir = crate::deputy_completion::completion_directory(data_dir);
    let restart_evidence =
        crate::headless_autonomy::classify_restart_evidence(&loaded, &completion_dir, now_unix_ms);
    let mut headless_runtime = EeveeRuntime::start_with_persisted_state_preserving_deputies(
        Some(loaded),
        restart_evidence.protected_job_ids.clone(),
        HashSet::new(),
    );
    headless_runtime.replace_scheduling_service(scheduling.clone(), now_unix_ms)?;
    let runtime = std::sync::Arc::new(std::sync::Mutex::new(headless_runtime));
    let autonomy =
        crate::headless_autonomy::run(&runtime, &store, data_dir, now_unix_ms, restart_evidence)?;
    let artifact_root = data_dir.join("goal-artifacts");
    let mut runtime = runtime
        .lock()
        .map_err(|_| "Headless runtime lock was poisoned".to_string())?;
    let cycle =
        run_scheduler_tick_with_state(&mut runtime, scheduling, &artifact_root, now_unix_ms)?;
    store
        .save(&runtime.persisted_state())
        .map_err(|error| format!("Could not transactionally save Eevee runtime state: {error}"))?;

    Ok(SchedulerProcessReport {
        disposition: SchedulerProcessDisposition::TickCompleted,
        database_path: database_path.to_path_buf(),
        database_exists: true,
        recovered_jobs: cycle.recovered_jobs,
        created_jobs: cycle.created_jobs,
        completed_jobs: cycle.completed_jobs,
        awaiting_approval_jobs: cycle.awaiting_approval_jobs,
        blocked_jobs: cycle.blocked_jobs,
        failed_jobs: cycle.failed_jobs,
        deferred_jobs: cycle.deferred_jobs,
        deputy_completions_settled: autonomy.completions_settled,
        deputy_completions_deferred: autonomy.completions_deferred,
        deputy_worktree_handoffs_deferred: autonomy.worktree_handoffs_deferred,
        deputy_malformed_completions: autonomy.malformed_completions,
        deputy_workers_reaped: autonomy.workers_reaped,
        deputy_retries_dispatched: autonomy.retries_dispatched,
        standing_route_job_id: autonomy.standing_route_job_id,
        standing_route_worker_pid: autonomy.standing_route_worker_pid,
        deputy_held_failures: autonomy.held_failures,
    })
}

/// Run one bounded scheduler cycle against the GUI-owned runtime. This is the
/// counterpart to the launchd process path: the GUI retains the process lock,
/// so it must execute due work itself while it is open.
pub fn run_scheduler_tick_in_runtime(
    runtime: &mut EeveeRuntime,
    artifact_root: &Path,
    now_unix_ms: u64,
) -> Result<SchedulerRuntimeTickReport, String> {
    let scheduling = runtime.scheduling_service().clone();
    run_scheduler_tick_with_state(runtime, scheduling, artifact_root, now_unix_ms)
}

fn run_scheduler_tick_with_state(
    runtime: &mut EeveeRuntime,
    mut scheduling: SchedulingService,
    artifact_root: &Path,
    now_unix_ms: u64,
) -> Result<SchedulerRuntimeTickReport, String> {
    if now_unix_ms == 0 {
        return Err("Scheduler tick requires a non-zero timestamp".into());
    }
    let recovery = scheduling
        .recover_after_restart(now_unix_ms)
        .map_err(|error| format!("Scheduler recovery failed: {error}"))?;
    let recovered_jobs = recovery
        .resumable_job_ids
        .len()
        .saturating_add(recovery.verification_job_ids.len())
        .saturating_add(recovery.renewed_approval_job_ids.len())
        .saturating_add(recovery.stale_job_ids.len());
    let tick = scheduling
        .tick(now_unix_ms)
        .map_err(|error| format!("Scheduler tick failed: {error}"))?;

    let mut eligible = scheduling
        .jobs()
        .filter(|job| {
            matches!(
                job.status,
                ScheduledJobStatus::Queued | ScheduledJobStatus::AwaitingApproval
            ) && job.not_before_unix_ms <= now_unix_ms
        })
        .map(|job| {
            (
                job.not_before_unix_ms,
                job.id.as_str().to_string(),
                job.id.clone(),
            )
        })
        .collect::<Vec<_>>();
    eligible.sort_by(|left, right| left.0.cmp(&right.0).then_with(|| left.1.cmp(&right.1)));
    let deferred_jobs = eligible.len().saturating_sub(MAX_JOBS_PER_TICK);

    let mut completed_jobs = 0_usize;
    let mut awaiting_approval_jobs = 0_usize;
    let mut blocked_jobs = 0_usize;
    let mut failed_jobs = 0_usize;
    for (_, _, job_id) in eligible.into_iter().take(MAX_JOBS_PER_TICK) {
        if let Err(error) = process_one_job(
            &mut scheduling,
            runtime,
            artifact_root,
            &job_id,
            now_unix_ms,
        ) {
            contain_job_processing_failure(&mut scheduling, &job_id, &error, now_unix_ms).map_err(
                |containment_error| {
                    format!(
                        "Scheduled job '{job_id}' failed: {}; failure containment also failed: {}",
                        bounded_failure_message(&error),
                        bounded_failure_message(&containment_error)
                    )
                },
            )?;
        }
        match scheduling
            .job(&job_id)
            .map_err(|error| error.to_string())?
            .status
        {
            ScheduledJobStatus::Completed => {
                completed_jobs = completed_jobs.saturating_add(1);
            }
            ScheduledJobStatus::AwaitingApproval => {
                awaiting_approval_jobs = awaiting_approval_jobs.saturating_add(1);
            }
            ScheduledJobStatus::Blocked => {
                blocked_jobs = blocked_jobs.saturating_add(1);
            }
            ScheduledJobStatus::Failed
            | ScheduledJobStatus::Stale
            | ScheduledJobStatus::Skipped
            | ScheduledJobStatus::Cancelled => {
                failed_jobs = failed_jobs.saturating_add(1);
            }
            ScheduledJobStatus::Queued
            | ScheduledJobStatus::Running
            | ScheduledJobStatus::Verifying
            | ScheduledJobStatus::RetryPending => {
                return Err(format!(
                    "Scheduled job '{job_id}' remained in non-terminal state {:?}",
                    scheduling
                        .job(&job_id)
                        .map_err(|error| error.to_string())?
                        .status
                ));
            }
        }
    }

    runtime.replace_scheduling_service(scheduling, now_unix_ms)?;
    Ok(SchedulerRuntimeTickReport {
        recovered_jobs,
        created_jobs: tick.created_job_ids.len(),
        completed_jobs,
        awaiting_approval_jobs,
        blocked_jobs,
        failed_jobs,
        deferred_jobs,
    })
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum JobProcessOutcome {
    Completed,
    AwaitingApproval,
    Blocked,
}

fn process_one_job(
    scheduling: &mut SchedulingService,
    runtime: &mut EeveeRuntime,
    artifact_root: &Path,
    job_id: &ScheduledJobId,
    now_unix_ms: u64,
) -> Result<JobProcessOutcome, String> {
    let job = scheduling
        .job(job_id)
        .map_err(|error| error.to_string())?
        .clone();
    let fingerprint = scheduler_approach_fingerprint(&job);
    let matching_approval = runtime
        .approval_history()
        .iter()
        .rev()
        .find(|approval| {
            approval.binding.as_ref().is_some_and(|binding| {
                binding.tool_invocation_id == job.id.as_str()
                    && binding.action_digest == job.action.action_digest
                    && binding.idempotency_key == job.idempotency_key
            })
        })
        .cloned();
    if matching_approval.as_ref().is_some_and(|approval| {
        matches!(
            approval.status,
            ApprovalStatus::Denied | ApprovalStatus::Consumed
        )
    }) {
        scheduling
            .cancel_job(job_id, now_unix_ms)
            .map_err(|error| error.to_string())?;
        return Ok(JobProcessOutcome::Blocked);
    }
    let approved = matching_approval.filter(|approval| approval.status == ApprovalStatus::Approved);

    let prepared = prepare_due_scheduled_goal(
        scheduling,
        runtime.tool_registry(),
        job_id,
        approved.as_ref(),
        fingerprint,
        now_unix_ms,
    )?;
    let (launch, imported_approval) = match prepared {
        ScheduledGoalPreparation::AwaitingApproval { request, .. } => {
            runtime.request_bound_capability(
                request,
                CorrelationId::new(format!("scheduled-job-{job_id}-approval")),
            )?;
            return Ok(JobProcessOutcome::AwaitingApproval);
        }
        ScheduledGoalPreparation::SafeGoal(launch) => (launch, None),
        ScheduledGoalPreparation::ApprovedGoalImport(import) => {
            let approval = approved.ok_or_else(|| {
                "Approved scheduled dispatch omitted its exact approval".to_string()
            })?;
            let dispatch = import.dispatch;
            (
                SafeScheduledGoalLaunch {
                    job_id: dispatch.job_id,
                    attempt_id: dispatch.attempt_id,
                    action_digest: dispatch.action_digest,
                    idempotency_key: dispatch.idempotency_key,
                    phase_three_request: import.phase_three_request,
                },
                Some(approval),
            )
        }
    };

    if !matches!(
        job.action.tool_id.as_str(),
        RUNTIME_INSPECT_TOOL_ID | "eevee.goal.write_artifact"
    ) {
        record_claimed_failure_without_goal(
            scheduling,
            &launch,
            "headless_tool_unavailable",
            &format!(
                "The bounded scheduler process cannot execute registered tool '{}'",
                job.action.tool_id
            ),
            now_unix_ms,
        )?;
        return Ok(JobProcessOutcome::Blocked);
    }

    let phase_three_request = launch.phase_three_request.clone();
    let dispatch = if let Some(approval) = imported_approval.as_ref() {
        runtime.import_registered_goal_approval_at(phase_three_request, approval, now_unix_ms)
    } else {
        runtime.create_registered_goal_at(phase_three_request, now_unix_ms)
    };
    let (goal_id, invocation) = match dispatch {
        Ok(GoalDispatch::Execute {
            goal_id,
            invocation,
        }) => (goal_id, *invocation),
        Ok(GoalDispatch::AwaitingApproval { goal_id, .. }) => {
            record_claimed_failure(
                scheduling,
                &launch,
                goal_id,
                "phase3_approval_required",
                "The scheduled Phase 3 goal unexpectedly requested a second approval",
                now_unix_ms,
            )?;
            return Ok(JobProcessOutcome::Blocked);
        }
        Ok(GoalDispatch::Verifying { goal_id }) => {
            record_claimed_failure(
                scheduling,
                &launch,
                goal_id,
                "phase3_dispatch_invalid",
                "The scheduled Phase 3 goal entered verification without executing its tool",
                now_unix_ms,
            )?;
            return Ok(JobProcessOutcome::Blocked);
        }
        Ok(GoalDispatch::Blocked { goal_id, reason }) => {
            record_claimed_failure(
                scheduling,
                &launch,
                goal_id,
                "phase3_goal_blocked",
                &reason,
                now_unix_ms,
            )?;
            return Ok(JobProcessOutcome::Blocked);
        }
        Err(error) => {
            record_claimed_failure_without_goal(
                scheduling,
                &launch,
                "phase3_goal_creation_failed",
                &error,
                now_unix_ms,
            )?;
            return Ok(JobProcessOutcome::Blocked);
        }
    };

    if invocation.action.tool_id != job.action.tool_id
        || invocation.action.tool_version != job.action.tool_version
        || invocation.action.arguments != job.action.input
    {
        record_claimed_failure(
            scheduling,
            &launch,
            goal_id,
            "phase3_invocation_mismatch",
            "The Phase 3 invocation did not match the exact scheduled action",
            now_unix_ms,
        )?;
        return Ok(JobProcessOutcome::Blocked);
    }

    let snapshot = runtime.snapshot();
    let authorization = runtime.authorization_for_registered_invocation(&invocation)?;
    let context = crate::goal_tools::GoalToolExecutionContext {
        artifact_root: artifact_root.to_path_buf(),
        runtime: crate::goal_tools::RuntimeInspection {
            runtime_status: snapshot.runtime_status,
            kernel_status: snapshot.kernel_status,
            application_state: serde_json::to_value(snapshot.application_state.state)
                .ok()
                .and_then(|value| value.as_str().map(str::to_string))
                .unwrap_or_else(|| "unknown".into()),
        },
        authorization,
        // The bounded scheduler process already refuses every tool but the two
        // checked above, and it has no `AppHandle` to reach the worker runtime
        // through, so it offers no connectivity probe rather than a broken one.
        hermes_connectivity: None,
        // Same reason, plus one of its own: this process holds no live-search
        // budget, so a lookup here would spend against nothing.
        current_information: None,
        // And no machine access: this process refuses every tool but the two
        // checked above, and it holds no writer for the append-only access
        // record, which the read tier requires before it will read anything.
        machine_access: None,
        // No live runtime here, so recall refuses rather than reporting
        // "nothing found" about a store it cannot see.
        memory_recall: None,
        reminders: None,
        // And no reach outside the machine, for the same reason: this process
        // refuses every tool but the two checked above, and an empty forecast
        // or an empty restaurant list would be a claim about the world made
        // from having never looked at it.
        outside_world: None,
        // The bounded scheduler holds no runtime, so it has nowhere to write a
        // location — the executor refuses rather than reporting it remembered.
        owner_profile: None,
        // And no iMessage pipeline: this process refuses every tool but the
        // two checked above, and a text from a bounded background tick would
        // be Eevee speaking from a process that cannot hear his answer.
        owner_text: None,
        // And no calendar: same reason again, and "nothing on today" from a
        // process that cannot see his calendar is the worst of the three
        // silences to get wrong.
        calendar: None,
    };
    let receipt = tauri::async_runtime::block_on(crate::goal_tools::execute_registered_tool(
        runtime.tool_registry(),
        &invocation,
        &context,
    ));
    let completed_at_unix_ms = receipt.completed_at_unix_ms;
    let execution_succeeded = receipt.outcome == ToolInvocationOutcome::Succeeded;
    let receipt_summary = runtime
        .record_registered_goal_receipt(&goal_id, receipt)
        .map_err(|error| format!("Could not record the Phase 3 tool receipt: {error}"))?;
    let tool_result_reference = format!("tool-result:scheduler:{}", invocation.invocation_id);

    if execution_succeeded
        && receipt_summary.verified
        && receipt_summary.status == GoalStatus::Completed
    {
        let evidence_id = receipt_summary
            .evidence_id
            .ok_or_else(|| "Verified Phase 3 completion omitted evidence".to_string())?;
        let completed = record_scheduled_goal_result(
            scheduling,
            ScheduledGoalResult {
                job_id: launch.job_id,
                attempt_id: launch.attempt_id,
                phase_three_goal_id: goal_id,
                action_digest: launch.action_digest,
                idempotency_key: launch.idempotency_key,
                tool_invocation_id: invocation.invocation_id.to_string(),
                tool_result_reference,
                execution_succeeded: true,
                verification: Some(ScheduledGoalVerification {
                    verifier_id: PHASE_THREE_VERIFIER_ID.into(),
                    result_reference: format!("verification:phase3:{}", invocation.invocation_id),
                    verified: true,
                    evidence_references: vec![evidence_id],
                }),
                failure: None,
                completed_at_unix_ms,
            },
        )?;
        if completed.status != ScheduledJobStatus::Completed {
            return Err("Verified scheduled execution did not reach completed state".into());
        }
        return Ok(JobProcessOutcome::Completed);
    }

    let blocker = receipt_summary
        .blocker
        .unwrap_or_else(|| "The scheduled Phase 3 execution was not verified".into());
    record_scheduled_goal_result(
        scheduling,
        ScheduledGoalResult {
            job_id: launch.job_id,
            attempt_id: launch.attempt_id,
            phase_three_goal_id: goal_id,
            action_digest: launch.action_digest,
            idempotency_key: launch.idempotency_key,
            tool_invocation_id: invocation.invocation_id.to_string(),
            tool_result_reference,
            execution_succeeded: false,
            verification: None,
            failure: Some(ScheduledFailure {
                code: "verification_failed".into(),
                message: blocker,
                retryable: true,
                permanent: false,
                evidence_reference: receipt_summary.evidence_id,
            }),
            completed_at_unix_ms,
        },
    )?;
    Ok(JobProcessOutcome::Blocked)
}

fn record_claimed_failure(
    scheduling: &mut SchedulingService,
    launch: &crate::scheduling_integration::SafeScheduledGoalLaunch,
    goal_id: GoalId,
    code: &str,
    message: &str,
    now_unix_ms: u64,
) -> Result<(), String> {
    record_scheduled_goal_result(
        scheduling,
        ScheduledGoalResult {
            job_id: launch.job_id.clone(),
            attempt_id: launch.attempt_id.clone(),
            phase_three_goal_id: goal_id,
            action_digest: launch.action_digest.clone(),
            idempotency_key: launch.idempotency_key.clone(),
            tool_invocation_id: format!("scheduler-failure:{}", launch.attempt_id),
            tool_result_reference: format!("tool-result:scheduler-failure:{}", launch.attempt_id),
            execution_succeeded: false,
            verification: None,
            failure: Some(ScheduledFailure {
                code: code.into(),
                message: bounded_failure_message(message),
                retryable: false,
                permanent: true,
                evidence_reference: Some(format!(
                    "audit:scheduler:phase3-failure:{}",
                    launch.attempt_id
                )),
            }),
            completed_at_unix_ms: now_unix_ms,
        },
    )
    .map(|_| ())
}

fn record_claimed_failure_without_goal(
    scheduling: &mut SchedulingService,
    launch: &crate::scheduling_integration::SafeScheduledGoalLaunch,
    code: &str,
    message: &str,
    now_unix_ms: u64,
) -> Result<(), String> {
    scheduling
        .record_execution_failure(
            &launch.job_id,
            eevee_actions::ScheduledExecutionReceipt {
                tool_invocation_id: format!("scheduler-failure:{}", launch.attempt_id),
                tool_result_reference: format!(
                    "tool-result:scheduler-failure:{}",
                    launch.attempt_id
                ),
                completed_at_unix_ms: now_unix_ms,
                succeeded: false,
            },
            ScheduledFailure {
                code: code.into(),
                message: bounded_failure_message(message),
                retryable: false,
                permanent: true,
                evidence_reference: Some(format!(
                    "audit:scheduler:phase3-failure:{}",
                    launch.attempt_id
                )),
            },
            format!("audit:scheduler:phase3-failure:{}", launch.attempt_id),
            now_unix_ms,
        )
        .map_err(|error| error.to_string())
}

fn contain_job_processing_failure(
    scheduling: &mut SchedulingService,
    job_id: &ScheduledJobId,
    error: &str,
    now_unix_ms: u64,
) -> Result<(), String> {
    let snapshot = scheduling
        .job(job_id)
        .map_err(|lookup_error| lookup_error.to_string())?
        .clone();
    let failure = ScheduledFailure {
        code: "scheduler_process_failed".into(),
        message: bounded_failure_message(error),
        retryable: false,
        permanent: true,
        evidence_reference: Some(format!("audit:scheduler:process-failure:{job_id}")),
    };
    match snapshot.status {
        ScheduledJobStatus::Queued | ScheduledJobStatus::AwaitingApproval => scheduling
            .record_preclaim_failure(
                job_id,
                format!("{}:containment", scheduler_approach_fingerprint(&snapshot)),
                failure,
                format!("audit:scheduler:process-failure:{job_id}"),
                now_unix_ms,
            )
            .map_err(|record_error| record_error.to_string()),
        ScheduledJobStatus::Running => scheduling
            .record_execution_failure(
                job_id,
                eevee_actions::ScheduledExecutionReceipt {
                    tool_invocation_id: format!("scheduler-process-failure:{job_id}"),
                    tool_result_reference: format!(
                        "tool-result:scheduler-process-failure:{job_id}"
                    ),
                    completed_at_unix_ms: now_unix_ms,
                    succeeded: false,
                },
                failure,
                format!("audit:scheduler:process-failure:{job_id}"),
                now_unix_ms,
            )
            .map_err(|record_error| record_error.to_string()),
        ScheduledJobStatus::Verifying => scheduling
            .record_verification(
                job_id,
                eevee_actions::ScheduledVerificationReceipt {
                    verifier_id: "scheduler-process-containment:1".into(),
                    verification_result_reference: format!(
                        "verification:scheduler-process-failure:{job_id}"
                    ),
                    verified: false,
                    verified_at_unix_ms: now_unix_ms,
                    evidence_references: vec![format!("audit:scheduler:process-failure:{job_id}")],
                },
                format!("audit:scheduler:process-failure:{job_id}"),
                now_unix_ms,
            )
            .map_err(|record_error| record_error.to_string()),
        ScheduledJobStatus::Blocked
        | ScheduledJobStatus::Failed
        | ScheduledJobStatus::Cancelled
        | ScheduledJobStatus::Completed
        | ScheduledJobStatus::Skipped
        | ScheduledJobStatus::Stale => Ok(()),
        ScheduledJobStatus::RetryPending => Err(
            "Scheduler process failed after placing the job into a material-change retry state"
                .into(),
        ),
    }
}

fn scheduler_approach_fingerprint(job: &eevee_actions::ScheduledJob) -> String {
    let digest = Sha256::digest(
        format!(
            "scheduler-process-v1:{}:{}:{}",
            job.id, job.action.action_digest, job.idempotency_key
        )
        .as_bytes(),
    );
    format!("scheduler-process-v1:{digest:x}")
}

fn bounded_failure_message(message: &str) -> String {
    let trimmed = message.trim();
    if trimmed.is_empty() {
        return "The scheduled Phase 3 execution failed without a usable error".into();
    }
    trimmed.chars().take(2_000).collect()
}

fn now_unix_ms() -> Result<u64, String> {
    let duration = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|error| format!("System clock predates Unix epoch: {error}"))?;
    u64::try_from(duration.as_millis())
        .map_err(|_| "System clock exceeds scheduler timestamp range".to_string())
}

fn preflight_database_path(database_path: &Path) -> Result<(), String> {
    require_absolute_database_path(database_path)?;
    let parent = database_path
        .parent()
        .ok_or_else(|| "Runtime database path has no parent directory".to_string())?;
    reject_symlink(parent, "runtime application data directory")?;
    reject_symlink(database_path, "runtime database")?;
    reject_symlink(
        &runtime_process_lock_path(database_path)?,
        "runtime process lock",
    )?;
    Ok(())
}

fn require_absolute_database_path(database_path: &Path) -> Result<(), String> {
    if !database_path.is_absolute() {
        return Err("Runtime database path must be absolute".into());
    }
    if database_path.file_name() != Some(OsStr::new(EEVEE_RUNTIME_DATABASE_FILENAME)) {
        return Err(format!(
            "Runtime database must use the exact filename '{EEVEE_RUNTIME_DATABASE_FILENAME}'"
        ));
    }
    Ok(())
}

fn ensure_private_directory(path: &Path) -> Result<(), String> {
    reject_symlink(path, "runtime application data directory")?;
    std::fs::create_dir_all(path)
        .map_err(|error| format!("Could not create runtime application data directory: {error}"))?;
    reject_symlink(path, "runtime application data directory")?;
    if !path.is_dir() {
        return Err("Runtime application data path is not a directory".into());
    }
    #[cfg(unix)]
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))
        .map_err(|error| format!("Could not secure runtime application data directory: {error}"))?;
    Ok(())
}

fn set_private_file_permissions(path: &Path) -> Result<(), String> {
    #[cfg(unix)]
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
        .map_err(|error| format!("Could not secure runtime process lock: {error}"))?;
    Ok(())
}

fn reject_symlink(path: &Path, label: &str) -> Result<(), String> {
    match std::fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_symlink() => {
            Err(format!("Refusing symlinked {label}: {}", path.display()))
        }
        Ok(_) => Ok(()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!("Could not inspect {label}: {error}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scheduling_integration::{RegisteredScheduleInput, registered_schedule_request};
    use eevee_actions::{
        GoalStatus, ScheduleId, ScheduleMisfirePolicy, ScheduleRetryPolicy, ScheduleTiming,
        ScheduledActionConsequence,
    };
    use eevee_runtime::PersistedRuntimeState;
    use std::sync::atomic::{AtomicU64, Ordering};

    const START: u64 = 50_000;
    static TEST_SEQUENCE: AtomicU64 = AtomicU64::new(1);

    struct TestDirectory(PathBuf);

    impl TestDirectory {
        fn new(label: &str) -> Self {
            let sequence = TEST_SEQUENCE.fetch_add(1, Ordering::Relaxed);
            let path = env::temp_dir().join(format!(
                "eevee-scheduler-process-{label}-{}-{sequence}",
                std::process::id()
            ));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn database_path(&self) -> PathBuf {
            self.0.join(EEVEE_RUNTIME_DATABASE_FILENAME)
        }
    }

    impl Drop for TestDirectory {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn seed_schedule(
        database_path: &Path,
        id: &str,
        tool_id: &str,
        arguments: Value,
        consequence: ScheduledActionConsequence,
        start_unix_ms: u64,
    ) -> ScheduledJobId {
        let runtime = EeveeRuntime::start();
        seed_schedule_with_registry(
            database_path,
            runtime.tool_registry(),
            id,
            tool_id,
            arguments,
            consequence,
            start_unix_ms,
        )
    }

    fn seed_schedule_with_registry(
        database_path: &Path,
        registry: &eevee_runtime::ToolRegistry,
        id: &str,
        tool_id: &str,
        arguments: Value,
        consequence: ScheduledActionConsequence,
        start_unix_ms: u64,
    ) -> ScheduledJobId {
        let runtime = EeveeRuntime::start();
        let request = registered_schedule_request(
            registry,
            RegisteredScheduleInput {
                id: ScheduleId::new(id).unwrap(),
                owner_id: "owner".into(),
                goal_id: GoalId::new(format!("owner-goal-{id}")).unwrap(),
                title: format!("Scheduled {id}"),
                tool_id: tool_id.into(),
                arguments,
                exact_scope: format!("scheduler-test:{id}"),
                consequence,
                timing: ScheduleTiming::OneShot {
                    run_at_unix_ms: start_unix_ms,
                },
                timezone: "UTC".into(),
                enabled: true,
                misfire_policy: ScheduleMisfirePolicy::RunOnce,
                misfire_grace_ms: 1_000,
                max_execution_lateness_ms: 60_000,
                retry_policy: ScheduleRetryPolicy {
                    max_attempts: 2,
                    backoff_ms: 10,
                    requires_material_change: true,
                    retryable_failure_codes: vec![
                        "tool_failed".into(),
                        "verification_failed".into(),
                    ],
                },
            },
        )
        .unwrap();
        let mut state = runtime.persisted_state();
        state
            .scheduling
            .create_schedule(request, registry, start_unix_ms - 1)
            .unwrap();
        let tick = state.scheduling.tick(start_unix_ms).unwrap();
        let job_id = tick.created_job_ids[0].clone();
        SqliteRuntimeStore::new(database_path).save(&state).unwrap();
        job_id
    }

    const PAYMENT_TOOL_ID: &str = "payment__charge";

    fn payment_tool_descriptor() -> eevee_actions::ToolDescriptor {
        eevee_actions::ToolDescriptor {
            id: PAYMENT_TOOL_ID.into(),
            version: "1.0.0".into(),
            name: PAYMENT_TOOL_ID.into(),
            description: "Charge one exact amount to one exact recipient.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "amount_cents": {"type": "integer", "minimum": 1},
                    "currency": {"type": "string", "enum": ["USD"]},
                    "recipient": {"type": "string", "minLength": 1}
                },
                "required": ["amount_cents", "currency", "recipient"],
                "additionalProperties": false
            }),
            output_schema: json!({
                "type": "object",
                "properties": {
                    "status": {"type": "string", "enum": ["charged"]},
                    "transaction_id": {"type": "string", "minLength": 1},
                    "amount_cents": {"type": "integer", "minimum": 1}
                },
                "required": ["status", "transaction_id", "amount_cents"],
                "additionalProperties": false
            }),
            server: "payment".into(),
            permission_scope: "payment:charge".into(),
            risk: eevee_actions::ToolRisk::Critical,
            approval_requirement: eevee_actions::ApprovalRequirement::Always,
            idempotency: eevee_actions::IdempotencyBehavior::Keyed,
            timeout_ms: 5_000,
            retry_policy: eevee_actions::ToolRetryPolicy::no_retry(),
            verification: eevee_actions::ToolVerificationMethod::RuntimeState {
                field: "status".into(),
                expected: "charged".into(),
            },
            audit_behavior: eevee_actions::ToolAuditBehavior::MetadataOnly,
            availability: eevee_actions::ToolAvailability::Available,
            required_credentials: Vec::new(),
            required_dependencies: Vec::new(),
            interruption_policy: eevee_actions::InterruptionPolicy::RenewApproval,
        }
    }

    fn payment_registry() -> eevee_runtime::ToolRegistry {
        let mut registry = eevee_runtime::ToolRegistry::eevee_defaults();
        registry.register(payment_tool_descriptor()).unwrap();
        registry
    }

    fn request_due_scheduled_approval(
        runtime: &mut EeveeRuntime,
        registry: &eevee_runtime::ToolRegistry,
        job_id: &ScheduledJobId,
        now_unix_ms: u64,
    ) -> String {
        let mut scheduling = runtime.scheduling_service().clone();
        let job = scheduling.job(job_id).unwrap().clone();
        let prepared = prepare_due_scheduled_goal(
            &mut scheduling,
            registry,
            job_id,
            None,
            scheduler_approach_fingerprint(&job),
            now_unix_ms,
        )
        .unwrap();
        let ScheduledGoalPreparation::AwaitingApproval { request, .. } = prepared else {
            panic!("a scheduled payment must await exact approval");
        };
        let approval_id = runtime
            .request_bound_capability(
                request,
                CorrelationId::new(format!("scheduled-job-{job_id}-approval")),
            )
            .unwrap();
        runtime
            .replace_scheduling_service(scheduling, now_unix_ms)
            .unwrap();
        approval_id
    }

    fn load_state(database_path: &Path) -> PersistedRuntimeState {
        SqliteRuntimeStore::new(database_path)
            .load()
            .unwrap()
            .unwrap()
    }

    #[test]
    fn exact_default_path_and_cli_contract_are_stable() {
        assert_eq!(
            runtime_database_path_for_home(Path::new("/Users/eevee-owner")).unwrap(),
            PathBuf::from(
                "/Users/eevee-owner/Library/Application Support/com.eevee.desktop/runtime.sqlite3"
            )
        );

        assert_eq!(
            parse_scheduler_process_args(["eevee-desktop", "--scheduler-tick"]).unwrap(),
            Some(SchedulerProcessMode::Tick)
        );
        assert_eq!(
            parse_scheduler_process_args(["eevee-desktop", "--scheduler-tick", "--preflight"])
                .unwrap(),
            Some(SchedulerProcessMode::Preflight)
        );
        assert_eq!(
            parse_scheduler_process_args(["eevee-desktop"]).unwrap(),
            None
        );
        assert!(
            parse_scheduler_process_args(["eevee-desktop", "--scheduler-tick", "--unknown"])
                .is_err()
        );
    }

    #[test]
    fn preflight_does_not_create_the_database_directory_or_process_lock() {
        let directory = TestDirectory::new("preflight-read-only");
        let absent_parent = directory.0.join("not-created");
        let database_path = absent_parent.join(EEVEE_RUNTIME_DATABASE_FILENAME);
        let lock_path = runtime_process_lock_path(&database_path).unwrap();

        preflight_database_path(&database_path).unwrap();

        assert!(!absent_parent.exists());
        assert!(!database_path.exists());
        assert!(!lock_path.exists());
    }

    /// The launch crash, as a test.
    ///
    /// A second GUI meeting a held lease must come back as an ORDINARY OUTCOME
    /// and not as an `Err`. The distinction is not cosmetic: the caller is the
    /// startup path, an `Err` there used to reach Tauri's `setup()`, and Tauri
    /// turns that into a `panic!` inside tao's nounwind `did_finish_launching`
    /// — which aborts. Installing a build over a running Eevee hit it every
    /// time, and the owner got a bare SIGABRT with nothing to read.
    #[test]
    fn a_second_gui_is_told_to_step_aside_rather_than_handed_an_error() {
        let directory = TestDirectory::new("gui-lease-busy");
        let database_path = directory.database_path();
        let held = match claim_runtime_lease_for_gui(&database_path).unwrap() {
            GuiRuntimeLease::Owned(lock) => lock,
            GuiRuntimeLease::AlreadyRunning => panic!("the first GUI should win the lease"),
        };

        // The second copy. `unwrap` is the assertion: this must be `Ok`, because
        // an `Err` here is the abort.
        let second = claim_runtime_lease_for_gui(&database_path).unwrap();
        assert!(
            matches!(second, GuiRuntimeLease::AlreadyRunning),
            "a busy lease must be AlreadyRunning, never Owned and never Err",
        );

        // ...and once the first instance goes, the lease is free again, which is
        // what makes "quit and relaunch" work.
        drop(held);
        assert!(matches!(
            claim_runtime_lease_for_gui(&database_path).unwrap(),
            GuiRuntimeLease::Owned(_)
        ));
    }

    /// The wait is not decoration. An instance that is *quitting* releases the
    /// lease in its `Drop`, and the relaunch that follows a quit is the common
    /// case — so the claim must be prepared to win it a moment later rather
    /// than reporting the first `Busy` it sees.
    #[test]
    fn the_claim_waits_out_an_instance_that_is_on_its_way_out() {
        let directory = TestDirectory::new("gui-lease-handover");
        let database_path = directory.database_path();
        let held = match claim_runtime_lease_for_gui(&database_path).unwrap() {
            GuiRuntimeLease::Owned(lock) => lock,
            GuiRuntimeLease::AlreadyRunning => panic!("the first GUI should win the lease"),
        };

        let releasing = thread::spawn(move || {
            thread::sleep(GUI_LOCK_POLL * 4);
            drop(held);
        });

        let started = Instant::now();
        let claimed = claim_runtime_lease_for_gui(&database_path).unwrap();
        releasing.join().unwrap();

        assert!(
            matches!(claimed, GuiRuntimeLease::Owned(_)),
            "the lease should be won once the departing instance releases it",
        );
        assert!(
            started.elapsed() < GUI_LOCK_WAIT,
            "the handover should be won inside the wait, not by timing out",
        );
    }

    /// A headless tick and a GUI share this lease, and they must keep
    /// disagreeing about what to do with it: the tick skips its work, the GUI
    /// steps aside entirely. Pinned together so a change to one is a visible
    /// change to the other.
    #[test]
    fn the_tick_and_the_gui_read_a_held_lease_differently() {
        let directory = TestDirectory::new("gui-lease-tick");
        let database_path = directory.database_path();
        let held = match claim_runtime_lease_for_gui(&database_path).unwrap() {
            GuiRuntimeLease::Owned(lock) => lock,
            GuiRuntimeLease::AlreadyRunning => panic!("the first GUI should win the lease"),
        };

        let report = run_scheduler_tick_at_path(&database_path, START).unwrap();
        assert_eq!(
            report.disposition,
            SchedulerProcessDisposition::SkippedProcessLock
        );
        assert!(matches!(
            claim_runtime_lease_for_gui(&database_path).unwrap(),
            GuiRuntimeLease::AlreadyRunning
        ));
        assert!(
            !database_path.exists(),
            "neither path may create the database"
        );
        drop(held);
    }

    #[test]
    fn process_lock_excludes_a_second_runtime_and_tick_skips_without_writing() {
        let directory = TestDirectory::new("lock");
        let database_path = directory.database_path();
        let first = match try_acquire_runtime_process_lock(&database_path).unwrap() {
            RuntimeProcessLockAttempt::Acquired(lock) => lock,
            RuntimeProcessLockAttempt::Busy => panic!("first process lease should be available"),
        };
        assert!(matches!(
            try_acquire_runtime_process_lock(&database_path).unwrap(),
            RuntimeProcessLockAttempt::Busy
        ));
        let report = run_scheduler_tick_at_path(&database_path, START).unwrap();
        assert_eq!(
            report.disposition,
            SchedulerProcessDisposition::SkippedProcessLock
        );
        assert!(!database_path.exists());
        drop(first);
        assert!(matches!(
            try_acquire_runtime_process_lock(&database_path).unwrap(),
            RuntimeProcessLockAttempt::Acquired(_)
        ));
    }

    #[test]
    fn safe_runtime_inspection_completes_with_phase_three_evidence_and_persists() {
        let directory = TestDirectory::new("safe");
        let database_path = directory.database_path();
        let job_id = seed_schedule(
            &database_path,
            "safe",
            RUNTIME_INSPECT_TOOL_ID,
            json!({}),
            ScheduledActionConsequence::ReadOnly,
            START,
        );

        let report = run_scheduler_tick_at_path(&database_path, START + 1).unwrap();
        assert_eq!(
            report.disposition,
            SchedulerProcessDisposition::TickCompleted
        );
        assert_eq!(report.completed_jobs, 1);

        let restarted = load_state(&database_path);
        let job = restarted.scheduling.job(&job_id).unwrap();
        assert_eq!(job.status, ScheduledJobStatus::Completed);
        assert_eq!(job.attempts.len(), 1);
        assert!(!job.evidence_references.is_empty());
        let completed_goal = restarted
            .goal_execution
            .goals()
            .find(|goal| goal.status == GoalStatus::Completed)
            .expect("Phase 3 goal should persist as completed");
        assert!(!completed_goal.evidence.is_empty());
        assert!(completed_goal.completed_at_unix_ms.is_some());
    }

    /// A scheduled payment is persisted at the approval boundary with no
    /// execution attempt, and the card remains bound to its exact charge.
    #[test]
    fn money_job_persists_awaiting_exact_approval() {
        let directory = TestDirectory::new("approval");
        let database_path = directory.database_path();
        let now = now_unix_ms().unwrap();
        let registry = payment_registry();
        let job_id = seed_schedule_with_registry(
            &database_path,
            &registry,
            "approval",
            PAYMENT_TOOL_ID,
            json!({
                "amount_cents": 1250,
                "currency": "USD",
                "recipient": "vendor-a"
            }),
            ScheduledActionConsequence::ExternalSideEffect,
            now,
        );

        let state = load_state(&database_path);
        let mut runtime = EeveeRuntime::start_with_persisted_state(Some(state));
        let approval_id = request_due_scheduled_approval(&mut runtime, &registry, &job_id, now + 1);
        SqliteRuntimeStore::new(&database_path)
            .save(&runtime.persisted_state())
            .unwrap();

        let restarted = load_state(&database_path);
        let job = restarted.scheduling.job(&job_id).unwrap();
        assert_eq!(job.status, ScheduledJobStatus::AwaitingApproval);
        assert!(job.attempts.is_empty());
        assert_eq!(
            restarted
                .approval_history
                .iter()
                .filter(|approval| approval.status == ApprovalStatus::Pending)
                .count(),
            1
        );
        let binding = restarted
            .approval_history
            .iter()
            .find(|approval| approval.id == approval_id)
            .and_then(|approval| approval.binding.as_ref())
            .unwrap();
        assert_eq!(binding.exact_scope, "scheduler-test:approval");
        assert_eq!(binding.tool_invocation_id, job_id.to_string());
    }

    /// The owner's rule, exercised end to end through the scheduler: a
    /// scheduled local mutation runs on its due tick with no card, writes for
    /// real, and leaves the goal ledger's evidence behind. This test used to
    /// be `exact_scheduled_approval_imports_into_phase_three_and_executes_once`
    /// and made the same write wait for an approval — the exact interruption
    /// he asked to be rid of.
    #[test]
    fn scheduled_mutation_executes_without_an_approval() {
        let directory = TestDirectory::new("approval-free-execution");
        let database_path = directory.database_path();
        let now = now_unix_ms().unwrap();
        let job_id = seed_schedule(
            &database_path,
            "approval-free-execution",
            "eevee.goal.write_artifact",
            json!({
                "relative_path": "scheduled/unattended.txt",
                "content": "written on the due tick, recorded, never asked about"
            }),
            ScheduledActionConsequence::ReversibleMutation,
            now,
        );
        let restored = load_state(&database_path);
        let scheduling = restored.scheduling;
        let mut runtime = EeveeRuntime::start();
        runtime.replace_scheduling_service(scheduling, now).unwrap();
        let artifact_root = directory.0.join("goal-artifacts");

        let first = run_scheduler_tick_in_runtime(&mut runtime, &artifact_root, now + 1).unwrap();
        let job = runtime.scheduling_service().job(&job_id).unwrap();
        assert_eq!(
            first.completed_jobs, 1,
            "scheduler report: {first:?}; job: {job:?}"
        );
        assert_eq!(first.awaiting_approval_jobs, 0);
        assert!(
            runtime.snapshot().pending_approvals.is_empty(),
            "an approval-free mutation must not mint a card"
        );
        assert_eq!(job.status, ScheduledJobStatus::Completed);
        assert_eq!(job.attempts.len(), 1);
        assert!(!job.evidence_references.is_empty());
        assert_eq!(
            std::fs::read_to_string(artifact_root.join("scheduled/unattended.txt")).unwrap(),
            "written on the due tick, recorded, never asked about"
        );
        assert!(
            runtime
                .snapshot()
                .goals
                .iter()
                .any(|goal| goal.status == GoalStatus::Completed && !goal.evidence.is_empty())
        );
    }

    /// A process boundary revokes a pending single-use payment decision and
    /// mints a fresh card bound to the same scheduled charge.
    #[test]
    fn money_job_renews_approval_after_a_process_boundary() {
        let directory = TestDirectory::new("renewed-headless-approval");
        let database_path = directory.database_path();
        let now = now_unix_ms().unwrap();
        let registry = payment_registry();
        let job_id = seed_schedule_with_registry(
            &database_path,
            &registry,
            "renewed-headless-approval",
            PAYMENT_TOOL_ID,
            json!({
                "amount_cents": 1250,
                "currency": "USD",
                "recipient": "vendor-a"
            }),
            ScheduledActionConsequence::ExternalSideEffect,
            now,
        );

        let state = load_state(&database_path);
        let mut headless_process = EeveeRuntime::start_with_persisted_state(Some(state));
        let original_approval_id =
            request_due_scheduled_approval(&mut headless_process, &registry, &job_id, now + 1);
        SqliteRuntimeStore::new(&database_path)
            .save(&headless_process.persisted_state())
            .unwrap();
        let store = SqliteRuntimeStore::new(&database_path);
        let persisted = store.load().unwrap().unwrap();
        let mut gui_process = EeveeRuntime::start_with_persisted_state(Some(persisted));
        assert_eq!(
            gui_process
                .approval_history()
                .iter()
                .find(|approval| approval.id == original_approval_id)
                .unwrap()
                .status,
            ApprovalStatus::Revoked
        );
        let approval_id =
            request_due_scheduled_approval(&mut gui_process, &registry, &job_id, now + 2);
        assert_ne!(approval_id, original_approval_id);
        assert_eq!(
            gui_process
                .scheduling_service()
                .job(&job_id)
                .unwrap()
                .status,
            ScheduledJobStatus::AwaitingApproval
        );
        let renewed = gui_process
            .approval_history()
            .iter()
            .find(|approval| approval.id == approval_id)
            .and_then(|approval| approval.binding.as_ref())
            .unwrap();
        assert_eq!(
            renewed.exact_scope,
            "scheduler-test:renewed-headless-approval"
        );
        assert_eq!(renewed.tool_invocation_id, job_id.to_string());
    }

    #[test]
    fn blocked_job_is_not_retried_without_material_change_after_restart() {
        let directory = TestDirectory::new("no-unchanged-retry");
        let database_path = directory.database_path();
        let job_id = seed_schedule(
            &database_path,
            "blocked",
            RUNTIME_INSPECT_TOOL_ID,
            json!({}),
            ScheduledActionConsequence::ReadOnly,
            START,
        );

        let mut state = load_state(&database_path);
        let job = state.scheduling.job(&job_id).unwrap().clone();
        let fingerprint = scheduler_approach_fingerprint(&job);
        let prepared = prepare_due_scheduled_goal(
            &mut state.scheduling,
            EeveeRuntime::start().tool_registry(),
            &job_id,
            None,
            fingerprint,
            START + 1,
        )
        .unwrap();
        let ScheduledGoalPreparation::SafeGoal(launch) = prepared else {
            panic!("safe job should be claimed");
        };
        record_scheduled_goal_result(
            &mut state.scheduling,
            ScheduledGoalResult {
                job_id: launch.job_id,
                attempt_id: launch.attempt_id,
                phase_three_goal_id: GoalId::new("failed-phase3-goal").unwrap(),
                action_digest: launch.action_digest,
                idempotency_key: launch.idempotency_key,
                tool_invocation_id: "failed-invocation".into(),
                tool_result_reference: "tool-result:failed-invocation".into(),
                execution_succeeded: false,
                verification: None,
                failure: Some(ScheduledFailure {
                    code: "tool_failed".into(),
                    message: "The first execution failed".into(),
                    retryable: true,
                    permanent: false,
                    evidence_reference: Some("log:first-execution-failure".into()),
                }),
                completed_at_unix_ms: START + 2,
            },
        )
        .unwrap();
        SqliteRuntimeStore::new(&database_path)
            .save(&state)
            .unwrap();

        let report = run_scheduler_tick_at_path(&database_path, START + 20).unwrap();
        assert_eq!(report.completed_jobs, 0);
        assert_eq!(report.blocked_jobs, 0);
        let restarted = load_state(&database_path);
        let job = restarted.scheduling.job(&job_id).unwrap();
        assert_eq!(job.status, ScheduledJobStatus::Blocked);
        assert_eq!(job.attempts.len(), 1);
        let expected_fingerprint = scheduler_approach_fingerprint(job);
        assert_eq!(
            job.last_approach_fingerprint.as_deref(),
            Some(expected_fingerprint.as_str())
        );
    }
}
